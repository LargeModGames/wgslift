//! The intrinsics that work on the bits of a value: casts, bit counts, the classes
//! of floats, 16-bit floats and packed bytes.

use wgslift_syntax::Span;

use super::{
    Elem, apply, binary, bitcast, call, common, convert, drop_value, fit, param, repeat, select,
    splat, uint, vectors, zero,
};
use crate::ir::{BinaryOp, Expr, ExprKind, Literal};
use crate::sema::expr::type_name;

use crate::sema::lowerer::{IntrinsicArg, Lowerer};
use crate::types::{Scalar, Type};

const UINT: Type = Type::Scalar(Scalar::Uint);

pub(super) fn lower(
    cx: &mut dyn Lowerer,
    name: &str,
    args: Vec<IntrinsicArg>,
    span: Span,
) -> Option<Expr> {
    match name {
        "asfloat" => reinterpret(cx, name, Scalar::Float, args, span),
        "asint" => reinterpret(cx, name, Scalar::Int, args, span),
        "asuint" => reinterpret(cx, name, Scalar::Uint, args, span),
        "f16tof32" | "f32tof16" => half(cx, name, args, span),
        "asfloat16" | "asint16" | "asuint16" => reinterpret_half(cx, name, args, span),
        "countbits" | "firstbithigh" | "firstbitlow" | "reversebits" => count(cx, name, args, span),
        "msad4" => msad4(cx, args),
        "AddUint64" => add_uint64(cx, args, span),
        _ => packed(cx, name, args),
    }
}

/// The class of a float from its bits, without the sign. A comparison such as `x != x`
/// is not enough: WGSL may assume that no value is NaN, and Vulkan drivers do. The sign
/// is shifted out: NVIDIA drivers join two masked tests (`bits & 0x7f800000`) into a
/// wrong one. For shader model 3 fxc has no `isnan` and `isfinite`: they are constants.
pub(super) fn classify(
    cx: &mut dyn Lowerer,
    name: &str,
    args: Vec<IntrinsicArg>,
    span: Span,
) -> Option<Expr> {
    const INFINITY: u32 = 0xff00_0000;
    const MIN_NORMAL: u32 = 0x0100_0000;
    let (op, limit) = match name {
        "isnan" => (BinaryOp::Gt, INFINITY),
        "isinf" => (BinaryOp::Eq, INFINITY),
        "isfinite" => (BinaryOp::Lt, INFINITY),
        _ => (BinaryOp::Lt, INFINITY - MIN_NORMAL),
    };
    let (shape, scalar) = common(cx, name, &args, Elem::Float, span)?;
    let values = fit(cx, args, shape, scalar);
    let constant = cx.dialect().legacy_intrinsics && matches!(name, "isnan" | "isfinite");
    Some(apply(cx, shape, scalar, values, &mut |cx, mut p, ty| {
        let x = p.pop().unwrap();
        if constant {
            drop_value(cx, x);
            let answer = Expr {
                kind: ExprKind::Literal(Literal::Bool(name == "isfinite")),
                ty: Type::BOOL,
            };
            return splat(answer, &ty.with_scalar(Scalar::Bool));
        }
        let uints = ty.with_scalar(Scalar::Uint);
        let all = |bits| splat(uint(bits), &uints);
        let bits = bitcast(x, Scalar::Uint);
        let mut bits = binary(BinaryOp::Shl, bits, all(1), uints.clone());
        if name == "isnormal" {
            // A zero or a denormal wraps to a large number.
            bits = binary(BinaryOp::Sub, bits, all(MIN_NORMAL), uints.clone());
        }
        binary(op, bits, all(limit), ty.with_scalar(Scalar::Bool))
    }))
}

fn reinterpret(
    cx: &mut dyn Lowerer,
    name: &str,
    to: Scalar,
    args: Vec<IntrinsicArg>,
    span: Span,
) -> Option<Expr> {
    let (shape, from) = common(cx, name, &args, Elem::Any, span)?;
    if from == Scalar::Bool {
        cx.error(span, format!("`{name}` does not take a bool"));
        return None;
    }
    let mut values = fit(cx, args, shape, from);
    if from == to {
        return values.pop();
    }
    Some(apply(cx, shape, from, values, &mut |_, mut p, _| {
        bitcast(p.pop().unwrap(), to)
    }))
}

/// The bit counts give a `uint` for every input, except that `reversebits` of an `int` is an
/// `int` in dxc. A float converts to an integer first.
fn count(cx: &mut dyn Lowerer, name: &str, args: Vec<IntrinsicArg>, span: Span) -> Option<Expr> {
    let wgsl = match name {
        "countbits" => "countOneBits",
        "firstbithigh" => "firstLeadingBit",
        "firstbitlow" => "firstTrailingBit",
        _ => "reverseBits",
    };
    let (shape, from) = common(cx, name, &args, Elem::Any, span)?;
    // The highest bit of an int is the first one that differs from the sign.
    let signed = name == "firstbithigh" && from != Scalar::Uint;
    let same = name == "reversebits" && from == Scalar::Int && !cx.dialect().fxc;
    let scalar = if signed || same {
        Scalar::Int
    } else {
        Scalar::Uint
    };
    let values = fit(cx, args, shape, scalar);
    Some(apply(cx, shape, scalar, values, &mut |_, p, ty| {
        let result = call(wgsl, p, ty.clone());
        if signed {
            convert(result, Scalar::Uint)
        } else {
            result
        }
    }))
}

/// The floats of the low 16 bits of uints.
fn from_half(cx: &mut dyn Lowerer, x: Expr) -> Expr {
    let one = |x| {
        let pair = call("unpack2x16float", vec![x], Type::Vector(Scalar::Float, 2));
        pair.swizzle(vec![0])
    };
    let Type::Vector(_, n) = x.ty else {
        return one(x);
    };
    let x = repeat(cx, x);
    let parts = (0..n).map(|i| one(x.clone().swizzle(vec![i])));
    Expr::construct(parts.collect(), Type::Vector(Scalar::Float, n))
}

/// The 16 bits of floats, rounded toward zero. `pack2x16float` is not exact: Vulkan
/// rounds to the nearest number, and a large number to infinity.
fn to_half(cx: &mut dyn Lowerer, x: Expr) -> Expr {
    const INFINITY: u32 = 0x7f80_0000;
    let (floats, uints) = (x.ty.clone(), x.ty.with_scalar(Scalar::Uint));
    let bools = x.ty.with_scalar(Scalar::Bool);
    let all = |bits| splat(uint(bits), &uints);
    let of = |op, a, b| binary(op, a, all(b), uints.clone());
    let is = |op, a: &Expr, b| binary(op, a.clone(), all(b), bools.clone());

    let x = repeat(cx, x);
    let bits = cx.temp(bitcast(x.clone(), Scalar::Uint));
    let sign = of(BinaryOp::And, of(BinaryOp::Shr, bits.clone(), 16), 0x8000);
    let size = cx.temp(of(BinaryOp::And, bits, 0x7fff_ffff));
    // The exponent bias goes from 127 to 15, and the largest finite half stays finite.
    let normal = of(
        BinaryOp::Sub,
        of(BinaryOp::Shr, size.clone(), 13),
        112 << 10,
    );
    let normal = call("min", vec![normal, all(0x7bff)], uints.clone());
    // A denormal half counts steps of 2^-24.
    let steps = splat(Expr::float(16_777_216.0), &floats);
    let steps = binary(
        BinaryOp::Mul,
        call("abs", vec![x], floats.clone()),
        steps,
        floats,
    );
    let finite = select(
        is(BinaryOp::Lt, &size, 0x3880_0000),
        convert(steps, Scalar::Uint),
        normal,
    );
    let half = select(is(BinaryOp::Eq, &size, INFINITY), all(0x7c00), finite);
    let signed = binary(BinaryOp::Or, sign, half, uints.clone());
    select(is(BinaryOp::Gt, &size, INFINITY), all(0x7fff), signed)
}

fn half(cx: &mut dyn Lowerer, name: &str, args: Vec<IntrinsicArg>, span: Span) -> Option<Expr> {
    let to_float = name == "f16tof32";
    let (shape, _) = common(cx, name, &args, Elem::Any, span)?;
    let from = if to_float {
        Scalar::Uint
    } else {
        Scalar::Float
    };
    let values = fit(cx, args, shape, from);
    Some(apply(cx, shape, from, values, &mut |cx, mut p, _| {
        let x = p.pop().unwrap();
        if to_float {
            from_half(cx, x)
        } else {
            to_half(cx, x)
        }
    }))
}

/// The casts between 16-bit types, which WGSL holds in 32 bits.
fn reinterpret_half(
    cx: &mut dyn Lowerer,
    name: &str,
    args: Vec<IntrinsicArg>,
    span: Span,
) -> Option<Expr> {
    let (shape, from) = common(cx, name, &args, Elem::Any, span)?;
    if from == Scalar::Bool {
        cx.error(span, format!("`{name}` does not take a bool"));
        return None;
    }
    let to = match name {
        "asfloat16" => Scalar::Float,
        "asint16" => Scalar::Int,
        _ => Scalar::Uint,
    };
    let mut values = fit(cx, args, shape, from);
    if from == to {
        return values.pop();
    }
    Some(apply(cx, shape, from, values, &mut |cx, mut p, ty| {
        let x = p.pop().unwrap();
        let bits = match from {
            Scalar::Float => to_half(cx, x),
            Scalar::Int => bitcast(x, Scalar::Uint),
            _ => x,
        };
        match to {
            Scalar::Float => from_half(cx, bits),
            Scalar::Int => {
                let ints = ty.with_scalar(Scalar::Int);
                let bits = bitcast(bits, Scalar::Int);
                call("extractBits", vec![bits, uint(0), uint(16)], ints)
            }
            _ => {
                let mask = splat(uint(0xffff), &bits.ty);
                let uints = bits.ty.clone();
                binary(BinaryOp::And, bits, mask, uints)
            }
        }
    }))
}

/// The functions on four bytes in a uint.
fn packed(cx: &mut dyn Lowerer, name: &str, args: Vec<IntrinsicArg>) -> Option<Expr> {
    let (int4, uint4) = (Type::Vector(Scalar::Int, 4), Type::Vector(Scalar::Uint, 4));
    if name.starts_with("pack_clamp") && args[0].value.ty.scalar() != Some(Scalar::Int) {
        let found = type_name(&args[0].value.ty);
        cx.error(args[0].span, format!("`{name}` takes int4, not {found}"));
        return None;
    }
    let mut args = args.into_iter();
    let mut next = |cx: &mut dyn Lowerer, ty: &Type| {
        let a = args.next().expect("the argument count is checked");
        param(cx, name, a, ty)
    };
    // For Direct3D 12 naga 30 writes `pack4xU8` and `pack4xU8Clamp` as `a | b | c | d`
    // without parentheses, so their results are temps.
    Some(match name {
        "pack_u8" => {
            let x = next(cx, &uint4)?;
            cx.temp(call("pack4xU8", vec![x], UINT))
        }
        "pack_s8" => call("pack4xI8", vec![next(cx, &int4)?], UINT),
        "pack_clamp_u8" => {
            let x = next(cx, &int4)?;
            let low = call("max", vec![x, splat(zero(Scalar::Int), &int4)], int4);
            cx.temp(call(
                "pack4xU8Clamp",
                vec![convert(low, Scalar::Uint)],
                UINT,
            ))
        }
        "pack_clamp_s8" => call("pack4xI8Clamp", vec![next(cx, &int4)?], UINT),
        "unpack_u8u16" | "unpack_u8u32" => call("unpack4xU8", vec![next(cx, &UINT)?], uint4),
        "unpack_s8s16" | "unpack_s8s32" => call("unpack4xI8", vec![next(cx, &UINT)?], int4),
        "dot4add_i8packed" | "dot4add_u8packed" => {
            let (wgsl, ty) = match name {
                "dot4add_i8packed" => ("dot4I8Packed", Type::INT),
                _ => ("dot4U8Packed", UINT),
            };
            let (a, b, sum) = (next(cx, &UINT)?, next(cx, &UINT)?, next(cx, &ty)?);
            binary(BinaryOp::Add, call(wgsl, vec![a, b], ty.clone()), sum, ty)
        }
        _ => unreachable!("`{name}` has an argument count but no lowering"),
    })
}

/// `msad4(reference, source, accum)`: for each of the four byte offsets into the 8
/// bytes of `source`, `accum` plus the sum of the absolute differences between the 4
/// bytes there and the bytes of `reference` that are not 0.
fn msad4(cx: &mut dyn Lowerer, args: Vec<IntrinsicArg>) -> Option<Expr> {
    let (uint2, uint4) = (Type::Vector(Scalar::Uint, 2), Type::Vector(Scalar::Uint, 4));
    let mut values = Vec::new();
    for (a, ty) in args.into_iter().zip([&UINT, &uint2, &uint4]) {
        values.push(param(cx, "msad4", a, ty)?);
    }
    let [reference, source, accum]: [Expr; 3] = values.try_into().expect("three arguments");
    let bytes = |x| call("unpack4xU8", vec![x], uint4.clone());
    let of = |op, a, b| binary(op, a, b, UINT);
    let reference = cx.temp(bytes(reference));
    let source = repeat(cx, source);
    let none = splat(zero(Scalar::Uint), &uint4);
    let used = binary(
        BinaryOp::Ne,
        reference.clone(),
        none.clone(),
        Type::Vector(Scalar::Bool, 4),
    );
    let used = cx.temp(used);
    let mut sums = Vec::new();
    for i in 0..4 {
        let (low, high) = (
            source.clone().swizzle(vec![0]),
            source.clone().swizzle(vec![1]),
        );
        let word = if i == 0 {
            low
        } else {
            let low = of(BinaryOp::Shr, low, uint(8 * i));
            of(BinaryOp::Or, low, of(BinaryOp::Shl, high, uint(32 - 8 * i)))
        };
        let pair = vec![reference.clone(), cx.temp(bytes(word))];
        let high = call("max", pair.clone(), uint4.clone());
        let low = call("min", pair, uint4.clone());
        let difference = binary(BinaryOp::Sub, high, low, uint4.clone());
        let counted = select(used.clone(), difference, none.clone());
        sums.push(call("dot", vec![counted, splat(uint(1), &uint4)], UINT));
    }
    let sums = Expr::construct(sums, uint4.clone());
    Some(binary(BinaryOp::Add, accum, sums, uint4))
}

/// `AddUint64(a, b)`: each pair of components is the low and the high half of a number.
fn add_uint64(cx: &mut dyn Lowerer, args: Vec<IntrinsicArg>, span: Span) -> Option<Expr> {
    let (size, _, values) = vectors(cx, "AddUint64", args, Elem::Any, span)?;
    if size % 2 == 1 {
        cx.error(span, "`AddUint64` takes a uint2 or a uint4".into());
        return None;
    }
    let ty = Type::vector(Scalar::Uint, size);
    let values: Vec<Expr> = values
        .into_iter()
        .map(|v| {
            let v = cx.coerce(v, &ty, span);
            repeat(cx, v)
        })
        .collect();
    let half = Type::vector(Scalar::Uint, size / 2);
    let sum = |a, b| binary(BinaryOp::Add, a, b, half.clone());
    let part = |v: &Expr, first| v.clone().swizzle((first..size).step_by(2).collect());
    let low = cx.temp(sum(part(&values[0], 0), part(&values[1], 0)));
    let carry = select(
        binary(
            BinaryOp::Lt,
            low.clone(),
            part(&values[0], 0),
            half.with_scalar(Scalar::Bool),
        ),
        splat(uint(1), &half),
        splat(uint(0), &half),
    );
    let high = sum(sum(part(&values[0], 1), part(&values[1], 1)), carry);
    let high = cx.temp(high);
    let halves =
        (0..size / 2).flat_map(|i| [low.clone(), high.clone()].map(|v| v.swizzle(vec![i])));
    Some(Expr::construct(halves.collect(), ty))
}
