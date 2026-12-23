//! Gives the offsets of texture functions the constant values that WGSL needs.
//!
//! FXC and DXC copy loops and functions until such a value is constant. This pass does
//! so too, but only for a loop or a function that an offset depends on. It walks the
//! program from the entry point with the values of the locals that it knows.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use wgslift_syntax::Span;

use super::fold::{self, Value};
use super::stmt::{leaves, not, returns_inside};
use super::{children_mut, has_call, read_locals, visit_block, visit_expr};
use crate::ir::{
    Access, Arg, Block, Expr, ExprKind, Function, Literal, Module, ParamDir, Place, Root, Stmt,
};
use crate::types::Type;

/// The most statements that the walk passes.
const MAX_STEPS: usize = 1 << 16;
/// The most functions that the pass adds.
const MAX_COPIES: usize = 1024;
/// The most components of a local whose value it knows.
const MAX_COMPONENTS: usize = 256;
/// The most `continue` statements that it replaces in one pass of a loop.
const MAX_CONTINUES: usize = 32;

type Problem = (Span, String);

/// The locals with a known value. It is never `None`.
type Env = HashMap<usize, Option<Value>>;

/// A function and the values of its known parameters.
type Key = (usize, String);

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
    sources: &'m [Function],
    /// The locals of each function that an offset depends on.
    needed: &'m [HashSet<usize>],
    /// The first offset that each function needs.
    sites: &'m [Option<Span>],
    /// The copies with an offset that is not constant, and that offset.
    bad: &'m mut HashMap<Key, Span>,
    /// The functions for constant arguments.
    copies: HashMap<Key, usize>,
    /// The functions to walk: the new one, its source and the known parameters.
    queue: Vec<(usize, usize, Env)>,
    /// The needed locals of the current function.
    current: HashSet<usize>,
    /// The types of the locals of the current function.
    types: Vec<Type>,
    steps: usize,
    problems: Vec<Problem>,
}

/// Replaces each `ExprKind::Constant` that the entry point reaches by its value.
pub(super) fn unroll(module: &mut Module) -> Result<(), Vec<Problem>> {
    let sites = sites(module);
    if sites.iter().all(Option::is_none) {
        return Ok(());
    }
    let needed = needed(module);
    let (sources, globals) = (module.functions.clone(), module.globals.clone());
    let mut bad = HashMap::new();
    let mut runs = 0..sources.len();
    loop {
        let known = bad.len();
        let u = Unroller {
            sources: &sources,
            needed: &needed,
            sites: &sites,
            bad: &mut bad,
            copies: HashMap::new(),
            queue: Vec::new(),
            current: HashSet::new(),
            types: Vec::new(),
            steps: 0,
            problems: Vec::new(),
            module,
        };
        let problems = u.walk();
        if problems.is_empty() {
            return Ok(());
        }
        // The next run unrolls the loops around the calls of the bad copies.
        if bad.len() == known || runs.next().is_none() {
            return Err(problems);
        }
        module.functions.clone_from(&sources);
        module.globals.clone_from(&globals);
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

/// `block` without its `continue` statements: the code after one goes in the other branch.
/// `None` when an `if` does not simply end in it.
fn without_continue(block: Block, left: usize) -> Option<Block> {
    let mut out = Vec::new();
    let mut rest = block.into_iter();
    while let Some(s) = rest.next() {
        if !has_jump(std::slice::from_ref(&s), false) {
            out.push(s);
            continue;
        }
        let left = left.checked_sub(1)?;
        match s {
            Stmt::Continue => {}
            Stmt::Block(b) => {
                let all = b.into_iter().chain(rest).collect();
                out.extend(without_continue(all, left)?);
            }
            Stmt::If(cond, mut a, mut b) => {
                let open = match (ends_in_continue(&a), ends_in_continue(&b)) {
                    (true, _) => &mut b,
                    (_, true) => &mut a,
                    _ => return None,
                };
                open.extend(rest);
                let (a, b) = (without_continue(a, left)?, without_continue(b, left)?);
                out.push(match a.is_empty() {
                    true => Stmt::If(not(cond), b, a),
                    false => Stmt::If(cond, a, b),
                });
            }
            _ => return None,
        }
        break;
    }
    Some(out)
}

fn ends_in_continue(block: &[Stmt]) -> bool {
    match block.last() {
        Some(Stmt::Block(b)) => ends_in_continue(b),
        last => matches!(last, Some(Stmt::Continue)),
    }
}

fn same(a: &Value, b: &Value) -> bool {
    a.len() == b.len() && a.iter().zip(&**b).all(|(a, b)| bits(*a) == bits(*b))
}

/// `env` knows the value of local `id` as `v`.
fn knows(env: &Env, id: usize, v: Option<&Value>) -> bool {
    matches!((v, env.get(&id)), (Some(v), Some(Some(o))) if same(v, o))
}

fn bits(l: Literal) -> (u8, u32) {
    match l {
        Literal::Bool(b) => (0, u32::from(b)),
        Literal::Int(i) => (1, i as u32),
        Literal::Uint(u) => (2, u),
        Literal::Float(f) => (3, f.to_bits()),
    }
}

fn key(f: usize, env: &Env) -> Key {
    let mut key: Vec<_> = env
        .iter()
        .map(|(id, v)| {
            let v = v.iter().flat_map(|v| v.iter().map(|l| bits(*l)));
            (*id, v.collect::<Vec<_>>())
        })
        .collect();
    key.sort_unstable();
    (f, format!("{key:?}"))
}

impl Unroller<'_> {
    /// Walks the program and returns the offsets that are not constant.
    fn walk(mut self) -> Vec<Problem> {
        let mut values: Vec<&mut Expr> = Vec::new();
        let mut globals = std::mem::take(&mut self.module.globals);
        for g in &mut globals {
            values.extend(g.init.iter_mut().chain(&mut g.entry_init));
        }
        for value in values {
            self.expr(value, &mut Env::new());
        }
        self.module.globals = globals;
        let entry = self.module.entry;
        self.request(entry, Env::new());
        while let Some((target, source, mut env)) = self.queue.pop() {
            let key = key(source, &env);
            let problems = self.problems.len();
            self.function(target, source, &mut env);
            if let Some((span, _)) = self.problems.get(problems) {
                self.bad.insert(key, *span);
            }
        }
        if self.steps > MAX_STEPS {
            let site = self.sites.iter().flatten().next().copied();
            let message = "the loops around the offsets have too many passes to unroll";
            self.problems
                .extend(site.map(|site| (site, message.to_string())));
        }
        self.problems
            .sort_by_key(|(span, _)| (span.file, span.start));
        self.problems.dedup();
        self.problems
    }

    /// The function `f` for the constant parameters `env`.
    fn request(&mut self, f: usize, env: Env) -> usize {
        let key = key(f, &env);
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
        self.types = function.locals.iter().map(|l| l.ty.clone()).collect();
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
                match init {
                    Some(e) => self.learn(*id, e, env),
                    None if self.current.contains(id)
                        && fold::count(&self.types[*id], &self.module.structs)
                            <= MAX_COMPONENTS =>
                    {
                        let zero = Value::zero(&self.types[*id], &self.module.structs);
                        env.insert(*id, Some(zero));
                    }
                    None => {}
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
                env.retain(|id, v| knows(&other, *id, v.as_ref()));
            }
            Stmt::Loop { .. } => return self.loop_stmt(s, env, out),
            Stmt::Switch(value, cases) => {
                self.expr(value, env);
                if let Some([Literal::Int(i)]) = self.value(value, env).as_deref() {
                    let label = Some(i64::from(*i));
                    let find = |label| cases.iter().find(|(labels, _)| labels.contains(&label));
                    let (mut taken, mut known) = (Vec::new(), env.clone());
                    let mut end = End::Next;
                    if let Some((_, body)) = find(label).or_else(|| find(None)) {
                        end = self.block(body, &mut known, &mut taken);
                    }
                    if end == End::Break {
                        drop_jump(&mut taken);
                        end = End::Next;
                    }
                    if !leaves(&taken, false) {
                        *env = known;
                        nest(taken, out);
                        return end;
                    }
                }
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
            let start = env.clone();
            let mut pass = Vec::new();
            let end = self.block(body, env, &mut pass);
            if matches!(end, End::Break | End::Continue) {
                drop_jump(&mut pass);
            }
            if self.steps > MAX_STEPS {
                return None;
            }
            if has_jump(&pass, false) {
                if matches!(end, End::Break | End::Return) {
                    return None;
                }
                pass = without_continue(pass, MAX_CONTINUES)?;
                assigned(&pass).for_each(|id| drop(env.remove(&id)));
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
            // The next pass would be the same.
            let known = |(id, v): (&usize, &Option<Value>)| knows(&start, *id, v.as_ref());
            if start.len() == env.len() && env.iter().all(known) {
                return None;
            }
        }
    }

    /// The value of `e`, when it is constant. The functions that it calls only compute then.
    fn value(&mut self, e: &Expr, env: &Env) -> Option<Value> {
        if !has_call(e) {
            return fold::value(e, self.module, Some(env));
        }
        let mut e = e.clone();
        self.run_calls(&mut e, env)?;
        fold::value(&e, self.module, Some(env))
    }

    /// Replaces each call in `e` by its value.
    fn run_calls(&mut self, e: &mut Expr, env: &Env) -> Option<()> {
        let mut known = Some(());
        children_mut(e, &mut |x| {
            if known.is_some() {
                known = self.run_calls(x, env);
            }
        });
        known?;
        if let ExprKind::Call(f, args) = &e.kind {
            let params = &self.sources.get(*f)?.params;
            let mut known = Env::new();
            for (p, arg) in params.iter().zip(args) {
                let Arg::Value(v) = arg else { return None };
                known.insert(p.local, Some(fold::value(v, self.module, Some(env))?));
            }
            let value = self.run(*f, &mut known)?;
            *e = fold::literal(&value, &e.ty, &self.module.structs);
        }
        Some(())
    }

    /// The result of the function `f` for the parameters `env`, when it has no other effects.
    fn run(&mut self, f: usize, env: &mut Env) -> Option<Value> {
        if self.sites[f].is_some() {
            return None;
        }
        let Function { locals, body, .. } = self.sources[f].clone();
        let current = std::mem::replace(&mut self.current, (0..locals.len()).collect());
        let types = locals.into_iter().map(|l| l.ty).collect();
        let types = std::mem::replace(&mut self.types, types);
        let mut done = Vec::new();
        let end = self.block(&body, env, &mut done);
        let mut value = None;
        while let Some(last) = done.pop().filter(|_| end == End::Return) {
            let mut only_computes = !returns_inside(&done);
            let mut look = |e: &Expr| only_computes &= !matches!(e.kind, ExprKind::Call(..));
            visit_block(&done, &mut look, &mut |_| {});
            let mut look = |root| only_computes &= matches!(root, Root::Local(_));
            visit_block(&done, &mut |_| {}, &mut look);
            match last {
                Stmt::Return(Some(e)) if only_computes => value = self.value(&e, env),
                Stmt::Block(b) if only_computes => {
                    done = b;
                    continue;
                }
                _ => {}
            }
            break;
        }
        (self.current, self.types) = (current, types);
        value
    }

    /// Remembers the value of local `id` when an offset needs it.
    fn learn(&mut self, id: usize, e: &Expr, env: &mut Env) {
        if self.current.contains(&id)
            && let Some(value) = self.value(e, env)
        {
            env.insert(id, Some(value));
        }
    }

    fn assign(&mut self, place: &Place, value: &Expr, env: &mut Env) {
        let Root::Local(id) = place.root else {
            return;
        };
        if place.path.is_empty() {
            env.remove(&id);
            return self.learn(id, value, env);
        }
        let new = self.value(value, env);
        let range = self.components(id, &place.path, env);
        let count = fold::count(&self.types[id], &self.module.structs);
        if let Some(old) = env.remove(&id).flatten()
            && let Some((range, new)) = range.zip(new)
            && let Some(value) = old.with(count, &range, &new)
        {
            env.insert(id, Some(value));
        }
    }

    /// The components of local `id` at `path`.
    fn components(&mut self, id: usize, path: &[Access], env: &Env) -> Option<Range<usize>> {
        let mut ty = self.types[id].clone();
        let mut start = 0;
        for access in path {
            let (skipped, inner) = match access {
                Access::Component(c) => (usize::from(*c), Type::Scalar(ty.scalar()?)),
                Access::Field(i) => {
                    let Type::Struct(s) = ty else { return None };
                    let fields = &self.module.structs[s].fields;
                    let before = fields[..*i].iter();
                    let sizes = before.map(|f| fold::count(&f.ty, &self.module.structs));
                    (sizes.sum(), fields[*i].ty.clone())
                }
                Access::Index(i) => {
                    let inner = ty.element()?;
                    let len = fold::count(&inner, &self.module.structs);
                    let i = fold::index(&self.value(i, env)?)?;
                    if i.checked_mul(len)? >= fold::count(&ty, &self.module.structs) {
                        return None;
                    }
                    (i * len, inner)
                }
            };
            start += skipped;
            ty = inner;
        }
        Some(start..start + fold::count(&ty, &self.module.structs))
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

    /// Calls the copy of `f` for the constant arguments that its offsets may need.
    fn call(&mut self, f: &mut usize, args: &mut Vec<Arg>, site: Span, env: &Env) {
        let params = self.sources[*f].params.clone();
        let mut known = Env::new();
        for (p, arg) in params.iter().zip(&*args) {
            if let Arg::Value(v) = arg
                && p.dir == ParamDir::In
                && self.needed[*f].contains(&p.local)
                && let Some(value) = self.value(v, env)
            {
                known.insert(p.local, Some(value));
            }
        }
        if let Some(&span) = self.bad.get(&key(*f, &known)) {
            return self.report(span);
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
