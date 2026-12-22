//! Statements and initializers.

use std::collections::{HashMap, HashSet};

use wgslift_syntax::Span;
use wgslift_syntax::ast::{self, Modifier, StmtKind as K};

use super::expr::from_scalars;
use super::{Analyzer, R, is_const_expr};
use crate::ir::{self, Block, Expr, ExprKind, Root, Space, Stmt, UnaryOp};
use crate::types::Type;

impl Analyzer<'_> {
    /// Lowers statements in a new scope.
    pub fn block_stmts(&mut self, stmts: &[ast::Stmt]) -> Block {
        self.state().scopes.push(HashMap::new());
        let mut out = Vec::new();
        for s in stmts {
            self.stmt(s, &mut out);
        }
        self.pop_scope();
        out
    }

    /// One statement as a block of its own.
    fn sub_block(&mut self, s: &ast::Stmt) -> Block {
        match &s.kind {
            K::Block(b) => self.block_stmts(&b.stmts),
            _ => self.block_stmts(std::slice::from_ref(s)),
        }
    }

    fn take_pre(&mut self) -> Vec<Stmt> {
        std::mem::take(&mut self.state().pre)
    }

    /// Lowers one statement into `out`. After an error the statement is left out.
    fn stmt(&mut self, s: &ast::Stmt, out: &mut Block) {
        let before = self.take_pre();
        debug_assert!(
            before.is_empty(),
            "statements start with no pending statements"
        );
        if self.stmt_inner(s, out).is_err() {
            self.take_pre();
        }
    }

    fn stmt_inner(&mut self, s: &ast::Stmt, out: &mut Block) -> R<()> {
        match &s.kind {
            K::Empty => {}
            K::Var(v) => self.local_decl(v, out)?,
            K::Expr(e) => {
                self.effect(e)?;
                out.extend(self.take_pre());
            }
            K::Block(b) => {
                let block = self.block_stmts(&b.stmts);
                out.push(Stmt::Block(block));
            }
            K::If {
                cond,
                then,
                otherwise,
            } => {
                let c = self.condition(cond)?;
                out.extend(self.take_pre());
                let then = self.sub_block(then);
                let otherwise = otherwise
                    .as_deref()
                    .map(|o| self.sub_block(o))
                    .unwrap_or_default();
                out.push(Stmt::If(c, then, otherwise));
            }
            K::For {
                init,
                cond,
                step,
                body,
            } => {
                let own_scope = !self.dialect.for_init_outer_scope;
                if own_scope {
                    self.state().scopes.push(HashMap::new());
                }
                let mut outer = Vec::new();
                if let Some(init) = init {
                    self.stmt(init, &mut outer);
                }
                let result = self.loop_stmt(cond.as_ref(), step.as_ref(), body, s.span);
                if own_scope {
                    self.pop_scope();
                }
                outer.push(result?);
                if own_scope {
                    out.push(Stmt::Block(outer));
                } else {
                    out.extend(outer);
                }
            }
            K::While { cond, body } => {
                let l = self.loop_stmt(Some(cond), None, body, s.span)?;
                out.push(l);
            }
            K::DoWhile { body, cond } => {
                self.state().loops += 1;
                let saved_switches = std::mem::take(&mut self.state().switches);
                let body = self.sub_block(body);
                let c = self.condition(cond);
                self.state().switches = saved_switches;
                self.state().loops -= 1;
                let c = c?;
                let continuing = self.take_pre();
                out.push(Stmt::Loop {
                    body,
                    continuing,
                    break_if: Some(not(c)),
                });
            }
            K::Switch { value, cases } => self.switch(value, cases, s.span, out)?,
            K::Break => {
                let state = self.state();
                if state.loops == 0 && state.switches == 0 {
                    return Err(self.error(s.span, "`break` outside a loop or `switch`"));
                }
                out.push(Stmt::Break);
            }
            K::Continue => {
                if self.state().loops == 0 {
                    return Err(self.error(s.span, "`continue` outside a loop"));
                }
                out.push(Stmt::Continue);
            }
            K::Discard if self.stage == crate::Stage::Vertex => {
                return Err(self.error(s.span, "`discard` works only in a pixel shader"));
            }
            K::Discard => out.push(Stmt::Discard),
            K::Return(value) => {
                let ret = self.state().ret.clone();
                let value = match (value, &ret) {
                    (None, Type::Void) => None,
                    (None, _) => {
                        return Err(self.error(s.span, "this function must return a value"));
                    }
                    (Some(_), Type::Void) => {
                        return Err(self.error(s.span, "this function returns nothing"));
                    }
                    (Some(e), _) => {
                        let v = self.expr(e)?;
                        Some(self.convert(v, &ret, e.span, false))
                    }
                };
                out.extend(self.take_pre());
                out.push(Stmt::Return(value));
            }
            K::Enum(e) => self.declare_enum(e, ""),
            K::Typedef(t) => self.declare_typedef(t),
            K::Struct { def, vars } => {
                let statics = def
                    .fields
                    .iter()
                    .any(|f| f.modifiers.contains(&Modifier::Static));
                if !def.methods.is_empty() || !def.nested.is_empty() || statics {
                    return Err(self.error(
                        def.name.span,
                        "a struct inside a function cannot have methods, nested types or static fields",
                    ));
                }
                self.declare_struct(def);
                if let Some(v) = vars {
                    self.local_decl(v, out)?;
                }
            }
            _ => return Err(self.error(s.span, "this statement is not supported")),
        }
        Ok(())
    }

    /// A loop: the condition, with its own statements, runs at the top of each
    /// pass, and the step in the `continuing` block.
    fn loop_stmt(
        &mut self,
        cond: Option<&ast::Expr>,
        step: Option<&ast::Expr>,
        body: &ast::Stmt,
        span: Span,
    ) -> R<Stmt> {
        let _ = span;
        let mut lowered = Vec::new();
        if let Some(c) = cond {
            let c = self.condition(c)?;
            lowered.extend(self.take_pre());
            lowered.push(Stmt::If(not(c), vec![Stmt::Break], Vec::new()));
        }
        self.state().loops += 1;
        let saved_switches = std::mem::take(&mut self.state().switches);
        lowered.extend(self.sub_block(body));
        let continuing = match step {
            Some(step) => self.effect(step).map(|_| self.take_pre()),
            None => Ok(Vec::new()),
        };
        self.state().switches = saved_switches;
        self.state().loops -= 1;
        Ok(Stmt::Loop {
            body: lowered,
            continuing: continuing?,
            break_if: None,
        })
    }

    fn switch(
        &mut self,
        value: &ast::Expr,
        cases: &[ast::SwitchCase],
        span: Span,
        out: &mut Block,
    ) -> R<()> {
        let v = self.expr(value)?;
        if v.ty.size() != Some(1) {
            return Err(self.error(value.span, "`switch` needs a number"));
        }
        let v = self.convert(v, &Type::INT, value.span, true);
        out.extend(self.take_pre());
        let mut lowered: Vec<(Vec<Option<i64>>, Block)> = Vec::new();
        let mut carried = Vec::new();
        // The labels as the printed `i32` values, to find one that appears twice.
        let mut seen = HashSet::new();
        self.state().switches += 1;
        for (i, case) in cases.iter().enumerate() {
            let mut labels = std::mem::take(&mut carried);
            for label in &case.labels {
                let n = match label {
                    Some(e) => match self.const_int(e) {
                        Ok(n) if !(i64::from(i32::MIN)..=i64::from(u32::MAX)).contains(&n) => {
                            self.error(e.span, format!("the case label {n} is out of range"));
                            continue;
                        }
                        Ok(n) => Some(n),
                        Err(_) => continue,
                    },
                    None => None,
                };
                if !seen.insert(n.map(|n| n as i32)) {
                    let what = n.map_or("`default`".to_string(), |n| format!("the case label {n}"));
                    self.error(case.span, format!("{what} appears twice"));
                }
                labels.push(n);
            }
            let block = self.block_stmts(&case.stmts);
            let last = i + 1 == cases.len();
            if block.is_empty() && !last {
                // An empty case falls into the next one: they share a body.
                carried = labels;
                continue;
            }
            if !ends_case(&block) && !last {
                self.error(
                    case.span,
                    "a `case` that falls into the next one is not supported",
                );
            }
            lowered.push((labels, block));
        }
        self.state().switches -= 1;
        let _ = span;
        out.push(Stmt::Switch(v, lowered));
        Ok(())
    }

    fn local_decl(&mut self, v: &ast::VarDecl, out: &mut Block) -> R<()> {
        let base = self.resolve_type(&v.ty)?;
        if matches!(base, Type::Sampler(_)) {
            return Err(self.error(v.span, "local samplers are not supported"));
        }
        // A `static` local keeps its value between calls: it is a private global.
        let is_static =
            v.modifiers.contains(&Modifier::Static) && !v.modifiers.contains(&Modifier::Const);
        for d in &v.declarators {
            let ty = self.array_type(base.clone(), &d.array, d.span)?;
            if is_static {
                let value = match &d.init {
                    Some(init) => Some(self.static_value(init, &ty, d.span)?),
                    None => None,
                };
                let (init, entry_init) = match value {
                    Some(v) if !is_const_expr(&v, &self.module.globals) => (None, Some(v)),
                    value => (value, None),
                };
                let g = self.module.globals.len();
                self.module.globals.push(ir::Global {
                    name: d.name.name.clone(),
                    ty,
                    space: Space::Private,
                    init,
                    entry_init,
                    span: d.span,
                    column_major: false,
                    register: None,
                });
                let scope = self.state().scopes.last_mut().expect("one scope at least");
                scope.insert(d.name.name.clone(), Root::Global(g));
                continue;
            }
            let init = match &d.init {
                Some(init) => Some(self.initializer(init, &ty, d.span)?),
                None => None,
            };
            let id = self.new_local(&d.name.name, ty);
            out.extend(self.take_pre());
            out.push(Stmt::Local { id, init });
        }
        Ok(())
    }

    /// The value of a `static` local. fxc sets it once, when the shader starts, so
    /// it is the value of a global: it sees globals and other `static` locals only.
    fn static_value(&mut self, init: &ast::Initializer, ty: &Type, span: Span) -> R<Expr> {
        if let Some((name, at)) = self.local_in(init) {
            return Err(self.error(
                at,
                format!("the value of a `static` local cannot use the local `{name}`"),
            ));
        }
        let state = self.func.take().expect("inside a function");
        let mut shadowed = Vec::new();
        for scope in &state.scopes {
            for (name, root) in scope {
                if let Root::Global(g) = root {
                    shadowed.push((name.clone(), self.globals.insert(name.clone(), *g)));
                }
            }
        }
        let value = self.initializer(init, ty, span);
        for (name, previous) in shadowed.into_iter().rev() {
            match previous {
                Some(g) => self.globals.insert(name, g),
                None => self.globals.remove(&name),
            };
        }
        self.func = Some(state);
        value
    }

    /// The first name in `init` that is a local of the current function.
    fn local_in(&self, init: &ast::Initializer) -> Option<(String, Span)> {
        match init {
            ast::Initializer::Expr(e) => self.local_in_expr(e),
            ast::Initializer::List(items, _) => items.iter().find_map(|i| self.local_in(i)),
            ast::Initializer::SamplerState(..) => None,
            _ => None,
        }
    }

    fn local_in_expr(&self, e: &ast::Expr) -> Option<(String, Span)> {
        use ast::ExprKind as E;
        let find = |list: &[&ast::Expr]| list.iter().find_map(|x| self.local_in_expr(x));
        match &e.kind {
            E::Ident(name) => matches!(self.lookup_scoped(name), Some(Root::Local(_)))
                .then(|| (name.clone(), e.span)),
            E::Literal(_) => None,
            E::Unary(_, x) | E::Cast(_, x) | E::Member(x, _) => self.local_in_expr(x),
            E::Binary(_, a, b) | E::Assign(_, a, b) | E::Index(a, b) => find(&[a, b]),
            E::Ternary(c, a, b) => find(&[c, a, b]),
            E::Comma(list) | E::Construct(_, list) => {
                list.iter().find_map(|x| self.local_in_expr(x))
            }
            E::Call(_, args) => args.iter().find_map(|x| self.local_in_expr(x)),
            _ => None,
        }
    }

    /// The value of an initializer of type `ty`. A `{}` list is flattened into
    /// scalars and rebuilt in the shape of `ty`, as HLSL does.
    pub fn initializer(&mut self, init: &ast::Initializer, ty: &Type, span: Span) -> R<Expr> {
        match init {
            ast::Initializer::Expr(e) => {
                let v = self.expr(e)?;
                Ok(self.convert(v, ty, e.span, false))
            }
            ast::Initializer::List(items, list_span) => {
                let mut parts = Vec::new();
                self.list_values(items, &mut parts, span)?;
                let mut scalars = Vec::new();
                for (v, e) in self.operands(&parts)?.into_iter().zip(&parts) {
                    if !v.ty.is_numeric() {
                        return Err(self.error(e.span, "a `{}` list takes numbers only"));
                    }
                    scalars.extend(self.flatten(v, e.span));
                }
                let total = scalars.len();
                let mut it = scalars.into_iter();
                let value = self.build(ty, &mut it, *list_span)?;
                let left = it.count();
                if left > 0 {
                    return Err(
                        self.error(*list_span, format!("{left} values too many, of {total}"))
                    );
                }
                Ok(value)
            }
            ast::Initializer::SamplerState(..) => {
                Err(self.error(span, "only a sampler takes `sampler_state`"))
            }
            _ => Err(self.error(span, "this initializer is not supported")),
        }
    }

    /// The expressions in a `{}` list, nested lists included.
    fn list_values<'e>(
        &mut self,
        items: &'e [ast::Initializer],
        out: &mut Vec<&'e ast::Expr>,
        span: Span,
    ) -> R<()> {
        for item in items {
            match item {
                ast::Initializer::List(inner, _) => self.list_values(inner, out, span)?,
                ast::Initializer::Expr(e) => out.push(e),
                ast::Initializer::SamplerState(_, span) => {
                    return Err(self.error(*span, "`sampler_state` is not a value"));
                }
                _ => return Err(self.error(span, "this initializer is not supported")),
            }
        }
        Ok(())
    }

    pub fn build(&mut self, ty: &Type, it: &mut std::vec::IntoIter<Expr>, span: Span) -> R<Expr> {
        let mut next = |a: &mut Self, scalar: &Type| match it.next() {
            Some(v) => Ok(a.convert(v, scalar, span, true)),
            None => Err(a.error(span, "too few values in the `{}` list")),
        };
        let parts = match ty {
            Type::Scalar(_) => return next(self, ty),
            Type::Vector(s, n) => (0..*n)
                .map(|_| next(self, &Type::Scalar(*s)))
                .collect::<R<Vec<_>>>()?,
            Type::Matrix { scalar, rows, cols } => {
                let parts = (0..rows * cols).map(|_| next(self, &Type::Scalar(*scalar)));
                return Ok(from_scalars(parts.collect::<R<Vec<_>>>()?, ty));
            }
            Type::Array(element, n) => (0..*n)
                .map(|_| self.build(element, it, span))
                .collect::<R<Vec<_>>>()?,
            Type::Struct(s) => {
                let fields: Vec<Type> = self.module.structs[*s]
                    .fields
                    .iter()
                    .map(|f| f.ty.clone())
                    .collect();
                fields
                    .iter()
                    .map(|f| self.build(f, it, span))
                    .collect::<R<Vec<_>>>()?
            }
            Type::Void | Type::Sampler(_) => {
                return Err(self.error(span, "this type has no `{}` value"));
            }
        };
        Ok(Expr {
            kind: ExprKind::Construct(parts),
            ty: ty.clone(),
        })
    }
}

/// `!c` for a bool condition.
fn not(c: Expr) -> Expr {
    Expr {
        kind: ExprKind::Unary(UnaryOp::Not, Box::new(c)),
        ty: Type::BOOL,
    }
}

/// The last statement of a case leaves it, also from inside a nested block.
fn ends_case(block: &[Stmt]) -> bool {
    match block.last() {
        Some(Stmt::Break | Stmt::Return(_) | Stmt::Discard | Stmt::Continue) => true,
        Some(Stmt::Block(inner)) => ends_case(inner),
        _ => false,
    }
}
