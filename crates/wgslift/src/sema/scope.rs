//! Scopes: namespaces, enums, and the types and enumerators that a function
//! declares.
//!
//! A declaration in a namespace gets its qualified name, for example `N::M::x`,
//! and a name is looked up from the innermost enclosing scope out, as in C++.
//! The printer gets `N_M_x`, because WGSL names cannot hold `::`.

use wgslift_syntax::ast::{self, Item};

use super::Analyzer;
use super::expr::type_name;
use crate::ir::{Expr, ExprKind, Literal};
use crate::types::{Scalar, Type};

/// A type or an enumerator that a function declares.
pub(crate) struct LocalName {
    /// The index of the scope that declares it.
    pub depth: usize,
    pub name: String,
    pub kind: LocalKind,
}

pub(crate) enum LocalKind {
    Type(Type),
    Value(i64, Scalar),
}

/// `name` inside `scope`.
pub(crate) fn qualify(scope: &str, name: &str) -> String {
    if scope.is_empty() {
        name.to_string()
    } else {
        format!("{scope}::{name}")
    }
}

/// One item outside every namespace, with its declared names qualified.
pub(crate) struct Flat {
    pub item: Item,
    /// The scope that the item's names are looked up in.
    pub scope: String,
}

/// The items and the items of the namespaces in them, in source order.
pub(crate) fn flatten(items: Vec<Item>) -> Vec<Flat> {
    let mut out = Vec::new();
    // A stack of its own: namespaces nest as deep as the parser lets them.
    let mut stack = vec![(String::new(), items.into_iter())];
    while let Some((scope, rest)) = stack.last_mut() {
        let Some(item) = rest.next() else {
            stack.pop();
            continue;
        };
        let scope = scope.clone();
        let item = match item {
            Item::Namespace(ns) => {
                let inner = match &ns.name {
                    Some(n) => qualify(&scope, &n.name),
                    None => scope,
                };
                stack.push((inner, ns.items.into_iter()));
                continue;
            }
            Item::Variable(mut v) => {
                qualify_declarators(&mut v, &scope);
                Item::Variable(v)
            }
            Item::Buffer(mut b) => {
                for m in &mut b.members {
                    qualify_declarators(m, &scope);
                }
                Item::Buffer(b)
            }
            Item::Function(mut f) => {
                f.name.name = qualify(&scope, &f.name.name);
                Item::Function(f)
            }
            Item::Typedef(mut t) => {
                for (n, _) in &mut t.names {
                    n.name = qualify(&scope, &n.name);
                }
                Item::Typedef(t)
            }
            Item::Struct(mut s) => {
                s.name.name = qualify(&scope, &s.name.name);
                let path = s.name.name.clone();
                out.push(Flat {
                    item: Item::Struct(s),
                    scope: path,
                });
                continue;
            }
            // An enum is qualified when it is declared.
            other => other,
        };
        out.push(Flat { item, scope });
    }
    out
}

fn qualify_declarators(v: &mut ast::VarDecl, scope: &str) {
    for d in &mut v.declarators {
        d.name.name = qualify(scope, &d.name.name);
    }
}

/// Replaces the `::` in the names of structs, globals and functions.
pub(crate) fn mangle(module: &mut crate::ir::Module) {
    let names = module
        .structs
        .iter_mut()
        .map(|s| &mut s.name)
        .chain(module.globals.iter_mut().map(|g| &mut g.name))
        .chain(module.functions.iter_mut().map(|f| &mut f.name));
    for name in names {
        if name.contains("::") {
            *name = name.replace("::", "_");
        }
    }
}

/// The value of an enumerator.
pub(crate) fn enumerator(value: i64, scalar: Scalar) -> Expr {
    let literal = match scalar {
        Scalar::Uint => Literal::Uint(value as u32),
        _ => Literal::Int(value as i32),
    };
    Expr {
        kind: ExprKind::Literal(literal),
        ty: Type::Scalar(scalar),
    }
}

impl Analyzer<'_> {
    /// The declared name that `name`, written in the current scope, refers to:
    /// the one in the innermost enclosing scope that `known` accepts.
    pub fn resolve_name(&self, name: &str, known: impl Fn(&str) -> bool) -> Option<String> {
        let mut prefix = self.scope.as_str();
        while !prefix.is_empty() {
            let candidate = format!("{prefix}::{name}");
            if known(&candidate) {
                return Some(candidate);
            }
            prefix = prefix.rfind("::").map_or("", |i| &prefix[..i]);
        }
        known(name).then(|| name.to_string())
    }

    /// A type that the current function declares.
    pub fn local_type(&self, name: &str) -> Option<Type> {
        let state = self.func.as_ref()?;
        state.local_names.iter().rev().find_map(|n| match &n.kind {
            LocalKind::Type(ty) if n.name == name => Some(ty.clone()),
            _ => None,
        })
    }

    /// An enumerator that the current function declares, unless a local variable
    /// in the same or an inner scope hides it.
    pub fn local_enumerator(&self, name: &str) -> Option<(i64, Scalar)> {
        let state = self.func.as_ref()?;
        let (depth, value) = state.local_names.iter().rev().find_map(|n| match n.kind {
            LocalKind::Value(v, s) if n.name == name => Some((n.depth, (v, s))),
            _ => None,
        })?;
        let var = state.scopes.iter().rposition(|s| s.contains_key(name));
        var.is_none_or(|d| d < depth).then_some(value)
    }

    fn declare_local(&mut self, name: String, kind: LocalKind) {
        let state = self.state();
        let depth = state.scopes.len() - 1;
        state.local_names.push(LocalName { depth, name, kind });
    }

    /// Leaves the innermost scope of the current function.
    pub fn pop_scope(&mut self) {
        let state = self.state();
        state.scopes.pop();
        let depth = state.scopes.len();
        state.local_names.retain(|n| n.depth < depth);
    }

    /// Declares a struct, typedef or enum name: in the current function, or
    /// globally.
    pub fn declare_type_name(&mut self, name: String, ty: Type) {
        if self.in_function() {
            self.declare_local(name, LocalKind::Type(ty));
        } else {
            self.types.insert(name, ty);
        }
    }

    /// Declares an enum in the scope `outer`: its name as its underlying type, and
    /// each enumerator as an integer constant. A missing value is the one before
    /// plus 1, or 0 for the first, as in C++.
    pub fn declare_enum(&mut self, e: &ast::EnumDef, outer: &str) {
        let scalar = match &e.base {
            None => Scalar::Int,
            Some(t) => match self.resolve_type(t) {
                Ok(Type::Scalar(s @ (Scalar::Int | Scalar::Uint))) => s,
                Ok(_) => {
                    self.error(t.span, "the type of an enum must be `int` or `uint`");
                    Scalar::Int
                }
                Err(_) => Scalar::Int,
            },
        };
        let ty = Type::Scalar(scalar);
        let enum_name = e.name.as_ref().map(|n| qualify(outer, &n.name));
        if let Some(name) = &enum_name {
            self.declare_type_name(name.clone(), ty.clone());
        }
        let range = match scalar {
            Scalar::Uint => 0..=i64::from(u32::MAX),
            _ => i64::from(i32::MIN)..=i64::from(i32::MAX),
        };
        let mut next = 0i64;
        self.open_enum.clear();
        for en in &e.enumerators {
            let value = match &en.value {
                Some(v) => self.const_int(v).unwrap_or(next),
                None => next,
            };
            if !range.contains(&value) {
                self.error(
                    en.span,
                    format!(
                        "the value {value} of `{}` does not fit in `{}`",
                        en.name.name,
                        type_name(&ty)
                    ),
                );
            }
            self.open_enum.push((en.name.name.clone(), value));
            next = value.saturating_add(1);
            let mut keys = Vec::new();
            if !e.scoped {
                keys.push(qualify(outer, &en.name.name));
            }
            if let Some(name) = &enum_name {
                keys.push(qualify(name, &en.name.name));
            }
            for key in keys {
                if self.in_function() {
                    self.declare_local(key, LocalKind::Value(value, scalar));
                } else {
                    self.enumerators.insert(key, (value, scalar));
                }
            }
        }
        self.open_enum.clear();
    }
}
