//! The programs of `tools.toml`: their hashes, their command lines, and how they run.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use windows::Win32::Foundation::{FILETIME, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetProcessTimes, WaitForSingleObject};

use crate::shaders::Shader;

pub const MANIFEST: &str = include_str!("../tools.toml");

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub tool: Vec<Tool>,
    #[serde(default)]
    pub project: Vec<Project>,
    #[serde(default)]
    pub family: Vec<Family>,
    pub validator: Vec<Command>,
    pub classifier: Command,
    pub listing: Command,
    pub pipeline: Vec<Pipeline>,
}

/// Projects that hold versions of the same shaders.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Family {
    pub name: String,
    /// A project and the start of the path of its files.
    pub members: Vec<(String, String)>,
}

/// Macros that the build of a project defines.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub name: String,
    pub define: Vec<(String, String)>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    pub version: String,
    pub url: String,
    #[serde(default)]
    pub archive_sha256: String,
    pub licence: String,
    /// What `--version` prints. Then another hash is no error.
    #[serde(default)]
    reports: String,
    program: PathBuf,
    /// The exit code of an internal failure.
    crash: Option<i32>,
    /// The exit code for a wrong command line, which is a mistake in `tools.toml`.
    usage: Option<i32>,
    pub files: Vec<Pinned>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pinned {
    pub path: PathBuf,
    pub sha256: String,
    /// The only pipeline that needs the file, when there is one.
    #[serde(default)]
    pipeline: String,
    /// It belongs to the language of the program, so the size leaves it out.
    #[serde(default)]
    runtime: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pipeline {
    pub name: String,
    pub title: String,
    /// The languages that the documentation of the tools names.
    pub scope: Vec<String>,
    pub step: Vec<Step>,
    /// The program numbers the bindings and the inputs itself, so `execute` finds a resource by
    /// its name and an input by its order.
    #[serde(default)]
    pub names: bool,
    pub command: Vec<Command>,
    /// Lists the entry points of the file in the order of the WGSL, for a program that translates
    /// all of them and renames them.
    pub entries: Option<Command>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub name: String,
    pub more: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub tool: String,
    pub args: String,
    #[serde(default)]
    include: String,
    #[serde(default)]
    define: String,
    #[serde(default)]
    project: String,
    /// One argument.
    #[serde(default)]
    register: String,
    #[serde(default)]
    stages: BTreeMap<String, String>,
    #[serde(default)]
    when: BTreeMap<String, String>,
}

/// The files of one run in the folder of a worker.
#[derive(Debug, Clone)]
pub struct Files {
    pub dir: PathBuf,
    pub spv: PathBuf,
    pub wgsl: PathBuf,
    pub log: PathBuf,
}

impl Files {
    pub fn new(dir: PathBuf) -> Result<Files, String> {
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        Ok(Files {
            spv: dir.join("o.spv"),
            wgsl: dir.join("o.wgsl"),
            log: dir.join("log.txt"),
            dir,
        })
    }

    pub fn clear(&self) {
        for file in [&self.spv, &self.wgsl] {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// The shift of each kind of register, the same for every pipeline, and how many registers
/// `{registers}` names.
const REGISTERS: [(char, u32, u32); 4] = [
    ('b', 0, 16),
    ('t', 100, 128),
    ('s', 300, 32),
    ('u', 500, 64),
];

impl Command {
    /// The arguments for one shader. `more` has the flags of the step.
    pub fn line(&self, shader: &Shader, more: &str, files: &Files) -> Vec<OsString> {
        let mut out: Vec<OsString> = Vec::new();
        let words = |out: &mut Vec<OsString>, text: &str| {
            out.extend(text.split_whitespace().map(OsString::from));
        };
        for word in self.args.split_whitespace() {
            match word {
                "{input}" => out.push(shader.path.clone().into()),
                "{spv}" => out.push(files.spv.clone().into()),
                "{wgsl}" => out.push(files.wgsl.clone().into()),
                "{more}" => words(&mut out, more),
                "{project}" if shader.half => words(&mut out, &self.project),
                "{project}" => {}
                "{registers}" => {
                    for (letter, shift, count) in REGISTERS {
                        out.extend((0..count).map(|n| {
                            let from = self.register.replace("{from}", &format!("{letter}{n}"));
                            let to = format!("{letter}{}", shift + n);
                            from.replace("{to}", &to).into()
                        }));
                    }
                }
                "{when}" => {
                    for key in [shader.stage.as_str(), &shader.language] {
                        words(&mut out, self.when.get(key).map_or("", String::as_str));
                    }
                }
                "{includes}" => {
                    for dir in &shader.include_dirs {
                        let dir = dir.display().to_string();
                        let parts = self.include.split_whitespace();
                        out.extend(parts.map(|w| w.replace("{dir}", &dir).into()));
                    }
                }
                "{defines}" => {
                    for (name, value) in &shader.defines {
                        let parts = self.define.split_whitespace();
                        out.extend(
                            parts.map(|w| {
                                w.replace("{name}", name).replace("{value}", value).into()
                            }),
                        );
                    }
                }
                _ => {
                    let stage = self.stages.get(&shader.stage).map_or("", String::as_str);
                    let word = word
                        .replace("{entry}", &shader.entry)
                        .replace("{stage}", stage)
                        .replace("{model}", shader.profile())
                        .replace("{wgsl}", &files.wgsl.display().to_string());
                    out.push(word.into());
                }
            }
        }
        out
    }
}

/// The programs that are on this computer, with checked hashes.
pub struct Tools {
    pub manifest: Manifest,
    root: PathBuf,
    programs: BTreeMap<String, PathBuf>,
    /// The programs that are missing, with the reason.
    pub skipped: Vec<(String, String)>,
    /// The SHA-256 of each program that is here.
    pub hashes: Vec<(String, String)>,
}

impl Manifest {
    pub fn read() -> Result<Manifest, String> {
        let manifest: Manifest =
            toml::from_str(MANIFEST).map_err(|e| format!("tools.toml: {e}"))?;
        for pipeline in &manifest.pipeline {
            let takes = |c: &Command| c.args.split_whitespace().any(|w| w == "{more}");
            if !pipeline.command.iter().any(takes) {
                let name = &pipeline.name;
                return Err(format!(
                    "tools.toml: the flags of a step of `{name}` are lost"
                ));
            }
        }
        Ok(manifest)
    }
}

impl Tools {
    /// Reads `tools.toml` and checks every file in it. Another hash is an error, but not for a
    /// program with `reports`.
    pub fn load(root: &Path, wgslift: &Path) -> Result<Tools, String> {
        let manifest = Manifest::read()?;
        let mut programs = BTreeMap::new();
        let mut skipped = Vec::new();
        for tool in &manifest.tool {
            let own = tool.name == "wgslift";
            let program = match own {
                true => wgslift.to_path_buf(),
                false => root.join(&tool.program),
            };
            if !program.is_file() {
                if own {
                    return Err(format!("{} is missing: see --wgslift", program.display()));
                }
                skipped.push((tool.name.clone(), "not on this computer".to_string()));
                continue;
            }
            if !own && tool.files.is_empty() {
                skipped.push((
                    tool.name.clone(),
                    "tools.toml has no hash for it".to_string(),
                ));
                continue;
            }
            for file in &tool.files {
                let path = root.join(&file.path);
                let found = sha256(&path)?;
                let own_build = || !tool.reports.is_empty() && reports(&program) == tool.reports;
                if found != file.sha256 && !own_build() {
                    let wanted = &file.sha256;
                    return Err(format!(
                        "{} has another hash:\n  {found}\n  {wanted} in tools.toml",
                        path.display()
                    ));
                }
            }
            let program = std::path::absolute(program).map_err(|e| e.to_string())?;
            programs.insert(tool.name.clone(), program);
        }
        for needed in manifest.validator.iter().chain([&manifest.classifier]) {
            if !programs.contains_key(&needed.tool) {
                return Err(format!("`{}` is needed: see bench/README.md", needed.tool));
            }
        }
        let hashes = programs
            .iter()
            .map(|(name, path)| Ok((name.clone(), sha256(path)?)));
        Ok(Tools {
            hashes: hashes.collect::<Result<_, String>>()?,
            manifest,
            root: root.to_path_buf(),
            programs,
            skipped,
        })
    }

    pub fn program(&self, tool: &str) -> Option<&Path> {
        self.programs.get(tool).map(PathBuf::as_path)
    }

    /// The sizes of the files of a program that a pipeline needs.
    pub fn files(&self, tool: &str, pipeline: &str) -> Vec<u64> {
        let size = |path: &Path| std::fs::metadata(path).map_or(0, |m| m.len());
        let own = self.manifest.tool.iter().find(|t| t.name == tool);
        let pinned = own.map_or(&[][..], |t| &t.files);
        if pinned.is_empty() {
            return self.program(tool).map(size).into_iter().collect();
        }
        let needed = |f: &&Pinned| !f.runtime && (f.pipeline.is_empty() || f.pipeline == pipeline);
        let needed = pinned.iter().filter(needed);
        needed.map(|f| size(&self.root.join(&f.path))).collect()
    }

    /// The pipelines whose programs are all here.
    pub fn pipelines(&self) -> impl Iterator<Item = &Pipeline> {
        let ready = |c: &Command| self.programs.contains_key(&c.tool);
        let pipelines = self.manifest.pipeline.iter();
        pipelines.filter(move |p| p.command.iter().all(ready))
    }

    /// Runs one command for a shader. The output of the program goes to `files.log`.
    pub fn run(
        &self,
        command: &Command,
        shader: &Shader,
        more: &str,
        files: &Files,
        limit: Duration,
    ) -> Result<Finished, String> {
        if !shader.path.is_file() {
            return Err(format!("{} is missing", shader.path.display()));
        }
        let program = &self.programs[&command.tool];
        let args = command.line(shader, more, files);
        let mut done = run(program, &args, &files.dir, Some(&files.log), limit)
            .map_err(|e| format!("cannot run {}: {e}", program.display()))?;
        let tool = self.manifest.tool.iter().find(|t| t.name == command.tool);
        if let (End::Failed(code), Some(tool)) = (done.end, tool) {
            // Windows did not find a library, or could not start it.
            if [0xc000_0135, 0xc000_0139, 0xc000_0142].contains(&code.cast_unsigned()) {
                let program = program.display();
                return Err(format!("{program} cannot start: code {code:#x}"));
            }
            if Some(code) == tool.usage {
                let log = std::fs::read_to_string(&files.log).unwrap_or_default();
                return Err(format!(
                    "{} does not take its command line: {log}",
                    program.display()
                ));
            }
            if is_exception(code) || Some(code) == tool.crash {
                done.end = End::Crashed(code);
            }
        }
        Ok(done)
    }
}

pub fn sha256(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Ok(sha256_of(&bytes))
}

pub fn sha256_of(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

/// The version that a program prints.
fn reports(program: &Path) -> String {
    let out = Process::new(program).arg("--version").output();
    out.map_or(String::new(), |o| {
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    })
}

/// Windows ends a process with such a code after an exception that nothing handles. DXC
/// ends with 0x80004005 after an ordinary error of the source.
fn is_exception(code: i32) -> bool {
    code.cast_unsigned() >> 28 == 0xc
}

/// How a process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum End {
    Success,
    Failed(i32),
    /// An unhandled exception of Windows, or the code that the program documents.
    Crashed(i32),
    Timeout,
}

#[derive(Debug, Clone, Copy)]
pub struct Finished {
    pub end: End,
    /// From before the start of the process until its end.
    pub time: Duration,
    /// The largest working set in bytes.
    pub peak: usize,
    /// The processor time in units of 100 ns.
    pub processor: u64,
}

/// The time that a process has used on all processors, in units of 100 ns.
pub fn processor_time(process: HANDLE) -> u64 {
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the caller has a valid handle, and the call fills the four values.
    let _ = unsafe { GetProcessTimes(process, &mut start, &mut end, &mut kernel, &mut user) };
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    ticks(kernel) + ticks(user)
}

pub fn run(
    program: &Path,
    args: &[OsString],
    dir: &Path,
    log: Option<&Path>,
    limit: Duration,
) -> std::io::Result<Finished> {
    let mut command = Process::new(program);
    command.args(args).current_dir(dir).stdin(Stdio::null());
    match log {
        Some(log) => {
            let file = std::fs::File::create(log)?;
            command.stdout(file.try_clone()?).stderr(file);
        }
        None => {
            command.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
    let start = Instant::now();
    let mut child = command.spawn()?;
    let handle = HANDLE(child.as_raw_handle());
    // SAFETY: `child` owns the handle and lives past both calls.
    let waited = unsafe { WaitForSingleObject(handle, limit.as_millis() as u32) };
    let time = start.elapsed();
    if waited != WAIT_OBJECT_0 {
        child.kill()?;
    }
    let status = child.wait()?;
    let mut memory = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: as above, and `memory` has the given size.
    let _ = unsafe { GetProcessMemoryInfo(handle, &mut memory, size) };
    let end = match status.code() {
        _ if waited != WAIT_OBJECT_0 => End::Timeout,
        Some(0) => End::Success,
        code => End::Failed(code.unwrap_or(-1)),
    };
    Ok(Finished {
        end,
        time,
        peak: memory.PeakWorkingSetSize,
        processor: processor_time(handle),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pipeline_takes_the_flags_of_a_step() {
        Manifest::read().unwrap();
    }

    #[test]
    fn an_error_of_dxc_is_no_crash() {
        assert!(is_exception(0xc000_0005_u32.cast_signed()));
        assert!(!is_exception(0x8000_4005_u32.cast_signed()));
        assert!(!is_exception(1));
    }
}
