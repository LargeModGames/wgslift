//! Semantic analysis: names, types and implicit conversions, from the syntax tree
//! to the typed IR.
//!
//! The passes run in this order: structs and typedefs, function signatures, a scan
//! for the globals that the shader writes, globals, function bodies, and last the
//! removal of everything the entry point does not reach.

mod bitfields;
mod blocks;
mod bounds;
mod expr;
mod flow;
mod fold;
mod intrinsics;
mod lowerer;
mod overwrite;
mod resources;
mod scope;
mod specialize;
mod stmt;
mod tables;
mod templates;
#[cfg(test)]
mod tests;
mod unroll;
mod waves;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use wgslift_syntax::ast::{self, Item, Modifier, TranslationUnit, TypeArg};
use wgslift_syntax::{Diagnostic, Severity, Span};

use crate::interface::without_centroid;
use crate::ir::{self, BlockKind, BlockMember, Expr, ExprKind, ParamDir, Root, Space, Stmt};
use crate::types::{BufferKind, Precision, Resource, SamplerDim, Scalar, Type};
use crate::{Dialect, Stage};

pub(crate) use fold::count as component_count;

/// The most elements a type can hold, counted through arrays and structs.
const MAX_ELEMENTS: u64 = 65536;

/// The most dimensions of an array. WGSL compilers read about 127 nested `array<`.
const MAX_DIMS: usize = 64;

/// The most arrays and structs inside each other in a type. WGSL allows 255.
const MAX_TYPE_DEPTH: usize = 128;

/// The most errors that are reported.
const MAX_ERRORS: usize = 100;
/// The most structs in the chain of bases of a struct.
const MAX_BASES: usize = 16;

/// What the analysis needs from the options.
pub(crate) struct Settings<'a> {
    /// The stage of the entry point.
    pub stage: Stage,
    /// The HLSL name of the entry point.
    pub entry_point: &'a str,
    /// The locations that the host gives to semantics.
    pub locations: &'a [(String, u32)],
    /// The dialect switches.
    pub dialect: &'a Dialect,
    /// The largest number that the host puts in an input.
    pub input_limit: Option<f32>,
}

/// The names that a unit declares at the top level.
pub(crate) fn top_level_names(unit: &TranslationUnit) -> HashSet<&str> {
    let mut names = HashSet::new();
    let mut items: Vec<&Item> = unit.items.iter().collect();
    while let Some(item) = items.pop() {
        match item {
            Item::Variable(v) => names.extend(v.declarators.iter().map(|d| d.name.name.as_str())),
            Item::Function(f) => {
                names.insert(f.name.name.as_str());
            }
            Item::Struct(s) => {
                names.insert(s.name.name.as_str());
            }
            Item::Typedef(t) => names.extend(t.names.iter().map(|(n, _)| n.name.as_str())),
            Item::Buffer(b) => {
                let members = b.members.iter().flat_map(|m| &m.declarators);
                names.extend(members.map(|d| d.name.name.as_str()));
                items.extend(&b.nested);
            }
            Item::Enum(e) => {
                names.extend(e.name.iter().map(|n| n.name.as_str()));
                if !e.scoped {
                    names.extend(e.enumerators.iter().map(|x| x.name.name.as_str()));
                }
            }
            _ => {}
        }
    }
    names
}

/// The parameter types of geometry and tessellation shaders.
const PRIMITIVES: [&str; 5] = [
    "InputPatch",
    "OutputPatch",
    "PointStream",
    "LineStream",
    "TriangleStream",
];

/// Checks `units` (the source first, then predeclared units) and lowers them to
/// the IR. Returns `None` after errors.
pub(crate) fn analyze(
    mut units: Vec<TranslationUnit>,
    settings: &Settings<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<ir::Module> {
    let mut a = Analyzer {
        dialect: settings.dialect,
        stage: settings.stage,
        entry: None,
        stage_problems: Vec::new(),
        doubts: Vec::new(),
        first_message: diagnostics.len(),
        uses: HashSet::new(),
        notes: HashMap::new(),
        function_notes: Vec::new(),
        problem: None,
        globals_problem: None,
        unsupported_names: HashMap::new(),
        diagnostics,
        module: ir::Module::default(),
        types: HashMap::new(),
        globals: HashMap::new(),
        constants: HashMap::new(),
        enumerators: HashMap::new(),
        enums: 0,
        folding: false,
        copied_stmts: 0,
        default_values: 0,
        open_enum: Vec::new(),
        functions: HashMap::new(),
        function_of: HashMap::new(),
        signatures: Vec::new(),
        effects: Vec::new(),
        func: None,
        needs_function: false,
        errors: false,
        scope: String::new(),
        place: 0,
        declared_at: HashMap::new(),
        global_names: HashSet::new(),
        base_of: HashMap::new(),
        bit_fields: HashMap::new(),
        struct_sizes: Vec::new(),
        bases: HashMap::new(),
        copied_fields: 0,
        this_struct: None,
        methods: HashMap::new(),
        inout_methods: HashSet::new(),
        failed: HashSet::new(),
        error_count: 0,
        interfaces: HashSet::new(),
        resource_structs: HashMap::new(),
        undefined_fields: HashSet::new(),
        written: HashSet::new(),
        current: usize::MAX,
        templates: Default::default(),
    };
    // Predeclared units come first: the source can use them anywhere, also in the
    // values of its globals.
    units.rotate_left(1);
    let flats = scope::flatten(units.into_iter().flat_map(|u| u.items).collect());
    let flats = a.place_definitions(flats);
    for flat in &flats {
        for name in flat.names() {
            a.declared_at.entry(name).or_insert(flat.at);
        }
    }
    let flats = a.take_templates(flats);
    a.declare_types(&flats);
    let mut declared: Vec<(Option<usize>, &scope::Flat)> = Vec::new();
    let mut places: HashMap<usize, usize> = HashMap::new();
    for flat in &flats {
        if let Item::Function(f) = &flat.item {
            let index = a.declare_signature(f, flat);
            match index.and_then(|i| places.get(&i)) {
                Some(place) if f.body.is_some() => declared[*place].1 = flat,
                Some(_) => {}
                None => {
                    places.extend(index.map(|i| (i, declared.len())));
                    declared.push((index, flat));
                }
            }
        }
    }
    a.all_directions(&declared);
    a.find_written_names(&flats);
    a.declare_all_globals(&flats);
    a.entry = a.find_entry(settings.entry_point);
    for (index, flat) in &declared {
        if let Some(index) = *index {
            if let Item::Function(f) = &flat.item
                && a.entry == Some(index)
            {
                a.enter(flat);
                a.check_attributes(f);
                if a.stage == Stage::Compute {
                    a.workgroup_size(f);
                }
            }
            a.define(index, flat);
        }
    }
    a.define_instances();
    a.scope.clear();
    a.this_struct = None;
    let entry = a.entry?;
    a.module.entry = entry;
    a.drop_unused_values();
    a.report_stage_problems();
    for doubt in std::mem::take(&mut a.doubts) {
        a.error(doubt.span, doubt.message);
    }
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
    find_constants(&mut a.module);
    if let Err(problem) = flow::follow(&mut a.module, &a.effects) {
        a.report(problem);
        return None;
    }
    erase_types(&mut a.module);
    if let Err(problems) = unroll::unroll(&mut a.module) {
        for (span, message) in problems {
            a.error(span, message);
        }
        return None;
    }
    a.drop_overwritten_values();
    if let Err(problem) = specialize::specialize(&mut a.module) {
        a.report(problem);
        return None;
    }
    fold::fold_module(&mut a.module, settings.dialect.legacy_multiply);
    drop_write_only(&mut a.module);
    let mut module = prune(a.module);
    let undefined = |g: &&ir::Global| a.undefined_fields.contains(&g.name);
    if let Some(g) = module.globals.iter().find(undefined) {
        let message = format!(
            "`{0}` has no definition: write `{0} = ...;` after it",
            g.name
        );
        a.diagnostics.push(Diagnostic::error(g.span, message));
        return None;
    }
    if let Some(limit) = settings.input_limit {
        bounds::drop_zero_rule(&mut module, limit);
    }
    tables::move_tables(&mut module);
    if let Err(problem) = tables::split_tables(&mut module) {
        a.diagnostics.push(problem);
        return None;
    }
    resolve_interface(&mut module, settings, a.diagnostics)?;
    check_stage(&module, settings.stage, a.diagnostics)?;
    find_sampler_dims(&mut module, a.diagnostics)?;
    scope::mangle(&mut module);
    Some(module)
}

/// A type by its name, with what the declaration of the name says about memory.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Named {
    pub ty: Type,
    /// A typedef makes its matrices `column_major`, or `row_major`.
    pub column_major: Option<bool>,
    /// How exact its components are in WGSL.
    pub precision: Precision,
}

impl From<Type> for Named {
    fn from(ty: Type) -> Named {
        Named {
            ty,
            column_major: None,
            precision: Precision::Exact,
        }
    }
}

/// What the warnings of a declaration need: they count when the entry point reaches it.
#[derive(Default)]
struct Notes {
    warnings: Vec<Diagnostic>,
    /// The global names in the declaration that have notes too.
    uses: HashSet<String>,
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
    /// The scope of the declaration and the place that it sees, for the default values.
    pub scope: (String, usize),
    /// The place of the first declaration.
    pub at: usize,
    /// A method: the first parameter is the object.
    pub method: bool,
}

impl Signature {
    /// The parameters without a default value fit `count` arguments.
    pub fn takes(&self, count: usize) -> bool {
        let required = self.params.iter().filter(|p| p.default.is_none()).count();
        (required..=self.params.len()).contains(&count)
    }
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

/// A `const` global in a constant expression.
pub(crate) enum Constant {
    /// Its type, its declarator, and the scope and the place of its declaration.
    Source(Box<(ast::TypeRef, ast::Declarator, (String, usize))>),
    /// Its folded value. `None` when it has none, and while it is computed.
    Value(Option<Expr>),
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
    /// The `const` locals, with their values when these are constant.
    pub consts: HashMap<usize, Option<fold::Value>>,
    /// The locals that name another resource later.
    pub renamed: HashSet<usize>,
    /// It has a `NonUniformResourceIndex`.
    pub non_uniform: bool,
    /// It has a part that wgslift cannot translate, so later errors can follow from it.
    pub unsupported: bool,
    /// The locals whose declaration has an error.
    pub failed: HashSet<String>,
}

impl FnState {
    fn new(ret: Type) -> FnState {
        FnState {
            locals: Vec::new(),
            scopes: vec![HashMap::new()],
            pre: Vec::new(),
            ret,
            loops: 0,
            switches: 0,
            local_names: Vec::new(),
            consts: HashMap::new(),
            renamed: HashSet::new(),
            non_uniform: false,
            unsupported: false,
            failed: HashSet::new(),
        }
    }
}

/// Something that wgslift cannot translate.
type Problem = (Span, String);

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
    /// How many locals in scope have each name.
    counts: HashMap<String, usize>,
}

impl Scan {
    fn declare(&mut self, name: &str) {
        self.locals.push(name.to_string());
        *self.counts.entry(name.to_string()).or_default() += 1;
    }

    /// Drops the locals after the first `len`.
    fn leave(&mut self, len: usize) {
        for name in self.locals.drain(len..) {
            if let Some(count) = self.counts.get_mut(&name) {
                *count -= 1;
            }
        }
    }

    fn is_local(&self, name: &str) -> bool {
        self.counts.get(name).is_some_and(|count| *count > 0)
    }
}

pub(crate) struct Analyzer<'a> {
    pub dialect: &'a Dialect,
    pub stage: Stage,
    /// The index of the entry point.
    entry: Option<usize>,
    /// What the stage does not have, with the function that uses it.
    stage_problems: Vec<(usize, Diagnostic)>,
    /// The problems with constants, such as a division by zero, in code that may never run.
    doubts: Vec<Diagnostic>,
    /// The number of diagnostics before the declaration that is being analyzed.
    first_message: usize,
    /// The [`Notes::uses`] of the declaration that is being analyzed.
    uses: HashSet<String>,
    /// The notes of the global names that have some.
    notes: HashMap<String, Vec<Rc<Notes>>>,
    /// The notes of the functions, by index.
    function_notes: Vec<(usize, Rc<Notes>)>,
    /// The first unsupported part of the declaration that is being analyzed.
    problem: Option<Problem>,
    /// The first unsupported variable of `$Globals`: the offsets after it are not known.
    globals_problem: Option<Problem>,
    /// The global names whose declaration has an unsupported part.
    pub unsupported_names: HashMap<String, Problem>,
    pub diagnostics: &'a mut Vec<Diagnostic>,
    pub module: ir::Module,
    /// Struct and typedef names.
    pub types: HashMap<String, Named>,
    /// Global names, by index into `module.globals`.
    pub globals: HashMap<String, usize>,
    /// The `const` globals, for constant expressions before globals exist.
    pub constants: HashMap<String, Constant>,
    /// A constant expression is being analyzed: names can refer to `constants`.
    pub folding: bool,
    /// The statements that `case`s copied from the ones they fall into, for the limit.
    pub copied_stmts: usize,
    /// The default values that calls used, for the limit.
    pub default_values: usize,
    /// The global enumerators, with their values and types.
    pub enumerators: HashMap<String, (i64, Scalar)>,
    /// The number of enums.
    pub enums: u32,
    /// The enumerators of the enum that is being declared, by their plain names.
    pub open_enum: Vec<(String, i64)>,
    /// Function names, with the indexes of their overloads.
    pub functions: HashMap<String, Vec<usize>>,
    /// The index of the function with each name and parameters.
    function_of: HashMap<(String, Vec<(Type, ParamDir)>), usize>,
    /// The signatures, by function index.
    pub signatures: Vec<Signature>,
    /// The effects of the functions in `module.functions`.
    pub effects: Vec<expr::Effects>,
    pub func: Option<FnState>,
    /// Only a function can compute the value of the current global.
    pub needs_function: bool,
    pub errors: bool,
    /// The namespaces and struct around the code that is being analyzed, for
    /// example `N::M`.
    pub scope: String,
    /// The place of the last declaration that this code sees.
    pub place: usize,
    /// The place of the first declaration of each qualified name.
    pub declared_at: HashMap<String, usize>,
    /// The qualified names of all global variables.
    pub global_names: HashSet<String>,
    /// The base of each derived struct, by struct indexes.
    pub base_of: HashMap<usize, usize>,
    /// The bit fields of each struct that has some.
    pub bit_fields: HashMap<usize, Vec<Rc<bitfields::BitField>>>,
    /// The [`Analyzer::size`] of each struct.
    struct_sizes: Vec<(u64, usize)>,
    /// The base of each global derived struct, by its qualified name, for name
    /// lookup in its scope while its fields are declared.
    pub bases: HashMap<String, usize>,
    /// The fields that derived structs copied from their bases, for the limit.
    pub copied_fields: u64,
    /// The qualified names of the interfaces. A struct gets nothing from them.
    interfaces: HashSet<String>,
    /// The structs with a resource in them, and whether one is writable.
    resource_structs: HashMap<usize, bool>,
    /// The static fields without a value or a definition outside of the struct.
    pub undefined_fields: HashSet<String>,
    /// The struct of the method that is being analyzed.
    pub this_struct: Option<usize>,
    /// Methods by their unqualified names, with the indexes of their overloads.
    pub methods: HashMap<String, Vec<usize>>,
    /// The unqualified names of the methods that write their object.
    pub inout_methods: HashSet<String>,
    /// The qualified names of declarations that can have an error.
    pub failed: HashSet<String>,
    error_count: usize,
    /// The qualified names of the variables that some function writes.
    written: HashSet<String>,
    /// The index of the function that is being analyzed; `usize::MAX` outside of all.
    current: usize,
    pub templates: templates::Templates,
}

impl Analyzer<'_> {
    pub fn error(&mut self, span: Span, message: impl Into<String>) -> Reported {
        self.report(Diagnostic::error(span, message))
    }

    fn report(&mut self, mut problem: Diagnostic) -> Reported {
        let follows = match &self.func {
            Some(f) => f.unsupported,
            None => self.problem.is_some(),
        };
        if !follows {
            self.errors = true;
            self.error_count += 1;
            if self.error_count > MAX_ERRORS {
                return Reported;
            }
            if self.in_instance() {
                problem.message += &format!(", in `{}`", self.scope);
            }
            self.diagnostics.push(problem);
        }
        Reported
    }

    /// Notes that the function or the global declaration around `span` cannot be
    /// translated. It is an error only when the entry point needs it.
    pub fn unsupported(&mut self, span: Span, message: impl Into<String>) -> Reported {
        let problem = (span, message.into());
        match &mut self.func {
            Some(f) if f.unsupported => {}
            Some(f) => {
                f.unsupported = true;
                let problem = Diagnostic::unsupported(problem.0, problem.1);
                self.stage_problems.push((self.current, problem));
            }
            None => {
                self.problem.get_or_insert(problem);
            }
        }
        Reported
    }

    /// Fails when the declaration of the global name `key` has an unsupported part.
    pub fn supported(&mut self, key: &str) -> R<()> {
        if self.notes.contains_key(key) {
            self.uses.insert(key.to_string());
        }
        match self.unsupported_names.get(key).cloned() {
            Some((span, message)) => Err(self.unsupported(span, message)),
            None => Ok(()),
        }
    }

    /// Ends the declaration `flat`: its names are unsupported when a part of it is. A
    /// name that is still unknown after an error does not get a second one.
    fn finish(&mut self, flat: &scope::Flat) {
        if self.errors {
            self.failed.extend(flat.names());
        }
        if let Some(notes) = self.take_notes() {
            let names = flat.names();
            if names.is_empty() {
                self.diagnostics.extend(notes.warnings.iter().cloned());
            }
            for name in names {
                self.notes.entry(name).or_default().push(notes.clone());
            }
        }
        let Some(problem) = self.problem.take() else {
            return;
        };
        let names = flat.names();
        if names.is_empty() {
            self.report(Diagnostic::unsupported(problem.0, problem.1));
            return;
        }
        for name in names {
            let problem = problem.clone();
            self.unsupported_names.entry(name).or_insert(problem);
        }
    }

    /// The notes of the current declaration, without its warnings in the diagnostics.
    fn take_notes(&mut self) -> Option<Rc<Notes>> {
        let own = self.diagnostics.split_off(self.first_message);
        let (warnings, errors) = own
            .into_iter()
            .partition(|d| d.severity == Severity::Warning);
        self.diagnostics.extend::<Vec<_>>(errors);
        let uses = std::mem::take(&mut self.uses);
        let notes = Notes { warnings, uses };
        (!notes.warnings.is_empty() || !notes.uses.is_empty()).then(|| Rc::new(notes))
    }

    pub fn warning(&mut self, span: Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::warning(span, message));
    }

    // Types.

    /// Reports `message` if the entry point can reach the current function or global: code
    /// for another stage can stand in the same source.
    pub fn stage_error(&mut self, span: Span, message: impl Into<String>) {
        if self.func.is_none() {
            self.problem.get_or_insert((span, message.into()));
            return;
        }
        let problem = Diagnostic::error(span, message);
        self.stage_problems.push((self.current, problem));
    }

    pub fn resolve_type(&mut self, t: &ast::TypeRef) -> R<Type> {
        Ok(self.resolve(t)?.ty)
    }

    /// The type that `t` names, with what its declaration says about memory.
    pub fn resolve(&mut self, t: &ast::TypeRef) -> R<Named> {
        let name = t.name.name.as_str();
        if let Some(named) = self.local_type(name) {
            return Ok(named);
        }
        let plain = t.args.is_empty();
        let known = |n: &str| {
            (plain && self.types.contains_key(n))
                || self.unsupported_names.contains_key(n)
                || self.templates.contains(n)
        };
        if let Some(key) = self.resolve_name(name, known) {
            self.supported(&key)?;
            return match self.types.get(&key) {
                Some(named) if plain => Ok(named.clone()),
                _ => self.type_instance(&key, &t.args, t.span),
            };
        }
        // FXC reads the names of the effect files in any case.
        let mut effect_names = ["float", "vector", "matrix", "dword", "string"].into_iter();
        let effect_name = effect_names.find(|n| self.dialect.fxc && n.eq_ignore_ascii_case(name));
        let name = effect_name.unwrap_or(name);
        if matches!(name, "vector" | "matrix") {
            return self.template_type(name, t);
        }
        // A local variable or a parameter has a copy of the constants.
        if let ("ConstantBuffer" | "TextureBuffer", [TypeArg::Type(inner)]) = (name, &t.args[..]) {
            return self.resolve(inner);
        }
        match Type::from_hlsl_name(name) {
            Some((ty, precision)) => {
                if matches!(precision, Precision::Widened | Precision::Lowered) {
                    self.warning(t.span, format!("`{name}` is 32-bit in WGSL"));
                }
                Ok(Named {
                    precision,
                    ..Named::from(ty)
                })
            }
            None => match self.resource_type(t)? {
                Some(ty) => Ok(ty.into()),
                None => Err(self.unknown(t.span, name, format!("unknown type `{name}`"))),
            },
        }
    }

    /// `vector<T, N>` and `matrix<T, R, C>`.
    fn template_type(&mut self, name: &str, t: &ast::TypeRef) -> R<Named> {
        let mut element = Named::from(Type::FLOAT);
        let mut sizes = Vec::new();
        for (i, arg) in t.args.iter().enumerate() {
            match arg {
                TypeArg::Type(inner) if i == 0 => {
                    element = self.resolve(inner)?;
                    if !matches!(element.ty, Type::Scalar(_)) {
                        return Err(self.error(inner.span, "expected a scalar type"));
                    }
                }
                TypeArg::Expr(e) => sizes.push(self.const_int(e)?),
                TypeArg::Type(inner) => return Err(self.error(inner.span, "expected a size")),
                _ => {
                    return Err(self.unsupported(t.span, "this template argument is not supported"));
                }
            }
        }
        let scalar = element.ty.scalar().expect("a scalar type");
        let dim = |n: i64| (1..=4).contains(&n).then_some(n as u8);
        let ty = match (name, sizes.as_slice()) {
            ("vector", []) => Some(Type::Vector(scalar, 4)),
            ("vector", [n]) => dim(*n).map(|n| Type::vector(scalar, n)),
            ("matrix", []) => Some(Type::matrix(4, 4).with_scalar(scalar)),
            ("matrix", [r, c]) => {
                dim(*r)
                    .zip(dim(*c))
                    .map(|(rows, cols)| Type::Matrix { scalar, rows, cols })
            }
            _ => None,
        };
        match ty {
            Some(ty) => Ok(Named { ty, ..element }),
            None => Err(self.unsupported(t.span, "this vector or matrix type is not supported")),
        }
    }

    /// Wraps `ty` in the array sizes of a declarator, innermost last.
    pub fn array_type(&mut self, mut ty: Type, dims: &[Option<ast::Expr>], span: Span) -> R<Type> {
        let (mut count, mut inner) = (dims.len(), &ty);
        while let Type::Array(e, _) = inner {
            (count, inner) = (count + 1, e);
        }
        if count > MAX_DIMS {
            let message = format!("an array has more than {MAX_DIMS} dimensions");
            return Err(self.error(span, message));
        }
        if self.size(&ty).1 + dims.len() > MAX_TYPE_DEPTH {
            return Err(self.too_deep(span));
        }
        for dim in dims.iter().rev() {
            let Some(dim) = dim else {
                return Err(match is_resource(element(&ty)) {
                    true => self.unsupported(span, "WebGPU has no resource arrays without a size"),
                    false => self.error(span, "an array needs a size"),
                });
            };
            let n = self.const_int(dim)?;
            if !(1..=65536).contains(&n) {
                return Err(self.error(span, format!("the array size {n} is out of range")));
            }
            ty = Type::Array(Box::new(ty), n as u32);
        }
        if !dims.is_empty() {
            self.plain_data(&ty, span)?;
        }
        if self.size(&ty).0 > MAX_ELEMENTS {
            return Err(self.error(span, "this array is too large"));
        }
        Ok(ty)
    }

    fn too_deep(&mut self, span: Span) -> Reported {
        let message = format!("more than {MAX_TYPE_DEPTH} arrays and structs inside each other");
        self.error(span, message)
    }

    /// `ty` is a resource, or has one in it. Returns whether one of them is writable.
    pub fn holds_resource(&self, ty: &Type) -> Option<bool> {
        match element(ty) {
            Type::Struct(s) => self.resource_structs.get(s).copied(),
            ty if is_resource(ty) => Some(ty.resource().is_some_and(Resource::writable)),
            _ => None,
        }
    }

    /// Fails for a type with a resource in a struct, which only a local can have.
    pub fn plain_data(&mut self, ty: &Type, span: Span) -> R<()> {
        if !is_resource(element(ty)) && self.holds_resource(ty).is_some() {
            let message = "a struct with a resource is supported only as a local variable, a \
                           parameter or a result";
            return Err(self.unsupported(span, message));
        }
        Ok(())
    }

    /// The number of elements in a value of `ty`, through arrays and structs, and how
    /// many arrays and structs are inside each other.
    fn size(&self, ty: &Type) -> (u64, usize) {
        match ty {
            Type::Array(e, n) => {
                let (elements, depth) = self.size(e);
                (elements.saturating_mul(u64::from(*n)), depth + 1)
            }
            Type::Struct(s) => self.struct_sizes[*s],
            _ => (1, 0),
        }
    }

    /// The value of a constant integer expression.
    pub fn const_int(&mut self, e: &ast::Expr) -> R<i64> {
        if let Some(expr::Number::Int(n)) = self.literal_number(e) {
            return Ok(n);
        }
        let value = match self.constant_value(|a| a.expr(e)) {
            Ok((value, _)) => value.first().copied(),
            Err(None) => None,
            Err(Some(message)) => {
                self.errors = true;
                self.diagnostics.push(message);
                return Err(Reported);
            }
        };
        match value {
            Some(ir::Literal::Int(n)) => Ok(i64::from(n)),
            Some(ir::Literal::Uint(n)) => Ok(i64::from(n)),
            Some(ir::Literal::Bool(b)) => Ok(i64::from(b)),
            Some(ir::Literal::Float(f)) if f.fract() == 0.0 => Ok(f as i64),
            _ => Err(self.error(e.span, "expected a constant integer")),
        }
    }

    /// The constant that `lower` gives, with its type, or its first error.
    fn constant_value(
        &mut self,
        lower: impl FnOnce(&mut Self) -> R<Expr>,
    ) -> Result<(fold::Value, Type), Option<Diagnostic>> {
        let folding = std::mem::replace(&mut self.folding, true);
        let state = self.func.as_ref().map(|s| (s.pre.len(), s.locals.len()));
        let (messages, errors) = (self.diagnostics.len(), self.errors);
        let doubts = self.doubts.len();
        let result = lower(self);
        self.doubts.truncate(doubts);
        self.folding = folding;
        self.errors = errors;
        let messages = self.diagnostics.split_off(messages);
        let error = messages.into_iter().find(|d| d.severity == Severity::Error);
        let mut effects = false;
        if let Some((pre, locals)) = state {
            let state = self.state();
            effects = state.pre.len() > pre;
            state.pre.truncate(pre);
            state.locals.truncate(locals);
        }
        match result {
            Ok(v) if error.is_none() && !effects => match self.value_of(&v) {
                Some(value) => Ok((value, v.ty)),
                None => Err(None),
            },
            _ => Err(error),
        }
    }

    /// The value of `e`, when it is a constant.
    pub fn value_of(&self, e: &Expr) -> Option<fold::Value> {
        let locals = self.func.as_ref().map(|s| &s.consts);
        fold::value(e, &self.module, locals)
    }

    /// The value of the `const` global `key`, before its declaration is analyzed.
    fn global_constant(&mut self, key: &str) -> Option<Expr> {
        let entry = self.constants.get_mut(key)?;
        // Taken out while it is computed, so a cycle has no value.
        let (ty, declarator, scope) = match std::mem::replace(entry, Constant::Value(None)) {
            Constant::Source(source) => *source,
            Constant::Value(value) => {
                *entry = Constant::Value(value.clone());
                return value;
            }
        };
        // The value sees the names of its own scope, not the ones here.
        let (value, problem) = self.outside(scope, |a| {
            a.constant_value(|a| {
                let base = a.resolve_type(&ty)?;
                let (ty, value) = a.declared(&base, &declarator)?;
                Ok(value.unwrap_or_else(|| zero(&ty)))
            })
        });
        if let Some((span, message)) = problem {
            let problem = (span, message.clone());
            self.unsupported_names.insert(key.to_string(), problem);
            self.unsupported(span, message);
        }
        let value = value.map(|(v, ty)| fold::literal(&v, &ty, &self.module.structs));
        let value = value.ok();
        let entry = Constant::Value(value.clone());
        self.constants.insert(key.to_string(), entry);
        value
    }

    /// Runs `f` as if it stood outside of the current declaration, in `scope`. Returns
    /// the first unsupported part too.
    fn outside<T>(
        &mut self,
        scope: (String, usize),
        f: impl FnOnce(&mut Self) -> T,
    ) -> (T, Option<Problem>) {
        let scope = self.set_scope(scope);
        let (func, this) = (self.func.take(), self.this_struct.take());
        let (open, problem) = (std::mem::take(&mut self.open_enum), self.problem.take());
        let (first, uses) = (self.first_message, std::mem::take(&mut self.uses));
        let value = f(self);
        self.open_enum = open;
        self.first_message = first;
        self.uses.extend(uses);
        (self.func, self.this_struct) = (func, this);
        self.set_scope(scope);
        (value, std::mem::replace(&mut self.problem, problem))
    }

    /// The type of a declarator, and its value when it has one. An array without a
    /// size takes it from the value.
    pub fn declared(&mut self, base: &Type, d: &ast::Declarator) -> R<(Type, Option<Expr>)> {
        let (Some(None), Some(init)) = (d.array.first(), &d.init) else {
            let ty = self.array_type(base.clone(), &d.array, d.span)?;
            let value = d.init.as_ref().map(|i| self.initializer(i, &ty, d.span));
            return Ok((ty, value.transpose()?));
        };
        let element = self.array_type(base.clone(), &d.array[1..], d.span)?;
        let ast::Initializer::List(items, span) = init else {
            return Err(self.error(d.span, "an array needs a size"));
        };
        let scalars = self.list_scalars(items, d.span)?;
        let per = fold::count(&element, &self.module.structs).max(1);
        if scalars.is_empty() || !scalars.len().is_multiple_of(per) {
            let message = format!(
                "{} values do not fill an array of {}",
                scalars.len(),
                expr::type_name(&element)
            );
            return Err(self.error(*span, message));
        }
        let ty = Type::Array(Box::new(element), (scalars.len() / per) as u32);
        if self.size(&ty).0 > MAX_ELEMENTS {
            return Err(self.error(*span, "this array is too large"));
        }
        let value = self.build(&ty, &mut scalars.into_iter(), *span)?;
        Ok((ty, Some(value)))
    }

    /// The type and the value of the global `d`. When the value needs statements, for
    /// example to skip a call, or uses a resource, it comes from a new function.
    fn global_value(
        &mut self,
        d: &ast::Declarator,
        lower: impl Fn(&mut Self) -> R<(Type, Option<Expr>)>,
    ) -> R<(Type, Option<Expr>)> {
        let globals = self.module.globals.len();
        let (messages, doubts) = (self.diagnostics.len(), self.doubts.len());
        let errors = (self.errors, self.error_count, self.problem.clone());
        let outer = std::mem::replace(&mut self.needs_function, false);
        let value = lower(self);
        if let Ok((ty, Some(value))) = &value
            && self.holds_resource(ty).is_none()
        {
            visit_expr(value, &mut |e| {
                self.needs_function |= match &e.kind {
                    // A constant condition drops the other side, but not what a call in it does.
                    ExprKind::Select { accept, reject, .. } => has_call(accept) || has_call(reject),
                    ExprKind::Builtin(name, _) => !const_expr_builtin(name),
                    _ => is_resource(element(&e.ty)),
                };
            });
        }
        if !std::mem::replace(&mut self.needs_function, outer) {
            return value;
        }
        self.module.globals.truncate(globals);
        self.diagnostics.truncate(messages);
        self.doubts.truncate(doubts);
        (self.errors, self.error_count, self.problem) = errors;

        let problems = self.stage_problems.len();
        self.func = Some(FnState::new(Type::Void));
        let value = lower(self);
        let state = self.func.take().expect("set above");
        self.needs_function = outer;
        for (_, problem) in self.stage_problems.drain(problems..) {
            self.problem.get_or_insert((problem.span, problem.message));
        }
        let (ty, value) = value?;
        let mut body = state.pre;
        body.push(Stmt::Return(value));
        let signature = Signature {
            name: format!("{}_value", d.name.name),
            params: Vec::new(),
            ret: ty.clone(),
            has_body: true,
            scope: (self.scope.clone(), 0),
            at: 0,
            method: false,
        };
        let index = self.signatures.len();
        self.effects
            .push(expr::Effects::of_body(&body, &self.module, &self.effects));
        self.module.functions.push(ir::Function {
            locals: state.locals,
            body,
            ..placeholder(&signature, d.span)
        });
        self.signatures.push(signature);
        let call = Expr {
            kind: ExprKind::Call(index, Vec::new()),
            ty: ty.clone(),
        };
        Ok((ty, Some(call)))
    }

    // Declarations.

    fn declare_struct(&mut self, s: &ast::StructDef) {
        let mut fields = Vec::new();
        let mut precision = Precision::Exact;
        let mut base_index = None;
        let mut packing = bitfields::Packing::default();
        let interface = |t: &&ast::TypeRef| {
            let name = self.resolve_name(&t.name.name, |n| self.declared_at.contains_key(n));
            name.is_some_and(|n| self.interfaces.contains(&n))
        };
        let mut bases = s.bases.iter().filter(|t| !interface(t));
        let (base, extra) = (bases.next(), bases.next());
        if let Some(extra) = extra {
            self.error(extra.span, "a struct can derive only from one struct");
        }
        if let Some(base) = base {
            let named = self.resolve(base);
            precision = named.as_ref().map_or(precision, |n| n.precision);
            match named.map(|n| n.ty) {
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
                        packing.fields = self.bit_fields.get(&b).cloned().unwrap_or_default();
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
        let inherited = fields.iter().map(|f: &ir::Field| f.name.clone());
        let mut names: HashMap<String, &str> = inherited
            .map(|n| (n, "is also in the base struct"))
            .collect();
        for decl in &s.fields {
            self.ignored_attributes(&decl.attributes, false);
            let Ok(base) = self.resolve(&decl.ty) else {
                continue;
            };
            precision = precision.max(base.precision);
            for d in &decl.declarators {
                let Ok(ty) = self.array_type(base.ty.clone(), &d.array, d.span) else {
                    continue;
                };
                if *element(&ty) == Type::Void {
                    let message =
                        format!("the field `{}` cannot have the type `void`", d.name.name);
                    self.error(d.span, message);
                    continue;
                }
                if let Some(writable) = self.holds_resource(&ty) {
                    let index = self.module.structs.len();
                    *self.resource_structs.entry(index).or_default() |= writable;
                }
                if let Some(problem) = names.insert(d.name.name.clone(), "is declared twice") {
                    let message = format!("the field `{}` {problem}", d.name.name);
                    self.error(d.name.span, message);
                    continue;
                }
                if d.bits.is_some() {
                    let _ = self.pack(d, &base, &mut fields, &mut packing);
                    continue;
                }
                packing.free = 0;
                let semantic = d.bindings.semantic.as_ref().map(|s| s.name.as_str());
                fields.push(ir::Field {
                    semantic: semantic.map(str::to_string),
                    interpolation: interpolation(&decl.modifiers, semantic),
                    precise: decl.modifiers.contains(&Modifier::Precise),
                    column_major: self.column_major(&decl.modifiers, base.column_major, &ty),
                    minimum: self.dialect.fxc && self.ends_minimum(&ty),
                    ..ir::Field::new(d.name.name.clone(), ty)
                });
            }
        }
        let index = self.module.structs.len();
        let (mut elements, mut depth) = (0, 0);
        for (count, inner) in fields.iter().map(|f| self.size(&f.ty)) {
            elements = count.saturating_add(elements);
            depth = inner.max(depth);
        }
        let mut size = (elements.max(1), depth + 1);
        if elements > MAX_ELEMENTS || depth >= MAX_TYPE_DEPTH {
            if elements > MAX_ELEMENTS {
                let message = format!("the struct `{}` is too large", s.name.name);
                self.error(s.name.span, message);
            } else {
                self.too_deep(s.name.span);
            }
            fields.clear();
            size = (1, 1);
        } else if let Some(b) = base_index {
            self.base_of.insert(index, b);
        }
        if !packing.fields.is_empty() && !fields.is_empty() {
            self.bit_fields.insert(index, packing.fields);
        }
        self.struct_sizes.push(size);
        self.module.structs.push(ir::StructDef {
            name: s.name.name.clone(),
            fields,
        });
        let named = Named {
            precision,
            ..Named::from(Type::Struct(index))
        };
        self.declare_type_name(s.name.name.clone(), named, s.name.span);
    }

    fn using(&mut self, u: &ast::Using) {
        let message = if u.namespace {
            "`using namespace` is not supported yet; write the namespace before the names"
        } else {
            "`using` of a name is not supported yet; write the namespace before the name"
        };
        self.error(u.span, message);
    }

    fn static_assert(&mut self, a: &ast::StaticAssert) {
        if let Ok(0) = self.const_int(&a.cond) {
            let message = match a.message.as_ref().map(|m| &m.kind) {
                Some(ast::ExprKind::Literal(ast::Literal::Str(text))) => format!(": {text}"),
                _ => String::new(),
            };
            self.error(a.span, format!("the static assertion failed{message}"));
        }
    }

    fn declare_typedef(&mut self, t: &ast::Typedef) {
        let Ok(base) = self.resolve(&t.ty) else {
            return;
        };
        for (name, dims) in &t.names {
            if let Ok(ty) = self.array_type(base.ty.clone(), dims, name.span) {
                let named = Named {
                    ty,
                    column_major: blocks::majority(&t.modifiers).or(base.column_major),
                    ..base
                };
                self.declare_type_name(name.name.clone(), named, name.span);
            }
        }
    }

    fn declare_function(&mut self, f: &ast::Function, flat: &scope::Flat) -> Option<usize> {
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
            let twice = |q: &SigParam| p.name.as_ref().map(|n| &n.name) == q.name.as_ref();
            if let Some(n) = &p.name
                && params.iter().any(twice)
            {
                let message = format!("the parameter `{}` is declared twice", n.name);
                self.error(p.span, message);
                return None;
            }
            if p.default.is_none() && params.last().is_some_and(|q| q.default.is_some()) {
                let message = "a parameter after one with a default value needs one too";
                self.error(p.span, message);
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
        let key = params.iter().map(|p| (p.ty.clone(), p.dir)).collect();
        let key = (name.clone(), key);
        if let Some(&index) = self.function_of.get(&key) {
            let sig = &mut self.signatures[index];
            // A prototype and the definition with the same parameters are one function.
            if sig.ret != ret || sig.has_body && f.body.is_some() {
                let message = format!("`{name}` is declared twice with the same parameters");
                self.error(f.name.span, message);
                return None;
            }
            if f.body.is_some() {
                for (new, old) in params.iter_mut().zip(&sig.params) {
                    new.default = new.default.take().or_else(|| old.default.clone());
                }
                sig.params = params;
                sig.has_body = true;
                sig.scope.1 = flat.sees;
            }
            return Some(index);
        }
        if flat.outside {
            let message = format!(
                "`{}` does not declare `{}` with this return type and these parameters",
                self.scope,
                scope::unqualified(&name)
            );
            self.error(f.name.span, message);
            return None;
        }
        let index = self.signatures.len();
        let signature = Signature {
            name: name.clone(),
            params,
            ret,
            has_body: f.body.is_some(),
            scope: (self.scope.clone(), flat.sees),
            at: flat.at,
            method: false,
        };
        self.module.functions.push(placeholder(&signature, f.span));
        self.effects.push(expr::Effects::unknown());
        self.signatures.push(signature);
        self.function_of.insert(key, index);
        self.functions.entry(name).or_default().push(index);
        Some(index)
    }

    /// Looks names up in another scope, from another place. Returns the current ones.
    pub fn set_scope(&mut self, (scope, place): (String, usize)) -> (String, usize) {
        let outer = std::mem::replace(&mut self.scope, scope);
        (outer, std::mem::replace(&mut self.place, place))
    }

    /// Sets the scope of `flat`, and the struct of its object for a method.
    fn enter(&mut self, flat: &scope::Flat) {
        self.scope.clone_from(&flat.scope);
        self.place = flat.sees;
        let object = flat.method_of.as_ref().and_then(|s| self.types.get(s));
        self.this_struct = match object.map(|named| &named.ty) {
            Some(Type::Struct(s)) => Some(*s),
            _ => None,
        };
        self.problem = self.unsupported_names.get(&flat.scope).cloned();
        self.first_message = self.diagnostics.len();
        self.uses.clear();
    }

    /// Declares the types of `flats`, and notes their variables.
    fn declare_types(&mut self, flats: &[scope::Flat]) {
        for flat in flats {
            let decls = match &flat.item {
                Item::Variable(v) => std::slice::from_ref(v),
                Item::Buffer(b) => b.members.as_slice(),
                _ => &[],
            };
            for v in decls {
                let names = v.declarators.iter().map(|d| d.name.name.clone());
                self.global_names.extend(names);
            }
            if let Item::Variable(v) = &flat.item
                && v.modifiers.contains(&Modifier::Const)
                && !v.modifiers.contains(&Modifier::Uniform)
            {
                for d in v.declarators.iter().filter(|d| d.init.is_some()) {
                    let scope = (flat.scope.clone(), flat.sees);
                    let source = Box::new((v.ty.clone(), d.clone(), scope));
                    self.constants
                        .insert(d.name.name.clone(), Constant::Source(source));
                }
            }
        }
        // Before their nested types.
        for flat in flats {
            if let Item::Interface(i) = &flat.item {
                self.interfaces.insert(i.name.name.clone());
                self.unsupported(i.span, "a value of an interface type is not supported yet");
                self.finish(flat);
            }
        }
        for flat in flats {
            self.enter(flat);
            match &flat.item {
                Item::Function(_) | Item::Variable(_) | Item::Buffer(_) => continue,
                _ if self.problem.is_some() => {}
                Item::Struct(s) => self.declare_struct(s),
                Item::Using(u) => self.using(u),
                Item::StaticAssert(s) => self.static_assert(s),
                Item::Typedef(t) => self.declare_typedef(t),
                Item::Enum(e) => self.declare_enum(e, &flat.scope),
                _ => {}
            }
            self.finish(flat);
        }
    }

    fn declare_signature(&mut self, f: &ast::Function, flat: &scope::Flat) -> Option<usize> {
        self.enter(flat);
        let mut types = f.params.iter().map(|p| p.ty.name.name.as_str());
        if types.any(|ty| PRIMITIVES.contains(&ty)) {
            let message = "WebGPU has no geometry and tessellation shaders";
            self.unsupported(f.name.span, message);
        }
        let index = match self.problem {
            Some(_) => None,
            None => self.declare_function(f, flat),
        };
        if let Some(notes) = self.take_notes() {
            self.function_notes.extend(index.map(|i| (i, notes)));
        }
        self.finish(flat);
        if let (Some(i), Some(_)) = (index, &flat.method_of) {
            self.signatures[i].method = true;
            let name = scope::unqualified(&f.name.name).to_string();
            let overloads = self.methods.entry(name).or_default();
            if !overloads.contains(&i) {
                overloads.push(i);
            }
        }
        index
    }

    /// Declares the variables and the constant buffers of `flats`.
    fn declare_all_globals(&mut self, flats: &[scope::Flat]) {
        let early = self.templates.take_statics();
        let mut all: Vec<&scope::Flat> = flats.iter().chain(&early).collect();
        all.sort_by_key(|flat| flat.at);
        for flat in all {
            self.declare_global(flat);
        }
        self.problem = None;
    }

    fn declare_global(&mut self, flat: &scope::Flat) {
        self.enter(flat);
        let first = self.module.globals.len();
        match &flat.item {
            _ if self.problem.is_some() => {}
            Item::Variable(v) if flat.outside => self.define_field(v),
            Item::Variable(v) => self.declare_variables(v),
            Item::Buffer(b) => {
                let block = self.declare_buffer(b);
                for m in &b.members {
                    self.declare_globals(m, Some(block));
                }
            }
            _ => return,
        }
        self.place_globals(first, flat.at);
        self.finish(flat);
    }

    /// The globals from `first` on belong to the declaration at `place`.
    fn place_globals(&mut self, first: usize, place: usize) {
        for global in &mut self.module.globals[first..] {
            global.at = place;
        }
    }

    /// Analyzes the body of the function `index`.
    fn define(&mut self, index: usize, flat: &scope::Flat) {
        let Item::Function(f) = &flat.item else {
            return;
        };
        self.enter(flat);
        let outer = std::mem::replace(&mut self.current, index);
        let doubts = self.doubts.len();
        let first = self.module.globals.len();
        self.define_function(index, f);
        self.place_globals(first, self.signatures[index].at);
        self.current = outer;
        let own = self.doubts.split_off(doubts);
        let (warnings, errors) = own
            .into_iter()
            .partition(|d| d.severity == Severity::Warning);
        self.doubts.extend::<Vec<_>>(errors);
        self.diagnostics.extend::<Vec<_>>(warnings);
        let notes = self.take_notes();
        self.function_notes
            .extend(notes.map(|notes| (index, notes)));
        if let Some((span, message)) = self.problem.take() {
            let problem = Diagnostic::unsupported(span, message);
            self.stage_problems.push((index, problem));
        }
    }

    /// The scan of one function body, with its parameters as locals. The object
    /// of a method is not a local: its writes count as writes of `this`.
    fn scan_body(&self, f: &ast::Function) -> Scan {
        let mut scan = Scan::default();
        for name in f.params.iter().filter_map(|p| p.name.as_ref()) {
            if name.name != "this" {
                scan.declare(&name.name);
            }
        }
        for s in f.body.iter().flat_map(|b| &b.stmts) {
            self.scan_stmt(s, &mut scan);
        }
        scan
    }

    /// Gives each method its object as `inout` when it writes a field or calls a
    /// method that does, and by value otherwise, so that a method that only reads
    /// works on a uniform or a temporary. A template has no index.
    fn method_directions(&mut self, declared: &[(Option<usize>, &scope::Flat)]) {
        let mut scans = Vec::new();
        for (index, flat) in declared {
            if let (Some(_), Item::Function(f)) = (&flat.method_of, &flat.item) {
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
        let writes = |(_, _, scan): &(_, _, Scan)| {
            let known = |name: &String| self.inout_methods.contains(name);
            scan.written.contains("this") || scan.this_calls.iter().any(known)
        };
        let mut inout: Vec<bool> = scans.iter().map(writes).collect();
        let mut work: Vec<usize> = (0..scans.len()).filter(|&i| inout[i]).collect();
        while let Some(i) = work.pop() {
            for &caller in callers.get(scans[i].1.as_str()).into_iter().flatten() {
                if !std::mem::replace(&mut inout[caller], true) {
                    work.push(caller);
                }
            }
        }
        for ((index, name, _), _) in scans.iter().zip(&inout).filter(|(_, w)| **w) {
            if let Some(index) = index {
                self.signatures[*index].params[0].dir = ParamDir::InOut;
            }
            self.inout_methods.insert(name.clone());
        }
    }

    /// Finds the variables that some function writes: assignment targets, incremented
    /// names and `out` arguments.
    fn find_written_names(&mut self, flats: &[scope::Flat]) {
        for flat in flats {
            if let Item::Function(f) = &flat.item {
                self.enter(flat);
                let written = self.scan_body(f).written;
                self.written.extend(written);
            }
        }
        self.this_struct = None;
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
                    out.declare(&d.name.name);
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
            K::IfChain { arms, otherwise } => {
                for (cond, then) in arms {
                    self.scan_expr(cond, out);
                    self.scan_stmt(then, out);
                }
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
        out.leave(outer);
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
                let function = match &callee.kind {
                    K::Specialize(function, _) => function,
                    _ => callee,
                };
                match &function.kind {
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
                            if overloads.clone().any(|&f| self.writes_param(f, i + 1))
                                || self.templates.method_writes(&method.name, i + 1)
                            {
                                self.mark_written(arg, out);
                            }
                        }
                        if self.inout_methods.contains(&method.name) {
                            self.mark_written(object, out);
                        }
                        // `Base<T>::f()` calls a method of the object.
                        let base = matches!(object.kind, K::Specialize(..));
                        if base || self.written_root(object, out).as_deref() == Some("this") {
                            out.this_calls.push(method.name.clone());
                        }
                    }
                    _ => {}
                }
                self.scan_expr(callee, out);
                args.iter().for_each(|a| self.scan_expr(a, out));
            }
            K::Unary(_, x) | K::Cast(_, _, x) | K::Member(x, _) => self.scan_expr(x, out),
            K::Binary(_, a, b) | K::Index(a, b) => {
                self.scan_expr(a, out);
                self.scan_expr(b, out);
            }
            K::Chain(first, rest) => {
                self.scan_expr(first, out);
                rest.iter().for_each(|(_, x)| self.scan_expr(x, out));
            }
            K::Ternary(c, a, b) => {
                for x in [c, a, b] {
                    self.scan_expr(x, out);
                }
            }
            K::TernaryChain(arms, last) => {
                for x in arms.iter().flat_map(|(c, a)| [c, a]).chain([&**last]) {
                    self.scan_expr(x, out);
                }
            }
            K::AssignChain(targets, value) => {
                for (target, _) in targets {
                    self.mark_written(target, out);
                    self.scan_expr(target, out);
                }
                self.scan_expr(value, out);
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
        out.written.extend(self.written_root(e, out));
    }

    /// What a write of the path `e` writes, as [`Analyzer::written_key`] names it.
    fn written_root(&self, e: &ast::Expr, scan: &Scan) -> Option<String> {
        match root_name(e) {
            Some(name) => self.written_key(name, scan),
            None => self.starts_at_base(e).then(|| "this".to_string()),
        }
    }

    /// What a write of the name `name` writes: nothing that counts for a local,
    /// `this` for the object of a method or one of its fields, and else the
    /// global with the qualified name.
    fn written_key(&self, name: &str, scan: &Scan) -> Option<String> {
        if scan.is_local(name) {
            return None;
        }
        if name == "this" || self.own_field(name).is_some() {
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
        let known = |n: &str| self.functions.contains_key(n) || self.templates.contains(n);
        let Some(key) = self.resolve_name(name, known) else {
            return false;
        };
        let overloads = self.functions.get(&key).into_iter().flatten();
        let writes = |&f: &usize| {
            let shift = usize::from(self.signatures[f].method);
            self.writes_param(f, index + shift)
        };
        overloads.copied().any(|f| writes(&f)) || self.templates.writes(&key, index)
    }

    /// Parameter `index` of function `f` is `out` or `inout`.
    fn writes_param(&self, f: usize, index: usize) -> bool {
        self.signatures[f]
            .params
            .get(index)
            .is_some_and(|p| p.dir != ParamDir::In)
    }

    /// Declares global variables outside a `cbuffer`.
    fn declare_variables(&mut self, v: &ast::VarDecl) {
        let elsewhere = |m: &Modifier| matches!(m, Modifier::Static | Modifier::Groupshared);
        let in_globals = self.dialect.constant_buffers
            && !v.modifiers.iter().any(elsewhere)
            && !self.names_resource(&v.ty);
        if in_globals && self.globals_problem.is_some() {
            self.problem.clone_from(&self.globals_problem);
            return;
        }
        self.declare_globals(v, None);
        if in_globals {
            self.globals_problem.clone_from(&self.problem);
        }
    }

    /// `t` is a type of Direct3D objects, also one that WGSL does not have.
    fn names_resource(&self, t: &ast::TypeRef) -> bool {
        let name = t.name.name.as_str();
        match self.resolve_name(name, |n| self.types.contains_key(n)) {
            Some(key) => is_resource(element(&self.types[&key].ty)),
            None => {
                let known = |n: &str| self.unsupported_names.contains_key(n);
                !matches!(name, "vector" | "matrix")
                    && Type::from_hlsl_name(name).is_none()
                    && self.resolve_name(name, known).is_none()
                    && self
                        .resolve_name(name, |n| self.templates.contains(n))
                        .is_none()
            }
        }
    }

    /// Declares global variables, or the members of the constant buffer `block`.
    fn declare_globals(&mut self, v: &ast::VarDecl, block: Option<usize>) {
        if matches!(v.ty.name.name.as_str(), "ConstantBuffer" | "TextureBuffer") {
            return self.declare_object_buffers(v);
        }
        let Ok(Named {
            ty: base,
            column_major,
            precision,
        }) = self.resolve(&v.ty)
        else {
            return;
        };
        if base == Type::Void {
            self.error(v.ty.span, "a variable cannot have the type `void`");
            return;
        }
        self.ignored_attributes(&v.attributes, false);
        let is_static = v.modifiers.contains(&Modifier::Static);
        let is_const = v.modifiers.contains(&Modifier::Const);
        let is_shared = v.modifiers.contains(&Modifier::Groupshared);
        // From Direct3D 10 on, every global that is not `static` is in a constant buffer.
        let exact = self.dialect.constant_buffers;
        let is_uniform =
            ((block.is_some() || exact) && !is_static) || v.modifiers.contains(&Modifier::Uniform);
        for d in &v.declarators {
            let unsized_array = matches!(d.array.first(), Some(None)) && d.init.is_some();
            let declared = if unsized_array {
                self.global_value(d, |a| a.declared(&base, d))
            } else {
                let ty = self.array_type(base.clone(), &d.array, d.span);
                ty.map(|ty| (ty, None))
            };
            let Ok((ty, sized_value)) = declared else {
                continue;
            };
            if self.plain_data(&ty, d.span).is_err() {
                continue;
            }
            let name = d.name.name.clone();
            let is_written = self.written.contains(&name);
            if matches!(&ty, Type::Array(e, _) if matches!(**e, Type::Array(..)))
                && is_resource(element(&ty))
            {
                self.unsupported(d.span, "nested arrays of resources are not supported");
                continue;
            }
            let space = if is_resource(element(&ty)) {
                Space::Resource
            } else if is_shared {
                Space::Workgroup
            } else if is_uniform {
                Space::Uniform
            } else if is_const {
                Space::Const
            } else if is_static || d.init.is_some() {
                if !is_static {
                    let message = "the host cannot set this value; `uniform` makes it a parameter";
                    self.warning(d.span, message);
                }
                Space::Private
            } else {
                Space::Uniform
            };
            let register = self.register(&d.bindings, register_classes(&ty));
            let mut global = ir::Global {
                automatic: ir::Automatic {
                    texture_buffer: false,
                    space: self.register_space(&d.bindings),
                },
                column_major: space == Space::Uniform
                    && self.column_major(&v.modifiers, column_major, &ty),
                register,
                vulkan: self.vulkan_binding(&v.attributes),
                format: self.texture_format(v),
                ..ir::Global::new(name.clone(), ty.clone(), space, d.span)
            };
            // A `static` resource can be another name of a global one.
            if is_static
                && space == Space::Resource
                && let Some(ast::Initializer::Expr(e)) = &d.init
                && let Ok(Expr {
                    kind: ExprKind::Var(Root::Global(g)),
                    ty: other,
                }) = self.expr(e)
                && other == ty
            {
                self.globals.insert(name, g);
                continue;
            }
            if let Some(Resource::Buffer { kind, .. }) = element(&ty).resource()
                && *kind == BufferKind::Typed
            {
                let message = format!(
                    "`{}` has 32 bits for each component in WGSL; convert the data if the view \
                     has another format",
                    expr::type_name(element(&ty))
                );
                self.warning(d.span, message);
            }
            let mut default = None;
            match (&d.init, space) {
                (Some(ast::Initializer::SamplerState(..)), Space::Resource) | (None, _) => {}
                (Some(_), Space::Resource) if is_static => {
                    let message = "a `static` resource that names another one is not supported yet";
                    self.unsupported(d.span, message);
                }
                (Some(_), Space::Resource) => {
                    self.error(d.span, "a resource cannot have a value");
                }
                (Some(_), Space::Workgroup) => {
                    self.warning(d.span, "the value of a `groupshared` variable is ignored");
                }
                (Some(init), Space::Uniform) => {
                    self.warning(
                        d.span,
                        "the value of a uniform is ignored; the host sets it",
                    );
                    let value = match sized_value {
                        Some(value) => Ok(value),
                        None => self.initializer(init, &ty, d.span),
                    };
                    default = value.ok().and_then(|v| Some(self.value_of(&v)?.to_vec()));
                }
                (Some(init), _) => {
                    let value = match sized_value {
                        Some(value) => Ok((ty.clone(), Some(value))),
                        None => self.global_value(d, |a| {
                            Ok((ty.clone(), Some(a.initializer(init, &ty, d.span)?)))
                        }),
                    };
                    let Ok((_, Some(value))) = value else {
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
            let is_uniform = global.space == Space::Uniform;
            let Some(index) = self.add_global(global) else {
                continue;
            };
            if !is_uniform {
                continue;
            }
            if exact {
                self.check_buffer_type(precision, v.ty.span);
            }
            let block = block.unwrap_or_else(|| self.globals_block());
            let offset = self.member_offset(block, &d.bindings, register, &ty);
            let minimum = match &ty {
                Type::Array(..) if !self.dialect.fxc => None,
                // DXC places a matrix of `bool` as one of minimum precision.
                Type::Matrix { scalar, .. } if !self.dialect.fxc && *scalar == Scalar::Bool => {
                    Some(true)
                }
                ty => Some(self.ends_minimum(ty)),
            };
            self.module.blocks[block].members.push(BlockMember {
                global: index,
                offset,
                default,
                minimum,
            });
            if is_written && self.dialect.writable_globals {
                // Direct3D 9 lets a shader write a uniform: it writes its own copy.
                self.module.globals.push(ir::Global {
                    entry_init: Some(Expr::var(Root::Global(index), ty.clone())),
                    ..ir::Global::new(name.clone(), ty, Space::Private, d.span)
                });
                self.globals.insert(name, index + 1);
            }
        }
    }

    /// `float S::k = 3;`: the value of a static field that the struct `S` declares.
    fn define_field(&mut self, v: &ast::VarDecl) {
        let d = &v.declarators[0];
        let base = self.resolve_type(&v.ty);
        let Ok(ty) = base.and_then(|ty| self.array_type(ty, &d.array, d.span)) else {
            return;
        };
        let name = &d.name.name;
        let Some(&index) = self.globals.get(name) else {
            return;
        };
        if self.module.globals[index].ty != ty {
            let message = format!("`{name}` has another type in its struct");
            self.error(d.span, message);
            return;
        }
        let Some(init) = &d.init else {
            return;
        };
        let value = self.global_value(d, |a| {
            Ok((ty.clone(), Some(a.initializer(init, &ty, d.span)?)))
        });
        let Ok((_, Some(value))) = value else {
            return;
        };
        let is_const = is_const_expr(&value, &self.module.globals);
        // The shader computes values in the order of the declarations, and this one takes
        // the place of the field.
        let mut early = true;
        visit_expr(&value, &mut |e| match e.kind {
            ExprKind::Call(..) => early = false,
            ExprKind::Var(Root::Global(g)) => early &= self.module.globals[g].entry_init.is_none(),
            _ => {}
        });
        if !early {
            let message = format!("the value of `{name}` must be known before the shader runs");
            self.error(d.span, message);
            return;
        }
        let global = &mut self.module.globals[index];
        if !is_const {
            global.entry_init = Some(value);
            return;
        }
        global.init = Some(value);
        if v.modifiers.contains(&Modifier::Const) {
            global.space = Space::Const;
        }
    }

    /// Adds a global with a new name.
    fn add_global(&mut self, global: ir::Global) -> Option<usize> {
        if self.globals.contains_key(&global.name) {
            let message = format!("`{}` is declared twice", global.name);
            self.error(global.span, message);
            return None;
        }
        let index = self.module.globals.len();
        self.globals.insert(global.name.clone(), index);
        self.module.globals.push(global);
        Some(index)
    }

    /// A private variable that the entry point overwrites before it reads it does not
    /// need the value of its uniform.
    fn drop_overwritten_values(&mut self) {
        let module = &self.module;
        let needs_value = |g: usize| {
            let at_start = module
                .globals
                .iter()
                .flat_map(|other| &other.entry_init)
                .any(|e| expr::Effects::of_value(e, module, &self.effects).reads_global(g));
            let entry = &module.functions[module.entry].body;
            at_start || overwrite::reads_first(entry, g, module, &self.effects)
        };
        let unneeded: Vec<usize> = (0..module.globals.len())
            .filter(|&g| {
                let copies_uniform = module.globals[g].entry_init.as_ref().is_some_and(|e| {
                    matches!(e.kind, ExprKind::Var(Root::Global(u))
                        if module.globals[u].space == Space::Uniform)
                });
                copies_uniform && !needs_value(g)
            })
            .collect();
        for g in unneeded {
            self.module.globals[g].entry_init = None;
        }
    }

    // Functions.

    fn define_function(&mut self, index: usize, f: &ast::Function) {
        let Some(sig) = self.signatures.get(index).cloned() else {
            return;
        };
        let Some(body) = &f.body else {
            return;
        };
        let mut state = FnState::new(sig.ret.clone());
        let mut params = Vec::new();
        for (i, p) in sig.params.iter().enumerate() {
            let name = p.name.clone().unwrap_or_else(|| format!("_param{i}"));
            let is_uniform =
                f.params[i].modifiers.contains(&Modifier::Uniform) || is_resource(element(&p.ty));
            if self.entry == Some(index) && is_uniform {
                if let Some(global) = self.uniform_param(&f.params[i], &name, &p.ty) {
                    state.scopes[0].insert(name, Root::Global(global));
                } else {
                    state.unsupported = true;
                    state.failed.insert(name);
                }
                continue;
            }
            let local = state.locals.len();
            state.locals.push(ir::Local {
                name: name.clone(),
                ty: p.ty.clone(),
                written: false,
            });
            state.scopes[0].insert(name, Root::Local(local));
            // DXC lets code write the elements of a `const` buffer.
            let elements = !self.dialect.fxc && is_resource(&p.ty);
            if f.params[i].modifiers.contains(&Modifier::Const) && !elements {
                state.consts.insert(local, None);
            }
            let majority = blocks::majority(&f.params[i].modifiers);
            params.push(ir::Param {
                dir: p.dir,
                semantic: p.semantic.clone(),
                interpolation: interpolation(&f.params[i].modifiers, p.semantic.as_deref()),
                precise: f.params[i].modifiers.contains(&Modifier::Precise),
                column_major: majority.unwrap_or(self.dialect.column_major),
                ..ir::Param::new(local)
            });
        }
        self.func = Some(state);
        let mut stmts = self.block_stmts(&body.stmts);
        if sig.ret != Type::Void && !matches!(stmts.last(), Some(Stmt::Return(_))) {
            if !self.errors && !self.state().unsupported && stmts.iter().all(stmt::completes) {
                let message = format!("not every path through `{}` returns a value", sig.name);
                self.stage_error(f.name.span, message);
            }
            stmts.push(Stmt::Return(Some(zero(&sig.ret))));
        }
        let state = self.func.take().expect("set above");
        let mut effects = expr::Effects::of_body(&stmts, &self.module, &self.effects);
        // The caller adds the resources that it gives to a parameter.
        let given = |id: usize| {
            let mut plain = params.iter().filter(|p| p.dir == ParamDir::In);
            is_resource(element(&state.locals[id].ty))
                && !state.renamed.contains(&id)
                && plain.any(|p| p.local == id)
        };
        effects.widen(&self.module, |id| {
            self.holds_resource(&state.locals[id].ty) == Some(true) && !given(id)
        });
        effects.keep_globals(&params);
        self.effects[index] = effects;
        self.module.functions[index] = ir::Function {
            name: sig.name.clone(),
            params,
            ret: sig.ret.clone(),
            ret_semantic: f.return_bindings.semantic.as_ref().map(|s| s.name.clone()),
            ret_column_major: blocks::majority(&f.modifiers).unwrap_or(self.dialect.column_major),
            ret_precise: f.modifiers.contains(&Modifier::Precise),
            locals: state.locals,
            body: stmts,
            span: f.span,
        };
    }

    /// Declares the `uniform` parameter `p` of the entry point as a global.
    fn uniform_param(&mut self, p: &ast::Param, name: &str, ty: &Type) -> Option<usize> {
        self.plain_data(ty, p.span).ok()?;
        let register = self.register(&p.bindings, register_classes(ty));
        let vulkan = self.vulkan_binding(&p.attributes);
        let uniform = !is_resource(element(ty));
        let index = self.module.globals.len();
        self.module.globals.push(ir::Global {
            column_major: uniform && self.column_major(&p.modifiers, None, ty),
            register,
            vulkan,
            ..ir::Global::new(
                name,
                ty.clone(),
                if uniform {
                    Space::Uniform
                } else {
                    Space::Resource
                },
                p.span,
            )
        });
        if uniform {
            let block = self.globals_block();
            let offset = self.member_offset(block, &p.bindings, register, ty);
            self.module.blocks[block].members.push(BlockMember {
                global: index,
                offset,
                default: None,
                minimum: None,
            });
        }
        Some(index)
    }

    /// Reports what the stage does not have in the functions that the entry point
    /// reaches.
    fn report_stage_problems(&mut self) {
        let (reached, _) = reach(&self.module, |g| g.init.is_some() || g.entry_init.is_some());
        for (function, problem) in std::mem::take(&mut self.stage_problems) {
            if reached.get(function).copied().unwrap_or(true) {
                self.report(problem);
            }
        }
        let mut notes = std::mem::take(&mut self.function_notes);
        notes.retain(|(function, _)| reached[*function]);
        let mut notes: Vec<Rc<Notes>> = notes.into_iter().map(|(_, notes)| notes).collect();
        let (mut done, mut warnings) = (HashSet::new(), Vec::new());
        while let Some(next) = notes.pop() {
            if done.insert(Rc::as_ptr(&next)) {
                warnings.extend(next.warnings.iter().cloned());
                let uses = next.uses.iter().filter_map(|name| self.notes.get(name));
                notes.extend(uses.flatten().cloned());
            }
        }
        warnings.sort_by_key(|d| (d.span.file, d.span.start));
        self.diagnostics.append(&mut warnings);
        // A function with an unsupported part is not complete.
        let functions = self.module.functions.iter_mut().zip(reached);
        for (f, _) in functions.filter(|(_, reached)| !reached) {
            f.body.clear();
        }
    }

    /// Drops the values without effects of the globals that nothing reads.
    fn drop_unused_values(&mut self) {
        let (_, used) = reach(&self.module, |g| {
            let value = g.entry_init.as_ref();
            value.is_some_and(|e| expr::Effects::of_value(e, &self.module, &self.effects).changes())
        });
        for (global, used) in self.module.globals.iter_mut().zip(used) {
            if !used {
                global.entry_init = None;
            }
        }
    }

    /// Reports the attributes of the entry point that have no effect or name another stage.
    fn check_attributes(&mut self, f: &ast::Function) {
        let stage = self.stage;
        self.ignored_attributes(&f.attributes, false);
        for a in &f.attributes {
            match a.name.name.to_ascii_lowercase().as_str() {
                "shader" => {
                    let named = a.args.first().and_then(crate::entry::named_stage);
                    if named != Some(stage) {
                        let stage = stage.hlsl_name();
                        let message = format!("this function is not a {stage} shader");
                        self.error(a.span, message);
                    }
                }
                "numthreads" if stage != Stage::Compute => {
                    let stage = stage.hlsl_name();
                    let message = format!(
                        "`numthreads` has no effect: this is translated as a {stage} shader"
                    );
                    self.warning(a.span, message);
                }
                "wavesize" => {
                    let message = "`WaveSize` has no effect: WebGPU chooses the number of lanes";
                    self.warning(a.span, message);
                }
                "waveopsincludehelperlanes" => {
                    let message = "`WaveOpsIncludeHelperLanes` has no effect: in WebGPU the \
                                   device decides if helper lanes count";
                    self.warning(a.span, message);
                }
                "earlydepthstencil" => {
                    let message = "`earlydepthstencil` has no effect: in WebGPU the depth test \
                                   works as if it runs after the shader";
                    self.warning(a.span, message);
                }
                _ => {}
            }
        }
    }

    /// The `[numthreads(x, y, z)]` of the compute shader `f`.
    fn workgroup_size(&mut self, f: &ast::Function) {
        let numthreads = |a: &&ast::Attribute| a.name.name.eq_ignore_ascii_case("numthreads");
        let Some(attribute) = f.attributes.iter().find(numthreads) else {
            self.error(
                f.name.span,
                "a compute shader needs `[numthreads(x, y, z)]`",
            );
            return;
        };
        let sizes: Vec<i64> = attribute
            .args
            .iter()
            .filter_map(|e| self.const_int(e).ok())
            .collect();
        match sizes.as_slice() {
            // The limits of Direct3D 11.
            &[x, y, z] if [x, y, z].iter().all(|n| (1..=1024).contains(n)) && x * y * z <= 1024 => {
                self.module.workgroup_size = Some([x as u32, y as u32, z as u32]);
            }
            _ if attribute.args.len() != sizes.len() => {}
            _ => {
                let message = "`numthreads` needs 3 sizes from 1 with a product up to 1024";
                self.error(attribute.span, message);
            }
        }
    }

    /// The last function `name` with a body, as in fxc.
    fn find_entry(&mut self, name: &str) -> Option<usize> {
        if let Some((span, message)) = self.unsupported_names.get(name).cloned() {
            self.error(span, message);
            return None;
        }
        let mut overloads = self.functions.get(name).into_iter().flatten().rev();
        let entry = overloads.find(|f| self.signatures[**f].has_body).copied();
        // A function with an error in its signature is not in the list.
        if entry.is_none() && !self.failed.contains(name) {
            let span = Span::new(wgslift_syntax::FileId(0), 0, 0);
            self.error(span, format!("there is no entry point `{name}`"));
        }
        entry
    }

    // Locals.

    pub fn state(&mut self) -> &mut FnState {
        self.func.as_mut().expect("inside a function")
    }

    pub fn in_function(&self) -> bool {
        self.func.is_some()
    }

    /// Reports a second declaration of the variable `name` in one scope. The
    /// parameters and the body of a function share a scope. `this` cannot be hidden.
    pub fn check_new_name(&mut self, name: &str, span: Span) -> R<()> {
        let scopes = &self.state().scopes;
        let scope = if scopes.len() == 2 || name == "this" {
            0
        } else {
            scopes.len() - 1
        };
        if scopes[scope..].iter().any(|s| s.contains_key(name)) {
            return Err(self.error(span, format!("`{name}` is declared twice")));
        }
        Ok(())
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

/// Gives each plain `sampler` the type of its uses: the dimension of the functions, or
/// `SamplerState`.
fn find_sampler_dims(module: &mut ir::Module, diagnostics: &mut Vec<Diagnostic>) -> Option<()> {
    let (mut uses, mut states) = (Vec::new(), Vec::new());
    visit_module(module, &mut |e| {
        if let ExprKind::Sample { sampler, .. } = &e.kind
            && let (ExprKind::Var(Root::Global(g)), Type::Sampler(dim)) =
                (&sampler.kind, &sampler.ty)
        {
            uses.push((*g, *dim));
        }
        if let (ExprKind::Var(Root::Global(g)), Some(Resource::Sampler { .. })) =
            (&e.kind, e.ty.resource())
        {
            states.push((*g, e.ty.clone()));
        }
    });
    // A function can use its `sampler` parameter as a `SamplerState`.
    for (g, ty) in states {
        let global = &mut module.globals[g];
        if global.ty == Type::Sampler(SamplerDim::Any) {
            global.ty = ty;
        }
    }
    let before = diagnostics.len();
    for (g, dim) in uses {
        let global = &mut module.globals[g];
        match global.ty {
            Type::Sampler(SamplerDim::Any) => global.ty = Type::Sampler(dim),
            Type::Sampler(found) if found != dim => {
                let (name, dim, found) = (&global.name, dim.name(), found.name());
                let message = format!("`{name}` is used as a {found} and as a {dim}");
                diagnostics.push(Diagnostic::error(global.span, message));
                break;
            }
            _ => {}
        }
    }
    (diagnostics.len() == before).then_some(())
}

/// Finds what carries each input and output of the entry point. Each one that code uses
/// needs a semantic that WGSL has a form for.
fn resolve_interface(
    module: &mut ir::Module,
    settings: &Settings<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<()> {
    let legacy = !settings.dialect.constant_buffers;
    let (interface, problems, warnings) =
        crate::interface::resolve(module, settings.stage, legacy, settings.locations);
    module.interface = interface;
    let span = module.functions[module.entry].span;
    let failed = !problems.is_empty();
    diagnostics.extend(problems);
    diagnostics.extend(warnings.into_iter().map(|w| Diagnostic::warning(span, w)));
    (!failed).then_some(())
}

/// Reports the globals that WebGPU does not let this stage use.
fn check_stage(module: &ir::Module, stage: Stage, diagnostics: &mut Vec<Diagnostic>) -> Option<()> {
    let before = diagnostics.len();
    for g in &module.globals {
        let writable = match g.ty.resource() {
            Some(Resource::Buffer { writable, .. }) => *writable,
            Some(Resource::Texture(t)) => t.writable(),
            _ => false,
        };
        diagnostics.push(if g.space == Space::Workgroup && stage != Stage::Compute {
            let problem = "is `groupshared`, which works only in a compute shader";
            Diagnostic::error(g.span, format!("`{}` {problem}", g.name))
        } else if writable && stage == Stage::Vertex {
            let problem = "is writable, which WebGPU does not allow in a vertex shader";
            Diagnostic::unsupported(g.span, format!("`{}` {problem}", g.name))
        } else {
            continue;
        });
    }
    (diagnostics.len() == before).then_some(())
}

/// The arguments of WGSL `@interpolate` for these modifiers and this semantic. The `linear` of
/// WGSL is the `noperspective` of HLSL.
fn interpolation(modifiers: &[Modifier], semantic: Option<&str>) -> Option<&'static str> {
    let has = |m: Modifier| modifiers.contains(&m);
    if has(Modifier::Nointerpolation) {
        return Some("flat");
    }
    match (
        has(Modifier::Noperspective),
        has(Modifier::Sample),
        has(Modifier::Centroid) || semantic.and_then(without_centroid).is_some(),
    ) {
        (false, false, false) => None,
        (false, true, _) => Some("perspective, sample"),
        (false, false, true) => Some("perspective, centroid"),
        (true, true, _) => Some("linear, sample"),
        (true, false, true) => Some("linear, centroid"),
        (true, false, false) => Some("linear"),
    }
}

/// A texture, a sampler or a buffer object.
fn is_resource(ty: &Type) -> bool {
    matches!(ty, Type::Sampler(_) | Type::Resource(_))
}

/// The register types that a variable of the type `ty` can have; empty for all.
fn register_classes(ty: &Type) -> &'static str {
    match element(ty).resource() {
        Some(Resource::Texture(t)) if !t.writable() => "ts",
        Some(Resource::Sampler { .. }) => "st",
        Some(Resource::Texture(_) | Resource::Buffer { writable: true, .. }) => "u",
        Some(Resource::Buffer { .. }) => "t",
        _ => "",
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
        ret_column_major: false,
        ret_precise: false,
        locals: Vec::new(),
        body: Vec::new(),
        span,
    }
}

/// Adds the locals that `block` reads to `out`.
pub(crate) fn read_locals(block: &[Stmt], out: &mut HashSet<usize>) {
    let mut find = |e: &Expr| match &e.kind {
        ExprKind::Var(Root::Local(id)) => drop(out.insert(*id)),
        ExprKind::Call(_, args) => out.extend(args.iter().filter_map(|a| match a {
            ir::Arg::Ref(id) => Some(*id),
            ir::Arg::Value(_) => None,
        })),
        _ => {}
    };
    visit_block(block, &mut find, &mut |_| {});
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
        | ExprKind::Bitcast(x)
        | ExprKind::Splat(x)
        | ExprKind::Constant(x, _) => is_const_expr(x, globals),
        ExprKind::Address(_) => false,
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
        ExprKind::Builtin(name, args) => const_expr_builtin(name) && all(args),
    }
}

/// Derivatives and subgroup functions need a running shader; other math is const in WGSL.
fn const_expr_builtin(name: &str) -> bool {
    let running = ["dpd", "fwidth", "subgroup", "quad"];
    !running.iter().any(|start| name.starts_with(start))
}

/// The functions and the globals that the entry point or a global that `keeps` uses.
fn reach(module: &ir::Module, keeps: impl Fn(&ir::Global) -> bool) -> (Vec<bool>, Vec<bool>) {
    let mut used_functions = vec![false; module.functions.len()];
    let mut used_globals: Vec<bool> = module.globals.iter().map(keeps).collect();
    // The functions and the globals to look into.
    let mut functions = vec![module.entry];
    let mut globals: Vec<usize> = (0..module.globals.len())
        .filter(|g| used_globals[*g])
        .collect();
    loop {
        let (mut reads, mut calls) = (Vec::new(), Vec::new());
        if let Some(f) = functions.pop() {
            if !std::mem::replace(&mut used_functions[f], true) {
                let mut written = Vec::new();
                visit_block(
                    &module.functions[f].body,
                    &mut |e| uses(e, &mut reads, &mut calls),
                    &mut |root| written.push(root),
                );
                reads.extend(written.into_iter().filter_map(|root| match root {
                    Root::Global(g) => Some(g),
                    Root::Local(_) => None,
                }));
            }
        } else if let Some(g) = globals.pop() {
            let global = &module.globals[g];
            for value in global.init.iter().chain(&global.entry_init) {
                visit_expr(value, &mut |e| uses(e, &mut reads, &mut calls));
            }
        } else {
            break;
        }
        functions.extend(calls);
        for g in reads {
            if !std::mem::replace(&mut used_globals[g], true) {
                globals.push(g);
            }
        }
    }
    (used_functions, used_globals)
}

/// Removes the globals and functions that the entry point does not reach, and
/// renumbers the rest.
fn prune(module: ir::Module) -> ir::Module {
    // A value that calls a function can have effects, so its global stays.
    let calls = |g: &ir::Global| g.entry_init.as_ref().is_some_and(has_call);
    let (used_functions, mut used_globals) = reach(&module, calls);
    // The members of a buffer that Direct3D lays out keep their places.
    for block in module.blocks.iter().filter(|b| b.kind != BlockKind::Merged) {
        if block.members.iter().any(|m| used_globals[m.global]) {
            block
                .members
                .iter()
                .for_each(|m| used_globals[m.global] = true);
        }
    }
    // The elements of an array of resources take the place of the array.
    let mut order: Vec<usize> = (0..used_globals.len())
        .filter(|&g| used_globals[g])
        .collect();
    order.sort_by_key(|&g| module.globals[g].element.as_ref().map_or(g, |e| e.array));
    let mut global_map = vec![None; used_globals.len()];
    for (new, &old) in order.iter().enumerate() {
        global_map[old] = Some(new);
    }
    let mut next = 0;
    let function_map: Vec<Option<usize>> = used_functions
        .iter()
        .map(|&used| {
            let index = next;
            next += usize::from(used);
            used.then_some(index)
        })
        .collect();
    let remap = |e: &mut Expr| match &mut e.kind {
        ExprKind::Var(Root::Global(g)) => *g = global_map[*g].expect("used"),
        ExprKind::Call(callee, _) => *callee = function_map[*callee].expect("used"),
        _ => {}
    };
    let ir::Module {
        structs,
        globals,
        functions,
        entry,
        mut blocks,
        workgroup_size,
        interface,
    } = module;
    for block in &mut blocks {
        block.members.retain_mut(|m| {
            let new = global_map[m.global];
            m.global = new.unwrap_or(0);
            new.is_some()
        });
    }
    let mut globals: Vec<_> = globals.into_iter().map(Some).collect();
    let mut new_globals: Vec<ir::Global> =
        order.iter().filter_map(|&g| globals[g].take()).collect();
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
        blocks,
        workgroup_size,
        interface,
    }
}

/// Calls `f` on every operand of `e`, not on their operands.
pub(crate) fn children(e: &Expr, f: &mut dyn FnMut(&Expr)) {
    match &e.kind {
        ExprKind::Literal(_) | ExprKind::Var(_) => {}
        ExprKind::Field(x, _)
        | ExprKind::Swizzle(x, _)
        | ExprKind::Unary(_, x)
        | ExprKind::Convert(x)
        | ExprKind::Bitcast(x)
        | ExprKind::Splat(x)
        | ExprKind::Constant(x, _)
        | ExprKind::Address(x) => f(x),
        ExprKind::Index(a, b) | ExprKind::Binary(_, a, b) => {
            f(a);
            f(b);
        }
        ExprKind::Construct(list) | ExprKind::Builtin(_, list) => list.iter().for_each(f),
        ExprKind::Select {
            cond,
            accept,
            reject,
        } => {
            f(cond);
            f(accept);
            f(reject);
        }
        ExprKind::Call(_, args) => {
            for a in args {
                if let ir::Arg::Value(x) = a {
                    f(x);
                }
            }
        }
        ExprKind::Sample {
            sampler,
            coords,
            kind,
        } => {
            f(sampler);
            f(coords);
            match kind {
                ir::Sample::Plain => {}
                ir::Sample::Level(x) | ir::Sample::Bias(x) => f(x),
                ir::Sample::Grad(a, b) => {
                    f(a);
                    f(b);
                }
            }
        }
    }
}

/// Calls `f` on every expression in `e`, outermost first.
pub(crate) fn visit_expr(e: &Expr, f: &mut dyn FnMut(&Expr)) {
    f(e);
    children(e, &mut |x| visit_expr(x, f));
}

/// Calls `f` on every operand of `e`, not on their operands.
pub(crate) fn children_mut(e: &mut Expr, f: &mut dyn FnMut(&mut Expr)) {
    match &mut e.kind {
        ExprKind::Literal(_) | ExprKind::Var(_) => {}
        ExprKind::Field(x, _)
        | ExprKind::Swizzle(x, _)
        | ExprKind::Unary(_, x)
        | ExprKind::Convert(x)
        | ExprKind::Bitcast(x)
        | ExprKind::Splat(x)
        | ExprKind::Constant(x, _)
        | ExprKind::Address(x) => f(x),
        ExprKind::Index(a, b) | ExprKind::Binary(_, a, b) => {
            f(a);
            f(b);
        }
        ExprKind::Construct(list) | ExprKind::Builtin(_, list) => list.iter_mut().for_each(f),
        ExprKind::Select {
            cond,
            accept,
            reject,
        } => {
            f(cond);
            f(accept);
            f(reject);
        }
        ExprKind::Call(_, args) => {
            for a in args {
                if let ir::Arg::Value(x) = a {
                    f(x);
                }
            }
        }
        ExprKind::Sample {
            sampler,
            coords,
            kind,
        } => {
            f(sampler);
            f(coords);
            match kind {
                ir::Sample::Plain => {}
                ir::Sample::Level(x) | ir::Sample::Bias(x) => f(x),
                ir::Sample::Grad(a, b) => {
                    f(a);
                    f(b);
                }
            }
        }
    }
}

fn visit_expr_mut(e: &mut Expr, f: &dyn Fn(&mut Expr)) {
    f(e);
    children_mut(e, &mut |x| visit_expr_mut(x, f));
}

/// Calls `f` on every expression and `root` on every assigned root in a block.
pub(crate) fn visit_block(block: &[Stmt], f: &mut dyn FnMut(&Expr), root: &mut dyn FnMut(Root)) {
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
    walk_block_mut(block, &mut |e| visit_expr_mut(e, f), root);
}

/// Calls `f` on every expression in a block that is not part of another one.
fn walk_block_mut(block: &mut [Stmt], f: &mut dyn FnMut(&mut Expr), root: &dyn Fn(&mut Root)) {
    for s in block {
        match s {
            Stmt::Local { init, .. } => init.iter_mut().for_each(&mut *f),
            Stmt::Assign(place, value) => {
                root(&mut place.root);
                for a in &mut place.path {
                    if let ir::Access::Index(i) = a {
                        f(i);
                    }
                }
                f(value);
            }
            Stmt::Eval(e) => f(e),
            Stmt::If(c, a, b) => {
                f(c);
                walk_block_mut(a, f, root);
                walk_block_mut(b, f, root);
            }
            Stmt::Loop {
                body,
                continuing,
                break_if,
            } => {
                walk_block_mut(body, f, root);
                walk_block_mut(continuing, f, root);
                break_if.iter_mut().for_each(&mut *f);
            }
            Stmt::Switch(v, cases) => {
                f(v);
                for (_, b) in cases {
                    walk_block_mut(b, f, root);
                }
            }
            Stmt::Return(v) => v.iter_mut().for_each(&mut *f),
            Stmt::Block(b) => walk_block_mut(b, f, root),
            Stmt::Break | Stmt::Continue | Stmt::Discard => {}
        }
    }
}

/// Calls `f` on every expression in the module.
pub(crate) fn visit_module(module: &ir::Module, f: &mut dyn FnMut(&Expr)) {
    for g in &module.globals {
        for value in g.init.iter().chain(&g.entry_init) {
            visit_expr(value, f);
        }
    }
    for function in &module.functions {
        visit_block(&function.body, f, &mut |_| {});
    }
}

/// Replaces the scalar types that WGSL does not have.
fn erase_types(module: &mut ir::Module) {
    for s in &mut module.structs {
        s.fields.iter_mut().for_each(|f| f.ty.erase());
    }
    module.globals.iter_mut().for_each(|g| g.ty.erase());
    for f in &mut module.functions {
        f.ret.erase();
        f.locals.iter_mut().for_each(|l| l.ty.erase());
    }
    visit_module_mut(module, &|e| e.ty.erase());
}

/// Calls `f` on every expression in the module.
fn visit_module_mut(module: &mut ir::Module, f: &dyn Fn(&mut Expr)) {
    for g in &mut module.globals {
        for value in g.init.iter_mut().chain(&mut g.entry_init) {
            visit_expr_mut(value, f);
        }
    }
    for function in &mut module.functions {
        visit_block_mut(&mut function.body, f, &|_| {});
    }
}

/// The check of the entry point's inputs and outputs.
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

/// The globals with a value set at entry, in the order of the source, but each one after
/// the ones that its value reads, also through calls.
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
    let mut roots: Vec<usize> = (0..module.globals.len()).filter(|&g| late(g)).collect();
    roots.sort_by_key(|&g| module.globals[g].at);
    for root in roots {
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
            Type::Array(..) | Type::Resource(_) => types.extend(ty.element()),
            Type::Struct(s) if !used[s] => {
                used[s] = true;
                types.extend(module.structs[s].fields.iter().map(|f| f.ty.clone()));
            }
            _ => {}
        }
    }
    used
}

/// Makes a constant of each private global that nothing writes and that has a constant
/// value.
fn find_constants(module: &mut ir::Module) {
    let mut written = vec![false; module.globals.len()];
    for f in &module.functions {
        let mut roots = Vec::new();
        let mut address = |e: &Expr| {
            if let ExprKind::Address(x) = &e.kind {
                visit_expr(x, &mut |x| {
                    if let ExprKind::Var(root) = x.kind {
                        roots.push(root);
                    }
                });
            }
        };
        visit_block(&f.body, &mut address, &mut |_| {});
        visit_block(&f.body, &mut |_| {}, &mut |root| roots.push(root));
        for root in roots {
            if let Root::Global(g) = root {
                written[g] = true;
            }
        }
    }
    for g in 0..module.globals.len() {
        let global = &module.globals[g];
        if global.space != Space::Private || global.builtin.is_some() || written[g] {
            continue;
        }
        let value = global.init.as_ref().or(global.entry_init.as_ref());
        if value.is_some_and(|v| is_const_expr(v, &module.globals)) {
            let global = &mut module.globals[g];
            global.space = Space::Const;
            global.init = global.init.take().or(global.entry_init.take());
        }
    }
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
            retain_stmts(&mut f.body, &mut |s| match s {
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
        }
    }
}

/// Removes the statements that `keep` does not want from `block` and the blocks in it.
fn retain_stmts(block: &mut ir::Block, keep: &mut dyn FnMut(&Stmt) -> bool) {
    block.retain(|s| keep(s));
    for s in block {
        match s {
            Stmt::If(_, a, b) => {
                retain_stmts(a, keep);
                retain_stmts(b, keep);
            }
            Stmt::Loop {
                body, continuing, ..
            } => {
                retain_stmts(body, keep);
                retain_stmts(continuing, keep);
            }
            Stmt::Switch(_, cases) => cases.iter_mut().for_each(|(_, b)| retain_stmts(b, keep)),
            Stmt::Block(b) => retain_stmts(b, keep),
            _ => {}
        }
    }
}

pub(crate) fn has_call(e: &Expr) -> bool {
    let mut found = false;
    visit_expr(e, &mut |e| found |= matches!(e.kind, ExprKind::Call(..)));
    found
}
