//! The pass between the analysis and the printer: from HLSL memory and resources to the
//! ones of WGSL.
//!
//! The members of each constant buffer become the fields of one struct at the offsets
//! that the host expects, every value in a buffer takes a form that WGSL can store,
//! and a Direct3D 9 sampler becomes a texture and a sampler. Reads and writes convert
//! between the stored form and the type of the program.

mod access;
pub(crate) mod layout;
mod repr;
mod resources;

use std::collections::HashMap;
use std::rc::Rc;

use wgslift_syntax::{Diagnostic, FileId, Span};

use crate::ir::{
    Access, BinaryOp, Block, BlockKind, Expr, ExprKind, Function, Global, Local, Module, Place,
    Root, Sample, Space, Stmt, StructDef, UnaryOp, UniformBlock,
};
use crate::reflection::{
    Binding, BindingKind, LayoutType, Member, Register, SampleType, SamplerType, TextureDimension,
    TextureFormat,
};
use crate::sema::children_mut;
use crate::types::{
    Resource, SamplerDim, Scalar, Texture, TextureKind, TextureShape, Type, round_up,
};

use access::Cell;
use layout::{Layout, Placer, Rule};
use repr::{Part, Planner, Repr};
use resources::{Usage, pick};

/// What a global of the analyzed module becomes.
#[derive(Clone)]
enum New {
    /// The global with this index.
    Global(usize),
    /// A value in memory.
    Memory(Box<Cell>),
    /// A texture and a sampler.
    Combined(usize, usize),
}

struct Lower {
    structs: Vec<StructDef>,
    globals: Vec<Global>,
    /// What each global of the analyzed module becomes.
    new: Vec<New>,
    bindings: Vec<Binding>,
    group: u32,
    /// The locals of the current function.
    locals: Vec<Local>,
    /// Where the current function was declared.
    span: Span,
    /// The functions that read values from memory, by what they read.
    readers: HashMap<String, usize>,
    new_functions: Vec<Function>,
    /// The counters of the buffers.
    counters: HashMap<usize, usize>,
    /// Checks each index into a resource.
    bounds_checks: bool,
    nan_differs: bool,
    dxc: bool,
    /// The formats that the host gives to storage textures.
    formats: Vec<(String, TextureFormat)>,
    diagnostics: Vec<Diagnostic>,
    /// The index of the first of `new_functions`.
    first_reader: usize,
}

/// Settings for the pass.
pub(crate) struct LowerOptions {
    /// The bind group of every resource.
    pub group: u32,
    /// Give 0 for a read outside of a resource, and drop a write there.
    pub bounds_checks: bool,
    /// Make `!=` true for a NaN. WGSL compilers give false, but false for `==` as well.
    pub nan_differs: bool,
    /// Place the members of constant buffers as DXC does, and not as FXC.
    pub dxc: bool,
    /// The formats of storage textures, by name.
    pub formats: Vec<(String, TextureFormat)>,
}

/// Lowers `module` and reports its bindings.
pub(crate) fn lower(
    module: Module,
    options: LowerOptions,
    diagnostics: &mut Vec<Diagnostic>,
) -> (Module, Vec<Binding>) {
    let usage = resources::usage(&module);
    let mut lower = Lower {
        structs: module.structs,
        globals: Vec::new(),
        new: Vec::new(),
        bindings: Vec::new(),
        group: options.group,
        locals: Vec::new(),
        span: Span::new(FileId(0), 0, 0),
        readers: HashMap::new(),
        new_functions: Vec::new(),
        counters: HashMap::new(),
        bounds_checks: options.bounds_checks,
        nan_differs: options.nan_differs,
        dxc: options.dxc,
        formats: options.formats,
        diagnostics: Vec::new(),
        first_reader: module.functions.len(),
    };
    lower.declare(module.globals, &module.blocks, &usage);
    for g in 0..lower.globals.len() {
        let global = &mut lower.globals[g];
        let mut values = [global.init.take(), global.entry_init.take()];
        for value in values.iter_mut().flatten() {
            lower.expr(value);
        }
        [lower.globals[g].init, lower.globals[g].entry_init] = values;
    }
    let mut functions = module.functions;
    for f in &mut functions {
        lower.span = f.span;
        lower.locals = std::mem::take(&mut f.locals);
        lower.block(&mut f.body);
        f.locals = std::mem::take(&mut lower.locals);
    }
    functions.append(&mut lower.new_functions);
    diagnostics.append(&mut lower.diagnostics);
    let module = Module {
        structs: lower.structs,
        globals: lower.globals,
        functions,
        entry: module.entry,
        blocks: Vec::new(),
        workgroup_size: module.workgroup_size,
        interface: module.interface,
    };
    (module, lower.bindings)
}

impl Lower {
    /// Makes the new globals and their bindings.
    fn declare(&mut self, globals: Vec<Global>, blocks: &[UniformBlock], usage: &[Usage]) {
        let mut members = HashMap::new();
        let mut planner = Planner::default();
        for block in blocks.iter().filter(|b| !b.members.is_empty()) {
            self.declare_block(block, &globals, &mut planner, &mut members);
        }
        for (i, g) in globals.into_iter().enumerate() {
            let new = match (members.remove(&i), &g.ty) {
                (Some(cell), _) => New::Memory(Box::new(cell)),
                (None, Type::Sampler(dim)) => self.declare_combined(&g, *dim),
                (None, Type::Resource(_)) => self.declare_resource(g, &usage[i], &mut planner),
                _ if g.space == Space::Workgroup => self.declare_shared(g, &usage[i], &mut planner),
                _ => {
                    self.globals.push(g);
                    New::Global(self.globals.len() - 1)
                }
            };
            self.new.push(new);
        }
    }

    /// Makes the uniform buffer of a block, and adds where each member lies to `cells`.
    fn declare_block(
        &mut self,
        block: &UniformBlock,
        globals: &[Global],
        planner: &mut Planner,
        cells: &mut HashMap<usize, Cell>,
    ) {
        let rule = match block.kind {
            BlockKind::Merged => Rule::Wgsl,
            BlockKind::Buffer | BlockKind::Object => Rule::Registers { dxc: self.dxc },
        };
        let mut placer = Placer::new(rule, false);
        let members = block.members.iter().map(|m| (m, &globals[m.global]));
        let mut placed: Vec<(String, u32, Layout)> = members
            .clone()
            .map(|(m, g)| {
                let layout = Layout::of(&g.ty, g.column_major, rule, &self.structs);
                (g.name.clone(), m.offset.unwrap_or(0), layout)
            })
            .collect();
        // The members without an offset go after the ones that have one.
        for (m, (_, offset, layout)) in block.members.iter().zip(&placed) {
            if m.offset.is_some() {
                placer.place_at(*offset, layout);
            }
        }
        for (m, (_, offset, layout)) in block.members.iter().zip(&mut placed) {
            if let Some(minimum) = m.minimum {
                placer.precision(minimum);
            }
            if m.offset.is_none() {
                *offset = placer.place(layout);
            }
        }
        if block.name != UniformBlock::GLOBALS {
            let mut order: Vec<_> = members.clone().map(|(_, g)| g).zip(&placed).collect();
            order.sort_by_key(|(_, (_, offset, _))| *offset);
            for pair in order.windows(2) {
                let [(_, (first, start, layout)), (global, (second, offset, _))] = pair else {
                    unreachable!("two members");
                };
                if *offset < start + layout.size {
                    let message = format!("`{first}` and `{second}` overlap in `{}`", block.name);
                    self.diagnostics
                        .push(Diagnostic::error(global.span, message));
                }
            }
        }
        let size = round_up(placer.end.max(1), 16);
        let reflected = members.clone().zip(&placed);
        let mut reflected: Vec<Member> = reflected
            .map(|((m, g), (name, offset, layout))| Member {
                name: name.clone(),
                offset: *offset,
                register: g.register,
                default: m.default.as_ref().map(|components| {
                    let mut bytes = vec![0; layout.size as usize];
                    layout.write(&mut components.iter().copied(), &mut bytes);
                    bytes
                }),
                layout: layout.reflect(&self.structs),
            })
            .collect();
        let (name, struct_name) = match block.name.as_str() {
            UniformBlock::GLOBALS => ("uniforms".to_string(), "Uniforms".to_string()),
            name => (name.to_string(), format!("{name}_buffer")),
        };
        if block.kind == BlockKind::Object
            && let LayoutType::Struct { members, .. } = &mut reflected[0].layout.ty
        {
            reflected = std::mem::take(members);
        }
        let whole = (block.kind == BlockKind::Object)
            .then(|| planner.object(&placed[0].2, &mut self.structs))
            .flatten();
        let (ty, parts) = match whole {
            Some((ty, repr)) => (ty, Rc::from([Part { field: None, repr }])),
            None => planner.block(struct_name, &placed, &mut self.structs),
        };
        let kind = BindingKind::UniformBuffer {
            size,
            members: reflected,
        };
        let span = globals[block.members[0].global].span;
        let buffer = Global {
            vulkan: block.vulkan,
            automatic: block.automatic,
            ..Global::new(name, ty.clone(), Space::Uniform, span)
        };
        let buffer = self.bind(buffer, block.name.clone(), block.register, kind);
        let buffer = Expr::var(Root::Global(buffer), ty);
        for ((m, g), part) in members.zip(&*parts) {
            let expr = match part.field {
                Some(f) => self.member(buffer.clone(), f),
                None => buffer.clone(),
            };
            cells.insert(m.global, Cell::new(expr, g.ty.clone(), part.repr.clone()));
        }
    }

    /// Makes the texture and the sampler of a Direct3D 9 sampler.
    fn declare_combined(&mut self, g: &Global, dim: SamplerDim) -> New {
        let (shape, dimension) = match dim {
            SamplerDim::D1 => (TextureShape::D1, TextureDimension::D1),
            SamplerDim::D3 => (TextureShape::D3, TextureDimension::D3),
            SamplerDim::Cube => (TextureShape::Cube, TextureDimension::Cube),
            SamplerDim::D2 | SamplerDim::Any => (TextureShape::D2, TextureDimension::D2),
        };
        let texture = Resource::Texture(Texture {
            shape,
            array: false,
            multisampled: false,
            kind: TextureKind::Sampled,
            texel: Type::Vector(Scalar::Float, 4),
        });
        let sampler = Resource::Sampler { comparison: false };
        let mut part = |suffix: &str, resource, kind| {
            let ty = Type::Resource(Box::new(resource));
            let global = Global {
                vulkan: g.vulkan,
                automatic: g.automatic,
                element: g.element.clone(),
                ..Global::new(format!("{}_{suffix}", g.name), ty, Space::Resource, g.span)
            };
            self.bind(global, g.name.clone(), g.register, kind)
        };
        New::Combined(
            part(
                "texture",
                texture,
                BindingKind::Texture {
                    dimension,
                    sample_type: SampleType::Float,
                    multisampled: false,
                },
            ),
            part(
                "sampler",
                sampler,
                BindingKind::Sampler {
                    sampler_type: SamplerType::Filtering,
                },
            ),
        )
    }

    /// Adds `global` with the next binding.
    fn bind(
        &mut self,
        mut global: Global,
        name: String,
        register: Option<Register>,
        kind: BindingKind,
    ) -> usize {
        let binding = self.bindings.len() as u32;
        global.binding = Some((self.group, binding));
        let element = global.element.as_ref();
        self.bindings.push(Binding {
            name: element.map_or(name, |e| e.name.clone()),
            array_index: element.map(|e| e.index),
            group: self.group,
            binding,
            register,
            kind,
        });
        self.globals.push(global);
        self.globals.len() - 1
    }

    /// Field `f` of the struct value `base`.
    fn member(&self, base: Expr, f: usize) -> Expr {
        let Type::Struct(s) = base.ty else {
            unreachable!("a struct");
        };
        Expr {
            ty: self.structs[s].fields[f].ty.clone(),
            kind: ExprKind::Field(Box::new(base), f),
        }
    }

    fn block(&mut self, block: &mut Block) {
        for mut stmt in std::mem::take(block) {
            stmt = match stmt {
                Stmt::Eval(e) if is_atomic(&e) => {
                    self.atomic(e, None, block);
                    continue;
                }
                Stmt::Local { id, init: Some(e) } if is_atomic(&e) => {
                    self.atomic(e, Some(id), block);
                    continue;
                }
                stmt => stmt,
            };
            match &mut stmt {
                Stmt::Local { init, .. } => init.iter_mut().for_each(|e| self.expr(e)),
                Stmt::Assign(place, value) => {
                    self.expr(value);
                    let cell = self.place(place, &value.ty);
                    if let Root::Global(g) = place.root
                        && cell.is_none()
                        && matches!(self.globals[g].ty.resource(), Some(Resource::Texture(_)))
                    {
                        let Stmt::Assign(place, value) = stmt else {
                            unreachable!("an assignment");
                        };
                        self.store_texel(place, value, block);
                        continue;
                    }
                    if let Some(cell) = cell {
                        let Stmt::Assign(_, value) = stmt else {
                            unreachable!("an assignment");
                        };
                        let cell = self.pin(cell, std::slice::from_ref(&value), block);
                        self.write(&cell, value, block);
                        continue;
                    }
                }
                Stmt::Eval(e) => self.expr(e),
                Stmt::If(cond, a, b) => {
                    self.expr(cond);
                    self.block(a);
                    self.block(b);
                }
                Stmt::Loop {
                    body,
                    continuing,
                    break_if,
                } => {
                    self.block(body);
                    self.block(continuing);
                    break_if.iter_mut().for_each(|e| self.expr(e));
                }
                Stmt::Switch(value, cases) => {
                    self.expr(value);
                    cases.iter_mut().for_each(|(_, b)| self.block(b));
                }
                Stmt::Return(value) => value.iter_mut().for_each(|e| self.expr(e)),
                Stmt::Block(b) => self.block(b),
                Stmt::Break | Stmt::Continue | Stmt::Discard => {}
            }
            block.push(stmt);
        }
    }

    /// Lowers the indexes in `place`, and gives the value of type `ty` in memory that it
    /// names.
    fn place(&mut self, place: &mut Place, ty: &Type) -> Option<Cell> {
        for access in &mut place.path {
            if let Access::Index(i) = access {
                self.expr(i);
            }
        }
        let Root::Global(g) = &mut place.root else {
            return None;
        };
        match self.new[*g].clone() {
            New::Global(new) => {
                *g = new;
                None
            }
            New::Memory(cell) => {
                let path = std::mem::take(&mut place.path).into_iter();
                Some(path.fold(*cell, |cell, access| match access {
                    Access::Field(f) => self.field(&cell, f),
                    Access::Index(i) if matches!(cell.repr, Repr::Bytes(_)) => {
                        cell.bytes(i, ty.clone(), &self.structs)
                    }
                    Access::Index(i) => cell.index(i),
                    Access::Component(c) => cell.index(Expr::int(i32::from(c))),
                }))
            }
            New::Combined(..) => unreachable!("a sampler is not written"),
        }
    }

    fn expr(&mut self, e: &mut Expr) {
        if let ExprKind::Swizzle(x, comps) = &mut e.kind {
            let comps = std::mem::take(comps);
            match self.cell(x) {
                Some(cell) => *e = self.read_components(&cell, &comps),
                None => {
                    let samples = matches!(x.kind, ExprKind::Builtin(..));
                    self.expr(x);
                    match samples && matches!(x.kind, ExprKind::Construct(_)) {
                        true => *e = pick((**x).clone(), &comps),
                        false => e.kind = ExprKind::Swizzle(x.clone(), comps),
                    }
                }
            }
            return;
        }
        if let Some(cell) = self.cell(e) {
            *e = self.read(&cell);
            return;
        }
        if let ExprKind::Builtin("arrayLength", args) = &mut e.kind
            && let ExprKind::Address(buffer) = &mut args[0].kind
        {
            **buffer = self.cell(buffer).expect("a buffer").expr;
            return;
        }
        if let ExprKind::Sample { .. } = e.kind {
            return self.sample(e);
        }
        children_mut(e, &mut |x| self.expr(x));
        match &mut e.kind {
            ExprKind::Builtin(name, _) if name.starts_with("texture") => self.texture_call(e),
            ExprKind::Index(x, position)
                if matches!(x.ty.resource(), Some(Resource::Texture(_))) =>
            {
                let ExprKind::Var(Root::Global(g)) = x.kind else {
                    unreachable!("a texture variable");
                };
                let texture = Expr::var(Root::Global(g), self.globals[g].ty.clone());
                let Some(Resource::Texture(t)) = texture.ty.resource().cloned() else {
                    unreachable!("a texture");
                };
                *e = self.load(texture, &t, (**position).clone(), None);
            }
            ExprKind::Var(Root::Global(g)) => match self.new[*g] {
                New::Global(new) => *g = new,
                _ => unreachable!("read as memory or sampled"),
            },
            ExprKind::Binary(op @ BinaryOp::Ne, a, _)
                if self.nan_differs && a.ty.scalar() == Some(Scalar::Float) =>
            {
                *op = BinaryOp::Eq;
                let ty = e.ty.clone();
                let equal = std::mem::replace(e, Expr::bool(false));
                e.kind = ExprKind::Unary(UnaryOp::Not, Box::new(equal));
                e.ty = ty;
            }
            ExprKind::Unary(UnaryOp::Not, x) => {
                if let ExprKind::Unary(UnaryOp::Not, x) = &mut x.kind {
                    *e = std::mem::replace(x, Expr::bool(false));
                }
            }
            ExprKind::Binary(BinaryOp::MatMul, a, b) => {
                // `transpose(m) * v` is `v * m`.
                let whole = |x: &Expr| match &x.kind {
                    ExprKind::Builtin("transpose", args) => Some(args[0].clone()),
                    _ => None,
                };
                let vector = |x: &Expr| matches!(x.ty, Type::Vector(..));
                let (ma, mb) = (whole(a), whole(b));
                match (ma, mb) {
                    (Some(m), _) if vector(b) => **a = std::mem::replace(&mut **b, m),
                    (_, Some(m)) if vector(a) => **b = std::mem::replace(&mut **a, m),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// The value in memory that `e` reads, when it is a path to one.
    fn cell(&mut self, e: &mut Expr) -> Option<Cell> {
        match &mut e.kind {
            ExprKind::Var(Root::Global(g)) => match &self.new[*g] {
                New::Memory(cell) => Some((**cell).clone()),
                _ => None,
            },
            ExprKind::Field(x, f) => {
                let cell = self.cell(x)?;
                Some(self.field(&cell, *f))
            }
            ExprKind::Swizzle(x, comps) => match comps.as_slice() {
                [c] => Some(self.cell(x)?.index(Expr::int(i32::from(*c)))),
                _ => None,
            },
            ExprKind::Index(x, i) => {
                let mut lowered = x.clone();
                let cell = self.cell(&mut lowered)?;
                if cell.shares_registers() && !matches!(i.kind, ExprKind::Literal(_)) {
                    return None;
                }
                *x = lowered;
                self.expr(i);
                let index = (**i).clone();
                Some(match cell.repr {
                    Repr::Bytes(_) => cell.bytes(index, e.ty.clone(), &self.structs),
                    _ => cell.index(index),
                })
            }
            _ => None,
        }
    }

    /// Lowers a sample through a Direct3D 9 sampler.
    fn sample(&mut self, e: &mut Expr) {
        let ExprKind::Sample {
            sampler,
            coords,
            kind,
        } = &mut e.kind
        else {
            return;
        };
        let ExprKind::Var(Root::Global(global)) = sampler.kind else {
            unreachable!("a sampler variable");
        };
        let New::Combined(texture, sampler) = self.new[global] else {
            unreachable!("a sampler");
        };
        self.expr(coords);
        match kind {
            Sample::Plain => {}
            Sample::Level(x) | Sample::Bias(x) => self.expr(x),
            Sample::Grad(a, b) => {
                self.expr(a);
                self.expr(b);
            }
        }
        let var = |g: usize| Expr::var(Root::Global(g), self.globals[g].ty.clone());
        let mut args = vec![var(texture), var(sampler), (**coords).clone()];
        let one_d = matches!(coords.ty, Type::Scalar(_));
        let name = match std::mem::replace(kind, Sample::Plain) {
            // A 1D texture has no mip levels, so a bias or gradients change nothing.
            Sample::Bias(_) if one_d => "textureSample",
            Sample::Grad(..) if one_d => {
                args.push(Expr::float(0.0));
                "textureSampleLevel"
            }
            Sample::Plain => "textureSample",
            Sample::Level(level) => {
                args.push(*level);
                "textureSampleLevel"
            }
            Sample::Bias(bias) => {
                args.push(*bias);
                "textureSampleBias"
            }
            Sample::Grad(dx, dy) => {
                args.extend([*dx, *dy]);
                "textureSampleGrad"
            }
        };
        e.kind = ExprKind::Builtin(name, args);
    }
}

/// `e` is an atomic operation.
fn is_atomic(e: &Expr) -> bool {
    matches!(e.kind, ExprKind::Builtin(name, _)
        if name.starts_with("atomic") || name == "compareExchange")
}

/// True when the type holds nothing that a buffer stores.
fn is_empty(ty: &Type, structs: &[StructDef]) -> bool {
    crate::sema::component_count(ty, structs) == 0
}

/// The parts of a value that needs no conversion.
fn plain_part(field: usize) -> repr::Part {
    repr::Part {
        field: Some(field),
        repr: Repr::Plain,
    }
}
