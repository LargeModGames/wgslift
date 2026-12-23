//! Runs one case on every target, in this process.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::case::{Case, Reference};
use crate::compare::{Tensor, compare};
use crate::gpu::Gpu;
use crate::image;
use crate::report::{Backend, Class, Failure, Pair, Report, Target};
use crate::translate::{self, Program};

/// Windows resets a GPU that does not answer for two seconds.
pub(crate) const SLOW: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Options {
    /// The references to use in place of the ones in the case.
    pub references: Option<Vec<Reference>>,
    pub backends: Vec<Backend>,
    /// Use the software adapter of Windows in place of the GPU.
    pub warp: bool,
    /// Run the WGSL on the GPU of the processor in place of the fastest one.
    pub integrated: bool,
    /// Write PNG images of the pixel cases here.
    pub images: Option<PathBuf>,
    /// The differences to list for each pair.
    pub keep: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            references: None,
            backends: vec![Backend::Vulkan, Backend::Dx12],
            warp: false,
            integrated: false,
            images: None,
            keep: 8,
        }
    }
}

/// What every target gave for one case.
pub struct Outputs {
    pub program: Result<Program, Failure>,
    pub runs: Vec<(Target, Result<Vec<Tensor>, Failure>)>,
}

/// Devices that run many cases. A lost device is created again.
pub struct Engine {
    options: Options,
    gpus: HashMap<Backend, Gpu>,
    #[cfg(windows)]
    references: HashMap<Reference, Box<dyn crate::reference::Device>>,
}

/// The text of a panic.
fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    match (panic.downcast_ref::<String>(), panic.downcast_ref::<&str>()) {
        (Some(text), _) => text.clone(),
        (_, Some(text)) => text.to_string(),
        _ => "no message".to_string(),
    }
}

impl Engine {
    pub fn new(options: Options) -> Engine {
        Engine {
            options,
            gpus: HashMap::new(),
            #[cfg(windows)]
            references: HashMap::new(),
        }
    }

    /// The runs that a case needs, references first.
    pub fn targets(options: &Options, case: &Case) -> Vec<Target> {
        let references = options.references.as_ref().unwrap_or(&case.references);
        let references = references.iter().map(|r| Target::Reference(*r));
        let backends = options.backends.iter().map(|b| Target::Wgpu(*b));
        references.chain(backends).collect()
    }

    /// Runs the case on every target.
    pub fn outputs(&mut self, case: &Case) -> Outputs {
        let program = catch_unwind(|| match &case.wgsl {
            Some(wgsl) => {
                translate::hand_written(wgsl).map_err(|e| Failure::new(Class::WgslInvalid, e))
            }
            None => translate::translate(case).map_err(|e| Failure::new(Class::Unsupported, e)),
        })
        .unwrap_or_else(|panic| {
            let text = panic_text(panic.as_ref());
            Err(Failure::execution(format!("wgslift panicked: {text}")))
        });
        let runs = Engine::targets(&self.options, case)
            .into_iter()
            .map(|target| (target, self.run_target(target, case, &program)))
            .collect();
        Outputs { program, runs }
    }

    /// Runs one target. Another process can lose the device too, so a case that
    /// loses it at once runs again. A slow case is the likely cause of the reset,
    /// and never gets a second chance to hang the GPU.
    fn run_target(
        &mut self,
        target: Target,
        case: &Case,
        program: &Result<Program, Failure>,
    ) -> Result<Vec<Tensor>, Failure> {
        let mut result = Err(Failure::execution("never ran"));
        for _ in 0..2 {
            let start = Instant::now();
            let run = AssertUnwindSafe(|| match target {
                Target::Reference(reference) => self.run_reference(reference, case),
                Target::Wgpu(backend) => {
                    let program = program.as_ref().map_err(Failure::clone)?;
                    let Options {
                        warp, integrated, ..
                    } = self.options;
                    let gpu = match self.gpus.entry(backend) {
                        std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                        std::collections::hash_map::Entry::Vacant(e) => {
                            e.insert(Gpu::new(backend, warp, integrated)?)
                        }
                    };
                    gpu.run(case, program)
                }
            });
            result = catch_unwind(run).unwrap_or_else(|panic| {
                Err(Failure::lost(format!(
                    "{target} panicked: {}",
                    panic_text(panic.as_ref())
                )))
            });
            if !matches!(&result, Err(failure) if failure.lost) {
                break;
            }
            match target {
                #[cfg(windows)]
                Target::Reference(reference) => drop(self.references.remove(&reference)),
                #[cfg(not(windows))]
                Target::Reference(_) => {}
                Target::Wgpu(backend) => drop(self.gpus.remove(&backend)),
            }
            if start.elapsed() > SLOW {
                break;
            }
        }
        result
    }

    #[cfg(windows)]
    fn run_reference(&mut self, reference: Reference, case: &Case) -> Result<Vec<Tensor>, Failure> {
        use std::collections::hash_map::Entry;
        let warp = self.options.warp;
        let device = match self.references.entry(reference) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(crate::reference::create(reference, warp)?),
        };
        device.run(case)
    }

    #[cfg(not(windows))]
    fn run_reference(&mut self, _: Reference, _: &Case) -> Result<Vec<Tensor>, Failure> {
        Err(Failure::execution("the references need Windows"))
    }

    /// Runs the case and compares every backend with every reference, and the
    /// references with each other.
    pub fn run(&mut self, case: &Case) -> Report {
        let start = Instant::now();
        let outputs = self.outputs(case);
        Report {
            milliseconds: start.elapsed().as_millis() as u64,
            ..self.report(case, outputs)
        }
    }

    pub(crate) fn report(&self, case: &Case, outputs: Outputs) -> Report {
        let mut pairs = Vec::new();
        for (i, (left, a)) in outputs.runs.iter().enumerate() {
            let Target::Reference(_) = left else { break };
            for (right, b) in &outputs.runs[i + 1..] {
                pairs.push(self.pair(case, (*left, a), (*right, b)));
            }
        }
        if let Some(folder) = &self.options.images {
            for (target, run) in &outputs.runs {
                for tensor in run.iter().flatten() {
                    let file =
                        image::file(folder, &case.name, &format!("{target}.{}", tensor.name));
                    let _ = image::write(&file, tensor, image::color);
                }
            }
        }
        let failed = |p: &Pair| matches!(p.class, Class::Mismatch | Class::WgslInvalid);
        let wgsl = pairs.iter().any(failed).then_some(outputs.program);
        Report {
            name: case.name.clone(),
            pairs,
            milliseconds: 0,
            wgsl: wgsl.and_then(|p| Some(p.ok()?.wgsl)),
        }
    }

    fn pair(
        &self,
        case: &Case,
        (left, a): (Target, &Result<Vec<Tensor>, Failure>),
        (right, b): (Target, &Result<Vec<Tensor>, Failure>),
    ) -> Pair {
        let end = |class, detail: &str, failed| Pair {
            left,
            right,
            class,
            detail: detail.to_string(),
            failed,
            comparison: None,
        };
        let (a, b) = match (a, b) {
            // WGSL that does not validate is a fault for every input.
            (_, Err(e)) if e.class == Class::WgslInvalid => {
                return end(e.class, &e.detail, Some(right));
            }
            (Err(e), _) => return end(e.class, &e.detail, Some(left)),
            (_, Err(e)) => return end(e.class, &e.detail, Some(right)),
            (Ok(a), Ok(b)) => (a, b),
        };
        if let Some(folder) = &self.options.images {
            for (l, r) in a.iter().zip(b) {
                let part = format!("{left}-{right}.{}.heat", l.name);
                let file = image::file(folder, &case.name, &part);
                let _ = image::write_heatmap(&file, l, r, &case.tolerance_of(&l.name));
            }
        }
        match compare(a, b, |name| case.tolerance_of(name), self.options.keep) {
            Err(e) => end(Class::ExecutionError, &e, None),
            Ok(comparison) => Pair {
                class: if comparison.failed == 0 {
                    Class::Match
                } else {
                    Class::Mismatch
                },
                comparison: Some(comparison),
                ..end(Class::Match, "", None)
            },
        }
    }
}
