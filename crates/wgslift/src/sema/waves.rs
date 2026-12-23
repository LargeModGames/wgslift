//! The wave and quad functions of shader model 6, as the subgroup functions of WGSL.
//!
//! Their result depends on the threads that run the call, so each call is a statement of
//! its own where the source has it.

use wgslift_syntax::{Span, ast};

use super::expr::arguments;
use super::{Analyzer, R};
use crate::Stage;
use crate::interface::Builtin;
use crate::ir::{BinaryOp, Expr, ExprKind, Global, Root, Space};
use crate::types::{Scalar, Type};

impl Analyzer<'_> {
    /// A call of a wave or quad function.
    pub fn wave_function(&mut self, name: &str, args: &[ast::Expr], span: Span) -> R<Option<Expr>> {
        let count = match name {
            "WaveGetLaneCount" | "WaveGetLaneIndex" | "WaveIsFirstLane" => 0,
            "WaveReadLaneAt" | "QuadReadLaneAt" => 2,
            "WaveActiveAnyTrue"
            | "WaveActiveAllTrue"
            | "WaveActiveBallot"
            | "WaveActiveCountBits"
            | "WavePrefixCountBits"
            | "WaveReadLaneFirst"
            | "WaveActiveAllEqual"
            | "WaveActiveBitAnd"
            | "WaveActiveBitOr"
            | "WaveActiveBitXor"
            | "WaveActiveSum"
            | "WaveActiveProduct"
            | "WaveActiveMin"
            | "WaveActiveMax"
            | "WavePrefixSum"
            | "WavePrefixProduct"
            | "QuadReadAcrossX"
            | "QuadReadAcrossY"
            | "QuadReadAcrossDiagonal"
            | "QuadAny"
            | "QuadAll" => 1,
            _ => return Ok(None),
        };
        if args.len() != count {
            let message = format!("`{name}` does not take {}", arguments(args.len()));
            return Err(self.error(span, message));
        }
        if self.stage == Stage::Vertex {
            self.stage_error(span, format!("`{name}` does not work in a vertex shader"));
        }
        let mut operands = self.operands(&args.iter().collect::<Vec<_>>())?.into_iter();
        let Some(value) = operands.next() else {
            return Ok(Some(match name {
                "WaveGetLaneCount" => self.lane_value(Builtin::SubgroupSize, "lane_count", span),
                "WaveGetLaneIndex" => {
                    self.lane_value(Builtin::SubgroupInvocationId, "lane_index", span)
                }
                _ => {
                    let before = self.wave("subgroupExclusiveAdd", vec![Expr::uint(1)]);
                    Expr::binary(BinaryOp::Eq, before, Expr::uint(0), Type::BOOL)
                }
            }));
        };
        let lane = operands
            .next()
            .map(|lane| self.convert(lane, &Type::UINT, args[1].span, false));
        let bit = |a: &mut Self, value: Expr| {
            let condition = a.convert(value, &Type::BOOL, span, false);
            a.convert(condition, &Type::UINT, span, false)
        };
        let is_set = |bits: Expr| Expr::binary(BinaryOp::Ne, bits, Expr::uint(0), Type::BOOL);
        Ok(Some(match name {
            "WaveActiveAnyTrue" | "WaveActiveAllTrue" | "WaveActiveBallot" => {
                let condition = self.convert(value, &Type::BOOL, span, false);
                let (function, ty) = match name {
                    "WaveActiveAnyTrue" => ("subgroupAny", Type::BOOL),
                    "WaveActiveAllTrue" => ("subgroupAll", Type::BOOL),
                    _ => ("subgroupBallot", Type::Vector(Scalar::Uint, 4)),
                };
                self.snapshot(Expr::builtin(function, vec![condition], ty))
            }
            "WaveActiveCountBits" | "WavePrefixCountBits" => {
                let function = match name {
                    "WaveActiveCountBits" => "subgroupAdd",
                    _ => "subgroupExclusiveAdd",
                };
                let bit = bit(self, value);
                self.wave(function, vec![bit])
            }
            "QuadAny" | "QuadAll" => {
                let bit = bit(self, value);
                let mine = self.reuse(bit);
                let op = match name {
                    "QuadAny" => BinaryOp::Or,
                    _ => BinaryOp::And,
                };
                let others = ["quadSwapX", "quadSwapY", "quadSwapDiagonal"];
                let bits = others.into_iter().fold(mine.clone(), |bits, function| {
                    let other = self.wave(function, vec![mine.clone()]);
                    Expr::binary(op, bits, other, Type::UINT)
                });
                is_set(bits)
            }
            _ => self.by_rows_or_whole(value, &mut |a, row| {
                a.lane_operation(name, row, lane.clone(), span)
            })?,
        }))
    }

    /// `name` on a scalar or a vector.
    fn lane_operation(
        &mut self,
        name: &str,
        value: Expr,
        lane: Option<Expr>,
        span: Span,
    ) -> R<Expr> {
        let Some(scalar) = value.ty.scalar() else {
            return Err(self.error(span, format!("`{name}` needs a number or a vector")));
        };
        let ty = value.ty.clone();
        let is_bool = scalar == Scalar::Bool;
        let function = match name {
            "WaveActiveBitAnd" | "WaveActiveBitOr" | "WaveActiveBitXor" => {
                if !matches!(scalar.base(), Scalar::Int | Scalar::Uint) {
                    return Err(self.error(span, format!("`{name}` needs integers")));
                }
                match name {
                    "WaveActiveBitAnd" => "subgroupAnd",
                    "WaveActiveBitOr" => "subgroupOr",
                    _ => "subgroupXor",
                }
            }
            "WaveActiveAllEqual" => {
                let value = self.reuse(value);
                let first = self.lane_operation("WaveReadLaneFirst", value.clone(), None, span)?;
                let equal = Expr::binary(BinaryOp::Eq, value, first, ty.with_scalar(Scalar::Bool));
                let parts = self.flatten(equal, span).into_iter();
                let all = parts.map(|part| {
                    self.snapshot(Expr::builtin("subgroupAll", vec![part], Type::BOOL))
                });
                let all = all.collect();
                return Ok(super::expr::from_scalars(
                    all,
                    &ty.with_scalar(Scalar::Bool),
                ));
            }
            "WaveReadLaneFirst" | "WaveReadLaneAt" if is_bool => {
                let bits = self.convert(value, &ty.with_scalar(Scalar::Uint), span, false);
                let bits = self.lane_operation(name, bits, lane, span)?;
                return Ok(self.truth(bits, span));
            }
            "WaveReadLaneFirst" => "subgroupBroadcastFirst",
            "WaveReadLaneAt" => {
                return Ok(self.wave(
                    "subgroupShuffle",
                    std::iter::once(value).chain(lane).collect(),
                ));
            }
            // DXC computes with floats when it gets bools.
            _ if is_bool => {
                let value = self.convert(value, &ty.with_scalar(Scalar::Float), span, false);
                return self.lane_operation(name, value, lane, span);
            }
            "QuadReadLaneAt" => {
                let lane = lane.expect("two arguments");
                let read = |a: &mut Self, value: Expr, lane: u32| {
                    a.wave("quadBroadcast", vec![value, Expr::uint(lane)])
                };
                if let Some([lane]) = self.value_of(&lane).as_deref()
                    && let Some(lane @ 0..4) = lane.index()
                {
                    return Ok(read(self, value, lane));
                }
                let (lane, value) = (self.reuse(lane), self.reuse(value));
                let mut result = read(self, value.clone(), 3);
                for i in (0..3).rev() {
                    let this = read(self, value.clone(), i);
                    let here = Expr::binary(BinaryOp::Eq, lane.clone(), Expr::uint(i), Type::BOOL);
                    result = Expr {
                        kind: ExprKind::Select {
                            cond: Box::new(here),
                            accept: Box::new(this),
                            reject: Box::new(result),
                        },
                        ty: ty.clone(),
                    };
                }
                return Ok(result);
            }
            "WaveActiveSum" => "subgroupAdd",
            "WaveActiveProduct" => "subgroupMul",
            "WaveActiveMin" => "subgroupMin",
            "WaveActiveMax" => "subgroupMax",
            "WavePrefixSum" => "subgroupExclusiveAdd",
            "WavePrefixProduct" => "subgroupExclusiveMul",
            "QuadReadAcrossX" => "quadSwapX",
            "QuadReadAcrossY" => "quadSwapY",
            _ => "quadSwapDiagonal",
        };
        Ok(self.wave(function, vec![value]))
    }

    /// Calls the WGSL `function`, which gives the type of its first argument.
    fn wave(&mut self, function: &'static str, args: Vec<Expr>) -> Expr {
        let ty = args[0].ty.clone();
        self.snapshot(Expr::builtin(function, args, ty))
    }

    /// `f` of a scalar or a vector, or of each row of a matrix.
    fn by_rows_or_whole(
        &mut self,
        value: Expr,
        f: &mut dyn FnMut(&mut Self, Expr) -> R<Expr>,
    ) -> R<Expr> {
        let Type::Matrix { rows, cols, .. } = value.ty else {
            return f(self, value);
        };
        let matrix = self.reuse(value);
        let rows: Vec<Expr> = (0..rows)
            .map(|r| f(self, matrix.clone().row(r)))
            .collect::<R<_>>()?;
        let scalar = rows[0].ty.scalar().expect("a row of numbers");
        let ty = Type::Matrix {
            scalar,
            rows: rows.len() as u8,
            cols,
        };
        Ok(Expr::construct(rows, ty))
    }

    /// The global that the entry point sets to an input value.
    fn lane_value(&mut self, builtin: Builtin, name: &str, span: Span) -> Expr {
        let globals = &mut self.module.globals;
        let found = globals.iter().position(|g| g.builtin == Some(builtin));
        let index = found.unwrap_or_else(|| {
            globals.push(Global {
                builtin: Some(builtin),
                ..Global::new(name, Type::UINT, Space::Private, span)
            });
            globals.len() - 1
        });
        Expr::var(Root::Global(index), Type::UINT)
    }
}
