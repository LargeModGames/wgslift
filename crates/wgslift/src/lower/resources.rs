//! The WGSL form of textures, samplers and buffers.
//!
//! Direct3D gives 0 for a read outside of a resource and drops a write there. WGSL can
//! give or change any element instead, so each access checks its position first.

use std::rc::Rc;

use wgslift_syntax::Diagnostic;

use super::access::{Cell, from_bits, is_cheap};
use super::layout::{Layout, Rule};
use super::repr::{Atomics, Planner, Repr, Step};
use super::{Lower, New};
use crate::ir::{
    Access, Arg, BinaryOp, Expr, ExprKind, Global, Literal, Local, Module, Place, Root, Space, Stmt,
};
use crate::needs::storage_feature;
use crate::reflection::{
    BindingKind, SampleType, SamplerType, StorageAccess, TextureDimension, TextureFormat,
};
use crate::sema::{has_call, visit_module, zero};
use crate::types::{
    BufferKind, Resource, Scalar, Texture, TextureKind, TextureShape, Type, round_up,
};

/// What the program does with a resource or a `groupshared` variable.
#[derive(Debug, Clone, Default)]
pub(super) struct Usage {
    /// It compares the texels of the texture.
    compared: bool,
    /// It samples the texture, not only loads it.
    sampled: bool,
    read: bool,
    written: bool,
    /// It is a sampler of a texture that WebGPU cannot filter.
    unfiltered: bool,
    /// It uses the counter of the buffer.
    counted: bool,
    /// The parts with atomic operations.
    atomics: Atomics,
}

/// The variable at the start of the path `e`, with the steps to the part that it names.
fn path(e: &Expr) -> Option<(usize, Vec<Step>)> {
    match &e.kind {
        ExprKind::Var(Root::Global(g)) => Some((*g, Vec::new())),
        ExprKind::Field(x, f) => {
            let (g, mut steps) = path(x)?;
            steps.push(Step::Field(*f));
            Some((g, steps))
        }
        ExprKind::Index(x, _) | ExprKind::Swizzle(x, _) => {
            let (g, mut steps) = path(x)?;
            steps.push(Step::Element);
            Some((g, steps))
        }
        _ => None,
    }
}

/// What `module` does with each of its globals.
pub(super) fn usage(module: &Module) -> Vec<Usage> {
    let mut usage = vec![Usage::default(); module.globals.len()];
    let mut pairs = Vec::new();
    visit_module(module, &mut |e| match &e.kind {
        ExprKind::Builtin(name, args) if name.starts_with("texture") => {
            let (mut texture, mut sampler) = (None, None);
            for arg in args {
                match (arg.ty.resource(), &arg.kind) {
                    (Some(Resource::Texture(t)), ExprKind::Var(Root::Global(g))) => {
                        texture = Some((*g, t.texel.scalar()));
                    }
                    (Some(Resource::Sampler { .. }), ExprKind::Var(Root::Global(g))) => {
                        sampler = Some(*g);
                    }
                    _ => {}
                }
            }
            if let Some((g, _)) = texture {
                usage[g].compared |= name.contains("Compare");
                usage[g].sampled |= name.contains("Sample") || name.contains("Gather");
            }
            pairs.extend(texture.zip(sampler));
        }
        ExprKind::Builtin("counter", args) => {
            if let ExprKind::Var(Root::Global(g)) = args[0].kind {
                usage[g].counted = true;
            }
        }
        ExprKind::Builtin(name, args)
            if name.starts_with("atomic") || *name == "compareExchange" =>
        {
            if let ExprKind::Address(part) = &args[0].kind
                && let Some((g, steps)) = path(part)
            {
                usage[g].atomics.insert(steps);
            }
        }
        ExprKind::Index(x, _) => {
            if let ExprKind::Var(Root::Global(g)) = x.kind {
                usage[g].read = true;
            }
        }
        _ => {}
    });
    for ((texture, scalar), sampler) in pairs {
        let integers = matches!(scalar, Some(Scalar::Int | Scalar::Uint));
        usage[sampler].unfiltered |= usage[texture].compared || integers;
    }
    for f in &module.functions {
        crate::sema::visit_block(&f.body, &mut |_| {}, &mut |root| {
            if let Root::Global(g) = root {
                usage[g].written = true;
            }
        });
    }
    usage
}

/// The formats with which WebGPU lets a shader read and write a texture.
const READ_WRITE: [TextureFormat; 18] = [
    TextureFormat::R32Float,
    TextureFormat::R32Sint,
    TextureFormat::R32Uint,
    TextureFormat::R8Unorm,
    TextureFormat::R8Uint,
    TextureFormat::R8Sint,
    TextureFormat::R16Uint,
    TextureFormat::R16Sint,
    TextureFormat::R16Float,
    TextureFormat::Rgba8Unorm,
    TextureFormat::Rgba8Uint,
    TextureFormat::Rgba8Sint,
    TextureFormat::Rgba16Uint,
    TextureFormat::Rgba16Sint,
    TextureFormat::Rgba16Float,
    TextureFormat::Rgba32Uint,
    TextureFormat::Rgba32Sint,
    TextureFormat::Rgba32Float,
];

/// A format that holds a texel of type `ty` exactly.
fn default_format(ty: &Type, access: StorageAccess) -> TextureFormat {
    use TextureFormat as F;
    let size = match ty.size() {
        // WebGPU cannot read and write a format with two components of 32 bits.
        Some(1) => 1,
        Some(2) if access != StorageAccess::ReadWrite => 2,
        _ => 4,
    };
    match (ty.scalar(), size) {
        (Some(Scalar::Int), 1) => F::R32Sint,
        (Some(Scalar::Int), 2) => F::Rg32Sint,
        (Some(Scalar::Int), _) => F::Rgba32Sint,
        (Some(Scalar::Uint), 1) => F::R32Uint,
        (Some(Scalar::Uint), 2) => F::Rg32Uint,
        (Some(Scalar::Uint), _) => F::Rgba32Uint,
        (_, 1) => F::R32Float,
        (_, 2) => F::Rg32Float,
        _ => F::Rgba32Float,
    }
}

/// The component type of the values of `format`.
fn format_scalar(format: TextureFormat) -> Scalar {
    let name = format.name();
    if name.ends_with("sint") {
        Scalar::Int
    } else if name.ends_with("uint") {
        Scalar::Uint
    } else {
        Scalar::Float
    }
}

/// The 4 components that a store of `value` gives a texel.
fn whole_texel(value: Expr) -> Expr {
    let scalar = value.ty.scalar().unwrap_or(Scalar::Float);
    let size = value.ty.size().unwrap_or(4);
    let ty = Type::Vector(scalar, 4);
    if size == 4 {
        return value;
    }
    let number = |n: i32| Expr {
        kind: ExprKind::Literal(match scalar {
            Scalar::Int => Literal::Int(n),
            Scalar::Uint => Literal::Uint(n as u32),
            _ => Literal::Float(n as f32),
        }),
        ty: Type::Scalar(scalar),
    };
    let rest = (size..4).map(|i| number(i32::from(i == 3)));
    Expr::construct([value].into_iter().chain(rest).collect(), ty)
}

/// Components `comps` of `value`, without the parts of a constructor that they skip.
pub(super) fn pick(value: Expr, comps: &[u8]) -> Expr {
    if let ExprKind::Construct(parts) = &value.kind
        && parts.len() == value.ty.size().map_or(0, usize::from)
    {
        let mut picked: Vec<Expr> = comps
            .iter()
            .map(|c| parts[usize::from(*c)].clone())
            .collect();
        if let [_] = comps {
            return picked.remove(0);
        }
        if picked.iter().all(is_cheap) {
            let scalar = value.ty.scalar().unwrap_or(Scalar::Float);
            return Expr::construct(picked, Type::vector(scalar, comps.len() as u8));
        }
    }
    value.swizzle(comps.to_vec())
}

impl Lower {
    /// Makes the global and the binding of the resource object `g`.
    pub(super) fn declare_resource(
        &mut self,
        mut g: Global,
        usage: &Usage,
        planner: &mut Planner,
    ) -> New {
        let Type::Resource(resource) = g.ty.clone() else {
            unreachable!("a resource");
        };
        let (name, register) = (g.name.clone(), g.register);
        match *resource {
            Resource::Sampler { comparison } => {
                let sampler_type = match comparison {
                    true => SamplerType::Comparison,
                    false if usage.unfiltered => SamplerType::NonFiltering,
                    false => SamplerType::Filtering,
                };
                let kind = BindingKind::Sampler { sampler_type };
                New::Global(self.bind(g, name, register, kind))
            }
            Resource::Texture(t) => {
                let (texture, kind) = self.texture(&g, t, usage);
                g.ty = Type::Resource(Box::new(Resource::Texture(texture)));
                New::Global(self.bind(g, name, register, kind))
            }
            Resource::Buffer {
                kind,
                element,
                column_major,
                writable,
            } => {
                let layout = Layout::of(&element, column_major, Rule::Tight, &self.structs);
                let stride = round_up(layout.size, layout.align);
                let reflected = layout.reflect(&self.structs);
                let ty = g.ty.clone();
                let (stored, repr) = if kind == BufferKind::Bytes {
                    match usage.atomics.is_empty() {
                        true => (Type::UINT, Repr::Plain),
                        false => (Type::Atomic(Scalar::Uint), Repr::Atomic),
                    }
                } else {
                    let mut path = vec![Step::Element];
                    let limit = super::repr::alignment_of(stride);
                    let stored = planner.storage(
                        &layout,
                        limit,
                        &mut path,
                        &usage.atomics,
                        &mut self.structs,
                    );
                    (stored.ty, stored.repr)
                };
                g.ty = Type::Resource(Box::new(Resource::Buffer {
                    kind,
                    element: stored,
                    column_major,
                    writable,
                }));
                let var = g.ty.clone();
                let (span, element) = (g.span, g.element.clone());
                let binding = BindingKind::StorageBuffer {
                    writable,
                    stride,
                    element: reflected,
                };
                let global = self.bind(g, name.clone(), register, binding);
                if usage.counted {
                    let counter = Type::Atomic(Scalar::Uint);
                    let label = format!("{name}_counter");
                    let counter = Global {
                        element,
                        ..Global::new(label, counter, Space::Resource, span)
                    };
                    let counter = self.bind(counter, name, None, BindingKind::Counter);
                    self.counters.insert(global, counter);
                }
                let expr = Expr::var(Root::Global(global), var);
                let repr = match repr {
                    _ if kind == BufferKind::Bytes => Repr::Bytes(Rc::new(repr)),
                    Repr::Plain => Repr::Plain,
                    repr => Repr::Array(Rc::new(repr)),
                };
                New::Memory(Box::new(Cell::new(expr, ty, repr)))
            }
        }
    }

    /// The WGSL texture for `t`, and its binding.
    fn texture(&mut self, g: &Global, mut t: Texture, usage: &Usage) -> (Texture, BindingKind) {
        use TextureShape as S;
        let dimension = match (t.shape, t.array) {
            (S::D1, false) => TextureDimension::D1,
            (S::D2, false) => TextureDimension::D2,
            (S::D1 | S::D2, true) => TextureDimension::D2Array,
            (S::D3, _) => TextureDimension::D3,
            (S::Cube, false) => TextureDimension::Cube,
            (S::Cube, true) => TextureDimension::CubeArray,
        };
        if t.writable() {
            let hlsl_name = g.element.as_ref().map_or(&g.name, |e| &e.name);
            let named = self.formats.iter().find(|(name, _)| name == hlsl_name);
            let access = match (usage.read, usage.written) {
                (true, true) => StorageAccess::ReadWrite,
                (true, false) => StorageAccess::Read,
                _ => StorageAccess::Write,
            };
            let mut format = named
                .map(|(_, f)| *f)
                .or(g.format)
                .unwrap_or_else(|| default_format(&t.texel, access));
            if t.texel.scalar() != Some(format_scalar(format)) {
                let message = format!(
                    "the format {} of `{}` does not hold values of its type",
                    format.name(),
                    g.name
                );
                self.diagnostics.push(Diagnostic::error(g.span, message));
                format = default_format(&t.texel, access);
            }
            if access == StorageAccess::ReadWrite && !READ_WRITE.contains(&format) {
                let message = format!(
                    "`{}` is read and written, which WebGPU does not allow with the format {}; \
                     choose one such as rgba32float",
                    g.name,
                    format.name()
                );
                self.diagnostics
                    .push(Diagnostic::unsupported(g.span, message));
            } else if let Some(feature) = storage_feature(format, access) {
                let use_ = match access {
                    StorageAccess::ReadWrite => "is read and written with",
                    _ => "has",
                };
                let message = format!(
                    "`{}` {use_} the format {}, which needs the WebGPU feature `{}`",
                    g.name,
                    format.name(),
                    feature.name()
                );
                self.diagnostics.push(Diagnostic::warning(g.span, message));
            }
            t.kind = TextureKind::Storage(Some((format, access)));
            let kind = BindingKind::StorageTexture {
                dimension,
                format,
                access,
            };
            return (t, kind);
        }
        if usage.compared {
            t.kind = TextureKind::Depth;
        }
        let sample_type = match t.texel.scalar() {
            _ if usage.compared => SampleType::Depth,
            Some(Scalar::Int) => SampleType::Sint,
            Some(Scalar::Uint) => SampleType::Uint,
            // WebGPU has no filterable multisampled texture.
            _ if usage.sampled && !t.multisampled => SampleType::Float,
            _ => SampleType::UnfilterableFloat,
        };
        let multisampled = t.multisampled;
        let kind = BindingKind::Texture {
            dimension,
            sample_type,
            multisampled,
        };
        (t, kind)
    }

    /// Makes the global of a `groupshared` variable.
    pub(super) fn declare_shared(
        &mut self,
        mut g: Global,
        usage: &Usage,
        planner: &mut Planner,
    ) -> New {
        if usage.atomics.is_empty() {
            self.globals.push(g);
            return New::Global(self.globals.len() - 1);
        }
        let ty = g.ty.clone();
        let mut path = Vec::new();
        let (stored, repr) = planner.workgroup(&ty, &mut path, &usage.atomics, &mut self.structs);
        g.ty = stored.clone();
        self.globals.push(g);
        let expr = Expr::var(Root::Global(self.globals.len() - 1), stored);
        New::Memory(Box::new(Cell::new(expr, ty, repr)))
    }

    /// The texture that `e` names, when it is one.
    fn texture_of(&self, e: &Expr) -> Option<(usize, Texture)> {
        let ExprKind::Var(Root::Global(g)) = e.kind else {
            return None;
        };
        match self.globals[g].ty.resource() {
            Some(Resource::Texture(t)) => Some((g, t.clone())),
            _ => None,
        }
    }

    /// Lowers a call of a texture function, whose operands are lowered already.
    pub(super) fn texture_call(&mut self, e: &mut Expr) {
        let ExprKind::Builtin(name, args) = &mut e.kind else {
            return;
        };
        let at = usize::from(*name == "textureGather" && args[0].ty == Type::INT);
        let Some((g, t)) = args.get(at).and_then(|a| self.texture_of(a)) else {
            return;
        };
        args[at].ty = self.globals[g].ty.clone();
        if *name == "textureLoad" {
            let mut args = std::mem::take(args).into_iter();
            let texture = args.next().expect("a texture");
            let position = args.next().expect("a position");
            let level = args.next();
            *e = self.load(texture, &t, position, level);
            return;
        }
        if t.kind != TextureKind::Depth {
            return;
        }
        match *name {
            "textureSample" | "textureSampleLevel" => {
                if *name == "textureSampleLevel" {
                    let level = 3 + usize::from(t.array);
                    let whole = match args[level].kind {
                        ExprKind::Literal(Literal::Float(f)) if f == f.trunc() => Some(f as i32),
                        _ => None,
                    };
                    match whole {
                        Some(whole) => args[level] = Expr::int(whole),
                        None => {
                            let message = "WGSL needs a whole number as the mip level of a \
                                           texture that is compared";
                            self.unsupported(message);
                        }
                    }
                }
                e.ty = Type::FLOAT;
                *e = whole_texel(e.clone());
            }
            "textureGather" => {
                let component = args.remove(0);
                if component.kind != ExprKind::Literal(Literal::Int(0)) {
                    self.unsupported("a texture that is compared has only a red component");
                }
            }
            "textureSampleBias" | "textureSampleGrad" => {
                let message = format!("WGSL has no `{name}` for a texture that is compared");
                self.unsupported(&message);
            }
            _ => {}
        }
    }

    fn unsupported(&mut self, message: &str) {
        self.diagnostics
            .push(Diagnostic::unsupported(self.span, message));
    }

    /// The texel at `position` of a texture, or zero outside of it.
    pub(super) fn load(
        &mut self,
        texture: Expr,
        t: &Texture,
        position: Expr,
        level: Option<Expr>,
    ) -> Expr {
        let scalar = t.texel.scalar().unwrap_or(Scalar::Float);
        let mut args = vec![texture.clone()];
        args.extend(coordinates(&position, t));
        args.extend(level.clone());
        let ty = match t.kind {
            TextureKind::Depth => Type::FLOAT,
            _ => Type::Vector(scalar, 4),
        };
        let mut value = whole_texel(Expr::builtin("textureLoad", args, ty));
        if t.texel.size() != Some(4) {
            let comps: Vec<u8> = (0..t.texel.size().unwrap_or(1)).collect();
            value = pick(value, &comps);
        }
        if !self.bounds_checks {
            return value;
        }
        let inside = inside(&texture, t, &position, level.as_ref());
        guarded(value, inside)
    }

    /// Adds the statement that stores `value` in the texel that `place` names.
    pub(super) fn store_texel(&mut self, place: Place, value: Expr, out: &mut Vec<Stmt>) {
        let Root::Global(g) = place.root else {
            unreachable!("a texture");
        };
        let texture = Expr::var(place.root, self.globals[g].ty.clone());
        let Some(Resource::Texture(t)) = texture.ty.resource().cloned() else {
            unreachable!("a texture");
        };
        let [Access::Index(position)] = place.path.as_slice() else {
            let message = "a store to a texture must write a whole texel";
            self.diagnostics.push(Diagnostic::error(self.span, message));
            return;
        };
        let mut args = vec![texture];
        args.extend(coordinates(position, &t));
        args.push(whole_texel(value));
        out.push(Stmt::Eval(Expr::builtin("textureStore", args, Type::Void)));
    }

    /// The condition that the path `e` into a buffer stays inside of it.
    pub(super) fn inside(&self, mut e: &Expr) -> Option<Expr> {
        if !self.bounds_checks {
            return None;
        }
        loop {
            match &e.kind {
                ExprKind::Index(x, i) if matches!(x.kind, ExprKind::Var(_)) => {
                    let Some(Resource::Buffer { .. }) = x.ty.resource() else {
                        return None;
                    };
                    let index = to_uint((**i).clone());
                    let len = Expr::builtin("arrayLength", vec![address(x)], Type::UINT);
                    return Some(Expr::binary(BinaryOp::Lt, index, len, Type::BOOL));
                }
                ExprKind::Index(x, _) | ExprKind::Field(x, _) | ExprKind::Swizzle(x, _) => e = x,
                _ => return None,
            }
        }
    }

    /// Lowers an atomic operation, a statement of its own that gives its result to the
    /// local `result`.
    pub(super) fn atomic(&mut self, e: Expr, result: Option<usize>, out: &mut Vec<Stmt>) {
        let ExprKind::Builtin(name, mut args) = e.kind else {
            unreachable!("an atomic operation");
        };
        let ExprKind::Address(mut part) = args.remove(0).kind else {
            unreachable!("an address");
        };
        args.iter_mut().for_each(|a| self.expr(a));
        let scalar = e.ty.scalar().unwrap_or(Scalar::Uint);
        let (target, inside) = match &mut part.kind {
            ExprKind::Builtin("counter", buffer) => {
                let ExprKind::Var(Root::Global(old)) = buffer[0].kind else {
                    unreachable!("a buffer");
                };
                let New::Memory(cell) = &self.new[old] else {
                    unreachable!("a buffer");
                };
                let ExprKind::Var(Root::Global(new)) = cell.expr.kind else {
                    unreachable!("a buffer");
                };
                let counter = self.counters[&new];
                let ty = self.globals[counter].ty.clone();
                (Expr::var(Root::Global(counter), ty), None)
            }
            _ => {
                let cell = self.cell(&mut part).expect("a part of shared memory");
                let cell = self.pin(cell, &args, out);
                // The operation may not run, but its values do.
                for arg in args.iter_mut().filter(|a| has_call(a)) {
                    *arg = self.keep(arg.clone(), out);
                }
                let target = cell.target();
                let inside = self.inside(&target);
                (target, inside)
            }
        };
        let Type::Atomic(stored) = target.ty else {
            unreachable!("an atomic");
        };
        let args: Vec<Expr> = args.into_iter().map(|a| from_bits(a, stored)).collect();
        let call = match name {
            "compareExchange" => self.compare_exchange(&target, args, stored),
            _ => {
                let args = [address(&target)].into_iter().chain(args).collect();
                Expr::builtin(name, args, Type::Scalar(stored))
            }
        };
        let call = match result {
            Some(_) => from_bits(call, scalar),
            None => call,
        };
        let Some(inside) = inside else {
            out.push(match result {
                Some(id) => Stmt::Local {
                    id,
                    init: Some(call),
                },
                None => Stmt::Eval(call),
            });
            return;
        };
        let operation = match result {
            Some(id) => {
                self.locals[id].written = true;
                out.push(Stmt::Local { id, init: None });
                let place = Place {
                    root: Root::Local(id),
                    path: Vec::new(),
                };
                Stmt::Assign(place, call)
            }
            None => Stmt::Eval(call),
        };
        out.push(Stmt::If(inside, vec![operation], Vec::new()));
    }

    /// A call of a function that stores `args[1]` in `target` when its value is
    /// `args[0]`, and gives the old value. The WGSL function can fail without a reason,
    /// so it takes a loop.
    fn compare_exchange(&mut self, target: &Expr, args: Vec<Expr>, scalar: Scalar) -> Expr {
        let ty = Type::Scalar(scalar);
        let mut inner = target.clone();
        let mut outer: Vec<Expr> = args;
        super::access::path_indexes(&mut inner, &mut |i| {
            if !matches!(i.kind, ExprKind::Literal(_)) {
                outer.push(i.clone());
                *i = Expr::var(Root::Local(outer.len() - 1), i.ty.clone());
            }
        });
        let key = format!("exchange {inner:?}");
        let index = match self.readers.get(&key) {
            Some(&index) => index,
            None => {
                let names = ["compare", "value"]
                    .into_iter()
                    .chain(std::iter::repeat("i"));
                let mut locals: Vec<Local> = outer
                    .iter()
                    .zip(names)
                    .map(|(a, name)| Local {
                        name: name.to_string(),
                        ty: a.ty.clone(),
                        written: false,
                    })
                    .collect();
                let old = locals.len();
                locals.push(Local {
                    name: "old".to_string(),
                    ty: ty.clone(),
                    written: true,
                });
                let var = |id: usize| Expr::var(Root::Local(id), ty.clone());
                let set = |value: Expr| {
                    let place = Place {
                        root: Root::Local(old),
                        path: Vec::new(),
                    };
                    Stmt::Assign(place, value)
                };
                let exchange = vec![address(&inner), var(0), var(1)];
                let exchanged = Expr::builtin("atomicCompareExchangeWeak", exchange, Type::BOOL);
                let load = Expr::builtin("atomicLoad", vec![address(&inner)], ty.clone());
                let differs = Expr::binary(BinaryOp::Ne, var(old), var(0), Type::BOOL);
                let body = vec![
                    Stmt::If(exchanged, vec![set(var(0)), Stmt::Break], Vec::new()),
                    set(load),
                    Stmt::If(differs, vec![Stmt::Break], Vec::new()),
                ];
                let name = format!("exchange_{}", self.path_name(&inner));
                let body = vec![
                    Stmt::Local {
                        id: old,
                        init: None,
                    },
                    Stmt::Loop {
                        body,
                        continuing: Vec::new(),
                        break_if: None,
                    },
                    Stmt::Return(Some(var(old))),
                ];
                let index = self.add_function(name, locals, outer.len(), ty.clone(), body);
                self.readers.insert(key, index);
                index
            }
        };
        Expr {
            kind: ExprKind::Call(index, outer.into_iter().map(Arg::Value).collect()),
            ty,
        }
    }
}

/// The coordinates and the layer of `position`, as WGSL takes them.
fn coordinates(position: &Expr, t: &Texture) -> Vec<Expr> {
    if !t.array {
        return vec![position.clone()];
    }
    let size = position.ty.size().expect("a vector");
    let layer = pick(position.clone(), &[size - 1]);
    let mut coordinates = pick(position.clone(), &(0..size - 1).collect::<Vec<_>>());
    if t.is_line_array() {
        let zero = match coordinates.ty {
            Type::UINT => Expr::uint(0),
            _ => Expr::int(0),
        };
        let ty = Type::vector(layer.ty.scalar().unwrap_or(Scalar::Int), 2);
        coordinates = Expr::construct(vec![coordinates, zero], ty);
    }
    vec![coordinates, layer]
}

/// The bits of the integers `e` as unsigned numbers.
fn to_uint(e: Expr) -> Expr {
    let ty = e.ty.with_scalar(Scalar::Uint);
    let kind = match e.kind {
        kind if e.ty == ty => kind,
        ExprKind::Literal(Literal::Int(i)) => ExprKind::Literal(Literal::Uint(i as u32)),
        ExprKind::Construct(parts) => ExprKind::Construct(parts.into_iter().map(to_uint).collect()),
        kind => ExprKind::Convert(Box::new(Expr { kind, ty: e.ty })),
    };
    Expr { kind, ty }
}

/// `position` is inside of the mip level `level` of `texture`.
fn inside(texture: &Expr, t: &Texture, position: &Expr, level: Option<&Expr>) -> Expr {
    let query = |name, args: Vec<Expr>| Expr::builtin(name, args, Type::UINT);
    let below = |a: Expr, b: Expr| {
        let ty = a.ty.with_scalar(Scalar::Bool);
        let vector = matches!(ty, Type::Vector(..));
        let less = Expr::binary(BinaryOp::Lt, a, b, ty);
        match vector {
            true => Expr::builtin("all", vec![less], Type::BOOL),
            false => less,
        }
    };
    let mut args = vec![texture.clone()];
    // The second argument of a multisampled texture is a sample, not a mip level.
    if let Some(level) = level
        && !t.multisampled
    {
        args.push(level.clone());
    }
    let mut coordinates = coordinates(position, t).into_iter();
    let first = to_uint(coordinates.next().expect("coordinates"));
    let size = Expr::builtin("textureDimensions", args, first.ty.clone());
    let mut tests = vec![below(first, size)];
    if let Some(layer) = coordinates.next() {
        let layers = query("textureNumLayers", vec![texture.clone()]);
        tests.push(below(to_uint(layer), layers));
    }
    if let Some(level) = level {
        let first = matches!(&level.kind, ExprKind::Literal(l) if l.index() == Some(0));
        let name = match t.multisampled {
            true => "textureNumSamples",
            false => "textureNumLevels",
        };
        if !first {
            let count = query(name, vec![texture.clone()]);
            tests.push(below(to_uint(level.clone()), count));
        }
    }
    let both = |a, b| Expr::binary(BinaryOp::And, a, b, Type::BOOL);
    tests.into_iter().reduce(both).expect("one test at least")
}

/// `value` where `inside` is true, or else zero.
pub(super) fn guarded(value: Expr, inside: Expr) -> Expr {
    let ty = value.ty.clone();
    Expr {
        kind: ExprKind::Select {
            cond: Box::new(inside),
            accept: Box::new(value),
            reject: Box::new(zero(&ty)),
        },
        ty,
    }
}

/// `&e`
pub(super) fn address(e: &Expr) -> Expr {
    Expr {
        ty: e.ty.clone(),
        kind: ExprKind::Address(Box::new(e.clone())),
    }
}
