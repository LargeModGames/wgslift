//! The rules that give a program one right result, and an interpreter that checks them
//! on every pixel. It follows the value of each number and how far a GPU may be from it.

use std::collections::BTreeSet;

use crate::case::Texture;
use crate::generate::{OVERFLOW_TEST, skips};
use crate::tree::{
    Base, Binary, COORDINATE, Expr, Function, Id, Kind, Loop, Mode, Op, Program, SIDE, Shape, Stmt,
    Style, Target, Type, visit,
};

pub const MAX_TRIPS: u32 = 16;
pub const MAX_NESTING: usize = 2;
/// The expressions that one pixel evaluates, at most.
const MAX_STEPS: u32 = 4000;

/// Why a program has no result that every compiler must give.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Rule {
    /// More trips than `MAX_TRIPS`.
    LoopCount,
    /// More than `MAX_NESTING` loops, counted through calls.
    LoopNesting,
    /// The body of a loop writes to its counter, or the program to another thing that
    /// has no place in memory.
    BadWrite,
    /// A variable without its declaration, or a function without its value.
    Missing,
    /// The program is too slow.
    Steps,
    /// FXC evaluates the arguments of a call and the index of an assignment from left
    /// to right, DXC from right to left. HLSL does not say.
    ArgumentOrder,
    /// HLSL does not define `x / 0`, and FXC rejects a constant one.
    DivisionByZero,
    /// FXC, DXC and the hardware give different integers for a float out of range.
    FloatToInt,
    /// DXC marks signed arithmetic as free of overflow, and folds literals in 64 bits.
    SignedOverflow,
    /// An int is a float in shader model 3, so it needs a small value.
    SmallInteger,
    /// Shader model 3 divides an int by a rounded reciprocal: -14 % 5 is -3 there.
    Reciprocal,
    /// HLSL does not define the value of a variable before the first write.
    Uninitialised,
    /// HLSL does not define an index out of bounds.
    IndexRange,
    /// The result needs rounding, so a fused multiply and add can change it.
    Inexact,
    /// A comparison or a conversion so close to its limit that rounding decides.
    Unstable,
    /// An output that is not exact, because an interpolated value is in it.
    Rounded,
    /// The value is infinite, not a number or a denormal.
    Special,
    /// FXC takes `isnan` as false without `-Gis`, and wgslift does the same. DXC keeps it.
    NotANumber,
    /// The function has no result here, or one that depends on the shader model.
    Domain,
    /// FXC does not keep the sign of a zero, and the bits of a float show it.
    ZeroSign,
    /// A derivative that is not at the top of `main`, comes after a `discard`, or reads
    /// something else than inputs and constants, so that a pixel of the quad can have no
    /// value. FXC moves a derivative behind an early `return`, and DXC gives code that is
    /// not valid for the derivative of a constant.
    Derivative,
    /// A sample too close to the edge of a texel.
    TexelEdge,
    /// DXC never ends for `g = g` with a static array or struct.
    SelfCopy,
    /// DXC loses the write in `f(m -= n)`, or never ends for `(m._m00_m11 = v).x`, when
    /// `m` is a matrix.
    MatrixWriteValue,
    /// DXC evaluates one side of `true ? a : b` and `false && b` in HLSL 2018 too.
    ConstantCondition,
    /// DXC evaluates one side of `if (c ? a : b)` in HLSL 2018, and both sides of any other
    /// `?:`. FXC evaluates both.
    ConditionSelect,
    /// DXC does not cut the distance of a shift that it folds: `4 >> 33` is 0, and 2 for
    /// FXC and at run time. It computes integers without a type in 64 bits, and wgslift
    /// rejects one that needs more than 32.
    LiteralWidth,
    /// FXC for shader model 3 runs the last case for a constant value, and rejects a value
    /// that it cannot prove to be positive.
    ConstantSwitch,
    /// FXC for shader model 3 gives wrong code for a `return` in a loop or in a `switch`,
    /// for `while (++i < n)`, and for a `clip` with a constant.
    LegacyFlow,
    /// DXC gives 0 for `bool2(true, true)[i]`, and for a constant in the HLSL of naga.
    BoolIndex,
    /// DXC folds `frac(-0.25)` to 0.25 when it finds out late that the value is constant.
    NegativeFraction,
    /// DXC computes `floor(b ? 0.5 : 1.0)` in 64 bits, because the literals have no type, and
    /// then rejects its own code. naga writes the same HLSL.
    LiteralFunction,
    /// A known defect of wgslift, naga or a driver; see `SKIP` in `generate`.
    Known,
}

/// The first broken rule and the expression that breaks it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Violation {
    pub rule: Rule,
    pub at: u32,
}

/// A number and the largest distance that a GPU may have from it. The distance is NaN
/// before the first write.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Num {
    pub v: f64,
    pub err: f64,
}

impl Num {
    const UNSET: Num = Num {
        v: 0.0,
        err: f64::NAN,
    };

    fn exact(v: f64) -> Num {
        Num { v, err: 0.0 }
    }

    /// A number from the text of the program. FXC folds it in 64 bits.
    fn literal(v: f64, base: Base) -> Num {
        match base {
            Base::Float if v.is_finite() => Num {
                v: f64::from(v as f32),
                err: (v - f64::from(v as f32)).abs(),
            },
            _ => Num::exact(v),
        }
    }
}

/// Why the interpreter leaves a pixel early.
enum Stop {
    Broken(Violation),
    Discard,
}

type Result<T, E = Stop> = std::result::Result<T, E>;

fn broken<T>(rule: Rule, e: &Expr) -> Result<T> {
    Err(Stop::Broken(Violation { rule, at: e.id }))
}

/// The distance from `v` to the next float.
fn ulp(v: f64) -> f64 {
    let v = (v.abs() as f32).max(f32::MIN_POSITIVE);
    f64::from(v.next_up()) - f64::from(v)
}

/// The largest change of `f` when each argument moves inside its error.
fn spread(args: &[Num], f: &dyn Fn(&[f64]) -> f64) -> f64 {
    if args.iter().all(|a| a.err == 0.0) {
        return 0.0;
    }
    let center: Vec<f64> = args.iter().map(|a| a.v).collect();
    let center = f(&center);
    (0..1 << args.len())
        .map(|corner| {
            let side = |i: usize| if corner >> i & 1 == 0 { -1.0 } else { 1.0 };
            let at = args.iter().enumerate();
            let at: Vec<f64> = at.map(|(i, a)| a.v + a.err * side(i)).collect();
            (f(&at) - center).abs()
        })
        .fold(0.0, f64::max)
}

/// The value of `f`, which jumps, when no argument is near a jump.
fn stable(args: &[Num], f: &dyn Fn(&[f64]) -> f64) -> Result<Num, Rule> {
    if spread(args, f) != 0.0 {
        return Err(Rule::Unstable);
    }
    let values: Vec<f64> = args.iter().map(|a| a.v).collect();
    Ok(Num::exact(f(&values)))
}

/// Arithmetic on numbers.
#[derive(Debug, Clone, Copy)]
struct Math {
    /// Results may need rounding.
    approximate: bool,
    /// Integers are floats, as in shader model 3.
    small: bool,
}

impl Math {
    /// The float `v` with the error of its arguments and its own error.
    fn float(self, v: f64, spread: f64, own: f64) -> Result<Num, Rule> {
        if !v.is_finite() || v.abs() > f64::from(f32::MAX) || (v != 0.0 && v.abs() < 1e-30) {
            return Err(Rule::Special);
        }
        // Two bits to spare, because a compiler can change the order of a sum.
        let short = v == 0.0 || (v / ulp(v) / 4.0).fract() == 0.0;
        let own = if short { own } else { own + ulp(v) };
        if own > 0.0 && !self.approximate {
            return Err(Rule::Inexact);
        }
        Ok(Num {
            v: f64::from(v as f32),
            err: spread + own,
        })
    }

    fn integer(self, base: Base, v: i128) -> Result<Num, Rule> {
        let limit = 1 << 22;
        if self.small {
            let low = if base == Base::Uint { 0 } else { -limit };
            if !(low..=limit).contains(&v) {
                return Err(Rule::SmallInteger);
            }
        }
        if base == Base::Uint {
            return Ok(Num::exact(f64::from(v as u32)));
        }
        let v = i32::try_from(v).map_err(|_| Rule::SignedOverflow)?;
        Ok(Num::exact(f64::from(v)))
    }

    fn add(self, a: Num, b: Num) -> Result<Num, Rule> {
        self.float(a.v + b.v, a.err + b.err, 0.0)
    }

    fn sub(self, a: Num, b: Num) -> Result<Num, Rule> {
        self.float(a.v - b.v, a.err + b.err, 0.0)
    }

    fn mul(self, a: Num, b: Num) -> Result<Num, Rule> {
        self.float(a.v * b.v, spread(&[a, b], &|x| x[0] * x[1]), 0.0)
    }

    fn dot(self, base: Base, a: &[Num], b: &[Num]) -> Result<Num, Rule> {
        let mut sum = Num::exact(0.0);
        for (a, b) in a.iter().zip(b) {
            let product = self.binary(Binary::Mul, base, *a, *b)?;
            sum = self.binary(Binary::Add, base, sum, product)?;
        }
        Ok(sum)
    }

    fn div(self, a: Num, b: Num) -> Result<Num, Rule> {
        if b.v.abs() <= b.err || b.v == 0.0 {
            return Err(Rule::DivisionByZero);
        }
        // The GPU multiplies with the reciprocal, and a denormal one is 0.
        if (1.0 / b.v).abs() < f64::from(f32::MIN_POSITIVE) {
            return Err(Rule::Special);
        }
        let v = a.v / b.v;
        // Only the reciprocal of a power of two is exact.
        let power = b.v.abs().log2().fract() == 0.0;
        let own = if power { 0.0 } else { 3.0 * ulp(v) };
        self.float(v, spread(&[a, b], &|x| x[0] / x[1]), own)
    }

    /// The remainder with the sign of the left side.
    fn modulo(self, a: Num, b: Num) -> Result<Num, Rule> {
        let q = self.div(a, b)?;
        if q.err > 0.0 && (q.v - q.v.round()).abs() <= q.err {
            return Err(Rule::Unstable);
        }
        self.sub(a, self.mul(b, Num::exact(q.v.trunc()))?)
    }

    fn convert(self, x: Num, from: Base, to: Base) -> Result<Num, Rule> {
        match (from, to) {
            _ if from == to => Ok(x),
            _ if x.v.is_nan() => Err(Rule::Special),
            (_, Base::Bool) => stable(&[x], &|x| f64::from(x[0] != 0.0)),
            (Base::Float, _) => {
                let whole = stable(&[x], &|x| x[0].trunc() + 0.0)?;
                let (low, high) = match to {
                    Base::Uint => (0.0, 4_294_967_295.0),
                    _ => (-2_147_483_648.0, 2_147_483_647.0),
                };
                if whole.v < low || whole.v > high {
                    return Err(Rule::FloatToInt);
                }
                self.integer(to, whole.v as i128)
            }
            (_, Base::Float) => self.float(x.v, 0.0, 0.0),
            (_, Base::Uint) => self.integer(to, x.v as i128),
            // The bits of a uint above the largest int.
            (_, Base::Int) => self.integer(to, i128::from((x.v as u32).cast_signed())),
        }
    }

    fn compare(self, op: Binary, a: Num, b: Num) -> Result<Num, Rule> {
        if a.v.is_nan() || b.v.is_nan() {
            return Err(Rule::Special);
        }
        let slack = a.err + b.err;
        if slack > 0.0 && (a.v - b.v).abs() <= slack {
            return Err(Rule::Unstable);
        }
        Ok(Num::exact(f64::from(match op {
            Binary::Less => a.v < b.v,
            Binary::LessEqual => a.v <= b.v,
            Binary::Greater => a.v > b.v,
            Binary::GreaterEqual => a.v >= b.v,
            Binary::Equal => a.v == b.v,
            _ => a.v != b.v,
        })))
    }

    fn binary(self, op: Binary, base: Base, a: Num, b: Num) -> Result<Num, Rule> {
        use Binary as B;
        match op {
            B::Less | B::LessEqual | B::Greater | B::GreaterEqual | B::Equal | B::NotEqual => {
                return self.compare(op, a, b);
            }
            B::And => return Ok(Num::exact(f64::from(a.v != 0.0 && b.v != 0.0))),
            B::Or => return Ok(Num::exact(f64::from(a.v != 0.0 || b.v != 0.0))),
            _ => {}
        }
        if base == Base::Float {
            return match op {
                B::Add => self.add(a, b),
                B::Sub => self.sub(a, b),
                B::Mul => self.mul(a, b),
                B::Div => self.div(a, b),
                _ => self.modulo(a, b),
            };
        }
        let (x, y) = (a.v as i128, b.v as i128);
        if matches!(op, B::Div | B::Mod) {
            if y == 0 {
                return Err(Rule::DivisionByZero);
            }
            if self.small && y.count_ones() != 1 && y.wrapping_neg().count_ones() != 1 {
                return Err(Rule::Reciprocal);
            }
        }
        // The count of a shift has five bits.
        let count = y & 31;
        self.integer(
            base,
            match op {
                B::Add => x + y,
                B::Sub => x - y,
                B::Mul => x * y,
                B::Div => x / y,
                B::Mod => x % y,
                // The bits that leave a signed value are not an overflow.
                B::Shl if base == Base::Int => i128::from((x << count) as i32),
                B::Shl => x << count,
                B::Shr => x >> count,
                B::BitAnd => x & y,
                B::BitXor => x ^ y,
                _ => x | y,
            },
        )
    }

    /// A function whose result a GPU approximates. The errors are the limits of the
    /// WGSL specification, which are wider than the ones of Direct3D, except that sin
    /// and cos have 0.0008 in Direct3D, and FXC computes the inverse functions with a
    /// polynomial.
    fn approximate(self, name: &str, args: &[Num]) -> Result<Num, Rule> {
        let x = args[0].v;
        let y = args.get(1).map_or(0.0, |a| a.v);
        let low = args[0].v - args[0].err;
        // The GPU divides one argument by the other.
        let divides = |v: f64| (1e-3..1e6).contains(&v.abs());
        let domain = match name {
            "sqrt" => low >= 0.0,
            "rsqrt" | "log" | "log2" | "log10" => low > 0.0,
            "pow" => low > 0.0 && y.abs() < 16.0,
            "exp" | "exp2" | "sinh" | "cosh" | "tanh" => x.abs() < 16.0,
            "sin" | "cos" => x.abs() < 100.0,
            "tan" => x.abs() < 100.0 && x.cos().abs() > 0.1,
            "asin" | "acos" => x.abs() + args[0].err <= 1.0,
            "atan2" => divides(x) && divides(y),
            _ => true,
        };
        if !domain {
            return Err(Rule::Domain);
        }
        let f = |x: &[f64]| match name {
            "sqrt" => x[0].sqrt(),
            "rsqrt" => 1.0 / x[0].sqrt(),
            "exp" => x[0].exp(),
            "exp2" => x[0].exp2(),
            "log" => x[0].ln(),
            "log2" => x[0].log2(),
            "log10" => x[0].log10(),
            "sin" => x[0].sin(),
            "cos" => x[0].cos(),
            "tan" => x[0].tan(),
            "asin" => x[0].asin(),
            "acos" => x[0].acos(),
            "atan" => x[0].atan(),
            "sinh" => x[0].sinh(),
            "cosh" => x[0].cosh(),
            "tanh" => x[0].tanh(),
            "degrees" => x[0].to_degrees(),
            "radians" => x[0].to_radians(),
            "pow" => x[0].powf(x[1]),
            "atan2" => x[0].atan2(x[1]),
            _ => 1.0 / x[0],
        };
        let v = f(&args.iter().map(|a| a.v).collect::<Vec<_>>());
        let own = match name {
            "sqrt" | "rsqrt" => 5.0 * ulp(v),
            "exp" | "exp2" => (4.0 + 2.0 * x.abs()) * ulp(v),
            "log" | "log2" | "log10" => 4.0 * ulp(v) + 1e-6,
            "sin" | "cos" => 8e-4,
            "tan" => 8e-4 * 2.0 * (1.0 + v * v),
            "asin" | "acos" => 3e-4,
            "atan" | "atan2" => 4096.0 * ulp(v),
            "sinh" | "cosh" | "tanh" => (4.0 + 2.0 * x.abs()) * ulp(x.abs().exp()),
            "pow" => (8.0 + 8.0 * (y * x.log2()).abs()) * ulp(v) + v * y.abs() * 1e-6,
            _ => 3.0 * ulp(v),
        };
        self.float(v, spread(args, &f), own)
    }
}

/// What the evaluation of an expression reads and writes.
#[derive(Debug, Clone, Default)]
struct Effects {
    reads: BTreeSet<Id>,
    writes: BTreeSet<Id>,
}

impl Effects {
    fn add(&mut self, other: &Effects) {
        self.reads.extend(&other.reads);
        self.writes.extend(&other.writes);
    }

    fn meets(&self, other: &Effects) -> bool {
        let hits = |a: &Effects, b: &Effects| {
            a.writes
                .iter()
                .any(|id| b.reads.contains(id) || b.writes.contains(id))
        };
        hits(self, other) || hits(other, self)
    }
}

/// The parameters of an intrinsic that it writes.
fn writes(name: &str, i: usize) -> bool {
    matches!((name, i), ("modf" | "frexp", 1) | ("sincos", 1 | 2))
}

/// The rules that need no values.
struct Outline<'a> {
    program: &'a Program,
    /// For each function before the current one.
    effects: Vec<Effects>,
    nesting: Vec<usize>,
    discards: Vec<bool>,
}

fn rule(rule: Rule, at: u32) -> Violation {
    Violation { rule, at }
}

impl Outline<'_> {
    fn check(program: &Program) -> Result<(), Violation> {
        let mut outline = Outline {
            program,
            effects: Vec::new(),
            nesting: Vec::new(),
            discards: Vec::new(),
        };
        let mut result = Ok(());
        for var in &program.vars {
            if let Kind::Constant(e) = &var.kind {
                e.visit(&mut |e| {
                    if result.is_ok() {
                        result = outline.order(e);
                    }
                });
            }
        }
        result?;
        for function in &program.functions {
            outline.scopes(&function.body, &mut function.params.clone())?;
            outline.function(function)?;
        }
        outline.derivatives(&program.main().body)
    }

    /// `Missing` for the locals, the counters and the parameters.
    fn scopes(&self, block: &[Stmt], scope: &mut Vec<Id>) -> Result<(), Violation> {
        let start = scope.len();
        for stmt in block {
            let mut missing = false;
            if let Some(e) = stmt.expr() {
                e.visit(&mut |e| {
                    let Op::Var(id) = e.op else { return };
                    missing |= !scope.contains(&id)
                        && matches!(
                            self.program.vars[id].kind,
                            Kind::Local | Kind::Counter | Kind::Param(..) | Kind::This
                        );
                });
            }
            if missing {
                return Err(rule(Rule::Missing, 0));
            }
            if let Stmt::Declare(id, _) = stmt {
                scope.push(*id);
            }
            if let Stmt::Loop(l) = stmt {
                scope.push(l.counter);
            }
            for inner in stmt.blocks() {
                self.scopes(inner, scope)?;
            }
            if matches!(stmt, Stmt::Loop(_)) {
                scope.pop();
            }
        }
        scope.truncate(start);
        Ok(())
    }

    /// True for a place that the program can write to.
    fn writable(&self, place: &Expr) -> bool {
        let kind = place.root().map(|id| &self.program.vars[id].kind);
        matches!(
            kind,
            Some(Kind::Static(_) | Kind::Local | Kind::Param(..) | Kind::This)
        )
    }

    fn function(&mut self, function: &Function) -> Result<(), Violation> {
        let mut all = Effects::default();
        let mut discards = false;
        let mut result = Ok(());
        visit(&function.body, &mut |stmt| {
            discards |= matches!(stmt, Stmt::Discard);
            if self.program.target == Target::D3d9 && result.is_ok() {
                result = self.legacy(stmt);
            }
            if let Stmt::Loop(l) = stmt
                && !(1..=MAX_TRIPS).contains(&l.count)
            {
                result = Err(rule(Rule::LoopCount, 0));
            }
            if matches!(stmt, Stmt::If(..) | Stmt::Loop(_))
                && self.program.target == Target::Hlsl2018
                && let Some(mut e) = stmt.expr()
            {
                while e.op == Op::Not {
                    e = &e.args[0];
                }
                let writes = |e: &Expr| !self.effects(e).writes.is_empty();
                if e.op == Op::Select && e.args[1..].iter().any(writes) {
                    result = Err(rule(Rule::ConditionSelect, e.id));
                }
            }
            if let Stmt::Declare(_, Some(e)) | Stmt::Return(Some(e)) = stmt
                && self.program.target != Target::D3d9
                && matrix_write(e)
            {
                result = Err(rule(Rule::MatrixWriteValue, e.id));
            }
            if let Some(e) = stmt.expr() {
                all.add(&self.effects(e));
                e.visit(&mut |e| {
                    discards |= match e.op {
                        Op::Intrinsic("clip") => true,
                        Op::Call(f) => self.discards[f],
                        _ => false,
                    };
                    if result.is_ok() {
                        result = self.order(e);
                    }
                });
            }
        });
        result?;
        let nesting = self.nesting(&function.body);
        if nesting > MAX_NESTING {
            return Err(rule(Rule::LoopNesting, 0));
        }
        self.effects.push(all);
        self.nesting.push(nesting);
        self.discards.push(discards);
        Ok(())
    }

    /// The rules for the statements of shader model 3.
    fn legacy(&self, stmt: &Stmt) -> Result<(), Violation> {
        let mut returns = false;
        if matches!(stmt, Stmt::Loop(_) | Stmt::Switch(..)) {
            for block in stmt.blocks() {
                visit(block, &mut |s| returns |= matches!(s, Stmt::Return(_)));
            }
        }
        match stmt {
            Stmt::Switch(e, _)
                if e.op != Op::Intrinsic("clamp") || !runtime(self.program, &e.args[0]) =>
            {
                Err(rule(Rule::ConstantSwitch, e.id))
            }
            Stmt::Loop(l) if l.style == Style::While => Err(rule(Rule::LegacyFlow, 0)),
            Stmt::Expr(e) if e.op == Op::Intrinsic("clip") && !runtime(self.program, e) => {
                Err(rule(Rule::LegacyFlow, e.id))
            }
            _ if returns => Err(rule(Rule::LegacyFlow, 0)),
            _ => Ok(()),
        }
    }

    fn nesting(&self, block: &[Stmt]) -> usize {
        let of = |stmt: &Stmt| {
            let mut most = 0;
            if let Some(e) = stmt.expr() {
                e.visit(&mut |e| {
                    if let Op::Call(f) = e.op {
                        most = most.max(self.nesting[f]);
                    }
                });
            }
            let inner = stmt.blocks().into_iter().map(|b| self.nesting(b));
            let own = usize::from(matches!(stmt, Stmt::Loop(_)));
            most.max(own + inner.max().unwrap_or(0))
        };
        block.iter().map(of).max().unwrap_or(0)
    }

    fn mode(&self, e: &Expr, i: usize) -> Mode {
        match e.op {
            Op::Call(f) => match self.program.vars[self.program.functions[f].params[i]].kind {
                Kind::Param(mode, _) => mode,
                _ => Mode::InOut,
            },
            Op::Intrinsic(name) if writes(name, i) => Mode::Out,
            _ => Mode::In,
        }
    }

    fn effects(&self, e: &Expr) -> Effects {
        let mut all = Effects::default();
        e.visit(&mut |e| match e.op {
            Op::Var(id) => {
                all.reads.insert(id);
            }
            Op::Assign(_) | Op::Step { .. } => all.writes.extend(e.args[0].root()),
            Op::Call(_) | Op::Intrinsic(_) => {
                if let Op::Call(f) = e.op {
                    all.add(&self.effects[f]);
                }
                let written = (0..e.args.len()).filter(|&i| self.mode(e, i) != Mode::In);
                all.writes.extend(written.filter_map(|i| e.args[i].root()));
            }
            _ => {}
        });
        all
    }

    /// `BadWrite` and `ArgumentOrder` for the arguments of one expression.
    fn order(&self, e: &Expr) -> Result<(), Violation> {
        let written = |i: &usize| match e.op {
            Op::Assign(_) | Op::Step { .. } => *i == 0,
            _ => self.mode(e, *i) != Mode::In,
        };
        if !(0..e.args.len())
            .filter(written)
            .all(|i| self.writable(&e.args[i]))
        {
            return Err(rule(Rule::BadWrite, 0));
        }
        // FXC is the only compiler for shader model 3.
        let one_compiler = self.program.target == Target::D3d9;
        if e.op == Op::Index && e.ty.base() == Base::Bool && !matches!(e.args[1].op, Op::Literal(_))
        {
            let of = &e.args[0];
            let kind = of.root().map(|id| &self.program.vars[id].kind);
            let constant = matches!((kind, &of.ty), (Some(Kind::Constant(_)), Type::Num(..)));
            if constant || kind.is_none() || matches!(of.op, Op::Swizzle(_)) {
                return Err(rule(Rule::BoolIndex, e.id));
            }
        }
        let divides = matches!(
            e.op,
            Op::Binary(Binary::Div | Binary::Mod)
                | Op::Assign(Some(Binary::Div | Binary::Mod))
                | Op::Intrinsic("fmod")
        );
        let logarithm = matches!(e.op, Op::Intrinsic("log" | "log2" | "log10" | "pow"));
        // FXC for shader model 3 rejects one that has no value in code that never runs.
        if logarithm && self.program.target == Target::D3d9 && !runtime(self.program, &e.args[0]) {
            return Err(rule(Rule::Domain, e.id));
        }
        // Every compiler rejects a constant one, also in code that never runs.
        if divides && matches!(&e.args[1].strip().op, Op::Literal(v) if v.contains(&0.0)) {
            return Err(rule(Rule::DivisionByZero, e.id));
        }
        let wide = |v| i32::try_from(v).is_err();
        if !one_compiler && self.literal_integer(e).is_some_and(wide) {
            return Err(rule(Rule::LiteralWidth, e.id));
        }
        let literals = e.args.iter().all(|a| self.is_literal(a));
        let mut selects = false;
        e.visit(&mut |e| selects |= e.op == Op::Select);
        if matches!(e.op, Op::Intrinsic(_)) && literals && selects {
            return Err(rule(Rule::LiteralFunction, e.id));
        }
        let copy = e.op == Op::Assign(None)
            && e.ty.num().is_none()
            && e.args[0].root() == e.args[1].root();
        if !one_compiler && copy {
            return Err(rule(Rule::SelfCopy, e.id));
        }
        if !one_compiler && e.args.iter().any(matrix_write) {
            return Err(rule(Rule::MatrixWriteValue, e.id));
        }
        let mut parts: Vec<Effects> = e.args.iter().map(|a| self.effects(a)).collect();
        if matches!(e.op, Op::Call(_) | Op::Intrinsic(_)) {
            for i in (0..e.args.len()).filter(written) {
                parts[i].writes.extend(e.args[i].root());
            }
            // The object of a method is a reference, so a write in an argument shows.
            let method = matches!(e.op, Op::Call(f) if self.program.functions[f].owner.is_some());
            if method
                && !(1..e.args.len()).any(|i| written(&i))
                && let Some(object) = e.args[0].root()
            {
                parts[0].reads.remove(&object);
                parts[0].writes.remove(&object);
            }
        }
        let constant = |id: &Id| {
            matches!(
                self.program.vars[*id].kind,
                Kind::Constant(_) | Kind::Macro(_)
            )
        };
        if matches!(e.op, Op::Select | Op::Binary(Binary::And | Binary::Or))
            && self.program.target == Target::Hlsl2018
            && parts[0].reads.iter().all(constant)
            && parts[1..].iter().any(|p| !p.writes.is_empty())
        {
            return Err(rule(Rule::ConstantCondition, e.id));
        }
        match e.op {
            Op::Assign(op) => {
                let root = e.args[0].root();
                if op.is_none() && one_compiler {
                    return Ok(());
                }
                if op.is_none() && !parts[1].writes.contains(&root.unwrap_or(usize::MAX)) {
                    // Only the indexes of the place are evaluated before the write.
                    parts[0].reads.remove(&root.unwrap_or(usize::MAX));
                }
            }
            Op::Call(_) | Op::Intrinsic(_) | Op::Index if !one_compiler => {}
            _ => return Ok(()),
        }
        for (j, b) in parts.iter().enumerate() {
            if parts[..j].iter().any(|a| a.meets(b)) {
                // A place cannot become another expression.
                let value = match e.op {
                    Op::Assign(_) => j == 1 && !b.writes.is_empty(),
                    _ => self.mode(e, j) == Mode::In && !b.writes.is_empty(),
                };
                let at = if value { e.args[j].id } else { e.id };
                return Err(rule(Rule::ArgumentOrder, at));
            }
        }
        Ok(())
    }

    /// True for a float without a type: a number, or an operation on numbers.
    fn is_literal(&self, e: &Expr) -> bool {
        let args = match e.op {
            Op::Literal(_) => return e.ty == Type::FLOAT,
            Op::Var(id) => return matches!(self.program.vars[id].kind, Kind::Macro(_)),
            Op::Select => &e.args[1..],
            Op::Neg | Op::Binary(_) | Op::Intrinsic(_) => &e.args[..],
            _ => return false,
        };
        e.ty == Type::FLOAT && args.iter().all(|a| self.is_literal(a))
    }

    /// The value of an integer without a type.
    fn literal_integer(&self, e: &Expr) -> Option<i128> {
        if e.ty != Type::INT {
            return None;
        }
        let arg = |i: usize| self.literal_integer(&e.args[i]);
        match &e.op {
            Op::Literal(values) => Some(values[0] as i128),
            Op::Var(id) => match self.program.vars[*id].kind {
                Kind::Macro(value) => Some(value as i128),
                _ => None,
            },
            Op::Neg => Some(-arg(0)?),
            Op::Binary(op) => {
                let (x, y) = (arg(0)?, arg(1)?);
                match op {
                    Binary::Add => Some(x + y),
                    Binary::Sub => Some(x - y),
                    Binary::Mul => x.checked_mul(y),
                    Binary::Div => x.checked_div(y),
                    Binary::Mod => x.checked_rem(y),
                    Binary::Shl => x.checked_shl(u32::try_from(y).ok()?),
                    Binary::Shr => x.checked_shr(u32::try_from(y).ok()?),
                    Binary::BitAnd => Some(x & y),
                    Binary::BitOr => Some(x | y),
                    Binary::BitXor => Some(x ^ y),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn derivatives(&self, main: &[Stmt]) -> Result<(), Violation> {
        let mut result = Ok(());
        let mut top = true;
        for block in main.iter().flat_map(Stmt::blocks) {
            visit(block, &mut |s| top &= !matches!(s, Stmt::Return(_)));
        }
        let mut check = |e: &Expr, top: bool| {
            e.visit(&mut |d| {
                if !matches!(d.op, Op::Intrinsic("ddx" | "ddy" | "fwidth")) {
                    return;
                }
                let effects = self.effects(d);
                let input = |id: &Id| {
                    !matches!(
                        self.program.vars[*id].kind,
                        Kind::Static(_)
                            | Kind::Local
                            | Kind::Counter
                            | Kind::Param(..)
                            | Kind::This
                    )
                };
                let source = |id: &Id| {
                    let kind = &self.program.vars[*id].kind;
                    matches!(kind, Kind::Position | Kind::Coordinate)
                };
                let reads = &effects.reads;
                let inputs = reads.iter().all(input) && reads.iter().any(source);
                if !top || !effects.writes.is_empty() || !inputs {
                    result = Err(rule(Rule::Derivative, d.id));
                }
            });
        };
        for function in &self.program.functions[..self.program.functions.len() - 1] {
            visit(&function.body, &mut |s| {
                if let Some(e) = s.expr() {
                    check(e, false);
                }
            });
        }
        for stmt in main {
            if let Some(e) = stmt.expr() {
                e.visit(&mut |e| {
                    top &= match e.op {
                        Op::Call(f) => !self.discards[f],
                        Op::Intrinsic("clip") => false,
                        _ => true,
                    };
                });
                check(e, top);
            }
            for block in stmt.blocks() {
                visit(block, &mut |s| {
                    top &= !matches!(s, Stmt::Discard);
                    if let Some(e) = s.expr() {
                        check(e, false);
                    }
                });
            }
            top &= !matches!(stmt, Stmt::Discard);
        }
        result
    }
}

enum Flow {
    Next,
    Break,
    Continue,
    Return,
}

struct Run<'a> {
    program: &'a Program,
    math: Math,
    /// The levels of each texture variable.
    texels: &'a [Vec<Vec<[f64; 4]>>],
    vars: Vec<Vec<Num>>,
    pixel: [u32; 2],
    steps: u32,
    /// The functions around the statement, without `main`.
    calls: usize,
    result: Vec<Num>,
}

/// The value of `target0` in each pixel, row by row. `None` is a discarded pixel.
pub type Output = Vec<Option<Vec<Num>>>;

/// Runs a program on every pixel. The error is the first rule that it breaks.
pub fn check(program: &Program, approximate: bool) -> Result<Output, Violation> {
    Outline::check(program)?;
    let texels: Vec<_> = program.vars.iter().map(|var| texels(&var.kind)).collect();
    let mut run = Run {
        program,
        math: Math {
            approximate,
            small: program.target == Target::D3d9,
        },
        texels: &texels,
        vars: Vec::new(),
        pixel: [0, 0],
        steps: 0,
        calls: 0,
        result: Vec::new(),
    };
    let mut output = Vec::new();
    for y in 0..SIDE {
        for x in 0..SIDE {
            output.push(match run.main([x, y]) {
                Ok(()) => Some(std::mem::take(&mut run.result)),
                Err(Stop::Discard) => None,
                Err(Stop::Broken(violation)) => return Err(violation),
            });
        }
    }
    Ok(output)
}

fn texels(kind: &Kind) -> Vec<Vec<[f64; 4]>> {
    let Kind::Texture(texture) = kind else {
        return Vec::new();
    };
    let decode = |bytes: &[u8; 16]| {
        let word = |i: usize| f32::from_le_bytes([0, 1, 2, 3].map(|b| bytes[i * 4 + b]));
        [0, 1, 2, 3].map(|i| f64::from(word(i)))
    };
    let levels = texture.levels().into_iter();
    levels
        .map(|level| level.bytes.as_chunks::<16>().0.iter().map(decode).collect())
        .collect()
}

/// The components of a chain of fields, indexes and swizzles in a variable.
struct Place {
    var: Id,
    parts: Vec<usize>,
}

impl Run<'_> {
    fn main(&mut self, pixel: [u32; 2]) -> Result<()> {
        self.pixel = pixel;
        self.steps = 0;
        self.calls = 0;
        let program = self.program;
        let initial = |var: &crate::tree::Var| match &var.kind {
            Kind::Uniform(v) | Kind::Static(v) => {
                let values = v.iter().zip(program.bases(&var.ty));
                values.map(|(v, base)| Num::literal(*v, base)).collect()
            }
            Kind::Macro(v) => vec![Num::literal(*v, var.ty.base())],
            Kind::Position => position(pixel),
            Kind::Coordinate => coordinate(pixel, program.target),
            _ => Vec::new(),
        };
        self.vars = program.vars.iter().map(initial).collect();
        for (id, var) in program.vars.iter().enumerate() {
            if let Kind::Constant(e) = &var.kind {
                self.vars[id] = self.eval(e)?;
            }
        }
        match self.block(&program.main().body)? {
            Flow::Return => Ok(()),
            _ => Err(Stop::Broken(rule(Rule::Missing, 0))),
        }
    }

    fn block(&mut self, block: &[Stmt]) -> Result<Flow> {
        for stmt in block {
            match self.stmt(stmt)? {
                Flow::Next => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::Next)
    }

    fn stmt(&mut self, stmt: &Stmt) -> Result<Flow> {
        match stmt {
            Stmt::Declare(id, value) => {
                self.vars[*id] = match value {
                    Some(e) => self.eval(e)?,
                    None => vec![Num::UNSET; self.program.size(&self.program.vars[*id].ty)],
                };
            }
            Stmt::Expr(e) => drop(self.eval(e)?),
            Stmt::If(c, yes, no) => {
                let c = self.eval(c)?[0].v != 0.0;
                return self.block(if c { yes } else { no });
            }
            Stmt::Switch(e, choices) => {
                let value = self.eval(e)?[0].v;
                let hit = |label: &Option<i32>| label.map(f64::from) == Some(value);
                let choice = choices
                    .iter()
                    .find(|c| c.labels.iter().any(hit))
                    .or(choices.iter().find(|c| c.labels.contains(&None)));
                if let Some(choice) = choice {
                    return Ok(match self.block(&choice.body)? {
                        Flow::Break => Flow::Next,
                        other => other,
                    });
                }
            }
            Stmt::Loop(l) => return self.repeat(l),
            Stmt::Break => return Ok(Flow::Break),
            Stmt::Continue => return Ok(Flow::Continue),
            Stmt::Discard => return Err(Stop::Discard),
            Stmt::Return(value) => {
                self.result = match value {
                    Some(e) => self.eval(e)?,
                    None => Vec::new(),
                };
                let rough = self.result.iter().position(|n| n.err > 0.0);
                if let (0, false, Some(e), Some(i)) =
                    (self.calls, self.math.approximate, value, rough)
                {
                    let part = (e.op == Op::Construct && e.args.len() == 4).then(|| &e.args[i]);
                    return broken(Rule::Rounded, part.unwrap_or(e));
                }
                return Ok(Flow::Return);
            }
        }
        Ok(Flow::Next)
    }

    fn repeat(&mut self, l: &Loop) -> Result<Flow> {
        for trip in 0..=l.count {
            let more = trip < l.count;
            if let Some(also) = &l.also
                && (trip > 0 || l.style != Style::DoWhile)
                // Both sides of `&&` run in HLSL 2018.
                && (more || self.program.target != Target::Hlsl2021)
                && self.eval(also)?[0].v == 0.0
            {
                break;
            }
            if !more {
                break;
            }
            let i = match l.style {
                Style::ForDown => l.count - 1 - trip,
                _ => trip,
            };
            self.vars[l.counter] = vec![Num::exact(f64::from(i))];
            match self.block(&l.body)? {
                Flow::Break => break,
                Flow::Return => return Ok(Flow::Return),
                Flow::Next | Flow::Continue => {}
            }
        }
        Ok(Flow::Next)
    }

    /// The components of `e.args[0]` that `e`, a field, an index or a swizzle, names.
    fn parts(&mut self, e: &Expr) -> Result<Vec<usize>> {
        let ty = &e.args[0].ty;
        Ok(match (&e.op, ty) {
            (Op::Field(i), Type::Struct(s)) => {
                let fields = &self.program.structs[*s];
                let start = fields[..*i].iter().map(|t| self.program.size(t)).sum();
                (start..start + self.program.size(&fields[*i])).collect()
            }
            (Op::Swizzle(parts), Type::Num(_, Shape::Matrix(_, columns))) => {
                parts.iter().map(|c| c / 4 * columns + c % 4).collect()
            }
            (Op::Swizzle(parts), _) => parts.clone(),
            _ => {
                let count = match ty {
                    Type::Array(_, n) | Type::Num(_, Shape::Vector(n) | Shape::Matrix(n, _)) => *n,
                    _ => 1,
                };
                let at = self.eval(&e.args[1])?[0].v;
                if at < 0.0 || at >= count as f64 {
                    return broken(Rule::IndexRange, &e.args[1]);
                }
                let size = self.program.size(&e.ty);
                (at as usize * size..(at as usize + 1) * size).collect()
            }
        })
    }

    fn place(&mut self, e: &Expr) -> Result<Place> {
        if let Op::Var(var) = e.op {
            let parts = (0..self.program.size(&e.ty)).collect();
            return Ok(Place { var, parts });
        }
        let object = self.place(&e.args[0])?;
        let parts = self.parts(e)?;
        Ok(Place {
            var: object.var,
            parts: parts.into_iter().map(|i| object.parts[i]).collect(),
        })
    }

    fn load(&self, place: &Place) -> Vec<Num> {
        let var = &self.vars[place.var];
        place.parts.iter().map(|&i| var[i]).collect()
    }

    fn store(&mut self, place: &Place, value: &[Num]) {
        for (&i, v) in place.parts.iter().zip(value) {
            self.vars[place.var][i] = *v;
        }
    }

    /// The value of `e`, whose components can be unset.
    fn raw(&mut self, e: &Expr) -> Result<Vec<Num>> {
        match e.op {
            Op::Var(id) => Ok(self.vars[id].clone()),
            Op::Field(_) | Op::Index | Op::Swizzle(_) => {
                let object = self.raw(&e.args[0])?;
                Ok(self.parts(e)?.into_iter().map(|i| object[i]).collect())
            }
            _ => self.eval(e),
        }
    }

    /// Applies `f` to each component of both sides; a scalar fits every size.
    fn zip(
        &self,
        e: &Expr,
        a: &[Num],
        b: &[Num],
        f: impl Fn(Num, Num) -> Result<Num, Rule>,
    ) -> Result<Vec<Num>> {
        let get = |v: &[Num], i: usize| if v.len() == 1 { v[0] } else { v[i] };
        (0..a.len().max(b.len()))
            .map(|i| f(get(a, i), get(b, i)).or_else(|rule| broken(rule, e)))
            .collect()
    }

    fn convert(&self, e: &Expr, value: &[Num], from: &Type, to: &Type) -> Result<Vec<Num>> {
        let (sources, targets) = (self.program.bases(from), self.program.bases(to));
        let at = |i: usize| match (from, to) {
            _ if sources.len() == 1 => 0,
            (Type::Num(_, Shape::Matrix(_, columns)), Type::Num(_, Shape::Matrix(_, narrow))) => {
                i / narrow * columns + i % narrow
            }
            _ => i,
        };
        let one = |(i, to): (usize, &Base)| {
            let at = at(i);
            let result = self.math.convert(value[at], sources[at], *to);
            result.or_else(|rule| broken(rule, e))
        };
        targets.iter().enumerate().map(one).collect()
    }

    fn eval(&mut self, e: &Expr) -> Result<Vec<Num>> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return broken(Rule::Steps, e);
        }
        let base = e.ty.base();
        match &e.op {
            Op::Literal(values) => {
                let float = |(v, base): (&f64, Base)| match base {
                    Base::Float => self.math.float(*v, 0.0, 0.0),
                    _ => Ok(Num::exact(*v)),
                };
                let bases = self.program.bases(&e.ty);
                let values = values.iter().zip(bases).map(float);
                values.map(|v| v.or_else(|rule| broken(rule, e))).collect()
            }
            Op::Var(_) | Op::Field(_) | Op::Index | Op::Swizzle(_) => {
                let value = self.raw(e)?;
                if value.iter().any(|n| n.err.is_nan()) {
                    return broken(Rule::Uninitialised, e);
                }
                Ok(value)
            }
            Op::Neg => {
                let value = self.eval(&e.args[0])?;
                self.zip(e, &[Num::exact(0.0)], &value, |zero, v| {
                    self.math.binary(Binary::Sub, base, zero, v)
                })
            }
            Op::Not => {
                let mut value = self.eval(&e.args[0])?;
                value.iter_mut().for_each(|n| n.v = 1.0 - n.v);
                Ok(value)
            }
            Op::BitNot => {
                let value = self.eval(&e.args[0])?;
                let ones = if base == Base::Uint {
                    4_294_967_295.0
                } else {
                    -1.0
                };
                self.zip(e, &[Num::exact(ones)], &value, |ones, v| {
                    self.math.binary(Binary::BitXor, base, ones, v)
                })
            }
            Op::Step { add, prefix } => {
                let place = self.place(&e.args[0])?;
                let old = self.load(&place);
                self.set(e, &old)?;
                let op = if *add { Binary::Add } else { Binary::Sub };
                let one = [Num::exact(1.0)];
                let new = self.zip(e, &old, &one, |a, b| self.math.binary(op, base, a, b))?;
                self.store(&place, &new);
                Ok(if *prefix { new } else { old })
            }
            Op::Binary(op) => {
                let a = self.eval(&e.args[0])?;
                let decided = a[0].v == f64::from(*op == Binary::Or);
                if op.is_logic() && decided && self.program.target == Target::Hlsl2021 {
                    return Ok(a);
                }
                let b = self.eval(&e.args[1])?;
                let shift = matches!(op, Binary::Shl | Binary::Shr);
                if shift && b.iter().any(|n| n.v > 31.0) && !runtime(self.program, e) {
                    return broken(Rule::LiteralWidth, e);
                }
                let base = e.args[0].ty.base();
                known(e, *op, base, &a)?;
                self.zip(e, &a, &b, |a, b| self.math.binary(*op, base, a, b))
            }
            Op::Assign(op) => {
                let place = self.place(&e.args[0])?;
                let mut value = self.eval(&e.args[1])?;
                if let Some(op) = op {
                    let old = self.load(&place);
                    self.set(e, &old)?;
                    let from = e.args[1].ty.base();
                    let wide = base.max(from).max(Base::Int);
                    known(e, *op, wide, &old)?;
                    value = self.zip(e, &old, &value, |a, b| {
                        let a = self.math.convert(a, base, wide)?;
                        let b = self.math.convert(b, from, wide)?;
                        let result = self.math.binary(*op, wide, a, b)?;
                        self.math.convert(result, wide, base)
                    })?;
                }
                self.store(&place, &value);
                Ok(value)
            }
            Op::Select => {
                let c = self.eval(&e.args[0])?;
                let first = c[0].v != 0.0;
                if self.program.target == Target::Hlsl2021 {
                    return self.eval(&e.args[if first { 1 } else { 2 }]);
                }
                let (a, b) = (self.eval(&e.args[1])?, self.eval(&e.args[2])?);
                Ok(choose(&c, &a, &b))
            }
            Op::Convert { .. } => {
                let value = self.eval(&e.args[0])?;
                self.convert(e, &value, &e.args[0].ty, &e.ty)
            }
            Op::Construct => {
                let mut value = Vec::new();
                for arg in &e.args {
                    value.extend(self.eval(arg)?);
                }
                Ok(value)
            }
            Op::Intrinsic(name) => self.intrinsic(e, name),
            Op::Call(f) => self.call(e, &self.program.functions[*f]),
            Op::Comma => {
                self.eval(&e.args[0])?;
                self.eval(&e.args[1])
            }
        }
    }

    /// `Uninitialised` for a value that `e` reads.
    fn set(&self, e: &Expr, value: &[Num]) -> Result<()> {
        if value.iter().any(|n| n.err.is_nan()) {
            return broken(Rule::Uninitialised, e);
        }
        Ok(())
    }

    fn call(&mut self, e: &Expr, function: &Function) -> Result<Vec<Num>> {
        let program = self.program;
        let mut values = vec![Vec::new(); function.params.len()];
        let mut places = Vec::new();
        // The object of a method is a reference: read last, written first.
        let first = usize::from(function.owner.is_some());
        let order = (first..function.params.len()).chain(0..first);
        for (i, &param) in order.map(|i| (i, &function.params[i])) {
            let var = &program.vars[param];
            let (mode, default) = match &var.kind {
                Kind::Param(mode, default) => (*mode, default.as_ref()),
                _ => (Mode::InOut, None),
            };
            let Some(arg) = e.args.get(i) else {
                let default = default.into_iter().flatten();
                let default = default.zip(program.bases(&var.ty));
                values[i] = default.map(|(v, base)| Num::literal(*v, base)).collect();
                continue;
            };
            values[i] = match mode {
                Mode::In => self.eval(arg)?,
                Mode::Out => {
                    places.push((i, self.place(arg)?));
                    vec![Num::UNSET; program.size(&var.ty)]
                }
                Mode::InOut => {
                    let place = self.place(arg)?;
                    let value = self.load(&place);
                    self.set(e, &value)?;
                    places.push((i, place));
                    self.convert(arg, &value, &arg.ty, &var.ty)?
                }
            };
        }
        places.sort_by_key(|(i, _)| *i);
        for (&param, value) in function.params.iter().zip(values) {
            self.vars[param] = value;
        }
        self.calls += 1;
        let flow = self.block(&function.body)?;
        self.calls -= 1;
        if function.result.is_some() && !matches!(flow, Flow::Return) {
            return broken(Rule::Missing, e);
        }
        let result = std::mem::take(&mut self.result);
        for (i, place) in places {
            let param = function.params[i];
            let value = self.vars[param].clone();
            self.set(e, &value)?;
            let value = self.convert(e, &value, &program.vars[param].ty, &e.args[i].ty)?;
            self.store(&place, &value);
        }
        Ok(result)
    }

    fn intrinsic(&mut self, e: &Expr, name: &str) -> Result<Vec<Num>> {
        let math = self.math;
        match name {
            "ddx" | "ddy" | "fwidth" => return self.derivative(e, name),
            "tex2D" | "tex2Dlod" => {
                let at = self.eval(&e.args[1])?;
                return self.sample(e, &at);
            }
            "modf" | "frexp" | "sincos" => {
                let x = self.eval(&e.args[0])?;
                let first = self.place(&e.args[1])?;
                let each = |f: &dyn Fn(Num) -> Result<Num, Rule>| {
                    let value = x.iter().map(|x| f(*x)).collect::<Result<Vec<_>, _>>();
                    value.or_else(|rule| broken(rule, e))
                };
                if name == "modf" {
                    let whole = each(&|x| stable(&[x], &|x| x[0].trunc()))?;
                    self.store(&first, &whole);
                    return self.zip(e, &x, &whole, |x, w| math.sub(x, w));
                }
                if name == "frexp" {
                    let exponent = |x: &[f64]| match x[0] == 0.0 {
                        true => 0.0,
                        false => x[0].abs().log2().floor() + 1.0,
                    };
                    let exponents = each(&|x| stable(&[x], &exponent))?;
                    self.store(&first, &exponents);
                    // The sign of `x` is lost in shader model 5.
                    return self.zip(e, &x, &exponents, |x, exponent| {
                        let scale = exponent.v.exp2();
                        math.float(x.v.abs() / scale, x.err / scale, 0.0)
                    });
                }
                let second = self.place(&e.args[2])?;
                let sin = each(&|x| math.approximate("sin", &[x]))?;
                let cos = each(&|x| math.approximate("cos", &[x]))?;
                self.store(&first, &sin);
                self.store(&second, &cos);
                return Ok(Vec::new());
            }
            _ => {}
        }
        let args = e.args.iter().map(|a| self.eval(a));
        let args = args.collect::<Result<Vec<_>>>()?;
        if name == "clip" {
            let below = args[0]
                .iter()
                .map(|x| math.compare(Binary::Less, *x, Num::exact(0.0)));
            let below = below.collect::<Result<Vec<_>, _>>();
            let below = below.or_else(|rule| broken(rule, e))?;
            return match below.iter().any(|b| b.v != 0.0) {
                true => Err(Stop::Discard),
                false => Ok(Vec::new()),
            };
        }
        self.pure(e, name, &args).or_else(|rule| broken(rule, e))
    }

    /// An intrinsic without side effects.
    fn pure(&self, e: &Expr, name: &str, args: &[Vec<Num>]) -> Result<Vec<Num>, Rule> {
        let math = self.math;
        let base = e.args[0].ty.base();
        let float = base == Base::Float;
        if args.iter().flatten().any(|n| n.v.is_nan()) {
            match name {
                "isnan" => return Err(Rule::NotANumber),
                "isinf" | "isfinite" => {}
                _ => return Err(Rule::Special),
            }
        }
        let a = &args[0];
        let each = |f: &dyn Fn(&[Num]) -> Result<Num, Rule>| {
            (0..a.len())
                .map(|i| f(&args.iter().map(|arg| arg[i]).collect::<Vec<_>>()))
                .collect::<Result<Vec<_>, _>>()
        };
        let jump = |f: &dyn Fn(&[f64]) -> f64| each(&|x| stable(x, f));
        let smooth = |f: &dyn Fn(&[f64]) -> f64| {
            each(&|x| {
                let v = f(&x.iter().map(|n| n.v).collect::<Vec<_>>());
                Ok(Num {
                    v,
                    err: spread(x, f),
                })
            })
        };
        let word = |f: &dyn Fn(u32) -> u32| {
            each(&|x| {
                let bits = f(x[0].v as i64 as u32);
                math.convert(Num::exact(f64::from(bits)), Base::Uint, e.ty.base())
            })
        };
        let one = |n: Num| Ok(vec![n]);
        match name {
            "abs" if !float => each(&|x| math.integer(base, x[0].v.abs() as i128)),
            "abs" => smooth(&|x| x[0].abs()),
            "min" => smooth(&|x| x[0].min(x[1])),
            "max" => smooth(&|x| x[0].max(x[1])),
            "saturate" => smooth(&|x| x[0].clamp(0.0, 1.0)),
            "clamp" => {
                if args[1]
                    .iter()
                    .zip(&args[2])
                    .any(|(low, high)| low.v > high.v)
                {
                    return Err(Rule::Domain);
                }
                smooth(&|x| x[0].max(x[1]).min(x[2]))
            }
            "sign" => jump(&|x| if x[0] == 0.0 { 0.0 } else { x[0].signum() }),
            "floor" => jump(&|x| x[0].floor()),
            "ceil" => jump(&|x| x[0].ceil()),
            "trunc" => jump(&|x| x[0].trunc()),
            "frac" => {
                let mut known = !runtime(self.program, &e.args[0]);
                e.args[0].visit(&mut |e| known |= matches!(e.op, Op::Construct | Op::Select));
                each(&|x| {
                    if x[0].v < 0.0 && known {
                        return Err(Rule::NegativeFraction);
                    }
                    math.sub(x[0], stable(x, &|x| x[0].floor())?)
                })
            }
            "round" => each(&|x| {
                let tie = (x[0].v.abs().fract() - 0.5).abs() <= x[0].err;
                match (tie, math.small) {
                    // FXC folds round(2.5) to 3 for shader model 5, the GPU gives 2.
                    (true, false) => Err(Rule::Domain),
                    _ => stable(x, &|x| (x[0] + 0.5).floor()),
                }
            }),
            "step" => each(&|x| math.compare(Binary::GreaterEqual, x[1], x[0])),
            "fmod" => each(&|x| math.modulo(x[0], x[1])),
            "ldexp" => each(&|x| math.mul(x[0], math.approximate("exp2", &x[1..])?)),
            "mad" => each(&|x| {
                let product = math.binary(Binary::Mul, base, x[0], x[1])?;
                math.binary(Binary::Add, base, product, x[2])
            }),
            "lerp" => each(&|x| math.add(x[0], math.mul(x[2], math.sub(x[1], x[0])?)?)),
            // FXC folds one with a larger first edge to another value.
            "smoothstep" if !runtime(self.program, e) => each(&|x| match x[0].v > x[1].v {
                true => Err(Rule::Domain),
                false => self.smoothstep(x),
            }),
            "smoothstep" => each(&|x| self.smoothstep(x)),
            "faceforward" => {
                let away = math.compare(
                    Binary::Less,
                    math.dot(base, &args[1], &args[2])?,
                    Num::exact(0.0),
                )?;
                let side = if away.v != 0.0 { 1.0 } else { -1.0 };
                each(&|x| math.mul(x[0], Num::exact(side)))
            }
            "any" => one(Num::exact(f64::from(a.iter().any(|n| n.v != 0.0)))),
            "all" => one(Num::exact(f64::from(a.iter().all(|n| n.v != 0.0)))),
            "isnan" => jump(&|x| f64::from(x[0].is_nan())),
            "isinf" => jump(&|x| f64::from(x[0].is_infinite())),
            "isfinite" => jump(&|x| f64::from(x[0].is_finite())),
            "and" => each(&|x| math.binary(Binary::And, base, x[0], x[1])),
            "or" => each(&|x| math.binary(Binary::Or, base, x[0], x[1])),
            "select" => Ok(choose(a, &args[1], &args[2])),
            "countbits" => word(&|w| w.count_ones()),
            "reversebits" => word(&|w| w.reverse_bits()),
            "firstbitlow" => word(&|w| if w == 0 { u32::MAX } else { w.trailing_zeros() }),
            "firstbithigh" => word(&|w| {
                let w = if base == Base::Int && w >> 31 == 1 {
                    !w
                } else {
                    w
                };
                w.checked_ilog2().unwrap_or(u32::MAX)
            }),
            "asuint" | "asint" if float => each(&|x| {
                if x[0].v == 0.0 {
                    return Err(Rule::ZeroSign);
                }
                let bits = stable(x, &|x| f64::from((x[0] as f32).to_bits()))?;
                math.convert(bits, Base::Uint, e.ty.base())
            }),
            "asuint" | "asint" => each(&|x| math.convert(x[0], base, e.ty.base())),
            "asfloat" => each(&|x| {
                let value = f32::from_bits(x[0].v as i64 as u32);
                match value == 0.0 || value.is_normal() {
                    true => Ok(Num::exact(f64::from(value))),
                    false => Err(Rule::Special),
                }
            }),
            "dot" => one(math.dot(base, a, &args[1])?),
            "length" => one(math.approximate("sqrt", &[math.dot(base, a, a)?])?),
            "distance" => {
                let delta = a.iter().zip(&args[1]).map(|(a, b)| math.sub(*a, *b));
                let delta = delta.collect::<Result<Vec<_>, _>>()?;
                one(math.approximate("sqrt", &[math.dot(base, &delta, &delta)?])?)
            }
            "normalize" => {
                let scale = math.approximate("rsqrt", &[math.dot(base, a, a)?])?;
                each(&|x| math.mul(x[0], scale))
            }
            "cross" => (0..3)
                .map(|i| {
                    let (j, k) = ((i + 1) % 3, (i + 2) % 3);
                    let b = &args[1];
                    math.sub(math.mul(a[j], b[k])?, math.mul(a[k], b[j])?)
                })
                .collect(),
            "reflect" => {
                let twice = math.mul(Num::exact(2.0), math.dot(base, a, &args[1])?)?;
                each(&|x| math.sub(x[0], math.mul(twice, x[1])?))
            }
            "transpose" => {
                let (rows, columns) = rows(&e.ty);
                Ok((0..rows * columns)
                    .map(|i| a[i % columns * rows + i / columns])
                    .collect())
            }
            "determinant" => one(self.determinant(a, rows(&e.args[0].ty).0)?),
            "mul" => {
                let ((n, inner), (_, columns)) = (rows(&e.args[0].ty), rows(&e.args[1].ty));
                // A vector on the right side is a column.
                let columns = match e.args[1].ty {
                    Type::Num(_, Shape::Vector(_)) => 1,
                    _ => columns,
                };
                (0..n * columns)
                    .map(|i| {
                        let row = &a[i / columns * inner..][..inner];
                        let column = args[1].iter().skip(i % columns).step_by(columns);
                        math.dot(base, row, &column.copied().collect::<Vec<_>>())
                    })
                    .collect()
            }
            _ => each(&|x| math.approximate(name, x)),
        }
    }

    fn smoothstep(&self, x: &[Num]) -> Result<Num, Rule> {
        let math = self.math;
        // FXC and DXC compute `saturate((x - a) / 0)`, and the NaN of 0 / 0 becomes 0. FXC for
        // shader model 3 rejects a constant one.
        if x[0] == x[1] && x[0].err == 0.0 && !math.small {
            return math.compare(Binary::Greater, x[2], x[0]);
        }
        let t = math.div(math.sub(x[2], x[0])?, math.sub(x[1], x[0])?)?;
        let t = Num {
            v: t.v.clamp(0.0, 1.0),
            err: t.err,
        };
        let slope = math.sub(Num::exact(3.0), math.mul(Num::exact(2.0), t)?)?;
        math.mul(math.mul(t, t)?, slope)
    }

    fn determinant(&self, m: &[Num], n: usize) -> Result<Num, Rule> {
        if n == 1 {
            return Ok(m[0]);
        }
        let mut sum = Num::exact(0.0);
        for column in 0..n {
            let minor = (n..n * n).filter(|i| i % n != column).map(|i| m[i]);
            let minor = self.determinant(&minor.collect::<Vec<_>>(), n - 1)?;
            let term = self.math.mul(m[column], minor)?;
            sum = match column % 2 {
                0 => self.math.add(sum, term)?,
                _ => self.math.sub(sum, term)?,
            };
        }
        Ok(sum)
    }

    /// A derivative is one value for the four pixels of a quad.
    fn derivative(&mut self, e: &Expr, name: &str) -> Result<Vec<Num>> {
        let [x, y] = self.pixel.map(|c| c & !1);
        let saved = self.vars.clone();
        let mut corners = Vec::new();
        for at in [[x, y], [x + 1, y], [x, y + 1], [x + 1, y + 1]] {
            for (id, var) in self.program.vars.iter().enumerate() {
                match var.kind {
                    Kind::Position => self.vars[id] = position(at),
                    Kind::Coordinate => self.vars[id] = coordinate(at, self.program.target),
                    _ => {}
                }
            }
            corners.push(self.eval(&e.args[0])?);
        }
        self.vars = saved;
        let slope = |near: usize, far: usize, across: usize| {
            let one = |i: usize| {
                let (a, b) = (corners[near][i], corners[far][i]);
                let (c, d) = (corners[near + across][i], corners[far + across][i]);
                let slack = a.err + b.err + c.err + d.err;
                if ((b.v - a.v) - (d.v - c.v)).abs() > slack {
                    return Err(Rule::Derivative);
                }
                self.math.sub(b, a)
            };
            (0..corners[0].len())
                .map(one)
                .collect::<Result<Vec<_>, _>>()
        };
        let result = match name {
            "ddx" => slope(0, 1, 2),
            "ddy" => slope(0, 2, 1),
            _ => slope(0, 1, 2).and_then(|dx| {
                let sum = dx.iter().zip(slope(0, 2, 1)?);
                sum.map(|(dx, dy)| {
                    let size = |n: Num| Num {
                        v: n.v.abs(),
                        err: n.err,
                    };
                    self.math.add(size(*dx), size(dy))
                })
                .collect()
            }),
        };
        result.or_else(|rule| broken(rule, e))
    }

    /// The nearest texel of the level in `w`, with wrapped coordinates.
    fn sample(&self, e: &Expr, at: &[Num]) -> Result<Vec<Num>> {
        let Op::Var(id) = e.args[0].op else {
            return broken(Rule::TexelEdge, e);
        };
        let Kind::Texture(Texture { size, mips, .. }) = &self.program.vars[id].kind else {
            return broken(Rule::TexelEdge, e);
        };
        let level = at.get(3).map_or(0.0, |n| n.v);
        // The level comes from derivatives when the call does not give it.
        if (at.len() < 4 && *mips > 1) || level.fract() != 0.0 || level < 0.0 {
            return broken(Rule::Derivative, e);
        }
        let level = (level as u32).min(mips - 1);
        let mut texel = [0; 2];
        for (i, texel) in texel.iter_mut().enumerate() {
            let side = f64::from((size[i] >> level).max(1));
            let position = at[i].v * side;
            let edge = (position - position.round()).abs();
            if edge < 0.2 + at[i].err * side {
                return broken(Rule::TexelEdge, e);
            }
            *texel = position.floor().rem_euclid(side) as usize;
        }
        let width = (size[0] >> level).max(1) as usize;
        let value = self.texels[id][level as usize][texel[1] * width + texel[0]];
        Ok(value.map(Num::exact).to_vec())
    }
}

/// `Known` for an operation that `SKIP` names and that only the values show.
fn known(e: &Expr, op: Binary, base: Base, a: &[Num]) -> Result<()> {
    let quotient = op == Binary::Div && a.iter().any(|n| n.v == f64::from(u32::MAX));
    if base == Base::Uint && quotient && skips(OVERFLOW_TEST) {
        return broken(Rule::Known, e);
    }
    Ok(())
}

/// True for the value of a write to a matrix or to some of its elements.
fn matrix_write(e: &Expr) -> bool {
    let e = e.strip();
    let is_matrix = |e: &Expr| matches!(e.ty, Type::Num(_, Shape::Matrix(..)));
    let place = match e.op {
        Op::Assign(_) | Op::Step { .. } => &e.args[0],
        _ => return false,
    };
    is_matrix(place) || matches!(place.op, Op::Swizzle(_)) && is_matrix(&place.args[0])
}

/// True when `e` reads an input or a uniform itself, so no compiler knows its value.
fn runtime(program: &Program, e: &Expr) -> bool {
    let mut found = false;
    e.visit(&mut |e| {
        let Op::Var(id) = e.op else { return };
        let kind = &program.vars[id].kind;
        found |= matches!(kind, Kind::Uniform(_) | Kind::Position | Kind::Coordinate);
    });
    found
}

/// The rows and columns of a matrix. A vector is one row.
fn rows(ty: &Type) -> (usize, usize) {
    match ty {
        Type::Num(_, Shape::Matrix(rows, columns)) => (*rows, *columns),
        Type::Num(_, shape) => (1, shape.size()),
        _ => (0, 0),
    }
}

fn choose(c: &[Num], a: &[Num], b: &[Num]) -> Vec<Num> {
    (0..a.len())
        .map(|i| match c[i.min(c.len() - 1)].v != 0.0 {
            true => a[i],
            false => b[i],
        })
        .collect()
}

/// What an interpolator adds to a value, more than any GPU does.
const INTERPOLATION: f64 = 1e-4;

fn position([x, y]: [u32; 2]) -> Vec<Num> {
    let rough = |v| Num {
        v,
        err: INTERPOLATION,
    };
    vec![
        Num::exact(f64::from(x) + 0.5),
        Num::exact(f64::from(y) + 0.5),
        rough(0.5),
        rough(1.0),
    ]
}

fn coordinate([x, y]: [u32; 2], target: Target) -> Vec<Num> {
    let [u, v] = [x, y].map(|c| (c as f32 + 0.5) / SIDE as f32);
    let err = match target {
        Target::Compute => 0.0,
        _ => INTERPOLATION,
    };
    let at = |ramp: crate::case::Ramp| Num {
        v: f64::from(ramp.at(u, v)),
        err,
    };
    COORDINATE.map(at).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::Tolerance;
    use crate::tree::Var;

    fn int(v: i32) -> Expr {
        Expr::literal(&Type::INT, vec![f64::from(v)])
    }

    fn float(v: f64) -> Expr {
        Expr::literal(&Type::FLOAT, vec![v])
    }

    fn op(ty: Type, op: Op, args: Vec<Expr>) -> Expr {
        Expr {
            id: 1,
            ty,
            op,
            args,
        }
    }

    fn name(id: Id, ty: &Type) -> Expr {
        op(ty.clone(), Op::Var(id), Vec::new())
    }

    fn binary(b: Binary, x: Expr, y: Expr) -> Expr {
        op(x.ty.clone(), Op::Binary(b), vec![x, y])
    }

    fn set(id: Id, value: Expr) -> Stmt {
        let place = name(id, &value.ty);
        Stmt::Expr(op(value.ty.clone(), Op::Assign(None), vec![place, value]))
    }

    /// `for`, with variable 1 as the counter.
    fn repeat(count: u32, body: Vec<Stmt>) -> Stmt {
        Stmt::Loop(Loop {
            style: Style::For,
            counter: 1,
            count,
            also: None,
            body,
        })
    }

    /// A program with an int x (0), a counter (1), a float y (2) and the input (3).
    fn program(target: Target, mut body: Vec<Stmt>) -> Program {
        let float4 = Type::vector(Base::Float, 4);
        body.insert(0, Stmt::Declare(0, Some(int(1))));
        body.insert(1, Stmt::Declare(2, None));
        body.push(Stmt::Return(Some(Expr::literal(&float4, vec![0.0; 4]))));
        let kinds = [
            (Type::INT, Kind::Local),
            (Type::INT, Kind::Counter),
            (Type::FLOAT, Kind::Local),
            (float4.clone(), Kind::Coordinate),
        ];
        Program {
            target,
            structs: Vec::new(),
            vars: kinds.map(|(ty, kind)| Var { ty, kind }).into(),
            functions: vec![Function {
                name: 0,
                owner: None,
                params: Vec::new(),
                result: Some(float4),
                statics: Vec::new(),
                body,
            }],
            tolerance: Tolerance::ulp(0),
        }
    }

    fn broken(target: Target, body: Vec<Stmt>) -> Option<Rule> {
        check(&program(target, body), false).err().map(|v| v.rule)
    }

    #[test]
    fn a_loop_needs_a_small_count_and_a_counter_that_nothing_writes() {
        let modern = |body| broken(Target::Hlsl2018, body);
        assert_eq!(modern(vec![repeat(16, vec![set(0, int(2))])]), None);
        assert_eq!(modern(vec![repeat(17, Vec::new())]), Some(Rule::LoopCount));
        assert_eq!(modern(vec![repeat(0, Vec::new())]), Some(Rule::LoopCount));
        let three = repeat(1, vec![repeat(1, vec![repeat(1, Vec::new())])]);
        assert_eq!(modern(vec![three]), Some(Rule::LoopNesting));
        let write = repeat(2, vec![set(1, int(0))]);
        assert_eq!(modern(vec![write]), Some(Rule::BadWrite));
    }

    #[test]
    fn a_rule_stops_what_hlsl_leaves_open() {
        let x = || name(0, &Type::INT);
        let y = || name(2, &Type::FLOAT);
        let to_int = |e| op(Type::INT, Op::Convert { explicit: true }, vec![e]);
        let most = || int(i32::MAX);
        let huge = 100.0_f64.exp2();
        let cases = [
            (
                Rule::DivisionByZero,
                set(0, binary(Binary::Div, x(), int(0))),
            ),
            (Rule::DivisionByZero, {
                let zero = binary(Binary::Sub, x(), x());
                set(0, binary(Binary::Mod, x(), zero))
            }),
            (Rule::FloatToInt, set(0, to_int(float(8_589_934_592.0)))),
            (
                Rule::SignedOverflow,
                set(0, binary(Binary::Add, most(), x())),
            ),
            (
                Rule::LiteralWidth,
                set(0, binary(Binary::Shr, int(4), int(33))),
            ),
            (Rule::LiteralWidth, {
                let wide = set(0, binary(Binary::Shl, int(3), int(31)));
                Stmt::If(
                    op(Type::BOOL, Op::Binary(Binary::Greater), vec![x(), x()]),
                    vec![wide],
                    Vec::new(),
                )
            }),
            (Rule::Uninitialised, set(2, y())),
            (
                Rule::Inexact,
                set(2, binary(Binary::Div, float(1.0), float(3.0))),
            ),
            (
                Rule::Special,
                set(2, binary(Binary::Mul, float(huge), float(huge))),
            ),
            (Rule::Derivative, {
                set(2, op(Type::FLOAT, Op::Intrinsic("ddx"), vec![float(1.0)]))
            }),
        ];
        for (rule, stmt) in cases {
            assert_eq!(broken(Target::Hlsl2018, vec![stmt]), Some(rule));
        }
    }

    #[test]
    fn a_dot_of_integers_can_overflow() {
        let half = Expr::literal(&Type::vector(Base::Int, 2), vec![f64::from(1 << 30), 1.0]);
        let two = Expr::literal(&Type::vector(Base::Int, 2), vec![2.0, 1.0]);
        let stmt = set(0, op(Type::INT, Op::Intrinsic("dot"), vec![half, two]));
        let program = program(Target::Hlsl2018, vec![stmt]);
        let rule = check(&program, true).err().map(|v| v.rule);
        assert_eq!(rule, Some(Rule::SignedOverflow));
    }

    #[test]
    fn a_choice_in_an_if_has_no_side_effect() {
        let choose = |target| {
            let condition = op(
                Type::BOOL,
                Op::Binary(Binary::Greater),
                vec![name(0, &Type::INT), int(0)],
            );
            let step = Op::Step {
                add: true,
                prefix: false,
            };
            let write = op(Type::INT, step, vec![name(0, &Type::INT)]);
            let write = op(Type::BOOL, Op::Convert { explicit: true }, vec![write]);
            let no = Expr::literal(&Type::BOOL, vec![0.0]);
            let select = op(Type::BOOL, Op::Select, vec![condition, no, write]);
            broken(target, vec![Stmt::If(select, Vec::new(), Vec::new())])
        };
        assert_eq!(choose(Target::Hlsl2018), Some(Rule::ConditionSelect));
        assert_eq!(choose(Target::D3d9), None);
    }

    #[test]
    fn frac_has_no_negative_constant_in_a_part() {
        let frac = |parts: fn(Expr) -> Expr| {
            let mut program = program(Target::Hlsl2018, Vec::new());
            let kind = Kind::Uniform(vec![-0.5]);
            program.vars.push(Var {
                ty: Type::FLOAT,
                kind,
            });
            let argument = parts(name(4, &Type::FLOAT));
            let ty = argument.ty.clone();
            let value = op(ty, Op::Intrinsic("frac"), vec![argument]);
            let value = op(Type::INT, Op::Convert { explicit: true }, vec![value]);
            program.functions[0]
                .body
                .insert(0, Stmt::Declare(0, Some(value)));
            check(&program, true).err().map(|v| v.rule)
        };
        assert_eq!(frac(|k| k), None);
        let pair = |k| {
            let half = Expr::literal(&Type::FLOAT, vec![-0.5]);
            op(Type::vector(Base::Float, 2), Op::Construct, vec![k, half])
        };
        assert_eq!(frac(pair), Some(Rule::NegativeFraction));
    }

    #[test]
    fn isnan_does_not_see_a_nan() {
        let isnan = |v| {
            let mut program = program(Target::Hlsl2018, Vec::new());
            let kind = Kind::Uniform(vec![v]);
            program.vars.push(Var {
                ty: Type::FLOAT,
                kind,
            });
            let value = op(
                Type::BOOL,
                Op::Intrinsic("isnan"),
                vec![name(4, &Type::FLOAT)],
            );
            let discard = Stmt::If(value, vec![Stmt::Discard], Vec::new());
            program.functions[0].body.insert(0, discard);
            check(&program, false).err().map(|v| v.rule)
        };
        assert_eq!(isnan(1.0), None);
        assert_eq!(isnan(f64::NAN), Some(Rule::NotANumber));
    }

    /// The rule that `make(k)` breaks when the uniform `k` has this value.
    fn with_uniform(ty: Type, value: f64, make: impl Fn(Expr) -> Expr) -> Option<Rule> {
        let mut program = program(Target::Hlsl2018, Vec::new());
        let values = vec![value; ty.num().map_or(0, |n| n.1.size())];
        let value = make(name(4, &ty));
        program.vars.push(Var {
            ty,
            kind: Kind::Uniform(values),
        });
        program.vars.push(Var {
            ty: value.ty.clone(),
            kind: Kind::Local,
        });
        let declare = Stmt::Declare(5, Some(value));
        program.functions[0].body.insert(0, declare);
        check(&program, true).err().map(|v| v.rule)
    }

    #[test]
    fn a_division_has_a_reciprocal() {
        let one = |k| binary(Binary::Div, float(1.0), k);
        assert_eq!(with_uniform(Type::FLOAT, 1e20, one), None);
        assert_eq!(with_uniform(Type::FLOAT, 2e38, one), Some(Rule::Special));
        let angle = |k: Expr| op(Type::FLOAT, Op::Intrinsic("atan2"), vec![k.clone(), k]);
        assert_eq!(with_uniform(Type::FLOAT, 100.0, angle), None);
        for far in [0.0, 1e-6, 1e30, 3.4e38] {
            let rule = with_uniform(Type::FLOAT, far, angle);
            assert_eq!(rule, Some(Rule::Domain), "{far}");
        }
    }

    #[test]
    fn known_defects_depend_on_the_values() {
        let uint = |n| Type::vector(Base::Uint, n);
        let divided = |by: f64| {
            move |k| {
                let number = Expr::literal(&uint(1), vec![by]);
                op(uint(1), Op::Binary(Binary::Div), vec![number, k])
            }
        };
        let most = f64::from(u32::MAX);
        assert_eq!(with_uniform(uint(1), 3.0, divided(most)), Some(Rule::Known));
        assert_eq!(with_uniform(uint(1), 3.0, divided(most - 1.0)), None);
        let edges = |k: Expr| {
            let args = vec![k.clone(), k, float(2.0)];
            op(Type::FLOAT, Op::Intrinsic("smoothstep"), args)
        };
        assert_eq!(with_uniform(Type::FLOAT, 1.0, edges), None);
    }

    #[test]
    fn a_constant_smoothstep_has_edges_in_order() {
        let step = |low: Expr| {
            let args = vec![low, float(1.0), float(1.0)];
            op(Type::FLOAT, Op::Intrinsic("smoothstep"), args)
        };
        assert_eq!(with_uniform(Type::FLOAT, 2.0, step), None);
        let constant = |low| broken(Target::Hlsl2018, vec![set(2, step(float(low)))]);
        assert_eq!(constant(2.0), Some(Rule::Domain));
        assert_eq!(constant(0.0), None);
    }

    #[test]
    fn an_argument_can_write_the_object_and_sincos_one_place() {
        // `int m(int v) { return v; }` of a struct with one int.
        let object = Type::Struct(0);
        let called = |argument: Expr| {
            let mut program = program(Target::Hlsl2018, Vec::new());
            program.structs.push(vec![Type::INT]);
            let local = |ty: &Type, kind| Var {
                ty: ty.clone(),
                kind,
            };
            program.vars.extend([
                local(&object, Kind::This),
                local(&Type::INT, Kind::Param(Mode::In, None)),
                local(&object, Kind::Local),
            ]);
            let method = Function {
                name: 1,
                owner: Some(0),
                params: vec![4, 5],
                result: Some(Type::INT),
                statics: Vec::new(),
                body: vec![Stmt::Return(Some(name(5, &Type::INT)))],
            };
            program.functions.insert(0, method);
            let zero = Expr::literal(&object, vec![0.0]);
            let call = op(Type::INT, Op::Call(0), vec![name(6, &object), argument]);
            let body = &mut program.functions[1].body;
            body.insert(0, Stmt::Declare(6, Some(zero)));
            body.insert(1, Stmt::Expr(call));
            check(&program, false).err().map(|v| v.rule)
        };
        let field = op(Type::INT, Op::Field(0), vec![name(6, &object)]);
        assert_eq!(called(field.clone()), None);
        let write = op(Type::INT, Op::Assign(None), vec![field, int(2)]);
        assert_eq!(called(write), None);

        let sincos = |target, cos: Id| {
            let args = vec![float(0.0), name(2, &Type::FLOAT), name(cos, &Type::FLOAT)];
            let call = op(Type::Sampler, Op::Intrinsic("sincos"), args);
            let mut program = program(target, vec![Stmt::Expr(call)]);
            program.vars.push(Var {
                ty: Type::FLOAT,
                kind: Kind::Local,
            });
            program.functions[0].body.insert(0, Stmt::Declare(4, None));
            check(&program, true).err().map(|v| v.rule)
        };
        assert_eq!(sincos(Target::Hlsl2018, 4), None);
        assert_eq!(sincos(Target::Hlsl2018, 2), Some(Rule::ArgumentOrder));
        assert_eq!(sincos(Target::D3d9, 2), None);
    }

    #[test]
    fn a_loop_ends_at_its_second_condition() {
        let counted = |target, style, limit| {
            // `x` starts at 1, and each test of the condition adds 1.
            let step = Op::Step {
                add: true,
                prefix: true,
            };
            let write = op(Type::INT, step, vec![name(0, &Type::INT)]);
            let also = op(
                Type::BOOL,
                Op::Binary(Binary::Less),
                vec![write, int(limit)],
            );
            let stmt = Stmt::Loop(Loop {
                style,
                counter: 1,
                count: 4,
                also: Some(also),
                body: Vec::new(),
            });
            let mut program = program(target, vec![stmt]);
            let x = name(0, &Type::INT);
            let x = op(Type::FLOAT, Op::Convert { explicit: true }, vec![x]);
            let float4 = Type::vector(Base::Float, 4);
            let zero = float(0.0);
            let value = op(
                float4,
                Op::Construct,
                vec![x, zero.clone(), zero.clone(), zero],
            );
            *program.functions[0].body.last_mut().unwrap() = Stmt::Return(Some(value));
            check(&program, false).unwrap()[0].as_ref().unwrap()[0].v
        };
        assert_eq!(counted(Target::Hlsl2021, Style::For, 3), 3.0);
        assert_eq!(counted(Target::Hlsl2021, Style::For, 100), 5.0);
        // Both sides of `&&` run.
        assert_eq!(counted(Target::Hlsl2018, Style::For, 100), 6.0);
        assert_eq!(counted(Target::Hlsl2018, Style::DoWhile, 100), 5.0);
    }

    #[test]
    fn a_function_has_an_argument_with_a_type() {
        let floor = |yes: fn(Expr) -> Expr| {
            move |k: Expr| {
                let above = op(
                    Type::BOOL,
                    Op::Binary(Binary::Greater),
                    vec![k.clone(), float(0.0)],
                );
                let select = op(Type::FLOAT, Op::Select, vec![above, yes(k), float(0.5)]);
                op(Type::FLOAT, Op::Intrinsic("floor"), vec![select])
            }
        };
        let literal = floor(|_| float(1.0));
        let rule = with_uniform(Type::FLOAT, 1.0, literal);
        assert_eq!(rule, Some(Rule::LiteralFunction));
        assert_eq!(with_uniform(Type::FLOAT, 1.0, floor(|k| k)), None);
    }

    #[test]
    fn an_argument_cannot_write_what_another_one_reads() {
        let step = Op::Step {
            add: true,
            prefix: false,
        };
        let write = op(Type::INT, step, vec![name(0, &Type::INT)]);
        let args = vec![write, name(0, &Type::INT)];
        let body = vec![set(0, op(Type::INT, Op::Intrinsic("max"), args))];
        assert_eq!(
            broken(Target::Hlsl2018, body.clone()),
            Some(Rule::ArgumentOrder)
        );
        assert_eq!(broken(Target::D3d9, body), None);
    }

    #[test]
    fn shader_model_3_has_its_own_rules() {
        let end = Stmt::Return(Some(Expr::literal(
            &Type::vector(Base::Float, 4),
            vec![0.0; 4],
        )));
        let cases = [
            (Rule::LegacyFlow, repeat(2, vec![end])),
            (Rule::ConstantSwitch, Stmt::Switch(int(1), Vec::new())),
            (
                Rule::SmallInteger,
                set(0, binary(Binary::Mul, int(4096), int(4096))),
            ),
            (
                Rule::Reciprocal,
                set(0, binary(Binary::Mod, int(-14), int(5))),
            ),
        ];
        for (rule, stmt) in cases {
            assert_eq!(broken(Target::Hlsl2018, vec![stmt.clone()]), None);
            assert_eq!(broken(Target::D3d9, vec![stmt]), Some(rule));
        }
    }

    #[test]
    fn an_error_grows_with_the_operations() {
        let y = || name(2, &Type::FLOAT);
        let input = op(
            Type::FLOAT,
            Op::Swizzle(vec![0]),
            vec![name(3, &Type::vector(Base::Float, 4))],
        );
        let sine = op(Type::FLOAT, Op::Intrinsic("sin"), vec![input]);
        let mut program = program(Target::Hlsl2018, vec![set(2, sine)]);
        let vector = Type::vector(Base::Float, 4);
        let four = op(vector, Op::Construct, vec![float(0.0), y(), y(), y()]);
        *program.functions[0].body.last_mut().expect("a return") = Stmt::Return(Some(four));
        assert_eq!(
            check(&program, false).map_err(|v| v.rule),
            Err(Rule::Inexact)
        );
        let output = check(&program, true).expect("a valid program");
        let first = output[0].as_ref().expect("a pixel")[1];
        assert!((first.v - 0.5_f64.sin()).abs() < 1e-6, "{first:?}");
        assert!((8e-4..1e-3).contains(&first.err), "{first:?}");
    }
}
