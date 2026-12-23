//! The `conformance` command: runs case files, shows one case in detail, or looks for
//! failures with random programs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use conformance::case::{Case, Reference};
use conformance::compare::{Difference, Tensor};
use conformance::directive::{self, parse_references};
use conformance::engine::{Engine, Options};
use conformance::fuzz::{Fault, Fuzz, group};
use conformance::pool::{Pool, run_worker};
use conformance::report::{Backend, Class, Pair, Report, Target};
use conformance::tree::Target as Language;

const USAGE: &str = "\
usage: conformance run <file or folder>... [options]
       conformance show <file> [options]
       conformance fuzz [options]

options:
  --reference <list>  d3d9, d3d11, d3d12 in place of the references in the case
  --backend <list>    vulkan, dx12, metal, or none; the default is vulkan,dx12
  --filter <text>     only cases with this text in the name, not for `fuzz`
  --json <file>       write every report as JSON
  --jobs <n>          worker processes; the default is 4
  --timeout <s>       seconds for one case; the default is 30, or 5 for `fuzz`
  --images <folder>   write PNG images and error heatmaps of the pixel cases
  --warp              the software adapter of Windows in place of the GPU; the
                      default backend is dx12 then
  --integrated        run the WGSL on the GPU of the processor, to tell a driver
                      from naga
  --verbose           print the matches too

options of fuzz:
  --seed <n>          the first seed; the default is 0
  --count <n>         the programs to run; the default is 1000
  --dialect <name>    modern, d3d9 or compute; the default is modern
  --approximate       also functions that a GPU approximates, with tolerances
  --reduce            make every failure small, and group them by shape
  --out <folder>      write a case file for each group

exit code: 1 after a Mismatch or WgslInvalid, 3 after an ExecutionError or a
Timeout, 2 for wrong arguments, else 0. Unsupported is not a success: see the table.
A failure of a reference only does not count in `fuzz`.";

#[derive(PartialEq)]
enum Command {
    Run,
    Show,
    Fuzz,
}

struct Args {
    command: Command,
    paths: Vec<PathBuf>,
    options: Options,
    filter: String,
    json: Option<PathBuf>,
    jobs: usize,
    timeout: Option<Duration>,
    verbose: bool,
    seed: u64,
    count: u64,
    dialect: String,
    approximate: bool,
    reduce: bool,
    out: Option<PathBuf>,
}

fn parse_args(mut it: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut args = Args {
        command: match it.next().as_deref() {
            Some("run") => Command::Run,
            Some("show") => Command::Show,
            Some("fuzz") => Command::Fuzz,
            _ => return Err("the first argument is `run`, `show` or `fuzz`".to_string()),
        },
        paths: Vec::new(),
        options: Options::default(),
        filter: String::new(),
        json: None,
        jobs: 4,
        timeout: None,
        verbose: false,
        seed: 0,
        count: 1000,
        dialect: "modern".to_string(),
        approximate: false,
        reduce: false,
        out: None,
    };
    let fuzz = args.command == Command::Fuzz;
    let mut backends = None;
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or(format!("`{arg}` needs a value"));
        let number = |text: String| {
            text.parse::<u32>()
                .map_err(|_| format!("`{text}` is not a number"))
        };
        match arg.as_str() {
            "--reference" => args.options.references = Some(parse_references(&value()?)?),
            "--backend" => {
                let list = value()?
                    .split(',')
                    .filter(|name| *name != "none")
                    .map(|name| match name {
                        "vulkan" => Ok(Backend::Vulkan),
                        "dx12" => Ok(Backend::Dx12),
                        "metal" => Ok(Backend::Metal),
                        _ => Err(format!("unknown backend `{name}`")),
                    })
                    .collect::<Result<_, _>>()?;
                backends = Some(list);
            }
            "--filter" if !fuzz => args.filter = value()?,
            "--json" => args.json = Some(value()?.into()),
            "--jobs" => args.jobs = number(value()?)?.max(1) as usize,
            "--timeout" => {
                args.timeout = Some(Duration::from_secs(number(value()?)?.max(1).into()));
            }
            "--images" => args.options.images = Some(value()?.into()),
            "--warp" => args.options.warp = true,
            "--integrated" => args.options.integrated = true,
            "--verbose" => args.verbose = true,
            "--seed" if fuzz => args.seed = number(value()?)?.into(),
            "--count" if fuzz => args.count = number(value()?)?.into(),
            "--dialect" if fuzz => args.dialect = value()?,
            "--approximate" if fuzz => args.approximate = true,
            "--reduce" if fuzz => args.reduce = true,
            "--out" if fuzz => args.out = Some(value()?.into()),
            _ if arg.starts_with('-') || fuzz => return Err(format!("unknown argument `{arg}`")),
            _ => args.paths.push(arg.into()),
        }
    }
    if args.paths.is_empty() && !fuzz {
        return Err("no case".to_string());
    }
    if let Some(backends) = backends {
        args.options.backends = backends;
    } else if args.options.warp {
        // Windows has no software adapter for Vulkan.
        args.options.backends = vec![Backend::Dx12];
    }
    Ok(args)
}

/// Adds the `.hlsl` files below `path`, with names relative to `root`.
fn collect(path: &Path, root: &Path, files: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    if !path.is_dir() {
        let name = path.strip_prefix(root).unwrap_or(path);
        let name = name.display().to_string().replace('\\', "/");
        files.push((name, path.to_path_buf()));
        return Ok(());
    }
    let error = |e| format!("cannot read {}: {e}", path.display());
    let mut entries: Vec<_> = std::fs::read_dir(path)
        .map_err(error)?
        .map(|entry| Ok(entry.map_err(error)?.path()))
        .collect::<Result<_, String>>()?;
    entries.sort();
    for entry in entries {
        if entry.is_dir() || entry.extension().is_some_and(|e| e == "hlsl") {
            collect(&entry, root, files)?;
        }
    }
    Ok(())
}

fn difference(d: &Difference) -> String {
    let ulp = d.ulp.map_or(String::new(), |n| format!(", {n} ulp"));
    format!(
        "{}: {} and {} (0x{:08x}, 0x{:08x}{ulp})",
        d.place, d.left, d.right, d.left_bits, d.right_bits
    )
}

/// Prints the pairs of a case. Pairs that failed with one message share it.
fn print_report(report: &Report, verbose: bool) {
    let mut printed: Vec<&Pair> = Vec::new();
    for pair in &report.pairs {
        let same = |other: &&Pair| {
            other.comparison.is_none()
                && pair.comparison.is_none()
                && (other.class, &other.detail) == (pair.class, &pair.detail)
        };
        if (pair.class == Class::Match && !verbose) || printed.iter().any(&same) {
            continue;
        }
        printed.push(pair);
        let group = report
            .pairs
            .iter()
            .filter(|other| std::ptr::eq(*other, pair) || same(other));
        let names: Vec<String> = group.map(|p| format!("{} - {}", p.left, p.right)).collect();
        println!("{} {}: {}", pair.class, report.name, names.join(", "));
        if let Some(c) = &pair.comparison {
            println!(
                "    {} of {} values outside the tolerance, {} with other bits, \
                 max {} ulp, max error {:e}, mean error {:e}, {} finite on one side only",
                c.failed, c.compared, c.different, c.max_ulp, c.max_abs, c.mean_abs, c.non_finite
            );
            for d in c.first.iter().take(8) {
                println!("    {}", difference(d));
            }
        }
        for line in pair.detail.lines() {
            println!("    {line}");
        }
    }
}

/// Prints one row for each pair of targets and one column for each class.
fn print_table(counts: &BTreeMap<String, BTreeMap<Class, usize>>) {
    print!("{:24}", "");
    for class in Class::ALL {
        print!(" {:>16}", class.to_string());
    }
    println!();
    for (pair, classes) in counts {
        print!("{pair:24}");
        for class in Class::ALL {
            print!(" {:>16}", classes.get(&class).copied().unwrap_or(0));
        }
        println!();
    }
}

fn run(args: &Args) -> Result<ExitCode, String> {
    let mut files = Vec::new();
    for path in &args.paths {
        let root = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        collect(path, root, &mut files)?;
    }
    files.retain(|(name, _)| name.contains(&args.filter));
    if files.is_empty() {
        return Err("no case has this name".to_string());
    }
    let start = Instant::now();
    let mut reports: Vec<Report> = Vec::new();
    let mut cases = Vec::new();
    for (name, path) in &files {
        match directive::load(path, name) {
            Ok(case) => cases.push(case),
            Err(e) => {
                let targets = [Target::Wgpu(Backend::Vulkan)];
                reports.push(Report::failed(name, Class::ExecutionError, e, &targets));
            }
        }
    }
    for report in &reports {
        print_report(report, args.verbose);
    }
    let pool = Pool {
        jobs: args.jobs.min(cases.len().max(1)),
        timeout: args.timeout.unwrap_or(Duration::from_secs(30)),
        options: args.options.clone(),
    };
    pool.run(cases.into_iter(), |report| {
        print_report(&report, args.verbose);
        reports.push(report);
    });
    reports.sort_by(|a, b| a.name.cmp(&b.name));

    let mut counts: BTreeMap<String, BTreeMap<Class, usize>> = BTreeMap::new();
    for pair in reports.iter().flat_map(|r| &r.pairs) {
        let row = counts
            .entry(format!("{} - {}", pair.left, pair.right))
            .or_default();
        *row.entry(pair.class).or_default() += 1;
    }
    println!();
    print_table(&counts);
    let seconds = start.elapsed().as_secs_f64();
    println!(
        "{} cases in {seconds:.1} s ({:.1} cases/s)",
        reports.len(),
        reports.len() as f64 / seconds
    );
    write_json(args, &reports)?;
    Ok(exit_code(&reports.iter().collect::<Vec<_>>()))
}

fn write_json(args: &Args, reports: &[Report]) -> Result<(), String> {
    let Some(file) = &args.json else {
        return Ok(());
    };
    let text = serde_json::to_string_pretty(reports).expect("a report is JSON");
    std::fs::write(file, text).map_err(|e| format!("cannot write {}: {e}", file.display()))
}

fn exit_code(reports: &[&Report]) -> ExitCode {
    let any = |classes: &[Class]| reports.iter().any(|r| r.has(classes));
    if any(&[Class::Mismatch, Class::WgslInvalid]) {
        ExitCode::from(1)
    } else if any(&[Class::ExecutionError, Class::Timeout]) {
        ExitCode::from(3)
    } else {
        ExitCode::SUCCESS
    }
}

/// The programs that `fuzz` runs, and how.
fn plan(args: &Args) -> Result<(Fuzz, Vec<u64>), String> {
    let targets = match args.dialect.as_str() {
        "d3d9" => vec![Language::D3d9],
        "compute" => vec![Language::Compute],
        "modern" => vec![Language::Hlsl2018, Language::Hlsl2021],
        other => return Err(format!("unknown dialect `{other}`")),
    };
    let all = [Reference::D3d9, Reference::D3d11, Reference::D3d12];
    let fits = |r: &Reference| targets.iter().any(|t| t.references().contains(r));
    let references = match args.options.references.clone() {
        Some(list) => list,
        None => all.into_iter().filter(fits).collect(),
    };
    if let Some(other) = references.iter().find(|r| !fits(r)) {
        let (dialect, other) = (&args.dialect, Target::Reference(*other));
        return Err(format!("`{other}` does not run the dialect `{dialect}`"));
    }
    let fuzz = Fuzz {
        targets,
        references,
        approximate: args.approximate,
        reduce: args.reduce,
        pool: Pool {
            jobs: args.jobs,
            timeout: args.timeout.unwrap_or(Duration::from_secs(5)),
            options: Options {
                references: None,
                // The fault is in the values of every place.
                keep: usize::MAX,
                ..args.options.clone()
            },
        },
    };
    let seeds: Vec<u64> = (args.seed..args.seed + args.count)
        .filter(|seed| fuzz.compares(*seed))
        .collect();
    match seeds.is_empty() {
        true => Err("no program has two sides to compare".to_string()),
        false => Ok((fuzz, seeds)),
    }
}

fn fuzz(args: &Args) -> Result<ExitCode, String> {
    let (fuzz, seeds) = plan(args)?;
    let count = seeds.len();
    let start = Instant::now();
    let mut findings = Vec::new();
    let mut reports = Vec::new();
    let mut matches = 0;
    fuzz.run(seeds.into_iter(), |report, found| {
        matches += usize::from(found.is_empty());
        if args.verbose || !found.is_empty() {
            print_report(&report, args.verbose);
        }
        findings.extend(found);
        if args.json.is_some() {
            reports.push(report);
        }
    });
    let groups = group(&fuzz, &findings);
    println!("\n{:>6}  {:9}  {:24}  failure", "count", "fault", "seeds");
    for (i, g) in groups.iter().enumerate() {
        let seeds: Vec<String> = g.seeds.iter().take(3).map(u64::to_string).collect();
        let (seeds, fault) = (seeds.join(" "), format!("{:?}", g.kind.fault));
        let (size, text) = (g.seeds.len(), &g.kind.text);
        println!("{size:>6}  {fault:9}  {seeds:24}  {text} {}", g.shape);
        if let Some(folder) = &args.out {
            let file = folder.join(format!("{i:03}-{}.hlsl", g.case.name));
            std::fs::create_dir_all(folder)
                .and_then(|()| std::fs::write(&file, directive::write(&g.case)))
                .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
        }
    }
    let seconds = start.elapsed().as_secs_f64();
    println!(
        "{count} programs in {seconds:.1} s ({:.1} programs/s), {matches} match everywhere",
        count as f64 / seconds
    );
    let skipped = args.count - count as u64;
    if skipped > 0 {
        println!("{skipped} seeds left out: their language has only one of these targets");
    }
    write_json(args, &reports)?;
    let ours = findings.iter().filter(|f| f.kind.fault != Fault::Reference);
    Ok(exit_code(&ours.map(|f| &f.report).collect::<Vec<_>>()))
}

fn print_tensor(tensor: &Tensor) {
    let size = tensor.element.len();
    let elements = tensor.words.chunks(size);
    println!("{} ({} elements)", tensor.name, elements.len());
    for (i, element) in elements.enumerate().take(16) {
        let words = element.iter().zip(&tensor.element);
        let words: Vec<String> = words.map(|(w, s)| s.show(*w)).collect();
        let place = tensor.place(i * size);
        let place = place.split('.').next().unwrap_or_default();
        println!("  {place}: {}", words.join(" "));
    }
}

fn show(args: &Args) -> Result<ExitCode, String> {
    let mut failed = false;
    let mut engine = Engine::new(args.options.clone());
    for path in &args.paths {
        let name = path.file_name().map(|n| n.to_string_lossy());
        let case: Case = directive::load(path, &name.unwrap_or_default())?;
        let outputs = engine.outputs(&case);
        match &outputs.program {
            Ok(program) => {
                println!("== WGSL\n{}", program.wgsl);
                if !program.diagnostics.is_empty() {
                    println!("== diagnostics\n{}", program.diagnostics);
                }
            }
            Err(e) => println!("== {}\n{}", e.class, e.detail),
        }
        for (target, run) in &outputs.runs {
            println!("== {target}");
            match run {
                Ok(tensors) => tensors.iter().for_each(print_tensor),
                Err(e) => println!("{}: {}", e.class, e.detail),
            }
        }
        println!("== comparison");
        let report = engine.run(&case);
        print_report(&report, true);
        failed |= report.is_failure();
    }
    Ok(ExitCode::from(u8::from(failed)))
}

fn main() -> ExitCode {
    run_worker();
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("conformance: {message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let result = match args.command {
        Command::Run => run(&args),
        Command::Show => show(&args),
        Command::Fuzz => fuzz(&args),
    };
    result.unwrap_or_else(|message| {
        eprintln!("conformance: {message}");
        ExitCode::from(2)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Args, String> {
        parse_args(line.split(' ').map(str::to_string))
    }

    #[test]
    fn an_option_of_another_command_is_an_error() {
        assert!(parse("fuzz --seed 1 --json a.json --jobs 2").is_ok());
        assert!(parse("run cases --filter a --json a.json").is_ok());
        for line in [
            "fuzz cases",
            "fuzz --filter a",
            "run cases --seed 1",
            "run cases --reduce",
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
    }

    #[test]
    fn a_run_without_two_sides_is_an_error() {
        for line in [
            "fuzz --dialect d3d9 --reference d3d11",
            "fuzz --reference d3d9",
            "fuzz --dialect d3d9 --backend none",
            "fuzz --reference d3d12 --backend none",
        ] {
            assert!(
                plan(&parse(line).expect("valid arguments")).is_err(),
                "{line}"
            );
        }
    }
}
