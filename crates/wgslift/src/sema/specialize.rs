//! Gives each function the resources that its calls pass.
//!
//! WGSL cannot pass a storage buffer or a storage texture to a function, and it has no
//! arrays of resources that every device supports. So a function with resource
//! parameters becomes one function for each set of resources that it gets, and an array
//! of resources becomes one variable for each element. A computed index into such an
//! array becomes a `switch`.

use std::collections::{HashMap, HashSet};

use wgslift_syntax::{Diagnostic, Span};

use super::{children_mut, element, fold, is_resource, push_call, visit_block, visit_expr};
use crate::ir::{
    Access, Arg, Block, Element, Expr, ExprKind, Function, Literal, Local, Module, Param, ParamDir,
    Place, Root, Stmt,
};
use crate::types::Type;

/// The most functions that a module can get.
const MAX_FUNCTIONS: usize = 4096;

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
pub(super) fn specialize(module: &mut Module) -> Result<(), Diagnostic> {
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
            global.element = Some(Element {
                array: g,
                name: global.name.clone(),
                index: i,
                len,
            });
            global.name = format!("{}_{i}", global.name);
            global.ty = (*ty).clone();
            if let Some(register) = &mut global.register {
                register.index = register.index.saturating_add(i);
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

/// `ty` is an array of resources.
fn is_array(ty: &Type) -> bool {
    matches!(ty, Type::Array(..)) && is_resource(element(ty))
}

/// The bits of an integer as an `i32`.
fn to_int(e: Expr) -> Expr {
    if e.ty == Type::INT {
        return e;
    }
    Expr {
        kind: ExprKind::Convert(Box::new(e)),
        ty: Type::INT,
    }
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
    fn function(&mut self, f: usize) -> Result<(), Diagnostic> {
        self.span = self.module.functions[f].span;
        let mut body = std::mem::take(&mut self.module.functions[f].body);
        let mut locals = std::mem::take(&mut self.module.functions[f].locals);
        self.block(&mut body, &mut locals)?;
        visit_block(&body, &mut |e| push_call(e, &mut self.queue), &mut |_| {});
        self.module.functions[f].body = body;
        self.module.functions[f].locals = locals;
        Ok(())
    }

    fn block(&mut self, block: &mut Block, locals: &mut Vec<Local>) -> Result<(), Diagnostic> {
        for stmt in block {
            match stmt {
                Stmt::Local { init, .. } => {
                    if let Some(e) = init {
                        self.expr(e, locals)?;
                    }
                }
                Stmt::Assign(place, value) => {
                    self.expr(value, locals)?;
                    let array = self.place(place, locals)?;
                    if let Some(array) = array {
                        *stmt = self.switch_store(array, place, value, locals);
                    }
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

    /// Names the element that `place` is in. Returns the array when its index is computed.
    fn place(&mut self, place: &mut Place, locals: &[Local]) -> Result<Option<usize>, Diagnostic> {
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
            let Some(i) = self.constant(i) else {
                return Ok(Some(array));
            };
            place.root = Root::Global(self.element(array, i)?);
            place.path.remove(0);
        }
        Ok(None)
    }

    /// The store of `value` to `place`, in the element of `array` with a computed index.
    fn switch_store(
        &self,
        array: usize,
        place: &Place,
        value: &Expr,
        locals: &mut Vec<Local>,
    ) -> Stmt {
        let mut block = Vec::new();
        let mut once = |e: &Expr| {
            if matches!(e.kind, ExprKind::Var(_) | ExprKind::Literal(_)) {
                return e.clone();
            }
            locals.push(Local {
                name: "v".to_string(),
                ty: e.ty.clone(),
                written: false,
            });
            block.push(Stmt::Local {
                id: locals.len() - 1,
                init: Some(e.clone()),
            });
            Expr::var(Root::Local(locals.len() - 1), e.ty.clone())
        };
        let mut path = place.path.iter().map(|access| match access {
            Access::Index(i) => Access::Index(once(i)),
            part => part.clone(),
        });
        let Some(Access::Index(selector)) = path.next() else {
            unreachable!("a computed index");
        };
        let path: Vec<Access> = path.collect();
        let value = once(value);
        let first = self.elements[&array];
        let cases = (0..self.len(array)).map(|i| {
            let place = Place {
                root: Root::Global(first + i as usize),
                path: path.clone(),
            };
            let label = vec![Some(i64::from(i))];
            (label, vec![Stmt::Assign(place, value.clone())])
        });
        let cases = cases.collect();
        block.push(Stmt::Switch(to_int(selector), cases));
        Stmt::Block(block)
    }

    /// Names the element in `e`, a part of a resource that an atomic operation changes.
    fn address(&mut self, e: &mut Expr, locals: &[Local]) -> Result<(), Diagnostic> {
        match &mut e.kind {
            ExprKind::Index(x, i) => {
                self.expr(i, locals)?;
                match x.kind {
                    ExprKind::Var(Root::Global(array)) if self.elements.contains_key(&array) => {
                        let Some(i) = self.constant(i) else {
                            return Err(self.unsupported(array));
                        };
                        e.kind = ExprKind::Var(Root::Global(self.element(array, i)?));
                        Ok(())
                    }
                    _ => self.address(x, locals),
                }
            }
            ExprKind::Field(x, _) | ExprKind::Swizzle(x, _) => self.address(x, locals),
            ExprKind::Builtin(_, args) => args.iter_mut().try_for_each(|x| self.address(x, locals)),
            _ => Ok(()),
        }
    }

    fn expr(&mut self, e: &mut Expr, locals: &[Local]) -> Result<(), Diagnostic> {
        if let ExprKind::Address(part) = &mut e.kind {
            return self.address(part, locals);
        }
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
            ExprKind::Index(x, _) => match x.kind {
                ExprKind::Var(Root::Global(array)) if self.elements.contains_key(&array) => {
                    Some(array)
                }
                _ => None,
            },
            _ => None,
        };
        let args: Vec<&Expr> = match &e.kind {
            ExprKind::Builtin(_, args) => args.iter().collect(),
            ExprKind::Index(x, _) => vec![&**x],
            ExprKind::Sample { sampler, .. } => vec![&**sampler],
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
                        return Err(Diagnostic::error(self.span, message));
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
    ) -> Result<usize, Diagnostic> {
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

    fn add(&mut self, function: Function) -> Result<usize, Diagnostic> {
        if self.module.functions.len() >= MAX_FUNCTIONS {
            let message = "the functions get too many different resources";
            return Err(Diagnostic::unsupported(self.span, message));
        }
        self.module.functions.push(function);
        Ok(self.module.functions.len() - 1)
    }

    /// Replaces the call `e`, which gets a computed element of `array`, by a call of a
    /// function with a `switch` over the elements.
    fn switch(&mut self, e: &mut Expr, array: usize, locals: &[Local]) -> Result<(), Diagnostic> {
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
            ExprKind::Index(x, i) if is_array(&x.ty) => value(i),
            _ if is_resource(element(&v.ty)) => {}
            _ => value(v),
        };
        match &mut inner.kind {
            ExprKind::Builtin(..) | ExprKind::Index(..) | ExprKind::Sample { .. } => {
                children_mut(&mut inner, &mut whole);
            }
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
            _ => unreachable!("a call, a sample or a texel"),
        }
        let mut selector = None;
        let mut cases: Vec<(Vec<Option<i64>>, Block)> = Vec::new();
        for i in 0..self.len(array) {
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
        let selector = selector.expect("a computed index");
        let mut body = vec![Stmt::Switch(to_int(selector), cases)];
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
                    ret_precise: false,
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

    /// The number of elements of an array of resources.
    fn len(&self, array: usize) -> u32 {
        match self.module.globals[array].ty {
            Type::Array(_, len) => len,
            _ => 0,
        }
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
    fn element(&self, array: usize, index: u32) -> Result<usize, Diagnostic> {
        if index < self.len(array) {
            return Ok(self.elements[&array] + index as usize);
        }
        let name = &self.module.globals[array].name;
        let message = format!("this index is outside of `{name}`");
        Err(Diagnostic::error(self.span, message))
    }

    fn unsupported(&self, array: usize) -> Diagnostic {
        let name = &self.module.globals[array].name;
        let message = format!("`{name}` needs a constant index here");
        Diagnostic::unsupported(self.span, message)
    }
}
