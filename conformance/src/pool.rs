//! Runs many cases in worker processes. A case that hangs or crashes a driver ends
//! only its worker.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use crate::case::Case;
use crate::engine::{Engine, Options, SLOW};
use crate::report::{Class, Report};

/// The variable that makes a process a worker; its value is the options.
const WORKER: &str = "WGSLIFT_CONFORMANCE_WORKER";
/// The start of a protocol line, because a driver can print to the same stream.
const MARK: &str = "@conformance ";
/// Creating the devices of a new worker does not count as time of the case.
const START_TIMEOUT: Duration = Duration::from_secs(60);

/// Turns this process into a worker when a pool started it. Every program that uses
/// a `Pool` calls this first in `main`.
pub fn run_worker() {
    let Ok(options) = std::env::var(WORKER) else {
        return;
    };
    let work = move || {
        let options: Options = serde_json::from_str(&options).expect("the options are JSON");
        let mut engine = Engine::new(options);
        println!("{MARK}ready");
        for line in std::io::stdin().lines().map_while(Result::ok) {
            let case: Case = serde_json::from_str(&line).expect("the case is JSON");
            let report = serde_json::to_string(&engine.run(&case)).expect("a report is JSON");
            println!("{MARK}{report}");
        }
    };
    // A deep shader needs more stack than the main thread has on Windows.
    let done = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(work)
        .expect("the system can start a thread")
        .join();
    std::process::exit(i32::from(done.is_err()));
}

/// Worker processes that share a list of cases.
#[derive(Debug, Clone)]
pub struct Pool {
    pub jobs: usize,
    /// The time for one case.
    pub timeout: Duration,
    pub options: Options,
}

struct Worker {
    child: Child,
    input: ChildStdin,
    lines: Receiver<String>,
}

/// How a request to a worker ended without a report.
enum Broken {
    Timeout,
    Died(String),
}

impl Worker {
    fn start(options: &Options) -> Result<Worker, Broken> {
        let died = |e: std::io::Error| Broken::Died(format!("cannot start a worker: {e}"));
        let program = std::env::current_exe().map_err(died)?;
        let options = serde_json::to_string(options).expect("the options are JSON");
        let mut child = Command::new(program)
            .env(WORKER, options)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(died)?;
        let input = child.stdin.take().expect("the input is a pipe");
        let output = child.stdout.take().expect("the output is a pipe");
        let (send, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if let Some(text) = line.strip_prefix(MARK)
                    && send.send(text.to_string()).is_err()
                {
                    break;
                }
            }
        });
        let mut worker = Worker {
            child,
            input,
            lines,
        };
        worker.receive(START_TIMEOUT)?;
        Ok(worker)
    }

    fn receive(&mut self, timeout: Duration) -> Result<String, Broken> {
        self.lines.recv_timeout(timeout).map_err(|e| match e {
            RecvTimeoutError::Timeout => Broken::Timeout,
            RecvTimeoutError::Disconnected => match self.child.wait() {
                Ok(status) => Broken::Died(format!("the worker died: {status}")),
                Err(e) => Broken::Died(format!("the worker died: {e}")),
            },
        })
    }

    fn run(&mut self, case: &Case, timeout: Duration) -> Result<Report, Broken> {
        let line = serde_json::to_string(case).expect("a case is JSON");
        // A write to a dead worker fails; `receive` then says how it died.
        let _ = writeln!(self.input, "{line}").and_then(|()| self.input.flush());
        let text = self.receive(timeout)?;
        serde_json::from_str(&text).map_err(|e| Broken::Died(format!("a bad report: {e}")))
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Pool {
    /// Runs every case and calls `report` in the order in which they finish.
    pub fn run(&self, cases: impl Iterator<Item = Case> + Send, report: impl FnMut(Report)) {
        self.each(cases, |run, case| run(&case), report);
    }

    /// Calls `job` for every item with a function that runs a case, and `done` with the
    /// results in the order in which they finish.
    pub fn each<T: Send, R: Send>(
        &self,
        items: impl Iterator<Item = T> + Send,
        job: impl Fn(&mut dyn FnMut(&Case) -> Report, T) -> R + Sync,
        mut done: impl FnMut(R),
    ) {
        let items = Mutex::new(items);
        let (send, results) = channel();
        std::thread::scope(|scope| {
            for _ in 0..self.jobs.max(1) {
                let (items, job, send) = (&items, &job, send.clone());
                scope.spawn(move || {
                    let mut worker = None;
                    loop {
                        let item = items.lock().map(|mut c| c.next()).unwrap_or_default();
                        let Some(item) = item else { break };
                        let result = job(&mut |case| self.run_one(&mut worker, case), item);
                        if send.send(result).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(send);
            results.iter().for_each(&mut done);
        });
    }

    fn run_one(&self, slot: &mut Option<Worker>, case: &Case) -> Report {
        let targets = Engine::targets(&self.options, case);
        let failed = |class, detail: String| Report::failed(&case.name, class, detail, &targets);
        let mut last = String::new();
        // A crash can come from an earlier case, so a fast case gets a second worker.
        for _ in 0..2 {
            let mut worker = match slot.take() {
                Some(worker) => worker,
                None => match Worker::start(&self.options) {
                    Ok(worker) => worker,
                    Err(Broken::Timeout) => {
                        return failed(Class::Timeout, "the worker did not start".to_string());
                    }
                    Err(Broken::Died(detail)) => {
                        last = detail;
                        continue;
                    }
                },
            };
            let start = Instant::now();
            match worker.run(case, self.timeout) {
                Ok(report) => {
                    *slot = Some(worker);
                    return report;
                }
                Err(Broken::Timeout) => {
                    let detail = format!("no result after {:?}", self.timeout);
                    return failed(Class::Timeout, detail);
                }
                Err(Broken::Died(detail)) => last = detail,
            }
            if start.elapsed() > SLOW {
                break;
            }
        }
        failed(Class::ExecutionError, last)
    }
}
