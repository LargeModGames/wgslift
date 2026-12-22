//! Gives the offsets of texture functions the constant values that WGSL needs.
//!
//! FXC and DXC copy loops and functions until such a value is constant. This pass does
//! so too, but only for a loop or a function that an offset depends on. It walks the
//! program from the entry point with the values of the locals that it knows.

use std::collections::{HashMap, HashSet};

use wgslift_syntax::Span;

use super::fold::{self, Value};
use super::{children_mut, has_call, read_locals, visit_block, visit_expr};
use crate::ir::{
    Access, Arg, Block, Expr, ExprKind, Function, Literal, Module, ParamDir, Place, Root, Stmt,
};
use crate::types::Type;

/// The most statements that the walk passes.
const MAX_STEPS: usize = 1 << 16;
/// The most functions that the pass adds.
const MAX_COPIES: usize = 1024;

type Problem = (Span, String);

/// The locals with a known value. It is never `None`.
type Env = HashMap<usize, Option<Value>>;

/// How a list of statements ends.
#[derive(PartialEq)]
enum End {
    Next,
    Break,
    Continue,
    Return,
}

struct Unroller<'m> {
    module: &'m mut Module,
    /// The functions before the pass.
    sources: Vec<Function>,
    /// The locals of each function that an offset depends on.
    needed: Vec<HashSet<usize>>,
    /// The first offset that each function needs.
    sites: Vec<Option<Span>>,
    /// The functions for constant arguments, by the function and the arguments.
    copies: HashMap<(usize, String), usize>,
    /// The functions to walk: the new one, its source and the known parameters.
    queue: Vec<(usize, usize, Env)>,
    /// The needed locals of the current function.
    current: HashSet<usize>,
    steps: usize,
    problems: Vec<Problem>,
}

/// Replaces each `ExprKind::Constant` that the entry point reaches by its value.
pub(super) fn unroll(module: &mut Module) -> Result<(), Vec<Problem>> {
    let sites = sites(module);
    if sites.iter().all(Option::is_none) {
        return Ok(());
    }
    let mut u = Unroller {
        sources: module.functions.clone(),
        needed: needed(module),
        sites,
        copies: HashMap::new(),
        queue: Vec::new(),
        current: HashSet::new(),
        steps: 0,
        problems: Vec::new(),
        module,
    };
    let mut values: Vec<&mut Expr> = Vec::new();
    let mut globals = std::mem::take(&mut u.module.globals);
    for g in &mut globals {
        values.extend(g.init.iter_mut().chain(&mut g.entry_init));
    }
    for value in values {
        u.expr(value, &mut Env::new());
    }
    u.module.globals = globals;
    let entry = u.module.entry;
    u.request(entry, Env::new());
    while let Some((target, source, mut env)) = u.queue.pop() {
        u.function(target, source, &mut env);
    }
    if u.steps > MAX_STEPS {
        let site = u.sites.iter().flatten().next().copied();
        let message = "the loops around the offsets have too many passes to unroll";
        u.problems
            .extend(site.map(|site| (site, message.to_string())));
    }
    u.problems.sort_by_key(|(span, _)| (span.file, span.start));
    u.problems.dedup();
    match u.problems.is_empty() {
        true => Ok(()),
        false => Err(u.problems),
    }
}

/// The first `ExprKind::Constant` in each function or in the functions that it calls.
fn sites(module: &Module) -> Vec<Option<Span>> {
    let mut sites = vec![None; module.functions.len()];
    let callers = callers(module);
    let mut queue = Vec::new();
    for (i, f) in module.functions.iter().enumerate() {
        let mut find = |e: &Expr| {
            if let ExprKind::Constant(_, span) = e.kind {
                sites[i] = sites[i].or(Some(span));
            }
        };
        visit_block(&f.body, &mut find, &mut |_| {});
        if sites[i].is_some() {
            queue.push(i);
        }
    }
    while let Some(f) = queue.pop() {
        for &caller in &callers[f] {
            if sites[caller].is_none() {
                sites[caller] = sites[f];
                queue.push(caller);
            }
        }
    }
    sites
}

fn callers(module: &Module) -> Vec<Vec<usize>> {
    let mut callers = vec![Vec::new(); module.functions.len()];
    for (i, f) in module.functions.iter().enumerate() {
        let mut calls = Vec::new();
        visit_block(
            &f.body,
            &mut |e| super::push_call(e, &mut calls),
            &mut |_| {},
        );
        calls.sort_unstable();
        calls.dedup();
        calls.into_iter().for_each(|c| callers[c].push(i));
    }
    callers
}

/// The locals of each function that an offset depends on.
fn needed(module: &Module) -> Vec<HashSet<usize>> {
    let callers = callers(module);
    let mut needed = vec![HashSet::new(); module.functions.len()];
    let mut queue: Vec<usize> = (0..module.functions.len()).rev().collect();
    let mut waits = vec![true; module.functions.len()];
    while let Some(f) = queue.pop() {
        waits[f] = false;
        let function = &module.functions[f];
        let mut set = std::mem::take(&mut needed[f]);
        let mut find = |e: &Expr| match &e.kind {
            ExprKind::Constant(x, _) => locals_in(x, &mut set),
            ExprKind::Call(callee, args) => {
                for (p, arg) in module.functions[*callee].params.iter().zip(args) {
                    match arg {
                        Arg::Value(v) if needed[*callee].contains(&p.local) => {
                            locals_in(v, &mut set);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        };
        visit_block(&function.body, &mut find, &mut |_| {});
        let mut size = 0;
        while size != set.len() {
            size = set.len();
            depend(&function.body, false, &mut set);
        }
        let is_param = |id: &usize| function.params.iter().any(|p| p.local == *id);
        let before = std::mem::replace(&mut needed[f], set);
        if needed[f].iter().any(is_param) && before != needed[f] {
            for &caller in &callers[f] {
                if !std::mem::replace(&mut waits[caller], true) {
                    queue.push(caller);
                }
            }
        }
    }
    needed
}

fn locals_in(e: &Expr, set: &mut HashSet<usize>) {
    visit_expr(e, &mut |e| {
        if let ExprKind::Var(Root::Local(id)) = e.kind {
            set.insert(id);
        }
    });
}

/// Adds the locals that the values in `set` depend on. `jumps` tells that a `break` or
/// `continue` here changes one of them.
fn depend(block: &[Stmt], jumps: bool, set: &mut HashSet<usize>) {
    for s in block.iter().rev() {
        match s {
            Stmt::Local { id, init: Some(e) } if set.contains(id) => locals_in(e, set),
            Stmt::Assign(place, value) if matches!(place.root, Root::Local(id) if set.contains(&id)) =>
            {
                locals_in(value, set);
                for access in &place.path {
                    if let Access::Index(i) = access {
                        locals_in(i, set);
                    }
                }
            }
            Stmt::If(cond, a, b) => {
                depend(a, jumps, set);
                depend(b, jumps, set);
                let changes = |b: &[Stmt]| assigned(b).any(|id| set.contains(&id));
                if changes(a) || changes(b) || jumps && (has_jump(a, true) || has_jump(b, true)) {
                    locals_in(cond, set);
                }
            }
            Stmt::Loop {
                body,
                continuing,
                break_if,
            } => {
                let changed = assigned(body).chain(assigned(continuing));
                let jumps = changed.into_iter().any(|id| set.contains(&id));
                depend(continuing, jumps, set);
                depend(body, jumps, set);
                if let Some(e) = break_if
                    && jumps
                {
                    locals_in(e, set);
                }
            }
            Stmt::Switch(value, cases) => {
                cases.iter().for_each(|(_, b)| depend(b, jumps, set));
                if cases
                    .iter()
                    .any(|(_, b)| assigned(b).any(|id| set.contains(&id)))
                {
                    locals_in(value, set);
                }
            }
            Stmt::Block(b) => depend(b, jumps, set),
            _ => {}
        }
    }
}

/// The locals that `block` changes.
fn assigned(block: &[Stmt]) -> std::vec::IntoIter<usize> {
    let mut changed = Vec::new();
    let mut refs = Vec::new();
    let mut find = |e: &Expr| {
        if let ExprKind::Call(_, args) = &e.kind {
            refs.extend(args.iter().filter_map(|a| match a {
                Arg::Ref(id) => Some(*id),
                Arg::Value(_) => None,
            }));
        }
    };
    visit_block(block, &mut find, &mut |root| {
        if let Root::Local(id) = root {
            changed.push(id);
        }
    });
    changed.extend(refs);
    changed.into_iter()
}

/// `block` has a `continue`, or with `breaks` a `break`, for the loop around it.
pub(super) fn has_jump(block: &[Stmt], breaks: bool) -> bool {
    block.iter().any(|s| match s {
        Stmt::Break => breaks,
        Stmt::Continue => true,
        Stmt::If(_, a, b) => has_jump(a, breaks) || has_jump(b, breaks),
        Stmt::Block(b) => has_jump(b, breaks),
        Stmt::Switch(_, cases) => cases.iter().any(|(_, b)| has_jump(b, false)),
        _ => false,
    })
}

/// Removes the `break` or `continue` at the end of `block`.
fn drop_jump(block: &mut Block) {
    match block.last_mut() {
        Some(Stmt::Block(b)) => drop_jump(b),
        _ => {
            block.pop();
        }
    }
}

fn same(a: &Value, b: &Value) -> bool {
    a.len() == b.len() && a.iter().zip(&**b).all(|(a, b)| bits(*a) == bits(*b))
}

fn bits(l: Literal) -> (u8, u32) {
    match l {
        Literal::Bool(b) => (0, u32::from(b)),
        Literal::Int(i) => (1, i as u32),
        Literal::Uint(u) => (2, u),
        Literal::Float(f) => (3, f.to_bits()),
    }
}

impl Unroller<'_> {
    /// The function `f` for the constant parameters `env`.
    fn request(&mut self, f: usize, env: Env) -> usize {
        let mut key: Vec<_> = env
            .iter()
            .map(|(id, v)| {
                let v = v.iter().flat_map(|v| v.iter().map(|l| bits(*l)));
                (*id, v.collect::<Vec<_>>())
            })
            .collect();
        key.sort_unstable();
        let key = (f, format!("{key:?}"));
        if let Some(&copy) = self.copies.get(&key) {
            return copy;
        }
        let first = !self.copies.values().any(|&copy| copy == f);
        let target = if first {
            f
        } else {
            self.module.functions.push(self.sources[f].clone());
            self.module.functions.len() - 1
        };
        self.copies.insert(key, target);
        self.queue.push((target, f, env));
        target
    }

    fn function(&mut self, target: usize, source: usize, env: &mut Env) {
        let mut function = self.sources[source].clone();
        self.current = self.needed[source].clone();
        let mut body = Vec::new();
        let known = |id: &usize| env.contains_key(id);
        for p in function.params.iter().filter(|p| known(&p.local)) {
            let value = env[&p.local].as_ref().expect("a known value");
            let ty = &function.locals[p.local].ty;
            let init = Some(fold::literal(value, ty, &self.module.structs));
            body.push(Stmt::Local { id: p.local, init });
        }
        function.params.retain(|p| !known(&p.local));
        self.block(&function.body, env, &mut body);
        // The counters of the loops that are gone.
        for _ in 0..4 {
            let mut read = HashSet::new();
            read_locals(&body, &mut read);
            let current = &self.current;
            drop_unread(&mut body, &|id| {
                current.contains(&id) && !read.contains(&id)
            });
        }
        function.body = body;
        self.module.functions[target] = function;
    }

    /// Adds the statements of `block` to `out`. What comes after a jump is left out.
    fn block(&mut self, block: &[Stmt], env: &mut Env, out: &mut Block) -> End {
        for s in block {
            self.steps += 1;
            if self.steps > MAX_STEPS {
                return End::Next;
            }
            let end = self.stmt(s, env, out);
            if end != End::Next {
                return end;
            }
        }
        End::Next
    }

    fn stmt(&mut self, s: &Stmt, env: &mut Env, out: &mut Block) -> End {
        let mut s = s.clone();
        match &mut s {
            Stmt::Local { id, init } => {
                init.iter_mut().for_each(|e| self.expr(e, env));
                env.remove(id);
                if let Some(e) = init {
                    self.learn(*id, e, env);
                }
            }
            Stmt::Assign(place, value) => {
                self.expr(value, env);
                for access in &mut place.path {
                    if let Access::Index(i) = access {
                        self.expr(i, env);
                    }
                }
                self.assign(place, value, env);
            }
            Stmt::Eval(e) => self.expr(e, env),
            Stmt::If(cond, a, b) => {
                self.expr(cond, env);
                if let Some([Literal::Bool(cond)]) = self.value(cond, env).as_deref() {
                    let mut taken = Vec::new();
                    let end = self.block(if *cond { a } else { b }, env, &mut taken);
                    nest(taken, out);
                    return end;
                }
                let mut other = env.clone();
                let (then, otherwise) = (std::mem::take(a), std::mem::take(b));
                self.block(&then, env, a);
                self.block(&otherwise, &mut other, b);
                env.retain(|id, v| match (v, other.get(id)) {
                    (Some(v), Some(Some(o))) => same(v, o),
                    _ => false,
                });
            }
            Stmt::Loop { .. } => return self.loop_stmt(s, env, out),
            Stmt::Switch(value, cases) => {
                self.expr(value, env);
                for (_, body) in cases.iter_mut() {
                    let old = std::mem::take(body);
                    self.block(&old, &mut env.clone(), body);
                }
                for (_, body) in cases {
                    assigned(body).for_each(|id| drop(env.remove(&id)));
                }
            }
            Stmt::Return(value) => {
                value.iter_mut().for_each(|e| self.expr(e, env));
                out.push(s);
                return End::Return;
            }
            Stmt::Block(b) => {
                let mut inner = Vec::new();
                let end = self.block(b, env, &mut inner);
                nest(inner, out);
                return end;
            }
            Stmt::Break => {
                out.push(s);
                return End::Break;
            }
            Stmt::Continue => {
                out.push(s);
                return End::Continue;
            }
            Stmt::Discard => {}
        }
        out.push(s);
        End::Next
    }

    /// Keeps the loop when each offset in it is constant. Otherwise adds one copy of the
    /// body for each pass, when the number of passes is constant.
    fn loop_stmt(&mut self, s: Stmt, env: &mut Env, out: &mut Block) -> End {
        let Stmt::Loop {
            body,
            continuing,
            break_if,
        } = &s
        else {
            unreachable!("a loop");
        };
        let start = env.clone();
        let problems = self.problems.len();
        assigned(body)
            .chain(assigned(continuing))
            .for_each(|id| drop(env.remove(&id)));
        let mut inner = env.clone();
        let (mut kept, mut step) = (Vec::new(), Vec::new());
        self.block(body, &mut inner, &mut kept);
        let mut inner = env.clone();
        self.block(continuing, &mut inner, &mut step);
        let mut exit = break_if.clone();
        exit.iter_mut().for_each(|e| self.expr(e, &mut inner));
        if self.problems.len() > problems {
            let found = self.problems.split_off(problems);
            let functions = self.module.functions.len();
            let (copies, queued) = (self.copies.clone(), self.queue.len());
            let mut known = start;
            if let Some((mut passes, end)) =
                self.passes(body, continuing, break_if.as_ref(), &mut known)
                && self.problems.len() == problems
            {
                *env = known;
                out.append(&mut passes);
                return end;
            }
            self.module.functions.truncate(functions);
            self.copies = copies;
            self.queue.truncate(queued);
            self.problems.truncate(problems);
            self.problems.extend(found);
        }
        out.push(Stmt::Loop {
            body: kept,
            continuing: step,
            break_if: exit,
        });
        End::Next
    }

    /// The passes of a loop one after the other, when their number is constant. A `break`
    /// under another condition leaves a loop around them that runs once.
    fn passes(
        &mut self,
        body: &[Stmt],
        continuing: &[Stmt],
        break_if: Option<&Expr>,
        env: &mut Env,
    ) -> Option<(Block, End)> {
        let mut passes = Vec::new();
        let mut breaks = false;
        let finish = |mut passes: Block, end: End, breaks: bool, env: &mut Env| {
            if !breaks {
                return Some((passes, end));
            }
            if end == End::Next {
                passes.push(Stmt::Break);
            }
            assigned(&passes).for_each(|id| drop(env.remove(&id)));
            let once = Stmt::Loop {
                body: passes,
                continuing: Vec::new(),
                break_if: None,
            };
            Some((vec![once], End::Next))
        };
        loop {
            let mut pass = Vec::new();
            let end = self.block(body, env, &mut pass);
            if matches!(end, End::Break | End::Continue) {
                drop_jump(&mut pass);
            }
            if self.steps > MAX_STEPS || has_jump(&pass, false) {
                return None;
            }
            breaks |= has_jump(&pass, true);
            if matches!(end, End::Break | End::Return) {
                nest(pass, &mut passes);
                let end = if end == End::Break { End::Next } else { end };
                return finish(passes, end, breaks, env);
            }
            self.block(continuing, env, &mut pass);
            nest(pass, &mut passes);
            if let Some(e) = break_if {
                let mut e = e.clone();
                self.expr(&mut e, env);
                match self.value(&e, env).as_deref() {
                    Some([Literal::Bool(true)]) => return finish(passes, End::Next, breaks, env),
                    Some(_) => {}
                    None => return None,
                }
            }
        }
    }

    fn value(&self, e: &Expr, env: &Env) -> Option<Value> {
        fold::value(e, self.module, Some(env))
    }

    /// Remembers the value of local `id` when an offset needs it.
    fn learn(&self, id: usize, e: &Expr, env: &mut Env) {
        if self.current.contains(&id)
            && let Some(value) = self.value(e, env)
        {
            env.insert(id, Some(value));
        }
    }

    fn assign(&self, place: &Place, value: &Expr, env: &mut Env) {
        let Root::Local(id) = place.root else {
            return;
        };
        match (place.path.as_slice(), env.remove(&id)) {
            ([], _) => self.learn(id, value, env),
            ([Access::Component(c)], Some(Some(old))) => {
                if let Some([new]) = self.value(value, env).as_deref() {
                    env.insert(id, Some(old.with(usize::from(*c), *new)));
                }
            }
            _ => {}
        }
    }

    fn expr(&mut self, e: &mut Expr, env: &mut Env) {
        children_mut(e, &mut |x| self.expr(x, env));
        match &mut e.kind {
            ExprKind::Var(Root::Local(id))
                if matches!(e.ty, Type::Scalar(_) | Type::Vector(..)) =>
            {
                if let Some(Some(value)) = env.get(id) {
                    *e = fold::literal(value, &e.ty, &self.module.structs);
                }
            }
            ExprKind::Constant(x, span) => {
                let fits = |l: &Literal| matches!(l, Literal::Int(i) if (-8..8).contains(i));
                match self.value(x, env).filter(|v| v.iter().all(fits)) {
                    Some(value) => *e = fold::literal(&value, &e.ty, &self.module.structs),
                    None => self.report(*span),
                }
            }
            ExprKind::Call(f, args) => {
                if let Some(site) = self.sites.get(*f).copied().flatten() {
                    self.call(f, args, site, env);
                }
                for arg in args {
                    if let Arg::Ref(id) = arg {
                        env.remove(id);
                    }
                }
            }
            _ => {}
        }
    }

    /// Calls the copy of `f` for the constant arguments that its offsets need.
    fn call(&mut self, f: &mut usize, args: &mut Vec<Arg>, site: Span, env: &Env) {
        let params = &self.sources[*f].params;
        let mut known = Env::new();
        for (p, arg) in params.iter().zip(&*args) {
            if !self.needed[*f].contains(&p.local) {
                continue;
            }
            match arg {
                Arg::Value(v) if p.dir == ParamDir::In => {
                    let Some(value) = self.value(v, env) else {
                        return self.report(site);
                    };
                    known.insert(p.local, Some(value));
                }
                _ => return self.report(site),
            }
        }
        if self.module.functions.len() >= self.sources.len() + MAX_COPIES {
            return self.report(site);
        }
        let mut params = params.iter();
        args.retain(|_| !params.next().is_some_and(|p| known.contains_key(&p.local)));
        *f = self.request(*f, known);
    }

    fn report(&mut self, span: Span) {
        let message = "an offset must be a constant from -8 to 7; the number of passes of the \
                       loops around it must be constant too";
        self.problems.push((span, message.to_string()));
    }
}

/// Adds `block` to `out`, in braces when it declares something.
fn nest(block: Block, out: &mut Block) {
    if block.iter().any(|s| matches!(s, Stmt::Local { .. })) {
        out.push(Stmt::Block(block));
    } else {
        out.extend(block);
    }
}

fn drop_unread(block: &mut Block, unread: &dyn Fn(usize) -> bool) {
    for mut s in std::mem::take(block) {
        match &mut s {
            Stmt::Local { id, init } if unread(*id) && !init.as_ref().is_some_and(has_call) => {
                continue;
            }
            Stmt::Assign(place, value)
                if matches!(place.root, Root::Local(id) if unread(id)) && !has_call(value) =>
            {
                continue;
            }
            Stmt::If(_, a, b) => {
                drop_unread(a, unread);
                drop_unread(b, unread);
            }
            Stmt::Loop {
                body, continuing, ..
            } => {
                drop_unread(body, unread);
                drop_unread(continuing, unread);
            }
            Stmt::Switch(_, cases) => cases.iter_mut().for_each(|(_, b)| drop_unread(b, unread)),
            Stmt::Block(b) => {
                drop_unread(b, unread);
                nest(std::mem::take(b), block);
                continue;
            }
            _ => {}
        }
        block.push(s);
    }
}
