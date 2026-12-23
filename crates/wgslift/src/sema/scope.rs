//! Scopes: namespaces, enums, and the types and enumerators that a function
//! declares.
//!
//! A declaration in a namespace gets its qualified name, for example `N::M::x`,
//! and a name is looked up from the innermost enclosing scope out, as in C++.
//! The printer gets `N_M_x`, because WGSL names cannot hold `::`.

use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;

use wgslift_syntax::Span;
use wgslift_syntax::ast::{self, Item, Modifier};

use super::{Analyzer, Named, Reported};
use crate::ir::{Expr, ExprKind, Literal};
use crate::types::{EnumType, Scalar, Type};

/// A type or an enumerator that a function declares.
pub(crate) struct LocalName {
    /// The index of the scope that declares it.
    pub depth: usize,
    pub name: String,
    pub kind: LocalKind,
}

pub(crate) enum LocalKind {
    Type(Named),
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
#[derive(Clone)]
pub(crate) struct Flat {
    pub item: Item,
    /// The scope that the item's names are looked up in.
    pub scope: String,
    /// For a method, the struct whose object is its first parameter, `this`.
    pub method_of: Option<String>,
    /// It defines what `scope` declares, as `float S::f() { ... }` does.
    pub outside: bool,
    /// Its place in the source order.
    pub at: usize,
    /// The place of the last declaration that it sees.
    pub sees: usize,
}

impl Flat {
    /// The qualified names that it declares.
    pub fn names(&self) -> Vec<String> {
        let variables = |v: &ast::VarDecl| -> Vec<String> {
            v.declarators.iter().map(|d| d.name.name.clone()).collect()
        };
        match &self.item {
            Item::Struct(s) => vec![s.name.name.clone()],
            Item::Interface(i) => vec![i.name.name.clone()],
            Item::Typedef(t) => t.names.iter().map(|(n, _)| n.name.clone()).collect(),
            Item::Function(f) => vec![f.name.name.clone()],
            Item::Variable(v) => variables(v),
            Item::Buffer(b) => b.members.iter().flat_map(variables).collect(),
            Item::Enum(e) => {
                let name = e.name.as_ref().map(|n| qualify(&self.scope, &n.name));
                let mut names = Vec::from_iter(name.clone());
                for v in &e.enumerators {
                    let scopes = name.iter().chain((!e.scoped).then_some(&self.scope));
                    names.extend(scopes.map(|s| qualify(s, &v.name.name)));
                }
                names
            }
            _ => Vec::new(),
        }
    }
}

/// An entry of the work list of `flatten`.
struct Work {
    item: Item,
    /// The place of the first item of its struct or buffer. For a struct, the items
    /// nested in it are done.
    from: Option<usize>,
}

impl Work {
    fn new(item: Item) -> Work {
        Work { item, from: None }
    }
}

/// The items, the items of the namespaces in them and the types nested in
/// structs, in source order. A struct or a buffer comes after the types in it, and
/// its static fields, methods and functions come after it.
pub(crate) fn flatten(items: Vec<Item>) -> Vec<Flat> {
    let mut out = Vec::new();
    // A stack of its own: namespaces and structs nest as deep as the parser lets them.
    let items: Vec<Work> = items.into_iter().map(Work::new).collect();
    let mut stack = vec![(String::new(), items.into_iter())];
    while let Some((scope, rest)) = stack.last_mut() {
        let Some(work) = rest.next() else {
            stack.pop();
            continue;
        };
        let scope = scope.clone();
        let item = match (work.item, work.from) {
            (Item::Struct(s), Some(from)) => {
                struct_members(s, from, &mut out);
                // A method sees every member of the structs around it.
                let last = out.len() - 1;
                for flat in &mut out[from..] {
                    if let Item::Function(_) = flat.item {
                        flat.sees = last;
                    }
                }
                continue;
            }
            (item, _) => item,
        };
        let item = match item {
            Item::Namespace(ns) => {
                let inner = qualify(&scope, &ns.name.name);
                let items: Vec<Work> = ns.items.into_iter().map(Work::new).collect();
                stack.push((inner, items.into_iter()));
                continue;
            }
            Item::Variable(mut v) => {
                qualify_declarators(&mut v, &scope);
                Item::Variable(v)
            }
            Item::Buffer(mut b) if !b.nested.is_empty() => {
                let nested = std::mem::take(&mut b.nested).into_iter();
                let is_type = |i: &Item| {
                    !matches!(i, Item::Variable(_) | Item::Function(_) | Item::Buffer(_))
                };
                let (types, others): (Vec<Item>, Vec<Item>) = nested.partition(is_type);
                let from = Some(out.len());
                let types = types.into_iter().map(Work::new);
                let others = others.into_iter().map(|item| Work { item, from });
                let items: Vec<Work> = types
                    .chain([Work::new(Item::Buffer(b))])
                    .chain(others)
                    .collect();
                stack.push((scope, items.into_iter()));
                continue;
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
            // The members of a template belong to its instances.
            Item::Struct(mut s) if !s.template.is_empty() || s.specialization.is_some() => {
                s.name.name = qualify(&scope, &s.name.name);
                Item::Struct(s)
            }
            Item::Struct(mut s) => {
                s.name.name = qualify(&scope, &s.name.name);
                let path = s.name.name.clone();
                let nested = std::mem::take(&mut s.nested).into_iter().map(Work::new);
                let this = Work {
                    item: Item::Struct(s),
                    from: Some(out.len()),
                };
                let items: Vec<Work> = nested.chain([this]).collect();
                stack.push((path, items.into_iter()));
                continue;
            }
            Item::Interface(mut i) => {
                i.name.name = qualify(&scope, &i.name.name);
                Item::Interface(i)
            }
            // An enum is qualified when it is declared.
            other => other,
        };
        out.push(Flat {
            item,
            scope,
            method_of: None,
            outside: false,
            at: work.from.unwrap_or(out.len()),
            sees: out.len(),
        });
    }
    out
}

/// The scope and the last part of a name written with its scope: `S` and `f` in
/// `float S::f() { ... }`. `name` is already qualified with `scope`.
pub(crate) fn written_outside<'a>(scope: &str, name: &'a str) -> Option<(&'a str, &'a str)> {
    let start = if scope.is_empty() { 0 } else { scope.len() + 2 };
    name[start..].rsplit_once("::")
}

/// A struct with a qualified name, then its static fields as globals and its
/// methods as functions. The types nested in it, from the place `from` on, see these.
fn struct_members(mut s: ast::StructDef, from: usize, out: &mut Vec<Flat>) {
    let path = s.name.name.clone();
    let methods = std::mem::take(&mut s.methods);
    let (statics, fields) = std::mem::take(&mut s.fields)
        .into_iter()
        .partition(|v| v.modifiers.contains(&Modifier::Static));
    s.fields = fields;
    let flat = |item, method_of, sees| Flat {
        item,
        scope: path.clone(),
        method_of,
        outside: false,
        at: from,
        sees,
    };
    out.push(Flat {
        at: out.len(),
        ..flat(Item::Struct(s), None, out.len())
    });
    for mut v in statics {
        qualify_declarators(&mut v, &path);
        out.push(flat(Item::Variable(v), None, out.len()));
    }
    for mut f in methods {
        f.name.name = qualify(&path, &f.name.name);
        let method_of = (!f.modifiers.contains(&Modifier::Static)).then(|| {
            f.params.insert(0, this_param(&path, f.name.span));
            path.clone()
        });
        out.push(flat(Item::Function(f), method_of, out.len()));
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

fn qualify_declarators(v: &mut ast::VarDecl, scope: &str) {
    for d in &mut v.declarators {
        d.name.name = qualify(scope, &d.name.name);
    }
}

/// Replaces the `::` in the names of structs, globals and functions, and the `<>` in the
/// ones of fields.
pub(crate) fn mangle(module: &mut crate::ir::Module) {
    let structs = module.structs.iter_mut();
    let names = structs
        .flat_map(|s| {
            s.fields
                .iter_mut()
                .map(|f| &mut f.name)
                .chain([&mut s.name])
        })
        .chain(module.globals.iter_mut().map(|g| &mut g.name))
        .chain(module.functions.iter_mut().map(|f| &mut f.name));
    let special = |c: char| !c.is_alphanumeric() && c != '_';
    for name in names {
        if name.contains(special) {
            let parts: Vec<&str> = name.split(special).filter(|p| !p.is_empty()).collect();
            *name = parts.join("_");
        }
    }
}

/// The value of an enumerator.
pub(crate) fn enumerator(value: i64, scalar: Scalar) -> Expr {
    let literal = match scalar.base() {
        Scalar::Bool => Literal::Bool(value != 0),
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
    /// the one in the innermost enclosing scope that `known` accepts and that is
    /// declared before the current place. A struct's scope includes the ones of its
    /// bases.
    pub fn resolve_name(&self, name: &str, known: impl Fn(&str) -> bool) -> Option<String> {
        self.find_name(name, |n| {
            known(n) && self.declared_at.get(n).is_none_or(|&at| self.sees(at))
        })
    }

    /// Reports that `name` is not declared, or only later in the source.
    pub fn unknown(&mut self, span: Span, name: &str, mut message: String) -> Reported {
        let local = self.func.as_ref().is_some_and(|s| s.failed.contains(name));
        if self.errors && (local || self.find_name(name, |n| self.failed.contains(n)).is_some()) {
            return Reported;
        }
        let later = |n: &str| self.declared_at.get(n).is_some_and(|&at| !self.sees(at));
        if self.find_name(name, later).is_some() {
            message += ", which is declared after this place";
        } else if matches!(name, "ResourceDescriptorHeap" | "SamplerDescriptorHeap")
            || name.starts_with("RAY_FLAG_")
        {
            return self.unsupported(span, format!("`{name}` has no equivalent in WGSL"));
        }
        self.error(span, message)
    }

    pub fn find_name(&self, name: &str, known: impl Fn(&str) -> bool) -> Option<String> {
        if let Some(global) = name.strip_prefix("::") {
            return known(global).then(|| global.to_string());
        }
        let mut prefix = self.scope.as_str();
        while !prefix.is_empty() {
            let mut class = Some(prefix);
            // Two structs with one name can make a cycle of names.
            for _ in 0..=super::MAX_BASES {
                let Some(c) = class else { break };
                let candidate = format!("{c}::{name}");
                if known(&candidate) {
                    return Some(candidate);
                }
                class = self
                    .bases
                    .get(c)
                    .map(|&b| self.module.structs[b].name.as_str());
            }
            prefix = prefix.rfind("::").map_or("", |i| &prefix[..i]);
        }
        known(name).then(|| name.to_string())
    }

    /// The current code can use what the declaration at the place `at` declares.
    pub fn sees(&self, at: usize) -> bool {
        at <= self.place
    }

    /// Moves the definitions outside a struct or namespace, `float S::f() { ... }` and
    /// `float S::k = 1;`, into the scope that declares them.
    pub fn place_definitions(&mut self, flats: Vec<Flat>) -> Vec<Flat> {
        let mut out = Vec::new();
        let mut structs = HashSet::new();
        let mut scopes = HashSet::new();
        // The numbers of parameters of the methods with each name.
        let mut methods: HashMap<String, Vec<usize>> = HashMap::new();
        // Whether each static field is `const`, and whether it still has no definition.
        let mut fields: HashMap<String, (bool, bool)> = HashMap::new();
        for mut flat in flats {
            self.scope.clone_from(&flat.scope);
            scopes.insert(flat.scope.clone());
            let item = match flat.item {
                Item::Function(f) if f.template.is_empty() && f.specialization.is_none() => {
                    let Some((outer, name)) = written_outside(&flat.scope, &f.name.name) else {
                        if flat.method_of.is_some() {
                            let counts = methods.entry(f.name.name.clone()).or_default();
                            counts.push(f.params.len());
                        }
                        out.push(Flat {
                            item: Item::Function(f),
                            ..flat
                        });
                        continue;
                    };
                    let Some(path) = self.resolve_name(outer, |n| scopes.contains(n)) else {
                        let message = format!("`{outer}` is not a struct or a namespace");
                        self.error(f.name.span, message);
                        continue;
                    };
                    let name = qualify(&path, name);
                    if f.body.is_none() {
                        let message = format!("`{name}` outside of `{path}` needs a body");
                        self.error(f.name.span, message);
                        continue;
                    }
                    let mut f = f;
                    let count = f.params.len() + 1;
                    let is_method = methods.get(&name).is_some_and(|m| m.contains(&count));
                    if is_method && !f.modifiers.contains(&Modifier::Static) {
                        f.params.insert(0, this_param(&path, f.name.span));
                        flat.method_of = Some(path.clone());
                    }
                    f.name.name = name;
                    (flat.scope, flat.outside) = (path, true);
                    Item::Function(f)
                }
                Item::Variable(mut v) => {
                    let not_static =
                        |m: &Modifier| matches!(m, Modifier::Uniform | Modifier::Groupshared);
                    let is_const = v.modifiers.contains(&Modifier::Const);
                    let all = std::mem::take(&mut v.declarators);
                    let nameless = all.is_empty();
                    for mut d in all {
                        let Some((outer, name)) = written_outside(&flat.scope, &d.name.name) else {
                            if structs.contains(&flat.scope) {
                                let open = d.init.is_none();
                                fields.insert(d.name.name.clone(), (is_const, open));
                            }
                            v.declarators.push(d);
                            continue;
                        };
                        let path = self.resolve_name(outer, |n| structs.contains(n));
                        let path = path.unwrap_or_else(|| outer.to_string());
                        let name = qualify(&path, name);
                        let message = match fields.get_mut(&name) {
                            None => "is not a static field of a struct",
                            Some((constant, _)) if *constant != is_const => {
                                "is `const` in only one of its two declarations"
                            }
                            Some((_, false)) if d.init.is_some() => "has two values",
                            Some(_) if v.modifiers.iter().any(not_static) => {
                                "is a static field, not a uniform or `groupshared`"
                            }
                            Some((_, open)) => {
                                *open = false;
                                d.name.name = name;
                                let one = ast::VarDecl {
                                    declarators: vec![d],
                                    ..v.clone()
                                };
                                out.push(Flat {
                                    item: Item::Variable(one),
                                    scope: path,
                                    method_of: None,
                                    outside: true,
                                    ..flat
                                });
                                continue;
                            }
                        };
                        self.error(d.span, format!("`{name}` {message}"));
                    }
                    if v.declarators.is_empty() && !nameless {
                        continue;
                    }
                    Item::Variable(v)
                }
                Item::Struct(s) => {
                    structs.insert(s.name.name.clone());
                    scopes.insert(s.name.name.clone());
                    Item::Struct(s)
                }
                other => other,
            };
            out.push(Flat { item, ..flat });
        }
        let open = fields.into_iter().filter(|(_, (_, open))| *open);
        self.undefined_fields = open.map(|(name, _)| name).collect();
        out
    }

    /// A type that the current function declares.
    pub fn local_type(&self, name: &str) -> Option<Named> {
        let state = self.func.as_ref()?;
        state.local_names.iter().rev().find_map(|n| match &n.kind {
            LocalKind::Type(named) if n.name == name => Some(named.clone()),
            _ => None,
        })
    }

    /// An enumerator of the enum that is being declared.
    pub fn open_enumerator(&self, name: &str) -> Option<(i64, Scalar)> {
        let (_, value) = self.open_enum.iter().rev().find(|(n, _)| n == name)?;
        let unsigned = *value > i64::from(i32::MAX);
        Some((*value, if unsigned { Scalar::Uint } else { Scalar::Int }))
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

    /// Struct `derived` is `base` or derives from it, directly or not.
    pub fn derives_from(&self, mut derived: usize, base: usize) -> bool {
        // A base comes before the structs derived from it, so the chain ends.
        loop {
            if derived == base {
                return true;
            }
            match self.base_of.get(&derived) {
                Some(&next) => derived = next,
                None => return false,
            }
        }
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
    pub fn declare_type_name(&mut self, name: String, named: Named, span: Span) {
        if self.in_function() {
            self.declare_local(name, LocalKind::Type(named));
        } else if self.types.get(&name).is_some_and(|old| *old != named) {
            self.error(span, format!("the type `{name}` is declared twice"));
        } else {
            self.types.insert(name, named);
        }
    }

    /// Declares an enum in the scope `outer`: its name as its underlying type, and
    /// each enumerator as an integer constant. A missing value is the one before
    /// plus 1, or 0 for the first, as in C++.
    pub fn declare_enum(&mut self, e: &ast::EnumDef, outer: &str) {
        let base = e.base.as_ref().map(|t| match self.resolve_type(t) {
            Ok(Type::Scalar(s)) if matches!(s.base(), Scalar::Int | Scalar::Uint) => s.base(),
            Ok(_) => {
                self.error(t.span, "the type of an enum must be `int` or `uint`");
                Scalar::Int
            }
            Err(_) => Scalar::Int,
        });
        let mut next = 0i64;
        self.open_enum.clear();
        for en in &e.enumerators {
            let value = match &en.value {
                Some(v) => self.const_int(v).unwrap_or(next),
                None => next,
            };
            self.open_enum.push((en.name.name.clone(), value));
            next = value.saturating_add(1);
        }
        let values = std::mem::take(&mut self.open_enum);
        let int = i64::from(i32::MIN)..=i64::from(i32::MAX);
        let uint = 0..=i64::from(u32::MAX);
        let all_in = |range: &RangeInclusive<i64>| values.iter().all(|(_, v)| range.contains(v));
        let unsigned = match base {
            Some(base) => base == Scalar::Uint,
            None => !all_in(&int) && all_in(&uint),
        };
        self.enums += 1;
        let scalar = Scalar::Enum(EnumType {
            id: self.enums,
            unsigned,
            scoped: e.scoped,
            signed_bits: !unsigned && (base.is_some() || e.scoped || !all_in(&uint)),
        });
        let ty = Type::Scalar(scalar);
        let enum_name = e.name.as_ref().map(|n| qualify(outer, &n.name));
        if let Some(name) = &enum_name {
            self.declare_type_name(name.clone(), ty.clone().into(), e.span);
        }
        // A value of the other sign keeps its bits when the type is written.
        let range = match base {
            Some(_) => *int.start()..=*uint.end(),
            None if unsigned => uint,
            None => int,
        };
        let mut names = HashSet::new();
        for (en, (_, value)) in e.enumerators.iter().zip(values) {
            if !names.insert(&en.name.name) {
                let message = format!("the enumerator `{}` is declared twice", en.name.name);
                self.error(en.span, message);
            }
            if !range.contains(&value) {
                self.error(
                    en.span,
                    format!(
                        "the value {value} of `{}` does not fit in `{}`",
                        en.name.name,
                        scalar.base().hlsl()
                    ),
                );
            }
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
    }
}
