//! Statements and initializers.

use std::collections::{HashMap, HashSet};

use wgslift_syntax::Span;
use wgslift_syntax::ast::{self, Modifier, StmtKind as K};

use super::expr::from_scalars;
use super::unroll::has_jump;
use super::{Analyzer, R, fold, is_const_expr};
use crate::ir::{self, Block, Expr, ExprKind, Place, Root, Space, Stmt, UnaryOp};
use crate::types::Type;

/// The most statements that all `case`s together copy from the ones they fall into.
const MAX_COPIED_STMTS: usize = 65536;

/// The most tests of a row in one nested `if`.
const CHAIN_PART: usize = 32;

impl Analyzer<'_> {
    /// Lowers statements in a new scope.
    pub fn block_stmts(&mut self, stmts: &[ast::Stmt]) -> Block {
        self.state().scopes.push(HashMap::new());
        let mut out = Vec::new();
        for s in stmts {
            self.stmt(s, &mut out);
        }
        self.pop_scope();
        // Code that never runs can make the module invalid.
        if let Some(end) = out.iter().position(|s| !completes(s)) {
            out.truncate(end + 1);
        }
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
            K::Var(v) => self.local_decl(v, false, out)?,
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
                let start = self.doubts.len();
                let then = self.sub_block(then);
                let middle = self.doubts.len();
                let otherwise = otherwise
                    .as_deref()
                    .map(|o| self.sub_block(o))
                    .unwrap_or_default();
                self.drop_doubts(&c, false, middle..self.doubts.len());
                self.drop_doubts(&c, true, start..middle);
                out.push(Stmt::If(c, then, otherwise));
            }
            K::IfChain { arms, otherwise } => self.if_chain(arms, otherwise.as_deref(), out)?,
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
                match init.as_deref() {
                    // fxc lets a loop variable replace one of the same name.
                    Some(ast::Stmt {
                        kind: K::Var(v), ..
                    }) if !own_scope => {
                        if self.local_decl(v, true, &mut outer).is_err() {
                            self.take_pre();
                        }
                    }
                    Some(init) => self.stmt(init, &mut outer),
                    None => {}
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
                let forever = self.is_true(&c);
                if forever && !leaves(&body, true) {
                    return Err(self.unsupported(s.span, "this loop never ends"));
                }
                out.push(Stmt::Loop {
                    body,
                    continuing,
                    break_if: (!forever).then(|| not(c)),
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
            K::Discard => {
                if self.stage != crate::Stage::Fragment {
                    self.stage_error(s.span, "`discard` works only in a pixel shader");
                }
                out.push(Stmt::Discard);
            }
            K::Return(value) => {
                let ret = self.state().ret.clone();
                let value = match (value, &ret) {
                    (None, Type::Void) => None,
                    (None, _) => {
                        return Err(self.error(s.span, "this function must return a value"));
                    }
                    // DXC accepts the call of another `void` function here.
                    (Some(e), Type::Void) => {
                        let v = self.expr(e)?;
                        if self.dialect.fxc || v.ty != Type::Void {
                            return Err(self.error(s.span, "this function returns nothing"));
                        }
                        self.keep_effects(v, e.span);
                        None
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
            K::Using(u) => self.using(u),
            K::StaticAssert(a) => self.static_assert(a),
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
                    self.local_decl(v, false, out)?;
                }
            }
            _ => return Err(self.unsupported(s.span, "this statement is not supported yet")),
        }
        Ok(())
    }

    fn if_chain(
        &mut self,
        arms: &[(ast::Expr, ast::Stmt)],
        otherwise: Option<&ast::Stmt>,
        out: &mut Block,
    ) -> R<()> {
        let mut tests = Vec::new();
        for (cond, then) in arms {
            let cond = self.condition(cond)?;
            let pre = self.take_pre();
            let doubts = self.doubts.len();
            let then = self.sub_block(then);
            self.drop_doubts(&cond, true, doubts..self.doubts.len());
            tests.push((pre, cond, then));
        }
        let otherwise = otherwise.map(|o| self.sub_block(o)).unwrap_or_default();
        self.tests(tests, otherwise, out);
        Ok(())
    }

    /// A long row of tests, each with the statements before it and its block. WGSL
    /// compilers limit how deep `else` blocks nest, so each part of the row is a statement
    /// of its own: it runs when no test before it passed.
    pub fn tests(
        &mut self,
        tests: Vec<(Block, Expr, Block)>,
        mut otherwise: Block,
        out: &mut Block,
    ) {
        // The local that is true when a part that can go on found no true test.
        let mut open: Option<usize> = None;
        let set = |id: usize, value: bool| {
            let place = ir::Place {
                root: Root::Local(id),
                path: Vec::new(),
            };
            let literal = ExprKind::Literal(ir::Literal::Bool(value));
            let value = Expr {
                kind: literal,
                ty: Type::BOOL,
            };
            Stmt::Assign(place, value)
        };
        let mut tests = tests.into_iter().peekable();
        while tests.peek().is_some() {
            let guard = open;
            let part: Vec<_> = tests.by_ref().take(CHAIN_PART).collect();
            let mut block = if tests.peek().is_some() {
                if open.is_none() && part.iter().any(|(_, _, b)| b.iter().all(completes)) {
                    let id = self.new_local("", Type::BOOL);
                    self.state().locals[id].written = true;
                    out.push(Stmt::Local { id, init: None });
                    open = Some(id);
                }
                open.iter().map(|&id| set(id, true)).collect()
            } else {
                std::mem::take(&mut otherwise)
            };
            for (mut pre, cond, then) in part.into_iter().rev() {
                pre.push(Stmt::If(cond, then, block));
                block = pre;
            }
            match guard {
                Some(id) => {
                    block.insert(0, set(id, false));
                    out.push(Stmt::If(
                        Expr::var(Root::Local(id), Type::BOOL),
                        block,
                        Vec::new(),
                    ));
                }
                None => out.append(&mut block),
            }
        }
    }

    /// The condition is a constant that is true.
    fn is_true(&self, cond: &Expr) -> bool {
        self.value_of(cond).as_deref() == Some(&[ir::Literal::Bool(true)])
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
        let mut lowered = Vec::new();
        if let Some(c) = cond {
            let c = self.condition(c)?;
            lowered.extend(self.take_pre());
            if !self.is_true(&c) {
                lowered.push(Stmt::If(not(c), vec![Stmt::Break], Vec::new()));
            }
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
        if !leaves(&lowered, true) {
            return Err(self.unsupported(span, "this loop never ends"));
        }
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
            if block.is_empty() && i + 1 < cases.len() {
                // An empty case falls into the next one: they share a body.
                carried = labels;
                continue;
            }
            lowered.push((labels, block));
        }
        self.state().switches -= 1;
        // WGSL has no fallthrough: a case that falls into the next one gets a copy.
        for i in (0..lowered.len().saturating_sub(1)).rev() {
            let falls = |s: &Stmt| completes(s) && !matches!(s, Stmt::Discard);
            if lowered[i].1.iter().all(falls) {
                let next = lowered[i + 1].1.clone();
                self.copied_stmts += count_stmts(&next);
                if self.copied_stmts > MAX_COPIED_STMTS {
                    return Err(self.error(span, "too much code falls into the next `case`"));
                }
                lowered[i].1.push(Stmt::Block(next));
            }
        }
        out.push(Stmt::Switch(v, lowered));
        Ok(())
    }

    fn local_decl(&mut self, v: &ast::VarDecl, replaces: bool, out: &mut Block) -> R<()> {
        let result = self.declare_locals(v, replaces, out);
        if result.is_err() {
            let names = v.declarators.iter().map(|d| d.name.name.clone());
            self.state().failed.extend(names);
        }
        result
    }

    fn declare_locals(&mut self, v: &ast::VarDecl, replaces: bool, out: &mut Block) -> R<()> {
        let base = self.resolve_type(&v.ty)?;
        if base == Type::Void {
            return Err(self.error(v.ty.span, "a variable cannot have the type `void`"));
        }
        let is_static = v.modifiers.contains(&Modifier::Static);
        let is_const = v.modifiers.contains(&Modifier::Const);
        let holds_resource = self.holds_resource(&base).is_some();
        for d in &v.declarators {
            if !replaces || d.name.name == "this" {
                self.check_new_name(&d.name.name, d.name.span)?;
            }
            if is_static && !is_const && holds_resource {
                let message = "a `static` local with a resource is not supported yet";
                return Err(self.unsupported(d.span, message));
            }
            let (messages, doubts) = (self.diagnostics.len(), self.doubts.len());
            let first_new = self.state().locals.len();
            let (ty, init) = self.declared(&base, d)?;
            let pre = self.take_pre();
            let value = init.as_ref().and_then(|v| self.value_of(v));
            if is_static && !holds_resource {
                let varies = |v| self.varies(v, &pre, first_new);
                if pre.is_empty() && (init.is_none() || value.is_some()) {
                    if !is_const {
                        let value = value.map(|v| fold::literal(&v, &ty, &self.module.structs));
                        let g = self.private(d, ty);
                        self.module.globals[g].init = value;
                        continue;
                    }
                } else if !self.dialect.fxc && init.as_ref().is_some_and(varies) {
                    self.set_at_first(d, ty, init, pre, out);
                    continue;
                } else if self.dialect.fxc || !is_const {
                    self.diagnostics.truncate(messages);
                    self.doubts.truncate(doubts);
                    self.static_local(&base, d)?;
                    continue;
                }
            }
            let elements = !self.dialect.fxc && super::is_resource(&ty);
            let id = self.new_local(&d.name.name, ty);
            if is_const && !elements {
                self.state().consts.insert(id, value);
            }
            out.extend(pre);
            out.push(Stmt::Local { id, init });
        }
        Ok(())
    }

    /// Declares the `static` local `d`. It keeps its value between calls, so it is a
    /// private global, which gets its value when the shader starts.
    fn static_local(&mut self, base: &Type, d: &ast::Declarator) -> R<()> {
        let (ty, value) = self.static_value(base, d)?;
        let (init, entry_init) = match value {
            Some(v) if !is_const_expr(&v, &self.module.globals) => (None, Some(v)),
            value => (value, None),
        };
        let g = self.private(d, ty);
        self.module.globals[g].init = init;
        self.module.globals[g].entry_init = entry_init;
        Ok(())
    }

    /// Declares the `static` local `d`, which gets its value when the code first comes to
    /// it, as in dxc.
    fn set_at_first(
        &mut self,
        d: &ast::Declarator,
        ty: Type,
        value: Option<Expr>,
        pre: Block,
        out: &mut Block,
    ) {
        let is_set = self.module.globals.len();
        let name = format!("{}_is_set", d.name.name);
        let flag = ir::Global::new(name, Type::BOOL, Space::Private, d.span);
        self.module.globals.push(flag);
        let g = self.private(d, ty);
        let store = |g, value| {
            let place = Place {
                root: Root::Global(g),
                path: Vec::new(),
            };
            Stmt::Assign(place, value)
        };
        let mut then = pre;
        then.extend(value.map(|v| store(g, v)));
        then.push(store(is_set, Expr::bool(true)));
        let is_set = Expr::var(Root::Global(is_set), Type::BOOL);
        let first = self.prefix(UnaryOp::Not, is_set);
        out.push(Stmt::If(first, then, Vec::new()));
    }

    /// Declares the local `d` as a private global.
    fn private(&mut self, d: &ast::Declarator, ty: Type) -> usize {
        let g = self.module.globals.len();
        let name = d.name.name.clone();
        let global = ir::Global::new(name.clone(), ty, Space::Private, d.span);
        self.module.globals.push(global);
        let scope = self.state().scopes.last_mut().expect("one scope at least");
        scope.insert(name, Root::Global(g));
        g
    }

    /// The value of a `static` local. fxc sets it once, when the shader starts, so
    /// it is the value of a global: it sees globals, constants and other `static` locals only.
    fn static_value(&mut self, base: &Type, d: &ast::Declarator) -> R<(Type, Option<Expr>)> {
        let sizes = || d.array.iter().flatten();
        while let Some((name, at)) = sizes()
            .find_map(|e| self.local_in_expr(e))
            .or_else(|| d.init.as_ref().and_then(|init| self.local_in(init)))
        {
            if !self.make_constant(&name, at) {
                return Err(self.error(
                    at,
                    format!("the value of a `static` local cannot use the local `{name}`"),
                ));
            }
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
        let value = self.global_value(d, |a| a.declared(base, d));
        for (name, previous) in shadowed.into_iter().rev() {
            match previous {
                Some(g) => self.globals.insert(name, g),
                None => self.globals.remove(&name),
            };
        }
        self.func = Some(state);
        value
    }

    /// Turns the local `name` into a constant of the module, if its value is known.
    fn make_constant(&mut self, name: &str, span: Span) -> bool {
        let g = self.module.globals.len();
        let state = self.func.as_mut().expect("inside a function");
        let scope = state.scopes.iter_mut().rev().find_map(|s| s.get_mut(name));
        let Some(root @ &mut Root::Local(id)) = scope else {
            return false;
        };
        let Some(Some(value)) = state.consts.get(&id) else {
            return false;
        };
        *root = Root::Global(g);
        let ty = state.locals[id].ty.clone();
        let value = fold::literal(value, &ty, &self.module.structs);
        let global = ir::Global::new(name, ty, Space::Const, span);
        self.module.globals.push(ir::Global {
            init: Some(value),
            ..global
        });
        true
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
            E::Unary(_, x) | E::Cast(_, _, x) | E::Member(x, _) => self.local_in_expr(x),
            E::Binary(_, a, b) | E::Assign(_, a, b) | E::Index(a, b) => find(&[a, b]),
            E::Chain(first, rest) => std::iter::once(&**first)
                .chain(rest.iter().map(|(_, x)| x))
                .find_map(|x| self.local_in_expr(x)),
            E::Ternary(c, a, b) => find(&[c, a, b]),
            E::TernaryChain(arms, last) => arms
                .iter()
                .flat_map(|(c, a)| [c, a])
                .chain([&**last])
                .find_map(|x| self.local_in_expr(x)),
            E::AssignChain(targets, value) => targets
                .iter()
                .map(|(target, _)| target)
                .chain([&**value])
                .find_map(|x| self.local_in_expr(x)),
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
                let v = self.keep_element(v);
                Ok(self.convert(v, ty, e.span, false))
            }
            ast::Initializer::List(items, list_span) => {
                let scalars = self.list_scalars(items, span)?;
                if let Type::Struct(s) = *ty
                    && self.bit_fields.contains_key(&s)
                    && scalars.len() == items.len()
                {
                    return self.build_packed(s, scalars, *list_span);
                }
                let total = scalars.len();
                let mut it = scalars.into_iter();
                let value = self.build(ty, &mut it, *list_span)?;
                let left = it.count();
                if left > 0 {
                    let message = format!("this takes {} values, found {total}", total - left);
                    return Err(self.error(*list_span, message));
                }
                Ok(value)
            }
            ast::Initializer::SamplerState(..) => {
                Err(self.error(span, "only a sampler takes `sampler_state`"))
            }
            _ => Err(self.unsupported(span, "this initializer is not supported")),
        }
    }

    /// The scalar components of the values in a `{}` list.
    pub fn list_scalars(&mut self, items: &[ast::Initializer], span: Span) -> R<Vec<Expr>> {
        let mut parts = Vec::new();
        self.list_values(items, &mut parts, span)?;
        let mut scalars = Vec::new();
        for (v, e) in self.operands(&parts)?.into_iter().zip(&parts) {
            if v.ty == Type::Void {
                return Err(self.error(e.span, "this has no value"));
            }
            scalars.extend(self.flatten(v, e.span));
        }
        Ok(scalars)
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
                _ => return Err(self.unsupported(span, "this initializer is not supported")),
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
            Type::Scalar(_) | Type::Sampler(_) | Type::Resource(_) => return next(self, ty),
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
                self.without_bit_fields(*s, span)?;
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
            Type::Void | Type::Atomic(_) => {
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
pub(super) fn not(c: Expr) -> Expr {
    Expr {
        kind: ExprKind::Unary(UnaryOp::Not, Box::new(c)),
        ty: Type::BOOL,
    }
}

/// Control can reach the statement after `s`.
pub(super) fn completes(s: &Stmt) -> bool {
    match s {
        Stmt::Break | Stmt::Continue | Stmt::Return(_) => false,
        Stmt::If(_, a, b) => a.iter().all(completes) || b.iter().all(completes),
        Stmt::Block(b) => b.iter().all(completes),
        Stmt::Switch(_, cases) => {
            !cases.iter().any(|(labels, _)| labels.contains(&None))
                || (cases.iter()).any(|(_, b)| b.iter().all(completes) || leaves(b, false))
        }
        Stmt::Loop { body, break_if, .. } => {
            let passes = || body.iter().all(completes) || has_jump(body, false);
            leaves(body, false) || break_if.is_some() && passes()
        }
        _ => true,
    }
}

/// `block` can leave the loop or `switch` around it with a `break`, or, when
/// `returns` is set, with a `return`.
pub(super) fn leaves(block: &[Stmt], returns: bool) -> bool {
    block.iter().any(|s| match s {
        Stmt::Break => true,
        Stmt::Return(_) => returns,
        Stmt::If(_, a, b) => leaves(a, returns) || leaves(b, returns),
        Stmt::Block(b) => leaves(b, returns),
        Stmt::Loop { body, .. } => returns && returns_inside(body),
        Stmt::Switch(_, cases) => returns && cases.iter().any(|(_, b)| returns_inside(b)),
        _ => false,
    })
}

pub(super) fn returns_inside(block: &[Stmt]) -> bool {
    block.iter().any(|s| match s {
        Stmt::Return(_) => true,
        Stmt::If(_, a, b) => returns_inside(a) || returns_inside(b),
        Stmt::Block(b) | Stmt::Loop { body: b, .. } => returns_inside(b),
        Stmt::Switch(_, cases) => cases.iter().any(|(_, b)| returns_inside(b)),
        _ => false,
    })
}

/// The number of statements in `block`, nested ones included.
fn count_stmts(block: &[Stmt]) -> usize {
    let nested = |s: &Stmt| match s {
        Stmt::If(_, a, b) => count_stmts(a) + count_stmts(b),
        Stmt::Block(b) => count_stmts(b),
        Stmt::Loop {
            body, continuing, ..
        } => count_stmts(body) + count_stmts(continuing),
        Stmt::Switch(_, cases) => cases.iter().map(|(_, b)| count_stmts(b)).sum(),
        _ => 0,
    };
    block.iter().map(|s| 1 + nested(s)).sum()
}
