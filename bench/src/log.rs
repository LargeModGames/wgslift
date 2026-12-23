//! The files of a run: `run.json`, and one JSON value in each line for the results.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::tools::{MANIFEST, Tools, sha256, sha256_of};

/// The sources of the programs that are built here, from the folder of this crate.
const PARTS: [&str; 3] = ["../crates", "src", "tools.toml"];

/// What was measured, where and when.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    /// The day when the run started, in UTC.
    pub date: String,
    /// The last commit that changed one of `PARTS`.
    pub commit: String,
    /// `PARTS` had changes that no commit has.
    pub dirty: bool,
    /// The SHA-256 of `bench` and of every other program.
    pub programs: Vec<(String, String)>,
    pub manifest_sha256: String,
    pub processor: String,
    pub threads: usize,
    pub memory_gib: u64,
    pub system: String,
    /// Free text of the person who ran it, for example the graphics card.
    pub note: String,
    pub tools: Vec<(String, String)>,
    pub skipped: Vec<(String, String)>,
}

impl Run {
    pub fn new(tools: &Tools, note: &str) -> Result<Run, String> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let git = |args: &[&str]| {
            let mut git = Command::new("git");
            let out = git.arg("-C").arg(root).args(args).arg("--").args(PARTS);
            let out = out.output();
            let out = out.map_err(|e| format!("cannot run git: {e}"))?;
            Ok::<_, String>(String::from_utf8_lossy(&out.stdout).trim().to_string())
        };
        let version = Command::new("cmd").args(["/c", "ver"]).output();
        let version = version.map_err(|e| format!("cannot run cmd: {e}"))?;
        let named = tools.manifest.tool.iter();
        let mut programs = vec![("bench".to_string(), sha256(&own_program()?)?)];
        programs.extend(tools.hashes.iter().cloned());
        Ok(Run {
            date: today(),
            commit: git(&["log", "-1", "--format=%H"])?,
            dirty: !git(&["status", "--porcelain"])?.is_empty(),
            programs,
            manifest_sha256: sha256_of(MANIFEST.as_bytes()),
            processor: processor(),
            threads: std::thread::available_parallelism().map_or(0, usize::from),
            memory_gib: memory_gib(),
            system: String::from_utf8_lossy(&version.stdout).trim().to_string(),
            note: note.to_string(),
            tools: named.map(|t| (t.name.clone(), t.version.clone())).collect(),
            skipped: tools.skipped.clone(),
        })
    }

    /// Starts a run in `folder` and keeps the programs that are built here, or goes on with
    /// the run that is there. It must be of the same programs: results of two versions in one
    /// table say nothing.
    pub fn open(folder: &Path, tools: &Tools, note: &str) -> Result<Run, String> {
        let file = folder.join("run.json");
        let new = Run::new(tools, note)?;
        if let Ok(text) = std::fs::read_to_string(&file) {
            let old: Run = serde_json::from_str(&text).map_err(|e| format!("run.json: {e}"))?;
            let key = |r: &Run| (r.programs.clone(), r.manifest_sha256.clone());
            if key(&old) != key(&new) {
                return Err(format!(
                    "{} is from other programs: use a new folder, or bench.exe and --wgslift \
                     from the folder `programs` next to it",
                    file.display()
                ));
            }
            return Ok(old);
        }
        let kept = folder.join("programs");
        std::fs::create_dir_all(&kept)
            .map_err(|e| format!("cannot create {}: {e}", kept.display()))?;
        let wgslift = tools.program("wgslift").ok_or("no wgslift")?;
        for (program, name) in [
            (own_program()?.as_path(), "bench.exe"),
            (wgslift, "wgslift.exe"),
        ] {
            std::fs::copy(program, kept.join(name))
                .map_err(|e| format!("cannot keep {}: {e}", program.display()))?;
        }
        write(&file, &new)?;
        Ok(new)
    }
}

fn own_program() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| e.to_string())
}

pub fn read<T: serde::de::DeserializeOwned>(file: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(file)
        .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))
}

pub fn write<T: Serialize>(file: &Path, value: &T) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).expect("a plain struct");
    std::fs::write(file, text + "\n").map_err(|e| format!("cannot write {}: {e}", file.display()))
}

/// A file of results that a run adds to.
pub struct Lines {
    path: PathBuf,
    file: Mutex<std::fs::File>,
}

impl Lines {
    /// Opens `path` and cuts off a last line that a stop left without its end.
    pub fn open(path: PathBuf) -> Result<Lines, String> {
        let fail = |e: std::io::Error| format!("cannot write {}: {e}", path.display());
        let text = std::fs::read(&path).unwrap_or_default();
        let whole = text.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let mut options = std::fs::File::options();
        let file = options
            .create(true)
            .append(true)
            .open(&path)
            .map_err(fail)?;
        if whole < text.len() {
            file.set_len(whole as u64).map_err(fail)?;
        }
        Ok(Lines {
            file: Mutex::new(file),
            path,
        })
    }

    pub fn add<T: Serialize>(&self, value: &T) -> Result<(), String> {
        let line = serde_json::to_string(value).expect("a plain struct") + "\n";
        let mut file = self.file.lock().expect("no panic while locked");
        file.write_all(line.as_bytes())
            .map_err(|e| format!("cannot write {}: {e}", self.path.display()))
    }
}

/// The date in UTC, by the algorithm `civil_from_days` of Howard Hinnant.
pub fn today() -> String {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH);
    let days = seconds.map_or(0, |d| d.as_secs() / 86400) as i64 + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let shifted = (5 * day + 2) / 153;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year + era * 400 + i64::from(month <= 2);
    format!("{year}-{month:02}-{:02}", day - (153 * shifted + 2) / 5 + 1)
}

fn processor() -> String {
    let words = (0x8000_0002..=0x8000_0004_u32).flat_map(|leaf| {
        let r = std::arch::x86_64::__cpuid(leaf);
        [r.eax, r.ebx, r.ecx, r.edx]
    });
    let bytes: Vec<u8> = words.flat_map(u32::to_le_bytes).collect();
    let text = String::from_utf8_lossy(&bytes);
    text.trim_matches(['\0', ' ']).to_string()
}

fn memory_gib() -> u64 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` has the size that it states.
    let _ = unsafe { GlobalMemoryStatusEx(&mut status) };
    status.ullTotalPhys.div_ceil(1 << 30)
}
