//! Scopes: enums, and the types and enumerators that a function declares.

use wgslift_syntax::ast;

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
