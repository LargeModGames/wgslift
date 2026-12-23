//! The arguments of the command line.

use std::path::{Path, PathBuf};

use wgslift::reflection::TextureFormat;
use wgslift::{Dialect, RegisterShifts, Stage, Target, Uniformity};

pub const USAGE: &str = "\
usage: wgslift [options] <input.hlsl>...

  <input.hlsl>               The HLSL file, or - for standard input

Shader
  --entry <name>             The entry point (default: main, or the only one)
  --stage <stage>            pixel, vertex or compute (default: from the source)
  --all-entries              Translate every entry point; needs --out-dir
  --dialect <dialect>        modern: HLSL 2021 as dxc reads it (default)
                             d3d11: shader models 4 and 5 as fxc reads them
                             d3d9: shader models 2 and 3 as fxc reads them
  --pack-matrix <order>      row_major or column_major (default: from the dialect)
  -D <name>[=<value>]        Define a macro
  -I <dir>                   Search a folder for #include files

Output
  -o <file>                  Write the WGSL here (default: standard output)
  --reflect <file>           Write the bindings, layouts and interface as JSON; - for standard output
  --out-dir <dir>            Write <input>.<entry>.wgsl and .json for each entry point here
  --depfile <file>           Write the files that were read, for make and ninja
  --diagnostics text|json    The form of errors and warnings on standard error
  --deny-warnings            Fail when there is a warning
  --validate                 Check the WGSL with naga

Bindings
  --group <n>                The first bind group (default: 0)
  --bindings <policy>        packed: 0, 1, 2 and so on (default)
                             registers: from register(...), with the shifts below
  --shift <class>=<n>        Add n to the registers b, t, s or u, or to a counter
  --location <semantic>=<n>  The @location of a semantic between stages
  --format <texture>=<fmt>   The format of an RWTexture, such as rgba8unorm

Code
  --target webgpu|naga       Who reads the WGSL (default: webgpu)
  --uniformity-check         Keep the check that derivatives run in uniform control flow
  --no-bounds-checks         Leave out the checks that give reads out of bounds a zero
  --input-limit <x>          Promise that no input is NaN or larger than x
  --loop-limit <n>           Stop all loops after n passes

  -h, --help                 Print this text
  -V, --version              Print the version

Exit codes: 0 done, 1 error in a shader, 2 wrong arguments, 3 a file cannot be read or
written, 4 naga rejects the WGSL
";

#[derive(Debug, Clone, PartialEq)]
pub struct Args {
    pub inputs: Vec<PathBuf>,
    pub output: Option<PathBuf>,
    pub out_dir: Option<PathBuf>,
    pub depfile: Option<PathBuf>,
    pub entry: Option<String>,
    pub all_entries: bool,
    pub stage: Option<Stage>,
    pub dialect: Dialect,
    pub defines: Vec<(String, String)>,
    pub include_dirs: Vec<PathBuf>,
    pub group: u32,
    /// `Bindings::Registers` when it is there.
    pub shifts: Option<RegisterShifts>,
    pub locations: Vec<(String, u32)>,
    pub formats: Vec<(String, TextureFormat)>,
    pub target: Target,
    pub no_bounds_checks: bool,
    pub input_limit: Option<f32>,
    pub loop_limit: Option<u32>,
    pub validate: bool,
    pub deny_warnings: bool,
    pub json_diagnostics: bool,
    pub reflect: Option<PathBuf>,
}

impl Default for Args {
    fn default() -> Args {
        Args {
            inputs: Vec::new(),
            output: None,
            out_dir: None,
            depfile: None,
            entry: None,
            all_entries: false,
            stage: None,
            dialect: Dialect::modern(),
            defines: Vec::new(),
            include_dirs: Vec::new(),
            group: 0,
            shifts: None,
            locations: Vec::new(),
            formats: Vec::new(),
            target: Target::WebGpu,
            no_bounds_checks: false,
            input_limit: None,
            loop_limit: None,
            validate: false,
            deny_warnings: false,
            json_diagnostics: false,
            reflect: None,
        }
    }
}

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Help,
    Version,
    Translate(Box<Args>),
}

pub fn parse(mut it: impl Iterator<Item = String>) -> Result<Command, String> {
    let number = |text: String| {
        text.parse()
            .map_err(|_| format!("`{text}` is not a number"))
    };
    let pair = |text: String| match text.split_once('=') {
        Some((name, value)) => Ok((name.to_string(), value.to_string())),
        None => Err(format!("`{text}` is not a name and a value")),
    };
    let mut args = Args::default();
    let mut uniformity = Uniformity::DirectiveOff;
    let mut column_major = None;
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or(format!("`{arg}` needs a value"));
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "-V" | "--version" => return Ok(Command::Version),
            "-o" => args.output = Some(value()?.into()),
            "--out-dir" => args.out_dir = Some(value()?.into()),
            "--depfile" => args.depfile = Some(value()?.into()),
            "--entry" => args.entry = Some(value()?),
            "--all-entries" => args.all_entries = true,
            "--stage" => {
                args.stage = Some(match value()?.as_str() {
                    "pixel" | "fragment" => Stage::Fragment,
                    "vertex" => Stage::Vertex,
                    "compute" => Stage::Compute,
                    other => return Err(format!("unknown stage `{other}`")),
                });
            }
            "--dialect" => {
                args.dialect = match value()?.as_str() {
                    "d3d9" => Dialect::d3d9_legacy(),
                    "d3d11" => Dialect::d3d11(),
                    "modern" => Dialect::modern(),
                    other => return Err(format!("unknown dialect `{other}`")),
                }
            }
            "--pack-matrix" => {
                column_major = Some(match value()?.as_str() {
                    "row_major" => false,
                    "column_major" => true,
                    other => return Err(format!("unknown matrix order `{other}`")),
                });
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
                    "counter" => &mut shifts.counter,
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
            "--diagnostics" => {
                args.json_diagnostics = match value()?.as_str() {
                    "text" => false,
                    "json" => true,
                    other => return Err(format!("unknown form `{other}` of diagnostics")),
                };
            }
            "--uniformity-check" => uniformity = Uniformity::Keep,
            "--no-bounds-checks" => args.no_bounds_checks = true,
            "--input-limit" => {
                let limit = value()?;
                let limit = limit.parse();
                args.input_limit = Some(limit.map_err(|_| "`--input-limit` needs a number")?);
            }
            "--loop-limit" => args.loop_limit = Some(number(value()?)?),
            "--validate" => args.validate = true,
            "--deny-warnings" => args.deny_warnings = true,
            "--reflect" => args.reflect = Some(value()?.into()),
            "-" => args.inputs.push(arg.into()),
            _ if !arg.starts_with('-') => args.inputs.push(arg.into()),
            _ => return Err(format!("unknown argument `{arg}`")),
        }
    }
    args.dialect.uniformity = uniformity;
    args.dialect.column_major = column_major.unwrap_or(args.dialect.column_major);
    check(&args)?;
    Ok(Command::Translate(Box::new(args)))
}

fn check(args: &Args) -> Result<(), String> {
    let problem = if args.inputs.is_empty() {
        "no input file"
    } else if args.out_dir.is_some() {
        match (&args.output, &args.reflect) {
            (None, None) => return Ok(()),
            _ => {
                "`--out-dir` chooses the names of the files, so `-o` and `--reflect` do not go with it"
            }
        }
    } else if args.inputs.len() > 1 || args.all_entries {
        "several shaders need `--out-dir`"
    } else if args.output.is_none() && args.reflect.as_deref() == Some(Path::new("-")) {
        "with `--reflect -`, give the WGSL file with `-o`"
    } else if args.output.is_none() && args.depfile.is_some() {
        "`--depfile` needs `-o` or `--out-dir`"
    } else {
        return Ok(());
    };
    Err(problem.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<Args, String> {
        match parse(list.iter().map(|s| s.to_string()))? {
            Command::Translate(args) => Ok(*args),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn arguments_set_their_options() {
        let list = "in.hlsl -o out.wgsl --entry ps --stage vertex --pack-matrix row_major \
            --dialect d3d11 -D A=2 -D B \
            -I inc --group 1 --shift t=16 --loop-limit 500 --location NORMAL=3 \
            --format image=rgba8unorm --validate --deny-warnings --diagnostics json --reflect - \
            --depfile out.d";
        let a = args(&list.split_whitespace().collect::<Vec<_>>()).unwrap();
        assert_eq!(a.inputs, [PathBuf::from("in.hlsl")]);
        assert_eq!(a.entry.as_deref(), Some("ps"));
        assert_eq!(a.stage, Some(Stage::Vertex));
        let mut dialect = Dialect::d3d11();
        dialect.column_major = false;
        assert_eq!(a.dialect, dialect);
        assert!(a.validate && a.deny_warnings && a.json_diagnostics);
        assert_eq!(a.locations, [("NORMAL".into(), 3)]);
        assert_eq!(a.formats, [("image".into(), TextureFormat::Rgba8Unorm)]);
        assert_eq!(
            a.defines,
            [("A".into(), "2".into()), ("B".into(), "1".into())]
        );
        assert_eq!((a.group, a.loop_limit), (1, Some(500)));
        assert_eq!(a.shifts.map(|s| (s.b, s.t)), Some((0, 16)));
        assert_eq!(a.depfile, Some("out.d".into()));
    }

    #[test]
    fn bad_arguments_are_errors() {
        for list in [
            "",
            "a.hlsl --group",
            "a.hlsl --group x",
            "a.hlsl --shift c=1",
            "a.hlsl --dialect d3d12",
            "a.hlsl --diagnostics xml",
            "a.hlsl --reflect -",
            "a.hlsl --depfile a.d",
            "a.hlsl --location NORMAL",
            "a.hlsl --format image=rgba8",
            "a.hlsl b.hlsl",
            "a.hlsl --all-entries",
            "a.hlsl --out-dir o -o a.wgsl",
            "a.hlsl --what",
        ] {
            let found = args(&list.split_whitespace().collect::<Vec<_>>());
            assert!(found.is_err(), "{list}");
        }
        assert!(args(&["a.hlsl", "b.hlsl", "--out-dir", "o"]).is_ok());
    }

    #[test]
    fn the_usage_names_every_option() {
        for (flag, expected) in [("--help", Command::Help), ("-V", Command::Version)] {
            assert_eq!(parse([flag.to_string()].into_iter()), Ok(expected));
        }
        let source = include_str!("args.rs");
        let options = source.lines().filter_map(|l| {
            let l = l.trim_start().strip_prefix("\"--")?;
            l.split_once("\" => ").map(|(name, _)| name)
        });
        for name in options {
            assert!(USAGE.contains(&format!("--{name}")), "{name}");
        }
    }
}
