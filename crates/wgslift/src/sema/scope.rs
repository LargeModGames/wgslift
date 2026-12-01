//! Scopes: namespaces, enums, and the types and enumerators that a function
//! declares.
//!
//! A declaration in a namespace gets its qualified name, for example `N::M::x`,
//! and a name is looked up from the innermost enclosing scope out, as in C++.
//! The printer gets `N_M_x`, because WGSL names cannot hold `::`.

use std::collections::HashMap;

use wgslift_syntax::Span;
use wgslift_syntax::ast::{self, Item, Modifier};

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
    /// For a method, the struct whose object is its first parameter, `this`.
    pub method_of: Option<String>,
}

/// An entry of the work list of `flatten`.
enum Work {
    Item(Item),
    /// A struct whose nested items are done.
    Struct(ast::StructDef),
}

/// The items, the items of the namespaces in them and the types nested in
/// structs, in source order. A struct comes after its nested types, and its
/// static fields and methods come after it.
pub(crate) fn flatten(items: Vec<Item>) -> Vec<Flat> {
    let mut out = Vec::new();
    // A stack of its own: namespaces and structs nest as deep as the parser lets them.
    let items: Vec<Work> = items.into_iter().map(Work::Item).collect();
    let mut stack = vec![(String::new(), items.into_iter())];
    while let Some((scope, rest)) = stack.last_mut() {
        let Some(work) = rest.next() else {
            stack.pop();
            continue;
        };
        let scope = scope.clone();
        let item = match work {
            Work::Struct(s) => {
                struct_members(s, &mut out);
                continue;
            }
            Work::Item(item) => item,
        };
        let item = match item {
            Item::Namespace(ns) => {
                let inner = match &ns.name {
                    Some(n) => qualify(&scope, &n.name),
                    None => scope,
                };
                let items: Vec<Work> = ns.items.into_iter().map(Work::Item).collect();
                stack.push((inner, items.into_iter()));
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
                let nested = std::mem::take(&mut s.nested).into_iter().map(Work::Item);
                let items: Vec<Work> = nested.chain([Work::Struct(s)]).collect();
                stack.push((path, items.into_iter()));
                continue;
            }
            // An enum is qualified when it is declared.
            other => other,
        };
        out.push(Flat {
            item,
            scope,
            method_of: None,
        });
    }
    out
}

/// A struct with a qualified name, then its static fields as globals and its
/// methods as functions.
fn struct_members(mut s: ast::StructDef, out: &mut Vec<Flat>) {
    let path = s.name.name.clone();
    let methods = std::mem::take(&mut s.methods);
    let (statics, fields) = std::mem::take(&mut s.fields)
        .into_iter()
        .partition(|v| v.modifiers.contains(&Modifier::Static));
    s.fields = fields;
    let flat = |item, method_of| Flat {
        item,
        scope: path.clone(),
        method_of,
    };
    out.push(flat(Item::Struct(s), None));
    for mut v in statics {
        qualify_declarators(&mut v, &path);
        out.push(flat(Item::Variable(v), None));
    }
    for mut f in methods {
        f.name.name = qualify(&path, &f.name.name);
        let method_of = (!f.modifiers.contains(&Modifier::Static)).then(|| {
            f.params.insert(0, this_param(&path, f.name.span));
            path.clone()
        });
        out.push(flat(Item::Function(f), method_of));
    }
}

/// The parameter that holds the object of a method of the struct `path`.
fn this_param(path: &str, span: Span) -> ast::Param {
    let ident = |name: &str| ast::Ident {
        name: name.to_string(),
        span,
    };
    ast::Param {
        attributes: Vec::new(),
        modifiers: Vec::new(),
        ty: ast::TypeRef {
            name: ident(path),
            args: Vec::new(),
            span,
        },
        name: Some(ident("this")),
        array: Vec::new(),
        bindings: ast::Bindings::default(),
        default: None,
        span,
    }
}

/// The last part of a qualified name: `m` in `N::S::m`.
pub(crate) fn unqualified(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}

/// Gives each derived struct a copy of each method of its base, unless it has
/// its own method with that name. A copy takes the derived struct as `this` and
/// looks names up in it.
pub(crate) fn inherit_methods(flats: &mut Vec<Flat>, bases: &HashMap<String, String>) {
    let mut methods: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, flat) in flats.iter().enumerate() {
        if let Some(s) = &flat.method_of {
            methods.entry(s.clone()).or_default().push(i);
        }
    }
    let mut i = 0;
    // A base comes before the structs derived from it, so its copies are there.
    while i < flats.len() {
        let derived = match &flats[i].item {
            Item::Struct(s) if bases.contains_key(&s.name.name) => s.name.name.clone(),
            _ => {
                i += 1;
                continue;
            }
        };
        let own: Vec<usize> = methods.get(&derived).cloned().unwrap_or_default();
        let inherited = methods.get(&bases[&derived]).cloned().unwrap_or_default();
        for m in inherited {
            let Item::Function(f) = &flats[m].item else {
                continue;
            };
            let name = unqualified(&f.name.name);
            let hidden = own.iter().any(|&o| match &flats[o].item {
                Item::Function(g) => unqualified(&g.name.name) == name,
                _ => false,
            });
            if hidden {
                continue;
            }
            let mut f = f.clone();
            f.name.name = qualify(&derived, name);
            f.params[0].ty.name.name.clone_from(&derived);
            methods
                .entry(derived.clone())
                .or_default()
                .push(flats.len());
            flats.push(Flat {
                item: Item::Function(f),
                scope: derived.clone(),
                method_of: Some(derived.clone()),
            });
        }
        i += 1;
    }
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
    /// the one in the innermost enclosing scope that `known` accepts. A struct's
    /// scope includes the ones of its bases.
    pub fn resolve_name(&self, name: &str, known: impl Fn(&str) -> bool) -> Option<String> {
        let mut prefix = self.scope.as_str();
        while !prefix.is_empty() {
            let mut class = Some(prefix);
            // Two structs with one name can make a cycle of bases.
            for _ in 0..=self.bases.len() {
                let Some(c) = class else { break };
                let candidate = format!("{c}::{name}");
                if known(&candidate) {
                    return Some(candidate);
                }
                class = self.bases.get(c).map(String::as_str);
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
