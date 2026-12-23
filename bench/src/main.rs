//! Compares wgslift with other ways to turn HLSL into WGSL. See README.md.

mod chart;
mod coverage;
mod execute;
mod gpu;
mod inproc;
mod log;
mod quiet;
mod report;
mod shaders;
mod speed;
mod stats;
mod tools;
mod totals;

use std::path::PathBuf;
use std::process::ExitCode;

use tools::Tools;

const USAGE: &str = "\
usage: bench check
       bench coverage --shaders <file> --results <folder> [--jobs <n>] [--only <pipeline>]...
                      [--limit <n>]
       bench speed    --shaders <file> --results <folder> [--table <name>]... [--limit <n>]
                      [--rounds <n>] [--seed <n>] [--busy]
       bench execute  --results <folder> [--cases <folder>] [--backend dx12|vulkan] [--warp]
       bench gpu      --results <folder> --table create|run [--shaders <file>] [--limit <n>]
                      [--rounds <n>] [--backend dx12-dxc|dx12-fxc|vulkan] [--warp] [--busy]
       bench report   --results <folder> [--document <file>]

  --shaders <file>    shaders.jsonl of `corpus export`; a held-out set prints totals only
  --results <folder>  the results; a run that stopped goes on from there
  --table <name>      speed: process, batch, start or pipeline; all of them without the option
                      gpu: create (pipeline objects) or run (three shaders on the card)
  --limit <n>         coverage: only the first shaders; speed: the most shaders of a set (200);
                      gpu: the most shaders of `create` (20)
  --rounds <n>        the same number of rounds for every table, for a short trial
  --seed <n>          another random order, with files of its own (1): a second window
  --busy              do not wait for a quiet machine; the samples are marked
  --cases <folder>    default bench/cases
  --backend <name>    where the WGSL runs, default dx12; gpu: dx12-dxc or dx12-fxc, by the
                      compiler for the HLSL of wgpu, default dx12-dxc
  --warp              the software adapter of Windows in place of the graphics card
  --document <file>   gets the tables between its markers, default ../docs/benchmarks.md; the
                      charts go to `charts`
  --wgslift <file>    the program to compare, default ../target/release/wgslift.exe
  --note <text>       about the machine, for example the graphics card and its driver

WGSLIFT_BENCH_TOOLS is the folder of the other programs, default bench/tools, and
WGSLIFT_BENCH_WORK the one for temporary files, default bench/work.";

#[derive(Debug, Default)]
struct Args {
    command: String,
    shaders: Option<PathBuf>,
    results: Option<PathBuf>,
    wgslift: Option<PathBuf>,
    note: String,
    jobs: Option<usize>,
    only: Vec<String>,
    limit: Option<usize>,
    tables: Vec<String>,
    rounds: Option<usize>,
    seed: Option<usize>,
    busy: bool,
    document: Option<PathBuf>,
    cases: Option<PathBuf>,
    backend: Option<String>,
    warp: bool,
    /// One case and its output file: `execute` starts itself with these.
    case: Option<PathBuf>,
    out: Option<PathBuf>,
}

fn parse_args(mut it: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut args = Args {
        command: it.next().ok_or(USAGE)?,
        ..Args::default()
    };
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or(format!("`{arg}` needs a value"));
        let number = |text: String| {
            text.parse::<usize>()
                .map_err(|_| format!("`{text}` is not a number"))
        };
        match arg.as_str() {
            "--shaders" => args.shaders = Some(value()?.into()),
            "--results" => args.results = Some(value()?.into()),
            "--wgslift" => args.wgslift = Some(value()?.into()),
            "--note" => args.note = value()?,
            "--jobs" => args.jobs = Some(number(value()?)?),
            "--only" => args.only.push(value()?),
            "--table" => args.tables.push(value()?),
            "--rounds" => args.rounds = Some(number(value()?)?),
            "--seed" => args.seed = Some(number(value()?)?),
            "--document" => args.document = Some(value()?.into()),
            "--cases" => args.cases = Some(value()?.into()),
            "--backend" => args.backend = Some(value()?),
            "--warp" => args.warp = true,
            "--case" => args.case = Some(value()?.into()),
            "--out" => args.out = Some(value()?.into()),
            "--busy" => args.busy = true,
            "--limit" => args.limit = Some(number(value()?)?),
            _ => return Err(format!("unknown argument `{arg}`\n{USAGE}")),
        }
    }
    Ok(args)
}

fn run(args: Args) -> Result<(), String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let folder = |variable: &str, name: &str| {
        let path = std::env::var_os(variable).map_or(root.join(name), PathBuf::from);
        std::path::absolute(path).map_err(|e| e.to_string())
    };
    let wgslift = args
        .wgslift
        .unwrap_or(root.join("../target/release/wgslift.exe"));
    let tools = Tools::load(&folder("WGSLIFT_BENCH_TOOLS", "tools")?, &wgslift)?;
    for (name, reason) in &tools.skipped {
        eprintln!("{name} is left out: {reason}");
    }
    let backend = args.backend.as_deref().unwrap_or("dx12");
    if ["execute", "case"].contains(&args.command.as_str())
        && !["dx12", "vulkan"].contains(&backend)
    {
        return Err("--backend is one of dx12, vulkan".to_string());
    }
    let results = || args.results.clone().ok_or("--results is missing");
    match args.command.as_str() {
        "check" => println!("every hash is the one in tools.toml"),
        "coverage" => coverage::run(
            &tools,
            &coverage::Options {
                shaders: args.shaders.ok_or("--shaders is missing")?,
                results: results()?,
                work: folder("WGSLIFT_BENCH_WORK", "work")?,
                jobs: args.jobs.unwrap_or(2),
                only: args.only,
                limit: args.limit,
                note: args.note,
            },
        )?,
        "speed" => speed::run(
            &tools,
            &speed::Options {
                shaders: args.shaders.ok_or("--shaders is missing")?,
                results: results()?,
                work: folder("WGSLIFT_BENCH_WORK", "work")?,
                note: args.note,
                seed: args.seed.unwrap_or(1) as u64,
                tables: args.tables,
                limit: args.limit.unwrap_or(200),
                rounds: args.rounds.map_or([10, 5, 50, 8], |n| [n; 4]),
                busy: args.busy,
            },
        )?,
        "execute" => execute::run(
            &tools,
            &execute::Options {
                cases: args.cases.unwrap_or(root.join("cases")),
                results: results()?,
                work: folder("WGSLIFT_BENCH_WORK", "work")?,
                note: args.note,
                backend: backend.to_string(),
                warp: args.warp,
                wgslift,
            },
        )?,
        "gpu" => gpu::run(
            &tools,
            &gpu::Options {
                shaders: args.shaders,
                own: root.join("../demos/shaders/compute"),
                results: results()?,
                work: folder("WGSLIFT_BENCH_WORK", "work")?,
                note: args.note,
                table: args.tables.first().cloned().unwrap_or_default(),
                backend: args.backend.unwrap_or("dx12-dxc".to_string()),
                warp: args.warp,
                busy: args.busy,
                limit: args.limit.unwrap_or(20),
                rounds: args.rounds,
            },
        )?,
        "case" => {
            let (case, out) = args.case.zip(args.out).ok_or(USAGE)?;
            let work = folder("WGSLIFT_BENCH_WORK", "work")?;
            let pipeline = args.only.first().ok_or(USAGE)?;
            let row = execute::one(&tools, &case, pipeline, backend, args.warp, &work)?;
            log::write(&out, &row)?;
        }
        "report" => {
            // Another document is a trial, which leaves the README alone.
            let readme = args.document.is_none().then(|| root.join("../README.md"));
            let document = args.document.unwrap_or(root.join("../docs/benchmarks.md"));
            let charts = root.join("charts");
            report::run(&tools, &results()?, &document, &charts, readme.as_deref())?;
        }
        _ => return Err(USAGE.to_string()),
    }
    Ok(())
}

fn main() -> ExitCode {
    match parse_args(std::env::args().skip(1)).and_then(run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
