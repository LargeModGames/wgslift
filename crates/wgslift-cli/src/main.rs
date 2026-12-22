//! The `wgslift` command: translates an HLSL file to WGSL.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use wgslift::reflection::{Feature, TextureFormat};
use wgslift::syntax::IncludeResolver;
use wgslift::{Bindings, Dialect, Options, RegisterShifts, Stage, Target};

const USAGE: &str = "\
usage: wgslift <input.hlsl> [-o <out.wgsl>] [--entry <name>] [--stage pixel|vertex|compute]
               [--dialect d3d9|d3d11|modern] [-D <name>[=<value>]]... [-I <dir>]...
               [--group <n>] [--bindings packed|registers] [--shift b|t|s|u=<n>]... [--location <semantic>=<n>]... [--format <texture>=<format>]...
               [--target webgpu|naga] [--no-bounds-checks] [--input-limit <x>]
               [--loop-limit <n>] [--validate] [--reflect <file.json>|-]";

#[derive(Debug, Clone, Default, PartialEq)]
struct Args {
    input: PathBuf,
    output: Option<PathBuf>,
    entry: Option<String>,
    stage: Stage,
    dialect: Dialect,
    defines: Vec<(String, String)>,
    include_dirs: Vec<PathBuf>,
    group: u32,
    /// `Bindings::Registers` when it is there.
    shifts: Option<RegisterShifts>,
    locations: Vec<(String, u32)>,
    formats: Vec<(String, TextureFormat)>,
    target: Target,
    no_bounds_checks: bool,
    input_limit: Option<f32>,
    loop_limit: Option<u32>,
    validate: bool,
    reflect: Option<PathBuf>,
}

fn parse_args(mut it: impl Iterator<Item = String>) -> Result<Args, String> {
    let number = |text: String| {
        text.parse()
            .map_err(|_| format!("`{text}` is not a number"))
    };
    let pair = |text: String| match text.split_once('=') {
        Some((name, value)) => Ok((name.to_string(), value.to_string())),
        None => Err(format!("`{text}` is not a name and a value")),
    };
    let mut args = Args::default();
    let mut input = None;
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or(format!("`{arg}` needs a value"));
        match arg.as_str() {
            "-o" => args.output = Some(value()?.into()),
            "--entry" => args.entry = Some(value()?),
            "--stage" => {
                args.stage = match value()?.as_str() {
                    "pixel" => Stage::Fragment,
                    "vertex" => Stage::Vertex,
                    "compute" => Stage::Compute,
                    other => return Err(format!("unknown stage `{other}`")),
                }
            }
            "--dialect" => {
                args.dialect = match value()?.as_str() {
                    "d3d9" => Dialect::d3d9_legacy(),
                    "d3d11" => Dialect::d3d11(),
                    "modern" => Dialect::modern(),
                    other => return Err(format!("unknown dialect `{other}`")),
                }
            }
            "-D" => {
                let define = value()?;
                let (name, text) = define.split_once('=').unwrap_or((&define, "1"));
                args.defines.push((name.to_string(), text.to_string()));
            }
            "-I" => args.include_dirs.push(value()?.into()),
            "--group" => args.group = number(value()?)?,
            "--bindings" => match value()?.as_str() {
                "packed" => args.shifts = None,
                "registers" => args.shifts = Some(args.shifts.unwrap_or_default()),
                other => return Err(format!("unknown bindings `{other}`")),
            },
            "--shift" => {
                let (class, shift) = pair(value()?)?;
                let shifts = args.shifts.get_or_insert_default();
                *match class.as_str() {
                    "b" => &mut shifts.b,
                    "t" => &mut shifts.t,
                    "s" => &mut shifts.s,
                    "u" => &mut shifts.u,
                    _ => return Err(format!("unknown register class `{class}`")),
                } = number(shift)?;
            }
            "--location" => {
                let (name, location) = pair(value()?)?;
                args.locations.push((name, number(location)?));
            }
            "--format" => {
                let (name, format) = pair(value()?)?;
                let format = TextureFormat::from_name(&format)
                    .ok_or_else(|| format!("unknown texture format `{format}`"))?;
                args.formats.push((name, format));
            }
            "--target" => {
                args.target = match value()?.as_str() {
                    "webgpu" => Target::WebGpu,
                    "naga" => Target::Naga,
                    other => return Err(format!("unknown target `{other}`")),
                };
            }
            "--no-bounds-checks" => args.no_bounds_checks = true,
            "--input-limit" => {
                let limit = value()?;
                let limit = limit.parse();
                args.input_limit = Some(limit.map_err(|_| "`--input-limit` needs a number")?);
            }
            "--loop-limit" => args.loop_limit = Some(number(value()?)?),
            "--validate" => args.validate = true,
            "--reflect" => args.reflect = Some(value()?.into()),
            _ if input.is_none() && !arg.starts_with('-') => input = Some(arg.into()),
            _ => return Err(format!("unknown argument `{arg}`")),
        }
    }
    args.input = input.ok_or("no input file")?;
    if args.output.is_none() && args.reflect.as_deref() == Some(Path::new("-")) {
        return Err("with `--reflect -`, give the WGSL file with `-o`".to_string());
    }
    Ok(args)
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
            if let Ok(text) = std::fs::read_to_string(&file) {
                return Ok((file.display().to_string(), text));
            }
        }
        Err(format!("cannot find `{path}`"))
    }
}

/// The result of one translation, for the caller to print and write.
#[derive(Debug, Default)]
struct Run {
    wgsl: String,
    reflection: Option<String>,
    messages: Vec<String>,
    failed: bool,
}

fn translate_file(args: &Args, name: &str, text: &str) -> Run {
    let mut includes = Includes {
        dirs: args.include_dirs.clone(),
    };
    let mut translate = |target| {
        let mut options = Options {
            stage: args.stage,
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
        if let Some(entry) = &args.entry {
            options.entry_point = entry.clone();
        }
        wgslift::translate(name, text, options)
    };
    let output = match translate(args.target) {
        Ok(output) => output,
        Err(failed) => {
            return Run {
                messages: failed
                    .diagnostics
                    .iter()
                    .map(|d| d.render(&failed.files).to_string())
                    .collect(),
                failed: true,
                ..Run::default()
            };
        }
    };
    let mut run = Run {
        messages: output
            .diagnostics
            .iter()
            .map(|d| d.render(&output.files).to_string())
            .collect(),
        reflection: args.reflect.is_some().then(|| {
            serde_json::to_string_pretty(&output.reflection).expect("the reflection is JSON")
        }),
        ..Run::default()
    };
    if args.validate {
        // naga cannot read the `enable subgroups;` of the text for WebGPU.
        let same = !output.reflection.features.contains(&Feature::Subgroups);
        let report = match same || args.target == Target::Naga {
            true => validate(&output.wgsl),
            false => validate(&translate(Target::Naga).expect("the same source").wgsl),
        };
        if let Err(report) = report {
            run.messages.push(report);
            run.failed = true;
        }
    }
    run.wgsl = output.wgsl;
    run
}

/// Checks the WGSL with naga, as wgpu does on a device with the optional features that
/// the translation can use.
fn validate(wgsl: &str) -> Result<(), String> {
    use naga::valid::{
        Capabilities, ShaderStages, SubgroupOperationSet, ValidationFlags, Validator,
    };

    let module = naga::front::wgsl::parse_str(wgsl).map_err(|e| e.emit_to_string(wgsl))?;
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
            print!("{text}");
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("wgslift: {message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let text = match std::fs::read_to_string(&args.input) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("wgslift: cannot read {}: {e}", args.input.display());
            return ExitCode::FAILURE;
        }
    };
    let name = args.input.display().to_string();
    let worker_args = args.clone();
    // The translator recurses; a deeply nested shader needs a big stack.
    let run = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || translate_file(&worker_args, &name, &text))
        .expect("start the translation thread")
        .join()
        .expect("the translation thread panicked");
    for message in &run.messages {
        eprintln!("{message}");
    }
    if run.failed {
        return ExitCode::FAILURE;
    }
    let written = write(args.output.as_deref(), &run.wgsl).and_then(|()| match &run.reflection {
        Some(json) => write(args.reflect.as_deref(), &format!("{json}\n")),
        None => Ok(()),
    });
    if let Err(message) = written {
        eprintln!("wgslift: {message}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<Args, String> {
        parse_args(list.iter().map(|s| s.to_string()))
    }

    #[test]
    fn arguments_set_their_options() {
        let a = args(&[
            "in.hlsl",
            "-o",
            "out.wgsl",
            "--entry",
            "ps",
            "--stage",
            "vertex",
            "--dialect",
            "modern",
            "-D",
            "A=2",
            "-D",
            "B",
            "-I",
            "inc",
            "--group",
            "1",
            "--shift",
            "t=16",
            "--loop-limit",
            "500",
            "--location",
            "NORMAL=3",
            "--format",
            "image=rgba8unorm",
            "--validate",
            "--reflect",
            "-",
        ])
        .unwrap();
        assert_eq!(a.input, PathBuf::from("in.hlsl"));
        assert_eq!(a.entry.as_deref(), Some("ps"));
        assert!(a.stage == Stage::Vertex && a.dialect == Dialect::modern() && a.validate);
        assert_eq!(a.locations, [("NORMAL".into(), 3)]);
        assert_eq!(a.formats, [("image".into(), TextureFormat::Rgba8Unorm)]);
        assert_eq!(
            a.defines,
            [("A".into(), "2".into()), ("B".into(), "1".into())]
        );
        assert_eq!((a.group, a.loop_limit), (1, Some(500)));
        assert_eq!(a.shifts.map(|s| (s.b, s.t)), Some((0, 16)));
    }

    #[test]
    fn bad_arguments_are_errors() {
        assert!(args(&[]).is_err());
        assert!(args(&["a.hlsl", "--group"]).is_err());
        assert!(args(&["a.hlsl", "--group", "x"]).is_err());
        assert!(args(&["a.hlsl", "--shift", "c=1"]).is_err());
        assert!(args(&["a.hlsl", "--dialect", "d3d12"]).is_err());
        assert!(args(&["a.hlsl", "--reflect", "-"]).is_err());
        assert!(args(&["a.hlsl", "--location", "NORMAL"]).is_err());
        assert!(args(&["a.hlsl", "--format", "image=rgba8"]).is_err());
        assert!(args(&["a.hlsl", "b.hlsl"]).is_err());
    }

    #[test]
    fn an_error_shows_its_source_line_and_carets() {
        let a = Args::default();
        let run = translate_file(&a, "t.hlsl", "float4 main() : COLOR0 {\n\treturn nope;\n}");
        assert!(run.failed);
        let message = &run.messages[0];
        assert!(message.contains("t.hlsl:2:9"), "{message}");
        assert!(
            message.ends_with("\n    2 | \treturn nope;\n      | \t       ^^^^"),
            "{message}"
        );
    }

    #[test]
    fn a_translation_validates_and_reflects() {
        let a = Args {
            validate: true,
            reflect: Some("-".into()),
            group: 3,
            ..Args::default()
        };
        let run = translate_file(
            &a,
            "t.hlsl",
            "float k; float4 main() : COLOR0 { return k; }",
        );
        assert!(!run.failed, "{:?}", run.messages);
        assert!(run.wgsl.contains("@group(3)"), "{}", run.wgsl);
        let json = run.reflection.expect("the reflection");
        assert!(json.contains("\"group\": 3"), "{json}");
    }

    #[test]
    fn an_include_is_found_next_to_the_file_or_in_a_folder() {
        let dir = std::env::temp_dir().join(format!("wgslift-cli-{}", std::process::id()));
        let inc = dir.join("inc");
        std::fs::create_dir_all(&inc).unwrap();
        std::fs::write(dir.join("near.h"), "#define NEAR 1\n").unwrap();
        std::fs::write(inc.join("far.h"), "#define FAR 2\n").unwrap();
        let a = Args {
            include_dirs: vec![inc],
            ..Args::default()
        };
        let name = dir.join("main.hlsl").display().to_string();
        let source =
            "#include \"near.h\"\n#include <far.h>\nfloat4 main() : COLOR0 { return NEAR + FAR; }";
        let run = translate_file(&a, &name, source);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!run.failed, "{:?}", run.messages);
    }
}
