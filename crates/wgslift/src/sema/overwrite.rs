//! Finds the private variables that the entry point overwrites before it reads them.

use std::collections::HashMap;

use super::expr::Effects;
use super::visit_expr;
use crate::ir::{Access, Arg, Block, Expr, ExprKind, Module, Root, Stmt};
use crate::types::Type;

/// One bit for each component that has a new value.
type Written = u8;
const ALL: Written = u8::MAX;

/// True when `block` can use the value that global `global` has before it.
pub(super) fn reads_first(
    block: &Block,
    global: usize,
    module: &Module,
    functions: &[Effects],
) -> bool {
    let size = module.globals[global].ty.size().unwrap_or(0);
    let mut scan = Scan {
        global,
        // The bits of the components that a scalar or a vector does not have.
        absent: if size == 0 { 0 } else { ALL << size },
        module,
        functions,
        reads: false,
        breaks: ALL,
        continues: ALL,
        returns: ALL,
        calls: HashMap::new(),
    };
    scan.block(block, scan.absent);
    scan.reads
}

struct Scan<'a> {
    global: usize,
    absent: Written,
    module: &'a Module,
    functions: &'a [Effects],
    reads: bool,
    /// What every `break` and `continue` of the innermost loop or switch has written.
    breaks: Written,
    continues: Written,
    /// What every `return` of the current function has written.
    returns: Written,
    /// What a function has written at its end, for what was written before the call.
    calls: HashMap<(usize, Written), Written>,
}

impl Scan<'_> {
    /// What is written after `block`; `ALL` when its end is not reached.
    fn block(&mut self, block: &Block, mut written: Written) -> Written {
        for s in block {
            written = self.stmt(s, written);
        }
        written
    }

    fn stmt(&mut self, s: &Stmt, written: Written) -> Written {
        match s {
            Stmt::Local { init, .. } => init.as_ref().map_or(written, |e| self.value(e, written)),
            Stmt::Eval(e) => self.value(e, written),
            Stmt::Assign(place, value) => {
                let before = written;
                let written = self.value(value, written);
                for step in &place.path {
                    if let Access::Index(i) = step {
                        self.read(i, before);
                    }
                }
                match place.path.as_slice() {
                    _ if place.root != Root::Global(self.global) => written,
                    [] => ALL,
                    [Access::Component(c)] if self.is_vector() => written | 1 << c,
                    _ => written,
                }
            }
            Stmt::If(cond, then, otherwise) => {
                self.read(cond, written);
                self.block(then, written) & self.block(otherwise, written)
            }
            Stmt::Switch(value, cases) => {
                self.read(value, written);
                let breaks = std::mem::replace(&mut self.breaks, ALL);
                let mut after = ALL;
                for (_, body) in cases {
                    after &= self.block(body, written);
                }
                after & std::mem::replace(&mut self.breaks, breaks)
            }
            Stmt::Loop {
                body,
                continuing,
                break_if,
            } => {
                let breaks = std::mem::replace(&mut self.breaks, ALL);
                let continues = std::mem::replace(&mut self.continues, ALL);
                let end = self.block(body, written) & self.continues;
                let end = self.block(continuing, end);
                let mut after = self.breaks;
                if let Some(e) = break_if {
                    self.read(e, end);
                    after &= end;
                }
                self.breaks = breaks;
                self.continues = continues;
                after
            }
            Stmt::Break => {
                self.breaks &= written;
                ALL
            }
            Stmt::Continue => {
                self.continues &= written;
                ALL
            }
            Stmt::Return(value) => {
                let written = value.as_ref().map_or(written, |e| self.value(e, written));
                self.returns &= written;
                ALL
            }
            Stmt::Discard => written,
            Stmt::Block(b) => self.block(b, written),
        }
    }

    /// Reads the value of a statement. Answers what is written after it: only a call that
    /// is the whole value is followed.
    fn value(&mut self, e: &Expr, written: Written) -> Written {
        let ExprKind::Call(f, args) = &e.kind else {
            self.read(e, written);
            return written;
        };
        for arg in args {
            if let Arg::Value(e) = arg {
                self.read(e, written);
            }
        }
        if let Some(after) = self.calls.get(&(*f, written)) {
            return *after;
        }
        let outer = [&mut self.breaks, &mut self.continues, &mut self.returns]
            .map(|x| std::mem::replace(x, ALL));
        let module = self.module;
        let after = self.block(&module.functions[*f].body, written) & self.returns;
        [self.breaks, self.continues, self.returns] = outer;
        self.calls.insert((*f, written), after);
        after
    }

    fn is_vector(&self) -> bool {
        matches!(self.module.globals[self.global].ty, Type::Vector(..))
    }

    /// Notes when `e` reads a component that has no new value.
    fn read(&mut self, e: &Expr, written: Written) {
        if written == ALL || self.reads {
            return;
        }
        let variable =
            |e: &Expr| matches!(e.kind, ExprKind::Var(Root::Global(g)) if g == self.global);
        let mut whole = 0;
        let mut parts = 0;
        let mut needed = 0;
        visit_expr(e, &mut |e| match &e.kind {
            ExprKind::Swizzle(x, comps) if variable(x) => {
                parts += 1;
                comps.iter().for_each(|c| needed |= 1 << c);
            }
            ExprKind::Call(f, _) => match self.functions.get(*f) {
                Some(callee) if !callee.reads_global(self.global) => {}
                _ => whole += 1,
            },
            _ if variable(e) => whole += 1,
            _ => {}
        });
        // The variable of a swizzle is visited too.
        self.reads = whole > parts || needed & !written != 0;
    }
}
