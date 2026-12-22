//! Templates of HLSL 2021.
//!
//! An instance is a declaration with a scope of its own, such as `N::S<float, 3>`. The
//! parameters are names in that scope, so the rest of the analysis does not know that
//! there are templates.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use wgslift_syntax::Span;
use wgslift_syntax::ast::{self, ExprKind as K, Item, Modifier, TemplateParam, TypeArg, TypeRef};

use super::expr::type_name;
use super::scope::{self, Flat, qualify, unqualified};
use super::{Analyzer, Named, R, Reported, blocks};
use crate::types::{Resource, Scalar, Type};

/// The most instances that a module can get.
const MAX_INSTANCES: usize = 4096;
/// The most source text that the instances copy, in bytes.
const MAX_COPIED: usize = 1 << 22;
/// The most instances that wait for each other.
const MAX_DEPTH: usize = 16;
/// The longest list of arguments in the name of an instance.
const MAX_NAME: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum TemplateArg {
    Type(Named),
    Value(i64, Scalar),
}

pub(crate) struct Template {
    /// The declaration, without its `template<...>`.
    pub flat: Flat,
    params: Vec<TemplateParam>,
    /// The arguments after the name of a specialization.
    args: Vec<TypeArg>,
    /// Methods of a struct that are defined outside of it.
    methods: Vec<(Vec<TemplateParam>, ast::Function)>,
}

impl Template {
    fn function(&self) -> Option<&ast::Function> {
        match &self.flat.item {
            Item::Function(f) => Some(f),
            _ => None,
        }
    }

    /// It is a function that can take `count` arguments, with the object of a method.
    pub fn takes(&self, count: usize) -> bool {
        self.function().is_some_and(|f| {
            let required = f.params.iter().filter(|p| p.default.is_none()).count();
            (required..=f.params.len()).contains(&count)
        })
    }

    pub fn is_method(&self) -> bool {
        self.flat.method_of.is_some()
    }

    /// Parameter `index` of the function is `out` or `inout`.
    pub fn writes(&self, index: usize) -> bool {
        let param = self.function().and_then(|f| f.params.get(index));
        let written = |m: &Modifier| matches!(m, Modifier::Out | Modifier::Inout);
        param.is_some_and(|p| p.modifiers.iter().any(written))
    }
}

struct Instance {
    /// Its qualified name, which is also its scope.
    path: String,
    function: Option<usize>,
}

#[derive(Default)]
pub(crate) struct Templates {
    all: Vec<Rc<Template>>,
    by_name: HashMap<String, Vec<usize>>,
    specializations: HashMap<String, Vec<Rc<Template>>>,
    instances: Vec<Instance>,
    /// The instance of a template for some arguments.
    by_args: HashMap<(usize, Vec<TemplateArg>), usize>,
    paths: HashSet<String>,
    /// The template and the arguments of each struct that is an instance.
    structs: HashMap<usize, (String, Vec<TemplateArg>)>,
    /// The functions of instances that nothing calls yet.
    unused: BTreeMap<usize, Flat>,
    /// The functions whose body comes next.
    queue: Vec<(usize, Flat)>,
    /// The static fields that wait for the globals.
    statics: Vec<Flat>,
    globals_started: bool,
    directions_known: bool,
    copied: usize,
    depth: usize,
    /// A limit is reached and reported.
    full: bool,
}

impl Templates {
    pub fn contains(&self, name: &str) -> bool {
        self.by_name.contains_key(name)
    }

    /// The templates with the qualified name `name`.
    pub fn named(&self, name: &str) -> &[usize] {
        self.by_name.get(name).map_or(&[], Vec::as_slice)
    }

    pub fn get(&self, index: usize) -> &Rc<Template> {
        &self.all[index]
    }

    /// The function templates.
    pub fn functions(&self) -> Vec<Rc<Template>> {
        let functions = self.all.iter().filter(|t| t.function().is_some());
        functions.cloned().collect()
    }

    /// A function template `name` can write its argument `index`.
    pub fn writes(&self, name: &str, index: usize) -> bool {
        let mut templates = self.named(name).iter().map(|&t| &self.all[t]);
        templates.any(|t| t.writes(index + usize::from(t.is_method())))
    }

    /// A method template with the plain name `name` can write its parameter `index`.
    pub fn method_writes(&self, name: &str, index: usize) -> bool {
        self.all.iter().any(|t| {
            t.is_method()
                && t.writes(index)
                && t.function().map(|f| unqualified(&f.name.name)) == Some(name)
        })
    }

    /// The static fields of the instances so far. The later ones do not wait.
    pub fn take_statics(&mut self) -> Vec<Flat> {
        self.globals_started = true;
        std::mem::take(&mut self.statics)
    }
}

/// `a` and `b` are the same text, as far as two declarations of one function need it.
fn same_type(a: &TypeRef, b: &TypeRef) -> bool {
    let same = |(a, b): (&TypeArg, &TypeArg)| match (a, b) {
        (TypeArg::Type(a), TypeArg::Type(b)) => same_type(a, b),
        (TypeArg::Expr(a), TypeArg::Expr(b)) => match (&a.kind, &b.kind) {
            (K::Ident(a), K::Ident(b)) => a == b,
            (K::Literal(a), K::Literal(b)) => a == b,
            _ => false,
        },
        _ => false,
    };
    a.name.name == b.name.name
        && a.args.len() == b.args.len()
        && a.args.iter().zip(&b.args).all(same)
}

fn same_params(a: &ast::Function, b: &ast::Function) -> bool {
    a.params.len() == b.params.len()
        && a.params
            .iter()
            .zip(&b.params)
            .all(|(a, b)| same_type(&a.ty, &b.ty) && a.array.len() == b.array.len())
}

/// The arguments that calls gave to the parameters so far, and if each comes from a
/// plain number, which is not the same type as a `float` or an `int`.
type Bound = Vec<Option<(TemplateArg, bool)>>;

fn param_index(params: &[TemplateParam], name: &str) -> Option<usize> {
    let named = |p: &TemplateParam| p.name.as_ref().is_some_and(|n| n.name == name);
    params.iter().position(named)
}

/// `ty` names one of `params`.
fn depends(params: &[TemplateParam], ty: &TypeRef) -> bool {
    param_index(params, &ty.name.name).is_some()
        || ty.args.iter().any(|arg| match arg {
            TypeArg::Type(t) | TypeArg::Modified(_, t) => depends(params, t),
            TypeArg::Expr(e) => {
                matches!(&e.kind, K::Ident(name) if param_index(params, name).is_some())
            }
            TypeArg::Array(t, sizes) => {
                depends(params, t)
                    || sizes
                        .iter()
                        .any(|e| matches!(&e.kind, K::Ident(n) if param_index(params, n).is_some()))
            }
            _ => false,
        })
}

fn bind(bound: &mut Bound, index: usize, arg: TemplateArg, literal: bool) -> bool {
    match &bound[index] {
        None => {
            bound[index] = Some((arg, literal));
            true
        }
        Some((TemplateArg::Type(old), old_literal)) => {
            matches!(&arg, TemplateArg::Type(new) if new.ty == old.ty) && *old_literal == literal
        }
        Some((TemplateArg::Value(old, _), _)) => {
            matches!(&arg, TemplateArg::Value(new, _) if new == old)
        }
    }
}

/// Binds the size of an array or the number in a type, if it is a parameter.
fn deduce_value(params: &[TemplateParam], bound: &mut Bound, size: &ast::Expr, n: u32) -> bool {
    match &size.kind {
        K::Ident(name) => param_index(params, name)
            .is_none_or(|i| bind(bound, i, TemplateArg::Value(n.into(), Scalar::Int), false)),
        _ => true,
    }
}

impl Analyzer<'_> {
    /// Takes the templates and their specializations out of `flats`.
    pub fn take_templates(&mut self, flats: Vec<Flat>) -> Vec<Flat> {
        let mut rest = Vec::new();
        for mut flat in flats {
            let (params, args) = match &mut flat.item {
                Item::Struct(s) => (std::mem::take(&mut s.template), s.specialization.take()),
                Item::Function(f) => (std::mem::take(&mut f.template), f.specialization.take()),
                Item::Typedef(t) => (std::mem::take(&mut t.template), None),
                _ => Default::default(),
            };
            if params.is_empty() && args.is_none() {
                rest.push(flat);
                continue;
            }
            let special = args.is_some();
            let template = Template {
                flat,
                params,
                args: args.unwrap_or_default(),
                methods: Vec::new(),
            };
            self.add_template(template, special);
        }
        rest
    }

    fn add_template(&mut self, mut template: Template, special: bool) {
        let name = template.flat.names().swap_remove(0);
        if let Some(f) = template.function()
            && let Some((outer, method)) = scope::written_outside(&template.flat.scope, &name)
        {
            let (outer, method, span) = (outer.to_string(), method.to_string(), f.name.span);
            return self.define_outside(template, special, &outer, &method, span);
        }
        if special {
            let all = self.templates.specializations.entry(name).or_default();
            return all.push(Rc::new(template));
        }
        // A declaration without a body and the definition are one function.
        for &old in self.templates.named(&name).to_vec().iter() {
            let old = Rc::get_mut(&mut self.templates.all[old]).expect("no instance yet");
            let (Item::Function(a), Item::Function(b)) = (&old.flat.item, &template.flat.item)
            else {
                self.error(f_span(&template), format!("`{name}` is declared twice"));
                return;
            };
            if old.params.len() == template.params.len()
                && same_params(a, b)
                && (a.body.is_none() || b.body.is_none())
            {
                if a.body.is_none() && b.body.is_some() {
                    std::mem::swap(old, &mut template);
                    old.take_defaults(template);
                }
                return;
            }
        }
        let index = self.templates.all.len();
        self.templates.all.push(Rc::new(template));
        self.templates.by_name.entry(name).or_default().push(index);
    }

    /// `T S<T>::f() { ... }`: the body of a method that its struct declares.
    fn define_outside(
        &mut self,
        template: Template,
        special: bool,
        outer: &str,
        method: &str,
        span: Span,
    ) {
        let scope = (template.flat.scope.clone(), template.flat.sees);
        let known = |a: &Self| {
            let in_struct = |n: &str| a.templates.contains(&qualify(n, method));
            let path = a.resolve_name(outer, |n| a.templates.contains(n) || in_struct(n))?;
            let of_template = a.templates.contains(&path);
            Some((path, of_template))
        };
        let (path, _) = self.outside(scope, |a| known(a));
        let Some((path, of_template)) = path else {
            self.error(
                span,
                format!("`{outer}` does not declare the template `{method}`"),
            );
            return;
        };
        if special {
            let message = "specializations of single methods are not supported yet";
            self.unsupported_names.insert(path, (span, message.into()));
            return;
        }
        let Template { flat, params, .. } = template;
        let Item::Function(mut f) = flat.item else {
            return;
        };
        if of_template {
            f.name.name = method.to_string();
            let owner = self.templates.named(&path)[0];
            let owner = Rc::get_mut(&mut self.templates.all[owner]).expect("no instance yet");
            owner.methods.push((params, f));
            return;
        }
        for &t in &self.templates.by_name[&qualify(&path, method)] {
            let t = Rc::get_mut(&mut self.templates.all[t]).expect("no instance yet");
            let shift = usize::from(t.is_method());
            if let Item::Function(old) = &mut t.flat.item
                && old.body.is_none()
                && old.params.len() == f.params.len() + shift
            {
                old.body = f.body.take();
                for (old, new) in old.params[shift..].iter_mut().zip(f.params) {
                    old.name = new.name;
                }
                t.params = params;
                return;
            }
        }
        self.error(span, format!("`{path}` does not declare this `{method}`"));
    }

    /// The type that `name<targs>` is.
    pub fn type_instance(&mut self, name: &str, targs: &[TypeArg], span: Span) -> R<Named> {
        let index = self.templates.named(name)[0];
        let template = self.templates.get(index).clone();
        if template.function().is_some() {
            return Err(self.error(span, format!("`{name}` is a function, not a type")));
        }
        let args = match self.explicit_args(&template.params, targs)? {
            Some(args) => self.complete_args(&template, args)?,
            None => None,
        };
        let Some(args) = args else {
            let message = format!("these are not the arguments that `{name}` takes");
            return Err(self.error(span, message));
        };
        let key = (index, args);
        let known = self.templates.by_args.get(&key).copied();
        let args = key.1;
        let path = match known {
            Some(i) => self.templates.instances[i].path.clone(),
            None => {
                let path = self.add_instance(index, name, &args, span)?;
                self.templates.depth += 1;
                self.declare_instance(&template, name, &path, args);
                self.templates.depth -= 1;
                path
            }
        };
        self.supported(&path)?;
        match self.types.get(&path) {
            Some(named) => Ok(named.clone()),
            None if known.is_some() && !self.errors => {
                Err(self.error(span, format!("`{path}` contains itself")))
            }
            None => Err(Reported),
        }
    }

    /// Gives the instance of a template a name that no other instance has.
    fn add_instance(
        &mut self,
        template: usize,
        name: &str,
        args: &[TemplateArg],
        span: Span,
    ) -> R<String> {
        let flat = &self.templates.get(template).flat;
        let length = match &flat.item {
            Item::Function(f) => f.span.end - f.span.start,
            Item::Struct(s) => s.span.end - s.span.start,
            _ => 0,
        };
        self.templates.copied += length as usize;
        let count = self.templates.instances.len();
        let deep = self.templates.depth >= MAX_DEPTH;
        if deep || count >= MAX_INSTANCES || self.templates.copied > MAX_COPIED {
            if std::mem::replace(&mut self.templates.full, true) && self.errors {
                return Err(Reported);
            }
            return Err(self.error(span, format!("`{name}` needs too many other templates")));
        }
        let texts = args.iter().map(|arg| match arg {
            TemplateArg::Type(named) => match named.ty {
                Type::Struct(s) => self.module.structs[s].name.clone(),
                _ => type_name(&named.ty),
            },
            TemplateArg::Value(v, Scalar::Bool) => (*v != 0).to_string(),
            TemplateArg::Value(v, _) => v.to_string(),
        });
        // The scopes in a path are the parts between `::`.
        let mut text = texts.collect::<Vec<_>>().join(", ").replace("::", ".");
        if let Some((end, _)) = text.char_indices().nth(MAX_NAME) {
            text.truncate(end);
        }
        let base = format!("{name}<{text}>");
        let mut path = base.clone();
        for n in 2.. {
            if self.templates.paths.insert(path.clone()) {
                break;
            }
            path = format!("{base}#{n}");
        }
        let key = (template, args.to_vec());
        self.templates.by_args.insert(key, count);
        self.templates.instances.push(Instance {
            path: path.clone(),
            function: None,
        });
        Ok(path)
    }

    /// Makes the parameters names in `scope`.
    fn bind_params(&mut self, scope: &str, params: &[TemplateParam], args: &[TemplateArg]) {
        for (p, arg) in params.iter().zip(args) {
            let Some(name) = &p.name else { continue };
            let name = qualify(scope, &name.name);
            match arg {
                TemplateArg::Type(named) => drop(self.types.insert(name, named.clone())),
                TemplateArg::Value(v, s) => drop(self.enumerators.insert(name, (*v, *s))),
            }
        }
    }

    /// Declares the instance `path` of a struct or an alias.
    fn declare_instance(
        &mut self,
        template: &Template,
        name: &str,
        path: &str,
        args: Vec<TemplateArg>,
    ) {
        let special = self.special_struct(template, name, &args);
        let (source, bound) = match &special {
            Some((special, bound)) => (&**special, bound),
            None => (template, &args),
        };
        self.bind_params(path, &source.params, bound);
        let place = (source.flat.at, source.flat.sees);
        let mut s = match source.flat.item.clone() {
            Item::Struct(s) => s,
            Item::Typedef(mut t) => {
                t.names[0].0.name = path.to_string();
                let flat = Flat {
                    item: Item::Typedef(t),
                    scope: path.to_string(),
                    ..source.flat.clone()
                };
                self.outside((path.to_string(), place.1), |a| a.declare_types(&[flat]));
                return;
            }
            _ => return,
        };
        s.name.name = path.to_string();
        for (params, f) in &source.methods {
            let declared = |m: &&mut ast::Function| {
                m.body.is_none() && m.name.name == f.name.name && m.params.len() == f.params.len()
            };
            let Some(method) = s.methods.iter_mut().find(declared) else {
                let message = format!("`{name}` does not declare this `{}`", f.name.name);
                self.error(f.name.span, message);
                continue;
            };
            method.body.clone_from(&f.body);
            for (old, new) in method.params.iter_mut().zip(&f.params) {
                old.name.clone_from(&new.name);
            }
            self.bind_params(path, params, bound);
        }
        let mut flats = scope::flatten(vec![Item::Struct(s)]);
        for flat in &mut flats {
            (flat.at, flat.sees) = place;
        }
        self.outside((path.to_string(), place.1), |a| {
            let first = a.templates.all.len();
            let flats = a.take_templates(flats);
            a.declare_types(&flats);
            if let Some(named) = a.types.get(path).cloned() {
                if let Type::Struct(s) = named.ty {
                    a.templates.structs.insert(s, (name.to_string(), args));
                }
                a.types.insert(qualify(path, unqualified(name)), named);
            }
            let mut methods = Vec::new();
            for flat in flats {
                match &flat.item {
                    Item::Function(f) => {
                        let index = a.declare_signature(f, &flat);
                        methods.extend(index.map(|i| (i, flat)));
                    }
                    Item::Variable(_) if a.templates.globals_started => a.declare_global(&flat),
                    Item::Variable(_) => a.templates.statics.push(flat),
                    _ => {}
                }
            }
            if a.templates.directions_known {
                let templates = a.templates.all[first..].to_vec();
                let methods = methods.iter().map(|(i, flat)| (Some(*i), flat));
                let templates = templates.iter().map(|t| (None, &t.flat));
                a.method_directions(&methods.chain(templates).collect::<Vec<_>>());
            }
            a.templates.unused.extend(methods);
        });
    }

    /// The specialization of the struct `name` for `args`, with its own arguments.
    fn special_struct(
        &mut self,
        template: &Template,
        name: &str,
        args: &[TemplateArg],
    ) -> Option<(Rc<Template>, Vec<TemplateArg>)> {
        for special in self.templates.specializations.get(name)?.clone() {
            let scope = (special.flat.scope.clone(), special.flat.sees);
            if special.params.is_empty() {
                let (own, _) = self.outside(scope, |a| {
                    let own = a.explicit_args(&template.params, &special.args);
                    own.and_then(|own| own.map_or(Ok(None), |own| a.complete_args(template, own)))
                });
                if own.is_ok_and(|own| own.as_deref() == Some(args)) {
                    return Some((special, Vec::new()));
                }
                continue;
            }
            let mut bound = vec![None; special.params.len()];
            let mut patterns = special.args.iter().zip(args);
            let fits = special.args.len() == args.len()
                && patterns.all(|(p, arg)| self.deduce_arg(&special.params, &mut bound, p, arg));
            let bound: Option<Vec<_>> = bound.into_iter().map(|b| Some(b?.0)).collect();
            if let (true, Some(bound)) = (fits, bound) {
                return Some((special, bound));
            }
        }
        None
    }

    /// The arguments that a name gives to the first parameters. `None` when they do not
    /// fit.
    fn explicit_args(&mut self, params: &[TemplateParam], targs: &[TypeArg]) -> R<Option<Bound>> {
        if targs.len() > params.len() {
            return Ok(None);
        }
        let mut bound = vec![None; params.len()];
        for ((slot, p), targ) in bound.iter_mut().zip(params).zip(targs) {
            let Some(arg) = self.template_arg(p, targ)? else {
                return Ok(None);
            };
            *slot = Some((arg, false));
        }
        Ok(Some(bound))
    }

    fn names_type(&self, name: &str) -> bool {
        let known = |n: &str| self.types.contains_key(n) || self.templates.contains(n);
        Type::from_hlsl_name(name).is_some() || self.resolve_name(name, known).is_some()
    }

    fn template_arg(&mut self, p: &TemplateParam, arg: &TypeArg) -> R<Option<TemplateArg>> {
        if p.ty.is_some() {
            let value = match arg {
                TypeArg::Expr(e) => self.const_int(e)?,
                TypeArg::Type(t) if t.args.is_empty() && !self.names_type(&t.name.name) => self
                    .const_int(&ast::Expr {
                        kind: K::Ident(t.name.name.clone()),
                        span: t.span,
                    })?,
                _ => return Ok(None),
            };
            return Ok(Some(TemplateArg::Value(value, Scalar::Int)));
        }
        let named = match arg {
            TypeArg::Type(t) => self.resolve(t)?,
            TypeArg::Modified(modifiers, t) => {
                let named = self.resolve(t)?;
                Named {
                    column_major: blocks::majority(modifiers).or(named.column_major),
                    ..named
                }
            }
            TypeArg::Array(t, sizes) => {
                let named = self.resolve(t)?;
                let sizes: Vec<_> = sizes.iter().cloned().map(Some).collect();
                Named {
                    ty: self.array_type(named.ty.clone(), &sizes, t.span)?,
                    ..named
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(TemplateArg::Type(named)))
    }

    /// Adds the default arguments, and gives each value the type of its parameter. `None`
    /// when an argument is missing.
    fn complete_args(&mut self, template: &Template, bound: Bound) -> R<Option<Vec<TemplateArg>>> {
        self.templates.depth += 1;
        // A default can name the parameters before it.
        let scope = format!("<arguments {}>", self.templates.depth);
        let scope = qualify(&template.flat.scope, &scope);
        let mut args = Vec::new();
        let mut result = Ok(true);
        for (p, arg) in template.params.iter().zip(bound) {
            let place = (scope.clone(), template.flat.sees);
            let (arg, _) = self.outside(place, |a| {
                let arg = match (arg, &p.default) {
                    (Some((arg, _)), _) => Some(arg),
                    (None, Some(default)) => a.template_arg(p, default)?,
                    (None, None) => None,
                };
                match (arg, &p.ty) {
                    (Some(TemplateArg::Value(v, _)), Some(ty)) => a.typed_value(v, ty).map(Some),
                    (arg, _) => Ok(arg),
                }
            });
            match arg {
                Ok(Some(arg)) => {
                    self.bind_params(&scope, std::slice::from_ref(p), std::slice::from_ref(&arg));
                    args.push(arg);
                }
                other => {
                    result = other.map(|_| false);
                    break;
                }
            }
        }
        for name in template.params.iter().filter_map(|p| p.name.as_ref()) {
            let name = qualify(&scope, &name.name);
            self.types.remove(&name);
            self.enumerators.remove(&name);
        }
        self.templates.depth -= 1;
        result.map(|complete| complete.then_some(args))
    }

    fn typed_value(&mut self, value: i64, ty: &TypeRef) -> R<TemplateArg> {
        let scalar = match self.resolve_type(ty)? {
            Type::Scalar(s) => s,
            _ => Scalar::Float,
        };
        let value = match scalar.base() {
            Scalar::Int => i64::from(value as i32),
            Scalar::Uint => i64::from(value as u32),
            Scalar::Bool => i64::from(value != 0),
            _ => {
                let message = "a template parameter must be a type, an integer or a `bool`";
                return Err(self.error(ty.span, message));
            }
        };
        Ok(TemplateArg::Value(value, scalar))
    }

    /// Finds the arguments that turn the type `pattern`, with the array sizes `dims`, into
    /// `ty`. A part that names no parameter fits every type here.
    fn deduce(
        &self,
        params: &[TemplateParam],
        bound: &mut Bound,
        (pattern, dims): (&TypeRef, &[Option<ast::Expr>]),
        ty: &Type,
        literal: bool,
    ) -> bool {
        if let Some((dim, rest)) = dims.split_first() {
            let Type::Array(element, n) = ty else {
                return false;
            };
            return dim
                .as_ref()
                .is_none_or(|dim| deduce_value(params, bound, dim, *n))
                && self.deduce(params, bound, (pattern, rest), element, false);
        }
        if let Some(i) = param_index(params, &pattern.name.name) {
            return bind(bound, i, TemplateArg::Type(ty.clone().into()), literal);
        }
        if !depends(params, pattern) {
            return true;
        }
        let name = pattern.name.name.as_str();
        let of_type = |ty: Type| TemplateArg::Type(ty.into());
        let number = |n: u8| TemplateArg::Value(n.into(), Scalar::Int);
        let args = match (name, ty) {
            ("vector", Type::Vector(s, n)) => vec![of_type(Type::Scalar(*s)), number(*n)],
            ("matrix", Type::Matrix { scalar, rows, cols }) => {
                vec![of_type(Type::Scalar(*scalar)), number(*rows), number(*cols)]
            }
            (_, Type::Struct(s)) => {
                let Some((template, args)) = self.templates.structs.get(s) else {
                    return false;
                };
                if self.resolve_name(name, |n| n == template).is_none() {
                    return false;
                }
                args.clone()
            }
            (_, Type::Resource(r)) if type_name(ty).split('<').next() == Some(name) => match &**r {
                Resource::Texture(t) => vec![of_type(t.texel.clone())],
                Resource::Buffer { element, .. } => vec![of_type(element.clone())],
                Resource::Sampler { .. } => return false,
            },
            _ => return false,
        };
        pattern.args.len() <= args.len()
            && pattern
                .args
                .iter()
                .zip(&args)
                .all(|(p, arg)| self.deduce_arg(params, bound, p, arg))
    }

    fn deduce_arg(
        &self,
        params: &[TemplateParam],
        bound: &mut Bound,
        pattern: &TypeArg,
        arg: &TemplateArg,
    ) -> bool {
        match (pattern, arg) {
            (TypeArg::Type(t) | TypeArg::Modified(_, t), TemplateArg::Type(named)) => {
                self.deduce(params, bound, (t, &[]), &named.ty, false)
            }
            (TypeArg::Array(t, sizes), TemplateArg::Type(named)) => {
                let sizes: Vec<_> = sizes.iter().cloned().map(Some).collect();
                self.deduce(params, bound, (t, &sizes), &named.ty, false)
            }
            (TypeArg::Type(t), TemplateArg::Value(..)) => {
                param_index(params, &t.name.name).is_none_or(|i| bind(bound, i, arg.clone(), false))
            }
            (TypeArg::Expr(e), TemplateArg::Value(v, _)) => match &e.kind {
                K::Ident(name) => {
                    param_index(params, name).is_none_or(|i| bind(bound, i, arg.clone(), false))
                }
                K::Literal(ast::Literal::Int(text)) => text.parse() == Ok(*v),
                _ => true,
            },
            _ => false,
        }
    }

    /// The arguments of the function template for a call with arguments of these types;
    /// `None` when it cannot take them.
    fn function_args(
        &mut self,
        template: &Template,
        targs: &[TypeArg],
        types: &[(Type, bool)],
    ) -> R<Option<Vec<TemplateArg>>> {
        let Some(mut bound) = self.explicit_args(&template.params, targs)? else {
            return Ok(None);
        };
        let given = bound.clone();
        let params = template.function().map_or(&[][..], |f| &f.params);
        for (p, (ty, literal)) in params.iter().zip(types) {
            // An argument converts to a parameter that needs no deduction.
            let open = |i: usize| given[i].is_none();
            let named = param_index(&template.params, &p.ty.name.name);
            if named.is_some_and(|i| !open(i)) {
                continue;
            }
            let pattern = (&p.ty, p.array.as_slice());
            if !self.deduce(&template.params, &mut bound, pattern, ty, *literal) {
                return Ok(None);
            }
        }
        self.complete_args(template, bound)
    }

    /// The function that the template `index` gives for a call, if it can take the
    /// arguments. A type comes with `true` for a plain number.
    pub fn function_instance(
        &mut self,
        index: usize,
        targs: &[TypeArg],
        types: &[(Type, bool)],
        span: Span,
    ) -> R<Option<usize>> {
        let template = self.templates.get(index).clone();
        let Some(args) = self.function_args(&template, targs, types)? else {
            return Ok(None);
        };
        let key = (index, args);
        let known = self.templates.by_args.get(&key).copied();
        let args = key.1;
        if let Some(i) = known {
            let instance = &self.templates.instances[i];
            let (path, function) = (instance.path.clone(), instance.function);
            self.supported(&path)?;
            return function.map(Some).ok_or(Reported);
        }
        let name = template.flat.names().swap_remove(0);
        let special = self.special_function(&template, &name, &args);
        let source = special.as_ref().unwrap_or(&template);
        let path = self.add_instance(index, &name, &args, span)?;
        let instance = self.templates.instances.len() - 1;
        self.bind_params(&path, &source.params, &args);
        let mut flat = source.flat.clone();
        flat.scope.clone_from(&path);
        let Item::Function(f) = &mut flat.item else {
            return Ok(None);
        };
        f.name.name.clone_from(&path);
        let scope = (path.clone(), flat.sees);
        let (function, _) = self.outside(scope, |a| {
            let Item::Function(f) = &flat.item else {
                return None;
            };
            let function = a.declare_signature(f, &flat)?;
            a.method_directions(&[(Some(function), &flat)]);
            Some(function)
        });
        self.templates.instances[instance].function = function;
        self.supported(&path)?;
        let function = function.ok_or(Reported)?;
        self.templates.unused.insert(function, flat);
        Ok(Some(function))
    }

    /// The specialization of a function template for `args`.
    fn special_function(
        &mut self,
        template: &Template,
        name: &str,
        args: &[TemplateArg],
    ) -> Option<Rc<Template>> {
        let all = self.templates.specializations.get(name)?.clone();
        all.into_iter().find(|special| {
            let scope = (special.flat.scope.clone(), special.flat.sees);
            let (own, _) = self.outside(scope, |a| {
                let mut types = Vec::new();
                for p in special.function().map_or(&[][..], |f| &f.params) {
                    let ty = a.resolve_type(&p.ty)?;
                    types.push((a.array_type(ty, &p.array, p.span)?, false));
                }
                a.function_args(template, &special.args, &types)
            });
            own.is_ok_and(|own| own.as_deref() == Some(args))
        })
    }

    /// The code that is being analyzed is in an instance of a template.
    pub fn in_instance(&self) -> bool {
        self.scope.contains('<')
    }

    /// Notes that the function `index` is called: the body of an instance is analyzed
    /// only then.
    pub fn use_function(&mut self, index: usize) {
        if let Some(flat) = self.templates.unused.remove(&index) {
            self.templates.queue.push((index, flat));
        }
    }

    /// Analyzes the bodies of the instances that something calls.
    pub fn define_instances(&mut self) {
        while let Some((index, flat)) = self.templates.queue.pop() {
            self.define(index, &flat);
        }
    }

    /// Finds the methods that write their object, also in instances and templates.
    pub fn all_directions(&mut self, declared: &[(Option<usize>, &Flat)]) {
        let templates = self.templates.functions();
        let instances = std::mem::take(&mut self.templates.unused);
        let mut all = declared.to_vec();
        all.extend(instances.iter().map(|(i, flat)| (Some(*i), flat)));
        all.extend(templates.iter().map(|t| (None, &t.flat)));
        self.method_directions(&all);
        self.templates.unused = instances;
        self.templates.directions_known = true;
    }

    /// The qualified name of the member in `S<float>::x`.
    pub fn static_member(&mut self, object: &ast::Expr, member: &ast::Ident) -> R<String> {
        let ty = match &object.kind {
            K::Specialize(name, args) => match &name.kind {
                K::Ident(name) => Some(TypeRef {
                    name: ast::Ident {
                        name: name.clone(),
                        span: object.span,
                    },
                    args: args.clone(),
                    span: object.span,
                }),
                _ => None,
            },
            _ => None,
        };
        match ty.map(|ty| self.resolve_type(&ty)).transpose()? {
            Some(Type::Struct(s)) => Ok(qualify(&self.module.structs[s].name, &member.name)),
            _ => Err(self.error(object.span, "expected a struct")),
        }
    }
}

impl Template {
    /// Takes the default arguments of an earlier declaration.
    fn take_defaults(&mut self, earlier: Template) {
        // Names refer to it from its first declaration on.
        self.flat.at = earlier.flat.at;
        for (new, old) in self.params.iter_mut().zip(earlier.params) {
            new.default = new.default.take().or(old.default);
        }
        if let (Item::Function(new), Item::Function(old)) = (&mut self.flat.item, earlier.flat.item)
        {
            for (new, old) in new.params.iter_mut().zip(old.params) {
                new.default = new.default.take().or(old.default);
            }
        }
    }
}

fn f_span(template: &Template) -> Span {
    match &template.flat.item {
        Item::Struct(s) => s.name.span,
        Item::Function(f) => f.name.span,
        Item::Typedef(t) => t.span,
        _ => template.params[0].span,
    }
}
