//! Runs generated programs and sorts the failures.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use crate::case::{Case, Reference};
use crate::check::{Num, Output, check};
use crate::generate::generate;
use crate::pool::Pool;
use crate::print;
use crate::reduce::reduce;
use crate::report::{Class, Pair, Report, Target as Side};
use crate::tree::{Op, Program, SIDE, Shape, Stmt, Target, Type, visit};

/// The time for one reduction. A program that kills its worker needs a new one for each
/// attempt.
const REDUCTION: Duration = Duration::from_secs(20);

pub struct Fuzz {
    /// Program n is for target n, over and over.
    pub targets: Vec<Target>,
    /// Every case runs on those of its references that are here.
    pub references: Vec<Reference>,
    pub approximate: bool,
    pub reduce: bool,
    pub pool: Pool,
}

/// One program that did not give a match everywhere.
pub struct Finding {
    pub seed: u64,
    pub program: Program,
    pub report: Report,
    pub kind: Kind,
}

/// Who is at fault. wgslift gives both backends the same WGSL, so a wrong value in one of
/// them comes from naga, from its compiler or from the driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fault {
    Wgslift,
    Backend,
    Reference,
    /// Nobody knows which side it was: the worker hung or died.
    Unknown,
}

/// What a failure looks like, without the names, the values and the pixels.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Kind {
    pub fault: Fault,
    pub text: String,
}

/// The failure in a report; `None` when every pair matches. `expected` is what the
/// interpreter computed, and `limit` is the distance that two sides may have.
pub fn failure(report: &Report, expected: &Output, limit: f64) -> Option<Kind> {
    let mut lines = BTreeSet::new();
    let mut bad = wrong_sides(report, expected, limit);
    if !bad.is_empty() {
        let sides: Vec<String> = bad.iter().map(Side::to_string).collect();
        lines.insert(format!("wrong: {}", sides.join(", ")));
    }
    // naga, DXC or the driver fails, and the WGSL can still be right.
    let mut crashed = BTreeSet::new();
    let mut unknown = false;
    for pair in report.pairs.iter().filter(|p| p.comparison.is_none()) {
        lines.insert(format!("{}: {}", pair.class, reason(&pair.detail)));
        unknown |= pair.failed.is_none();
        bad.extend(pair.failed);
        if pair.class == Class::ExecutionError && !pair.detail.starts_with("wgslift") {
            crashed.extend(pair.failed);
        }
    }
    let backends = report.pairs.iter().map(|p| p.right);
    let backends: BTreeSet<Side> = backends.filter(|s| !is_reference(s)).collect();
    let fault = if unknown {
        Fault::Unknown
    } else if backends.is_disjoint(&bad) {
        Fault::Reference
    } else if backends.is_subset(&bad) && !backends.is_subset(&crashed) {
        Fault::Wgslift
    } else {
        Fault::Backend
    };
    let text = lines.into_iter().collect::<Vec<_>>().join("; ");
    (!text.is_empty()).then_some(Kind { fault, text })
}

fn is_reference(side: &Side) -> bool {
    matches!(side, Side::Reference(_))
}

/// The sides with a wrong value in at least one place.
fn wrong_sides(report: &Report, expected: &Output, limit: f64) -> BTreeSet<Side> {
    let compared = || {
        let pairs = report.pairs.iter();
        pairs.filter_map(|p| Some((p, &p.comparison.as_ref()?.first)))
    };
    // A list can hold only the first differences.
    let complete = |p: &Pair| {
        p.comparison
            .as_ref()
            .is_none_or(|c| c.failed == c.first.len())
    };
    let complete = report.pairs.iter().all(complete);
    let sides: BTreeSet<Side> = compared().flat_map(|(p, _)| [p.left, p.right]).collect();
    let mut places: BTreeMap<&str, BTreeMap<Side, f64>> = BTreeMap::new();
    // Where two references differ.
    let mut open = BTreeSet::new();
    for (pair, differences) in compared() {
        for d in differences {
            let values = places.entry(&d.place).or_default();
            values.insert(pair.left, f32::from_bits(d.left_bits).into());
            values.insert(pair.right, f32::from_bits(d.right_bits).into());
            open.extend(is_reference(&pair.right).then_some(d.place.as_str()));
        }
    }
    let mut wrong = BTreeSet::new();
    for (place, values) in &places {
        let right = value(expected, place);
        let is_wrong = |v: f64, limit: f64| right.is_none_or(|r| !near(v, r.v, limit));
        // A side without a difference has the value of a reference, inside the limit. The
        // references are the first ones.
        let same = values.values().next().copied().unwrap_or_default();
        let is_bad = |side: &Side| match values.get(side) {
            Some(v) => is_wrong(*v, limit / 2.0),
            None => complete && is_wrong(same, limit * 1.5),
        };
        let mut bad: BTreeSet<Side> = sides.iter().copied().filter(is_bad).collect();
        // Direct3D defines the result: against two references that agree, it is the
        // interpreter that is wrong.
        let mut references = sides.iter().filter(|s| is_reference(s));
        let agree = references.clone().count() > 1 && !open.contains(place);
        if agree && references.all(|r| bad.contains(r)) {
            bad = values.keys().copied().collect();
            bad.retain(|s| !is_reference(s));
        }
        wrong.extend(bad);
    }
    wrong
}

fn near(a: f64, b: f64, limit: f64) -> bool {
    a == b || (a.is_nan() && b.is_nan()) || (a - b).abs() <= limit
}

/// The kinds of statements and operators in a program.
fn shape(program: &Program) -> String {
    let mut words = BTreeSet::new();
    let first = |text: String| {
        text.split(['(', ' '])
            .next()
            .unwrap_or_default()
            .to_string()
    };
    let main = |stmt: &Stmt| !matches!(stmt, Stmt::Declare(..) | Stmt::Expr(_) | Stmt::Return(_));
    for function in &program.functions {
        visit(&function.body, &mut |stmt| {
            words.extend(main(stmt).then(|| first(format!("{stmt:?}"))));
        });
    }
    program.visit(&mut |e| {
        words.extend(match e.op {
            Op::Literal(_) | Op::Var(_) | Op::Construct => None,
            Op::Field(_) | Op::Index | Op::Swizzle(_) | Op::Call(_) => {
                let of = match e.args.first().map(|a| &a.ty) {
                    Some(Type::Num(_, Shape::Matrix(..))) => " of a matrix",
                    Some(Type::Array(..)) => " of an array",
                    _ => "",
                };
                Some(first(format!("{:?}", e.op)) + of)
            }
            _ => Some(format!("{:?}", e.op)),
        });
    });
    words.into_iter().collect::<Vec<_>>().join(", ")
}

/// Failures that look the same after the reduction.
pub struct Group {
    pub kind: Kind,
    pub shape: String,
    pub seeds: Vec<u64>,
    /// The shortest one.
    pub case: Case,
}

/// Sorts findings into groups, the largest one first. A message is enough to name a group,
/// and a wrong value needs the shape too.
pub fn group(fuzz: &Fuzz, findings: &[Finding]) -> Vec<Group> {
    let mut groups: BTreeMap<(&Kind, String), Vec<&Finding>> = BTreeMap::new();
    for f in findings {
        let wrong = f.report.has(&[Class::Mismatch]) && fuzz.reduce;
        let shape = if wrong {
            shape(&f.program)
        } else {
            String::new()
        };
        groups.entry((&f.kind, shape)).or_default().push(f);
    }
    let groups = groups.into_iter().map(|((kind, shape), findings)| {
        let cases = findings.iter().map(|f| fuzz.case(&f.program, f.seed));
        let mut seeds: Vec<u64> = findings.iter().map(|f| f.seed).collect();
        seeds.sort_unstable();
        Group {
            kind: kind.clone(),
            shape,
            seeds,
            case: cases
                .min_by_key(|c| c.hlsl.len())
                .expect("a group has a finding"),
        }
    });
    let mut groups: Vec<Group> = groups.collect();
    groups.sort_by_key(|g| (g.kind.fault, std::cmp::Reverse(g.seeds.len())));
    groups
}

/// What the interpreter has for a place such as `target0(4, 7).x` or `result[5].0`.
fn value(expected: &Output, place: &str) -> Option<Num> {
    let numbers: Vec<usize> = place
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.parse().ok())
        .collect();
    let (pixel, component) = match numbers.as_slice() {
        [_, x, y] => (y * SIDE as usize + x, "xyzw".find(place.chars().last()?)?),
        [element, component] => (*element, *component),
        _ => return None,
    };
    match expected.get(pixel)? {
        Some(value) => value.get(component).copied(),
        None => Some(Num { v: 0.0, err: 0.0 }),
    }
}

/// Why a compiler or wgpu gave an error, without the place and without the numbers in
/// names: `x12` and `[12]` differ from program to program, but a size does not.
fn reason(detail: &str) -> String {
    let mut lines = detail.lines().map(str::trim).filter(|l| !l.is_empty());
    // naga goes from the function down to the reason. The first error of a compiler is the
    // cause, but DXC starts with a line that only counts the errors.
    let is_error = |l: &&str| l.contains("error") && !l.ends_with("validation errors");
    let first = lines.clone().find(is_error);
    let naga = detail.contains("Shader validation error");
    let text = first
        .filter(|_| !naga)
        .or(lines.next_back())
        .unwrap_or_default();
    let start = text.find(": error").map_or(0, |i| i + 2);
    let mut index = false;
    let words = text[start..].split_inclusive(|c: char| !c.is_alphanumeric() && c != '_');
    let word = |word: &str| {
        let size = word.starts_with(|c: char| c.is_ascii_digit()) && !index;
        index = word.ends_with('[');
        match size {
            true => word.to_string(),
            false => word.replace(|c: char| c.is_ascii_digit(), ""),
        }
    };
    words.map(word).collect()
}

impl Fuzz {
    /// The language of a seed. It does not depend on what the program runs on.
    fn target(&self, seed: u64) -> Target {
        self.targets[seed as usize % self.targets.len()]
    }

    /// True when the program of a seed has two sides to compare.
    pub fn compares(&self, seed: u64) -> bool {
        let references = self.target(seed).references().iter();
        let references = references.filter(|r| self.references.contains(r)).count();
        references > 0 && references + self.pool.options.backends.len() > 1
    }

    pub fn case(&self, program: &Program, seed: u64) -> Case {
        let mut case = print::case(program, &format!("seed-{seed}"));
        case.references.retain(|r| self.references.contains(r));
        case
    }

    /// Runs a program and looks for a failure.
    fn test(
        &self,
        run: &mut dyn FnMut(&Case) -> Report,
        program: &Program,
        seed: u64,
    ) -> (Report, Option<Kind>) {
        let report = run(&self.case(program, seed));
        let expected = check(program, self.approximate).unwrap_or_default();
        let limit = program.tolerance.abs.map_or(0.0, f64::from);
        let kind = failure(&report, &expected, limit);
        (report, kind)
    }

    /// Calls `done` with the report of each program and its failures. A reduction can
    /// find another failure on its way: a panic.
    pub fn run(
        &self,
        seeds: impl Iterator<Item = u64> + Send,
        mut done: impl FnMut(Report, Vec<Finding>),
    ) {
        let job = |run: &mut dyn FnMut(&Case) -> Report, seed| {
            let program = generate(seed, self.target(seed), self.approximate);
            let (report, kind) = self.test(run, &program, seed);
            let Some(kind) = kind else {
                return (report, Vec::new());
            };
            let mut findings = Vec::new();
            let mut found = (program.clone(), report.clone());
            if self.reduce {
                let start = Instant::now();
                reduce(program, self.approximate, &mut |program| {
                    if start.elapsed() > REDUCTION {
                        return false;
                    }
                    let (report, new) = self.test(run, program, seed);
                    let same = new.as_ref() == Some(&kind);
                    if same {
                        found = (program.clone(), report);
                    } else if let Some(new) = new
                        && new.text.contains("panicked")
                    {
                        findings.push(Finding {
                            seed,
                            program: program.clone(),
                            report,
                            kind: new,
                        });
                    }
                    same
                });
            }
            findings.truncate(1);
            findings.push(Finding {
                seed,
                program: found.0,
                report: found.1,
                kind,
            });
            (report, findings)
        };
        self.pool
            .each(seeds, job, |(report, findings)| done(report, findings));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::{Dialect, Scalar, Tolerance};
    use crate::compare::Tensor;
    use crate::engine::{Engine, Options, Outputs};
    use crate::report::{Backend, Failure};

    const D3D9: Side = Side::Reference(Reference::D3d9);
    const D3D11: Side = Side::Reference(Reference::D3d11);
    const D3D12: Side = Side::Reference(Reference::D3d12);
    const VULKAN: Side = Side::Wgpu(Backend::Vulkan);
    const DX12: Side = Side::Wgpu(Backend::Dx12);

    /// The failure when the sides give these values in one pixel that should be `right`.
    fn of(
        runs: &[(Side, Result<f32, Failure>)],
        right: f64,
        limit: f64,
    ) -> Option<(Fault, String)> {
        let image = |v: f32| Tensor::image(0, 1, 1, Scalar::F32, 1, vec![v.to_bits(); 4]);
        let run = |(side, run): &(Side, Result<f32, Failure>)| {
            (*side, run.clone().map(|v| vec![image(v)]))
        };
        let outputs = Outputs {
            program: Err(Failure::execution("")),
            runs: runs.iter().map(run).collect(),
        };
        let mut case = Case::pixel("case", "", Dialect::Modern, 1, 1);
        case.tolerance = Tolerance {
            abs: Some(limit as f32),
            ..Tolerance::ulp(0)
        };
        let report = Engine::new(Options::default()).report(&case, outputs);
        let expected = vec![Some(vec![Num { v: right, err: 0.0 }; 4])];
        failure(&report, &expected, limit).map(|k| (k.fault, k.text))
    }

    fn values(d3d11: f32, d3d12: f32, vulkan: f32, dx12: f32) -> [(Side, Result<f32, Failure>); 4] {
        let sides = [D3D11, D3D12, VULKAN, DX12];
        let mut values = [d3d11, d3d12, vulkan, dx12].into_iter();
        sides.map(|side| (side, Ok(values.next().expect("four values"))))
    }

    fn wrong(fault: Fault, sides: &str) -> Option<(Fault, String)> {
        Some((fault, format!("wrong: {sides}")))
    }

    #[test]
    fn the_interpreter_tells_who_is_wrong() {
        let of = |d3d11, d3d12, vulkan, dx12| of(&values(d3d11, d3d12, vulkan, dx12), 1.0, 0.0);
        assert_eq!(of(1.0, 1.0, 1.0, 1.0), None);
        let both = wrong(Fault::Wgslift, "wgpu-vulkan, wgpu-dx12");
        assert_eq!(of(1.0, 1.0, 2.0, 2.0), both);
        assert_eq!(of(1.0, 1.0, 1.0, 2.0), wrong(Fault::Backend, "wgpu-dx12"));
        assert_eq!(of(2.0, 1.0, 1.0, 1.0), wrong(Fault::Reference, "d3d11"));
        let dxc = wrong(Fault::Backend, "d3d12, wgpu-dx12");
        assert_eq!(of(1.0, 2.0, 1.0, 2.0), dxc);
    }

    #[test]
    fn a_nan_is_a_wrong_value() {
        let nan = f32::NAN;
        let both = wrong(Fault::Wgslift, "wgpu-vulkan, wgpu-dx12");
        assert_eq!(of(&values(1.0, 1.0, nan, nan), 1.0, 0.0), both);
        assert_eq!(of(&values(nan, nan, 5.0, 5.0), f64::NAN, 0.0), both);
        assert_eq!(of(&values(nan, nan, nan, nan), 1.0, 0.0), None);
        let infinity = f32::INFINITY;
        let d3d11 = wrong(Fault::Reference, "d3d11");
        assert_eq!(
            of(
                &values(nan, infinity, infinity, infinity),
                f64::INFINITY,
                0.0
            ),
            d3d11
        );
    }

    #[test]
    fn two_references_that_agree_are_right() {
        let values = values(0.0, 0.0, 0.75, 0.0);
        assert_eq!(of(&values, 0.75, 0.0), wrong(Fault::Backend, "wgpu-vulkan"));
    }

    #[test]
    fn a_side_with_the_value_of_a_wrong_one_is_wrong() {
        let runs = [(D3D9, Ok(2.0)), (VULKAN, Ok(1.0)), (DX12, Ok(2.0))];
        assert_eq!(
            of(&runs, 1.0, 0.0),
            wrong(Fault::Backend, "d3d9, wgpu-dx12")
        );
        // The distance of each side from the right value is half of the limit at most.
        let runs = [(D3D9, Ok(1.125)), (VULKAN, Ok(0.9375)), (DX12, Ok(1.0625))];
        assert_eq!(of(&runs, 1.0, 0.125), wrong(Fault::Reference, "d3d9"));
    }

    #[test]
    fn an_error_belongs_to_the_side_that_has_it() {
        let error = |class, text: &str| Err(Failure::new(class, text));
        let rejects = || error(Class::ReferenceRejects, "a.hlsl:3:4: error: no `x12`");
        let invalid = || error(Class::WgslInvalid, "error: bad wgsl");
        let crash = || error(Class::ExecutionError, "the device is lost");
        let panic = || error(Class::ExecutionError, "wgslift panicked: index 2");
        let fault = |d3d11, d3d12, vulkan, dx12| {
            let runs = [
                (D3D11, d3d11),
                (D3D12, d3d12),
                (VULKAN, vulkan),
                (DX12, dx12),
            ];
            of(&runs, 1.0, 0.0).expect("a failure").0
        };
        let cases = [
            (
                fault(rejects(), Ok(1.0), Ok(1.0), Ok(1.0)),
                Fault::Reference,
            ),
            (fault(crash(), Ok(1.0), Ok(1.0), Ok(1.0)), Fault::Reference),
            (fault(rejects(), Ok(1.0), Ok(2.0), Ok(2.0)), Fault::Wgslift),
            (
                fault(rejects(), Ok(1.0), invalid(), invalid()),
                Fault::Wgslift,
            ),
            (fault(Ok(1.0), rejects(), Ok(1.0), crash()), Fault::Backend),
            (fault(Ok(1.0), Ok(1.0), crash(), crash()), Fault::Backend),
            (fault(Ok(1.0), Ok(1.0), crash(), Ok(2.0)), Fault::Wgslift),
            (fault(Ok(1.0), Ok(1.0), panic(), panic()), Fault::Wgslift),
        ];
        for (i, (found, expected)) in cases.into_iter().enumerate() {
            assert_eq!(found, expected, "case {i}");
        }
    }

    #[test]
    fn one_pair_is_not_a_dead_worker() {
        let runs = [(D3D11, Ok(2.0)), (D3D12, Ok(1.0))];
        assert_eq!(of(&runs, 1.0, 0.0), wrong(Fault::Reference, "d3d11"));
        let runs = [(D3D9, Ok(2.0)), (VULKAN, Ok(1.0))];
        assert_eq!(of(&runs, 1.0, 0.0), wrong(Fault::Reference, "d3d9"));
        let report = Report::failed("", Class::Timeout, "no result", &[D3D9, VULKAN]);
        let kind = failure(&report, &Vec::new(), 0.0).expect("a failure");
        assert_eq!(kind.fault, Fault::Unknown);
    }

    #[test]
    fn the_targets_do_not_change_the_program_of_a_seed() {
        let fuzz = |references: &[Reference], backends: Vec<Backend>| Fuzz {
            targets: vec![Target::Hlsl2018, Target::Hlsl2021],
            references: references.to_vec(),
            approximate: false,
            reduce: false,
            pool: Pool {
                jobs: 1,
                timeout: Duration::from_secs(1),
                options: Options {
                    backends,
                    ..Options::default()
                },
            },
        };
        let all = fuzz(&[Reference::D3d11, Reference::D3d12], vec![Backend::Dx12]);
        let fxc = fuzz(&[Reference::D3d11], vec![Backend::Dx12]);
        let only = fuzz(&[Reference::D3d11, Reference::D3d12], Vec::new());
        for seed in 0..4 {
            assert_eq!(all.target(seed), fxc.target(seed));
            assert!(all.compares(seed));
            // FXC does not know HLSL 2021, and DXC alone has no other side.
            assert_eq!(fxc.compares(seed), seed % 2 == 0);
            assert_eq!(only.compares(seed), seed % 2 == 0);
        }
    }

    #[test]
    fn a_reason_tells_two_defects_apart() {
        let naga = |cause: &str| {
            let head = "Validation Error\n\nCaused by:\n  In Device::create_shader_module\n\n\
                        Shader validation error: Function [0] 'main_1' is invalid\n";
            reason(&format!(
                "{head}\n\n      Expression [6] is invalid\n        {cause}\n\n"
            ))
        };
        assert_eq!(naga("Division by zero"), "Division by zero");
        let stride = "The array stride 8 is not a multiple of the required alignment 16";
        assert_eq!(naga(stride), stride);
        let types = naga("Operation Add can't work with [12] and [7]");
        assert_eq!(types, "Operation Add can't work with [] and []");
        let dxc = "Validation Error\n\nCaused by:\n  In Device::create_render_pipeline\n    \
                   Internal error in ShaderStages(FRAGMENT) shader: DXC compile error: error: \
                   validation errors\nhlsl.hlsl:167:18: error: DXIL intrinsic overload must be \
                   valid.\nValidation failed.\n";
        assert_eq!(reason(dxc), "error: DXIL intrinsic overload must be valid.");
        let wgpu = "Validation Error\n\nCaused by:\n  In Device::create_render_pipeline\n    \
                    Location[1] is not provided by the previous stage\n";
        assert_eq!(
            reason(wgpu),
            "Location[] is not provided by the previous stage"
        );
        assert_eq!(reason("case.hlsl:3:4: error: no `f12`"), "error: no `f`");
        let died = "the worker died: exit code: 0xc00000fd";
        assert_eq!(reason(died), died);
    }
}
