//! Runs generated programs and sorts the failures.

use std::collections::{BTreeMap, BTreeSet};

use crate::case::{Case, Reference};
use crate::check::{Num, Output, check};
use crate::generate::generate;
use crate::pool::Pool;
use crate::print;
use crate::reduce::reduce;
use crate::report::{Class, Report, Target as Side};
use crate::tree::{Op, Program, SIDE, Shape, Stmt, Target, Type, visit};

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
    /// The worker hung or died.
    Unknown,
}

/// What a failure looks like, without the names, the values and the pixels.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Kind {
    pub fault: Fault,
    pub text: String,
}

/// The failure in a report; `None` when every pair matches. `expected` is what the
/// interpreter computed, and tells which side of a mismatch is wrong.
pub fn failure(report: &Report, expected: &Output, limit: f64) -> Option<Kind> {
    let mut sides = BTreeSet::new();
    let mut bad = Vec::new();
    let mut lines = BTreeSet::new();
    for pair in &report.pairs {
        for d in pair.comparison.iter().flat_map(|c| &c.first) {
            for (side, bits) in [(pair.left, d.left_bits), (pair.right, d.right_bits)] {
                let right = value(expected, &d.place);
                if right.is_none_or(|v| (f64::from(f32::from_bits(bits)) - v.v).abs() > limit) {
                    sides.insert(side.to_string());
                    bad.push(side);
                }
            }
        }
        if !matches!(pair.class, Class::Match | Class::Mismatch) {
            let error = pair.detail.lines().find(|l| l.contains("error"));
            let text = error.or(pair.detail.lines().next()).unwrap_or_default();
            lines.insert(format!("{}: {}", pair.class, message(text)));
            bad.push(pair.right);
        }
    }
    if !sides.is_empty() {
        let sides: Vec<String> = sides.into_iter().collect();
        lines.insert(format!("wrong: {}", sides.join(", ")));
    }
    let backends = || {
        let sides = report.pairs.iter().map(|p| p.right);
        sides.filter(|s| matches!(s, Side::Wgpu(_)))
    };
    let fault = if report.has(&[Class::ReferenceRejects]) {
        Fault::Reference
    } else if report.has(&[Class::Timeout]) || report.pairs.len() == 1 {
        Fault::Unknown
    } else if backends().all(|b| bad.contains(&b)) {
        Fault::Wgslift
    } else if backends().any(|b| bad.contains(&b)) {
        Fault::Backend
    } else {
        Fault::Reference
    };
    let text = lines.into_iter().collect::<Vec<_>>().join("; ");
    (!text.is_empty()).then_some(Kind { fault, text })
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

/// A diagnostic without the place and the numbers. The names of a program are the same
/// letters in every program, so only their numbers differ.
fn message(text: &str) -> String {
    let start = text.find("error").unwrap_or(0);
    text[start..].replace(|c: char| c.is_ascii_digit(), "")
}

impl Fuzz {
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
            let target = self.targets[seed as usize % self.targets.len()];
            let program = generate(seed, target, self.approximate);
            let (report, kind) = self.test(run, &program, seed);
            let Some(kind) = kind else {
                return (report, Vec::new());
            };
            let mut findings = Vec::new();
            let mut found = (program.clone(), report.clone());
            if self.reduce {
                reduce(program, self.approximate, &mut |program| {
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
    use crate::compare::{Comparison, Difference};
    use crate::report::{Backend, Pair};

    fn pair(left: Side, right: Side, class: Class, bits: Option<[f32; 2]>) -> Pair {
        let difference = |[left, right]: [f32; 2]| Difference {
            place: "target0(1, 0).y".to_string(),
            left: String::new(),
            right: String::new(),
            left_bits: left.to_bits(),
            right_bits: right.to_bits(),
            ulp: None,
        };
        Pair {
            left,
            right,
            class,
            detail: "case.hlsl:3:4: error: no `f12`".to_string(),
            comparison: bits.map(|bits| Comparison {
                first: vec![difference(bits)],
                ..Comparison::default()
            }),
        }
    }

    /// The failure of a d3d11 case where the right value is 1.
    fn of(d3d11: f32, vulkan: f32, dx12: f32) -> Option<Kind> {
        let left = Side::Reference(Reference::D3d11);
        let pairs = [(Backend::Vulkan, vulkan), (Backend::Dx12, dx12)].map(|(b, v)| {
            let same = v == d3d11;
            let class = if same { Class::Match } else { Class::Mismatch };
            pair(left, Side::Wgpu(b), class, (!same).then_some([d3d11, v]))
        });
        let report = Report {
            name: String::new(),
            pairs: pairs.into(),
            milliseconds: 0,
            wgsl: None,
        };
        let expected = vec![Some(vec![Num { v: 1.0, err: 0.0 }; 4]); 64];
        failure(&report, &expected, 0.0)
    }

    #[test]
    fn the_interpreter_tells_who_is_wrong() {
        let fault = |kind: Option<Kind>| kind.map(|k| (k.fault, k.text));
        let text = |s: &str| format!("wrong: {s}");
        assert_eq!(fault(of(1.0, 1.0, 1.0)), None);
        let both = text("wgpu-dx12, wgpu-vulkan");
        assert_eq!(fault(of(1.0, 2.0, 2.0)), Some((Fault::Wgslift, both)));
        assert_eq!(
            fault(of(1.0, 1.0, 2.0)),
            Some((Fault::Backend, text("wgpu-dx12")))
        );
        assert_eq!(
            fault(of(2.0, 1.0, 1.0)),
            Some((Fault::Reference, text("d3d11")))
        );
    }

    #[test]
    fn a_message_has_no_place_and_no_number() {
        assert_eq!(message("case.hlsl:3:4: error: no `f12`"), "error: no `f`");
    }
}
