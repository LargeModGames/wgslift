//! Gives each use of a resource the global variable or the parameter that it names.
//!
//! HLSL can keep a texture, a sampler or a buffer in a local variable, in a struct and in
//! the result of a function. WGSL cannot. So this pass follows the resources through the
//! statements, and takes them out of the variables, the structs and the results. For the
//! resources in a struct, a function gets a parameter for each one that it uses.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use wgslift_syntax::{Diagnostic, Span};

use super::expr::Effects;
use super::{children_mut, element, fold, is_resource, push_call, visit_block, visit_expr};
use crate::ir::{
    Access, Arg, Block, Expr, ExprKind, Function, Literal, Local, Module, Param, ParamDir, Place,
    Root, Space, Stmt, StructDef,
};
use crate::types::{Resource, Type};

/// The most resources in one struct.
const MAX_RESOURCES: usize = 256;

/// The most operations in the index of a resource that code outside of a block uses.
const MAX_INDEX: usize = 64;

/// The fields between a variable and a resource in it.
type Path = Vec<usize>;

/// The resource at a place. `None` when it depends on the path through the code.
type Value = Option<Expr>;

/// The resources in a value.
type Values = BTreeMap<Path, Value>;

/// The resources in the locals. One that has no value yet is not in the map.
type State = BTreeMap<(usize, Path), Value>;

/// The place of the resources of the result in a [`State`].
const RESULT: usize = usize::MAX - 1;

/// What a type holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Holds {
    Data,
    Resources,
    Both,
}

/// What a call of a function needs to know.
#[derive(Default)]
struct Summary {
    /// The parameters that stay.
    keeps: Vec<bool>,
    /// The resources that the call adds at the end of its arguments, by the parameter and
    /// the place in it, with their types.
    adds: Vec<(usize, Path, Type)>,
    /// The locals of the parameters.
    params: Vec<usize>,
    /// The locals that stand for a resource in a parameter.
    given: HashMap<usize, (usize, Path)>,
    /// The resources in the result, and in the locals of the parameters.
    end: State,
    /// The locals of the parameters that the function writes.
    writes: Vec<Option<usize>>,
}

/// A loop or a `switch` around the current statement, with the resources where its
/// `break` and `continue` statements are.
#[derive(Default)]
struct Jumps {
    is_loop: bool,
    breaks: Option<State>,
    continues: Option<State>,
}

struct Flow<'m> {
    module: &'m mut Module,
    /// What each function does, exact for the ones in `done`.
    effects: Vec<Effects>,
    /// The structs as the source declares them.
    structs: Vec<StructDef>,
    holds: Vec<Holds>,
    done: HashMap<usize, Rc<Summary>>,
    // The current function.
    span: Span,
    locals: Vec<Local>,
    /// The numbers and bools that do not change.
    scalars: HashMap<usize, Expr>,
    /// The locals of the blocks around the current statement.
    open: Vec<usize>,
    state: State,
    /// Control can reach the current statement.
    reached: bool,
    /// The resources where the function returns.
    exits: Option<State>,
    jumps: Vec<Jumps>,
    /// The locals of parameters that the code uses.
    used: HashSet<usize>,
}

/// Takes the resources out of the variables, the structs and the results of functions.
pub(super) fn follow(module: &mut Module, effects: &[Effects]) -> Result<(), Diagnostic> {
    let mut holds: Vec<Holds> = Vec::new();
    for s in &module.structs {
        let fields: Vec<Holds> = s.fields.iter().map(|f| held(&f.ty, &holds)).collect();
        holds.push(match fields.first() {
            Some(first) if fields.iter().all(|h| h == first) => *first,
            Some(_) => Holds::Both,
            None => Holds::Data,
        });
    }
    let passed = |f: &Function, id| {
        let mut passed = f.params.iter().filter(|p| p.dir == ParamDir::In);
        passed.any(|p| p.local == id) && !f.locals[id].written
    };
    let to_do = holds.iter().any(|h| *h != Holds::Data)
        || module.functions.iter().any(|f| {
            let mut locals = f.locals.iter().enumerate();
            held(&f.ret, &holds) != Holds::Data
                || locals.any(|(id, l)| held(&l.ty, &holds) != Holds::Data && !passed(f, id))
        });
    if !to_do {
        return Ok(());
    }
    let order = callees_first(module);
    let mut flow = Flow {
        structs: module.structs.clone(),
        span: module.functions[module.entry].span,
        module,
        effects: effects.to_vec(),
        holds,
        done: HashMap::new(),
        locals: Vec::new(),
        scalars: HashMap::new(),
        open: Vec::new(),
        state: State::new(),
        reached: true,
        exits: None,
        jumps: Vec::new(),
        used: HashSet::new(),
    };
    for f in order {
        flow.function(f)?;
    }
    for g in 0..flow.module.globals.len() {
        flow.span = flow.module.globals[g].span;
        let global = &mut flow.module.globals[g];
        let (mut init, mut entry_init) = (global.init.take(), global.entry_init.take());
        for value in init.iter_mut().chain(&mut entry_init) {
            flow.data(value)?;
        }
        let global = &mut flow.module.globals[g];
        (global.init, global.entry_init) = (init, entry_init);
    }
    let Flow { module, holds, .. } = flow;
    for s in &mut module.structs {
        s.fields.retain(|f| held(&f.ty, &holds) != Holds::Resources);
    }
    Ok(())
}

fn held(ty: &Type, structs: &[Holds]) -> Holds {
    match ty {
        Type::Array(e, _) => held(e, structs),
        Type::Struct(s) => structs[*s],
        _ if is_resource(ty) => Holds::Resources,
        _ => Holds::Data,
    }
}

/// The functions that the entry point and the values of globals reach, each one after
/// the ones that it calls.
fn callees_first(module: &Module) -> Vec<usize> {
    let mut roots = vec![module.entry];
    for g in &module.globals {
        for value in g.init.iter().chain(&g.entry_init) {
            visit_expr(value, &mut |e| push_call(e, &mut roots));
        }
    }
    let mut seen = HashSet::new();
    let mut order = Vec::new();
    // Each function, and whether its callees are done.
    let mut stack: Vec<(usize, bool)> = roots.into_iter().map(|f| (f, false)).collect();
    while let Some((f, ready)) = stack.pop() {
        if ready {
            order.push(f);
        } else if seen.insert(f) {
            stack.push((f, true));
            let mut calls = Vec::new();
            let body = &module.functions[f].body;
            visit_block(body, &mut |e| push_call(e, &mut calls), &mut |_| {});
            stack.extend(calls.into_iter().map(|f| (f, false)));
        }
    }
    order
}

/// Adds the resources of another path through the code. One that has a value on only one of
/// the paths is not known after them.
fn merge(into: &mut Option<State>, other: State) {
    let Some(into) = into else {
        *into = Some(other);
        return;
    };
    for (place, value) in &mut *into {
        if other.get(place) != Some(value) {
            *value = None;
        }
    }
    for place in other.into_keys() {
        into.entry(place).or_insert(None);
    }
}

/// The values below `field`.
fn below(values: Values, field: usize) -> Values {
    let inside = values.into_iter().filter(|(path, _)| path[0] == field);
    inside.map(|(path, v)| (path[1..].to_vec(), v)).collect()
}

fn one(value: Expr) -> Values {
    Values::from([(Path::new(), Some(value))])
}

impl Flow<'_> {
    fn held(&self, ty: &Type) -> Holds {
        held(ty, &self.holds)
    }

    /// The place of the field `i` of the struct `s` without its resources.
    fn position(&self, s: usize, i: usize) -> usize {
        let before = self.structs[s].fields[..i].iter();
        before
            .filter(|f| self.held(&f.ty) != Holds::Resources)
            .count()
    }

    /// The resources in a value of the type `ty`, with their types.
    fn resources(&self, ty: &Type, path: &[usize], out: &mut Vec<(Path, Type)>) {
        match ty {
            Type::Struct(s) if self.holds[*s] != Holds::Data => {
                for (i, field) in self.structs[*s].fields.iter().enumerate() {
                    if out.len() <= MAX_RESOURCES {
                        let path: Path = path.iter().copied().chain([i]).collect();
                        self.resources(&field.ty, &path, out);
                    }
                }
            }
            _ if is_resource(element(ty)) => out.push((path.to_vec(), ty.clone())),
            _ => {}
        }
    }

    /// The resources in the local `id`.
    fn values(&self, id: usize) -> Values {
        let of_local = (self.state).range((id, Path::new())..(id + 1, Path::new()));
        of_local
            .map(|((_, path), v)| (path.clone(), v.clone()))
            .collect()
    }

    /// Stores `values` in the part `path` of the local `id`.
    fn set(&mut self, id: usize, path: &[usize], values: Values) {
        self.state
            .retain(|(local, p), _| *local != id || !p.starts_with(path));
        for (rest, value) in values {
            let stays = |id: usize| !self.locals[id].written;
            let value = value.filter(|v| self.fixed(v, &stays, &mut { MAX_INDEX }).is_some());
            self.state.insert((id, [path, &rest].concat()), value);
        }
    }

    /// The resource or the index `e`, with the values of the locals that are not `seen`.
    /// `None` when something can change it, or when it has more than `left` parts.
    fn fixed(&self, e: &Expr, seen: &dyn Fn(usize) -> bool, left: &mut usize) -> Option<Expr> {
        *left = left.checked_sub(1)?;
        match &e.kind {
            ExprKind::Var(_) if is_resource(element(&e.ty)) => return Some(e.clone()),
            // The data in a buffer.
            ExprKind::Index(x, _)
                if !is_resource(element(&e.ty))
                    && x.ty.resource().is_some_and(Resource::writable) =>
            {
                return None;
            }
            ExprKind::Var(Root::Local(id)) if seen(*id) => return Some(e.clone()),
            ExprKind::Var(Root::Local(id)) => {
                return self.fixed(self.scalars.get(id)?, seen, left);
            }
            ExprKind::Var(Root::Global(g)) => {
                let space = self.module.globals[*g].space;
                return matches!(space, Space::Uniform | Space::Const).then(|| e.clone());
            }
            ExprKind::Literal(_)
            | ExprKind::Field(..)
            | ExprKind::Index(..)
            | ExprKind::Swizzle(..)
            | ExprKind::Unary(..)
            | ExprKind::Binary(..)
            | ExprKind::Convert(_)
            | ExprKind::Bitcast(_)
            | ExprKind::Splat(_)
            | ExprKind::Construct(_)
            | ExprKind::Select { .. }
            | ExprKind::Address(_)
            | ExprKind::Builtin("all" | "any" | "min" | "max" | "clamp", _) => {}
            _ => return None,
        }
        let mut e = e.clone();
        let mut fixed = true;
        children_mut(&mut e, &mut |x| match self.fixed(x, seen, left) {
            Some(value) => *x = value,
            None => fixed = false,
        });
        fixed.then_some(e)
    }

    fn function(&mut self, f: usize) -> Result<(), Diagnostic> {
        let function = &mut self.module.functions[f];
        self.span = function.span;
        let mut body = std::mem::take(&mut function.body);
        let mut params = std::mem::take(&mut function.params);
        let ret = function.ret.clone();
        self.locals = std::mem::take(&mut function.locals);
        self.state.clear();
        self.scalars.clear();
        self.open = params.iter().map(|p| p.local).collect();
        self.used.clear();
        self.reached = true;
        self.exits = None;
        if f == self.module.entry {
            if self.held(&ret) != Holds::Data {
                let message = "the result of the entry point cannot be a resource";
                return Err(Diagnostic::error(self.span, message));
            }
            let holds = |p: &Param| self.held(&self.locals[p.local].ty) != Holds::Data;
            if params.iter().any(holds) {
                let message = "a resource in an input of the entry point is not supported";
                return Err(Diagnostic::unsupported(self.span, message));
            }
        }
        let mut summary = Summary {
            params: self.open.clone(),
            ..Summary::default()
        };
        let mut added = Vec::new();
        for (i, p) in params.iter().enumerate() {
            let ty = self.locals[p.local].ty.clone();
            let holds = self.held(&ty);
            let whole = is_resource(element(&ty)) && p.dir == ParamDir::In;
            summary.keeps.push(whole || holds != Holds::Resources);
            let writes = holds != Holds::Data && p.dir != ParamDir::In;
            summary.writes.push(writes.then_some(p.local));
            if whole {
                self.set(p.local, &[], one(Expr::var(Root::Local(p.local), ty)));
                summary.given.insert(p.local, (i, Path::new()));
            } else if holds != Holds::Data && p.dir != ParamDir::Out {
                let mut resources = Vec::new();
                self.resources(&ty, &[], &mut resources);
                if resources.len() > MAX_RESOURCES {
                    let message = "this function gets too many resources in a struct";
                    return Err(Diagnostic::unsupported(self.span, message));
                }
                for (path, ty) in resources {
                    let name = self.name(p.local, &path, "_");
                    let local = self.new_local(name, ty.clone());
                    self.set(
                        p.local,
                        &path,
                        one(Expr::var(Root::Local(local), ty.clone())),
                    );
                    summary.given.insert(local, (i, path.clone()));
                    added.push((local, (i, path, ty)));
                }
            }
        }
        self.block(&mut body)?;
        let mut end = self.exits.take();
        if self.reached {
            merge(&mut end, std::mem::take(&mut self.state));
        }
        let stays = |id: usize| summary.params.contains(&id) && !self.locals[id].written;
        for ((local, path), value) in end.unwrap_or_default() {
            if local == RESULT || summary.writes.contains(&Some(local)) {
                let value = value.and_then(|v| self.fixed(&v, &stays, &mut { MAX_INDEX }));
                summary.end.insert((local, path), value);
            }
        }
        let mut keeps = summary.keeps.iter();
        params.retain(|_| *keeps.next().expect("one for each parameter"));
        for (local, resource) in added {
            if self.used.contains(&local) {
                params.push(Param::new(local));
                summary.adds.push(resource);
            }
        }
        // A variable without data is gone.
        for id in 0..self.locals.len() {
            if self.held(&self.locals[id].ty) == Holds::Resources
                && !params.iter().any(|p| p.local == id)
            {
                self.locals[id].ty = Type::Void;
            }
        }
        let nothing = self.held(&ret) == Holds::Resources;
        if nothing && matches!(body.last(), Some(Stmt::Return(None))) {
            body.pop();
        }
        let mut effects = Effects::of_body(&body, self.module, &self.effects);
        effects.widen(self.module, |id| is_resource(element(&self.locals[id].ty)));
        effects.keep_globals(&params);
        self.effects[f] = effects;
        let function = &mut self.module.functions[f];
        function.body = body;
        function.params = params;
        function.locals = std::mem::take(&mut self.locals);
        function.ret = if nothing { Type::Void } else { ret };
        self.done.insert(f, Rc::new(summary));
        Ok(())
    }

    fn new_local(&mut self, name: String, ty: Type) -> usize {
        self.locals.push(Local {
            name,
            ty,
            written: false,
        });
        self.locals.len() - 1
    }

    /// The names from the local `id` to the field at `path`.
    fn name(&self, id: usize, path: &[usize], between: &str) -> String {
        let mut name = self.locals[id].name.clone();
        let mut ty = &self.locals[id].ty;
        for &i in path {
            let Type::Struct(s) = ty else { break };
            let field = &self.structs[*s].fields[i];
            name = format!("{name}{between}{}", field.name);
            ty = &field.ty;
        }
        name
    }

    fn block(&mut self, block: &mut Block) -> Result<(), Diagnostic> {
        let outside = self.open.len();
        for stmt in std::mem::take(block) {
            self.stmt(stmt, block)?;
        }
        self.open.truncate(outside);
        Ok(())
    }

    /// Adds the resources here to the ones of another path, if control reaches this place.
    fn leave(&self, after: &mut Option<State>) {
        if self.reached {
            merge(after, self.state.clone());
        }
    }

    /// Goes on with the resources of the paths that come together here.
    fn enter(&mut self, state: Option<State>) {
        self.reached = state.is_some();
        if let Some(state) = state {
            self.state = state;
        }
    }

    /// Follows the resources through `stmt`, and adds what is left of it to `out`.
    fn stmt(&mut self, mut stmt: Stmt, out: &mut Block) -> Result<(), Diagnostic> {
        match &mut stmt {
            Stmt::Local { id, init } => {
                let id = *id;
                let values = match init {
                    Some(value) => self.expr(value)?,
                    None => Values::new(),
                };
                self.set(id, &[], values);
                self.open.push(id);
                let local = &self.locals[id];
                if let Some(value) = init
                    && matches!(local.ty, Type::Scalar(_) | Type::Vector(..))
                    && !local.written
                {
                    self.scalars.insert(id, value.clone());
                }
                if self.held(&self.locals[id].ty) == Holds::Resources {
                    return init
                        .take()
                        .map_or(Ok(()), |e| self.drop_value(e, Some(out)));
                }
            }
            Stmt::Assign(place, value) => {
                let values = self.expr(value)?;
                for access in &mut place.path {
                    if let Access::Index(i) = access {
                        self.data(i)?;
                    }
                }
                self.store(place, values)?;
                if self.held(&value.ty) == Holds::Resources {
                    return self.drop_value(value.clone(), Some(out));
                }
            }
            Stmt::Eval(e) => {
                self.expr(e)?;
                if self.held(&e.ty) == Holds::Resources {
                    return self.drop_value(e.clone(), Some(out));
                }
            }
            Stmt::If(cond, a, b) => {
                self.data(cond)?;
                let (before, reached) = (self.state.clone(), self.reached);
                self.block(a)?;
                let fixed = self.fixed(cond, &|_| false, &mut { MAX_INDEX });
                let known = fixed.and_then(|c| fold::value(&c, self.module, None));
                let runs = |b: bool| known.as_deref() != Some(&[Literal::Bool(!b)]);
                let mut after = None;
                if runs(true) {
                    self.leave(&mut after);
                }
                (self.state, self.reached) = (before, reached);
                self.block(b)?;
                if runs(false) {
                    self.leave(&mut after);
                }
                self.enter(after);
            }
            Stmt::Loop {
                body,
                continuing,
                break_if,
            } => self.pass(body, continuing, break_if)?,
            Stmt::Switch(value, cases) => {
                self.data(value)?;
                let (before, reached) = (self.state.clone(), self.reached);
                self.jumps.push(Jumps::default());
                let mut after = None;
                for (_, body) in cases.iter_mut() {
                    (self.state, self.reached) = (before.clone(), reached);
                    self.block(body)?;
                    self.leave(&mut after);
                }
                if let Some(state) = self.jumps.pop().expect("the `switch`").breaks {
                    merge(&mut after, state);
                }
                if !cases.iter().any(|(labels, _)| labels.contains(&None)) {
                    (self.state, self.reached) = (before, reached);
                    self.leave(&mut after);
                }
                self.enter(after);
            }
            Stmt::Break | Stmt::Continue => {
                let leaves = matches!(stmt, Stmt::Break);
                let mut around = self.jumps.iter_mut().rev();
                if self.reached
                    && let Some(jumps) = around.find(|j| leaves || j.is_loop)
                {
                    let states = match leaves {
                        true => &mut jumps.breaks,
                        false => &mut jumps.continues,
                    };
                    merge(states, self.state.clone());
                }
                self.reached = false;
            }
            Stmt::Return(value) => {
                if let Some(e) = value {
                    let values = self.expr(e)?;
                    self.set(RESULT, &[], values);
                    if self.held(&e.ty) == Holds::Resources {
                        self.drop_value(e.clone(), Some(out))?;
                        *value = None;
                    }
                }
                let mut exits = self.exits.take();
                self.leave(&mut exits);
                self.exits = exits;
                self.reached = false;
            }
            Stmt::Block(b) => self.block(b)?,
            Stmt::Discard => {}
        }
        out.push(stmt);
        Ok(())
    }

    /// Follows the resources through a loop.
    fn pass(
        &mut self,
        body: &mut Block,
        continuing: &mut Block,
        break_if: &mut Option<Expr>,
    ) -> Result<(), Diagnostic> {
        let before = self.state.clone();
        self.jumps.push(Jumps {
            is_loop: true,
            ..Jumps::default()
        });
        self.block(body)?;
        let mut next = self.jumps.last_mut().expect("the loop").continues.take();
        self.leave(&mut next);
        self.enter(next);
        self.block(continuing)?;
        if let Some(e) = break_if {
            self.data(e)?;
        }
        let mut changed = before.iter().filter(|(p, v)| self.state.get(p) != Some(v));
        if self.reached && changed.next().is_some() {
            let message = "a variable that names another resource in the next pass of a loop is \
                           not supported";
            return Err(Diagnostic::unsupported(self.span, message));
        }
        let mut after = self.jumps.pop().expect("the loop").breaks;
        if break_if.is_some() {
            self.leave(&mut after);
        }
        self.enter(after);
        Ok(())
    }

    /// Stores the resources `values` in `place`, or names the resource in which `place` is.
    fn store(&mut self, place: &mut Place, values: Values) -> Result<(), Diagnostic> {
        let Root::Local(id) = place.root else {
            return Ok(());
        };
        let mut ty = self.locals[id].ty.clone();
        let mut path = Path::new();
        for access in &mut place.path {
            let (Type::Struct(s), Access::Field(i)) = (&ty, access) else {
                break;
            };
            let (s, field) = (*s, *i);
            if self.holds[s] == Holds::Data {
                return Ok(());
            }
            ty = self.structs[s].fields[field].ty.clone();
            path.push(field);
            if self.held(&ty) != Holds::Resources {
                *i = self.position(s, field);
            }
        }
        if self.held(&ty) == Holds::Data {
            return Ok(());
        }
        let rest = place.path.split_off(path.len());
        if rest.is_empty() {
            self.set(id, &path, values);
            return Ok(());
        }
        if let ([Access::Index(i)], Type::Array(..)) = (&rest[..], &ty) {
            path.push(self.element(i)?);
            self.set(id, &path, values);
            return Ok(());
        }
        // A part of the buffer or the texture.
        let value = self.state.get(&(id, path.clone())).cloned();
        let name = self.name(id, &path, ".");
        let mut value = self.known(value, &name)?;
        place.path = rest;
        while let ExprKind::Index(x, i) = value.kind {
            place.path.insert(0, Access::Index(*i));
            value = *x;
        }
        let ExprKind::Var(root) = value.kind else {
            unreachable!("a resource or an element of an array of them");
        };
        place.root = root;
        Ok(())
    }

    /// The constant index of an element in a local array of resources.
    fn element(&self, index: &Expr) -> Result<usize, Diagnostic> {
        let fixed = self.fixed(index, &|_| false, &mut { MAX_INDEX });
        let value = fold::value(fixed.as_ref().unwrap_or(index), self.module, None);
        let value = value.and_then(|v| v.first().and_then(|i| i.index()));
        value.map(|i| i as usize).ok_or_else(|| {
            let message = "a local array of resources needs a constant index";
            Diagnostic::unsupported(self.span, message)
        })
    }

    /// The resource `value` that `name` stands for.
    fn known(&mut self, value: Option<Value>, name: &str) -> Result<Expr, Diagnostic> {
        let name = match name {
            "" => "a resource".to_string(),
            name => format!("`{name}`"),
        };
        let here = |id: usize| self.open.contains(&id) && !self.locals[id].written;
        let value = value.map(|v| self.fixed(&v?, &here, &mut { MAX_INDEX }));
        match value {
            Some(Some(value)) => {
                visit_expr(&value, &mut |e| {
                    if let ExprKind::Var(Root::Local(id)) = e.kind {
                        self.used.insert(id);
                    }
                });
                Ok(value)
            }
            Some(None) => {
                let message = format!(
                    "{name} is not the same resource on every path to this place, or its index \
                     is not known here"
                );
                Err(Diagnostic::unsupported(self.span, message))
            }
            None => {
                let message = format!("{name} has no value here");
                Err(Diagnostic::error(self.span, message))
            }
        }
    }

    /// Drops the value `e`, which is only resources. A call that has an effect goes to `out`,
    /// which is not there inside an expression.
    fn drop_value(&self, mut e: Expr, out: Option<&mut Block>) -> Result<(), Diagnostic> {
        if !super::has_call(&e) || !Effects::of_value(&e, self.module, &self.effects).changes() {
            return Ok(());
        }
        match out {
            Some(out) if matches!(e.kind, ExprKind::Call(..)) => {
                e.ty = Type::Void;
                out.push(Stmt::Eval(e));
                Ok(())
            }
            _ => {
                let message = "a function that gives a resource and has another effect is \
                               supported only as the whole value of a variable";
                Err(Diagnostic::unsupported(self.span, message))
            }
        }
    }

    /// Follows the resources through `e`, which is data or one resource.
    fn data(&mut self, e: &mut Expr) -> Result<(), Diagnostic> {
        let mut values = self.expr(e)?;
        if is_resource(element(&e.ty)) {
            let name = self.describe(e);
            let value = self.known(values.remove(&[][..]), &name)?;
            if !values.is_empty() {
                let message = "an array of resources that gets its elements one by one is \
                               supported only with a constant index";
                return Err(Diagnostic::unsupported(self.span, message));
            }
            // The resource takes the place of the calls in `e`.
            self.drop_value(e.clone(), None)?;
            // The type stays: code can use a plain `sampler` as a `SamplerState`.
            e.kind = value.kind;
        }
        Ok(())
    }

    /// The path that `e` is, for a message.
    fn describe(&self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Var(Root::Local(id)) => self.locals[*id].name.clone(),
            ExprKind::Var(Root::Global(g)) => self.module.globals[*g].name.clone(),
            ExprKind::Field(x, i) => match x.ty {
                Type::Struct(s) => {
                    format!("{}.{}", self.describe(x), self.structs[s].fields[*i].name)
                }
                _ => String::new(),
            },
            _ => String::new(),
        }
    }

    /// Follows the resources through `e`. Returns the ones in its value.
    fn expr(&mut self, e: &mut Expr) -> Result<Values, Diagnostic> {
        let holds = self.held(&e.ty);
        match &mut e.kind {
            ExprKind::Var(Root::Local(id)) if holds != Holds::Data => Ok(self.values(*id)),
            ExprKind::Var(Root::Global(_)) if holds != Holds::Data => Ok(one(e.clone())),
            ExprKind::Address(x) if holds != Holds::Data => {
                self.data(x)?;
                Ok(one(e.clone()))
            }
            ExprKind::Field(x, i) => {
                let field = *i;
                let values = self.expr(x)?;
                if let Type::Struct(s) = x.ty
                    && self.holds[s] == Holds::Both
                    && holds != Holds::Resources
                {
                    *i = self.position(s, field);
                }
                Ok(match holds {
                    Holds::Data => Values::new(),
                    _ => below(values, field),
                })
            }
            ExprKind::Index(x, i) if matches!(x.ty, Type::Array(..)) && holds != Holds::Data => {
                self.data(i)?;
                let array = x.clone();
                let mut values = self.expr(x)?;
                if values.keys().any(|path| !path.is_empty()) {
                    let whole = values.remove(&[][..]);
                    let i = self.element(i)?;
                    let own = below(values, i);
                    if !own.is_empty() || whole.is_none() {
                        return Ok(own);
                    }
                }
                *x = array;
                self.data(x)?;
                Ok(one(e.clone()))
            }
            ExprKind::Index(x, i) if is_resource(element(&x.ty)) => {
                self.data(x)?;
                self.data(i)?;
                Ok(match holds {
                    Holds::Data => Values::new(),
                    _ => one(e.clone()),
                })
            }
            ExprKind::Construct(parts) if holds != Holds::Data => {
                let mut values = Values::new();
                let mut data = Vec::new();
                for (i, mut part) in std::mem::take(parts).into_iter().enumerate() {
                    for (path, value) in self.expr(&mut part)? {
                        values.insert(std::iter::once(i).chain(path).collect(), value);
                    }
                    match self.held(&part.ty) {
                        Holds::Resources => self.drop_value(part, None)?,
                        _ => data.push(part),
                    }
                }
                *parts = data;
                Ok(values)
            }
            ExprKind::Call(f, args) => {
                let f = *f;
                self.call(f, args)
            }
            _ => {
                let mut result = Ok(());
                children_mut(e, &mut |x| {
                    if result.is_ok() {
                        result = self.data(x);
                    }
                });
                result.map(|()| Values::new())
            }
        }
    }

    /// Gives a call of `f` the resources that it needs. Returns the ones in the result.
    fn call(&mut self, f: usize, args: &mut Vec<Arg>) -> Result<Values, Diagnostic> {
        let summary = Rc::clone(&self.done[&f]);
        let mut given = Vec::new();
        let mut targets = Vec::new();
        let mut names = Vec::new();
        let mut arguments = HashMap::new();
        for ((mut arg, keeps), param) in std::mem::take(args)
            .into_iter()
            .zip(&summary.keeps)
            .zip(&summary.params)
        {
            let (values, name) = match &mut arg {
                Arg::Value(v) if *keeps && is_resource(element(&v.ty)) => {
                    self.data(v)?;
                    (one(v.clone()), self.describe(v))
                }
                Arg::Value(v) => {
                    let name = self.describe(v);
                    let values = self.expr(v)?;
                    let stays = |id: usize| !self.locals[id].written;
                    if let Some(v) = self.fixed(v, &stays, &mut { MAX_INDEX }) {
                        arguments.insert(*param, v);
                    }
                    (values, name)
                }
                Arg::Ref(id) => (self.values(*id), self.locals[*id].name.clone()),
            };
            given.push(values);
            names.push(name);
            targets.push(match arg {
                Arg::Ref(id) => Some(id),
                Arg::Value(_) => None,
            });
            match arg {
                arg if *keeps => args.push(arg),
                Arg::Value(v) => self.drop_value(v, None)?,
                Arg::Ref(_) => {}
            }
        }
        for (param, path, ty) in &summary.adds {
            let value = self.known(given[*param].get(path).cloned(), &names[*param])?;
            args.push(Arg::Value(Expr {
                kind: value.kind,
                ty: ty.clone(),
            }));
        }
        let mut result = Values::new();
        let mut written: HashMap<usize, Values> = HashMap::new();
        for ((local, path), value) in &summary.end {
            let Some(value) = outside(value, &summary, &given, &arguments) else {
                continue;
            };
            if *local == RESULT {
                result.insert(path.clone(), value);
            } else {
                written
                    .entry(*local)
                    .or_default()
                    .insert(path.clone(), value);
            }
        }
        for (local, target) in summary.writes.iter().zip(targets) {
            if let (Some(local), Some(target)) = (local, target) {
                self.set(target, &[], written.remove(local).unwrap_or_default());
            }
        }
        Ok(result)
    }
}

/// A resource in a function as its caller names it. `None` when it has no value there.
fn outside(
    value: &Value,
    summary: &Summary,
    given: &[Values],
    arguments: &HashMap<usize, Expr>,
) -> Option<Value> {
    let Some(value) = value else {
        return Some(None);
    };
    if let ExprKind::Var(Root::Local(id)) = value.kind {
        return match summary.given.get(&id) {
            Some((param, path)) => given[*param].get(path).cloned(),
            None => Some(arguments.get(&id).cloned()),
        };
    }
    let mut value = value.clone();
    let mut known = Some(true);
    children_mut(
        &mut value,
        &mut |x| match outside(&Some(x.clone()), summary, given, arguments) {
            Some(Some(new)) => *x = new,
            Some(None) => known = known.and(Some(false)),
            None => known = None,
        },
    );
    known.map(|known| known.then_some(value))
}
