//! Runs wgslift over the HLSL files of open-source projects. See README.md.

mod adapter;
mod demand;
mod eval;
mod export;
mod fetch;
mod milkdrop;
mod pool;
mod reference;
mod reflection;
mod report;
mod scan;
mod shaders;
mod sources;

use std::path::PathBuf;
use std::process::ExitCode;

use sources::Source;

const USAGE: &str = "\
usage: corpus fetch  [--source <name>]...
       corpus list   [--source <name>]... [--files]
       corpus check  [--source <name>]... [--jobs <n>]
       corpus eval   [--source <name>]... [--holdout] [--json <file>] [--jobs <n>] [--reference]
       corpus demand [--source <name>]... [--top <n>] [--jobs <n>]
       corpus export --out <folder> [--source <name>]... [--holdout] [--jobs <n>] [--reference]

The files go into the folder WGSLIFT_CORPUS_DIR, default corpus/cache.";

#[derive(Debug, Default)]
struct Args {
    command: String,
    only: Vec<String>,
    holdout: bool,
    json: Option<PathBuf>,
    out: Option<PathBuf>,
    jobs: Option<usize>,
    reference: bool,
    top: Option<usize>,
    files: bool,
}

fn parse_args(mut it: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut args = Args {
        command: it.next().ok_or(USAGE)?,
        ..Default::default()
    };
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or(format!("`{arg}` needs a value"));
        let number = |text: String| {
            text.parse::<usize>()
                .map_err(|_| format!("`{text}` is not a number"))
        };
        match arg.as_str() {
            "--source" => args.only.push(value()?),
            "--holdout" => args.holdout = true,
            "--json" => args.json = Some(value()?.into()),
            "--out" => args.out = Some(value()?.into()),
            "--jobs" => args.jobs = Some(number(value()?)?),
            "--reference" => args.reference = true,
            "--top" => args.top = Some(number(value()?)?),
            "--files" => args.files = true,
            _ => return Err(format!("unknown argument `{arg}`\n{USAGE}")),
        }
    }
    Ok(args)
}

fn main() -> ExitCode {
    pool::catch_quietly();
    let result = parse_args(std::env::args().skip(1)).and_then(|args| run(&args));
    // Exits also when a worker thread still runs.
    match result {
        Ok(()) => std::process::exit(0),
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &Args) -> Result<(), String> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let cache = std::env::var_os("WGSLIFT_CORPUS_DIR").map_or(dir.join("cache"), PathBuf::from);
    let sources = sources::load(&dir.join("sources.toml"), &args.only)?;
    let cores = std::thread::available_parallelism().map_or(4, usize::from);
    let jobs = args.jobs.unwrap_or(cores);
    match args.command.as_str() {
        "fetch" => fetch::fetch(&sources, &cache)?,
        "list" => list(&sources, &cache, jobs, args.files),
        "check" => check(&sources, &cache, jobs)?,
        "eval" => eval::run(
            sources,
            &cache,
            &eval::Options {
                holdout: args.holdout,
                json: args.json.clone(),
                jobs,
                reference: args.reference,
            },
        )?,
        "demand" => demand::run(sources, &cache, jobs, args.top.unwrap_or(usize::MAX)),
        "export" => {
            let out = args.out.as_deref().ok_or("`export` needs `--out`")?;
            export::run(sources, &cache, out, args.holdout, args.reference, jobs)?;
        }
        _ => return Err(USAGE.to_string()),
    }
    Ok(())
}

/// Prints the shaders of each source, and with `files` every shader.
fn list(sources: &[Source], cache: &std::path::Path, jobs: usize, files: bool) {
    let found = shaders::discover(sources, cache, jobs);
    if files {
        for s in &found.shaders {
            let (stage, defines) = (s.stage().name(), s.source.builds(&s.file).len());
            println!(
                "{} {} {} {stage} {} {defines}",
                s.source.name, s.file, s.input.entry, s.model
            );
        }
        for (source, file) in &found.without_entry {
            println!("{source} {file} - no entry point");
        }
        for (source, file) in &found.failed {
            println!("{source} {file} - not scanned");
        }
        return;
    }
    let mut head = vec![
        "source",
        "domain",
        "licence",
        "set",
        "files without entry",
        "shaders",
    ];
    head.extend(sources::Stage::ALL.map(|s| s.name()));
    let mut table = report::Table::new(&head);
    for source in sources {
        let shaders: Vec<_> = found
            .shaders
            .iter()
            .filter(|s| s.source.name == source.name)
            .collect();
        let empty = found
            .without_entry
            .iter()
            .filter(|(name, _)| *name == source.name);
        let mut row = vec![
            source.name.clone(),
            source.domain.clone(),
            source.licence.clone(),
            if source.holdout {
                "held-out"
            } else {
                "development"
            }
            .to_string(),
            empty.count().to_string(),
            shaders.len().to_string(),
        ];
        row.extend(sources::Stage::ALL.map(|stage| {
            shaders
                .iter()
                .filter(|s| s.stage() == stage)
                .count()
                .to_string()
        }));
        table.row(row);
    }
    table.print();
    println!(
        "{} files, {} shaders, {} duplicates left out, {} files not scanned",
        found.files,
        found.shaders.len(),
        found.duplicates,
        found.failed.len()
    );
}

/// Compiles the shaders with FXC and DXC and prints the ones that both reject. This
/// tests the manifest without a translation, also for the held-out sources.
fn check(sources: &[Source], cache: &std::path::Path, jobs: usize) -> Result<(), String> {
    let mut shaders = shaders::discover(sources, cache, jobs).shaders;
    shaders.retain(|s| s.stage().in_webgpu() && s.source.kind == sources::SourceKind::Git);
    let verdicts = reference::check(&shaders, cache, true, jobs)?;
    let mut table = report::Table::new(&["source", "shaders", "valid", "invalid", "unknown"]);
    for source in sources {
        let count = |verdict: Option<reference::Verdict>| {
            let own = shaders
                .iter()
                .zip(&verdicts)
                .filter(|(s, _)| s.source.name == source.name);
            own.filter(|(_, r)| verdict.is_none_or(|v| r.as_ref().is_some_and(|r| r.verdict == v)))
                .count()
                .to_string()
        };
        table.row([
            source.name.clone(),
            count(None),
            count(Some(reference::Verdict::Valid)),
            count(Some(reference::Verdict::Invalid)),
            count(Some(reference::Verdict::Unknown)),
        ]);
    }
    for (s, r) in shaders.iter().zip(&verdicts) {
        let Some(r) = r
            .as_ref()
            .filter(|r| r.verdict != reference::Verdict::Valid)
        else {
            continue;
        };
        println!(
            "{} {} {} {}",
            s.source.name,
            s.file,
            s.input.entry,
            s.stage().name()
        );
        for error in &r.errors {
            println!("    {error}");
        }
    }
    println!();
    table.print();
    Ok(())
}
