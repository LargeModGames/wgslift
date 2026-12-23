//! Times, in tables that are never mixed: a compile in a warm process (`process`) and making
//! the compiler before it (`ready`), many threads (`batch`), the start of each program
//! (`start`) and whole pipelines in new processes (`pipeline`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Barrier;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::{GetCurrentProcess, GetSystemTimes};

use crate::coverage::{LIMIT, Row};
use crate::inproc::{Compiler, Job, Kind};
use crate::log::{Lines, Run, today};
use crate::shaders::{self, Listed, Shader};
use crate::stats::{Random, SEED};
use crate::tools::{Command, End, Files, Finished, Pipeline, Tools};
use crate::totals::{common, modern};

/// Rounds that are not recorded, at the start of the table `process`.
const WARM_UP: usize = 5;
/// How often each compiler is made in `ready`. The first time also loads its library.
const READY: usize = 5;
/// The threads of the table `batch`.
pub const THREADS: [usize; 3] = [1, 4, 8];
/// Starts of each program in one round of the table `start`.
const STARTS: usize = 10;
/// The shortest sample of the table `batch`: the set runs as often as this needs.
const BATCH: Duration = Duration::from_secs(1);
/// The part of the processor time that others may use.
const BUSY: f64 = 0.05;
const PATIENCE: Duration = Duration::from_secs(600);
const TOO_BUSY: &str = "the computer is busy: close other programs and start again";
const STACK: usize = 64 << 20;

pub struct Options {
    pub shaders: PathBuf,
    pub results: PathBuf,
    pub work: PathBuf,
    pub note: String,
    /// Of the random order, and the name of the files.
    pub seed: u64,
    /// The tables to measure, all when it is empty.
    pub tables: Vec<String>,
    /// The most shaders for each set of `process` and `batch`.
    pub limit: usize,
    /// Rounds of `process`, `batch` and `pipeline`, and the starts of `start`.
    pub rounds: [usize; 4],
    /// Measures on a busy machine too, only to try the program. The report says so.
    pub busy: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sample {
    pub table: String,
    pub tool: String,
    /// The hash of the shader, or the number of threads in `batch`.
    pub shader: String,
    pub round: usize,
    pub ns: u64,
    /// The largest working set of the processes, in bytes.
    #[serde(default)]
    pub peak: usize,
    /// The shaders that one sample compiles.
    pub count: usize,
    /// The part of the processor time that other programs used during the round.
    pub others: f64,
    /// They used little before the round and during it.
    pub quiet: bool,
}

impl Sample {
    fn new(table: &str, tool: &str, shader: &str, round: usize, time: Duration) -> Sample {
        Sample {
            table: table.into(),
            tool: tool.into(),
            shader: shader.into(),
            round,
            ns: time.as_nanos() as u64,
            peak: 0,
            count: 1,
            others: 0.0,
            quiet: true,
        }
    }
}

/// Shaders that some pipelines translate with their strict flags.
#[derive(Debug, Serialize, Deserialize)]
pub struct Set {
    pub pipelines: Vec<String>,
    pub ids: Vec<String>,
    /// How many such shaders there are. `ids` is a choice of them.
    pub of: usize,
}

/// One measurement: `speed-<seed>.json`, with its samples in `speed-<seed>.jsonl`.
#[derive(Debug, Serialize, Deserialize)]
pub struct Window {
    pub seed: u64,
    pub date: String,
    /// The power plan and the graphics card.
    pub note: String,
    /// Rounds of the table `process` that are not recorded.
    pub warm_up: usize,
    /// Of the table `process`: a common set for all tools, and one for each of `PAIRS`, so
    /// that the weakest tool does not shrink the others.
    pub all: Set,
    pub pairs: Vec<Set>,
    /// Of the table `pipeline`, common to every pipeline.
    pub pipeline: Set,
}

pub const PAIRS: [(&str, &[Kind]); 3] = [
    ("slang", &[Kind::Wgslift, Kind::Slang]),
    (
        "dxc-tint",
        &[Kind::Wgslift, Kind::DxcO3, Kind::DxcOd, Kind::DxcOdVd],
    ),
    (
        "dxc-naga",
        &[Kind::Wgslift, Kind::WgsliftNaga, Kind::DxcNaga],
    ),
];

/// The pipelines that have a compiler inside this process.
pub const TIMED: [&str; 4] = ["wgslift", "slang", "dxc-tint", "dxc-naga"];

struct Bench<'a> {
    tools: &'a Tools,
    options: &'a Options,
    shaders: HashMap<String, Shader>,
    sets: Window,
    done: HashSet<(String, String, String, usize)>,
    /// The size of the strict output of each program, by pipeline and shader.
    sizes: HashMap<(String, String), usize>,
    log: Lines,
    /// The processor time of the programs that this one started, in units of 100 ns.
    children: AtomicU64,
}

pub fn run(tools: &Tools, options: &Options) -> Result<(), String> {
    if options.note.is_empty() && !options.busy {
        return Err("name the power plan and the graphics card with --note".to_string());
    }
    Run::open(&options.results, tools, "")?;
    let file = options.results.join("shaders.jsonl");
    let listed: Vec<Listed> = shaders::listed(&file, &tools.manifest.family)?;
    let languages = shaders::by_id(&listed);
    let mut shaders = HashMap::new();
    for mut shader in shaders::read(&options.shaders, &tools.manifest.project)? {
        if let Some(listed) = languages.get(shader.id.as_str()) {
            shader.language = listed.language.clone();
            shaders.insert(shader.id.clone(), shader);
        }
    }
    let rows: Vec<Row> = shaders::lines(&options.results.join("coverage.jsonl"))?;
    let names: Vec<&str> = tools.pipelines().map(|p| p.name.as_str()).collect();
    let modern = modern(&rows, &listed);
    // The identifiers are hashes, so the first ones are a random choice.
    let set = |pipelines: &[&str], choose: &dyn Fn(&[String]) -> Vec<String>| {
        let ids = common(&modern, pipelines);
        Set {
            pipelines: pipelines.iter().map(|p| p.to_string()).collect(),
            ids: choose(&ids),
            of: ids.len(),
        }
    };
    let first = |ids: &[String]| ids.iter().take(options.limit).cloned().collect();
    let sets = Window {
        seed: options.seed,
        date: today(),
        note: options.note.clone(),
        warm_up: WARM_UP,
        all: set(&TIMED, &first),
        pairs: PAIRS
            .iter()
            .map(|(name, _)| set(&["wgslift", name], &first))
            .collect(),
        pipeline: set(&names, &|ids| spread(ids, &shaders)),
    };
    let file = |end: &str| {
        let name = format!("speed-{}.{end}", options.seed);
        options.results.join(name)
    };
    if !file("json").is_file() {
        crate::log::write(&file("json"), &sets)?;
    }
    let file = file("jsonl");
    let done = match file.is_file() {
        true => shaders::lines::<Sample>(&file)?
            .into_iter()
            .map(|s| (s.table, s.tool, s.shader, s.round))
            .collect(),
        false => HashSet::new(),
    };
    let bench = Bench {
        tools,
        options,
        shaders,
        sets,
        done,
        sizes: rows
            .into_iter()
            .map(|r| ((r.tool, r.id), r.steps[0].wgsl_bytes))
            .collect(),
        log: Lines::open(file)?,
        children: AtomicU64::new(0),
    };
    let wants = |t: &str| options.tables.is_empty() || options.tables.iter().any(|x| x == t);
    if wants("process") {
        // A deep shader needs a big stack in wgslift, as in its command line.
        std::thread::scope(|scope| {
            let thread = std::thread::Builder::new().stack_size(STACK);
            let thread = thread.spawn_scoped(scope, || bench.process());
            thread.expect("start a thread").join().expect("no panic")
        })?;
    }
    if wants("batch") {
        bench.batch()?;
    }
    if wants("start") {
        bench.start()?;
    }
    if wants("pipeline") {
        bench.pipeline()?;
    }
    Ok(())
}

/// 20 shaders of each stage, at even steps of the size after the preprocessor.
fn spread(ids: &[String], shaders: &HashMap<String, Shader>) -> Vec<String> {
    let mut out = Vec::new();
    for stage in ["vertex", "pixel", "compute"] {
        let mut own: Vec<&Shader> = ids
            .iter()
            .filter_map(|id| shaders.get(id))
            .filter(|s| s.stage == stage)
            .collect();
        own.sort_by_key(|s| (s.expanded_bytes, s.id.clone()));
        let n = own.len().min(20);
        out.extend((0..n).map(|i| own[(2 * i + 1) * own.len() / (2 * n)].id.clone()));
    }
    out
}

impl Bench<'_> {
    fn random(&self, round: usize) -> Random {
        Random(SEED + 1000 * self.options.seed + round as u64)
    }

    fn is_done(&self, table: &str, tool: &str, shader: &str, round: usize) -> bool {
        let key = (table.into(), tool.into(), shader.into(), round);
        self.done.contains(&key)
    }

    fn process(&self) -> Result<(), String> {
        let mut wanted: BTreeSet<(Kind, &str)> = BTreeSet::new();
        for kind in Kind::ALL {
            wanted.extend(self.sets.all.ids.iter().map(|id| (kind, id.as_str())));
        }
        for (set, (_, kinds)) in self.sets.pairs.iter().zip(PAIRS) {
            for kind in kinds {
                wanted.extend(set.ids.iter().map(|id| (*kind, id.as_str())));
            }
        }
        // The first load is not a test of the disk or of a virus scanner.
        for (tool, library) in [("slangc", "slang-compiler.dll"), ("dxc", "dxcompiler.dll")] {
            let program = self.tools.program(tool).ok_or("a compiler is missing")?;
            std::fs::read(program.with_file_name(library))
                .map_err(|e| format!("{library}: {e}"))?;
        }
        let mut compilers = HashMap::new();
        for kind in Kind::ALL {
            // wgslift and naga are a part of this program, and DXC is one library.
            let library = match kind {
                Kind::Slang => Some("Slang"),
                Kind::DxcO3 => Some("DXC"),
                _ => None,
            };
            for round in 0..READY {
                let quiet = library.is_none() || self.quiet()?;
                let start = Instant::now();
                let compiler = Compiler::new(self.tools, kind)?;
                let time = start.elapsed();
                compilers.insert(kind.name(), compiler);
                let Some(name) = library else { break };
                if !self.is_done("ready", name, "", round) {
                    self.log.add(&Sample {
                        quiet,
                        ..Sample::new("ready", name, "", round, time)
                    })?;
                }
            }
        }
        let mut jobs = Vec::new();
        for (kind, id) in wanted {
            jobs.push((kind, id, Job::new(self.tools, kind, &self.shaders[id])?));
        }
        for round in 0..WARM_UP {
            self.random(round).shuffle(&mut jobs);
            for (kind, id, job) in &jobs {
                let size = compilers[kind.name()].run(job);
                let size = size.map_err(|e| format!("{} {id}: {e}", kind.name()))?;
                // The library has to do the same work as the program.
                let bytes = self.sizes[&(kind.pipeline().into(), id.to_string())];
                if kind.is_whole() && bytes != size {
                    let name = kind.name();
                    return Err(format!(
                        "{name} {id}: {size} bytes here, {bytes} from the program"
                    ));
                }
            }
            eprintln!("process: warm-up {} done", round + 1);
        }
        for round in 0..self.options.rounds[0] {
            self.random(WARM_UP + round).shuffle(&mut jobs);
            let open = |(kind, id, _): &&(Kind, &str, Job)| {
                !self.is_done("process", kind.name(), id, round)
            };
            let open: Vec<_> = jobs.iter().filter(open).collect();
            self.round(open.len(), || {
                let mut samples = Vec::new();
                for (kind, id, job) in &open {
                    let start = Instant::now();
                    let size = compilers[kind.name()].run(job);
                    let time = start.elapsed();
                    size.map_err(|e| format!("{} {id}: {e}", kind.name()))?;
                    samples.push(Sample::new("process", kind.name(), id, round, time));
                }
                Ok(samples)
            })?;
            eprintln!("process: round {} done", round + 1);
        }
        Ok(())
    }

    /// All shaders of the common set on several threads. Each thread has its own compiler,
    /// which is made before the clock starts.
    fn batch(&self) -> Result<(), String> {
        let kinds = [Kind::Wgslift, Kind::Slang, Kind::DxcO3, Kind::DxcNaga];
        // How often the set runs in one sample, from a first run that does not count.
        let mut runs: Vec<(Kind, usize, usize)> = Vec::new();
        for kind in kinds {
            for threads in THREADS {
                let time = self.threads(kind, threads, 1)?;
                let times = (BATCH.as_secs_f64() / time.as_secs_f64()).ceil();
                runs.push((kind, threads, times as usize));
            }
        }
        for round in 0..self.options.rounds[1] {
            self.random(round).shuffle(&mut runs);
            for (kind, threads, times) in &runs {
                let shader = threads.to_string();
                let open = !self.is_done("batch", kind.name(), &shader, round);
                self.round(usize::from(open), || {
                    let time = self.threads(*kind, *threads, *times)?;
                    Ok(vec![Sample {
                        count: times * self.sets.all.ids.len(),
                        ..Sample::new("batch", kind.name(), &shader, round, time)
                    }])
                })?;
            }
        }
        Ok(())
    }

    /// The time in which `threads` threads compile the set `times` times.
    fn threads(&self, kind: Kind, threads: usize, times: usize) -> Result<Duration, String> {
        let mut jobs = Vec::new();
        for id in &self.sets.all.ids {
            jobs.push(Job::new(self.tools, kind, &self.shaders[id])?);
        }
        let next = AtomicUsize::new(0);
        let ready = Barrier::new(threads + 1);
        let done = Barrier::new(threads + 1);
        let work = || {
            let compiler = Compiler::new(self.tools, kind);
            // The first compile of a thread fills the caches of the compiler.
            if let (Ok(compiler), Some(job)) = (&compiler, jobs.first()) {
                let _ = compiler.run(job);
            }
            ready.wait();
            let result = compiler
                .as_ref()
                .map_err(String::clone)
                .and_then(|compiler| {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= times * jobs.len() {
                            return Ok(());
                        }
                        compiler.run(&jobs[i % jobs.len()])?;
                    }
                });
            // The end of the compiler is not in the time.
            done.wait();
            result
        };
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..threads)
                .map(|_| {
                    let thread = std::thread::Builder::new().stack_size(STACK);
                    thread.spawn_scoped(scope, work).expect("start a thread")
                })
                .collect();
            ready.wait();
            let start = Instant::now();
            done.wait();
            let time = start.elapsed();
            for handle in handles {
                handle.join().expect("no panic")?;
            }
            Ok(time)
        })
    }

    /// Every program with the smallest pixel shader.
    fn start(&self) -> Result<(), String> {
        let files = Files::new(self.options.work.join("start"))?;
        let shader = Shader::trivial(&files.dir)?;
        // The converters read the SPIR-V that DXC makes here.
        let mut runs: Vec<(&str, &Command, &str)> = Vec::new();
        for pipeline in self.tools.pipelines() {
            for command in &pipeline.command {
                if runs.iter().all(|r| r.0 != command.tool) {
                    runs.push((&command.tool, command, &pipeline.step[0].more));
                }
            }
        }
        if let Some((_, dxc, more)) = runs.iter().find(|r| r.0 == "dxc") {
            self.tools.run(dxc, &shader, more, &files, LIMIT)?;
        }
        let all = self.options.rounds[2];
        for first in (0..all).step_by(STARTS) {
            let mut open = Vec::new();
            for round in first..all.min(first + STARTS) {
                self.random(round).shuffle(&mut runs);
                let new = runs
                    .iter()
                    .filter(|r| !self.is_done("start", r.0, "", round));
                open.extend(new.map(|r| (round, *r)));
            }
            self.round(open.len(), || {
                let mut samples = Vec::new();
                for (round, (tool, command, more)) in &open {
                    let done = self.run_program(command, &shader, more, &files)?;
                    if done.end != End::Success {
                        return Err(format!("{tool} fails on the smallest shader"));
                    }
                    samples.push(Sample {
                        peak: done.peak,
                        ..Sample::new("start", tool, "", *round, done.time)
                    });
                }
                Ok(samples)
            })?;
        }
        Ok(())
    }

    fn run_program(
        &self,
        command: &Command,
        shader: &Shader,
        more: &str,
        files: &Files,
    ) -> Result<Finished, String> {
        let done = self.tools.run(command, shader, more, files, LIMIT)?;
        self.children.fetch_add(done.processor, Ordering::Relaxed);
        Ok(done)
    }

    /// From the HLSL file to the WGSL file, with new processes.
    fn pipeline(&self) -> Result<(), String> {
        let files = Files::new(self.options.work.join("pipeline"))?;
        let mut runs = Vec::new();
        for id in &self.sets.pipeline.ids {
            runs.extend(self.tools.pipelines().map(|p| (p, &self.shaders[id])));
        }
        for round in 0..self.options.rounds[3] {
            self.random(round).shuffle(&mut runs);
            let open =
                |(p, s): &&(&Pipeline, &Shader)| !self.is_done("pipeline", &p.name, &s.id, round);
            let open: Vec<_> = runs.iter().filter(open).collect();
            self.round(open.len(), || {
                let mut samples = Vec::new();
                for (pipeline, shader) in &open {
                    files.clear();
                    let (mut time, mut peak) = (Duration::ZERO, 0);
                    for command in &pipeline.command {
                        let more = &pipeline.step[0].more;
                        let done = self.run_program(command, shader, more, &files)?;
                        if done.end != End::Success {
                            return Err(format!("{} fails on {}", pipeline.name, shader.id));
                        }
                        time += done.time;
                        peak = peak.max(done.peak);
                    }
                    samples.push(Sample {
                        peak,
                        ..Sample::new("pipeline", &pipeline.name, &shader.id, round, time)
                    });
                }
                Ok(samples)
            })?;
            eprintln!("pipeline: round {} done", round + 1);
        }
        Ok(())
    }

    /// Measures one round of `open` samples on a quiet machine. When other programs were busy
    /// during the round, all of it is thrown away and measured again.
    fn round(
        &self,
        open: usize,
        mut measure: impl FnMut() -> Result<Vec<Sample>, String>,
    ) -> Result<(), String> {
        let start = Instant::now();
        if open == 0 {
            return Ok(());
        }
        loop {
            let before = self.quiet()?;
            self.children.store(0, Ordering::Relaxed);
            let (load, own) = (processor_times(), own_time());
            let samples = measure()?;
            let after = processor_times();
            let (idle, all) = (after.0 - load.0, (after.1 - load.1).max(1));
            let own = own_time() - own + self.children.load(Ordering::Relaxed);
            let others = all.saturating_sub(idle + own) as f64 / all as f64;
            let quiet = before && others <= BUSY;
            if quiet || self.options.busy {
                for sample in samples {
                    self.log.add(&Sample {
                        others,
                        quiet,
                        ..sample
                    })?;
                }
                return Ok(());
            }
            eprintln!("others used {:.0} %: again", 100.0 * others);
            if start.elapsed() > PATIENCE {
                return Err(TOO_BUSY.to_string());
            }
        }
    }

    /// Waits until the other programs of the computer are idle for a second.
    fn quiet(&self) -> Result<bool, String> {
        let start = Instant::now();
        loop {
            let before = processor_times();
            std::thread::sleep(Duration::from_secs(1));
            let after = processor_times();
            let (idle, all) = (after.0 - before.0, after.1 - before.1);
            if 1.0 - idle as f64 / all.max(1) as f64 <= BUSY {
                return Ok(true);
            }
            if self.options.busy {
                return Ok(false);
            }
            if start.elapsed() > PATIENCE {
                return Err(TOO_BUSY.to_string());
            }
        }
    }
}

/// The idle time and the whole time of all processors since the start of the system.
fn processor_times() -> (u64, u64) {
    let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
    // SAFETY: the call fills the three values.
    let _ = unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) };
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    // The kernel time holds the idle time.
    (ticks(idle), ticks(kernel) + ticks(user))
}

/// The processor time of this process.
fn own_time() -> u64 {
    // SAFETY: the handle of the own process is always valid.
    crate::tools::processor_time(unsafe { GetCurrentProcess() })
}
