//! The `wgslift` command: translates HLSL files to WGSL.

mod args;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use args::{Args, Command};
use serde::Serialize;
use wgslift::reflection::{Feature, Reflection};
use wgslift::syntax::{self, Diagnostic, IncludeResolver, Severity, SourceFiles};
use wgslift::{Bindings, EntryPoint, Options, Stage, Target};

/// The version of the JSON that `--reflect` writes. A change that can break a reader
/// makes it larger.
const REFLECTION_VERSION: u32 = 1;

/// Why the command fails, from the least to the most serious.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Failure {
    Shader = 1,
    Usage = 2,
    File = 3,
    Invalid = 4,
}

/// The text of a file. Old shaders have comments in Latin-1, which fxc and dxc accept.
fn read(path: &Path) -> std::io::Result<String> {
    let bytes = if path == Path::new("-") {
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut std::io::stdin(), &mut bytes)?;
        bytes
    } else {
        std::fs::read(path)?
    };
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|e| e.into_bytes().into_iter().map(char::from).collect()))
}

/// Finds an `#include` file next to the file that includes it, then in the `-I`
/// folders. A `<name>` include looks only in the folders.
struct Includes {
    dirs: Vec<PathBuf>,
}

impl IncludeResolver for Includes {
    fn resolve(
        &mut self,
        path: &str,
        angled: bool,
        includer: &str,
    ) -> Result<(String, String), String> {
        let near = Path::new(includer).parent().map(|dir| dir.join(path));
        let candidates = near
            .filter(|_| !angled)
            .into_iter()
            .chain(self.dirs.iter().map(|dir| dir.join(path)));
        for file in candidates {
            if file.is_file() {
                let name = file.display().to_string();
                let text = read(&file).map_err(|e| format!("cannot read `{name}`: {e}"))?;
                return Ok((name, text));
            }
        }
        Err(format!("cannot find `{path}`"))
    }
}

/// What `--reflect` writes.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Document<'a> {
    version: u32,
    stage: &'static str,
    #[serde(flatten)]
    reflection: &'a Reflection,
}

/// A message as one line of JSON.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Message<'a> {
    severity: &'static str,
    unsupported: bool,
    message: &'a str,
    file: Option<&'a str>,
    line: Option<usize>,
    column: Option<usize>,
    end_line: Option<usize>,
    end_column: Option<usize>,
}

/// One translation, for the caller to print and write.
#[derive(Debug, Default)]
struct Run {
    wgsl: String,
    reflection: String,
    messages: Vec<String>,
    /// The files that were read.
    files: Vec<String>,
    failure: Option<Failure>,
}

struct Session {
    args: Args,
}

impl Session {
    /// A message without a place in a source file.
    fn plain(&self, message: &str) -> String {
        if !self.args.json_diagnostics {
            return format!("wgslift: {message}");
        }
        let message = Message {
            severity: "error",
            unsupported: false,
            message,
            file: None,
            line: None,
            column: None,
            end_line: None,
            end_column: None,
        };
        serde_json::to_string(&message).expect("the message is JSON")
    }

    fn render(&self, d: &Diagnostic, files: &SourceFiles) -> String {
        if !self.args.json_diagnostics {
            return d.render(files).to_string();
        }
        let Some(file) = files.get(d.span.file) else {
            return self.plain(&d.message);
        };
        let (line, column) = file.line_column(d.span.start);
        let (end_line, end_column) = file.line_column(d.span.end);
        let message = Message {
            severity: match d.severity {
                Severity::Error => "error",
                _ => "warning",
            },
            unsupported: d.unsupported,
            message: &d.message,
            file: Some(file.name_at(d.span.start)),
            line: Some(line),
            column: Some(column),
            end_line: Some(end_line),
            end_column: Some(end_column),
        };
        serde_json::to_string(&message).expect("the message is JSON")
    }

    fn includes(&self) -> Includes {
        Includes {
            dirs: self.args.include_dirs.clone(),
        }
    }

    /// The entry points to translate, from the arguments and the source.
    fn entries(&self, name: &str, text: &str) -> Result<Vec<(String, Stage)>, String> {
        let args = &self.args;
        if let (Some(entry), Some(stage)) = (&args.entry, args.stage) {
            return Ok(vec![(entry.clone(), stage)]);
        }
        let mut includes = self.includes();
        let options = syntax::Options {
            defines: args.defines.clone(),
            includes: Some(&mut includes),
            fxc: args.dialect.fxc,
            ..Default::default()
        };
        let parsed = syntax::parse(name, text, options);
        let main = args.entry.as_deref().unwrap_or("main");
        if parsed.has_errors() {
            // The translation reports them.
            return Ok(vec![(main.to_string(), args.stage.unwrap_or_default())]);
        }
        let mut found = wgslift::entry_points(&parsed.unit);
        if let Some(stage) = args.stage {
            found.retain(|e| e.stage == stage);
        }
        let pair = |e: &EntryPoint| (e.name.clone(), e.stage);
        if args.all_entries {
            return match found.is_empty() {
                true => Err(format!("{name} has no entry point that names its stage")),
                false => Ok(found.iter().map(pair).collect()),
            };
        }
        if let Some(entry) = found.iter().find(|e| e.name == main) {
            return Ok(vec![pair(entry)]);
        }
        let declared = parsed
            .unit
            .items
            .iter()
            .any(|item| matches!(item, syntax::ast::Item::Function(f) if f.name.name == main));
        match (declared, args.stage, found.as_slice()) {
            (true, Some(stage), _) => Ok(vec![(main.to_string(), stage)]),
            (true, None, _) => Err(format!(
                "cannot tell the stage of `{main}` in {name}: its result has no semantic such as \
                 `SV_Target`; give the stage with --stage"
            )),
            (false, _, [only]) if args.entry.is_none() => Ok(vec![pair(only)]),
            (false, _, []) => Err(format!("{name} has no function `{main}`")),
            (false, ..) => {
                let names = found.iter().map(|e| {
                    let stage = match e.stage {
                        Stage::Fragment => "pixel",
                        stage => name_of(stage),
                    };
                    format!("`{}` ({stage})", e.name)
                });
                Err(format!(
                    "{name} has no function `{main}`; choose one with --entry: {}",
                    names.collect::<Vec<_>>().join(", ")
                ))
            }
        }
    }

    fn translate(&self, name: &str, text: &str, (entry, stage): &(String, Stage)) -> Run {
        let args = &self.args;
        let mut includes = self.includes();
        let mut translate = |target| {
            let options = Options {
                stage: *stage,
                entry_point: entry.clone(),
                dialect: args.dialect.clone(),
                defines: args.defines.clone(),
                includes: Some(&mut includes),
                group: args.group,
                bindings: args.shifts.map_or(Bindings::Packed, Bindings::Registers),
                locations: args.locations.clone(),
                texture_formats: args.formats.clone(),
                target,
                bounds_checks: !args.no_bounds_checks,
                input_limit: args.input_limit,
                loop_limit: args.loop_limit,
                ..Default::default()
            };
            wgslift::translate(name, text, options)
        };
        let output = match translate(args.target) {
            Ok(output) => output,
            Err(failed) => {
                let all = failed.diagnostics.iter();
                return Run {
                    messages: all.map(|d| self.render(d, &failed.files)).collect(),
                    failure: Some(Failure::Shader),
                    ..Run::default()
                };
            }
        };
        let document = Document {
            version: REFLECTION_VERSION,
            stage: name_of(*stage),
            reflection: &output.reflection,
        };
        let json = serde_json::to_string_pretty(&document).expect("the reflection is JSON");
        let warnings = output.diagnostics.iter();
        let names = output.files.iter().map(|f| f.name.clone());
        let mut run = Run {
            messages: warnings.map(|d| self.render(d, &output.files)).collect(),
            reflection: json + "\n",
            files: names.filter(|n| !n.starts_with('<')).collect(),
            ..Run::default()
        };
        if args.deny_warnings && !run.messages.is_empty() {
            run.failure = Some(Failure::Shader);
        }
        if args.validate {
            // naga cannot read the `enable subgroups;` of the text for WebGPU.
            let same = !output.reflection.features.contains(&Feature::Subgroups);
            let report = match same || args.target == Target::Naga {
                true => validate(&output.wgsl),
                false => validate(&translate(Target::Naga).expect("the same source").wgsl),
            };
            if let Err(report) = report {
                run.messages.push(self.plain(&report));
                run.failure = Some(Failure::Invalid);
            }
        }
        run.wgsl = output.wgsl;
        run
    }

    /// Translates one input file. The answer is what went wrong.
    fn run(&self, input: &Path) -> Result<(), Failure> {
        let fail = |failure: Failure, message: &str| {
            eprintln!("{}", self.plain(message));
            failure
        };
        let name = match input == Path::new("-") {
            true => "<stdin>".to_string(),
            false => input.display().to_string(),
        };
        let text =
            read(input).map_err(|e| fail(Failure::File, &format!("cannot read {name}: {e}")))?;
        let entries = self
            .entries(&name, &text)
            .map_err(|message| fail(Failure::Shader, &message))?;
        let mut worst = None;
        for entry in &entries {
            let run = self.translate(&name, &text, entry);
            for message in &run.messages {
                eprintln!("{message}");
            }
            let failure = run.failure.or_else(|| {
                let written = self.write(input, &entry.0, &run);
                written.err().map(|message| fail(Failure::File, &message))
            });
            worst = worst.max(failure);
        }
        worst.map_or(Ok(()), Err)
    }

    fn write(&self, input: &Path, entry: &str, run: &Run) -> Result<(), String> {
        let args = &self.args;
        let mut outputs = Vec::new();
        if let Some(dir) = &args.out_dir {
            let stem = input.file_stem().unwrap_or_default().to_string_lossy();
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            for (extension, text) in [("wgsl", &run.wgsl), ("json", &run.reflection)] {
                let path = dir.join(format!("{stem}.{entry}.{extension}"));
                write(Some(&path), text)?;
                outputs.push(path);
            }
        } else {
            write(args.output.as_deref(), &run.wgsl)?;
            outputs.extend(args.output.clone());
            if let Some(path) = &args.reflect {
                write(Some(path), &run.reflection)?;
                outputs.extend((path != Path::new("-")).then(|| path.clone()));
            }
        }
        if let Some(path) = &args.depfile {
            let escape = |name: &str| {
                let name = name.replace('\\', "/").replace('$', "$$");
                name.replace(' ', "\\ ").replace('#', "\\#")
            };
            let names = |list: Vec<String>| {
                let list: Vec<String> = list.iter().map(|n| escape(n)).collect();
                list.join(" ")
            };
            let targets = names(outputs.iter().map(|p| p.display().to_string()).collect());
            let rule = format!("{targets}: {}\n", names(run.files.clone()));
            use std::io::Write;
            // One rule for each shader of this run.
            std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(path)
                .and_then(|mut file| file.write_all(rule.as_bytes()))
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        }
        Ok(())
    }
}

/// The name in WebGPU.
fn name_of(stage: Stage) -> &'static str {
    match stage {
        Stage::Vertex => "vertex",
        Stage::Compute => "compute",
        _ => "fragment",
    }
}

/// Checks the WGSL with naga, as wgpu does on a device with the optional features that
/// the translation can use.
fn validate(wgsl: &str) -> Result<(), String> {
    use naga::valid::{
        Capabilities, ShaderStages, SubgroupOperationSet, ValidationFlags, Validator,
    };

    let parsed = std::panic::catch_unwind(|| naga::front::wgsl::parse_str(wgsl));
    let parsed = parsed.map_err(|_| "naga panicked while it read the WGSL".to_string())?;
    let module = parsed.map_err(|e| e.emit_to_string(wgsl))?;
    let features = Capabilities::SUBGROUP
        | Capabilities::PRIMITIVE_INDEX
        | Capabilities::CLIP_DISTANCES
        | Capabilities::SHADER_FLOAT16_IN_FLOAT32
        | Capabilities::STORAGE_TEXTURE_16BIT_NORM_FORMATS;
    Validator::new(ValidationFlags::all(), Capabilities::default() | features)
        .subgroup_stages(ShaderStages::COMPUTE | ShaderStages::FRAGMENT)
        .subgroup_operations(SubgroupOperationSet::all())
        .validate(&module)
        .map(|_| ())
        .map_err(|e| e.emit_to_string(wgsl))
}

fn write(path: Option<&Path>, text: &str) -> Result<(), String> {
    match path {
        Some(path) if path != Path::new("-") => {
            std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
        }
        _ => {
            use std::io::Write;
            let written = std::io::stdout().write_all(text.as_bytes());
            written.map_err(|e| format!("cannot write to standard output: {e}"))
        }
    }
}

fn run(args: Args) -> Option<Failure> {
    let session = Session { args };
    if let Some(path) = &session.args.depfile {
        // A run adds its rules to the file, so an old one goes first.
        let _ = std::fs::remove_file(path);
    }
    let inputs = session.args.inputs.iter();
    inputs.filter_map(|input| session.run(input).err()).max()
}

fn main() -> ExitCode {
    let args = match args::parse(std::env::args().skip(1)) {
        Ok(Command::Help) => {
            print!("{}", args::USAGE);
            return ExitCode::SUCCESS;
        }
        Ok(Command::Version) => {
            println!("wgslift {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Ok(Command::Translate(args)) => args,
        Err(message) => {
            eprintln!("wgslift: {message}\nTry `wgslift --help`.");
            return ExitCode::from(Failure::Usage as u8);
        }
    };
    // The translator recurses; a deeply nested shader needs a big stack.
    let failure = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || run(*args))
        .expect("start the translation thread")
        .join()
        .expect("the translation thread panicked");
    failure.map_or(ExitCode::SUCCESS, |f| ExitCode::from(f as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(args: Args) -> Session {
        Session { args }
    }

    fn one(args: Args, name: &str, source: &str) -> Run {
        let session = session(args);
        let entries = session.entries(name, source).expect("one entry point");
        session.translate(name, source, &entries[0])
    }

    const TWO: &str = "struct V { float4 p : SV_Position; float2 u : TEXCOORD; };
        V vs(uint i : SV_VertexID) { return (V)i; }
        float4 ps(V v) : SV_Target { return v.u.xyxy; }";

    #[test]
    fn the_source_gives_the_entry_point_and_its_stage() {
        let entries = |change: fn(&mut Args), source: &str| {
            let mut args = Args::default();
            change(&mut args);
            session(args).entries("t.hlsl", source)
        };
        let vs = ("vs".to_string(), Stage::Vertex);
        let ps = ("ps".to_string(), Stage::Fragment);
        let main = |stage| Ok(vec![("main".to_string(), stage)]);
        assert_eq!(
            entries(|_| (), "[numthreads(1, 1, 1)] void main() {}"),
            main(Stage::Compute)
        );
        let plain = "float4 main() { return 1; }";
        assert!(entries(|_| (), plain).unwrap_err().contains("--stage"));
        let vertex = entries(|a| a.stage = Some(Stage::Vertex), plain);
        assert_eq!(vertex, main(Stage::Vertex));
        let both = Ok(vec![vs.clone(), ps.clone()]);
        assert_eq!(entries(|a| a.all_entries = true, TWO), both);
        assert_eq!(
            entries(|a| a.entry = Some("ps".into()), TWO),
            Ok(vec![ps.clone()])
        );
        assert_eq!(
            entries(|a| a.stage = Some(Stage::Vertex), TWO),
            Ok(vec![vs])
        );
        let error = entries(|_| (), TWO).unwrap_err();
        assert!(error.contains("`vs` (vertex), `ps` (pixel)"), "{error}");
        assert!(entries(|a| a.entry = Some("x".into()), TWO).is_err());
        assert_eq!(entries(|_| (), "float4 main( {"), main(Stage::Fragment));
    }

    #[test]
    fn an_error_shows_its_source_line_and_carets() {
        let source = "float4 main() : SV_Target {\n\treturn nope;\n}";
        let run = one(Args::default(), "t.hlsl", source);
        assert_eq!(run.failure, Some(Failure::Shader));
        let message = &run.messages[0];
        assert!(message.contains("t.hlsl:2:9"), "{message}");
        assert!(
            message.ends_with("\n    2 | \treturn nope;\n      | \t       ^^^^"),
            "{message}"
        );
        let json = Args {
            json_diagnostics: true,
            ..Args::default()
        };
        let run = one(json, "t.hlsl", source);
        let expected = "{\"severity\":\"error\",\"unsupported\":false,\"message\":\"unknown name `nope`\",\
            \"file\":\"t.hlsl\",\"line\":2,\"column\":9,\"endLine\":2,\"endColumn\":13}";
        assert_eq!(run.messages, [expected]);
    }

    #[test]
    fn a_translation_validates_and_reflects() {
        let a = Args {
            validate: true,
            group: 3,
            ..Args::default()
        };
        let source = "cbuffer C { float k; } Texture2D t[2]; SamplerState s;
            float4 main(float2 u : UV) : SV_Target { return k * t[1].Sample(s, u); }";
        let run = one(a, "t.hlsl", source);
        assert_eq!(run.failure, None, "{:?}", run.messages);
        assert!(run.wgsl.contains("@group(3)"), "{}", run.wgsl);
        let json: serde_json::Value = serde_json::from_str(&run.reflection).expect("JSON");
        assert_eq!(json["version"], 1);
        assert_eq!(json["stage"], "fragment");
        assert_eq!(json["entryPoint"], "main");
        let member = serde_json::json!({
            "name": "k", "offset": 0, "register": null, "default": null,
            "layout": { "size": 4, "type": "vector", "scalar": "float", "components": 1 },
        });
        let kinds: Vec<_> = (0..3).map(|i| &json["bindings"][i]["kind"]).collect();
        assert_eq!(
            *kinds[0],
            serde_json::json!({ "type": "uniform-buffer", "size": 16, "members": [member] })
        );
        assert_eq!(json["bindings"][1]["arrayIndex"], 1);
        assert_eq!(
            *kinds[1],
            serde_json::json!({
                "type": "texture", "dimension": "2d", "sampleType": "float", "multisampled": false,
            })
        );
        assert_eq!(
            *kinds[2],
            serde_json::json!({ "type": "sampler", "samplerType": "filtering" })
        );
    }

    #[test]
    fn a_warning_fails_when_it_is_denied() {
        let source = "float4 main(float4 c : C) : SV_Target { float2 x = c; return x.xyxy; }";
        let run = one(Args::default(), "t.hlsl", source);
        assert_eq!((run.failure, run.messages.len()), (None, 1));
        let deny = Args {
            deny_warnings: true,
            ..Args::default()
        };
        assert_eq!(one(deny, "t.hlsl", source).failure, Some(Failure::Shader));
    }

    #[test]
    fn files_are_found_read_and_written() {
        let dir = std::env::temp_dir().join(format!("wgslift-cli-{}", std::process::id()));
        let inc = dir.join("in c");
        std::fs::create_dir_all(&inc).unwrap();
        // A comment in Latin-1.
        std::fs::write(dir.join("near.h"), b"#define NEAR 1 // \xe9\n").unwrap();
        std::fs::write(inc.join("far.h"), "#define FAR 2\n").unwrap();
        let input = dir.join("two.hlsl");
        let source =
            format!("#include \"near.h\"\n#include <far.h>\nstatic int n = NEAR + FAR;\n{TWO}");
        std::fs::write(&input, source).unwrap();
        let args = Args {
            inputs: vec![input, dir.join("missing.hlsl")],
            include_dirs: vec![inc],
            all_entries: true,
            out_dir: Some(dir.join("out")),
            depfile: Some(dir.join("out.d")),
            ..Args::default()
        };
        assert_eq!(run(args), Some(Failure::File));
        let rules = std::fs::read_to_string(dir.join("out.d")).unwrap();
        let written = ["two.vs.wgsl", "two.vs.json", "two.ps.wgsl", "two.ps.json"]
            .map(|name| dir.join("out").join(name).is_file());
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(written, [true; 4]);
        let first = rules.lines().next().expect("a rule");
        assert_eq!(rules.lines().count(), 2);
        assert!(first.contains("/out/two.vs.wgsl ") && first.contains("two.vs.json: "));
        assert!(
            first.contains("near.h") && first.ends_with("in\\ c/far.h"),
            "{first}"
        );
    }
}
