//! Makes a failing program small. It cuts the tree, not the text, so every step is a
//! program with types that follows the rules of `check`.

use crate::check;
use crate::generate::{drop_idle, tolerance};
use crate::tree::{Expr, Kind, Mode, Op, Program, Stmt, Type, Var};

/// The programs that one reduction runs, at most.
const ATTEMPTS: usize = 1000;

struct Reducer<'a> {
    program: Program,
    approximate: bool,
    /// True when a program still fails in the same way.
    fails: &'a mut dyn FnMut(&Program) -> bool,
    left: usize,
}

pub fn reduce(
    program: Program,
    approximate: bool,
    fails: &mut dyn FnMut(&Program) -> bool,
) -> Program {
    let mut reducer = Reducer {
        program,
        approximate,
        fails,
        left: ATTEMPTS,
    };
    let mut any = true;
    while any && reducer.left > 0 {
        any = reducer.statements();
        any |= reducer.unwrap();
        any |= reducer.expressions();
        any |= reducer.variables();
        any |= reducer.parameters();
    }
    reducer.program
}

/// Counts the blocks, or changes block `n` with `f`.
fn at_block(program: &mut Program, n: usize, f: &mut dyn FnMut(&mut Vec<Stmt>)) -> usize {
    let mut count = 0;
    let mut f = Some(f);
    program.blocks_mut(&mut |block| {
        if count == n
            && let Some(f) = f.take()
        {
            f(block);
        }
        count += 1;
    });
    count
}

/// Expression `n`, counted before its arguments.
fn expression(program: &Program, n: usize) -> Option<Expr> {
    let mut count = 0;
    let mut found = None;
    program.visit(&mut |e| {
        if count == n {
            found = Some(e.clone());
        }
        count += 1;
    });
    found
}

/// The expressions and the statements of the code that runs.
fn size(program: &Program) -> usize {
    let mut size = 0;
    let used = program.used().0;
    for (function, _) in program.functions.iter().zip(used).filter(|f| f.1) {
        crate::tree::visit(&function.body, &mut |stmt| {
            size += 2;
            if let Some(e) = stmt.expr() {
                e.visit(&mut |_| size += 1);
            }
        });
    }
    size
}

/// Puts `new` in place of every read of a variable.
fn replace(program: &mut Program, id: usize, new: &Expr) {
    program.visit_mut(&mut |e| {
        if e.op == Op::Var(id) {
            *e = new.clone();
        }
    });
}

impl Reducer<'_> {
    /// Keeps `program` when it is valid and still fails.
    fn attempt(&mut self, mut program: Program) -> bool {
        drop_idle(&mut program);
        let (functions, vars) = program.used();
        let unused = program.functions.iter_mut().zip(functions);
        for (function, _) in unused.filter(|f| !f.1) {
            function.body.clear();
        }
        for (var, _) in program.vars.iter_mut().zip(vars).filter(|v| !v.1) {
            if let Kind::Constant(_) = var.kind {
                var.kind = Kind::Local;
            }
        }
        if self.left == 0 || program == self.program {
            return false;
        }
        let Ok(output) = check::check(&program, self.approximate) else {
            return false;
        };
        program.tolerance = tolerance(program.target, &output);
        self.left -= 1;
        let fails = (self.fails)(&program);
        if fails {
            self.program = program;
        }
        fails
    }

    fn try_with(&mut self, change: impl FnOnce(&mut Program)) -> bool {
        let mut program = self.program.clone();
        change(&mut program);
        self.attempt(program)
    }

    /// Removes runs of statements, long ones first.
    fn statements(&mut self) -> bool {
        let mut any = false;
        let mut n = 0;
        while n < at_block(&mut self.program, usize::MAX, &mut |_| {}) {
            let mut len = 0;
            at_block(&mut self.program, n, &mut |b| len = b.len());
            let mut run = len;
            while run > 0 {
                let mut start = 0;
                while start < len {
                    let end = (start + run).min(len);
                    let cut = |p: &mut Program| {
                        at_block(p, n, &mut |b| drop(b.drain(start..end)));
                    };
                    if self.try_with(cut) {
                        any = true;
                        at_block(&mut self.program, n, &mut |b| len = b.len());
                    } else {
                        start = end;
                    }
                }
                run /= 2;
            }
            n += 1;
        }
        any
    }

    /// Puts a block in place of the statement around it.
    fn unwrap(&mut self) -> bool {
        let mut any = false;
        let mut n = 0;
        while n < at_block(&mut self.program, usize::MAX, &mut |_| {}) {
            let mut at = 0;
            loop {
                let mut found = None;
                at_block(&mut self.program, n, &mut |b| found = b.get(at).cloned());
                let Some(stmt) = found else { break };
                let inner: Vec<Vec<Stmt>> = stmt.blocks().into_iter().cloned().collect();
                let done = inner.into_iter().any(|mut inner| {
                    if matches!(stmt, Stmt::Switch(..)) && inner.last() == Some(&Stmt::Break) {
                        inner.pop();
                    }
                    self.try_with(|p| {
                        at_block(p, n, &mut |b| drop(b.splice(at..=at, inner.clone())));
                        if let Stmt::Loop(l) = &stmt {
                            replace(p, l.counter, &Expr::literal(&Type::INT, vec![0.0]));
                        }
                    })
                });
                // One trip, or the shortest loop that still fails.
                let shorter = match &stmt {
                    Stmt::Loop(l) if !done => (1..l.count).any(|count| {
                        self.try_with(|p| {
                            at_block(p, n, &mut |b| {
                                if let Stmt::Loop(l) = &mut b[at] {
                                    l.count = count;
                                }
                            });
                        })
                    }),
                    _ => false,
                };
                any |= done || shorter;
                if !done {
                    at += 1;
                }
            }
            n += 1;
        }
        any
    }

    /// Puts an argument or a small number in place of each expression.
    fn expressions(&mut self) -> bool {
        let mut any = false;
        let mut n = 0;
        while let Some(e) = expression(&self.program, n) {
            let mut candidates = Vec::new();
            let size = self.program.size(&e.ty);
            let numbers = [0.0, 1.0].map(|v| Expr::literal(&e.ty, vec![v; size]));
            let simple = numbers.iter().any(|l| l.op == e.op);
            if matches!(e.ty, Type::Num(..)) && !simple {
                candidates.extend(numbers);
            }
            let mut below = Vec::new();
            e.args.iter().for_each(|a| {
                a.visit(&mut |a| {
                    if a.ty == e.ty && !matches!(a.op, Op::Literal(_)) {
                        below.push(a.clone());
                    }
                });
            });
            candidates.extend(below.into_iter().take(6));
            let done = candidates.into_iter().any(|new| {
                self.try_with(|p| {
                    let mut count = 0;
                    let mut new = Some(new);
                    p.visit_mut(&mut |e| {
                        if count == n
                            && let Some(new) = new.take()
                        {
                            *e = new;
                        }
                        count += 1;
                    });
                })
            });
            any |= done;
            if !done {
                n += 1;
            }
        }
        any
    }

    /// Puts the value of a variable in place of the variable, when that is shorter, and
    /// simplifies the values of the global ones.
    fn variables(&mut self) -> bool {
        let mut any = false;
        for id in 0..self.program.vars.len() {
            if !self.program.used().1[id] {
                continue;
            }
            let Var { ty, kind } = self.program.vars[id].clone();
            let values = match &kind {
                Kind::Uniform(values) | Kind::Static(values) => Some(values),
                Kind::Constant(e) => match &e.op {
                    Op::Literal(values) => Some(values),
                    _ => None,
                },
                _ => None,
            };
            if let Some(values) = values {
                any |= [0.0, 1.0].into_iter().any(|v| {
                    let simple = vec![v; values.len()];
                    let done = values.iter().all(|v| *v == 0.0 || *v == 1.0);
                    !done
                        && self.try_with(|p| {
                            p.vars[id].kind = match kind {
                                Kind::Uniform(_) => Kind::Uniform(simple),
                                Kind::Static(_) => Kind::Static(simple),
                                _ => Kind::Constant(Expr::literal(&ty, simple)),
                            };
                        })
                });
                if matches!(kind, Kind::Uniform(_)) {
                    continue;
                }
                let value = Expr::literal(&ty, values.clone());
                let shown = matches!(ty, Type::Num(..));
                any |= shown && self.try_with(|p| replace(p, id, &value));
            }
            if kind == Kind::Local {
                let mut program = self.program.clone();
                let mut value = None;
                program.blocks_mut(&mut |block| {
                    block.retain(|stmt| match stmt {
                        Stmt::Declare(i, e) if *i == id => {
                            value = e.clone();
                            false
                        }
                        _ => true,
                    });
                });
                if let Some(value) = value
                    && matches!(ty, Type::Num(..))
                {
                    replace(&mut program, id, &value);
                    if size(&program) < size(&self.program) {
                        any |= self.attempt(program);
                    }
                }
            }
        }
        any
    }

    /// Removes the parameters that a function does not need.
    fn parameters(&mut self) -> bool {
        let mut any = false;
        for f in 0..self.program.functions.len() {
            let mut i = usize::from(self.program.functions[f].owner.is_some());
            while i < self.program.functions[f].params.len() {
                let id = self.program.functions[f].params[i];
                let ty = self.program.vars[id].ty.clone();
                let written = !matches!(self.program.vars[id].kind, Kind::Param(Mode::In, _));
                let zero = Expr::literal(&ty, vec![0.0; self.program.size(&ty)]);
                let done = self.program.used().0[f]
                    && self.try_with(|p| {
                        p.functions[f].params.remove(i);
                        if !written {
                            replace(p, id, &zero);
                        }
                        p.visit_mut(&mut |e| {
                            if e.op == Op::Call(f) && i < e.args.len() {
                                e.args.remove(i);
                            }
                        });
                    });
                any |= done;
                if !done {
                    i += 1;
                }
            }
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::generate;
    use crate::print::hlsl;
    use crate::tree::Target;

    #[test]
    fn a_reduction_keeps_only_what_fails() {
        let has_floor = |p: &Program| {
            let mut found = false;
            let used = p.used().0;
            p.visit(&mut |e| found |= e.op == Op::Intrinsic("floor"));
            found && *used.last().expect("a main")
        };
        for seed in 0..20 {
            let program = generate(seed, Target::Hlsl2018, false);
            assert!(has_floor(&program), "main reads the floor of an input");
            let small = reduce(program, false, &mut |p| has_floor(p));
            let text = hlsl(&small);
            assert!(check::check(&small, false).is_ok());
            assert!(text.lines().count() <= 5, "seed {seed}:\n{text}");
        }
    }
}
