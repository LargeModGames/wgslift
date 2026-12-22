//! Asks the Microsoft compilers whether a shader is valid HLSL. The answers are kept
//! in the cache folder.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::adapter::{self, Input};
use crate::pool::{self, Outcome};
use crate::scan;
use crate::shaders::Shader;
use crate::sources::Stage;

const MAX_PROCESSES: usize = 6;
/// The time for one compiler process. FXC needs minutes for a few shaders.
const LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Valid,
    /// Every compiler rejects the shader.
    Invalid,
    /// No compiler accepts it, but one did not finish.
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reference {
    key: String,
    pub verdict: Verdict,
    /// The compiler and profile that accepted the shader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_by: Option<String>,
    /// The first error of each compile that failed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

#[derive(Debug, Clone)]
struct Compilers {
    fxc: PathBuf,
    dxc: PathBuf,
}

/// The compilers of `WGSLIFT_FXC` and `WGSLIFT_DXC`, else of the newest Windows SDK.
fn compilers() -> Result<Compilers, String> {
    let find = |variable: &str, name: &str| {
        if let Some(path) = std::env::var_os(variable) {
            return Some(PathBuf::from(path));
        }
        let kits = std::env::var_os("ProgramFiles(x86)")?;
        let kits = Path::new(&kits).join("Windows Kits/10/bin");
        let mut found: Vec<PathBuf> = std::fs::read_dir(kits)
            .ok()?
            .flatten()
            .map(|e| e.path().join("x64").join(name))
            .filter(|p| p.is_file())
            .collect();
        found.sort();
        found.pop()
    };
    Ok(Compilers {
        fxc: find("WGSLIFT_FXC", "fxc.exe").ok_or("no fxc.exe: set WGSLIFT_FXC")?,
        dxc: find("WGSLIFT_DXC", "dxc.exe").ok_or("no dxc.exe: set WGSLIFT_DXC")?,
    })
}

/// The verdicts for `shaders`, `None` where there is none. With `run`, the shaders
/// that are not in the cache are compiled.
pub fn check(
    shaders: &[Shader],
    cache: &Path,
    run: bool,
    jobs: usize,
) -> Result<Vec<Option<Reference>>, String> {
    let file = cache.join("reference.jsonl");
    let mut known: HashMap<String, Reference> = std::fs::read_to_string(&file)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Reference>(line).ok())
        .map(|r| (r.key.clone(), r))
        .collect();
    if run {
        let compilers = compilers()?;
        let mut open = HashSet::new();
        let todo: Vec<Shader> = shaders
            .iter()
            .filter(|s| !known.contains_key(&key(s)) && open.insert(key(s)))
            .cloned()
            .collect();
        let temp = cache.join("reference-temp");
        std::fs::create_dir_all(&temp).map_err(|e| format!("cannot create {temp:?}: {e}"))?;
        let log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(&file)
            .map_err(|e| format!("cannot open {}: {e}", file.display()))?;
        let log = Arc::new(Mutex::new(log));
        let dir = temp.clone();
        let results = pool::map(todo, jobs.min(MAX_PROCESSES), LIMIT * 10, move |shader| {
            let reference = compile(shader, &compilers, &dir);
            let mut line = serde_json::to_string(&reference).expect("a plain struct");
            line.push('\n');
            // A verdict that is not saved is computed again.
            let _ = log
                .lock()
                .expect("no panic while locked")
                .write_all(line.as_bytes());
            reference
        });
        for result in results {
            if let Outcome::Done(reference) = result {
                known.insert(reference.key.clone(), reference);
            }
        }
        let _ = std::fs::remove_dir_all(&temp);
    }
    Ok(shaders
        .iter()
        .map(|s| known.get(&key(s)).cloned())
        .collect())
}

pub fn key(shader: &Shader) -> String {
    let args = shader.dxc_args.join(" ");
    let hash = scan::hash([shader.model.as_str(), &args]) ^ shader.hash;
    format!("{hash:032x}")
}

fn compile(shader: &Shader, compilers: &Compilers, temp: &Path) -> Reference {
    let input = &shader.input;
    let mut path = input.path.clone();
    let generated = temp.join(format!("{}.hlsl", key(shader)));
    // Without the generated file the compilers fail, and the error says why.
    if input.generated {
        path = generated.clone();
        let _ = std::fs::write(&path, standalone(input));
    }
    let mut out = Reference {
        key: key(shader),
        verdict: Verdict::Invalid,
        accepted_by: None,
        errors: Vec::new(),
    };
    for (is_fxc, profile, more) in attempts(shader) {
        let program = if is_fxc {
            &compilers.fxc
        } else {
            &compilers.dxc
        };
        let mut command = Command::new(program);
        command
            .args(["-nologo", "-T", &profile, "-E", &input.entry, "-Fo", "NUL"])
            .args(&more);
        for (name, value) in &input.defines {
            command.args(["-D", &format!("{name}={value}")]);
        }
        for dir in input
            .include_dirs
            .iter()
            .chain(input.path.parent().map(PathBuf::from).iter())
        {
            command.arg("-I").arg(dir);
        }
        command.arg(&path);
        let name = format!(
            "{} {profile} {}",
            if is_fxc { "fxc" } else { "dxc" },
            more.join(" ")
        );
        let name = name.trim_end();
        match run(command) {
            Ok(None) => {
                out.accepted_by = Some(name.to_string());
                out.verdict = Verdict::Valid;
                out.errors.clear();
                break;
            }
            // The path is too long for the compiler: that says nothing about the shader.
            Ok(Some(error)) if error.contains("cannot find the path") => {
                out.verdict = Verdict::Unknown;
                out.errors.push(format!("{name}: {error}"));
            }
            Ok(Some(error)) => {
                // FXC does not know the byte order mark of an included file.
                if error.contains("Illegal character") && path != generated {
                    path = generated.clone();
                    let _ = std::fs::write(&path, preprocessed(input));
                }
                out.errors.push(format!("{name}: {error}"));
            }
            Err(error) => {
                out.errors.push(format!("{name}: {error}"));
                out.verdict = Verdict::Unknown;
            }
        }
    }
    out
}

/// The compiles to try, in order: is it FXC, the profile, more arguments.
fn attempts(shader: &Shader) -> Vec<(bool, String, Vec<String>)> {
    let prefix = match shader.stage() {
        Stage::Vertex => "vs",
        Stage::Pixel => "ps",
        _ => "cs",
    };
    let profile = |model: &str| format!("{prefix}_{model}");
    let fxc = |model: &str, more: &[&str]| {
        (
            true,
            profile(model),
            more.iter().map(|a| a.to_string()).collect(),
        )
    };
    let dxc_args = &shader.dxc_args;
    let dxc = |hv: &str| {
        let model = match shader.model.as_str() {
            newer @ ("6_7" | "6_8" | "6_9") => newer,
            _ => "6_6",
        };
        let hv = ["-HV".to_string(), hv.to_string()];
        (
            false,
            profile(model),
            hv.into_iter().chain(dxc_args.iter().cloned()).collect(),
        )
    };
    match shader.model.as_bytes().first() {
        Some(b'1'..=b'3') => vec![
            fxc("3_0", &[]),
            fxc("2_0", &["-Gec"]),
            fxc("3_0", &["-Gec"]),
        ],
        Some(b'6') => vec![dxc("2021"), dxc("2018"), fxc("5_1", &[])],
        _ => {
            let model = if shader.model == "5_1" { "5_1" } else { "5_0" };
            vec![
                fxc(model, &[]),
                dxc("2021"),
                dxc("2018"),
                fxc("4_0", &["-Gec"]),
            ]
        }
    }
}

/// `Ok(None)` when the compile succeeds, `Ok(Some(error))` when it fails.
fn run(mut command: Command) -> Result<Option<String>, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run: {e}"))?;
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < LIMIT => std::thread::sleep(Duration::from_millis(5)),
            other => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(other.map_or_else(|e| e.to_string(), |_| "timeout".to_string()));
            }
        }
    };
    let report = reader.join().unwrap_or_default();
    if status.success() {
        return Ok(None);
    }
    let line = report
        .lines()
        .find(|l| l.contains("error"))
        .or_else(|| report.lines().find(|l| !l.trim().is_empty()))
        .unwrap_or("no message");
    Ok(Some(line.trim().to_string()))
}

/// The shader after the preprocessor of wgslift.
fn preprocessed(input: &Input) -> String {
    let toks = adapter::expand(
        &input.path,
        &input.text,
        &input.defines,
        &input.include_dirs,
    );
    let mut out = String::new();
    for tok in toks {
        out.push_str(&tok.text);
        out.push(if tok.text == ";" { '\n' } else { ' ' });
    }
    out
}

/// One file with the prelude and the predeclared names that the text leaves open.
pub fn standalone(input: &Input) -> String {
    let toks = adapter::lex(&input.text);
    let decls = scan::declarations(&toks);
    let declared: HashSet<&str> = decls
        .iter()
        .flat_map(|d| &d.names)
        .map(String::as_str)
        .collect();
    let mut out = format!("{}\n", input.prelude.unwrap_or_default());
    for (name, decl) in input.predeclare {
        if !declared.contains(name.as_str()) {
            out.push_str(decl);
            out.push('\n');
        }
    }
    out.push_str("#line 1\n");
    out.push_str(&input.text);
    out
}
