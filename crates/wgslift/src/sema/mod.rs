//! Semantic analysis: names, types and implicit conversions, from the syntax tree
//! to the typed IR.
//!
//! The passes run in this order: structs and typedefs, function signatures, a scan
//! for the globals that the shader writes, globals, function bodies, and last the
//! removal of everything the entry point does not reach.

mod expr;
mod intrinsics;
mod lowerer;
mod scope;
mod stmt;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use wgslift_syntax::ast::{self, Item, Modifier, TranslationUnit, TypeArg};
use wgslift_syntax::{Diagnostic, Span};

use crate::ir::{self, Expr, ExprKind, ParamDir, Root, Space, Stmt};
use crate::types::{Precision, SamplerDim, Scalar, Type};
use crate::{Dialect, Stage};

/// The most elements a type can hold, counted through arrays and structs.
const MAX_ELEMENTS: u64 = 65536;

/// The most structs in the chain of bases of a struct.
const MAX_BASES: usize = 16;

/// What the analysis needs from the options.
pub(crate) struct Settings<'a> {
    /// The stage of the entry point.
    pub stage: Stage,
    /// The HLSL name of the entry point.
    pub entry_point: &'a str,
    /// The dialect switches.
    pub dialect: &'a Dialect,
}

/// The names that a unit declares at the top level.
pub(crate) fn top_level_names(unit: &TranslationUnit) -> HashSet<&str> {
    let mut names = HashSet::new();
    // The items of an unnamed namespace are top-level names too.
    let mut lists = vec![unit.items.as_slice()];
    while let Some(items) = lists.pop() {
        for item in items {
            match item {
                Item::Variable(v) => {
                    names.extend(v.declarators.iter().map(|d| d.name.name.as_str()))
                }
                Item::Function(f) => {
                    names.insert(f.name.name.as_str());
                }
                Item::Struct(s) => {
                    names.insert(s.name.name.as_str());
                }
                Item::Typedef(t) => names.extend(t.names.iter().map(|(n, _)| n.name.as_str())),
                Item::Buffer(b) => names.extend(
                    b.members
                        .iter()
                        .flat_map(|m| m.declarators.iter().map(|d| d.name.name.as_str())),
                ),
                Item::Enum(e) => {
                    names.extend(e.name.iter().map(|n| n.name.as_str()));
                    if !e.scoped {
                        names.extend(e.enumerators.iter().map(|x| x.name.name.as_str()));
                    }
                }
                Item::Namespace(n) if n.name.is_none() => lists.push(&n.items),
                _ => {}
            }
        }
    }
    names
}

/// Checks `units` (the source first, then predeclared units) and lowers them to
/// the IR. Returns `None` after errors.
pub(crate) fn analyze(
    units: &[TranslationUnit],
    settings: &Settings<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<ir::Module> {
    let mut a = Analyzer {
        dialect: settings.dialect,
        stage: settings.stage,
        diagnostics,
        module: ir::Module::default(),
        types: HashMap::new(),
        globals: HashMap::new(),
        constants: HashMap::new(),
        enumerators: HashMap::new(),
        open_enum: Vec::new(),
        functions: HashMap::new(),
        signatures: Vec::new(),
        effects: Vec::new(),
        func: None,
        errors: false,
        scope: String::new(),
        global_names: HashSet::new(),
        base_of: HashMap::new(),
        bases: HashMap::new(),
        copied_fields: 0,
        this_struct: None,
        methods: HashMap::new(),
        inout_methods: HashSet::new(),
    };
    // Predeclared units come first: the source can use them anywhere, also in the
    // values of its globals.
    let flats = scope::flatten(
        units[1..]
            .iter()
            .chain(&units[..1])
            .flat_map(|u| u.items.iter().cloned())
            .collect(),
    );
    for flat in &flats {
        let decls = match &flat.item {
            Item::Variable(v) => std::slice::from_ref(v),
            Item::Buffer(b) => b.members.as_slice(),
            _ => &[],
        };
        for v in decls {
            let names = v.declarators.iter().map(|d| d.name.name.clone());
            a.global_names.extend(names);
        }
        if let Item::Variable(v) = &flat.item
            && v.modifiers.contains(&Modifier::Const)
            && !v.modifiers.contains(&Modifier::Uniform)
        {
            for d in &v.declarators {
                if let (true, Some(ast::Initializer::Expr(init))) = (d.array.is_empty(), &d.init) {
                    let value = (init.clone(), flat.scope.clone());
                    a.constants.insert(d.name.name.clone(), value);
                }
            }
        }
    }
    for flat in &flats {
        a.enter(flat);
        match &flat.item {
            Item::Struct(s) => a.declare_struct(s),
            Item::Typedef(t) => a.declare_typedef(t),
            Item::Enum(e) => a.declare_enum(e, &flat.scope),
            _ => {}
        }
    }
    let mut declared: Vec<(Option<usize>, &scope::Flat)> = Vec::new();
    for flat in &flats {
        if let Item::Function(f) = &flat.item {
            a.enter(flat);
            let index = a.declare_function(f);
            if let (Some(i), Some(_)) = (index, &flat.method_of) {
                a.signatures[i].method = true;
                let overloads = a
                    .methods
                    .entry(scope::unqualified(&f.name.name).to_string());
                let overloads = overloads.or_default();
                if !overloads.contains(&i) {
                    overloads.push(i);
                }
            }
            match declared
                .iter_mut()
                .find(|(i, _)| index.is_some() && *i == index)
            {
                Some(entry) if f.body.is_some() => entry.1 = flat,
                Some(_) => {}
                None => declared.push((index, flat)),
            }
        }
    }
    a.method_directions(&declared);
    let written = a.written_names(&flats);
    for flat in &flats {
        a.enter(flat);
        match &flat.item {
            Item::Variable(v) => a.declare_globals(v, &written, false),
            Item::Buffer(b) => b
                .members
                .iter()
                .for_each(|m| a.declare_globals(m, &written, true)),
            _ => {}
        }
    }
    for (index, flat) in &declared {
        if let (Some(index), Item::Function(f)) = (index, &flat.item) {
            a.enter(flat);
            a.define_function(*index, f);
        }
    }
    a.scope.clear();
    a.this_struct = None;
    let entry = a.find_entry(settings.entry_point);
    for global in &mut a.module.globals {
        if global.ty == Type::Sampler(SamplerDim::Any) {
            global.ty = Type::Sampler(SamplerDim::D2);
        }
    }
    let entry = entry?;
    a.check_entry_io(entry);
    if let Some(f) = find_recursion(&a.module, entry) {
        let f = &a.module.functions[f];
        let message = format!(
            "`{}` calls itself, directly or through other functions; WGSL has no recursion",
            f.name
        );
        a.error(f.span, message);
    }
    if a.errors {
        return None;
    }
    a.module.entry = entry;
    fold_non_finite(&mut a.module);
    drop_write_only(&mut a.module);
    let mut module = prune(a.module);
    scope::mangle(&mut module);
    Some(module)
}

/// Marks that an error was reported; the caller recovers.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reported;

/// The result of a step that reports its own errors.
pub(crate) type R<T> = Result<T, Reported>;

/// The signature of a user function.
#[derive(Debug, Clone)]
pub(crate) struct Signature {
    pub name: String,
    pub params: Vec<SigParam>,
    pub ret: Type,
    pub has_body: bool,
    /// The scope of the declaration, for the default values.
    pub scope: String,
    /// A method: the first parameter is the object.
    pub method: bool,
}

/// One parameter of a signature.
#[derive(Debug, Clone)]
pub(crate) struct SigParam {
    pub name: Option<String>,
    pub ty: Type,
    pub dir: ParamDir,
    pub semantic: Option<String>,
    pub default: Option<ast::Expr>,
}

/// The state of the function that is being analyzed.
pub(crate) struct FnState {
    pub locals: Vec<ir::Local>,
    /// Name scopes, innermost last.
    pub scopes: Vec<HashMap<String, Root>>,
    /// Statements to insert before the current statement.
    pub pre: Vec<Stmt>,
    pub ret: Type,
    /// The number of loops around the current statement.
    pub loops: usize,
    /// The number of `switch` statements around the current statement, inside the
    /// innermost loop.
    pub switches: usize,
    /// The types and enumerators declared in the open scopes.
    pub local_names: Vec<scope::LocalName>,
}

/// What a scan of a function body finds before the analysis.
#[derive(Default)]
struct Scan {
    /// The qualified names of the globals that the body writes, and `this` when
    /// it writes the object of its method.
    written: HashSet<String>,
    /// The names of the methods that the body can call on its own object.
    this_calls: Vec<String>,
    /// The locals in scope, which hide globals and fields.
    locals: Vec<String>,
}

pub(crate) struct Analyzer<'a> {
    pub dialect: &'a Dialect,
    pub stage: Stage,
    pub diagnostics: &'a mut Vec<Diagnostic>,
    pub module: ir::Module,
    /// Struct and typedef names.
    pub types: HashMap<String, Type>,
    /// Global names, by index into `module.globals`.
    pub globals: HashMap<String, usize>,
    /// The source values of `const` globals, for `const_int` before globals exist,
    /// with the scopes they are declared in.
    pub constants: HashMap<String, (ast::Expr, String)>,
    /// The global enumerators, with their values and types.
    pub enumerators: HashMap<String, (i64, Scalar)>,
    /// The enumerators of the enum that is being declared, by their plain names.
    pub open_enum: Vec<(String, i64)>,
    /// Function names, with the indexes of their overloads.
    pub functions: HashMap<String, Vec<usize>>,
    /// The signatures, by function index.
    pub signatures: Vec<Signature>,
    /// The effects of the functions in `module.functions`.
    pub effects: Vec<expr::Effects>,
    pub func: Option<FnState>,
    pub errors: bool,
    /// The namespaces and struct around the code that is being analyzed, for
    /// example `N::M`.
    pub scope: String,
    /// The qualified names of all global variables.
    pub global_names: HashSet<String>,
    /// The base of each derived struct, by struct indexes.
    pub base_of: HashMap<usize, usize>,
    /// The base of each global derived struct, by its qualified name, for name
    /// lookup in its scope while its fields are declared.
    pub bases: HashMap<String, usize>,
    /// The fields that derived structs copied from their bases, for the limit.
    pub copied_fields: u64,
    /// The struct of the method that is being analyzed.
    pub this_struct: Option<usize>,
    /// Methods by their unqualified names, with the indexes of their overloads.
    pub methods: HashMap<String, Vec<usize>>,
    /// The unqualified names of the methods that write their object.
    pub inout_methods: HashSet<String>,
}

impl Analyzer<'_> {
    pub fn error(&mut self, span: Span, message: impl Into<String>) -> Reported {
        self.errors = true;
        self.diagnostics.push(Diagnostic::error(span, message));
        Reported
    }

    pub fn warning(&mut self, span: Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::warning(span, message));
    }

    // Types.

    pub fn resolve_type(&mut self, t: &ast::TypeRef) -> R<Type> {
        let name = t.name.name.as_str();
        if let Some(ty) = self.local_type(name) {
            return Ok(ty);
        }
        if let Some(key) = self.resolve_name(name, |n| self.types.contains_key(n)) {
            return Ok(self.types[&key].clone());
        }
        match name {
            "vector" | "matrix" => return self.template_type(t),
            _ => {}
        }
        match Type::from_hlsl_name(name) {
            Some((ty, precision)) => {
                if precision == Precision::Lowered {
                    self.warning(t.span, format!("`{name}` is 32-bit in WGSL"));
                }
                Ok(ty)
            }
            None => Err(self.error(t.span, format!("unknown type `{name}`"))),
        }
    }

    /// `vector<T, N>` and `matrix<T, R, C>`.
    fn template_type(&mut self, t: &ast::TypeRef) -> R<Type> {
        let mut scalar = Scalar::Float;
        let mut sizes = Vec::new();
        for (i, arg) in t.args.iter().enumerate() {
            match arg {
                TypeArg::Type(inner) if i == 0 => match self.resolve_type(inner)? {
                    Type::Scalar(s) => scalar = s,
                    _ => return Err(self.error(inner.span, "expected a scalar type")),
                },
                TypeArg::Expr(e) => sizes.push(self.const_int(e)?),
                TypeArg::Type(inner) => return Err(self.error(inner.span, "expected a size")),
                _ => return Err(self.error(t.span, "this template argument is not supported")),
            }
        }
        let dim = |n: i64| (1..=4).contains(&n).then_some(n as u8);
        let ty = match (t.name.name.as_str(), sizes.as_slice()) {
            ("vector", []) => Some(Type::Vector(scalar, 4)),
            ("vector", [n]) => dim(*n).map(|n| Type::vector(scalar, n)),
            ("matrix", []) if scalar == Scalar::Float => Some(Type::Matrix { rows: 4, cols: 4 }),
            ("matrix", [r, c]) if scalar == Scalar::Float => match (dim(*r), dim(*c)) {
                (Some(1), Some(n)) | (Some(n), Some(1)) => Some(Type::vector(scalar, n)),
                (Some(rows), Some(cols)) => Some(Type::Matrix { rows, cols }),
                _ => None,
            },
            _ => None,
        };
        ty.ok_or_else(|| self.error(t.span, "this vector or matrix type is not supported"))
    }

    /// Wraps `ty` in the array sizes of a declarator, innermost last.
    pub fn array_type(&mut self, mut ty: Type, dims: &[Option<ast::Expr>], span: Span) -> R<Type> {
        for dim in dims.iter().rev() {
            let Some(dim) = dim else {
                return Err(self.error(span, "an array needs a size"));
            };
            let n = self.const_int(dim)?;
            if !(1..=65536).contains(&n) {
                return Err(self.error(span, format!("the array size {n} is out of range")));
            }
            ty = Type::Array(Box::new(ty), n as u32);
        }
        if self.elements(&ty) > MAX_ELEMENTS {
            return Err(self.error(span, "this array is too large"));
        }
        Ok(ty)
    }

    /// The number of elements in a value of `ty`, through arrays and structs.
    fn elements(&self, ty: &Type) -> u64 {
        match ty {
            Type::Array(e, n) => u64::from(*n).saturating_mul(self.elements(e)),
            Type::Struct(s) => self.module.structs[*s]
                .fields
                .iter()
                .map(|f| self.elements(&f.ty))
                .fold(0, u64::saturating_add)
                .max(1),
            _ => 1,
        }
    }

    /// Evaluates a constant integer: literals, integer constants and arithmetic.
    pub fn const_int(&mut self, e: &ast::Expr) -> R<i64> {
        let value = match &e.kind {
            ast::ExprKind::Literal(ast::Literal::Int(text)) => {
                let digits = text.trim_end_matches(['u', 'U', 'l', 'L']);
                let parsed = if let Some(hex) = digits
                    .strip_prefix("0x")
                    .or_else(|| digits.strip_prefix("0X"))
                {
                    i64::from_str_radix(hex, 16).ok()
                } else if digits.len() > 1 && digits.starts_with('0') {
                    i64::from_str_radix(&digits[1..], 8).ok()
                } else {
                    digits.parse().ok()
                };
                parsed.ok_or_else(|| self.error(e.span, "a bad integer"))?
            }
            ast::ExprKind::Unary(ast::UnaryOp::Neg, x) => match self.const_int(x)?.checked_neg() {
                Some(n) => n,
                None => return Err(self.error(e.span, "expected a constant integer")),
            },
            ast::ExprKind::Unary(ast::UnaryOp::Plus, x) => self.const_int(x)?,
            ast::ExprKind::Unary(ast::UnaryOp::BitNot, x) => !self.const_int(x)?,
            ast::ExprKind::Unary(ast::UnaryOp::Not, x) => i64::from(self.const_int(x)? == 0),
            ast::ExprKind::Literal(ast::Literal::Bool(b)) => i64::from(*b),
            ast::ExprKind::Ternary(c, a, b) => {
                let c = self.const_int(c)?;
                self.const_int(if c != 0 { a } else { b })?
            }
            ast::ExprKind::Cast(ty, x) => {
                let to = self.resolve_type(ty)?;
                let x = self.const_int(x)?;
                match to {
                    Type::Scalar(Scalar::Bool) => i64::from(x != 0),
                    Type::Scalar(Scalar::Int | Scalar::Uint) => x,
                    _ => return Err(self.error(e.span, "expected a constant integer")),
                }
            }
            ast::ExprKind::Binary(op, a, b) => {
                let (a, b) = (self.const_int(a)?, self.const_int(b)?);
                let value = match op {
                    ast::BinaryOp::Add => Some(a.wrapping_add(b)),
                    ast::BinaryOp::Sub => Some(a.wrapping_sub(b)),
                    ast::BinaryOp::Mul => Some(a.wrapping_mul(b)),
                    ast::BinaryOp::Div => a.checked_div(b),
                    ast::BinaryOp::Rem => a.checked_rem(b),
                    ast::BinaryOp::Shl => Some(a.wrapping_shl(b as u32)),
                    ast::BinaryOp::Shr => Some(a.wrapping_shr(b as u32)),
                    ast::BinaryOp::BitAnd => Some(a & b),
                    ast::BinaryOp::BitOr => Some(a | b),
                    ast::BinaryOp::BitXor => Some(a ^ b),
                    ast::BinaryOp::Lt => Some(i64::from(a < b)),
                    ast::BinaryOp::Gt => Some(i64::from(a > b)),
                    ast::BinaryOp::Le => Some(i64::from(a <= b)),
                    ast::BinaryOp::Ge => Some(i64::from(a >= b)),
                    ast::BinaryOp::Eq => Some(i64::from(a == b)),
                    ast::BinaryOp::Ne => Some(i64::from(a != b)),
                    ast::BinaryOp::And => Some(i64::from(a != 0 && b != 0)),
                    ast::BinaryOp::Or => Some(i64::from(a != 0 || b != 0)),
                    _ => None,
                };
                value.ok_or_else(|| self.error(e.span, "expected a constant integer"))?
            }
            ast::ExprKind::Ident(name) => {
                if let Some(&(_, v)) = self.open_enum.iter().rev().find(|(n, _)| n == name) {
                    return Ok(v);
                }
                if let Some((v, _)) = self.local_enumerator(name) {
                    return Ok(v);
                }
                let key = self.resolve_name(name, |n| {
                    self.enumerators.contains_key(n) || self.constants.contains_key(n)
                });
                let Some(key) = key else {
                    return Err(self.error(e.span, "expected a constant integer"));
                };
                if let Some(&(v, _)) = self.enumerators.get(&key) {
                    return Ok(v);
                }
                // Taken out during its own evaluation, so a cycle is an error. The
                // value sees the names of its own scope, not the ones here.
                let (init, scope) = self.constants.remove(&key).expect("resolved above");
                let outer = std::mem::replace(&mut self.scope, scope);
                let func = self.func.take();
                let open = std::mem::take(&mut self.open_enum);
                let value = self.const_int(&init);
                self.open_enum = open;
                self.func = func;
                let scope = std::mem::replace(&mut self.scope, outer);
                self.constants.insert(key, (init, scope));
                value?
            }
            _ => return Err(self.error(e.span, "expected a constant integer")),
        };
        Ok(value)
    }

    // Declarations.

    fn declare_struct(&mut self, s: &ast::StructDef) {
        let mut fields = Vec::new();
        let mut base_index = None;
        if let Some(base) = &s.base {
            match self.resolve_type(base) {
                Ok(Type::Struct(b))
                    if std::iter::successors(Some(b), |s| self.base_of.get(s).copied()).count()
                        > MAX_BASES =>
                {
                    let message = format!(
                        "`{}` derives through more than {MAX_BASES} structs",
                        s.name.name
                    );
                    self.error(base.span, message);
                }
                Ok(Type::Struct(b)) => {
                    let copied = self.module.structs[b].fields.len() as u64;
                    self.copied_fields += copied;
                    // Copies are counted over all structs: siblings copy one base each.
                    if self.copied_fields > MAX_ELEMENTS {
                        self.error(
                            base.span,
                            "the structs copy too many fields from their bases",
                        );
                    } else {
                        fields.clone_from(&self.module.structs[b].fields);
                        base_index = Some(b);
                        if !self.in_function() {
                            self.bases.insert(s.name.name.clone(), b);
                        }
                    }
                }
                Ok(_) => {
                    self.error(base.span, "a struct can derive only from a struct");
                }
                Err(_) => {}
            }
        }
        let inherited: HashSet<String> = fields.iter().map(|f| f.name.clone()).collect();
        for decl in &s.fields {
            let Ok(base) = self.resolve_type(&decl.ty) else {
                continue;
            };
            for d in &decl.declarators {
                let Ok(ty) = self.array_type(base.clone(), &d.array, d.span) else {
                    continue;
                };
                if matches!(element(&ty), Type::Sampler(_)) {
                    self.error(d.span, "samplers in structs are not supported");
                    continue;
                }
                if inherited.contains(&d.name.name) {
                    let message = format!("the field `{}` is also in the base struct", d.name.name);
                    self.error(d.name.span, message);
                    continue;
                }
                fields.push(ir::Field {
                    name: d.name.name.clone(),
                    ty,
                    semantic: d.bindings.semantic.as_ref().map(|s| s.name.clone()),
                });
            }
        }
        let index = self.module.structs.len();
        self.module.structs.push(ir::StructDef {
            name: s.name.name.clone(),
            fields,
        });
        if self.elements(&Type::Struct(index)) > MAX_ELEMENTS {
            self.error(
                s.name.span,
                format!("the struct `{}` is too large", s.name.name),
            );
            self.module.structs[index].fields.clear();
        } else if let Some(b) = base_index {
            self.base_of.insert(index, b);
        }
        self.declare_type_name(s.name.name.clone(), Type::Struct(index));
    }

    fn declare_typedef(&mut self, t: &ast::Typedef) {
        let Ok(base) = self.resolve_type(&t.ty) else {
            return;
        };
        for (name, dims) in &t.names {
            if let Ok(ty) = self.array_type(base.clone(), dims, name.span) {
                self.declare_type_name(name.name.clone(), ty);
            }
        }
    }

    fn declare_function(&mut self, f: &ast::Function) -> Option<usize> {
        let ret = self.resolve_type(&f.return_type).ok()?;
        let mut params = Vec::new();
        for p in &f.params {
            let base = self.resolve_type(&p.ty).ok()?;
            let ty = self.array_type(base, &p.array, p.span).ok()?;
            let dir = if p.modifiers.contains(&Modifier::Inout)
                || (p.modifiers.contains(&Modifier::In) && p.modifiers.contains(&Modifier::Out))
            {
                ParamDir::InOut
            } else if p.modifiers.contains(&Modifier::Out) {
                ParamDir::Out
            } else {
                ParamDir::In
            };
            if p.modifiers.contains(&Modifier::Uniform) {
                self.error(
                    p.span,
                    "`uniform` parameters are not supported; declare a global",
                );
                return None;
            }
            if matches!(element(&ty), Type::Sampler(_)) {
                self.error(p.span, "sampler parameters are not supported yet");
                return None;
            }
            params.push(SigParam {
                name: p.name.as_ref().map(|n| n.name.clone()),
                ty,
                dir,
                semantic: p.bindings.semantic.as_ref().map(|s| s.name.clone()),
                default: p.default.clone(),
            });
        }
        let name = f.name.name.clone();
        // A prototype and the definition with the same parameters are one function.
        let same = self.functions.get(&name).and_then(|overloads| {
            overloads.iter().copied().find(|&i| {
                let s = &self.signatures[i];
                (!s.has_body || f.body.is_none())
                    && s.ret == ret
                    && s.params.len() == params.len()
                    && s.params
                        .iter()
                        .zip(&params)
                        .all(|(a, b)| a.ty == b.ty && a.dir == b.dir)
            })
        });
        if let Some(index) = same {
            let sig = &mut self.signatures[index];
            if f.body.is_some() {
                for (new, old) in params.iter_mut().zip(&sig.params) {
                    new.default = new.default.take().or_else(|| old.default.clone());
                }
                sig.params = params;
                sig.has_body = true;
            }
            return Some(index);
        }
        let index = self.signatures.len();
        self.signatures.push(Signature {
            name: name.clone(),
            params,
            ret,
            has_body: f.body.is_some(),
            scope: self.scope.clone(),
            method: false,
        });
        self.functions.entry(name).or_default().push(index);
        Some(index)
    }

    /// Sets the scope of `flat`, and the struct of its object for a method.
    fn enter(&mut self, flat: &scope::Flat) {
        self.scope.clone_from(&flat.scope);
        self.this_struct = match flat.method_of.as_ref().and_then(|s| self.types.get(s)) {
            Some(Type::Struct(s)) => Some(*s),
            _ => None,
        };
    }

    /// The scan of one function body, with its parameters as locals. The object
    /// of a method is not a local: its writes count as writes of `this`.
    fn scan_body(&self, f: &ast::Function) -> Scan {
        let mut scan = Scan {
            locals: f
                .params
                .iter()
                .filter_map(|p| p.name.as_ref().map(|n| n.name.clone()))
                .filter(|n| n != "this")
                .collect(),
            ..Scan::default()
        };
        for s in f.body.iter().flat_map(|b| &b.stmts) {
            self.scan_stmt(s, &mut scan);
        }
        scan
    }

    /// Gives each method its object as `inout` when it writes a field or calls a
    /// method that does, and by value otherwise, so that a method that only reads
    /// works on a uniform or a temporary.
    fn method_directions(&mut self, declared: &[(Option<usize>, &scope::Flat)]) {
        let mut scans = Vec::new();
        for (index, flat) in declared {
            if let (Some(index), Some(_), Item::Function(f)) = (index, &flat.method_of, &flat.item)
            {
                self.enter(flat);
                let scan = self.scan_body(f);
                let name = scope::unqualified(&f.name.name).to_string();
                scans.push((*index, name, scan));
            }
        }
        self.this_struct = None;
        // The methods that call a method by its name on their own object.
        let mut callers: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, (_, _, scan)) in scans.iter().enumerate() {
            for name in &scan.this_calls {
                callers.entry(name).or_default().push(i);
            }
        }
        let mut inout: Vec<bool> = scans.iter().map(|s| s.2.written.contains("this")).collect();
        let mut work: Vec<usize> = (0..scans.len()).filter(|&i| inout[i]).collect();
        while let Some(i) = work.pop() {
            for &caller in callers.get(scans[i].1.as_str()).into_iter().flatten() {
                if !std::mem::replace(&mut inout[caller], true) {
                    work.push(caller);
                }
            }
        }
        for ((index, name, _), _) in scans.iter().zip(&inout).filter(|(_, w)| **w) {
            self.signatures[*index].params[0].dir = ParamDir::InOut;
            self.inout_methods.insert(name.clone());
        }
    }

    /// The qualified names of variables that some function writes: assignment
    /// targets, incremented names and `out` arguments.
    fn written_names(&mut self, flats: &[scope::Flat]) -> HashSet<String> {
        let mut written = HashSet::new();
        for flat in flats {
            if let Item::Function(f) = &flat.item {
                self.enter(flat);
                written.extend(self.scan_body(f).written);
            }
        }
        self.this_struct = None;
        written
    }

    fn scan_stmt(&self, s: &ast::Stmt, out: &mut Scan) {
        use ast::StmtKind as K;
        let outer = out.locals.len();
        match &s.kind {
            K::Var(v) | K::Struct { vars: Some(v), .. } => {
                for d in &v.declarators {
                    if let Some(ast::Initializer::Expr(e)) = &d.init {
                        self.scan_expr(e, out);
                    }
                    out.locals.push(d.name.name.clone());
                }
                return;
            }
            K::Expr(e) | K::Return(Some(e)) => self.scan_expr(e, out),
            K::Block(b) => b.stmts.iter().for_each(|s| self.scan_stmt(s, out)),
            K::If {
                cond,
                then,
                otherwise,
            } => {
                self.scan_expr(cond, out);
                self.scan_stmt(then, out);
                if let Some(o) = otherwise {
                    self.scan_stmt(o, out);
                }
            }
            K::For {
                init,
                cond,
                step,
                body,
            } => {
                if let Some(i) = init {
                    self.scan_stmt(i, out);
                }
                cond.iter().chain(step).for_each(|e| self.scan_expr(e, out));
                self.scan_stmt(body, out);
            }
            K::While { cond, body } | K::DoWhile { body, cond } => {
                self.scan_expr(cond, out);
                self.scan_stmt(body, out);
            }
            K::Switch { value, cases } => {
                self.scan_expr(value, out);
                for c in cases {
                    c.stmts.iter().for_each(|s| self.scan_stmt(s, out));
                }
            }
            _ => {}
        }
        // Names declared inside a statement end with it.
        out.locals.truncate(outer);
    }

    fn scan_expr(&self, e: &ast::Expr, out: &mut Scan) {
        use ast::ExprKind as K;
        match &e.kind {
            K::Assign(_, target, value) => {
                self.mark_written(target, out);
                self.scan_expr(target, out);
                self.scan_expr(value, out);
            }
            K::Unary(
                ast::UnaryOp::PreInc
                | ast::UnaryOp::PreDec
                | ast::UnaryOp::PostInc
                | ast::UnaryOp::PostDec,
                x,
            ) => {
                self.mark_written(x, out);
                self.scan_expr(x, out);
            }
            K::Call(callee, args) => {
                match &callee.kind {
                    K::Ident(name) => {
                        for (i, arg) in args.iter().enumerate() {
                            if self.may_write_arg(name, args.len(), i) {
                                self.mark_written(arg, out);
                            }
                        }
                        // In a method, a plain call can call a method of the object.
                        if self.this_struct.is_some() {
                            out.this_calls.push(scope::unqualified(name).to_string());
                        }
                    }
                    K::Member(object, method) => {
                        let overloads = self.methods.get(&method.name).into_iter().flatten();
                        for (i, arg) in args.iter().enumerate() {
                            if overloads.clone().any(|&f| self.writes_param(f, i + 1)) {
                                self.mark_written(arg, out);
                            }
                        }
                        if self.inout_methods.contains(&method.name) {
                            self.mark_written(object, out);
                        }
                        let key = root_name(object).and_then(|n| self.written_key(n, &out.locals));
                        if key.as_deref() == Some("this") {
                            out.this_calls.push(method.name.clone());
                        }
                    }
                    _ => {}
                }
                self.scan_expr(callee, out);
                args.iter().for_each(|a| self.scan_expr(a, out));
            }
            K::Unary(_, x) | K::Cast(_, x) | K::Member(x, _) => self.scan_expr(x, out),
            K::Binary(_, a, b) | K::Index(a, b) => {
                self.scan_expr(a, out);
                self.scan_expr(b, out);
            }
            K::Ternary(c, a, b) => {
                for x in [c, a, b] {
                    self.scan_expr(x, out);
                }
            }
            K::Comma(list) | K::Construct(_, list) => {
                list.iter().for_each(|x| self.scan_expr(x, out))
            }
            K::Literal(_) | K::Ident(_) => {}
            _ => {}
        }
    }

    /// Records a write of the variable at the root of `e`.
    fn mark_written(&self, e: &ast::Expr, out: &mut Scan) {
        if let Some(key) = root_name(e).and_then(|n| self.written_key(n, &out.locals)) {
            out.written.insert(key);
        }
    }

    /// What a write of the name `name` writes: nothing that counts for a local,
    /// `this` for the object of a method or one of its fields, and else the
    /// global with the qualified name.
    fn written_key(&self, name: &str, locals: &[String]) -> Option<String> {
        if locals.iter().any(|l| l == name) {
            return None;
        }
        let field = self
            .this_struct
            .is_some_and(|s| self.module.structs[s].fields.iter().any(|f| f.name == name));
        if name == "this" || field {
            return Some("this".to_string());
        }
        let key = self.resolve_name(name, |n| self.global_names.contains(n));
        Some(key.unwrap_or_else(|| name.to_string()))
    }

    /// Argument `index` of a call of `name` with `count` arguments can be written.
    fn may_write_arg(&self, name: &str, count: usize, index: usize) -> bool {
        if let Some(outs) = intrinsic_out_args(name, count) {
            return outs.contains(&index);
        }
        let key = self.resolve_name(name, |n| self.functions.contains_key(n));
        key.and_then(|k| self.functions.get(&k))
            .is_some_and(|overloads| {
                overloads.iter().any(|&f| {
                    let shift = usize::from(self.signatures[f].method);
                    self.writes_param(f, index + shift)
                })
            })
    }

    /// Parameter `index` of function `f` is `out` or `inout`.
    fn writes_param(&self, f: usize, index: usize) -> bool {
        self.signatures[f]
            .params
            .get(index)
            .is_some_and(|p| p.dir != ParamDir::In)
    }

    fn declare_globals(&mut self, v: &ast::VarDecl, written: &HashSet<String>, in_buffer: bool) {
        let Ok(base) = self.resolve_type(&v.ty) else {
            return;
        };
        let is_static = v.modifiers.contains(&Modifier::Static);
        let is_const = v.modifiers.contains(&Modifier::Const);
        if v.modifiers.contains(&Modifier::Groupshared) {
            self.error(
                v.span,
                "`groupshared` needs a compute shader, which is not supported yet",
            );
            return;
        }
        let is_uniform = in_buffer || v.modifiers.contains(&Modifier::Uniform);
        for d in &v.declarators {
            let Ok(ty) = self.array_type(base.clone(), &d.array, d.span) else {
                continue;
            };
            let name = d.name.name.clone();
            let is_written = written.contains(&name);
            if matches!(ty, Type::Array(..)) && matches!(element(&ty), Type::Sampler(_)) {
                self.error(d.span, "arrays of samplers are not supported yet");
                continue;
            }
            let space = if matches!(ty, Type::Sampler(_)) {
                Space::Resource
            } else if is_uniform {
                Space::Uniform
            } else if is_const {
                Space::Const
            } else if is_static || d.init.is_some() || (self.dialect.writable_globals && is_written)
            {
                Space::Private
            } else {
                Space::Uniform
            };
            let mut global = ir::Global {
                name: name.clone(),
                ty: ty.clone(),
                space,
                init: None,
                entry_init: None,
                span: d.span,
                column_major: space == Space::Uniform
                    && v.modifiers.contains(&Modifier::ColumnMajor)
                    && matches!(element(&ty), Type::Matrix { .. }),
                register: pixel_register(&d.bindings),
            };
            match (&d.init, space) {
                (Some(ast::Initializer::SamplerState(..)), Space::Resource) | (None, _) => {}
                (Some(_), Space::Resource) => {
                    self.error(d.span, "a sampler cannot have a value");
                }
                (Some(_), Space::Uniform) => {
                    self.warning(
                        d.span,
                        "the value of a uniform is ignored; the host sets it",
                    );
                }
                (Some(init), _) => {
                    let Ok(value) = self.initializer(init, &ty, d.span) else {
                        continue;
                    };
                    if is_const_expr(&value, &self.module.globals) {
                        global.init = Some(value);
                    } else if space == Space::Const {
                        global.space = Space::Private;
                        global.entry_init = Some(value);
                    } else {
                        global.entry_init = Some(value);
                    }
                }
            }
            if global.space == Space::Const && global.init.is_none() {
                global.space = Space::Private;
            }
            if is_written && global.space == Space::Uniform && self.dialect.writable_globals {
                // Direct3D 9 lets a shader write a uniform: it writes its own copy.
                let uniform = self.module.globals.len();
                let ty = global.ty.clone();
                self.module.globals.push(global);
                let index = self.module.globals.len();
                self.module.globals.push(ir::Global {
                    name: name.clone(),
                    ty: ty.clone(),
                    space: Space::Private,
                    init: None,
                    entry_init: Some(Expr {
                        kind: ExprKind::Var(Root::Global(uniform)),
                        ty,
                    }),
                    span: d.span,
                    column_major: false,
                    register: None,
                });
                self.globals.insert(name, index);
                continue;
            }
            if is_written && matches!(global.space, Space::Uniform | Space::Const) {
                self.error(
                    d.span,
                    format!("`{name}` is written, but it is a uniform or a constant"),
                );
            }
            let index = self.module.globals.len();
            self.module.globals.push(global);
            self.globals.insert(name, index);
        }
    }

    // Functions.

    fn define_function(&mut self, index: usize, f: &ast::Function) {
        let Some(sig) = self.signatures.get(index).cloned() else {
            return;
        };
        let Some(body) = &f.body else {
            self.module.functions.push(placeholder(&sig, f.span));
            self.effects.push(Default::default());
            return;
        };
        let mut state = FnState {
            locals: Vec::new(),
            scopes: vec![HashMap::new()],
            pre: Vec::new(),
            ret: sig.ret.clone(),
            loops: 0,
            switches: 0,
            local_names: Vec::new(),
        };
        let mut params = Vec::new();
        for (i, p) in sig.params.iter().enumerate() {
            let name = p.name.clone().unwrap_or_else(|| format!("_param{i}"));
            let local = state.locals.len();
            state.locals.push(ir::Local {
                name: name.clone(),
                ty: p.ty.clone(),
                written: false,
            });
            state.scopes[0].insert(name, Root::Local(local));
            params.push(ir::Param {
                local,
                dir: p.dir,
                semantic: p.semantic.clone(),
            });
        }
        self.func = Some(state);
        let mut stmts = self.block_stmts(&body.stmts);
        let state = self.func.take().expect("set above");
        if sig.ret != Type::Void && !matches!(stmts.last(), Some(Stmt::Return(_))) {
            stmts.push(Stmt::Return(Some(zero(&sig.ret))));
        }
        let effects = expr::Effects::of_body(&stmts, &self.module, &self.effects);
        self.effects.push(effects);
        self.module.functions.push(ir::Function {
            name: sig.name.clone(),
            params,
            ret: sig.ret.clone(),
            ret_semantic: f.return_bindings.semantic.as_ref().map(|s| s.name.clone()),
            locals: state.locals,
            body: stmts,
            span: f.span,
        });
    }

    /// Each input and output of the entry point needs a semantic that WGSL can
    /// carry, as fxc requires.
    fn check_entry_io(&mut self, entry: usize) {
        let f = &self.module.functions[entry];
        let mut check = IoCheck {
            module: &self.module,
            stage: self.stage,
            problems: Vec::new(),
            warnings: Vec::new(),
            position_output: false,
        };
        for p in &f.params {
            let local = &f.locals[p.local];
            let output = p.dir != ParamDir::In;
            check.value(&local.name, &local.ty, p.semantic.as_deref(), output);
        }
        if f.ret != Type::Void {
            check.value("return value", &f.ret, f.ret_semantic.as_deref(), true);
        }
        if check.stage == Stage::Vertex && !check.position_output {
            check
                .problems
                .push("a vertex shader must write a float4 with the semantic POSITION".to_string());
        }
        let (span, problems, warnings) = (f.span, check.problems, check.warnings);
        for problem in problems {
            self.error(span, problem);
        }
        for warning in warnings {
            self.warning(span, warning);
        }
    }

    fn find_entry(&mut self, name: &str) -> Option<usize> {
        match self.functions.get(name).map(Vec::as_slice) {
            Some([index]) if self.signatures[*index].has_body => Some(*index),
            Some(_) => {
                let span = Span::new(wgslift_syntax::FileId(0), 0, 0);
                self.error(span, format!("the entry point `{name}` is overloaded"));
                None
            }
            None => {
                let span = Span::new(wgslift_syntax::FileId(0), 0, 0);
                self.error(span, format!("there is no entry point `{name}`"));
                None
            }
        }
    }

    // Locals.

    pub fn state(&mut self) -> &mut FnState {
        self.func.as_mut().expect("inside a function")
    }

    pub fn in_function(&self) -> bool {
        self.func.is_some()
    }

    /// Declares a local in the innermost scope and returns its index.
    pub fn new_local(&mut self, name: &str, ty: Type) -> usize {
        let state = self.state();
        let id = state.locals.len();
        state.locals.push(ir::Local {
            name: name.to_string(),
            ty,
            written: false,
        });
        if !name.is_empty() {
            state
                .scopes
                .last_mut()
                .expect("one scope at least")
                .insert(name.to_string(), Root::Local(id));
        }
        id
    }

    /// What `name` names in the scopes of the current function: a local, or the
    /// private global of a `static` local.
    pub fn lookup_scoped(&self, name: &str) -> Option<Root> {
        let state = self.func.as_ref()?;
        state.scopes.iter().rev().find_map(|s| s.get(name).copied())
    }
}

/// The element type of an array, through every dimension.
fn element(ty: &Type) -> &Type {
    match ty {
        Type::Array(e, _) => element(e),
        t => t,
    }
}

/// The name at the root of an assignment target: `a` in `a.b[1].x`.
fn root_name(e: &ast::Expr) -> Option<&str> {
    match &e.kind {
        ast::ExprKind::Ident(name) => Some(name),
        ast::ExprKind::Member(x, _) | ast::ExprKind::Index(x, _) => root_name(x),
        _ => None,
    }
}

/// The arguments of an intrinsic that it writes.
pub(crate) fn intrinsic_out_args(name: &str, count: usize) -> Option<&'static [usize]> {
    match (name, count) {
        ("modf", 2) => Some(&[1]),
        ("frexp", 2) => Some(&[1]),
        ("sincos", 3) => Some(&[1, 2]),
        _ => None,
    }
}

/// The zero value of a type: a WGSL constructor without arguments.
pub(crate) fn zero(ty: &Type) -> Expr {
    Expr {
        kind: ExprKind::Construct(Vec::new()),
        ty: ty.clone(),
    }
}

/// A function declared without a body: it keeps its signature, and a call of it
/// is an error later.
fn placeholder(sig: &Signature, span: Span) -> ir::Function {
    ir::Function {
        name: sig.name.clone(),
        params: Vec::new(),
        ret: sig.ret.clone(),
        ret_semantic: None,
        locals: Vec::new(),
        body: Vec::new(),
        span,
    }
}

/// The expression is a WGSL const-expression: it uses only literals, constants
/// and operations that WGSL can evaluate when it creates the shader.
pub(crate) fn is_const_expr(e: &Expr, globals: &[ir::Global]) -> bool {
    let all = |list: &[Expr]| list.iter().all(|x| is_const_expr(x, globals));
    match &e.kind {
        ExprKind::Literal(_) => true,
        ExprKind::Var(Root::Global(g)) => globals[*g].space == Space::Const,
        ExprKind::Var(Root::Local(_)) | ExprKind::Call(..) | ExprKind::Sample { .. } => false,
        ExprKind::Field(x, _)
        | ExprKind::Swizzle(x, _)
        | ExprKind::Unary(_, x)
        | ExprKind::Convert(x)
        | ExprKind::Splat(x) => is_const_expr(x, globals),
        ExprKind::Index(a, b) | ExprKind::Binary(_, a, b) => {
            is_const_expr(a, globals) && is_const_expr(b, globals)
        }
        ExprKind::Construct(list) => all(list),
        ExprKind::Select {
            cond,
            accept,
            reject,
        } => {
            is_const_expr(cond, globals)
                && is_const_expr(accept, globals)
                && is_const_expr(reject, globals)
        }
        // Derivatives need a running fragment; other math is const in WGSL.
        ExprKind::Builtin(name, args) => {
            !name.starts_with("dpd") && !name.starts_with("fwidth") && all(args)
        }
    }
}

/// Replaces each float const-expression with an infinite or NaN component by
/// literals, which the printer keeps finite: WGSL evaluates const-expressions when
/// it creates the shader and rejects such a value, where fxc folds it.
fn fold_non_finite(module: &mut ir::Module) {
    let mut values = Vec::with_capacity(module.globals.len());
    for global in &mut module.globals {
        for value in global.init.iter_mut().chain(global.entry_init.iter_mut()) {
            visit_expr_mut(value, &|e| fold_here(e, &values));
        }
        let value = match (&global.init, global.space) {
            (Some(init), Space::Const) => const_floats(init, &values),
            _ => None,
        };
        values.push(value);
    }
    for f in &mut module.functions {
        visit_block_mut(&mut f.body, &|e| fold_here(e, &values), &|_| {});
    }
}

fn fold_here(e: &mut Expr, values: &[Option<Vec<f32>>]) {
    if matches!(e.kind, ExprKind::Literal(_)) {
        return;
    }
    let Some(v) = const_floats(e, values).filter(|v| v.iter().any(|c| !c.is_finite())) else {
        return;
    };
    let literal = |f: f32| Expr {
        kind: ExprKind::Literal(ir::Literal::Float(f)),
        ty: Type::FLOAT,
    };
    e.kind = match e.ty {
        Type::Scalar(_) => literal(v[0]).kind,
        _ if v.iter().all(|c| c.to_bits() == v[0].to_bits()) => {
            ExprKind::Splat(Box::new(literal(v[0])))
        }
        _ => ExprKind::Construct(v.into_iter().map(literal).collect()),
    };
}

/// Component `i` of `v`; a single value stands for all components.
fn at<T: Copy>(v: &[T], i: usize) -> Option<T> {
    v.get(if v.len() == 1 { 0 } else { i }).copied()
}

/// The components of a float scalar or vector const-expression, as the shader
/// computes them from the printed literals.
fn const_floats(e: &Expr, values: &[Option<Vec<f32>>]) -> Option<Vec<f32>> {
    let n = match e.ty {
        Type::Scalar(Scalar::Float) => 1,
        Type::Vector(Scalar::Float, n) => usize::from(n),
        _ => return None,
    };
    let arg = |x: &Expr| const_floats(x, values);
    let v = match &e.kind {
        ExprKind::Literal(ir::Literal::Float(f)) if f.is_nan() => vec![0.0],
        ExprKind::Literal(ir::Literal::Float(f)) => vec![f.clamp(f32::MIN, f32::MAX)],
        ExprKind::Splat(x) => vec![*arg(x)?.first()?; n],
        ExprKind::Construct(parts) => parts.iter().map(arg).collect::<Option<Vec<_>>>()?.concat(),
        ExprKind::Swizzle(x, picks) => {
            let x = arg(x)?;
            picks
                .iter()
                .map(|&i| x.get(usize::from(i)).copied())
                .collect::<Option<_>>()?
        }
        ExprKind::Var(Root::Global(g)) => values.get(*g).cloned().flatten()?,
        ExprKind::Unary(ir::UnaryOp::Neg, x) => arg(x)?.iter().map(|c| -c).collect(),
        ExprKind::Binary(op, a, b) => {
            let (a, b) = (arg(a)?, arg(b)?);
            (0..n)
                .map(|i| {
                    let (a, b) = (at(&a, i)?, at(&b, i)?);
                    Some(match op {
                        ir::BinaryOp::Add => a + b,
                        ir::BinaryOp::Sub => a - b,
                        ir::BinaryOp::Mul => a * b,
                        ir::BinaryOp::Div => a / b,
                        ir::BinaryOp::Rem => a % b,
                        _ => return None,
                    })
                })
                .collect::<Option<_>>()?
        }
        ExprKind::Builtin(name, args) => {
            let args = args.iter().map(arg).collect::<Option<Vec<_>>>()?;
            math(name, &args, n)?
        }
        ExprKind::Select {
            cond,
            accept,
            reject,
        } => {
            let (cond, accept, reject) = (const_bools(cond, values)?, arg(accept)?, arg(reject)?);
            (0..n)
                .map(|i| {
                    if at(&cond, i)? {
                        at(&accept, i)
                    } else {
                        at(&reject, i)
                    }
                })
                .collect::<Option<_>>()?
        }
        _ => return None,
    };
    (v.len() == n).then_some(v)
}

/// The components of a constant condition such as the ones of the legacy
/// products: float comparisons, joined by `|` and `&`.
fn const_bools(e: &Expr, values: &[Option<Vec<f32>>]) -> Option<Vec<bool>> {
    let ExprKind::Binary(op, a, b) = &e.kind else {
        return None;
    };
    if let ir::BinaryOp::Or | ir::BinaryOp::And = op {
        let (a, b) = (const_bools(a, values)?, const_bools(b, values)?);
        return (0..a.len().max(b.len()))
            .map(|i| {
                let (a, b) = (at(&a, i)?, at(&b, i)?);
                Some(if *op == ir::BinaryOp::Or {
                    a | b
                } else {
                    a & b
                })
            })
            .collect();
    }
    let (a, b) = (const_floats(a, values)?, const_floats(b, values)?);
    (0..a.len().max(b.len()))
        .map(|i| {
            let (a, b) = (at(&a, i)?, at(&b, i)?);
            Some(match op {
                ir::BinaryOp::Eq => a == b,
                ir::BinaryOp::Ne => a != b,
                ir::BinaryOp::Lt => a < b,
                ir::BinaryOp::Le => a <= b,
                ir::BinaryOp::Gt => a > b,
                ir::BinaryOp::Ge => a >= b,
                _ => return None,
            })
        })
        .collect()
}

/// A WGSL float built-in on `n` result components; NaN stands for an argument
/// out of its domain.
fn math(name: &str, args: &[Vec<f32>], n: usize) -> Option<Vec<f32>> {
    let length = |v: &[f32]| v.iter().map(|c| c * c).sum::<f32>().sqrt();
    match (name, args) {
        ("length", [x]) => return Some(vec![length(x)]),
        ("distance", [a, b]) if a.len() == b.len() => {
            let d: Vec<f32> = a.iter().zip(b).map(|(a, b)| a - b).collect();
            return Some(vec![length(&d)]);
        }
        ("dot", [a, b]) if a.len() == b.len() => {
            return Some(vec![a.iter().zip(b).map(|(a, b)| a * b).sum()]);
        }
        ("normalize", [x]) => {
            let l = length(x);
            return Some(x.iter().map(|c| c / l).collect());
        }
        _ => {}
    }
    (0..n)
        .map(|i| {
            let c = args
                .iter()
                .map(|a| at(a, i))
                .collect::<Option<Vec<f32>>>()?;
            scalar_math(name, &c)
        })
        .collect()
}

/// A component-wise WGSL float built-in on one component.
fn scalar_math(name: &str, args: &[f32]) -> Option<f32> {
    Some(match (name, args) {
        ("abs", [x]) => x.abs(),
        ("exp", [x]) => x.exp(),
        ("exp2", [x]) => x.exp2(),
        ("log", [x]) => x.ln(),
        ("log2", [x]) => x.log2(),
        ("sqrt", [x]) => x.sqrt(),
        ("inverseSqrt", [x]) => x.sqrt().recip(),
        ("pow", [x, y]) if *x < 0.0 || (*x == 0.0 && *y == 0.0) => f32::NAN,
        ("pow", [x, y]) => x.powf(*y),
        ("sin", [x]) => x.sin(),
        ("cos", [x]) => x.cos(),
        ("tan", [x]) => x.tan(),
        ("asin", [x]) => x.asin(),
        ("acos", [x]) => x.acos(),
        ("atan", [x]) => x.atan(),
        ("atan2", [y, x]) => y.atan2(*x),
        ("sinh", [x]) => x.sinh(),
        ("cosh", [x]) => x.cosh(),
        ("tanh", [x]) => x.tanh(),
        ("floor", [x]) => x.floor(),
        ("ceil", [x]) => x.ceil(),
        ("trunc", [x]) => x.trunc(),
        ("fract", [x]) => x - x.floor(),
        ("min", [a, b]) => a.min(*b),
        ("max", [a, b]) => a.max(*b),
        ("saturate", [x]) => x.clamp(0.0, 1.0),
        ("degrees", [x]) => x.to_degrees(),
        ("radians", [x]) => x.to_radians(),
        ("mix", [a, b, t]) => a + (b - a) * t,
        ("step", [edge, x]) => f32::from(u8::from(x >= edge)),
        ("smoothstep", [low, high, x]) => {
            let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        }
        _ => return None,
    })
}

/// Removes the globals and functions that the entry point does not reach, and
/// renumbers the rest.
fn prune(module: ir::Module) -> ir::Module {
    let mut used_functions = vec![false; module.functions.len()];
    let mut used_globals = vec![false; module.globals.len()];
    // A value that calls a function can have effects, so its global stays.
    for (g, global) in module.globals.iter().enumerate() {
        if global.entry_init.as_ref().is_some_and(has_call) {
            used_globals[g] = true;
        }
    }
    let mut stack = vec![module.entry];
    // Globals that are reached through other globals' values are found as well.
    while let Some(f) = stack.pop() {
        if std::mem::replace(&mut used_functions[f], true) {
            continue;
        }
        let function = &module.functions[f];
        record_uses(&function.body, &mut stack, &mut used_globals);
    }
    // Values of used globals can use other globals; repeat until nothing changes.
    loop {
        let mut changed = false;
        for g in 0..module.globals.len() {
            if !used_globals[g] {
                continue;
            }
            let global = &module.globals[g];
            for value in global.init.iter().chain(&global.entry_init) {
                visit_expr(value, &mut |e| match e.kind {
                    ExprKind::Var(Root::Global(other))
                    | ExprKind::Sample { sampler: other, .. }
                        if !used_globals[other] =>
                    {
                        used_globals[other] = true;
                        changed = true;
                    }
                    ExprKind::Call(callee, _) => stack.push(callee),
                    _ => {}
                });
            }
        }
        while let Some(f) = stack.pop() {
            if std::mem::replace(&mut used_functions[f], true) {
                continue;
            }
            changed = true;
            record_uses(&module.functions[f].body, &mut stack, &mut used_globals);
        }
        if !changed {
            break;
        }
    }
    let renumber = |used: &[bool]| {
        let mut next = 0;
        used.iter()
            .map(|&u| {
                let index = next;
                next += usize::from(u);
                u.then_some(index)
            })
            .collect::<Vec<_>>()
    };
    let global_map = renumber(&used_globals);
    let function_map = renumber(&used_functions);
    let remap = |e: &mut Expr| match &mut e.kind {
        ExprKind::Var(Root::Global(g)) => *g = global_map[*g].expect("used"),
        ExprKind::Sample { sampler, .. } => *sampler = global_map[*sampler].expect("used"),
        ExprKind::Call(callee, _) => *callee = function_map[*callee].expect("used"),
        _ => {}
    };
    let ir::Module {
        structs,
        globals,
        functions,
        entry,
    } = module;
    let mut new_globals: Vec<ir::Global> = globals
        .into_iter()
        .zip(&used_globals)
        .filter(|(_, u)| **u)
        .map(|(g, _)| g)
        .collect();
    for g in &mut new_globals {
        for value in g.init.iter_mut().chain(g.entry_init.iter_mut()) {
            visit_expr_mut(value, &remap);
        }
    }
    let mut new_functions: Vec<ir::Function> = functions
        .into_iter()
        .zip(&used_functions)
        .filter(|(_, u)| **u)
        .map(|(f, _)| f)
        .collect();
    for f in &mut new_functions {
        visit_block_mut(&mut f.body, &remap, &|root: &mut Root| {
            if let Root::Global(g) = root {
                *g = global_map[*g].expect("used");
            }
        });
    }
    ir::Module {
        structs,
        globals: new_globals,
        functions: new_functions,
        entry: function_map[entry].expect("the entry is used"),
    }
}

/// Records the functions a body calls and the globals it uses.
fn record_uses(body: &[Stmt], calls: &mut Vec<usize>, used_globals: &mut [bool]) {
    let mut roots = Vec::new();
    visit_block(
        body,
        &mut |e| match &e.kind {
            ExprKind::Call(callee, _) => calls.push(*callee),
            ExprKind::Var(Root::Global(g)) => used_globals[*g] = true,
            ExprKind::Sample { sampler, .. } => used_globals[*sampler] = true,
            _ => {}
        },
        &mut |root| roots.push(root),
    );
    for root in roots {
        if let Root::Global(g) = root {
            used_globals[g] = true;
        }
    }
}
/// Calls `f` on every expression in `e`, outermost first.
pub(crate) fn visit_expr(e: &Expr, f: &mut dyn FnMut(&Expr)) {
    f(e);
    match &e.kind {
        ExprKind::Literal(_) | ExprKind::Var(_) => {}
        ExprKind::Field(x, _)
        | ExprKind::Swizzle(x, _)
        | ExprKind::Unary(_, x)
        | ExprKind::Convert(x)
        | ExprKind::Splat(x) => visit_expr(x, f),
        ExprKind::Index(a, b) | ExprKind::Binary(_, a, b) => {
            visit_expr(a, f);
            visit_expr(b, f);
        }
        ExprKind::Construct(list) | ExprKind::Builtin(_, list) => {
            list.iter().for_each(|x| visit_expr(x, f))
        }
        ExprKind::Select {
            cond,
            accept,
            reject,
        } => {
            visit_expr(cond, f);
            visit_expr(accept, f);
            visit_expr(reject, f);
        }
        ExprKind::Call(_, args) => {
            for a in args {
                if let ir::Arg::Value(x) = a {
                    visit_expr(x, f);
                }
            }
        }
        ExprKind::Sample { coords, kind, .. } => {
            visit_expr(coords, f);
            match kind {
                ir::Sample::Plain => {}
                ir::Sample::Level(x) | ir::Sample::Bias(x) => visit_expr(x, f),
                ir::Sample::Grad(a, b) => {
                    visit_expr(a, f);
                    visit_expr(b, f);
                }
            }
        }
    }
}

fn visit_expr_mut(e: &mut Expr, f: &dyn Fn(&mut Expr)) {
    f(e);
    match &mut e.kind {
        ExprKind::Literal(_) | ExprKind::Var(_) => {}
        ExprKind::Field(x, _)
        | ExprKind::Swizzle(x, _)
        | ExprKind::Unary(_, x)
        | ExprKind::Convert(x)
        | ExprKind::Splat(x) => visit_expr_mut(x, f),
        ExprKind::Index(a, b) | ExprKind::Binary(_, a, b) => {
            visit_expr_mut(a, f);
            visit_expr_mut(b, f);
        }
        ExprKind::Construct(list) | ExprKind::Builtin(_, list) => {
            list.iter_mut().for_each(|x| visit_expr_mut(x, f))
        }
        ExprKind::Select {
            cond,
            accept,
            reject,
        } => {
            visit_expr_mut(cond, f);
            visit_expr_mut(accept, f);
            visit_expr_mut(reject, f);
        }
        ExprKind::Call(_, args) => {
            for a in args {
                if let ir::Arg::Value(x) = a {
                    visit_expr_mut(x, f);
                }
            }
        }
        ExprKind::Sample { coords, kind, .. } => {
            visit_expr_mut(coords, f);
            match kind {
                ir::Sample::Plain => {}
                ir::Sample::Level(x) | ir::Sample::Bias(x) => visit_expr_mut(x, f),
                ir::Sample::Grad(a, b) => {
                    visit_expr_mut(a, f);
                    visit_expr_mut(b, f);
                }
            }
        }
    }
}

/// Calls `f` on every expression and `root` on every assigned root in a block.
fn visit_block(block: &[Stmt], f: &mut dyn FnMut(&Expr), root: &mut dyn FnMut(Root)) {
    for s in block {
        match s {
            Stmt::Local { init, .. } => init.iter().for_each(|e| visit_expr(e, f)),
            Stmt::Assign(place, value) => {
                root(place.root);
                for a in &place.path {
                    if let ir::Access::Index(i) = a {
                        visit_expr(i, f);
                    }
                }
                visit_expr(value, f);
            }
            Stmt::Eval(e) => visit_expr(e, f),
            Stmt::If(c, a, b) => {
                visit_expr(c, f);
                visit_block(a, f, root);
                visit_block(b, f, root);
            }
            Stmt::Loop {
                body,
                continuing,
                break_if,
            } => {
                visit_block(body, f, root);
                visit_block(continuing, f, root);
                break_if.iter().for_each(|e| visit_expr(e, f));
            }
            Stmt::Switch(v, cases) => {
                visit_expr(v, f);
                cases.iter().for_each(|(_, b)| visit_block(b, f, root));
            }
            Stmt::Return(v) => v.iter().for_each(|e| visit_expr(e, f)),
            Stmt::Block(b) => visit_block(b, f, root),
            Stmt::Break | Stmt::Continue | Stmt::Discard => {}
        }
    }
}

fn visit_block_mut(block: &mut [Stmt], f: &dyn Fn(&mut Expr), root: &dyn Fn(&mut Root)) {
    for s in block {
        match s {
            Stmt::Local { init, .. } => init.iter_mut().for_each(|e| visit_expr_mut(e, f)),
            Stmt::Assign(place, value) => {
                root(&mut place.root);
                for a in &mut place.path {
                    if let ir::Access::Index(i) = a {
                        visit_expr_mut(i, f);
                    }
                }
                visit_expr_mut(value, f);
            }
            Stmt::Eval(e) => visit_expr_mut(e, f),
            Stmt::If(c, a, b) => {
                visit_expr_mut(c, f);
                visit_block_mut(a, f, root);
                visit_block_mut(b, f, root);
            }
            Stmt::Loop {
                body,
                continuing,
                break_if,
            } => {
                visit_block_mut(body, f, root);
                visit_block_mut(continuing, f, root);
                break_if.iter_mut().for_each(|e| visit_expr_mut(e, f));
            }
            Stmt::Switch(v, cases) => {
                visit_expr_mut(v, f);
                cases
                    .iter_mut()
                    .for_each(|(_, b)| visit_block_mut(b, f, root));
            }
            Stmt::Return(v) => v.iter_mut().for_each(|e| visit_expr_mut(e, f)),
            Stmt::Block(b) => visit_block_mut(b, f, root),
            Stmt::Break | Stmt::Continue | Stmt::Discard => {}
        }
    }
}

/// The check of the entry point's inputs and outputs.
struct IoCheck<'m> {
    module: &'m ir::Module,
    stage: Stage,
    problems: Vec<String>,
    warnings: Vec<String>,
    /// A vertex shader writes its clip-space position.
    position_output: bool,
}

impl IoCheck<'_> {
    /// Checks one value, its struct fields included.
    fn value(&mut self, name: &str, ty: &Type, semantic: Option<&str>, output: bool) {
        let Some(s) = semantic else {
            if let Type::Struct(index) = ty {
                for f in &self.module.structs[*index].fields {
                    self.value(&f.name, &f.ty, f.semantic.as_deref(), output);
                }
            } else {
                self.problems
                    .push(format!("`{name}` of the entry point has no semantic"));
            }
            return;
        };
        let upper = s.to_ascii_uppercase();
        let base = upper.trim_end_matches(|c: char| c.is_ascii_digit());
        let vertex = self.stage == Stage::Vertex;
        if vertex && output && matches!(base, "POSITION" | "SV_POSITION") {
            if ty.size() == Some(4) {
                self.position_output = true;
            } else {
                self.problems
                    .push(format!("`{name}` with the semantic {s} must be a float4"));
            }
            return;
        }
        if vertex && output && base == "PSIZE" {
            self.warnings.push(format!(
                "`{name}` is dropped: WebGPU draws every point 1 pixel wide"
            ));
            return;
        }
        let supported = if vertex {
            ["SV_POSITION", "SV_VERTEXID", "SV_INSTANCEID", ""]
        } else {
            ["SV_POSITION", "SV_ISFRONTFACE", "SV_DEPTH", "SV_TARGET"]
        };
        if base.starts_with("SV_") && !supported.contains(&base) {
            self.problems
                .push(format!("the semantic {s} of `{name}` is not supported yet"));
        } else if !vertex
            && !output
            && matches!(base, "VFACE" | "SV_ISFRONTFACE")
            && matches!(ty, Type::Vector(..))
        {
            self.problems
                .push(format!("`{name}` with the semantic {s} must be a scalar"));
        } else if output && !matches!(ty, Type::Scalar(_) | Type::Vector(..)) {
            self.problems.push(format!(
                "`{name}` of the entry point must be a scalar or a vector"
            ));
        }
    }
}

/// A function that the entry point or a global's value reaches and that calls
/// itself, directly or through other functions.
fn find_recursion(module: &ir::Module, entry: usize) -> Option<usize> {
    let callees: Vec<Vec<usize>> = module
        .functions
        .iter()
        .map(|f| {
            let mut out = Vec::new();
            visit_block(&f.body, &mut |e| push_call(e, &mut out), &mut |_| {});
            out
        })
        .collect();
    let mut roots = vec![entry];
    for g in &module.globals {
        for value in g.init.iter().chain(&g.entry_init) {
            visit_expr(value, &mut |e| push_call(e, &mut roots));
        }
    }
    // 0: not reached yet, 1: on the current path, 2: done.
    let mut state = vec![0u8; module.functions.len()];
    for root in roots {
        if state[root] != 0 {
            continue;
        }
        state[root] = 1;
        let mut path = vec![(root, 0)];
        while let Some(&(f, next)) = path.last() {
            let Some(&callee) = callees[f].get(next) else {
                state[f] = 2;
                path.pop();
                continue;
            };
            if let Some(top) = path.last_mut() {
                top.1 += 1;
            }
            match state[callee] {
                1 => return Some(callee),
                0 => {
                    state[callee] = 1;
                    path.push((callee, 0));
                }
                _ => {}
            }
        }
    }
    None
}

fn push_call(e: &Expr, out: &mut Vec<usize>) {
    if let ExprKind::Call(callee, _) = e.kind {
        out.push(callee);
    }
}

/// The globals with a value set at entry, ordered so that each one comes after
/// the ones its value reads, also through calls. A cycle keeps the index order.
pub(crate) fn entry_init_order(module: &ir::Module) -> Vec<usize> {
    let late = |g: usize| module.globals[g].entry_init.is_some();
    let direct: Vec<(Vec<usize>, Vec<usize>)> = module
        .functions
        .iter()
        .map(|f| {
            let (mut reads, mut calls) = (Vec::new(), Vec::new());
            let mut roots = Vec::new();
            visit_block(
                &f.body,
                &mut |e| uses(e, &mut reads, &mut calls),
                &mut |root: Root| {
                    if let Root::Global(g) = root {
                        roots.push(g);
                    }
                },
            );
            reads.extend(roots);
            (reads, calls)
        })
        .collect();
    // The globals that a call of each function reads, through its callees too.
    let reads_through = |f: usize| {
        let (mut seen, mut stack, mut reads) =
            (vec![false; direct.len()], vec![f], Vec::<usize>::new());
        while let Some(f) = stack.pop() {
            if std::mem::replace(&mut seen[f], true) {
                continue;
            }
            reads.extend(&direct[f].0);
            stack.extend(&direct[f].1);
        }
        reads
    };
    let deps: Vec<Vec<usize>> = module
        .globals
        .iter()
        .enumerate()
        .map(|(g, global)| {
            let (mut reads, mut calls) = (Vec::new(), Vec::new());
            if let Some(init) = &global.entry_init {
                visit_expr(init, &mut |e| uses(e, &mut reads, &mut calls));
            }
            calls
                .into_iter()
                .for_each(|c| reads.extend(reads_through(c)));
            reads.retain(|&x| x != g && late(x));
            reads
        })
        .collect();
    // 0: not placed yet, 1: on the current path, 2: placed.
    let mut state = vec![0u8; module.globals.len()];
    let mut order = Vec::new();
    for root in (0..module.globals.len()).filter(|&g| late(g)) {
        if state[root] != 0 {
            continue;
        }
        state[root] = 1;
        let mut path = vec![(root, 0)];
        while let Some(&(g, next)) = path.last() {
            let Some(&dep) = deps[g].get(next) else {
                state[g] = 2;
                order.push(g);
                path.pop();
                continue;
            };
            if let Some(top) = path.last_mut() {
                top.1 += 1;
            }
            if state[dep] == 0 {
                state[dep] = 1;
                path.push((dep, 0));
            }
        }
    }
    order
}

fn uses(e: &Expr, reads: &mut Vec<usize>, calls: &mut Vec<usize>) {
    match e.kind {
        ExprKind::Var(Root::Global(g)) => reads.push(g),
        ExprKind::Call(callee, _) => calls.push(callee),
        _ => {}
    }
}

/// The structs that a global, a function or an expression of `module` uses,
/// directly or through the fields of other structs.
pub(crate) fn used_structs(module: &ir::Module) -> Vec<bool> {
    let mut types: Vec<Type> = Vec::new();
    for g in &module.globals {
        types.push(g.ty.clone());
        for value in g.init.iter().chain(&g.entry_init) {
            visit_expr(value, &mut |e| types.push(e.ty.clone()));
        }
    }
    for f in &module.functions {
        types.push(f.ret.clone());
        types.extend(f.locals.iter().map(|l| l.ty.clone()));
        visit_block(&f.body, &mut |e| types.push(e.ty.clone()), &mut |_| {});
    }
    let mut used = vec![false; module.structs.len()];
    while let Some(ty) = types.pop() {
        match ty {
            Type::Array(elem, _) => types.push(*elem),
            Type::Struct(s) if !used[s] => {
                used[s] = true;
                types.extend(module.structs[s].fields.iter().map(|f| f.ty.clone()));
            }
            _ => {}
        }
    }
    used
}

/// The slot of the first `register(...)` without a profile or with a pixel-shader
/// profile.
fn pixel_register(bindings: &ast::Bindings) -> Option<String> {
    bindings
        .registers
        .iter()
        .find(|r| r.profile.as_ref().is_none_or(|p| p.name.starts_with("ps")))
        .map(|r| r.slot.name.clone())
}

/// Removes the stores to private globals that nothing reads, so `prune` drops
/// those globals. A store or a value with a call stays, for the call's effects.
fn drop_write_only(module: &mut ir::Module) {
    let mut read = vec![false; module.globals.len()];
    let mut mark = |e: &Expr| {
        if let ExprKind::Var(Root::Global(g)) = e.kind {
            read[g] = true;
        }
    };
    for g in &module.globals {
        for value in g.init.iter().chain(&g.entry_init) {
            visit_expr(value, &mut mark);
        }
    }
    for f in &module.functions {
        visit_block(&f.body, &mut mark, &mut |_| {});
    }
    let dead: Vec<bool> = module
        .globals
        .iter()
        .zip(&read)
        .map(|(g, read)| {
            !read && g.space == Space::Private && g.entry_init.as_ref().is_none_or(|e| !has_call(e))
        })
        .collect();
    if dead.contains(&true) {
        for f in &mut module.functions {
            drop_stores(&mut f.body, &dead);
        }
    }
}

fn drop_stores(block: &mut ir::Block, dead: &[bool]) {
    block.retain(|s| match s {
        Stmt::Assign(place, value) => {
            !matches!(place.root, Root::Global(g) if dead[g])
                || has_call(value)
                || place
                    .path
                    .iter()
                    .any(|a| matches!(a, ir::Access::Index(i) if has_call(i)))
        }
        _ => true,
    });
    for s in block.iter_mut() {
        match s {
            Stmt::If(_, a, b) => {
                drop_stores(a, dead);
                drop_stores(b, dead);
            }
            Stmt::Loop {
                body, continuing, ..
            } => {
                drop_stores(body, dead);
                drop_stores(continuing, dead);
            }
            Stmt::Switch(_, cases) => cases.iter_mut().for_each(|(_, b)| drop_stores(b, dead)),
            Stmt::Block(b) => drop_stores(b, dead),
            _ => {}
        }
    }
}

fn has_call(e: &Expr) -> bool {
    let mut found = false;
    visit_expr(e, &mut |e| found |= matches!(e.kind, ExprKind::Call(..)));
    found
}
