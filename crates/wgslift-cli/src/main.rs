//! The `wgslift` command: translates an HLSL file to WGSL.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use wgslift::syntax::{Diagnostic, IncludeResolver, SourceFiles};
use wgslift::{Dialect, Options, Stage};

const USAGE: &str = "\
usage: wgslift <input.hlsl> [-o <out.wgsl>] [--entry <name>] [--stage pixel|vertex] [--dialect d3d9|modern]
               [-D <name>[=<value>]]... [-I <dir>]... [--group <n>] [--loop-limit <n>]
               [--validate] [--reflect <file.json>|-]";

#[derive(Debug, Clone, Default, PartialEq)]
struct Args {
    input: PathBuf,
    output: Option<PathBuf>,
    entry: Option<String>,
    vertex: bool,
    modern: bool,
    defines: Vec<(String, String)>,
    include_dirs: Vec<PathBuf>,
    group: u32,
    loop_limit: Option<u32>,
    validate: bool,
    reflect: Option<PathBuf>,
}

fn parse_args(mut it: impl Iterator<Item = String>) -> Result<Args, String> {
    let number = |text: String| {
        text.parse()
            .map_err(|_| format!("`{text}` is not a number"))
    };
    let mut args = Args::default();
    let mut input = None;
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or(format!("`{arg}` needs a value"));
        match arg.as_str() {
            "-o" => args.output = Some(value()?.into()),
            "--entry" => args.entry = Some(value()?),
            "--stage" => {
                args.vertex = match value()?.as_str() {
                    "pixel" => false,
                    "vertex" => true,
                    other => return Err(format!("unknown stage `{other}`")),
                }
            }
            "--dialect" => {
                args.modern = match value()?.as_str() {
                    "d3d9" => false,
                    "modern" => true,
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

/// A diagnostic, then its source line with carets under the span.
fn render(d: &Diagnostic, files: &SourceFiles) -> String {
    let mut out = d.display(files).to_string();
    let Some(file) = files.get(d.span.file) else {
        return out;
    };
    let start = (d.span.start as usize).min(file.text.len());
    let line_start = file.text[..start].rfind('\n').map_or(0, |i| i + 1);
    let line = file.text[line_start..].lines().next().unwrap_or("");
    let line_number = file.text[..line_start].matches('\n').count() + 1;
    let before = &line[..(start - line_start).min(line.len())];
    let pad: String = before
        .chars()
        .map(|c| if c == '\t' { '\t' } else { ' ' })
        .collect();
    let width = (d.span.end as usize)
        .saturating_sub(start)
        .clamp(1, (line.len() - before.len()).max(1));
    out.push_str(&format!(
        "\n{line_number:>5} | {line}\n      | {pad}{}",
        "^".repeat(width)
    ));
    out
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
    let mut options = Options {
        stage: if args.vertex {
            Stage::Vertex
        } else {
            Stage::Fragment
        },
        dialect: if args.modern {
            Dialect::modern()
        } else {
            Dialect::d3d9_legacy()
        },
        defines: args.defines.clone(),
        includes: Some(&mut includes),
        group: args.group,
        loop_limit: args.loop_limit,
        ..Default::default()
    };
    if let Some(entry) = &args.entry {
        options.entry_point = entry.clone();
    }
    let output = match wgslift::translate(name, text, options) {
        Ok(output) => output,
        Err(failed) => {
            return Run {
                messages: failed
                    .diagnostics
                    .iter()
                    .map(|d| render(d, &failed.files))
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
            .map(|d| render(d, &output.files))
            .collect(),
        reflection: args.reflect.is_some().then(|| {
            serde_json::to_string_pretty(&output.reflection).expect("the reflection is JSON")
        }),
        ..Run::default()
    };
    if args.validate
        && let Err(report) = validate(&output.wgsl)
    {
        run.messages.push(report);
        run.failed = true;
    }
    run.wgsl = output.wgsl;
    run
}

/// Checks the WGSL with naga, as wgpu does when it creates the shader module.
fn validate(wgsl: &str) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(wgsl).map_err(|e| e.emit_to_string(wgsl))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    )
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
            "--loop-limit",
            "500",
            "--validate",
            "--reflect",
            "-",
        ])
        .unwrap();
        assert_eq!(a.input, PathBuf::from("in.hlsl"));
        assert_eq!(a.entry.as_deref(), Some("ps"));
        assert!(a.vertex && a.modern && a.validate);
        assert_eq!(
            a.defines,
            [("A".into(), "2".into()), ("B".into(), "1".into())]
        );
        assert_eq!((a.group, a.loop_limit), (1, Some(500)));
    }

    #[test]
    fn bad_arguments_are_errors() {
        assert!(args(&[]).is_err());
        assert!(args(&["a.hlsl", "--group"]).is_err());
        assert!(args(&["a.hlsl", "--group", "x"]).is_err());
        assert!(args(&["a.hlsl", "--dialect", "d3d12"]).is_err());
        assert!(args(&["a.hlsl", "--reflect", "-"]).is_err());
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
