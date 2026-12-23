//! The resource objects of Direct3D 10 and later: textures, samplers and buffers, with
//! their methods and `[]`.
//!
//! The IR keeps what a method means and leaves the form to the lowering: a texel or an
//! element is `Index(resource, position)`, a load from a mip level is `textureLoad`
//! with the position in one vector, and a value in a byte address buffer is an `Index`
//! with a byte address. The arguments of the sampling functions are the ones of WGSL.

use wgslift_syntax::Span;
use wgslift_syntax::ast::{self, Modifier, TypeArg};

use super::expr::{Target, arguments, path_indexes, path_root, type_name, void};
use super::{Analyzer, Named, R};
use crate::Stage;
use crate::ir::{Access, BinaryOp, Expr, ExprKind, Global, Literal, Place, Root, Space, Stmt};
use crate::lower::layout::{Layout, Rule};
use crate::reflection::TextureFormat;
use crate::types::{
    BufferKind, Resource, SamplerDim, Scalar, Texture, TextureKind, TextureShape, Type, round_up,
};

/// The types without an equivalent in WGSL: objects of Direct3D 12, and the states and
/// shaders of effect files.
const WITHOUT_WGSL: [&str; 23] = [
    "BlendState",
    "BuiltInTriangleIntersectionAttributes",
    "ComputeShader",
    "DepthStencilState",
    "DepthStencilView",
    "DomainShader",
    "FeedbackTexture2D",
    "FeedbackTexture2DArray",
    "GeometryShader",
    "HullShader",
    "PixelShader",
    "RWTexture2DMS",
    "RWTexture2DMSArray",
    "RasterizerState",
    "RayDesc",
    "RayQuery",
    "RaytracingAccelerationStructure",
    "RenderTargetView",
    "SubpassInput",
    "SubpassInputMS",
    "Texture2DMSArray",
    "VertexShader",
    "string",
];

/// The barriers, with the memory that each one covers.
const BARRIERS: [(&str, &[&str]); 3] = [
    ("GroupMemoryBarrier", &["workgroupBarrier"]),
    ("DeviceMemoryBarrier", &["storageBarrier", "textureBarrier"]),
    (
        "AllMemoryBarrier",
        &["workgroupBarrier", "storageBarrier", "textureBarrier"],
    ),
];

impl Texture {
    /// The number of coordinates of a texel in one layer.
    pub fn coordinates(&self) -> u8 {
        match self.shape {
            TextureShape::D1 => 1,
            TextureShape::D2 => 2,
            TextureShape::D3 | TextureShape::Cube => 3,
        }
    }

    /// It is an `RWTexture`.
    pub fn writable(&self) -> bool {
        matches!(self.kind, TextureKind::Storage(_))
    }

    /// WGSL has no arrays of 1D textures: this is one of 2D textures of height 1.
    pub fn is_line_array(&self) -> bool {
        self.array && self.shape == TextureShape::D1
    }
}

/// The value of 4 components as the type of a texel.
fn texel(value: Expr, ty: &Type) -> Expr {
    match ty.size() {
        Some(4) | None => value,
        Some(n) => value.swizzle((0..n).collect()),
    }
}

/// The components `from..to` of the vector `e`.
fn components(e: Expr, from: u8, to: u8) -> Expr {
    if e.ty.size() == Some(to - from) {
        return e;
    }
    e.swizzle((from..to).collect())
}

/// The resource that the path `e` goes through.
pub fn path_resource_type(e: &Expr) -> Option<&Resource> {
    match &e.kind {
        ExprKind::Field(x, _) | ExprKind::Index(x, _) | ExprKind::Swizzle(x, _) => {
            x.ty.resource().or_else(|| path_resource_type(x))
        }
        _ => None,
    }
}

/// A number in the plain numbers `e` has a minus sign.
fn has_minus(e: &ast::Expr) -> bool {
    use ast::ExprKind::{Binary, Chain, Ternary, Unary};
    match &e.kind {
        Unary(op, x) => matches!(op, ast::UnaryOp::Neg) || has_minus(x),
        Binary(_, a, b) | Ternary(_, a, b) => has_minus(a) || has_minus(b),
        Chain(first, rest) => has_minus(first) || rest.iter().any(|(_, x)| has_minus(x)),
        _ => false,
    }
}

impl Analyzer<'_> {
    /// The resource type that `t` names.
    pub fn resource_type(&mut self, t: &ast::TypeRef) -> R<Option<Type>> {
        use TextureShape::{Cube, D1, D2, D3};
        let name = t.name.name.as_str();
        if name.starts_with("RasterizerOrdered") || WITHOUT_WGSL.contains(&name) {
            return Err(self.unsupported(t.span, format!("`{name}` has no equivalent in WGSL")));
        }
        let (plain, writable) = match name.strip_prefix("RW") {
            Some(plain) => (plain, true),
            None => (name, false),
        };
        let texture = match plain {
            "Texture1D" => Some((D1, false, false)),
            "Texture1DArray" => Some((D1, true, false)),
            "Texture2D" => Some((D2, false, false)),
            "Texture2DArray" => Some((D2, true, false)),
            "Texture2DMS" => Some((D2, false, true)),
            "Texture3D" => Some((D3, false, false)),
            "TextureCube" if !writable => Some((Cube, false, false)),
            "TextureCubeArray" if !writable => Some((Cube, true, false)),
            _ => None,
        };
        let buffer = |kind, element: Named, column_major, writable| Resource::Buffer {
            kind,
            element: element.ty,
            column_major,
            writable,
        };
        let resource = match plain {
            _ if texture.is_some() => {
                let (shape, array, multisampled) = texture.expect("checked");
                Resource::Texture(Texture {
                    shape,
                    array,
                    multisampled,
                    kind: match writable {
                        true => TextureKind::Storage(None),
                        false => TextureKind::Sampled,
                    },
                    texel: self.element_type(t)?.ty,
                })
            }
            "SamplerState" if !writable => Resource::Sampler { comparison: false },
            "SamplerComparisonState" if !writable => Resource::Sampler { comparison: true },
            "Buffer" => buffer(BufferKind::Typed, self.element_type(t)?, false, writable),
            "ByteAddressBuffer" => buffer(BufferKind::Bytes, Type::UINT.into(), false, writable),
            "StructuredBuffer" | "AppendStructuredBuffer" | "ConsumeStructuredBuffer" => {
                let [TypeArg::Type(inner)] = t.args.as_slice() else {
                    return Err(self.error(t.span, format!("`{name}` needs one type")));
                };
                let element = self.resolve(inner)?;
                if matches!(
                    element.ty,
                    Type::Void | Type::Resource(_) | Type::Sampler(_)
                ) {
                    let message = format!("a buffer cannot hold {}", type_name(&element.ty));
                    return Err(self.error(inner.span, message));
                }
                self.plain_data(&element.ty, inner.span)?;
                self.check_buffer_type(element.precision, inner.span);
                let by_columns = element.column_major.unwrap_or(self.dialect.column_major);
                let by_columns = by_columns && matches!(element.ty, Type::Matrix { .. });
                let writable = writable || plain != "StructuredBuffer";
                buffer(BufferKind::Structured, element, by_columns, writable)
            }
            _ => return Ok(None),
        };
        Ok(Some(Type::Resource(Box::new(resource))))
    }

    /// The `T` of a `Texture2D<T>` or a `Buffer<T>`: up to 4 numbers.
    fn element_type(&mut self, t: &ast::TypeRef) -> R<Named> {
        let inner = match t.args.first() {
            None => return Ok(Type::Vector(Scalar::Float, 4).into()),
            Some(TypeArg::Type(inner) | TypeArg::Modified(_, inner)) => inner,
            Some(_) => return Err(self.error(t.span, "expected a type")),
        };
        let element = self.resolve(inner)?;
        let number = element.ty.size().is_some() && element.ty.scalar() != Some(Scalar::Bool);
        if !number {
            let message = format!("a texel cannot be {}", type_name(&element.ty));
            return Err(self.error(inner.span, message));
        }
        Ok(element)
    }

    /// The format that `[[vk::image_format("...")]]`, or a `unorm` or `snorm` in the type,
    /// gives a storage texture.
    pub fn texture_format(&mut self, v: &ast::VarDecl) -> Option<TextureFormat> {
        let attribute = v
            .attributes
            .iter()
            .find(|a| a.name.name == "vk::image_format");
        if let Some(attribute) = attribute {
            let name = match attribute.args.as_slice() {
                [
                    ast::Expr {
                        kind: ast::ExprKind::Literal(ast::Literal::Str(text)),
                        ..
                    },
                ] => vulkan_format(text.trim_matches('"')),
                _ => None,
            };
            if name.is_none() {
                self.warning(attribute.span, "WebGPU does not have this texture format");
            }
            return name;
        }
        let Some(TypeArg::Modified(modifiers, inner)) = v.ty.args.first() else {
            return None;
        };
        let size = self.resolve_type(inner).ok()?.size()?;
        let kind = modifiers.iter().find_map(|m| match m {
            Modifier::Unorm => Some("unorm"),
            Modifier::Snorm => Some("snorm"),
            _ => None,
        })?;
        let channels = ["r", "rg", "rgba", "rgba"][usize::from(size) - 1];
        TextureFormat::from_name(&format!("{channels}8{kind}"))
    }

    /// The type of a path of names, fields and indexes, without its evaluation.
    pub fn path_type(&self, e: &ast::Expr) -> Option<Type> {
        match &e.kind {
            ast::ExprKind::Ident(name) => {
                let global = |g: usize| self.module.globals[g].ty.clone();
                match self.lookup_scoped(name) {
                    Some(Root::Local(id)) => Some(self.func.as_ref()?.locals[id].ty.clone()),
                    Some(Root::Global(g)) => Some(global(g)),
                    None => match self.this_field(name) {
                        Some(field) => Some(field.ty),
                        None => {
                            let key = self.resolve_name(name, |n| self.globals.contains_key(n))?;
                            Some(global(self.globals[&key]))
                        }
                    },
                }
            }
            ast::ExprKind::Member(x, name) => {
                let Type::Struct(s) = self.path_type(x)? else {
                    return None;
                };
                let fields = &self.module.structs[s].fields;
                let field = fields.iter().find(|f| f.name == name.name)?;
                Some(field.ty.clone())
            }
            ast::ExprKind::Index(x, _) => self.path_type(x)?.element(),
            ast::ExprKind::Ternary(_, x, _) => self.path_type(x),
            ast::ExprKind::Call(callee, _) => {
                let functions = match &callee.kind {
                    ast::ExprKind::Ident(name) => {
                        let key = self.resolve_name(name, |n| self.functions.contains_key(n))?;
                        self.functions[&key].clone()
                    }
                    ast::ExprKind::Member(x, name) => {
                        let Type::Struct(s) = self.path_type(x)? else {
                            return None;
                        };
                        let methods = self.methods.get(&name.name)?;
                        let of = |s| {
                            let this = Type::Struct(s);
                            let own = |f: &&usize| self.signatures[**f].params[0].ty == this;
                            methods.iter().filter(own).copied().collect::<Vec<_>>()
                        };
                        std::iter::successors(Some(s), |s| self.base_of.get(s).copied())
                            .map(of)
                            .find(|own| !own.is_empty())?
                    }
                    _ => return None,
                };
                let mut results = functions.iter().map(|&f| &self.signatures[f].ret);
                let result = results.next()?;
                results.all(|ty| ty == result).then(|| result.clone())
            }
            _ => None,
        }
    }

    /// The resource that the path `e` names.
    pub fn path_resource(&self, e: &ast::Expr) -> Option<Resource> {
        match self.path_type(e)? {
            Type::Resource(r) => Some(*r),
            _ => None,
        }
    }

    /// The value of `object[i]`, a texel of the texture `object`.
    pub fn texel_read(&mut self, mut object: Expr, t: &Texture, i: &ast::Expr) -> R<Expr> {
        let start = self.pending_len();
        let mut position = self.texel_position(t, i)?;
        let end = self.pending_len();
        self.settle([(&mut object, start), (&mut position, end)].into_iter());
        if t.writable() {
            return Ok(object.at(position));
        }
        Ok(load(object, t, position, Some(Expr::uint(0))))
    }

    /// The value of `texture.mips[level][position]` or `texture.sample[index][position]`,
    /// when `x[i]` is one.
    pub fn level_read(&mut self, x: &ast::Expr, i: &ast::Expr, span: Span) -> R<Option<Expr>> {
        let ast::ExprKind::Index(member, level) = &x.kind else {
            return Ok(None);
        };
        let ast::ExprKind::Member(object, name) = &member.kind else {
            return Ok(None);
        };
        let Some(Resource::Texture(t)) = self.path_resource(object) else {
            return Ok(None);
        };
        if t.writable() || name.name != if t.multisampled { "sample" } else { "mips" } {
            let message = format!("this texture has no `{}`", name.name);
            return Err(self.error(span, message));
        }
        let mut object = self.expr(object)?;
        let start = self.pending_len();
        // FXC runs the last index first.
        let order = if self.dialect.fxc {
            [i, level]
        } else {
            [level, i]
        };
        let mut values = self.operands(&order)?;
        if self.dialect.fxc {
            values.reverse();
        }
        let position = values.pop().expect("two operands");
        let level = values.pop().expect("two operands");
        let end = self.pending_len();
        let level = self.convert(level, &Type::UINT, span, false);
        let mut level = self.reuse_simple(level);
        let mut position = self.convert_position(&t, position, i.span);
        self.settle(
            [
                (&mut object, start),
                (&mut level, end),
                (&mut position, end),
            ]
            .into_iter(),
        );
        Ok(Some(load(object, &t, position, Some(level))))
    }

    /// The index `i` of a texel of `t`, ready for more than one use.
    pub fn texel_position(&mut self, t: &Texture, i: &ast::Expr) -> R<Expr> {
        let position = self.expr(i)?;
        Ok(self.convert_position(t, position, i.span))
    }

    fn convert_position(&mut self, t: &Texture, position: Expr, span: Span) -> Expr {
        let size = t.coordinates() + u8::from(t.array);
        let scalar = match position.ty.scalar().map(Scalar::base) {
            Some(Scalar::Int) => Scalar::Int,
            _ => Scalar::Uint,
        };
        let position = self.convert(position, &Type::vector(scalar, size), span, false);
        self.reuse_simple(position)
    }

    /// `value` for more than one use: a variable, a literal or a part of one stays.
    pub fn reuse_simple(&mut self, value: Expr) -> Expr {
        fn is_simple(e: &Expr) -> bool {
            match &e.kind {
                ExprKind::Literal(_) => true,
                ExprKind::Var(Root::Local(_)) => true,
                ExprKind::Swizzle(x, _) | ExprKind::Field(x, _) | ExprKind::Convert(x) => {
                    is_simple(x)
                }
                ExprKind::Construct(parts) => parts.iter().all(is_simple),
                _ => false,
            }
        }
        if is_simple(&value) {
            return value;
        }
        self.snapshot(value)
    }

    /// `object.method<template>(args)`, for a resource object.
    pub fn resource_method(
        &mut self,
        object: Expr,
        method: &ast::Ident,
        template: Option<&[TypeArg]>,
        args: &[ast::Expr],
        span: Span,
    ) -> R<Expr> {
        let Type::Resource(resource) = object.ty.clone() else {
            unreachable!("a resource");
        };
        // A write needs a path that starts at a variable.
        let object = if !resource.writable() || path_root(&object).is_some() {
            object
        } else if self.in_function() {
            self.snapshot(object)
        } else {
            let message = "a resource from a function is not supported here";
            return Err(self.unsupported(span, message));
        };
        let object = self.keep_before(object, args);
        let name = method.name.as_str();
        let value = match *resource {
            Resource::Texture(t) => self.texture_method(object, &t, name, args, span)?,
            Resource::Buffer {
                kind,
                element,
                column_major,
                writable,
            } => {
                let raw = kind == BufferKind::Bytes;
                match name {
                    "GetDimensions" => {
                        let len = arrayed("arrayLength", address(object));
                        let layout =
                            Layout::of(&element, column_major, Rule::Tight, &self.module.structs);
                        let stride = Expr::uint(round_up(layout.size, layout.align));
                        let sizes = match kind {
                            BufferKind::Structured => vec![len, stride],
                            BufferKind::Typed => vec![len],
                            BufferKind::Bytes => {
                                vec![Expr::binary(BinaryOp::Mul, len, stride, Type::UINT)]
                            }
                        };
                        Some(self.give(args, sizes, span)?)
                    }
                    _ if raw => self.raw_method(object, name, template, args, writable, span)?,
                    "Load" if args.len() == 2 => return Err(self.status(span)),
                    "Load" => {
                        let [index] = self.converted(args, [&Type::INT], span)?;
                        Some(object.at(index))
                    }
                    "Append" | "Consume" | "IncrementCounter" | "DecrementCounter" if writable => {
                        Some(self.counter_method(object, &element, name, args, span)?)
                    }
                    _ => None,
                }
            }
            Resource::Sampler { .. } => None,
        };
        value.ok_or_else(|| {
            if matches!(name, "GetSamplePosition" | "GatherRaw")
                || name.starts_with("WriteSamplerFeedback")
                || name.starts_with("Interlocked") && name.ends_with("64")
            {
                let message = format!("`{name}` has no equivalent in WGSL");
                return self.unsupported(method.span, message);
            }
            let message = format!("this object has no method `{name}`");
            self.error(method.span, message)
        })
    }

    /// The values of `args`, converted to `types`.
    fn converted<const N: usize>(
        &mut self,
        args: &[ast::Expr],
        types: [&Type; N],
        span: Span,
    ) -> R<[Expr; N]> {
        if args.len() != N {
            return Err(self.count_error(args.len(), span));
        }
        let values = self.arguments(args, span)?;
        let values = values.into_iter().zip(types).zip(args);
        let values: Vec<Expr> = values
            .map(|((v, ty), a)| self.convert(v, ty, a.span, false))
            .collect();
        Ok(values.try_into().expect("the same length"))
    }

    /// A `Load` has an argument for the status.
    fn status(&mut self, span: Span) -> super::Reported {
        self.unsupported(span, "WGSL has no status of a texture or buffer access")
    }

    fn count_error(&mut self, count: usize, span: Span) -> super::Reported {
        self.error(
            span,
            format!("this method does not take {}", arguments(count)),
        )
    }

    /// Stores `values` in the variables `args`.
    fn give(&mut self, args: &[ast::Expr], values: Vec<Expr>, span: Span) -> R<Expr> {
        if args.len() != values.len() {
            return Err(self.count_error(args.len(), span));
        }
        for (a, value) in args.iter().zip(values) {
            let target = self.place(a)?;
            let value = self.convert(value, &target.value_type(), a.span, false);
            self.store(&target, value, a.span);
        }
        Ok(void())
    }

    // Textures.

    fn texture_method(
        &mut self,
        object: Expr,
        t: &Texture,
        name: &str,
        args: &[ast::Expr],
        span: Span,
    ) -> R<Option<Expr>> {
        match name {
            "Load" => return self.texture_load(object, t, args, span).map(Some),
            "GetDimensions" => return self.texture_size(object, t, args, span).map(Some),
            _ if t.writable() || t.multisampled => return Ok(None),
            _ => {}
        }
        if name.starts_with("Gather") {
            return self.gather(object, t, name, args, span);
        }
        // The WGSL function, whether it compares, and the arguments after the position.
        let gradient = Type::vector(Scalar::Float, t.coordinates());
        let float = Type::FLOAT;
        let (function, comparison, types): (_, _, Vec<&Type>) = match name {
            "Sample" => ("textureSample", false, vec![]),
            "SampleBias" => ("textureSampleBias", false, vec![&float]),
            "SampleLevel" => ("textureSampleLevel", false, vec![&float]),
            "SampleGrad" => ("textureSampleGrad", false, vec![&gradient, &gradient]),
            "SampleCmp" => ("textureSampleCompare", true, vec![&float]),
            "SampleCmpLevelZero" => ("textureSampleCompareLevel", true, vec![&float]),
            "SampleCmpLevel"
            | "SampleCmpBias"
            | "SampleCmpGrad"
            | "CalculateLevelOfDetail"
            | "CalculateLevelOfDetailUnclamped" => {
                return Err(self.unsupported(span, format!("`{name}` has no equivalent in WGSL")));
            }
            _ => return Ok(None),
        };
        if t.texel.scalar().map(Scalar::base) != Some(Scalar::Float) {
            return Err(self.error(span, "a texture of integers cannot be sampled; use `Load`"));
        }
        let implicit = matches!(name, "Sample" | "SampleBias" | "SampleCmp");
        if implicit && self.stage != Stage::Fragment {
            self.stage_error(
                span,
                format!("`{name}` works only in a pixel shader; use one with a mip level"),
            );
        }
        let several_textures = self.one_of_several(&object);
        let mut call = self.sampled(object, t, comparison, args, &types, span)?;
        let one_of_several = several_textures || self.one_of_several(&call.sampler);
        let mut function = function;
        // The four pixels that make a derivative can take different ways through the `switch`
        // over the textures or the samplers.
        if implicit && one_of_several {
            self.takes_statements(span)?;
        }
        if implicit && one_of_several && self.state().non_uniform {
            if comparison {
                self.warning(
                    span,
                    "WGSL does not define the mip level of `SampleCmp` where the index of the \
                     texture changes from pixel to pixel; `SampleCmpLevelZero` reads level 0",
                );
            } else if t.shape != TextureShape::D1 || t.array {
                self.explicit_gradients(&mut call);
                function = "textureSampleGrad";
            }
        }
        if t.shape == TextureShape::D1 {
            if comparison {
                let message = "WGSL cannot compare the texels of a 1D texture";
                return Err(self.error(span, message));
            }
            // A 1D texture has one mip level, so only the plain functions exist.
            if !t.array {
                match name {
                    "SampleBias" => {
                        call.extra.clear();
                        function = "textureSample";
                    }
                    "SampleGrad" => {
                        call.extra = vec![Expr::float(0.0)];
                        function = "textureSampleLevel";
                    }
                    _ => {}
                }
            } else if name == "SampleGrad" {
                for gradient in &mut call.extra {
                    let parts = vec![gradient.clone(), Expr::float(0.0)];
                    *gradient = Expr::construct(parts, Type::Vector(Scalar::Float, 2));
                }
            }
        }
        let args = call.arguments();
        if comparison {
            return Ok(Some(Expr::builtin(function, args, Type::FLOAT)));
        }
        let value = Expr::builtin(function, args, Type::Vector(Scalar::Float, 4));
        Ok(Some(texel(value, &t.texel)))
    }

    /// The resource `e` can be another one in each pixel.
    fn one_of_several(&mut self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Index(x, i) => self.value_of(i).is_none() || self.one_of_several(x),
            ExprKind::Var(Root::Global(_)) => false,
            _ => true,
        }
    }

    /// Replaces the bias of `call`, if it has one, by the derivatives of the position.
    fn explicit_gradients(&mut self, call: &mut Call) {
        let position = self.reuse_simple(call.position.clone());
        let ty = position.ty.clone();
        let scale = call.extra.pop().map(|bias| {
            let scale = Expr::builtin("exp2", vec![bias], Type::FLOAT);
            self.reuse_simple(scale)
        });
        for function in ["dpdxCoarse", "dpdyCoarse"] {
            let mut gradient = Expr::builtin(function, vec![position.clone()], ty.clone());
            if let Some(scale) = &scale {
                gradient = Expr::binary(BinaryOp::Mul, gradient, scale.clone(), ty.clone());
            }
            // Before the call of the function with the `switch`.
            call.extra.push(gradient);
        }
        call.position = position;
    }

    /// The arguments of a sampling method: a sampler, a position, values of `types`, and
    /// an offset.
    fn sampled(
        &mut self,
        object: Expr,
        t: &Texture,
        comparison: bool,
        args: &[ast::Expr],
        types: &[&Type],
        span: Span,
    ) -> R<Call> {
        let fixed = 2 + types.len();
        let offsets = t.shape != TextureShape::Cube;
        if args.len() < fixed {
            return Err(self.count_error(args.len(), span));
        }
        if args.len() > fixed + usize::from(offsets) {
            return Err(self.unsupported(
                span,
                "WGSL has no LOD clamp and no status of a texture access",
            ));
        }
        let mut values = self.arguments(args, span)?.into_iter();
        let mut next = || values.next().expect("checked");
        let sampler = next();
        let position = next();
        let extra: Vec<Expr> = types.iter().map(|_| next()).collect();
        let offset = values.next();
        let sampler = self.sampler(sampler, comparison, args[0].span)?;
        let size = t.coordinates() + u8::from(t.array);
        let position_type = Type::vector(Scalar::Float, size);
        let position = self.convert(position, &position_type, args[1].span, false);
        let extra = extra
            .into_iter()
            .zip(types)
            .zip(&args[2..])
            .map(|((v, ty), a)| self.convert(v, ty, a.span, false))
            .collect();
        let (mut position, layer) = if t.array {
            let position = self.reuse_simple(position);
            let last = position.clone().swizzle(vec![size - 1]);
            let nearest = Expr::builtin("round", vec![last], Type::FLOAT);
            let layer = Expr {
                kind: ExprKind::Convert(Box::new(nearest)),
                ty: Type::INT,
            };
            (components(position, 0, size - 1), Some(layer))
        } else {
            (position, None)
        };
        if t.is_line_array() {
            let parts = vec![position, Expr::float(0.5)];
            position = Expr::construct(parts, Type::Vector(Scalar::Float, 2));
        }
        let mut call = Call {
            texture: object,
            sampler,
            position,
            layer,
            extra,
            offset: None,
        };
        if let Some(offset) = offset {
            self.offset(&mut call, t, offset, args[fixed].span, false)?;
        }
        Ok(call)
    }

    /// Adds `offset`, in texels, to a sample. WGSL takes a constant from -8 to 7; a
    /// `Gather` can have any other one, which moves the position.
    fn offset(
        &mut self,
        call: &mut Call,
        t: &Texture,
        offset: Expr,
        span: Span,
        dynamic: bool,
    ) -> R<()> {
        let size = t.coordinates();
        let offset = self.convert(offset, &Type::vector(Scalar::Int, size), span, false);
        let constant = self.value_of(&offset).filter(|v| {
            let fits = |l: &Literal| matches!(l, Literal::Int(i) if (-8..8).contains(i));
            v.iter().all(fits)
        });
        if constant.is_none() && !dynamic && (t.shape != TextureShape::D1 || t.array) {
            // The value can become constant when a loop or a function is copied.
            let ty = offset.ty.clone();
            let mut offset = Expr {
                kind: ExprKind::Constant(Box::new(offset), span),
                ty,
            };
            if t.is_line_array() {
                let ty = Type::Vector(Scalar::Int, 2);
                offset = Expr::construct(vec![offset, Expr::int(0)], ty);
            }
            call.offset = Some(offset);
            return Ok(());
        }
        if let Some(values) = constant
            && (t.shape != TextureShape::D1 || t.array)
        {
            if values.iter().any(|v| v.index() != Some(0)) {
                let parts = values.iter().map(|&l| Expr {
                    kind: ExprKind::Literal(l),
                    ty: Type::INT,
                });
                let line = t.is_line_array().then(|| Expr::int(0));
                let ty = call.position.ty.with_scalar(Scalar::Int);
                call.offset = Some(Expr::construct(parts.chain(line).collect(), ty));
            }
            return Ok(());
        }
        self.warning(
            span,
            "WGSL takes no offset here, so the position moves by it, which can round to \
             another texel",
        );
        let float = call.position.ty.clone();
        let dimensions = float.with_scalar(Scalar::Uint);
        let texture = vec![call.texture.clone()];
        let dimensions = Expr::builtin("textureDimensions", texture, dimensions);
        let dimensions = to(dimensions, Scalar::Float);
        let offset = to(offset, Scalar::Float);
        let step = Expr::binary(BinaryOp::Div, offset, dimensions, float.clone());
        let position = std::mem::replace(&mut call.position, void());
        call.position = Expr::binary(BinaryOp::Add, position, step, float);
        Ok(())
    }

    /// `Gather`, `GatherRed`, `GatherCmp` and the others.
    fn gather(
        &mut self,
        object: Expr,
        t: &Texture,
        name: &str,
        args: &[ast::Expr],
        span: Span,
    ) -> R<Option<Expr>> {
        if matches!(t.shape, TextureShape::D1 | TextureShape::D3) {
            return Ok(None);
        }
        let (comparison, component) = match name {
            "Gather" | "GatherRed" => (false, 0),
            "GatherGreen" => (false, 1),
            "GatherBlue" => (false, 2),
            "GatherAlpha" => (false, 3),
            "GatherCmp" | "GatherCmpRed" => (true, 0),
            _ => return Ok(None),
        };
        let reference: &[&Type] = if comparison { &[&Type::FLOAT] } else { &[] };
        let fixed = 2 + reference.len();
        let offsets = args.len().saturating_sub(fixed);
        let four = offsets == 4 && !matches!(name, "Gather" | "GatherCmp");
        if t.shape != TextureShape::Cube && !four && offsets > 1 {
            return Err(self.unsupported(span, "WGSL has no status of a texture access"));
        }
        let before = &args[..args.len() - offsets.min(4)];
        let call = self.sampled(object, t, comparison, before, reference, span)?;
        let scalar = t.texel.scalar().unwrap_or(Scalar::Float);
        let ty = Type::Vector(scalar, 4);
        let gather = |call: Call| {
            let mut args = call.arguments();
            if comparison {
                return Expr::builtin("textureGatherCompare", args, ty.clone());
            }
            args.insert(0, Expr::int(component));
            Expr::builtin("textureGather", args, ty.clone())
        };
        if offsets == 0 {
            return Ok(Some(gather(call)));
        }
        let mut call = call;
        if four {
            call.position = self.reuse_simple(call.position);
        }
        let mut results = Vec::new();
        for a in &args[args.len() - offsets..] {
            let offset = self.expr(a)?;
            let mut one = call.clone();
            self.offset(&mut one, t, offset, a.span, true)?;
            results.push(gather(one));
        }
        if !four {
            return Ok(results.pop());
        }
        // Component i of the result is the one of the gather at offset i.
        let parts = results.into_iter().zip(0..);
        let parts = parts.map(|(r, i)| r.swizzle(vec![i])).collect();
        Ok(Some(Expr::construct(parts, ty)))
    }

    fn texture_load(
        &mut self,
        object: Expr,
        t: &Texture,
        args: &[ast::Expr],
        span: Span,
    ) -> R<Expr> {
        if t.shape == TextureShape::Cube {
            return Err(self.error(span, "a cube texture has no `Load`"));
        }
        let size = t.coordinates() + u8::from(t.array);
        let fixed = 1 + usize::from(t.multisampled);
        let most = fixed + usize::from(!t.writable());
        if args.len() == most + 1 {
            return Err(self.status(span));
        }
        if args.len() < fixed || args.len() > most {
            return Err(self.error(
                span,
                format!("`Load` does not take {} here", arguments(args.len())),
            ));
        }
        let mut values = self.arguments(args, span)?.into_iter();
        let first = values.next().expect("checked");
        let with_level = !t.writable() && !t.multisampled;
        let scalar = match first.ty.scalar().map(Scalar::base) {
            Some(Scalar::Uint) => Scalar::Uint,
            _ => Scalar::Int,
        };
        let ty = Type::vector(scalar, size + u8::from(with_level));
        let first = self.convert(first, &ty, args[0].span, false);
        let (mut position, level) = if with_level {
            let (position, level) = self.split_last(first);
            (position, Some(level))
        } else if t.multisampled {
            let index = values.next().expect("checked");
            (
                first,
                Some(self.convert(index, &Type::INT, args[1].span, false)),
            )
        } else {
            (first, None)
        };
        if let Some(offset) = values.next() {
            let at = args[fixed].span;
            let ty = Type::vector(Scalar::Int, t.coordinates());
            let mut offset = self.convert(offset, &ty, at, false);
            if t.array {
                let parts = vec![offset, Expr::int(0)];
                offset = Expr::construct(parts, Type::vector(Scalar::Int, size));
            }
            let offset = to(offset, scalar);
            let ty = position.ty.clone();
            position = Expr::binary(BinaryOp::Add, position, offset, ty);
        }
        let position = self.reuse_simple(position);
        if t.writable() {
            return Ok(object.at(position));
        }
        let level = level.map(|l| self.reuse_simple(l));
        Ok(load(object, t, position, level))
    }

    /// A vector without its last component, and that component.
    fn split_last(&mut self, value: Expr) -> (Expr, Expr) {
        let size = value.ty.size().expect("a vector");
        let rest = Type::vector(value.ty.scalar().expect("a vector"), size - 1);
        if let ExprKind::Construct(parts) = &value.kind
            && let Some((last, first)) = parts.split_last()
            && matches!(last.ty, Type::Scalar(_))
        {
            let first = match first {
                [one] => one.clone(),
                _ => Expr::construct(first.to_vec(), rest),
            };
            return (first, last.clone());
        }
        let value = self.reuse_simple(value);
        let last = value.clone().swizzle(vec![size - 1]);
        (components(value, 0, size - 1), last)
    }

    /// `GetDimensions` of a texture.
    fn texture_size(
        &mut self,
        object: Expr,
        t: &Texture,
        args: &[ast::Expr],
        span: Span,
    ) -> R<Expr> {
        let sides = match t.shape {
            TextureShape::D1 => 1,
            TextureShape::D2 | TextureShape::Cube => 2,
            TextureShape::D3 => 3,
        };
        let plain = sides + usize::from(t.array) + usize::from(t.multisampled);
        let with_level = args.len() == plain + 2 && !t.multisampled && !t.writable();
        if args.len() != plain && !with_level {
            return Err(self.count_error(args.len(), span));
        }
        let query = |name| Expr::builtin(name, vec![object.clone()], Type::UINT);
        let stored = if t.is_line_array() { 2 } else { sides as u8 };
        let ty = Type::vector(Scalar::Uint, stored);
        let mut size = Expr::builtin("textureDimensions", vec![object.clone()], ty.clone());
        if with_level {
            let level = self.expr(&args[0])?;
            let level = self.convert(level, &Type::UINT, args[0].span, false);
            let level = self.reuse_simple(level);
            let levels = query("textureNumLevels");
            let zero = matches!(level.kind, ExprKind::Literal(Literal::Uint(0)));
            let sized =
                |level| Expr::builtin("textureDimensions", vec![object.clone(), level], ty.clone());
            size = if zero {
                sized(level)
            } else {
                // The size of a level that does not exist is 0.
                let last = Expr::binary(BinaryOp::Sub, levels.clone(), Expr::uint(1), Type::UINT);
                let clamped = Expr::builtin("min", vec![level.clone(), last], Type::UINT);
                Expr {
                    kind: ExprKind::Select {
                        cond: Box::new(Expr::binary(BinaryOp::Lt, level, levels, Type::BOOL)),
                        accept: Box::new(sized(clamped)),
                        reject: Box::new(super::zero(&ty)),
                    },
                    ty: ty.clone(),
                }
            };
        }
        let size = if stored > 1 {
            self.snapshot(size)
        } else {
            size
        };
        let mut values: Vec<Expr> = (0..sides as u8)
            .map(|i| size.clone().swizzle(vec![i]))
            .collect();
        if t.array {
            values.push(query("textureNumLayers"));
        }
        if t.multisampled {
            values.push(query("textureNumSamples"));
        }
        if with_level {
            values.push(query("textureNumLevels"));
        }
        self.give(&args[usize::from(with_level)..], values, span)
    }

    /// The sampler object `value`. A plain `sampler` takes the kind of its use.
    pub fn sampler(&mut self, value: Expr, comparison: bool, span: Span) -> R<Expr> {
        let wanted = Type::Resource(Box::new(Resource::Sampler { comparison }));
        if value.ty == wanted {
            return Ok(value);
        }
        if let (Type::Sampler(SamplerDim::Any), ExprKind::Field(x, i)) = (&value.ty, &value.kind)
            && let Type::Struct(s) = x.ty
        {
            self.module.structs[s].fields[*i].ty = wanted.clone();
            return Ok(Expr {
                ty: wanted,
                ..value
            });
        }
        if let (Type::Sampler(SamplerDim::Any), ExprKind::Var(root)) = (&value.ty, &value.kind) {
            match *root {
                Root::Global(g) => self.module.globals[g].ty = wanted.clone(),
                Root::Local(id) => self.state().locals[id].ty = wanted.clone(),
            }
            return Ok(Expr::var(*root, wanted));
        }
        let message = format!(
            "expected {}, found {}",
            type_name(&wanted),
            type_name(&value.ty)
        );
        Err(self.error(span, message))
    }

    // Buffers.

    /// A method of a byte address buffer.
    fn raw_method(
        &mut self,
        object: Expr,
        name: &str,
        template: Option<&[TypeArg]>,
        args: &[ast::Expr],
        writable: bool,
        span: Span,
    ) -> R<Option<Expr>> {
        let words = |name: &str, plain: &str| match name.strip_prefix(plain)? {
            "" => Some(Type::UINT),
            "2" => Some(Type::Vector(Scalar::Uint, 2)),
            "3" => Some(Type::Vector(Scalar::Uint, 3)),
            "4" => Some(Type::Vector(Scalar::Uint, 4)),
            _ => None,
        };
        let templated = match template {
            Some([TypeArg::Type(t)]) if matches!(name, "Load" | "Store") => {
                let named = self.resolve(t)?;
                self.check_buffer_type(named.precision, t.span);
                Some(named.ty)
            }
            Some(_) => {
                return Err(self.unsupported(span, "this template argument is not supported"));
            }
            None => None,
        };
        let part = |address: Expr, ty: Type| Expr {
            kind: ExprKind::Index(Box::new(object.clone()), Box::new(address)),
            ty,
        };
        if let Some(plain) = words(name, "Load") {
            let [address] = self.converted(args, [&Type::UINT], span)?;
            return Ok(Some(part(address, templated.unwrap_or(plain))));
        }
        if !writable {
            return Ok(None);
        }
        if let Some(plain) = words(name, "Store") {
            let [at, value] = args else {
                return Err(self.count_error(args.len(), span));
            };
            let [address, value_read] = self.operands(&[at, value])?.try_into().expect("two");
            let address = self.convert(address, &Type::UINT, at.span, false);
            // From HLSL 2018 on, `Store` keeps the type of its argument.
            let ty = match templated {
                Some(ty) => ty,
                None if name == "Store" && self.dialect.short_circuit => value_read.ty.clone(),
                None => plain,
            };
            let mut value = self.convert(value_read, &ty, value.span, false);
            if matches!(value.ty, Type::Matrix { .. }) && self.dialect.column_major {
                // DXC loads a matrix by rows, but it stores one by columns.
                value = self.transpose(value);
            }
            let address = self.reuse_simple(address);
            self.emit_stmt(Stmt::Assign(element_of(&object, address), value), span);
            return Ok(Some(void()));
        }
        if name.starts_with("Interlocked") {
            let Some((at, rest)) = args.split_first() else {
                return Err(self.count_error(0, span));
            };
            let start = self.pending_len();
            let address = self.expr(at)?;
            let address = self.convert(address, &Type::UINT, at.span, false);
            let address = self.reuse_simple(address);
            let ty = match name {
                "InterlockedExchangeFloat"
                | "InterlockedCompareExchangeFloatBitwise"
                | "InterlockedCompareStoreFloatBitwise" => Type::FLOAT,
                _ => Type::UINT,
            };
            return self.interlocked(name, (part(address, ty), start), rest, span);
        }
        Ok(None)
    }

    /// The matrix `m` with its rows and columns swapped.
    fn transpose(&mut self, m: Expr) -> Expr {
        let Type::Matrix { scalar, rows, cols } = m.ty else {
            unreachable!("a matrix");
        };
        let ty = Type::Matrix {
            scalar,
            rows: cols,
            cols: rows,
        };
        if m.ty.is_wgsl_matrix() {
            return Expr::builtin("transpose", vec![m], ty);
        }
        let m = self.reuse(m);
        let at = |r: u8, c: u8| m.clone().row(r).swizzle(vec![c]);
        let parts = (0..cols).flat_map(|c| (0..rows).map(move |r| at(r, c)));
        super::expr::from_scalars(parts.collect(), &ty)
    }

    /// `Append`, `Consume` and the counter of a structured buffer.
    fn counter_method(
        &mut self,
        object: Expr,
        element: &Type,
        name: &str,
        args: &[ast::Expr],
        span: Span,
    ) -> R<Expr> {
        self.takes_statements(span)?;
        let counter = Expr {
            kind: ExprKind::Builtin("counter", vec![object.clone()]),
            ty: Type::UINT,
        };
        let up = matches!(name, "Append" | "IncrementCounter");
        let value = match name {
            "Append" => {
                let [value] = self.converted(args, [element], span)?;
                Some(self.reuse(value))
            }
            _ => {
                let [] = self.converted(args, [], span)?;
                None
            }
        };
        let function = if up { "atomicAdd" } else { "atomicSub" };
        let args = vec![address(counter), Expr::uint(1)];
        let old = self.new_local("", Type::UINT);
        self.emit_stmt(
            Stmt::Local {
                id: old,
                init: Some(Expr::builtin(function, args, Type::UINT)),
            },
            span,
        );
        let mut index = Expr::var(Root::Local(old), Type::UINT);
        if !up {
            index = Expr::binary(BinaryOp::Sub, index, Expr::uint(1), Type::UINT);
            index = self.snapshot(index);
        }
        Ok(match (name, value) {
            (_, Some(value)) => {
                self.emit_stmt(Stmt::Assign(element_of(&object, index), value), span);
                void()
            }
            ("Consume", _) => self.snapshot(object.at(index)),
            _ => index,
        })
    }

    // Atomic operations and barriers.

    /// The functions `InterlockedAdd(destination, ...)` and the barriers.
    pub fn memory_function(
        &mut self,
        name: &str,
        args: &[ast::Expr],
        span: Span,
    ) -> R<Option<Expr>> {
        if name.starts_with("Interlocked") {
            let Some((destination, rest)) = args.split_first() else {
                return Err(self.count_error(0, span));
            };
            let start = self.pending_len();
            let target = self.place(destination)?;
            if target.bits.is_some() {
                let message = "an atomic operation cannot use a bit field";
                return Err(self.error(destination.span, message));
            }
            let part = self.read(&target);
            let shared = match path_resource_type(&part) {
                Some(Resource::Texture(_)) => {
                    let message = "WGSL has no atomic operations on textures; use a buffer";
                    return Err(self.unsupported(destination.span, message));
                }
                Some(_) => true,
                None => matches!(target.place.root, Root::Global(g)
                    if self.module.globals[g].space == Space::Workgroup),
            };
            if !shared {
                let message = "an atomic operation needs a `groupshared` variable or an RW buffer";
                return Err(self.error(destination.span, message));
            }
            return self.interlocked(name, (part, start), rest, span);
        }
        let (kind, sync) = match name.strip_suffix("WithGroupSync") {
            Some(kind) => (kind, true),
            None => (name, false),
        };
        let Some((_, barriers)) = BARRIERS.iter().find(|(n, _)| *n == kind) else {
            return Ok(None);
        };
        if !args.is_empty() {
            return Err(self.count_error(args.len(), span));
        }
        if self.stage != Stage::Compute {
            self.stage_error(span, format!("`{name}` works only in a compute shader"));
        } else if !sync {
            self.warning(
                span,
                format!("`{name}` also waits for the other threads in WGSL"),
            );
        }
        let written =
            |g: &Global| matches!(g.ty.resource(), Some(Resource::Texture(t)) if t.writable());
        let textures = self.module.globals.iter().any(written);
        for barrier in *barriers {
            if *barrier == "textureBarrier" && !textures {
                continue;
            }
            let call = Expr::builtin(barrier, Vec::new(), Type::Void);
            self.emit_stmt(Stmt::Eval(call), span);
        }
        Ok(Some(void()))
    }

    /// The atomic operation `name` on `part` of a buffer or of `groupshared` memory. The
    /// statements from `start` on belong to `part`.
    fn interlocked(
        &mut self,
        name: &str,
        (mut part, start): (Expr, usize),
        args: &[ast::Expr],
        span: Span,
    ) -> R<Option<Expr>> {
        let raw = matches!(&part.kind, ExprKind::Index(x, _)
            if matches!(x.ty.resource(), Some(Resource::Buffer { kind: BufferKind::Bytes, .. })));
        let (function, values, gives) = match name {
            "InterlockedAdd" => ("atomicAdd", 1, true),
            "InterlockedAnd" => ("atomicAnd", 1, true),
            "InterlockedOr" => ("atomicOr", 1, true),
            "InterlockedXor" => ("atomicXor", 1, true),
            "InterlockedMin" => ("atomicMin", 1, true),
            "InterlockedMax" => ("atomicMax", 1, true),
            "InterlockedExchange" | "InterlockedExchangeFloat" => ("atomicExchange", 1, true),
            "InterlockedCompareExchange" | "InterlockedCompareExchangeFloatBitwise" => {
                ("compareExchange", 2, true)
            }
            "InterlockedCompareStore" | "InterlockedCompareStoreFloatBitwise" => {
                ("compareExchange", 2, false)
            }
            _ => return Ok(None),
        };
        let with_result = gives && args.len() == values + 1;
        if args.len() != values && !with_result {
            return Err(self.count_error(args.len() + 1, span));
        }
        let mut ty = part.ty.clone();
        ty.erase();
        let exchange = function.ends_with("xchange");
        match ty {
            Type::Scalar(Scalar::Int | Scalar::Uint) => {}
            Type::Scalar(Scalar::Float) if exchange => {}
            _ => {
                let message = format!("`{name}` does not work on {}", type_name(&ty));
                return Err(self.error(span, message));
            }
        }
        let mark = self.pending_len();
        let mut operands = Vec::new();
        for e in &args[..values] {
            operands.push((self.expr(e)?, self.pending_len()));
        }
        let indexes = path_indexes(&mut part).into_iter().map(|i| &*i).collect();
        let mut runs = vec![(indexes, mark)];
        runs.extend(operands.iter().map(|(v, mark)| (vec![v], *mark)));
        self.warn_order(start, runs, span);
        let indexes = path_indexes(&mut part).into_iter().map(|i| (i, mark));
        self.settle(indexes.chain(operands.iter_mut().map(|(v, mark)| (v, *mark))));
        let operands: Vec<Expr> = operands.into_iter().map(|(v, _)| v).collect();
        // A plain number without a minus sign is a uint in dxc, and an int in fxc.
        let unsigned = !self.dialect.fxc
            && self.literal_type(&args[0]) == Some(Scalar::Int)
            && !has_minus(&args[0]);
        let signed = operands[0].ty.scalar().map(Scalar::base) != Some(Scalar::Uint) && !unsigned;
        if raw && signed && matches!(name, "InterlockedMin" | "InterlockedMax") {
            let message = format!("`{name}` with an int is not supported on this buffer");
            return Err(self.unsupported(span, message));
        }
        let mut call = vec![address(part)];
        for (v, a) in operands.into_iter().zip(args) {
            call.push(self.convert(v, &ty, a.span, false));
        }
        let call = Expr::builtin(function, call, ty.clone());
        if !with_result {
            self.emit_stmt(Stmt::Eval(call), span);
            return Ok(Some(void()));
        }
        let target: Target = self.place(&args[values])?;
        let old = self.snapshot(call);
        let old = self.convert(old, &target.value_type(), span, false);
        self.store(&target, old, span);
        Ok(Some(void()))
    }
}

/// The arguments of a WGSL sampling function.
#[derive(Clone)]
struct Call {
    texture: Expr,
    sampler: Expr,
    position: Expr,
    layer: Option<Expr>,
    extra: Vec<Expr>,
    offset: Option<Expr>,
}

impl Call {
    fn arguments(self) -> Vec<Expr> {
        let mut args = vec![self.texture, self.sampler, self.position];
        args.extend(self.layer);
        args.extend(self.extra);
        args.extend(self.offset);
        args
    }
}

/// `e` with the component type `scalar`.
fn to(e: Expr, scalar: Scalar) -> Expr {
    if e.ty.scalar().map(Scalar::base) == Some(scalar) {
        return e;
    }
    Expr {
        ty: e.ty.with_scalar(scalar),
        kind: ExprKind::Convert(Box::new(e)),
    }
}

/// The element `index` of `buffer`, which is a variable or a part of one.
fn element_of(buffer: &Expr, index: Expr) -> Place {
    let (x, access) = match &buffer.kind {
        ExprKind::Var(root) => {
            let path = vec![Access::Index(index)];
            return Place { root: *root, path };
        }
        ExprKind::Field(x, i) => (x, Access::Field(*i)),
        ExprKind::Index(x, i) => (x, Access::Index((**i).clone())),
        _ => unreachable!("a path to a buffer"),
    };
    let mut place = element_of(x, index);
    let end = place.path.len() - 1;
    place.path.insert(end, access);
    place
}

/// `&e`
fn address(e: Expr) -> Expr {
    Expr {
        ty: e.ty.clone(),
        kind: ExprKind::Address(Box::new(e)),
    }
}

/// A call of a built-in function that gives a `u32`.
fn arrayed(name: &'static str, arg: Expr) -> Expr {
    Expr::builtin(name, vec![arg], Type::UINT)
}

/// The texel at `position` of mip level, or sample, `level`.
fn load(texture: Expr, t: &Texture, position: Expr, level: Option<Expr>) -> Expr {
    let mut args = vec![texture, position];
    args.extend(level);
    Expr::builtin("textureLoad", args, t.texel.clone())
}

/// The WebGPU format for a format name of `[[vk::image_format]]`, such as `rgba16f`.
fn vulkan_format(name: &str) -> Option<TextureFormat> {
    let name = match name {
        "r11g11b10f" => "rg11b10ufloat".to_string(),
        "rgb10a2" => "rgb10a2unorm".to_string(),
        "rgb10a2ui" => "rgb10a2uint".to_string(),
        _ => {
            let bits = name.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            let kind = match &name[bits.len()..] {
                "" => "unorm",
                "snorm" => "snorm",
                "f" => "float",
                "i" => "sint",
                "ui" => "uint",
                _ => return None,
            };
            format!("{bits}{kind}")
        }
    };
    TextureFormat::from_name(&name)
}
