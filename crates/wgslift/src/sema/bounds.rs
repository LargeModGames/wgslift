//! Leaves out the rule `0 * x = 0` of Direct3D 9 where `x` cannot be infinite or a NaN.
//!
//! The pass follows the shader from its entry point with a bound for each variable: a
//! number that the magnitude of no component exceeds, or infinity when it does not know
//! one. Only the promise `Options::input_limit` about the values of the host makes the
//! bounds useful.

use std::collections::{HashMap, HashSet};

use super::{children_mut, walk_block_mut};
use crate::ir::{
    Access, Arg, BinaryOp, Expr, ExprKind, Literal, Module, Root, Sample, Space, Stmt, UnaryOp,
};
use crate::types::{Scalar, Type};

/// No bound: the value can be infinite or a NaN.
const NONE: f64 = f64::INFINITY;
/// Below the largest `f32`, so the rounding of the shader does not matter.
const LARGEST: f64 = 1e38;
/// The most expressions and copies of bounds to look at. After that, every product keeps
/// the rule.
const BUDGET: usize = 2_000_000;
const MAX_CALL_DEPTH: usize = 64;

type Bounds = HashMap<Root, f64>;

/// How a loop or a switch can be left: the bounds at each `break` and `continue`.
#[derive(Default)]
struct Exits {
    breaks: Vec<Bounds>,
    continues: Vec<Bounds>,
}

struct Follower<'a> {
    module: &'a Module,
    /// The addresses of the products that need the rule.
    needed: HashSet<usize>,
    budget: usize,
    depth: usize,
    exits: Vec<Exits>,
    /// The value and the bounds at each `return` of the current function.
    returns: Vec<(f64, Bounds)>,
}

/// Leaves out the rule where the inputs of `module` do not exceed `limit`.
pub(super) fn drop_zero_rule(module: &mut Module, limit: f32) {
    let mut follower = Follower {
        module,
        needed: HashSet::new(),
        budget: BUDGET,
        depth: 0,
        exits: Vec::new(),
        returns: Vec::new(),
    };
    let limit = finite(f64::from(limit));
    let mut bounds = Bounds::new();
    for (g, global) in module.globals.iter().enumerate() {
        let bound = match (&global.init, global.space) {
            (Some(value), _) => follower.expr(value, &mut bounds),
            (None, Space::Private) if global.builtin.is_none() => 0.0,
            (None, Space::Resource) if !matches!(global.ty, Type::Sampler(_)) => NONE,
            (None, Space::Workgroup) => NONE,
            (None, _) => limit,
        };
        bounds.insert(Root::Global(g), bound);
    }
    for (g, global) in module.globals.iter().enumerate() {
        if let Some(value) = &global.entry_init {
            let bound = follower.expr(value, &mut bounds);
            bounds.insert(Root::Global(g), bound);
        }
    }
    let entry = &module.functions[module.entry];
    let params = entry.params.iter();
    bounds.extend(params.map(|p| (Root::Local(p.local), limit)));
    follower.block(&entry.body, &mut bounds);
    if follower.budget == 0 {
        return;
    }
    let needed = follower.needed;
    for f in &mut module.functions {
        walk_block_mut(&mut f.body, &mut |e| rewrite(e, &needed), &|_| {});
    }
}

/// Replaces the products that are not `needed`, from the inside out, so that the address
/// of each expression is still the one that the follower saw.
fn rewrite(e: &mut Expr, needed: &HashSet<usize>) {
    children_mut(e, &mut |x| rewrite(x, needed));
    if factors(e).is_some() && !needed.contains(&address(e)) {
        let kind = std::mem::replace(&mut e.kind, ExprKind::Construct(Vec::new()));
        if let ExprKind::Select { reject, .. } = kind {
            *e = *reject;
        }
    }
    // The sum of the products of a `dot` with the rule.
    if let ExprKind::Builtin("dot", args) = &mut e.kind
        && let [products, ones] = args.as_mut_slice()
        && number(ones) == Some(1.0)
        && let ExprKind::Binary(BinaryOp::Mul, a, b) = &mut products.kind
        && a.ty == b.ty
    {
        let swap = |x: &mut Expr| std::mem::replace(x, Expr::int(0));
        *args = vec![swap(a), swap(b)];
    }
}

fn address(e: &Expr) -> usize {
    std::ptr::from_ref(e) as usize
}

/// The factors of a product with the rule: `select(a * b, 0, (a == 0) | (b == 0))`.
fn factors(e: &Expr) -> Option<(&Expr, &Expr)> {
    let ExprKind::Select { cond, reject, .. } = &e.kind else {
        return None;
    };
    let ExprKind::Binary(BinaryOp::Mul, a, b) = &reject.kind else {
        return None;
    };
    let ExprKind::Binary(BinaryOp::Or, first, second) = &cond.kind else {
        return None;
    };
    let tests = |test: &Expr, factor: &Expr| matches!(&test.kind, ExprKind::Binary(BinaryOp::Eq, x, _) if *x.as_ref() == *factor);
    (tests(first, a) && tests(second, b)).then_some((a, b))
}

fn finite(bound: f64) -> f64 {
    // A NaN is not a bound either.
    if bound <= LARGEST { bound } else { NONE }
}

fn join(into: &mut Bounds, other: Bounds) {
    for (root, bound) in other {
        let known = into.entry(root).or_insert(bound);
        *known = known.max(bound);
    }
}

/// The join of all, or `None` when no path gets there.
fn join_all(paths: impl IntoIterator<Item = Bounds>) -> Option<Bounds> {
    paths.into_iter().reduce(|mut all, path| {
        join(&mut all, path);
        all
    })
}

impl Follower<'_> {
    /// Answers whether there is any budget left.
    fn spend(&mut self, amount: usize) -> bool {
        self.budget = self.budget.saturating_sub(amount);
        self.budget > 0
    }

    /// Follows a block. Answers whether its end can be reached.
    fn block(&mut self, block: &[Stmt], bounds: &mut Bounds) -> bool {
        block.iter().all(|s| self.stmt(s, bounds))
    }

    fn stmt(&mut self, s: &Stmt, bounds: &mut Bounds) -> bool {
        let copies = match s {
            Stmt::If(..) | Stmt::Loop { .. } | Stmt::Break | Stmt::Continue | Stmt::Return(_) => 1,
            Stmt::Switch(_, cases) => 1 + cases.len(),
            _ => 0,
        };
        if !self.spend(1 + copies * bounds.len()) {
            return false;
        }
        match s {
            Stmt::Local { id, init } => {
                let bound = init.as_ref().map_or(0.0, |e| self.expr(e, bounds));
                bounds.insert(Root::Local(*id), bound);
            }
            Stmt::Assign(place, value) => {
                for access in &place.path {
                    if let Access::Index(i) = access {
                        self.expr(i, bounds);
                    }
                }
                let mut bound = self.expr(value, bounds);
                if !place.path.is_empty() {
                    bound = bound.max(read(place.root, bounds));
                }
                bounds.insert(place.root, bound);
            }
            Stmt::Eval(e) => {
                self.expr(e, bounds);
            }
            Stmt::If(cond, accept, reject) => {
                self.expr(cond, bounds);
                let mut other = bounds.clone();
                let ends = [
                    self.block(accept, bounds).then(|| std::mem::take(bounds)),
                    self.block(reject, &mut other).then_some(other),
                ];
                return replace(bounds, join_all(ends.into_iter().flatten()));
            }
            Stmt::Loop {
                body,
                continuing,
                break_if,
            } => {
                let end = self.follow_loop(body, continuing, break_if.as_ref(), bounds);
                return replace(bounds, end);
            }
            Stmt::Switch(value, cases) => {
                self.expr(value, bounds);
                // No case can match.
                let mut ends = vec![bounds.clone()];
                for (_, body) in cases {
                    let mut state = bounds.clone();
                    self.exits.push(Exits::default());
                    let falls = self.block(body, &mut state);
                    let exits = self.exits.pop().unwrap_or_default();
                    ends.extend(falls.then_some(state));
                    ends.extend(exits.breaks);
                    if let Some(outer) = self.exits.last_mut() {
                        outer.continues.extend(exits.continues);
                    }
                }
                return replace(bounds, join_all(ends));
            }
            Stmt::Break => {
                let exits = self.exits.last_mut();
                exits
                    .into_iter()
                    .for_each(|e| e.breaks.push(bounds.clone()));
                return false;
            }
            Stmt::Continue => {
                let exits = self.exits.last_mut();
                exits
                    .into_iter()
                    .for_each(|e| e.continues.push(bounds.clone()));
                return false;
            }
            Stmt::Return(value) => {
                let bound = value.as_ref().map_or(0.0, |e| self.expr(e, bounds));
                self.returns.push((bound, bounds.clone()));
                return false;
            }
            Stmt::Discard => {}
            Stmt::Block(block) => return self.block(block, bounds),
        }
        true
    }

    /// Follows a loop until no pass makes a bound larger. A bound that grows in the
    /// second pass has no end.
    fn follow_loop(
        &mut self,
        body: &[Stmt],
        continuing: &[Stmt],
        break_if: Option<&Expr>,
        start: &Bounds,
    ) -> Option<Bounds> {
        let mut start = start.clone();
        let mut pass = 0;
        while self.spend(start.len()) {
            let mut state = start.clone();
            self.exits.push(Exits::default());
            let falls = self.block(body, &mut state);
            let exits = self.exits.pop().unwrap_or_default();
            let next = exits.continues.into_iter().chain(falls.then_some(state));
            let mut next = join_all(next);
            if let Some(next) = &mut next {
                self.block(continuing, next);
                break_if.map(|e| self.expr(e, next));
            }
            let mut grows = false;
            for (root, bound) in &mut start {
                let after = next.as_ref().map_or(0.0, |next| read(*root, next));
                if after > *bound {
                    *bound = if pass == 0 { after } else { NONE };
                    grows = true;
                }
            }
            if !grows {
                let last = next.filter(|_| break_if.is_some());
                return join_all(exits.breaks.into_iter().chain(last));
            }
            pass += 1;
        }
        None
    }

    fn call(&mut self, function: usize, args: &[Arg], bounds: &mut Bounds) -> f64 {
        let function = &self.module.functions[function];
        let globals = bounds.iter().filter(|(root, _)| is_global(root));
        let mut inner: Bounds = globals.map(|(root, bound)| (*root, *bound)).collect();
        for (param, arg) in function.params.iter().zip(args) {
            let bound = match arg {
                Arg::Value(e) => self.expr(e, bounds),
                Arg::Ref(id) => read(Root::Local(*id), bounds),
            };
            inner.insert(Root::Local(param.local), bound);
        }
        self.depth += 1;
        self.spend(match self.depth {
            0..MAX_CALL_DEPTH => bounds.len(),
            _ => usize::MAX,
        });
        let exits = std::mem::take(&mut self.exits);
        let returns = std::mem::take(&mut self.returns);
        if self.block(&function.body, &mut inner) {
            self.returns.push((0.0, inner));
        }
        self.exits = exits;
        let returns = std::mem::replace(&mut self.returns, returns);
        self.depth -= 1;
        let value = returns.iter().map(|(bound, _)| *bound).fold(0.0, f64::max);
        // Without an end, the code after the call never runs.
        let Some(end) = join_all(returns.into_iter().map(|(_, bounds)| bounds)) else {
            return value;
        };
        bounds.extend(end.iter().filter(|(root, _)| is_global(root)));
        for (param, arg) in function.params.iter().zip(args) {
            if let Arg::Ref(id) = arg {
                bounds.insert(Root::Local(*id), read(Root::Local(param.local), &end));
            }
        }
        value
    }

    fn expr(&mut self, e: &Expr, bounds: &mut Bounds) -> f64 {
        if !self.spend(1) {
            return NONE;
        }
        if let Some((a, b)) = factors(e) {
            let (a, b) = (self.expr(a, bounds), self.expr(b, bounds));
            if a.max(b) == NONE {
                self.needed.insert(address(e));
            }
            return finite(a * b);
        }
        let bound = match &e.kind {
            ExprKind::Literal(Literal::Float(v)) => finite(f64::from(v.abs())),
            ExprKind::Literal(_) => 0.0,
            ExprKind::Var(root) => read(*root, bounds),
            ExprKind::Field(x, _)
            | ExprKind::Swizzle(x, _)
            | ExprKind::Convert(x)
            | ExprKind::Splat(x)
            | ExprKind::Constant(x, _)
            | ExprKind::Unary(UnaryOp::Neg | UnaryOp::Not | UnaryOp::BitNot, x) => {
                self.expr(x, bounds)
            }
            ExprKind::Index(x, i) => {
                self.expr(i, bounds);
                self.expr(x, bounds)
            }
            ExprKind::Bitcast(x) | ExprKind::Address(x) => {
                self.expr(x, bounds);
                NONE
            }
            ExprKind::Construct(parts) => {
                let parts = parts.iter().map(|x| self.expr(x, bounds));
                parts.fold(0.0, f64::max)
            }
            ExprKind::Select {
                cond,
                accept,
                reject,
            } => {
                self.expr(cond, bounds);
                let accept = self.expr(accept, bounds);
                accept.max(self.expr(reject, bounds))
            }
            ExprKind::Binary(op, a, b) => {
                let (x, y) = (self.expr(a, bounds), self.expr(b, bounds));
                match op {
                    BinaryOp::Add | BinaryOp::Sub => finite(x + y),
                    // A component of a matrix product is a sum of up to 4 products.
                    BinaryOp::Mul => finite(4.0 * x * y),
                    BinaryOp::Div => number(b).map_or(NONE, |b| finite(x / b.abs())),
                    _ => NONE,
                }
            }
            ExprKind::Call(f, args) => self.call(*f, args, bounds),
            ExprKind::Sample {
                sampler,
                coords,
                kind,
            } => {
                self.expr(coords, bounds);
                match kind {
                    Sample::Plain => {}
                    Sample::Level(x) | Sample::Bias(x) => {
                        self.expr(x, bounds);
                    }
                    Sample::Grad(dx, dy) => {
                        self.expr(dx, bounds);
                        self.expr(dy, bounds);
                    }
                }
                self.expr(sampler, bounds)
            }
            ExprKind::Builtin(name, args) => {
                // A value between two finite ones, also for a NaN: `max(NaN, low)` is `low`.
                if let [x, high] = args.as_slice()
                    && let ExprKind::Builtin(inner, args) = &x.kind
                    && let [x, low] = args.as_slice()
                    && matches!((*name, *inner), ("min", "max") | ("max", "min"))
                {
                    let either = self.expr(x, bounds).min(self.expr(low, bounds));
                    either.max(self.expr(high, bounds))
                } else {
                    let values: Vec<f64> = args.iter().map(|x| self.expr(x, bounds)).collect();
                    builtin(name, args, &values)
                }
            }
        };
        match e.ty.scalar() {
            Some(Scalar::Bool) => 1.0,
            Some(Scalar::Int | Scalar::Uint) => f64::from(u32::MAX),
            _ => bound,
        }
    }
}

fn is_global(root: &Root) -> bool {
    matches!(root, Root::Global(_))
}

fn read(root: Root, bounds: &Bounds) -> f64 {
    bounds.get(&root).copied().unwrap_or(NONE)
}

/// Goes on with the bounds `end`, if a path gets there.
fn replace(bounds: &mut Bounds, end: Option<Bounds>) -> bool {
    let falls = end.is_some();
    *bounds = end.unwrap_or_default();
    falls
}

/// The bound of a WGSL function for the bounds of its arguments.
fn builtin(name: &str, args: &[Expr], bounds: &[f64]) -> f64 {
    let all = bounds.iter().copied().fold(0.0, f64::max);
    let when_finite = |bound: f64| if all == NONE { NONE } else { finite(bound) };
    match (name, bounds) {
        // For a NaN, `min` and `max` give the other argument.
        ("saturate" | "step", _) => 1.0,
        ("clamp", [_, low, high]) => low.max(*high),
        ("abs" | "min" | "max" | "transpose", _) => all,
        ("sin" | "cos" | "sign" | "fract", _) => when_finite(1.0),
        ("atan", _) => when_finite(2.0),
        ("floor" | "ceil" | "round" | "trunc", _) => when_finite(all + 1.0),
        ("mix", [a, b, t]) => when_finite((a + b) * (1.0 + t)),
        ("dot" | "cross", [a, b]) => finite(4.0 * a * b),
        // The largest square must fit in a float.
        ("length" | "distance", _) => finite(16.0 * all * all).sqrt(),
        ("dpdx" | "dpdy" | "fwidth", _) => when_finite(4.0 * all),
        ("exp" | "exp2", _) => finite(all.exp()),
        ("pow", [base, _]) if is_positive(&args[0]) => match number(&args[1]) {
            Some(power) if power > 0.0 => finite(base.max(1.0).powf(power)),
            _ => NONE,
        },
        ("sqrt", _) if is_positive(&args[0]) => when_finite(all.max(1.0)),
        _ => NONE,
    }
}

/// The value is not below 0.
fn is_positive(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Builtin("abs" | "saturate" | "length" | "distance", _) => true,
        ExprKind::Builtin("dot", args) => args[0] == args[1],
        _ => number(e).is_some_and(|v| v > 0.0),
    }
}

/// The value of a constant that is neither 0 nor so small that a GPU can make it 0.
fn number(e: &Expr) -> Option<f64> {
    match &e.kind {
        ExprKind::Literal(Literal::Float(v)) if v.is_normal() => Some(f64::from(*v)),
        ExprKind::Splat(x) => number(x),
        _ => None,
    }
}
