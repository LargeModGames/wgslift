//! Times, in tables that are never mixed: a compile in a warm process (`process`) and making
//! the compiler before it (`ready`), many threads (`batch`), the start of each program
//! (`start`) and whole pipelines in new processes (`pipeline`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Barrier;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::GetSystemTimes;

use crate::coverage::{LIMIT, Row};
use crate::inproc::{Compiler, Job, Kind};
use crate::log::{Lines, Run};
use crate::shaders::{self, Listed, Shader};
use crate::stats::{Random, SEED};
use crate::tools::{Command, End, Files, Tools};
use crate::totals::common;

/// Rounds that are not recorded, at the start of the table `process`.
const WARM_UP: usize = 5;
/// How often each compiler is made in `ready`. The first time also loads its library.
const READY: usize = 5;
/// The threads of the table `batch`.
pub const THREADS: [usize; 3] = [1, 4, 8];
/// The part of the processor time that others may use.
const BUSY: f64 = 0.05;
const PATIENCE: Duration = Duration::from_secs(600);
const STACK: usize = 64 << 20;

pub struct Options {
    pub shaders: PathBuf,
    pub results: PathBuf,
    pub work: PathBuf,
    pub note: String,
    /// The tables to measure, all when it is empty.
    pub tables: Vec<String>,
    /// The most shaders for each set of `process` and `batch`.
    pub limit: usize,
    /// Rounds of `process`, `batch`, `start` and `pipeline`.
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
    /// The machine was quiet before the round.
    pub quiet: bool,
}

/// The shaders of the table `process`: a common set for all tools, and one for each pair of
/// wgslift and another tool, so that the weakest tool does not shrink the others.
#[derive(Debug, Serialize, Deserialize)]
pub struct Sets {
    pub all: Vec<String>,
    pub pairs: Vec<(String, Vec<String>)>,
    /// Of the table `pipeline`, common to every pipeline.
    pub pipeline: Vec<String>,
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

struct Bench<'a> {
    tools: &'a Tools,
    options: &'a Options,
    shaders: HashMap<String, Shader>,
    sets: Sets,
    done: HashSet<(String, String, String, usize)>,
    /// The size of the strict output of each program, by pipeline and shader.
    sizes: HashMap<(String, String), usize>,
    log: Lines,
}

pub fn run(tools: &Tools, options: &Options) -> Result<(), String> {
    Run::open(&options.results, tools, &options.note)?;
    let mut languages: HashMap<String, Listed> = HashMap::new();
    for shader in shaders::lines::<Listed>(&options.results.join("shaders.jsonl"))? {
        languages.insert(shader.id.clone(), shader);
    }
    let mut shaders = HashMap::new();
    for mut shader in shaders::read(&options.shaders, &tools.manifest.project)? {
        if let Some(listed) = languages.get(&shader.id) {
            shader.language = listed.language.clone();
            shaders.insert(shader.id.clone(), shader);
        }
    }
    let rows: Vec<Row> = shaders::lines(&options.results.join("coverage.jsonl"))?;
    let names: Vec<&str> = tools.pipelines().map(|p| p.name.as_str()).collect();
    // The identifiers are hashes, so the first ones are a random choice.
    let first = |tools: &[&str]| {
        let mut ids = common(&rows, tools);
        ids.truncate(options.limit);
        ids
    };
    let sets = Sets {
        all: first(&["wgslift", "slang", "dxc-tint", "dxc-naga"]),
        pairs: PAIRS
            .iter()
            .map(|(name, _)| (name.to_string(), first(&["wgslift", name])))
            .collect(),
        pipeline: spread(&common(&rows, &names), &shaders),
    };
    crate::log::write(&options.results.join("speed-sets.json"), &sets)?;
    let file = options.results.join("speed.jsonl");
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
    fn add(&self, sample: Sample) -> Result<(), String> {
        self.log.add(&sample)
    }

    fn is_done(&self, table: &str, tool: &str, shader: &str, round: usize) -> bool {
        let key = (table.into(), tool.into(), shader.into(), round);
        self.done.contains(&key)
    }

    fn process(&self) -> Result<(), String> {
        let mut wanted: BTreeSet<(Kind, &str)> = BTreeSet::new();
        for kind in Kind::ALL {
            wanted.extend(self.sets.all.iter().map(|id| (kind, id.as_str())));
        }
        for ((_, ids), (_, kinds)) in self.sets.pairs.iter().zip(PAIRS) {
            for kind in kinds {
                wanted.extend(ids.iter().map(|id| (*kind, id.as_str())));
            }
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
                let start = Instant::now();
                let compiler = Compiler::new(self.tools, kind)?;
                let time = start.elapsed();
                compilers.insert(kind.name(), compiler);
                let Some(name) = library else { break };
                if !self.is_done("ready", name, "", round) {
                    self.add(Sample {
                        table: "ready".into(),
                        tool: name.into(),
                        shader: String::new(),
                        round,
                        ns: time.as_nanos() as u64,
                        peak: 0,
                        count: 1,
                        quiet: !self.options.busy,
                    })?;
                }
            }
        }
        let mut jobs = Vec::new();
        for (kind, id) in wanted {
            jobs.push((kind, id, Job::new(self.tools, kind, &self.shaders[id])?));
        }
        for round in 0..WARM_UP + self.options.rounds[0] {
            let quiet = self.quiet()?;
            Random(SEED + round as u64).shuffle(&mut jobs);
            for (kind, id, job) in &jobs {
                let recorded = round.checked_sub(WARM_UP);
                if recorded.is_some_and(|r| self.is_done("process", kind.name(), id, r)) {
                    continue;
                }
                let start = Instant::now();
                let size = compilers[kind.name()].run(job);
                let time = start.elapsed();
                let size = size.map_err(|e| format!("{} {id}: {e}", kind.name()))?;
                let Some(round) = recorded else {
                    // The library has to do the same work as the program.
                    let bytes = self.sizes[&(kind.pipeline().into(), id.to_string())];
                    if kind.is_whole() && bytes != size {
                        let name = kind.name();
                        return Err(format!(
                            "{name} {id}: {size} bytes here, {bytes} from the program"
                        ));
                    }
                    continue;
                };
                self.add(Sample {
                    table: "process".into(),
                    tool: kind.name().into(),
                    shader: id.to_string(),
                    round,
                    ns: time.as_nanos() as u64,
                    peak: 0,
                    count: 1,
                    quiet,
                })?;
            }
            eprintln!("process: round {} done", round + 1);
        }
        Ok(())
    }

    /// All shaders of the common set on several threads. Each thread has its own compiler,
    /// which is made before the clock starts.
    fn batch(&self) -> Result<(), String> {
        let ids = &self.sets.all;
        let kinds = [Kind::Wgslift, Kind::Slang, Kind::DxcO3, Kind::DxcNaga];
        let mut runs: Vec<(Kind, usize)> = Vec::new();
        for kind in kinds {
            runs.extend(THREADS.map(|n| (kind, n)));
        }
        for round in 0..self.options.rounds[1] {
            Random(SEED + round as u64).shuffle(&mut runs);
            for (kind, threads) in &runs {
                let shader = threads.to_string();
                if self.is_done("batch", kind.name(), &shader, round) {
                    continue;
                }
                let quiet = self.quiet()?;
                let time = self.threads(*kind, *threads, ids)?;
                self.add(Sample {
                    table: "batch".into(),
                    tool: kind.name().into(),
                    shader,
                    round,
                    ns: time.as_nanos() as u64,
                    peak: 0,
                    count: ids.len(),
                    quiet,
                })?;
            }
        }
        Ok(())
    }

    fn threads(&self, kind: Kind, threads: usize, ids: &[String]) -> Result<Duration, String> {
        let mut jobs = Vec::new();
        for id in ids {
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
                    while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                        compiler.run(job)?;
                    }
                    Ok(())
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
        for round in 0..self.options.rounds[2] {
            let quiet = self.quiet()?;
            Random(SEED + round as u64).shuffle(&mut runs);
            for (tool, command, more) in &runs {
                if self.is_done("start", tool, "", round) {
                    continue;
                }
                let done = self.tools.run(command, &shader, more, &files, LIMIT)?;
                if done.end != End::Success {
                    return Err(format!("{tool} fails on the smallest shader"));
                }
                self.add(Sample {
                    table: "start".into(),
                    tool: tool.to_string(),
                    shader: String::new(),
                    round,
                    ns: done.time.as_nanos() as u64,
                    peak: done.peak,
                    count: 1,
                    quiet,
                })?;
            }
        }
        Ok(())
    }

    /// From the HLSL file to the WGSL file, with new processes.
    fn pipeline(&self) -> Result<(), String> {
        let files = Files::new(self.options.work.join("pipeline"))?;
        let mut runs = Vec::new();
        for id in &self.sets.pipeline {
            runs.extend(self.tools.pipelines().map(|p| (p, &self.shaders[id])));
        }
        for round in 0..self.options.rounds[3] {
            let quiet = self.quiet()?;
            Random(SEED + round as u64).shuffle(&mut runs);
            for (pipeline, shader) in &runs {
                if self.is_done("pipeline", &pipeline.name, &shader.id, round) {
                    continue;
                }
                files.clear();
                let (mut time, mut peak) = (Duration::ZERO, 0);
                for command in &pipeline.command {
                    let more = &pipeline.step[0].more;
                    let done = self.tools.run(command, shader, more, &files, LIMIT)?;
                    if done.end != End::Success {
                        return Err(format!("{} fails on {}", pipeline.name, shader.id));
                    }
                    time += done.time;
                    peak = peak.max(done.peak);
                }
                self.add(Sample {
                    table: "pipeline".into(),
                    tool: pipeline.name.clone(),
                    shader: shader.id.clone(),
                    round,
                    ns: time.as_nanos() as u64,
                    peak,
                    count: 1,
                    quiet,
                })?;
            }
            eprintln!("pipeline: round {} done", round + 1);
        }
        Ok(())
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
                return Err("the computer is busy: close other programs and start again".into());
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
