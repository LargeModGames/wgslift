//! Clones the sources at their pinned commits: shallow, sparse and without the
//! blobs that the sparse patterns leave out.

use std::path::Path;
use std::process::Command;

use crate::sources::{Source, SourceKind};

/// The file types that can hold HLSL or that HLSL files include.
const EXTENSIONS: [&str; 33] = [
    "hlsl", "hlsli", "fx", "fxh", "h", "hpp", "inc", "cginc", "cg", "vsh", "psh", "csh", "gsh",
    "hsh", "dsh", "vs", "ps", "gs", "vert", "frag", "comp", "geom", "tesc", "tese", "mesh", "task",
    "rgen", "rmiss", "rchit", "rahit", "rint", "rcall", "rt",
];

pub fn fetch(sources: &[Source], cache: &Path) -> Result<(), String> {
    for source in sources.iter().filter(|s| s.kind == SourceKind::Git) {
        let dir = source.checkout_dir(cache);
        let state = if is_complete(source, &dir) {
            "have"
        } else {
            clone(source, &dir)?;
            "fetched"
        };
        if !dir.join(&source.licence_file).is_file() {
            return Err(format!("{}: no file {}", source.name, source.licence_file));
        }
        println!("{state:>8}  {}  {}", &source.commit[..12], source.name);
    }
    Ok(())
}

/// The marker holds the sparse patterns, so a change of them fetches again.
fn marker(source: &Source) -> String {
    format!("{}\n{}", source.commit, patterns(source).join("\n"))
}

fn is_complete(source: &Source, dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(".git/corpus-complete")).is_ok_and(|t| t == marker(source))
}

fn patterns(source: &Source) -> Vec<String> {
    let mut patterns = vec![format!("/{}", source.licence_file)];
    for folder in &source.folders {
        let folder = match folder.as_str() {
            "." => String::new(),
            _ => format!("/{folder}"),
        };
        patterns.extend(EXTENSIONS.iter().map(|e| format!("{folder}/**/*.{e}")));
    }
    patterns
}

fn clone(source: &Source, dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let git = |args: &[&str]| -> Result<(), String> {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_LFS_SKIP_SMUDGE", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .map_err(|e| format!("cannot run git: {e}"))?;
        if output.status.success() {
            return Ok(());
        }
        Err(format!(
            "{}: git {} failed: {}",
            source.name,
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    };
    git(&["init", "-q"])?;
    for (key, value) in [
        ("remote.origin.url", source.url.as_str()),
        ("remote.origin.promisor", "true"),
        ("remote.origin.partialclonefilter", "blob:none"),
        ("core.autocrlf", "false"),
        ("core.longpaths", "true"),
        ("core.symlinks", "false"),
        ("advice.detachedHead", "false"),
    ] {
        git(&["config", key, value])?;
    }
    let patterns = patterns(source);
    let mut sparse = vec!["sparse-checkout", "set", "--no-cone"];
    sparse.extend(patterns.iter().map(String::as_str));
    git(&sparse)?;
    git(&[
        "fetch",
        "-q",
        "--depth",
        "1",
        "--filter=blob:none",
        "origin",
        &source.commit,
    ])?;
    git(&["checkout", "-q", "--force", &source.commit])?;
    std::fs::write(dir.join(".git/corpus-complete"), marker(source))
        .map_err(|e| format!("cannot write the marker: {e}"))
}
