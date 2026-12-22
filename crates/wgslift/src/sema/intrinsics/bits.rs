//! The intrinsics that work on the bits of a value.

use wgslift_syntax::Span;

use super::{Elem, apply, binary, bitcast, common, fit, splat, uint};
use crate::ir::{BinaryOp, Expr};
use crate::sema::lowerer::{IntrinsicArg, Lowerer};
use crate::types::Scalar;

/// The class of a float from its bits. A comparison such as `x != x` is not enough:
/// WGSL may assume that no value is NaN, and Vulkan drivers do.
pub(super) fn classify(
    cx: &mut dyn Lowerer,
    name: &str,
    args: Vec<IntrinsicArg>,
    span: Span,
) -> Option<Expr> {
    const EXPONENT: u32 = 0x7f80_0000;
    let (mask, op, limit) = match name {
        "isnan" => (0x7fff_ffff, BinaryOp::Gt, EXPONENT),
        "isinf" => (0x7fff_ffff, BinaryOp::Eq, EXPONENT),
        "isfinite" => (EXPONENT, BinaryOp::Ne, EXPONENT),
        _ => (EXPONENT, BinaryOp::Lt, 0x7f00_0000),
    };
    let (shape, scalar) = common(cx, name, &args, Elem::Float, span)?;
    let values = fit(cx, args, shape, scalar);
    Some(apply(cx, shape, scalar, values, &mut |_, mut p, ty| {
        let uints = ty.with_scalar(Scalar::Uint);
        let bits = bitcast(p.pop().unwrap(), Scalar::Uint);
        let of = |op, a, b| binary(op, a, splat(uint(b), &uints), uints.clone());
        let mut bits = of(BinaryOp::And, bits, mask);
        if name == "isnormal" {
            // The exponent 0 of a zero or a denormal wraps to a large number.
            bits = of(BinaryOp::Sub, bits, 0x0080_0000);
        }
        binary(
            op,
            bits,
            splat(uint(limit), &uints),
            ty.with_scalar(Scalar::Bool),
        )
    }))
}
