//! Runs wgslift over the HLSL files of open-source projects.

mod fetch;
#[allow(dead_code, reason = "the next commands use the rest of the manifest")]
mod sources;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
usage: corpus fetch [--source <name>]...

The files go into the folder WGSLIFT_CORPUS_DIR, default corpus/cache.";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("fetch") {
        return Err(USAGE.to_string());
    }
    let mut only = Vec::new();
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.next()) {
            ("--source", Some(name)) => only.push(name),
            _ => return Err(USAGE.to_string()),
        }
    }
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let cache = std::env::var_os("WGSLIFT_CORPUS_DIR").map_or(dir.join("cache"), PathBuf::from);
    fetch::fetch(&sources::load(&dir.join("sources.toml"), &only)?, &cache)
}
