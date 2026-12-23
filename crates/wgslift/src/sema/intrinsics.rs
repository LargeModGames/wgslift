//! The HLSL intrinsic functions, lowered to WGSL built-ins.
//!
//! WGSL built-ins take scalars and vectors only, so a component-wise intrinsic on
//! a matrix runs once per WGSL column, which is one HLSL row.

use wgslift_syntax::Span;

use super::expr::{from_scalars, type_name};
use super::has_call;
use super::lowerer::{IntrinsicArg, Lowered, Lowerer};
use crate::ir::{BinaryOp, Expr, ExprKind, Literal, Place, Sample, Stmt};
use crate::types::{SamplerDim, Scalar, Type};

mod bits;

/// Lowers a call of `name` with `args`, or answers that it is not an intrinsic.
pub(crate) fn lower(
    cx: &mut dyn Lowerer,
    name: &str,
    args: Vec<IntrinsicArg>,
    span: Span,
) -> Lowered {
    if let Some(reason) = unsupported(name, args.len()) {
        cx.unsupported(span, format!("`{name}` is not supported: {reason}"));
        return Lowered::Failed;
    }
    let Some(counts) = argument_counts(name) else {
        return Lowered::NotIntrinsic;
    };
    if !counts.contains(&args.len()) {
        let counts: Vec<String> = counts.iter().map(usize::to_string).collect();
        let (takes, found) = (counts.join(" or "), args.len());
        let s = if takes == "1" { "" } else { "s" };
        cx.error(
            span,
            format!("`{name}` takes {takes} argument{s}, found {found}"),
        );
        return Lowered::Failed;
    }
    if cx.stage() != crate::Stage::Fragment {
        let fragment_only = matches!(name, "fwidth" | "clip")
            || name.starts_with("dd")
            || texture_function(name, args.len())
                .is_some_and(|(_, form)| !matches!(form, Form::Level | Form::Grad));
        if fragment_only {
            cx.stage_error(span, format!("`{name}` works only in a pixel shader"));
        }
    }
    if let Some((dim, form)) = texture_function(name, args.len()) {
        return sample(cx, name, dim, form, args);
    }
    let result = if let Some((wgsl, elem, abs_input)) = componentwise(name) {
        lower_componentwise(cx, name, wgsl, elem, abs_input, args, span)
    } else {
        match name {
            "mul" => mul(cx, args, span),
            "pow" => pow(cx, args, span),
            "fmod" => fmod(cx, args, span),
            "log10" => log10(cx, args, span),
            "sign" => sign(cx, args, span),
            "dot" => dot(cx, args, span),
            "dot2add" => dot2add(cx, args),
            "length" | "distance" | "normalize" | "reflect" => geometric(cx, name, args, span),
            "cross" => cross(cx, args),
            "determinant" | "transpose" => matrix_function(cx, name, args),
            "all" | "any" => all_any(cx, name, args),
            "and" | "or" => and_or(cx, name, args, span),
            "select" => select_function(cx, args, span),
            "isnan" | "isinf" | "isfinite" | "isnormal" => bits::classify(cx, name, args, span),
            "refract" | "faceforward" => refract_faceforward(cx, name, args, span),
            "ldexp" | "rcp" | "mad" => arithmetic(cx, name, args, span),
            "frexp" => frexp(cx, args, span),
            "dst" => dst(cx, args),
            "D3DCOLORtoUBYTE4" => color_to_ubyte4(cx, args),
            "lit" => lit(cx, args),
            "modf" => modf(cx, args, span),
            "sincos" => sincos(cx, args, span),
            "clip" => clip(cx, args, span),
            "NonUniformResourceIndex" => {
                let index = args.into_iter().next().expect("one argument");
                param(cx, name, index, &Type::Scalar(Scalar::Uint))
            }
            _ => bits::lower(cx, name, args, span),
        }
    };
    match result {
        Some(expr) if name == "clamp" => Lowered::Done(clamp_as_min_max(cx, expr)),
        Some(expr) => Lowered::Done(expr),
        None => Lowered::Failed,
    }
}

/// How many arguments an intrinsic takes; `None` for a name that is not one.
fn argument_counts(name: &str) -> Option<&'static [usize]> {
    Some(match name {
        "D3DCOLORtoUBYTE4"
        | "NonUniformResourceIndex"
        | "abs"
        | "acos"
        | "all"
        | "any"
        | "asfloat"
        | "asfloat16"
        | "asin"
        | "asint"
        | "asint16"
        | "asuint"
        | "asuint16"
        | "atan"
        | "ceil"
        | "clip"
        | "cos"
        | "cosh"
        | "countbits"
        | "ddx"
        | "ddx_coarse"
        | "ddx_fine"
        | "ddy"
        | "ddy_coarse"
        | "ddy_fine"
        | "degrees"
        | "determinant"
        | "exp"
        | "exp2"
        | "f16tof32"
        | "f32tof16"
        | "firstbithigh"
        | "firstbitlow"
        | "floor"
        | "frac"
        | "fwidth"
        | "isfinite"
        | "isinf"
        | "isnan"
        | "isnormal"
        | "length"
        | "log"
        | "log10"
        | "log2"
        | "normalize"
        | "pack_clamp_s8"
        | "pack_clamp_u8"
        | "pack_s8"
        | "pack_u8"
        | "radians"
        | "rcp"
        | "reversebits"
        | "round"
        | "rsqrt"
        | "saturate"
        | "sign"
        | "sin"
        | "sinh"
        | "sqrt"
        | "tan"
        | "tanh"
        | "transpose"
        | "trunc"
        | "unpack_s8s16"
        | "unpack_s8s32"
        | "unpack_u8u16"
        | "unpack_u8u32" => &[1],
        "AddUint64" | "and" | "atan2" | "cross" | "distance" | "dot" | "dst" | "fmod" | "frexp"
        | "ldexp" | "max" | "min" | "modf" | "mul" | "or" | "pow" | "reflect" | "step" => &[2],
        "clamp" | "dot2add" | "dot4add_i8packed" | "dot4add_u8packed" | "faceforward" | "fma"
        | "lerp" | "lit" | "mad" | "msad4" | "refract" | "select" | "sincos" | "smoothstep" => &[3],
        "tex1D" | "tex2D" | "tex3D" | "texCUBE" => &[2, 4],
        "tex1Dgrad" | "tex2Dgrad" | "tex3Dgrad" | "texCUBEgrad" => &[4],
        "tex1Dbias" | "tex1Dlod" | "tex1Dproj" | "tex2Dbias" | "tex2Dlod" | "tex2Dproj"
        | "tex3Dbias" | "tex3Dlod" | "tex3Dproj" | "texCUBEbias" | "texCUBElod" | "texCUBEproj" => {
            &[2]
        }
        _ => return None,
    })
}

/// `name` is an intrinsic that takes `count` arguments.
pub(crate) fn takes(name: &str, count: usize) -> bool {
    argument_counts(name).is_some_and(|counts| counts.contains(&count))
}

/// Why WGSL cannot express an intrinsic.
fn unsupported(name: &str, arity: usize) -> Option<&'static str> {
    Some(match name {
        "noise" => "it exists only in texture shaders (tx_1_0)",
        "asdouble" => "WGSL has no 64-bit floats",
        "asuint" if arity == 3 => {
            "with three arguments it splits a double, and WGSL has no 64-bit floats"
        }
        "EvaluateAttributeAtCentroid"
        | "EvaluateAttributeAtSample"
        | "EvaluateAttributeCentroid"
        | "EvaluateAttributeSnapped" => "WGSL has the value of an input at one position only",
        "GetAttributeAtVertex" => "WGSL has no input values of the single vertices",
        "GetRenderTargetSampleCount" | "GetRenderTargetSamplePosition" => {
            "WGSL cannot read the samples of the render target"
        }
        "IsHelperLane" => "WGSL cannot tell the helper invocations from the others",
        "abort" | "errorf" | "printf" => "WGSL has no debug messages",
        "Process2DQuadTessFactorsAvg"
        | "Process2DQuadTessFactorsMax"
        | "Process2DQuadTessFactorsMin"
        | "ProcessIsolineTessFactors"
        | "ProcessQuadTessFactorsAvg"
        | "ProcessQuadTessFactorsMax"
        | "ProcessQuadTessFactorsMin"
        | "ProcessTriTessFactorsAvg"
        | "ProcessTriTessFactorsMax"
        | "ProcessTriTessFactorsMin" => "WGSL has no hull shaders",
        "CheckAccessFullyMapped" => "WGSL has no status of a texture access",
        "DispatchMesh" | "SetMeshOutputCounts" => "WGSL has no mesh shaders",
        "WaveMatch"
        | "WaveMultiPrefixBitAnd"
        | "WaveMultiPrefixBitOr"
        | "WaveMultiPrefixBitXor"
        | "WaveMultiPrefixCountBits"
        | "WaveMultiPrefixProduct"
        | "WaveMultiPrefixSum" => "WGSL has no operations for a mask of lanes",
        "AcceptHitAndEndSearch"
        | "AllocateRayQuery"
        | "CallShader"
        | "DispatchRaysDimensions"
        | "DispatchRaysIndex"
        | "GeometryIndex"
        | "HitKind"
        | "IgnoreHit"
        | "InstanceID"
        | "InstanceIndex"
        | "ObjectRayDirection"
        | "ObjectRayOrigin"
        | "ObjectToWorld"
        | "ObjectToWorld3x4"
        | "ObjectToWorld4x3"
        | "PrimitiveIndex"
        | "RayFlags"
        | "RayTCurrent"
        | "RayTMin"
        | "ReportHit"
        | "TraceRay"
        | "WorldRayDirection"
        | "WorldRayOrigin"
        | "WorldToObject"
        | "WorldToObject3x4"
        | "WorldToObject4x3" => "WGSL has no ray tracing",
        _ => return None,
    })
}

/// HLSL's `clamp(x, low, high)` is `min(max(x, low), high)`, also when `low` is
/// above `high`. WGSL rejects a constant `clamp` with `low` above `high`. There fxc
/// and dxc compute `low` for three constants with `x` below `low`, but dxc not for
/// uints.
fn clamp_as_min_max(cx: &dyn Lowerer, e: Expr) -> Expr {
    match e.kind {
        ExprKind::Builtin("clamp", args) if args.len() == 3 => {
            let [x, low, high]: [Expr; 3] = args.try_into().expect("three arguments");
            let below = |a: &Expr, b: &Expr| {
                let bools = e.ty.with_scalar(Scalar::Bool);
                binary(BinaryOp::Lt, a.clone(), b.clone(), bools)
            };
            let x_below = below(&x, &low);
            let swapped = cx.constant(&below(&high, &low));
            let swapped = swapped.is_some_and(|c| c.contains(&Literal::Bool(true)));
            let signed = e.ty.scalar() != Some(Scalar::Uint);
            let to_low = signed && swapped && cx.constant(&x).is_some();
            let max = call("max", vec![x, low.clone()], e.ty.clone());
            let clamped = call("min", vec![max, high], e.ty);
            if to_low {
                select(x_below, low, clamped)
            } else {
                clamped
            }
        }
        ExprKind::Construct(parts) => {
            let columns = parts.into_iter().map(|p| clamp_as_min_max(cx, p));
            Expr {
                kind: ExprKind::Construct(columns.collect()),
                ty: e.ty,
            }
        }
        kind => Expr { kind, ty: e.ty },
    }
}

/// The component types an intrinsic takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Elem {
    /// Bool only: a number converts to whether it is not 0.
    Bool,
    /// Float only: other inputs convert to float.
    Float,
    /// Int, uint or float. Bools alone become floats.
    Number,
    /// The widest type of the inputs.
    Any,
}

/// The shape of an argument or a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// A vector of this size; 1 is a scalar.
    Vector(u8),
    /// An HLSL matrix of rows and columns.
    Matrix(u8, u8),
}

impl Shape {
    fn of(ty: &Type) -> Option<Shape> {
        match ty {
            Type::Scalar(_) => Some(Shape::Vector(1)),
            Type::Vector(_, n) => Some(Shape::Vector(*n)),
            Type::Matrix { rows, cols, .. } => Some(Shape::Matrix(*rows, *cols)),
            _ => None,
        }
    }

    fn ty(self, scalar: Scalar) -> Type {
        match self {
            Shape::Vector(n) => Type::vector(scalar, n),
            Shape::Matrix(rows, cols) => Type::Matrix { scalar, rows, cols },
        }
    }
}

/// The intrinsics that map one to one to a component-wise WGSL built-in: the
/// WGSL name, the component types, and whether the first input takes `abs()`
/// under `abs_domain_math`.
fn componentwise(name: &str) -> Option<(&'static str, Elem, bool)> {
    use Elem::{Float, Number};
    Some(match name {
        "abs" => ("abs", Number, false),
        "saturate" => ("saturate", Float, false),
        "frac" => ("fract", Float, false),
        "rsqrt" => ("inverseSqrt", Float, true),
        "sqrt" => ("sqrt", Float, true),
        "log" => ("log", Float, true),
        "log2" => ("log2", Float, true),
        "exp" => ("exp", Float, false),
        "exp2" => ("exp2", Float, false),
        // Direct3D takes one derivative for each 2x2 quad; `dpdx` leaves the choice open.
        "ddx" | "ddx_coarse" => ("dpdxCoarse", Float, false),
        "ddy" | "ddy_coarse" => ("dpdyCoarse", Float, false),
        "ddx_fine" => ("dpdxFine", Float, false),
        "ddy_fine" => ("dpdyFine", Float, false),
        "fwidth" => ("fwidthCoarse", Float, false),
        "sin" => ("sin", Float, false),
        "cos" => ("cos", Float, false),
        "tan" => ("tan", Float, false),
        "sinh" => ("sinh", Float, false),
        "cosh" => ("cosh", Float, false),
        "tanh" => ("tanh", Float, false),
        "asin" => ("asin", Float, false),
        "acos" => ("acos", Float, false),
        "atan" => ("atan", Float, false),
        "floor" => ("floor", Float, false),
        "ceil" => ("ceil", Float, false),
        "round" => ("round", Float, false),
        "trunc" => ("trunc", Float, false),
        "degrees" => ("degrees", Float, false),
        "radians" => ("radians", Float, false),
        "atan2" => ("atan2", Float, false),
        "step" => ("step", Float, false),
        "min" => ("min", Number, false),
        "max" => ("max", Number, false),
        "fma" => ("fma", Float, false),
        "lerp" => ("mix", Float, false),
        "smoothstep" => ("smoothstep", Float, false),
        "clamp" => ("clamp", Number, false),
        _ => return None,
    })
}

fn lower_componentwise(
    cx: &mut dyn Lowerer,
    name: &str,
    wgsl: &'static str,
    elem: Elem,
    abs_input: bool,
    args: Vec<IntrinsicArg>,
    span: Span,
) -> Option<Expr> {
    let (shape, scalar) = common(cx, name, &args, elem, span)?;
    let values = fit(cx, args, shape, scalar);
    let abs = abs_input && cx.dialect().abs_domain_math;
    // FXC folds the `round` of a constant to the number above a half in every model.
    let half_up = wgsl == "round"
        && (cx.dialect().legacy_intrinsics
            || cx.dialect().fxc && cx.constant(&values[0]).is_some());
    Some(apply(
        cx,
        shape,
        scalar,
        values,
        &mut |cx, mut parts, ty| {
            if abs {
                abs_first(&mut parts);
            }
            if half_up {
                let half = splat(Expr::float(0.5), ty);
                let x = binary(BinaryOp::Add, parts.remove(0), half, ty.clone());
                return call("floor", vec![x], ty.clone());
            }
            if wgsl == "smoothstep" && !distinct_edges(cx, &parts) {
                return step_between(cx, parts, ty);
            }
            call(wgsl, parts, ty.clone())
        },
    ))
}

/// Two constant edges that differ in every component. For equal edges, also -0 and 0,
/// the WGSL `smoothstep` is an error or has any value, also outside 0 to 1.
fn distinct_edges(cx: &dyn Lowerer, args: &[Expr]) -> bool {
    let (low, high) = (cx.constant(&args[0]), cx.constant(&args[1]));
    let differ = |pair| matches!(pair, (Literal::Float(a), Literal::Float(b)) if a != b);
    low.zip(high)
        .is_some_and(|(low, high)| low.into_iter().zip(high).all(differ))
}

/// `smoothstep` written out, as fxc compiles it. Between equal edges it is a step:
/// drivers have no exact value for a division by a constant 0. The bits tell 0 from
/// -0, where the sign of the quotient counts.
fn step_between(cx: &mut dyn Lowerer, args: Vec<Expr>, ty: &Type) -> Expr {
    let [low, high, x]: [Expr; 3] = args.try_into().expect("three arguments");
    let (low, high, x) = (repeat(cx, low), repeat(cx, high), repeat(cx, x));
    let of = |op, a, b| binary(op, a, b, ty.clone());
    let bools = ty.with_scalar(Scalar::Bool);
    let bits = |x: &Expr| bitcast(x.clone(), Scalar::Uint);
    let equal = binary(BinaryOp::Eq, bits(&low), bits(&high), bools.clone());
    let above = binary(BinaryOp::Gt, x.clone(), low.clone(), bools);
    let from_low = of(BinaryOp::Sub, x, low.clone());
    let ratio = of(BinaryOp::Div, from_low, of(BinaryOp::Sub, high, low));
    let ratio = call("saturate", vec![ratio], ty.clone());
    let t = cx.temp(select(equal, convert(above, Scalar::Float), ratio));
    let number = |f| splat(Expr::float(f), ty);
    let twice = of(BinaryOp::Mul, number(2.0), t.clone());
    let factor = of(BinaryOp::Sub, number(3.0), twice);
    of(BinaryOp::Mul, of(BinaryOp::Mul, t.clone(), t), factor)
}

/// The common shape and component type of `args`, as HLSL converts them: scalars
/// splat, and vectors and matrices truncate to the smallest.
fn common(
    cx: &mut dyn Lowerer,
    name: &str,
    args: &[IntrinsicArg],
    elem: Elem,
    span: Span,
) -> Option<(Shape, Scalar)> {
    let mut size = None::<u8>;
    let mut matrix = None::<(u8, u8)>;
    for a in args {
        match Shape::of(&a.value.ty) {
            Some(Shape::Vector(1)) => {}
            Some(Shape::Vector(n)) => size = Some(size.map_or(n, |s| s.min(n))),
            Some(Shape::Matrix(r, c)) => {
                matrix = Some(matrix.map_or((r, c), |(mr, mc)| (mr.min(r), mc.min(c))));
            }
            None => {
                cx.error(
                    a.span,
                    format!("`{name}` takes scalars, vectors and matrices"),
                );
                return None;
            }
        }
    }
    let shape = match (matrix, size) {
        (Some(_), Some(_)) => {
            cx.error(span, format!("`{name}` cannot mix vectors and matrices"));
            return None;
        }
        (Some((rows, cols)), None) => Shape::Matrix(rows, cols),
        (None, size) => Shape::Vector(size.unwrap_or(1)),
    };
    let widest = args.iter().filter_map(|a| a.value.ty.scalar()).max();
    let scalar = match (elem, widest) {
        (Elem::Bool, _) => Scalar::Bool,
        (Elem::Any, Some(s)) => s,
        (Elem::Number, Some(s)) if s != Scalar::Bool => s,
        _ => Scalar::Float,
    };
    Some((shape, scalar))
}

/// Coerces every argument to `shape`. Under a matrix shape a scalar stays a scalar,
/// and `apply` splats it per column.
fn fit(cx: &mut dyn Lowerer, args: Vec<IntrinsicArg>, shape: Shape, scalar: Scalar) -> Vec<Expr> {
    args.into_iter()
        .map(|a| {
            let to = match shape {
                Shape::Matrix(..) if a.value.ty.size() == Some(1) => Type::Scalar(scalar),
                _ => shape.ty(scalar),
            };
            cx.coerce(a.value, &to, a.span)
        })
        .collect()
}

/// Builds one result from parts that all have the given type.
type Build<'a> = dyn FnMut(&mut dyn Lowerer, Vec<Expr>, &Type) -> Expr + 'a;

/// Builds the result with `f`, once for a scalar or vector shape and once per
/// WGSL column for a matrix shape. The parts that `f` gets all have its type.
fn apply(
    cx: &mut dyn Lowerer,
    shape: Shape,
    scalar: Scalar,
    args: Vec<Expr>,
    f: &mut Build<'_>,
) -> Expr {
    let (rows, cols) = match shape {
        Shape::Vector(n) => return f(cx, args, &Type::vector(scalar, n)),
        Shape::Matrix(rows, cols) => (rows, cols),
    };
    let args: Vec<Expr> = args.into_iter().map(|a| share(cx, a)).collect();
    let column_ty = Type::vector(scalar, cols);
    let mut columns = Vec::new();
    for i in 0..rows {
        let parts = args
            .iter()
            .map(|a| match a.ty {
                Type::Matrix { .. } => a.clone().row(i),
                _ => splat(
                    a.clone(),
                    &Type::vector(a.ty.scalar().unwrap_or(scalar), cols),
                ),
            })
            .collect();
        columns.push(f(cx, parts, &column_ty));
    }
    let scalar = columns[0].ty.scalar().unwrap_or(scalar);
    Expr::construct(columns, Type::Matrix { scalar, rows, cols })
}

/// Checks that the arguments are scalars or vectors, then coerces them to their
/// common shape. Answers the size, the component type and the values.
fn vectors(
    cx: &mut dyn Lowerer,
    name: &str,
    args: Vec<IntrinsicArg>,
    elem: Elem,
    span: Span,
) -> Option<(u8, Scalar, Vec<Expr>)> {
    let (shape, scalar) = common(cx, name, &args, elem, span)?;
    let Shape::Vector(size) = shape else {
        cx.error(span, format!("`{name}` does not take a matrix"));
        return None;
    };
    let values = fit(cx, args, shape, scalar);
    Some((size, scalar, values))
}

/// Coerces an argument to a scalar or a vector type: a scalar splats, and a longer
/// vector is truncated to a vector.
fn param(cx: &mut dyn Lowerer, name: &str, arg: IntrinsicArg, to: &Type) -> Option<Expr> {
    let wanted = to.size().expect("a scalar or a vector");
    let fits = |n: u8| n == 1 || (wanted > 1 && n >= wanted);
    if arg.value.ty.size().is_some_and(fits) {
        return Some(cx.coerce(arg.value, to, arg.span));
    }
    let found = type_name(&arg.value.ty);
    let message = format!("`{name}` takes {} here, not {found}", type_name(to));
    cx.error(arg.span, message);
    None
}

/// `mul` after the matrix model: HLSL rows are WGSL columns, so the WGSL operands
/// of a matrix product swap. What is not a WGSL matrix multiplies row by row.
fn mul(cx: &mut dyn Lowerer, args: Vec<IntrinsicArg>, span: Span) -> Option<Expr> {
    let shapes = [Shape::of(&args[0].value.ty), Shape::of(&args[1].value.ty)];
    let (a, b) = match shapes {
        [Some(Shape::Vector(1)), Some(_)] | [Some(_), Some(Shape::Vector(1))] => {
            let (shape, scalar) = common(cx, "mul", &args, Elem::Number, span)?;
            let values = fit(cx, args, shape, scalar);
            return Some(apply(cx, shape, scalar, values, &mut |cx, mut p, _| {
                let y = p.pop().unwrap();
                product(cx, p.pop().unwrap(), y)
            }));
        }
        [Some(a), Some(b)] => (a, b),
        _ => {
            let bad = if shapes[0].is_none() {
                &args[0]
            } else {
                &args[1]
            };
            cx.error(bad.span, "`mul` takes scalars, vectors and matrices".into());
            return None;
        }
    };
    if let (Shape::Vector(_), Shape::Vector(_)) = (a, b) {
        return dot(cx, args, span);
    }
    let widest = args.iter().filter_map(|a| a.value.ty.scalar()).max();
    let scalar = widest
        .filter(|s| *s != Scalar::Bool)
        .unwrap_or(Scalar::Float);
    let mut args = args.into_iter();
    let (x, y) = (args.next().unwrap(), args.next().unwrap());
    // The operands with their common inner size `k`, and the type of the result.
    let (left, right, k, ty) = match (a, b) {
        (Shape::Vector(n), Shape::Matrix(rows, cols)) => {
            let k = n.min(rows);
            let ty = Shape::Vector(cols);
            (Shape::Vector(k), Shape::Matrix(k, cols), k, ty)
        }
        (Shape::Matrix(rows, cols), Shape::Vector(n)) => {
            let k = n.min(cols);
            let ty = Shape::Vector(rows);
            (Shape::Matrix(rows, k), Shape::Vector(k), k, ty)
        }
        (Shape::Matrix(rows, k1), Shape::Matrix(k2, cols)) => {
            let k = k1.min(k2);
            let ty = Shape::Matrix(rows, cols);
            (Shape::Matrix(rows, k), Shape::Matrix(k, cols), k, ty)
        }
        (Shape::Vector(_), Shape::Vector(_)) => unreachable!("handled as a dot product"),
    };
    let ty = ty.ty(scalar);
    let l = cx.coerce(x.value, &left.ty(scalar), x.span);
    let r = cx.coerce(y.value, &right.ty(scalar), y.span);
    let in_wgsl = |s: Shape| matches!(s, Shape::Vector(_)) || s.ty(scalar).is_wgsl_matrix();
    if in_wgsl(left) && in_wgsl(right) && !cx.dialect().legacy_multiply {
        return Some(binary(BinaryOp::MatMul, r, l, ty));
    }
    let (l, r) = (repeat(cx, l), repeat(cx, r));
    Some(match (left, right) {
        (Shape::Vector(_), _) => rows_times(cx, &l, &r, k),
        (Shape::Matrix(rows, _), Shape::Vector(_)) => {
            let dots = (0..rows).map(|c| dot_of(cx, r.clone(), l.clone().row(c)));
            from_scalars(dots.collect(), &ty)
        }
        (Shape::Matrix(rows, _), _) => {
            let rows = (0..rows).map(|c| rows_times(cx, &l.clone().row(c), &r, k));
            Expr::construct(rows.collect(), ty)
        }
    })
}

fn dot(cx: &mut dyn Lowerer, args: Vec<IntrinsicArg>, span: Span) -> Option<Expr> {
    let (size, _, mut values) = vectors(cx, "dot", args, Elem::Number, span)?;
    let b = values.pop().unwrap();
    let a = values.pop().unwrap();
    Some(if size == 1 {
        product(cx, a, b)
    } else {
        dot_of(cx, a, b)
    })
}

/// `dot2add(a, b, c)` is `dot(a, b) + c`.
fn dot2add(cx: &mut dyn Lowerer, args: Vec<IntrinsicArg>) -> Option<Expr> {
    let float2 = Type::Vector(Scalar::Float, 2);
    let types = [&float2, &float2, &Type::FLOAT];
    let mut values = Vec::new();
    for (a, ty) in args.into_iter().zip(types) {
        values.push(param(cx, "dot2add", a, ty)?);
    }
    let [a, b, c]: [Expr; 3] = values.try_into().expect("three arguments");
    Some(binary(BinaryOp::Add, dot_of(cx, a, b), c, Type::FLOAT))
}

fn geometric(
    cx: &mut dyn Lowerer,
    name: &str,
    args: Vec<IntrinsicArg>,
    span: Span,
) -> Option<Expr> {
    let (wgsl, to_scalar) = match name {
        "length" => ("length", true),
        "distance" => ("distance", true),
        "normalize" => ("normalize", false),
        _ => ("reflect", false),
    };
    let (size, scalar, mut values) = vectors(cx, name, args, Elem::Float, span)?;
    let ty = if to_scalar {
        Type::FLOAT
    } else {
        Type::vector(scalar, size)
    };
    if wgsl == "normalize" && size == 1 {
        let x = values.pop().unwrap();
        if cx.dialect().legacy_multiply {
            return Some(call("sign", vec![x], ty));
        }
        let x = repeat(cx, x);
        let square = product(cx, x.clone(), x.clone());
        return Some(product(
            cx,
            x,
            call("inverseSqrt", vec![square], ty.clone()),
        ));
    }
    if wgsl == "normalize" && cx.dialect().legacy_multiply {
        // `x * rsqrt(dot(x, x))`, where the zero components of `x` stay 0.
        let x = repeat(cx, values.pop().unwrap());
        let zero = splat(zero(Scalar::Float), &ty);
        let is_zero = binary(
            BinaryOp::Eq,
            x.clone(),
            zero.clone(),
            ty.with_scalar(Scalar::Bool),
        );
        return Some(select(is_zero, zero, call(wgsl, vec![x], ty)));
    }
    if wgsl == "reflect" {
        return Some(on_vectors(wgsl, values, ty));
    }
    Some(call(wgsl, values, ty))
}

/// A call of a WGSL built-in that takes no scalars: a scalar is the x of a vector.
fn on_vectors(wgsl: &'static str, mut values: Vec<Expr>, ty: Type) -> Expr {
    if ty.size() != Some(1) {
        return call(wgsl, values, ty);
    }
    let float2 = Type::Vector(Scalar::Float, 2);
    let count = if wgsl == "faceForward" { 3 } else { 2 };
    for x in &mut values[..count] {
        *x = Expr::construct(vec![x.clone(), Expr::float(0.0)], float2.clone());
    }
    call(wgsl, values, float2).swizzle(vec![0])
}

fn cross(cx: &mut dyn Lowerer, args: Vec<IntrinsicArg>) -> Option<Expr> {
    let float3 = Type::Vector(Scalar::Float, 3);
    let mut values = Vec::new();
    for a in args {
        values.push(param(cx, "cross", a, &float3)?);
    }
    Some(call("cross", values, float3))
}

/// Whether `value` is a float constant without a 0.
fn never_zero(cx: &dyn Lowerer, value: &Expr) -> bool {
    cx.constant(value).is_some_and(|parts| {
        let nonzero = |p: &Literal| matches!(p, Literal::Float(f) if *f != 0.0);
        parts.iter().all(nonzero)
    })
}

/// `pow`. A small whole constant exponent becomes products, which keep the sign of
/// the base as fxc does. Otherwise the base takes `abs()` under `abs_domain_math`,
/// like the D3D9 `pow` instruction.
fn pow(cx: &mut dyn Lowerer, args: Vec<IntrinsicArg>, span: Span) -> Option<Expr> {
    let (shape, scalar) = common(cx, "pow", &args, Elem::Float, span)?;
    let power = small_power(cx, &args[1].value);
    let mut values = fit(cx, args, shape, scalar);
    if let Some(n) = power {
        values.pop();
        return Some(apply(cx, shape, scalar, values, &mut |cx, mut p, ty| {
            let one = || splat(Expr::float(1.0), ty);
            if n == 0 {
                return one();
            }
            let times =
                |a: &Expr, b: &Expr| binary(BinaryOp::Mul, a.clone(), b.clone(), ty.clone());
            let x = share(cx, p.pop().unwrap());
            let mut square = |x: &Expr| share(cx, times(x, x));
            let result = match n.unsigned_abs() {
                1 => x,
                2 => times(&x, &x),
                3 => times(&times(&x, &x), &x),
                4 => {
                    let x2 = square(&x);
                    times(&x2, &x2)
                }
                5 => {
                    let x2 = square(&x);
                    times(&times(&x2, &x2), &x)
                }
                6 => {
                    let x2 = square(&x);
                    times(&times(&x2, &x2), &x2)
                }
                _ => {
                    let x2 = square(&x);
                    let x4 = square(&x2);
                    times(&x4, &x4)
                }
            };
            if n < 0 {
                quotient(cx, one(), result)
            } else {
                result
            }
        }));
    }
    let base = cx.constant(&values[0]);
    // fxc and dxc compute `pow` of two constants, also for a negative base.
    let constant = base.is_some() && cx.constant(&values[1]).is_some();
    let abs = cx.dialect().abs_domain_math && !constant;
    let legacy = cx.dialect().legacy_multiply && !constant;
    // For fxc a constant 0 to any power is 0.
    let zero_base = base.is_some_and(|x| {
        x.iter()
            .all(|c| matches!(c, Literal::Float(f) if *f == 0.0))
    });
    Some(apply(cx, shape, scalar, values, &mut |cx, mut p, ty| {
        if legacy && zero_base {
            drop_value(cx, p.pop().unwrap());
            return splat(zero(Scalar::Float), ty);
        }
        let exact = !legacy || p.iter().any(|v| never_zero(cx, v));
        if abs {
            abs_first(&mut p);
        }
        if exact {
            return call("pow", p, ty.clone());
        }
        // `exp2(y * log2(x))` is 1 for a 0 in `y`, and WGSL has no value for `pow(0, 0)`.
        let y = repeat(cx, p.pop().unwrap());
        let none = splat(zero(Scalar::Float), ty);
        let is_zero = binary(BinaryOp::Eq, y.clone(), none, ty.with_scalar(Scalar::Bool));
        p.push(y);
        select(
            is_zero,
            splat(Expr::float(1.0), ty),
            call("pow", p, ty.clone()),
        )
    }))
}

/// A constant exponent that fxc turns into products, the same for all components.
fn small_power(cx: &dyn Lowerer, e: &Expr) -> Option<i32> {
    let value = cx.constant(e)?;
    let number = |c: &Literal| match *c {
        Literal::Int(n) => Some(n as f32),
        Literal::Uint(n) => Some(n as f32),
        Literal::Float(f) => Some(f),
        Literal::Bool(_) => None,
    };
    let n = number(&value[0])?;
    let whole = n.fract() == 0.0 && value.iter().all(|c| number(c) == Some(n));
    (whole && (-4.0..=8.0).contains(&n) && n != 7.0).then_some(n as i32)
}

fn fmod(cx: &mut dyn Lowerer, args: Vec<IntrinsicArg>, span: Span) -> Option<Expr> {
    let (shape, scalar) = common(cx, "fmod", &args, Elem::Float, span)?;
    let values = fit(cx, args, shape, scalar);
    Some(apply(cx, shape, scalar, values, &mut |cx, p, _| {
        let [x, y] = p.try_into().expect("two arguments");
        fraction_times(cx, x, y)
    }))
}

/// The fraction of `x / y` with its sign, times `y`. The WGSL `%` is
/// `x - y * trunc(x / y)`, which rounds another way.
fn fraction_times(cx: &mut dyn Lowerer, x: Expr, y: Expr) -> Expr {
    let ty = x.ty.clone();
    let y = repeat(cx, y);
    let ratio = quotient(cx, x, y.clone());
    let ratio = cx.temp(ratio);
    let whole = call("trunc", vec![ratio.clone()], ty.clone());
    let fraction = binary(BinaryOp::Sub, ratio, whole, ty);
    product(cx, fraction, y)
}

/// WGSL has no `log10`: it is `log2(x) * log10(2)`.
fn log10(cx: &mut dyn Lowerer, args: Vec<IntrinsicArg>, span: Span) -> Option<Expr> {
    let (shape, scalar) = common(cx, "log10", &args, Elem::Float, span)?;
    let values = fit(cx, args, shape, scalar);
    let abs = cx.dialect().abs_domain_math;
    Some(apply(cx, shape, scalar, values, &mut |_, mut p, ty| {
        if abs {
            abs_first(&mut p);
        }
        let factor = splat(Expr::float(std::f32::consts::LOG10_2), ty);
        binary(
            BinaryOp::Mul,
            call("log2", p, ty.clone()),
            factor,
            ty.clone(),
        )
    }))
}

/// HLSL `sign` returns int components for every input; WGSL keeps the input type.
fn sign(cx: &mut dyn Lowerer, args: Vec<IntrinsicArg>, span: Span) -> Option<Expr> {
    let (shape, scalar) = common(cx, "sign", &args, Elem::Number, span)?;
    let values = fit(cx, args, shape, scalar);
    Some(apply(cx, shape, scalar, values, &mut |_, mut p, ty| {
        let result = match scalar {
            Scalar::Uint => {
                p.push(splat(uint(1), ty));
                call("min", p, ty.clone())
            }
            _ => call("sign", p, ty.clone()),
        };
        if scalar == Scalar::Int {
            return result;
        }
        convert(result, Scalar::Int)
    }))
}

fn matrix_function(cx: &mut dyn Lowerer, name: &str, args: Vec<IntrinsicArg>) -> Option<Expr> {
    let a = args.into_iter().next().unwrap();
    let (wgsl, ty) = match (name, &a.value.ty) {
        // A scalar is a matrix of one element.
        ("determinant", Type::Scalar(_)) => {
            return Some(cx.coerce(a.value, &Type::FLOAT, a.span));
        }
        ("transpose", Type::Scalar(_)) => return Some(a.value),
        ("determinant", Type::Matrix { rows, cols, .. }) => {
            let size = *rows.min(cols);
            let value = cx.coerce(a.value.clone(), &Type::matrix(size, size), a.span);
            if size == 1 {
                return Some(value.row(0));
            }
            return Some(call("determinant", vec![value], Type::FLOAT));
        }
        ("transpose", &Type::Matrix { scalar, rows, cols }) => {
            let ty = Type::Matrix {
                scalar,
                rows: cols,
                cols: rows,
            };
            if !ty.is_wgsl_matrix() {
                let m = share(cx, a.value);
                let columns = (0..cols).flat_map(|c| (0..rows).map(move |r| (r, c)));
                let parts = columns.map(|(r, c)| m.clone().row(r).swizzle(vec![c]));
                return Some(from_scalars(parts.collect(), &ty));
            }
            ("transpose", ty)
        }
        (_, ty) => {
            let found = type_name(ty);
            cx.error(a.span, format!("`{name}` takes a matrix, not {found}"));
            return None;
        }
    };
    Some(call(wgsl, vec![a.value], ty))
}

/// `all` and `any` take numbers in HLSL and bools in WGSL, so a number is first
/// compared with zero.
fn all_any(cx: &mut dyn Lowerer, name: &str, args: Vec<IntrinsicArg>) -> Option<Expr> {
    let a = args.into_iter().next().unwrap();
    if !a.value.ty.is_numeric() {
        cx.error(
            a.span,
            format!("`{name}` takes scalars, vectors and matrices"),
        );
        return None;
    }
    let (wgsl, join) = if name == "all" {
        ("all", BinaryOp::And)
    } else {
        ("any", BinaryOp::Or)
    };
    Some(reduce(cx, wgsl, join, BinaryOp::Ne, a.value))
}

/// `and(a, b)` and `or(a, b)` work by component and compute both sides.
fn and_or(cx: &mut dyn Lowerer, name: &str, args: Vec<IntrinsicArg>, span: Span) -> Option<Expr> {
    let (shape, scalar) = common(cx, name, &args, Elem::Bool, span)?;
    let values = fit(cx, args, shape, scalar);
    let op = if name == "and" {
        BinaryOp::And
    } else {
        BinaryOp::Or
    };
    Some(apply(cx, shape, scalar, values, &mut |_, mut p, ty| {
        let b = p.pop().unwrap();
        binary(op, p.pop().unwrap(), b, ty.clone())
    }))
}

/// `select(cond, a, b)`: `a` where `cond` is true, by component.
fn select_function(cx: &mut dyn Lowerer, mut args: Vec<IntrinsicArg>, span: Span) -> Option<Expr> {
    let (shape, _) = common(cx, "select", &args, Elem::Any, span)?;
    let cond = args.remove(0);
    let (_, scalar) = common(cx, "select", &args, Elem::Any, span)?;
    let bools = match cond.value.ty.size() {
        Some(1) => Type::BOOL,
        _ => shape.ty(Scalar::Bool),
    };
    let mut values = vec![cx.coerce(cond.value, &bools, cond.span)];
    values.extend(fit(cx, args, shape, scalar));
    Some(apply(cx, shape, scalar, values, &mut |_, mut p, _| {
        let (reject, accept) = (p.pop().unwrap(), p.pop().unwrap());
        select(p.pop().unwrap(), accept, reject)
    }))
}

/// Tests every component of `value` against zero with `cmp` (a bool is its own
/// test) and joins the answers with the WGSL `all` or `any`. Matrix columns are
/// joined with `join`.
fn reduce(
    cx: &mut dyn Lowerer,
    wgsl: &'static str,
    join: BinaryOp,
    cmp: BinaryOp,
    value: Expr,
) -> Expr {
    if let Type::Matrix { rows, .. } = value.ty {
        let m = share(cx, value);
        let mut result = None;
        for i in 0..rows {
            let test = reduce(cx, wgsl, join, cmp, m.clone().row(i));
            result = Some(match result {
                None => test,
                Some(acc) => binary(join, acc, test, Type::BOOL),
            });
        }
        return result.unwrap();
    }
    let ty = value.ty.clone();
    let scalar = ty.scalar().unwrap_or(Scalar::Float);
    let test = if scalar == Scalar::Bool {
        value
    } else {
        let zero = splat(zero(scalar), &ty);
        binary(cmp, value, zero, ty.with_scalar(Scalar::Bool))
    };
    if matches!(ty, Type::Vector(..)) {
        call(wgsl, vec![test], Type::BOOL)
    } else {
        test
    }
}

/// `lit(n_dot_l, n_dot_h, m)`: (1, diffuse, specular, 1) from the HLSL page. The
/// Direct3D 9 one has no specular light for a dot product of 0.
fn lit(cx: &mut dyn Lowerer, args: Vec<IntrinsicArg>) -> Option<Expr> {
    let mut values = Vec::new();
    for a in args {
        values.push(param(cx, "lit", a, &Type::FLOAT)?);
    }
    let [n_dot_l, n_dot_h, m]: [Expr; 3] = values.try_into().expect("three arguments");
    let n_dot_l = share(cx, n_dot_l);
    let n_dot_h = share(cx, n_dot_h);
    let op = if cx.dialect().legacy_intrinsics {
        BinaryOp::Le
    } else {
        BinaryOp::Lt
    };
    let below = |e: &Expr| binary(op, e.clone(), Expr::float(0.0), Type::BOOL);
    let diffuse = select(below(&n_dot_l), Expr::float(0.0), n_dot_l.clone());
    let either = binary(BinaryOp::Or, below(&n_dot_l), below(&n_dot_h), Type::BOOL);
    let specular = select(
        either,
        Expr::float(0.0),
        call("pow", vec![n_dot_h, m], Type::FLOAT),
    );
    let parts = vec![Expr::float(1.0), diffuse, specular, Expr::float(1.0)];
    Some(Expr::construct(parts, Type::Vector(Scalar::Float, 4)))
}

/// The place of an `out` argument, or an error.
fn out_place(cx: &mut dyn Lowerer, name: &str, arg: &IntrinsicArg) -> Option<Place> {
    if arg.place.is_none() {
        cx.error(
            arg.span,
            format!("this `out` argument of `{name}` must be assignable"),
        );
    }
    arg.place.clone()
}

/// Stores a result in an `out` argument, which can be shorter and of another type.
fn store(
    cx: &mut dyn Lowerer,
    name: &str,
    place: Place,
    value: Expr,
    out: &IntrinsicArg,
) -> Option<()> {
    let (from, to) = (&value.ty, &out.value.ty);
    if from.size() < to.size() && from.size() != Some(1) {
        let (from, to) = (type_name(from), type_name(to));
        let message = format!("the {from} of `{name}` does not fill this {to}");
        cx.error(out.span, message);
        return None;
    }
    let value = cx.coerce(value, &out.value.ty, out.span);
    cx.emit(Stmt::Assign(place, value), out.span);
    Some(())
}

/// `modf(x, out ip)`. The IR has no field of a built-in struct, so the parts are
/// `trunc(x)` and `x - trunc(x)`, as WGSL `modf` defines them.
fn modf(cx: &mut dyn Lowerer, mut args: Vec<IntrinsicArg>, span: Span) -> Option<Expr> {
    let place = out_place(cx, "modf", &args[1])?;
    let (shape, scalar) = common(cx, "modf", &args, Elem::Float, span)?;
    let ip = args.pop().unwrap();
    let x = fit(cx, args, shape, scalar).pop().unwrap();
    let x = literal_or_temp(cx, x);
    let whole = apply(cx, shape, scalar, vec![x.clone()], &mut |_, p, ty| {
        call("trunc", p, ty.clone())
    });
    let whole = cx.temp(whole);
    store(cx, "modf", place, whole.clone(), &ip)?;
    let parts = vec![x, whole];
    Some(apply(cx, shape, scalar, parts, &mut |_, mut p, ty| {
        let whole = p.pop().unwrap();
        binary(BinaryOp::Sub, p.pop().unwrap(), whole, ty.clone())
    }))
}

/// `sincos(x, out s, out c)` assigns `sin(x)` and `cos(x)`.
fn sincos(cx: &mut dyn Lowerer, mut args: Vec<IntrinsicArg>, span: Span) -> Option<Expr> {
    let sin_place = out_place(cx, "sincos", &args[1]);
    let cos_place = out_place(cx, "sincos", &args[2]);
    let (sin_place, cos_place) = (sin_place?, cos_place?);
    let (shape, scalar) = common(cx, "sincos", &args, Elem::Float, span)?;
    let outs = args.split_off(1);
    let x = fit(cx, args, shape, scalar).pop().unwrap();
    let x = literal_or_temp(cx, x);
    for ((wgsl, place), out) in [("sin", sin_place), ("cos", cos_place)]
        .into_iter()
        .zip(outs)
    {
        let value = apply(cx, shape, scalar, vec![x.clone()], &mut |_, p, ty| {
            call(wgsl, p, ty.clone())
        });
        store(cx, "sincos", place, value, &out)?;
    }
    Some(void())
}

/// `clip(x)` discards the fragment when any component of x is below zero.
fn clip(cx: &mut dyn Lowerer, args: Vec<IntrinsicArg>, span: Span) -> Option<Expr> {
    let (shape, scalar) = common(cx, "clip", &args, Elem::Float, span)?;
    let x = fit(cx, args, shape, scalar).pop().unwrap();
    let cond = reduce(cx, "any", BinaryOp::Or, BinaryOp::Lt, x);
    cx.emit(Stmt::If(cond, vec![Stmt::Discard], Vec::new()), span);
    Some(void())
}

/// How a `tex*` function samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// `textureSample` with the coordinates.
    Plain,
    /// `textureSampleGrad` with two more arguments.
    Grad,
    /// `textureSampleLevel` with the level in `t.w`.
    Level,
    /// `textureSampleBias` with the bias in `t.w`.
    Bias,
    /// `textureSample` with the coordinates divided by `t.w`.
    Proj,
}

fn texture_function(name: &str, arity: usize) -> Option<(SamplerDim, Form)> {
    use SamplerDim::{Cube, D1, D2, D3};
    Some(match (name, arity) {
        ("tex1D", 2) => (D1, Form::Plain),
        ("tex1D", 4) | ("tex1Dgrad", 4) => (D1, Form::Grad),
        ("tex1Dlod", 2) => (D1, Form::Level),
        ("tex1Dbias", 2) => (D1, Form::Bias),
        ("tex1Dproj", 2) => (D1, Form::Proj),
        ("tex3D", 4) | ("tex3Dgrad", 4) => (D3, Form::Grad),
        ("tex3Dproj", 2) => (D3, Form::Proj),
        ("texCUBE", 4) | ("texCUBEgrad", 4) => (Cube, Form::Grad),
        ("texCUBEproj", 2) => (Cube, Form::Proj),
        ("tex2D", 2) => (D2, Form::Plain),
        ("tex3D", 2) => (D3, Form::Plain),
        ("texCUBE", 2) => (Cube, Form::Plain),
        ("tex2D", 4) | ("tex2Dgrad", 4) => (D2, Form::Grad),
        ("tex2Dlod", 2) => (D2, Form::Level),
        ("tex3Dlod", 2) => (D3, Form::Level),
        ("texCUBElod", 2) => (Cube, Form::Level),
        ("tex2Dbias", 2) => (D2, Form::Bias),
        ("tex3Dbias", 2) => (D3, Form::Bias),
        ("texCUBEbias", 2) => (Cube, Form::Bias),
        ("tex2Dproj", 2) => (D2, Form::Proj),
        _ => return None,
    })
}

fn sample(
    cx: &mut dyn Lowerer,
    name: &str,
    dim: SamplerDim,
    form: Form,
    args: Vec<IntrinsicArg>,
) -> Lowered {
    let mut args = args.into_iter();
    let s = args.next().unwrap();
    if !matches!(s.value.ty, Type::Sampler(d) if d == dim || d == SamplerDim::Any) {
        let (dim, found) = (dim.name(), type_name(&s.value.ty));
        let message = format!("the first argument of `{name}` must be a {dim}, not {found}");
        cx.error(s.span, message);
        return Lowered::Failed;
    }
    let sampler = Expr {
        kind: s.value.kind,
        ty: Type::Sampler(dim),
    };
    let size = match dim {
        SamplerDim::D1 => 1,
        SamplerDim::D2 => 2,
        _ => 3,
    };
    let coords_ty = Type::vector(Scalar::Float, size);
    let mut next = |cx: &mut dyn Lowerer, ty: &Type| {
        let a = args.next().unwrap();
        cx.coerce(a.value, ty, a.span)
    };
    let (coords, kind) = match form {
        Form::Plain => (next(cx, &coords_ty), Sample::Plain),
        Form::Grad => {
            let coords = next(cx, &coords_ty);
            let dx = next(cx, &coords_ty);
            let dy = next(cx, &coords_ty);
            (coords, Sample::Grad(Box::new(dx), Box::new(dy)))
        }
        Form::Level | Form::Bias | Form::Proj => {
            let t = next(cx, &Type::Vector(Scalar::Float, 4));
            let t = share(cx, t);
            let xyz = swizzle(t.clone(), (0..size).collect(), coords_ty.clone());
            let w = swizzle(t, vec![3], Type::FLOAT);
            match form {
                Form::Level => (xyz, Sample::Level(Box::new(w))),
                Form::Bias => (xyz, Sample::Bias(Box::new(w))),
                _ => {
                    let w = splat(w, &coords_ty);
                    (binary(BinaryOp::Div, xyz, w, coords_ty), Sample::Plain)
                }
            }
        }
    };
    Lowered::Done(Expr {
        kind: ExprKind::Sample {
            sampler: Box::new(sampler),
            coords: Box::new(coords),
            kind,
        },
        ty: Type::Vector(Scalar::Float, 4),
    })
}

/// Keeps the calls in a value that the result does not need.
fn drop_value(cx: &mut dyn Lowerer, value: Expr) {
    if has_call(&value) {
        cx.temp(value);
    }
}

/// The value itself when it is cheap to read twice, otherwise a temp.
fn share(cx: &mut dyn Lowerer, value: Expr) -> Expr {
    match value.kind {
        ExprKind::Var(_) | ExprKind::Literal(_) => value,
        _ => cx.temp(value),
    }
}

/// The value itself when it is a variable, a literal or a constant part of one,
/// otherwise a temp.
fn repeat(cx: &mut dyn Lowerer, value: Expr) -> Expr {
    fn plain(e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Var(_) | ExprKind::Literal(_) => true,
            ExprKind::Swizzle(x, _) | ExprKind::Splat(x) | ExprKind::Field(x, _) => plain(x),
            ExprKind::Index(x, i) => plain(x) && matches!(i.kind, ExprKind::Literal(_)),
            _ => false,
        }
    }
    if plain(&value) { value } else { cx.temp(value) }
}

/// A finite literal other than 0, or a splat of one: IEEE math multiplies by it as
/// `legacy_multiply` does.
pub(crate) fn nonzero_literal(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Literal(Literal::Float(v)) => *v != 0.0 && v.is_finite(),
        ExprKind::Literal(Literal::Int(v)) => *v != 0,
        ExprKind::Literal(Literal::Uint(v)) => *v != 0,
        ExprKind::Splat(x) => nonzero_literal(x),
        _ => false,
    }
}

/// Whether `a * b` needs the `legacy_multiply` rule: both are floats, and neither
/// is a `nonzero_literal`.
fn legacy_product(cx: &dyn Lowerer, a: &Expr, b: &Expr) -> bool {
    cx.dialect().legacy_multiply
        && matches!(
            a.ty,
            Type::Scalar(Scalar::Float) | Type::Vector(Scalar::Float, _)
        )
        && !nonzero_literal(a)
        && !nonzero_literal(b)
}

/// `a * b` for two values of one type, where 0 times anything is 0 under
/// `legacy_multiply`.
pub(crate) fn product(cx: &mut dyn Lowerer, a: Expr, b: Expr) -> Expr {
    let ty = a.ty.clone();
    // A square is never 0 times infinity.
    if a == b || !legacy_product(cx, &a, &b) {
        return binary(BinaryOp::Mul, a, b, ty);
    }
    let (a, b) = (repeat(cx, a), repeat(cx, b));
    let zero = splat(zero(Scalar::Float), &ty);
    let bools = ty.with_scalar(Scalar::Bool);
    let is_zero = |x: &Expr| binary(BinaryOp::Eq, x.clone(), zero.clone(), bools.clone());
    let either = binary(BinaryOp::Or, is_zero(&a), is_zero(&b), bools.clone());
    select(either, zero.clone(), binary(BinaryOp::Mul, a, b, ty))
}

/// `a / b` for two values of one type. Under `legacy_multiply` it is `a * rcp(b)`
/// with the rule of `product`: 0 where `a` is 0 or `b` is infinite.
pub(crate) fn quotient(cx: &mut dyn Lowerer, a: Expr, b: Expr) -> Expr {
    let ty = a.ty.clone();
    if !legacy_product(cx, &a, &b) {
        return binary(BinaryOp::Div, a, b, ty);
    }
    // `1 / b` is not printed: WGSL rejects a constant one that is infinite.
    let (a, b) = (repeat(cx, a), repeat(cx, b));
    let zero = splat(zero(Scalar::Float), &ty);
    let bools = ty.with_scalar(Scalar::Bool);
    let a_zero = binary(BinaryOp::Eq, a.clone(), zero.clone(), bools.clone());
    let magnitude = call("abs", vec![b.clone()], ty.clone());
    let max = splat(Expr::float(f32::MAX), &ty);
    let b_infinite = binary(BinaryOp::Gt, magnitude, max, bools.clone());
    let either = binary(BinaryOp::Or, a_zero, b_infinite, bools);
    select(either, zero, binary(BinaryOp::Div, a, b, ty))
}

/// `a % b` for two values of one type: 0 where `b` is 0 under `legacy_multiply`.
pub(crate) fn remainder(cx: &mut dyn Lowerer, a: Expr, b: Expr) -> Expr {
    let float = a.ty.scalar() == Some(Scalar::Float);
    if cx.dialect().legacy_multiply && float && !nonzero_literal(&b) {
        return fraction_times(cx, a, b);
    }
    let ty = a.ty.clone();
    binary(BinaryOp::Rem, a, b, ty)
}

/// `dot(a, b)` for two vectors of one type, with the products of `product`.
fn dot_of(cx: &mut dyn Lowerer, a: Expr, b: Expr) -> Expr {
    let ty = Type::Scalar(a.ty.scalar().unwrap_or(Scalar::Float));
    if a.ty == ty {
        return product(cx, a, b);
    }
    if a == b || !legacy_product(cx, &a, &b) {
        return call("dot", vec![a, b], ty);
    }
    let ones = splat(Expr::float(1.0), &a.ty);
    let products = product(cx, a, b);
    call("dot", vec![products, ones], ty)
}

/// The HLSL product of the row vector `v` and the matrix `m` with the products of
/// `product`: the sum of the first `count` rows of `m` times the components of `v`.
fn rows_times(cx: &mut dyn Lowerer, v: &Expr, m: &Expr, count: u8) -> Expr {
    let ty = m.ty.element().expect("a matrix");
    (0..count)
        .map(|r| {
            let x = splat(v.clone().swizzle(vec![r]), &ty);
            product(cx, m.clone().row(r), x)
        })
        .reduce(|sum, p| binary(BinaryOp::Add, sum, p, ty.clone()))
        .expect("a matrix has rows")
}

/// Wraps the first part in `abs()`.
fn abs_first(parts: &mut [Expr]) {
    let first = parts[0].clone();
    let ty = first.ty.clone();
    parts[0] = call("abs", vec![first], ty);
}

fn call(wgsl: &'static str, args: Vec<Expr>, ty: Type) -> Expr {
    Expr {
        kind: ExprKind::Builtin(wgsl, args),
        ty,
    }
}

fn binary(op: BinaryOp, a: Expr, b: Expr, ty: Type) -> Expr {
    Expr {
        kind: ExprKind::Binary(op, Box::new(a), Box::new(b)),
        ty,
    }
}

fn select(cond: Expr, accept: Expr, reject: Expr) -> Expr {
    let ty = accept.ty.clone();
    Expr {
        kind: ExprKind::Select {
            cond: Box::new(cond),
            accept: Box::new(accept),
            reject: Box::new(reject),
        },
        ty,
    }
}

fn swizzle(value: Expr, components: Vec<u8>, ty: Type) -> Expr {
    Expr {
        kind: ExprKind::Swizzle(Box::new(value), components),
        ty,
    }
}

/// A scalar repeated to `ty` when `ty` is a vector.
pub(super) fn splat(value: Expr, ty: &Type) -> Expr {
    match ty {
        Type::Vector(..) => Expr {
            kind: ExprKind::Splat(Box::new(value)),
            ty: ty.clone(),
        },
        _ => value,
    }
}

fn uint(value: u32) -> Expr {
    Expr {
        kind: ExprKind::Literal(Literal::Uint(value)),
        ty: Type::Scalar(Scalar::Uint),
    }
}

/// The bits of `value` with another component type.
fn bitcast(value: Expr, scalar: Scalar) -> Expr {
    Expr {
        ty: value.ty.with_scalar(scalar),
        kind: ExprKind::Bitcast(Box::new(value)),
    }
}

/// `value` converted to another component type.
fn convert(value: Expr, scalar: Scalar) -> Expr {
    Expr {
        ty: value.ty.with_scalar(scalar),
        kind: ExprKind::Convert(Box::new(value)),
    }
}

fn zero(scalar: Scalar) -> Expr {
    let literal = match scalar.base() {
        Scalar::Bool => Literal::Bool(false),
        Scalar::Int => Literal::Int(0),
        Scalar::Uint => Literal::Uint(0),
        _ => Literal::Float(0.0),
    };
    Expr {
        kind: ExprKind::Literal(literal),
        ty: Type::Scalar(scalar),
    }
}

/// The value of a call that returns nothing: its statements are already emitted.
fn void() -> Expr {
    Expr {
        kind: ExprKind::Construct(Vec::new()),
        ty: Type::Void,
    }
}

/// `refract(i, n, eta)` and `faceforward(n, i, ng)`: WGSL has both, with the same
/// argument order.
fn refract_faceforward(
    cx: &mut dyn Lowerer,
    name: &str,
    mut args: Vec<IntrinsicArg>,
    span: Span,
) -> Option<Expr> {
    let mut eta = None;
    if name == "refract" {
        let mut arg = args.pop().unwrap();
        // fxc takes the first component of a vector.
        if arg.value.ty.size() > Some(1) {
            arg.value = cx.coerce(arg.value, &Type::FLOAT, arg.span);
        }
        eta = Some(param(cx, name, arg, &Type::FLOAT)?);
    }
    let (size, scalar, mut values) = vectors(cx, name, args, Elem::Float, span)?;
    values.extend(eta);
    let wgsl = if name == "refract" {
        "refract"
    } else {
        "faceForward"
    };
    Some(on_vectors(wgsl, values, Type::vector(scalar, size)))
}

/// `ldexp(x, e)` is `x * exp2(e)`, `rcp(x)` is `1 / x` and `mad(a, b, c)` is
/// `a * b + c`, with the products of the dialect.
fn arithmetic(
    cx: &mut dyn Lowerer,
    name: &str,
    args: Vec<IntrinsicArg>,
    span: Span,
) -> Option<Expr> {
    let elem = if name == "mad" {
        Elem::Number
    } else {
        Elem::Float
    };
    let (shape, scalar) = common(cx, name, &args, elem, span)?;
    let values = fit(cx, args, shape, scalar);
    let name = name.to_string();
    Some(apply(
        cx,
        shape,
        scalar,
        values,
        &mut |cx, mut p, ty| match name.as_str() {
            "ldexp" => {
                let e = p.pop().unwrap();
                let x = p.pop().unwrap();
                product(cx, x, call("exp2", vec![e], ty.clone()))
            }
            "rcp" => quotient(cx, splat(Expr::float(1.0), ty), p.pop().unwrap()),
            _ => {
                let c = p.pop().unwrap();
                let b = p.pop().unwrap();
                let ab = product(cx, p.pop().unwrap(), b);
                binary(BinaryOp::Add, ab, c, ty.clone())
            }
        },
    ))
}

/// `frexp(x, out e)`.
fn frexp(cx: &mut dyn Lowerer, mut args: Vec<IntrinsicArg>, span: Span) -> Option<Expr> {
    let place = out_place(cx, "frexp", &args[1])?;
    let (shape, scalar) = common(cx, "frexp", &args, Elem::Float, span)?;
    let e = args.pop().unwrap();
    let x = fit(cx, args, shape, scalar).pop().unwrap();
    let x = literal_or_temp(cx, x);
    let (mantissa, exponent) = match (shape, &x.ty) {
        (Shape::Matrix(rows, _), Type::Matrix { .. }) => {
            let parts: Vec<_> = (0..rows)
                .map(|r| mantissa_and_exponent(cx, x.clone().row(r)))
                .collect();
            let (mantissas, exponents) = parts.into_iter().unzip();
            let ty = x.ty.clone();
            (
                Expr::construct(mantissas, ty.clone()),
                Expr::construct(exponents, ty),
            )
        }
        _ => mantissa_and_exponent(cx, x),
    };
    let mantissa = cx.temp(mantissa);
    store(cx, "frexp", place, exponent, &e)?;
    Some(mantissa)
}

/// For a zero `x` both parts are 0. Otherwise the mantissa is `x` without its sign,
/// scaled to [0.5, 1) by its exponent bits. The Direct3D 9 code of fxc keeps the
/// sign, and scales to (0.5, 1].
fn mantissa_and_exponent(cx: &mut dyn Lowerer, x: Expr) -> (Expr, Expr) {
    let ty = x.ty.clone();
    let none = splat(zero(Scalar::Float), &ty);
    let bools = ty.with_scalar(Scalar::Bool);
    let is_zero = binary(BinaryOp::Eq, x.clone(), none.clone(), bools);
    if cx.dialect().legacy_intrinsics {
        let size = call("abs", vec![x.clone()], ty.clone());
        let log = call("log2", vec![size], ty.clone());
        let exponent = select(is_zero, none, call("ceil", vec![log], ty.clone()));
        let exponent = cx.temp(exponent);
        let scale = call("exp2", vec![exponent.clone()], ty.clone());
        return (binary(BinaryOp::Div, x, scale, ty), exponent);
    }
    let uints = ty.with_scalar(Scalar::Uint);
    let bits = cx.temp(bitcast(x, Scalar::Uint));
    let mask = |mask, op, by| {
        let mask = splat(uint(mask), &uints);
        let masked = binary(BinaryOp::And, bits.clone(), mask, uints.clone());
        binary(op, masked, splat(uint(by), &uints), uints.clone())
    };
    let exponent = convert(mask(0x7f80_0000, BinaryOp::Shr, 23), Scalar::Float);
    let bias = splat(Expr::float(126.0), &ty);
    let exponent = binary(BinaryOp::Sub, exponent, bias, ty);
    let exponent = cx.temp(select(is_zero.clone(), none.clone(), exponent));
    let mantissa = bitcast(mask(0x007f_ffff, BinaryOp::Or, 0x3f00_0000), Scalar::Float);
    (select(is_zero, none, mantissa), exponent)
}

/// `dst(a, b)`: the distance vector `(1, a.y * b.y, a.z, b.w)`.
fn dst(cx: &mut dyn Lowerer, args: Vec<IntrinsicArg>) -> Option<Expr> {
    let float4 = Type::Vector(Scalar::Float, 4);
    let mut values = Vec::new();
    for a in args {
        values.push(param(cx, "dst", a, &float4)?);
    }
    let [a, b]: [Expr; 2] = values.try_into().expect("two arguments");
    let (a, b) = (share(cx, a), share(cx, b));
    let at = |v: &Expr, i: u8| swizzle(v.clone(), vec![i], Type::FLOAT);
    let y = product(cx, at(&a, 1), at(&b, 1));
    let parts = vec![Expr::float(1.0), y, at(&a, 2), at(&b, 3)];
    Some(Expr::construct(parts, float4))
}

/// `D3DCOLORtoUBYTE4(c)`: the components of a color swizzled to BGRA and scaled
/// to 0..255, as integers.
fn color_to_ubyte4(cx: &mut dyn Lowerer, args: Vec<IntrinsicArg>) -> Option<Expr> {
    let float4 = Type::Vector(Scalar::Float, 4);
    let c = args.into_iter().next().unwrap();
    let c = param(cx, "D3DCOLORtoUBYTE4", c, &float4)?;
    let bgra = swizzle(c, vec![2, 1, 0, 3], float4.clone());
    let scaled = binary(
        BinaryOp::Mul,
        bgra,
        splat(Expr::float(255.001_95), &float4),
        float4,
    );
    Some(convert(scaled, Scalar::Int))
}

/// The value itself when it is a literal, otherwise a temp: an `out` argument can
/// be the same variable, so a variable is read before the store.
fn literal_or_temp(cx: &mut dyn Lowerer, value: Expr) -> Expr {
    match value.kind {
        ExprKind::Literal(_) => value,
        _ => cx.temp(value),
    }
}

#[cfg(test)]
mod tests;
