//! Gives each function the resources that its calls pass.
//!
//! WGSL cannot pass a storage buffer or a storage texture to a function, and it has no
//! arrays of resources that every device supports. So a function with resource
//! parameters becomes one function for each set of resources that it gets, and an array
//! of resources becomes one variable for each element. A computed index into such an
//! array becomes a `switch`.

use std::collections::{HashMap, HashSet};

use wgslift_syntax::Span;

use super::{children_mut, element, fold, is_resource, push_call, visit_block, visit_expr};
use crate::ir::{
    Access, Arg, Block, Expr, ExprKind, Function, Literal, Local, Module, Param, ParamDir, Place,
    Root, Stmt,
};
use crate::types::Type;

/// The most functions that a module can get.
const MAX_FUNCTIONS: usize = 4096;

type Problem = (Span, String);

struct Specializer<'m> {
    module: &'m mut Module,
    /// The first of the globals that are the elements of an array of resources.
    elements: HashMap<usize, usize>,
    /// The copies of functions, by the function and its resources.
    copies: HashMap<(usize, Vec<usize>), usize>,
    /// The functions with a `switch` over an array, by what they do.
    switches: HashMap<String, usize>,
    /// The functions whose calls are not done yet.
    queue: Vec<usize>,
    /// Where the current function was declared.
    span: Span,
}

/// Removes the resource parameters and the arrays of resources from the functions that
/// the entry point reaches.
pub(super) fn specialize(module: &mut Module) -> Result<(), Problem> {
    let is_array = |ty: &Type| matches!(ty, Type::Array(..)) && is_resource(element(ty));
    let arrays: Vec<usize> = (0..module.globals.len())
        .filter(|&g| is_array(&module.globals[g].ty))
        .collect();
    let takes_resource = |f: &Function| !resource_params(f).is_empty();
    if arrays.is_empty() && !module.functions.iter().any(takes_resource) {
        return Ok(());
    }
    let mut elements = HashMap::new();
    for g in arrays {
        elements.insert(g, module.globals.len());
        let Type::Array(ty, len) = module.globals[g].ty.clone() else {
            unreachable!("an array");
        };
        for i in 0..len {
            let mut global = module.globals[g].clone();
            global.name = format!("{}_{i}", global.name);
            global.ty = (*ty).clone();
            if let Some(register) = &mut global.register {
                register.index += i;
            }
            module.globals.push(global);
        }
    }
    let mut queue = vec![module.entry];
    for global in &module.globals {
        for value in global.init.iter().chain(&global.entry_init) {
            visit_expr(value, &mut |e| push_call(e, &mut queue));
        }
    }
    let mut s = Specializer {
        span: module.functions[module.entry].span,
        module,
        elements,
        copies: HashMap::new(),
        switches: HashMap::new(),
        queue,
    };
    let mut done = HashSet::new();
    while let Some(f) = s.queue.pop() {
        if done.insert(f) {
            s.function(f)?;
        }
    }
    Ok(())
}

/// The positions of the resource parameters of `f`.
fn resource_params(f: &Function) -> Vec<usize> {
    let params = f.params.iter().enumerate();
    params
        .filter(|(_, p)| is_resource(element(&f.locals[p.local].ty)))
        .map(|(i, _)| i)
        .collect()
}

impl Specializer<'_> {
    fn function(&mut self, f: usize) -> Result<(), Problem> {
        self.span = self.module.functions[f].span;
        let mut body = std::mem::take(&mut self.module.functions[f].body);
        let locals = self.module.functions[f].locals.clone();
        self.block(&mut body, &locals)?;
        visit_block(&body, &mut |e| push_call(e, &mut self.queue), &mut |_| {});
        self.module.functions[f].body = body;
        Ok(())
    }

    fn block(&mut self, block: &mut Block, locals: &[Local]) -> Result<(), Problem> {
        for stmt in block {
            match stmt {
                Stmt::Local { init, .. } => {
                    if let Some(e) = init {
                        self.expr(e, locals)?;
                    }
                }
                Stmt::Assign(place, value) => {
                    self.place(place, locals)?;
                    self.expr(value, locals)?;
                }
                Stmt::Eval(e) | Stmt::Return(Some(e)) => self.expr(e, locals)?,
                Stmt::If(cond, a, b) => {
                    self.expr(cond, locals)?;
                    self.block(a, locals)?;
                    self.block(b, locals)?;
                }
                Stmt::Loop {
                    body,
                    continuing,
                    break_if,
                } => {
                    self.block(body, locals)?;
                    self.block(continuing, locals)?;
                    if let Some(e) = break_if {
                        self.expr(e, locals)?;
                    }
                }
                Stmt::Switch(value, cases) => {
                    self.expr(value, locals)?;
                    for (_, body) in cases {
                        self.block(body, locals)?;
                    }
                }
                Stmt::Block(b) => self.block(b, locals)?,
                Stmt::Return(None) | Stmt::Break | Stmt::Continue | Stmt::Discard => {}
            }
        }
        Ok(())
    }

    fn place(&mut self, place: &mut Place, locals: &[Local]) -> Result<(), Problem> {
        for access in &mut place.path {
            if let Access::Index(i) = access {
                self.expr(i, locals)?;
            }
        }
        if let Root::Global(array) = place.root
            && self.elements.contains_key(&array)
        {
            let Some(Access::Index(i)) = place.path.first() else {
                return Err(self.unsupported(array));
            };
            place.root = Root::Global(match self.constant(i) {
                Some(i) => self.element(array, i)?,
                None => return Err(self.unsupported(array)),
            });
            place.path.remove(0);
        }
        Ok(())
    }

    fn expr(&mut self, e: &mut Expr, locals: &[Local]) -> Result<(), Problem> {
        let mut result = Ok(());
        children_mut(e, &mut |x| {
            if result.is_ok() {
                result = self.expr(x, locals);
            }
        });
        result?;
        if let ExprKind::Index(x, i) = &e.kind
            && let ExprKind::Var(Root::Global(array)) = x.kind
            && self.elements.contains_key(&array)
        {
            if let Some(i) = self.constant(i) {
                e.kind = ExprKind::Var(Root::Global(self.element(array, i)?));
            }
            return Ok(());
        }
        let computed = |x: &Expr| match &x.kind {
            ExprKind::Index(x, _) if is_resource(&e.ty) || is_resource(element(&x.ty)) => {
                match x.kind {
                    ExprKind::Var(Root::Global(array)) => Some(array),
                    _ => None,
                }
            }
            _ => None,
        };
        let args: Vec<&Expr> = match &e.kind {
            ExprKind::Builtin(_, args) => args.iter().collect(),
            ExprKind::Call(_, args) => args
                .iter()
                .filter_map(|a| match a {
                    Arg::Value(v) => Some(v),
                    Arg::Ref(_) => None,
                })
                .collect(),
            _ => {
                let mut array = None;
                super::children(e, &mut |x| array = array.or(computed(x)));
                return match array {
                    Some(array) => Err(self.unsupported(array)),
                    None => Ok(()),
                };
            }
        };
        if let Some(array) = args.into_iter().find_map(computed) {
            return self.switch(e, array, locals);
        }
        if let ExprKind::Call(f, args) = &mut e.kind {
            let params = resource_params(&self.module.functions[*f]);
            if params.is_empty() {
                return Ok(());
            }
            let mut resources = Vec::new();
            for &i in &params {
                match &args[i] {
                    Arg::Value(Expr {
                        kind: ExprKind::Var(Root::Global(g)),
                        ..
                    }) => resources.push(*g),
                    _ => {
                        let message = "a resource argument must be a resource variable";
                        return Err((self.span, message.to_string()));
                    }
                }
            }
            let mut i = 0;
            args.retain(|_| {
                i += 1;
                !params.contains(&(i - 1))
            });
            *f = self.copy(*f, &params, resources)?;
        }
        Ok(())
    }

    /// The function `f` for `resources` as the values of its parameters `params`.
    fn copy(
        &mut self,
        f: usize,
        params: &[usize],
        resources: Vec<usize>,
    ) -> Result<usize, Problem> {
        let key = (f, resources);
        if let Some(&copy) = self.copies.get(&key) {
            return Ok(copy);
        }
        let mut function = self.module.functions[f].clone();
        let values = params.iter().zip(&key.1);
        let globals: HashMap<usize, usize> = values
            .map(|(&i, &g)| (function.params[i].local, g))
            .collect();
        let root = |root: &mut Root| {
            if let Root::Local(id) = root
                && let Some(&g) = globals.get(id)
            {
                *root = Root::Global(g);
            }
        };
        super::visit_block_mut(
            &mut function.body,
            &|e| {
                if let ExprKind::Var(r) = &mut e.kind {
                    root(r);
                }
            },
            &root,
        );
        function.params.retain(|p| !globals.contains_key(&p.local));
        let copy = self.add(function)?;
        self.copies.insert(key, copy);
        Ok(copy)
    }

    fn add(&mut self, function: Function) -> Result<usize, Problem> {
        if self.module.functions.len() >= MAX_FUNCTIONS {
            let message = "the functions get too many different resources";
            return Err((self.span, message.to_string()));
        }
        self.module.functions.push(function);
        Ok(self.module.functions.len() - 1)
    }

    /// Replaces the call `e`, which gets a computed element of `array`, by a call of a
    /// function with a `switch` over the elements.
    fn switch(&mut self, e: &mut Expr, array: usize, locals: &[Local]) -> Result<(), Problem> {
        let mut params: Vec<Param> = Vec::new();
        let mut names: Vec<Local> = Vec::new();
        let mut outer = Vec::new();
        let mut inner = e.clone();
        let mut param = |dir, ty: Type, arg: Arg| {
            names.push(Local {
                name: "p".to_string(),
                ty,
                written: false,
            });
            params.push(Param {
                dir,
                ..Param::new(names.len() - 1)
            });
            outer.push(arg);
            names.len() - 1
        };
        let mut value = |v: &mut Expr| {
            // Constants stay: WGSL needs them in place for offsets.
            if fold::value(v, self.module, None).is_none() {
                let ty = v.ty.clone();
                let id = param(ParamDir::In, ty.clone(), Arg::Value(v.clone()));
                *v = Expr::var(Root::Local(id), ty);
            }
        };
        let mut whole = |v: &mut Expr| match &mut v.kind {
            ExprKind::Index(_, i) if is_resource(&v.ty) => value(i),
            _ if is_resource(element(&v.ty)) => {}
            _ => value(v),
        };
        match &mut inner.kind {
            ExprKind::Builtin(_, args) => args.iter_mut().for_each(whole),
            ExprKind::Call(_, args) => {
                for arg in args.iter_mut() {
                    if let Arg::Value(v) = arg {
                        whole(v);
                    }
                }
                for arg in args {
                    if let Arg::Ref(id) = arg {
                        let ty = locals[*id].ty.clone();
                        *id = param(ParamDir::InOut, ty, Arg::Ref(*id));
                    }
                }
            }
            _ => unreachable!("a call"),
        }
        let Type::Array(_, len) = self.module.globals[array].ty else {
            unreachable!("an array");
        };
        let mut selector = None;
        let mut cases: Vec<(Vec<Option<i64>>, Block)> = Vec::new();
        for i in 0..len {
            let mut call = inner.clone();
            let mut found = false;
            children_mut(&mut call, &mut |x| {
                if let ExprKind::Index(base, index) = &mut x.kind
                    && base.kind == ExprKind::Var(Root::Global(array))
                    && !found
                {
                    found = true;
                    selector = Some((**index).clone());
                    **index = Expr::int(i as i32);
                }
            });
            let stmt = match e.ty {
                Type::Void => Stmt::Eval(call),
                _ => Stmt::Return(Some(call)),
            };
            cases.push((vec![Some(i64::from(i))], vec![stmt]));
        }
        let mut selector = selector.expect("a computed index");
        if selector.ty != Type::INT {
            selector = Expr {
                kind: ExprKind::Convert(Box::new(selector)),
                ty: Type::INT,
            };
        }
        let mut body = vec![Stmt::Switch(selector, cases)];
        if e.ty != Type::Void {
            body.push(Stmt::Return(Some(super::zero(&e.ty))));
        }
        let key = format!("{names:?}{body:?}");
        let f = match self.switches.get(&key) {
            Some(&f) => f,
            None => {
                let f = self.add(Function {
                    name: format!("{}_at", self.module.globals[array].name),
                    params,
                    ret: e.ty.clone(),
                    ret_semantic: None,
                    ret_column_major: false,
                    locals: names,
                    body,
                    span: self.span,
                })?;
                self.switches.insert(key, f);
                f
            }
        };
        e.kind = ExprKind::Call(f, outer);
        Ok(())
    }

    /// The value of a constant index.
    fn constant(&self, index: &Expr) -> Option<u32> {
        match fold::value(index, self.module, None)?[..] {
            // A negative index is outside every array.
            [Literal::Int(i)] => Some(u32::try_from(i).unwrap_or(u32::MAX)),
            [Literal::Uint(u)] => Some(u),
            _ => None,
        }
    }

    /// The global that is element `index` of `array`.
    fn element(&self, array: usize, index: u32) -> Result<usize, Problem> {
        let array_type = &self.module.globals[array].ty;
        match array_type {
            Type::Array(_, len) if index < *len => Ok(self.elements[&array] + index as usize),
            _ => {
                let name = &self.module.globals[array].name;
                Err((self.span, format!("this index is outside of `{name}`")))
            }
        }
    }

    fn unsupported(&self, array: usize) -> Problem {
        let name = &self.module.globals[array].name;
        let message = format!("`{name}` needs a constant index here, as in Direct3D 11");
        (self.span, message)
    }
}
