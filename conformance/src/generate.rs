//! Random programs. The generator picks types and shapes; `check` finds what HLSL leaves
//! open, and `repair` cuts it out.

use crate::case::{Content, Dim, Format, Texture, Tolerance};
use crate::check::{self, MAX_NESTING, MAX_TRIPS, Rule, Violation};
use crate::data::Rng;
use crate::tree::{
    Base, Binary, Choice, Expr, Function, Id, Kind, Loop, Mode, Op, Program, Shape, Stmt, Style,
    Target, Type, Var,
};

/// The expressions of one program, about.
const BUDGET: u32 = 220;

/// What wgslift does not support yet or translates wrong. Each of these hides the other
/// failures of a program, so the generator leaves it out. Remove a line when wgslift has
/// the fix. `tests/cases.rs` pins the wrong ones.
const SQUARE: &str = "float2x2 to float4 without a cast, or back";
const OVERLOAD_WRITE: &str = "swizzle of a matrix that an overload writes";
const GLOBAL_SELECT: &str = "?: of matrices in the value of a global";
const GLOBAL_FUNCTION: &str = "functions in the value of a global that naga does not fold";
const NESTED: &str = "constant condition of a ?: with a vector in a constructor";
pub(crate) const EQUAL_EDGES: &str = "smoothstep with two equal edges";
pub(crate) const WIDE_SHIFT: &str = "uint vector shifted by a vector with a count above 31";
pub(crate) const OVERFLOW_TEST: &str = "largest uint divided by a uint";
const SWIZZLE_INDEX: &str = "write to an element of a swizzle";
const SCALAR_REFLECT: &str = "reflect and faceforward of scalars";
const SINGLE: &str = "float1x1 to a larger type";
const SINCOS_MATRIX: &str = "sincos of a matrix";
pub(crate) const METHOD_OBJECT: &str = "write to the object of a method in an argument";
pub(crate) const SAME_PLACE: &str = "sincos with one place for both results";
const SKIP: [&str; 26] = [
    "asfloat, asint, asuint",
    "countbits, reversebits, firstbitlow, firstbithigh",
    "isnan and modf of a matrix",
    "select, and, or",
    "cast of 0 to a struct",
    SWIZZLE_INDEX,
    SCALAR_REFLECT,
    SINGLE,
    SINCOS_MATRIX,
    METHOD_OBJECT,
    SAME_PLACE,
    "overload with an out parameter",
    OVERLOAD_WRITE,
    SQUARE,
    GLOBAL_SELECT,
    GLOBAL_FUNCTION,
    // naga panics when it folds the select.
    NESTED,
    // WGSL leaves it open, and Vulkan gives another value than Direct3D.
    EQUAL_EDGES,
    // naga rejects the constant part of the vector.
    WIDE_SHIFT,
    // The NVIDIA compiler fails for `a > 0xffffffff / b`.
    OVERFLOW_TEST,
    "repeated element of a matrix with one column",
    "int matrix in a uniform",
    "matrix with one row or column in a uniform",
    "struct with a struct or an array in a uniform",
    // In a uniform naga panics for SPIR-V, or writes SPIR-V that resets the GPU. Its HLSL loses
    // the writes.
    "matrix with two columns in a struct",
    // naga copies between the two matrix orders of HLSL, and DXC mixes the elements.
    "array of matrices in a struct",
];

pub(crate) fn skips(feature: &str) -> bool {
    SKIP.contains(&feature)
}

const FLOATS: [f64; 18] = [
    0.0, 1.0, -1.0, 0.5, -0.5, 0.25, 2.0, -2.0, 1.5, 3.0, 4.0, 8.0, 0.125, -3.0, 5.0, 10.0, -7.5,
    16.0,
];
const ROUGH: [f64; 8] = [0.1, 0.3, -0.7, 1.7, 3.1, 0.01, -2.6, 6.2];
/// Only a uniform can hold these.
const SPECIAL: [f64; 5] = [
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::NAN,
    f32::MAX as f64,
    -0.0,
];
const INTS: [f64; 16] = [
    0.0, 1.0, 2.0, 3.0, -1.0, -2.0, 4.0, 5.0, 7.0, 8.0, 16.0, -7.0, 31.0, 100.0, 255.0, -16.0,
];
const WIDE_INTS: [f64; 6] = [
    2_147_483_647.0,
    -2_147_483_648.0,
    -2_147_483_647.0,
    65_535.0,
    1_073_741_824.0,
    16_777_217.0,
];
const WIDE_UINTS: [f64; 6] = [
    4_294_967_295.0,
    2_147_483_648.0,
    2_147_483_647.0,
    65_536.0,
    3_000_000_000.0,
    16_777_217.0,
];

struct Generator {
    rng: Rng,
    program: Program,
    approximate: bool,
    /// The last expression id.
    last: u32,
    budget: u32,
    /// The variables that an expression can name.
    scope: Vec<Id>,
    /// The trips of each loop, by its counter.
    counts: Vec<(Id, u32)>,
    /// The loops around the statement, the most in this function, and the most in each
    /// finished function.
    nesting: usize,
    deepest: usize,
    nestings: Vec<usize>,
    /// The result of the function around the statement.
    result: Option<Type>,
    /// The name of the function around the statement.
    function: usize,
    /// The struct of a method.
    owner: Option<usize>,
    in_main: bool,
    /// Inside a loop, so `break` and `continue` are possible.
    in_loop: bool,
    /// FXC has no `continue` in a `switch`.
    can_continue: bool,
    /// See `Rule::LegacyFlow`.
    can_return: bool,
    /// Only expressions without side effects.
    pure: bool,
    in_index: bool,
}

/// The program of a seed, without anything that HLSL leaves open.
pub fn generate(seed: u64, target: Target, approximate: bool) -> Program {
    let mut generator = Generator::new(seed, target, approximate);
    generator.globals();
    for _ in 0..generator.below(4) {
        generator.function();
    }
    generator.main();
    generator.repair()
}

/// The tolerance that the errors of the outputs ask for: twice the largest one, for the
/// two sides.
pub fn tolerance(target: Target, output: &check::Output) -> Tolerance {
    let errors = output.iter().flatten().flatten().map(|n| n.err);
    // FXC computes `floor(x)` as `x - frac(x)` in shader model 3, and a driver merges that
    // with the sum in `x`, so 1 can become 0.99999994.
    let least = if target == Target::D3d9 { 1e-5 } else { 0.0 };
    let most = errors.fold(least, f64::max);
    Tolerance {
        abs: (most > 0.0).then_some((most * 2.0) as f32),
        ..Tolerance::ulp(0)
    }
}

impl Generator {
    fn new(seed: u64, target: Target, approximate: bool) -> Generator {
        Generator {
            rng: Rng::new(seed),
            program: Program {
                target,
                structs: Vec::new(),
                vars: Vec::new(),
                functions: Vec::new(),
                tolerance: Tolerance::ulp(0),
            },
            approximate,
            last: 0,
            budget: BUDGET,
            scope: Vec::new(),
            counts: Vec::new(),
            nesting: 0,
            deepest: 0,
            nestings: Vec::new(),
            result: None,
            function: 0,
            owner: None,
            in_main: false,
            in_loop: false,
            can_continue: false,
            can_return: true,
            pure: false,
            in_index: false,
        }
    }

    fn below(&mut self, n: usize) -> usize {
        ((u64::from(self.rng.word()) * n as u64) >> 32) as usize
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn pick<T: Clone>(&mut self, list: &[T]) -> T {
        list[self.below(list.len())].clone()
    }

    fn d3d9(&self) -> bool {
        self.program.target == Target::D3d9
    }

    fn make(&mut self, ty: &Type, op: Op, args: Vec<Expr>) -> Expr {
        self.last += 1;
        Expr {
            id: self.last,
            ty: ty.clone(),
            op,
            args,
        }
    }

    fn var(&mut self, ty: Type, kind: Kind) -> Id {
        self.program.vars.push(Var { ty, kind });
        self.program.vars.len() - 1
    }

    fn name(&mut self, id: Id) -> Expr {
        let ty = self.program.vars[id].ty.clone();
        self.make(&ty, Op::Var(id), Vec::new())
    }

    // Types and values.

    fn base(&mut self) -> Base {
        // FXC accepts a uint in shader model 3 only when it can prove that it is positive.
        let unsigned = if self.d3d9() { 0 } else { 15 };
        match self.below(100) {
            n if n < unsigned => Base::Uint,
            n if n < 40 => Base::Int,
            n if n < 50 => Base::Bool,
            _ => Base::Float,
        }
    }

    fn numeric(&mut self) -> Type {
        let base = self.base();
        match self.below(20) {
            0..9 => Type::Num(base, Shape::Scalar),
            9..17 => Type::vector(base, self.below(3) + 2),
            _ => {
                let base = if self.chance(75) { Base::Float } else { base };
                let mut side = || match self.below(12) {
                    0 => 1,
                    n => n % 3 + 2,
                };
                let shape = Shape::Matrix(side(), side());
                Type::Num(base, shape)
            }
        }
    }

    fn any_type(&mut self) -> Type {
        match self.below(10) {
            // The text of a method comes before the constants, so it cannot name one.
            _ if self.owner.is_some() => self.numeric(),
            0 => {
                let (ty, n) = match self.below(4) {
                    0 => (self.any_type(), self.below(2) + 2),
                    _ => (self.numeric(), self.pick(&[2, 3, 4, 4, 5, 8])),
                };
                Type::Array(Box::new(ty), n)
            }
            1 if !self.program.structs.is_empty() => {
                Type::Struct(self.below(self.program.structs.len()))
            }
            _ => self.numeric(),
        }
    }

    /// True for a type that can be in a uniform.
    fn uniform(&self, ty: &Type) -> bool {
        match ty {
            Type::Struct(s) => {
                let plain = |t: &Type| matches!(t, Type::Num(..));
                let fields = &self.program.structs[*s];
                (fields.iter().all(plain)
                    || !skips("struct with a struct or an array in a uniform"))
                    && fields.iter().all(|t| self.uniform(t))
            }
            // Each compiler has other names for the elements of an array of arrays.
            Type::Array(ty, _) => !matches!(**ty, Type::Array(..)) && self.uniform(ty),
            Type::Num(base, Shape::Matrix(rows, columns)) => {
                // DXC reads a matrix with one register from the start of the register.
                let line = *rows == 1 || *columns == 1;
                !(line && !self.d3d9()
                    || line && skips("matrix with one row or column in a uniform")
                    || *base != Base::Float && skips("int matrix in a uniform"))
            }
            _ => true,
        }
    }

    fn value(&mut self, base: Base) -> f64 {
        let wide = !self.d3d9() && self.chance(6);
        match base {
            Base::Bool => self.below(2) as f64,
            Base::Int if wide => self.pick(&WIDE_INTS),
            Base::Int => self.pick(&INTS),
            Base::Uint if wide => self.pick(&WIDE_UINTS),
            Base::Uint => self.pick(&INTS).abs(),
            Base::Float if self.approximate && self.chance(40) => self.pick(&ROUGH),
            Base::Float => self.pick(&FLOATS),
        }
    }

    fn values(&mut self, ty: &Type) -> Vec<f64> {
        let bases = self.program.bases(ty);
        bases.into_iter().map(|b| self.value(b)).collect()
    }

    fn literal(&mut self, ty: &Type) -> Expr {
        let values = match ty {
            Type::Num(..) => self.values(ty),
            _ => vec![0.0; self.program.size(ty)],
        };
        self.make(ty, Op::Literal(values), Vec::new())
    }

    fn constant(&mut self, ty: &Type) -> Expr {
        if ty.num().is_none() {
            return self.literal(ty);
        }
        let constant = |id: &Id| matches!(self.program.vars[*id].kind, Kind::Constant(_));
        let constants = self.scope.iter().copied().filter(constant).collect();
        let scope = std::mem::replace(&mut self.scope, constants);
        self.pure = true;
        let value = self.expr(ty, 2);
        self.pure = false;
        self.scope = scope;
        let mut hides = false;
        value.visit(&mut |e| {
            hides |= match e.op {
                Op::Select => {
                    matches!(e.ty, Type::Num(_, Shape::Matrix(..))) && skips(GLOBAL_SELECT)
                }
                Op::Intrinsic(
                    "lerp" | "smoothstep" | "determinant" | "transpose" | "reflect" | "faceforward",
                ) => skips(GLOBAL_FUNCTION),
                _ => false,
            }
        });
        match hides {
            true => self.literal(ty),
            false => value,
        }
    }

    fn globals(&mut self) {
        for _ in 0..self.below(3) {
            let count = self.below(3) + 2;
            let mut fields = Vec::new();
            while fields.len() < count {
                fields.push(self.any_type());
                fields.retain(field);
            }
            self.program.structs.push(fields);
        }
        for _ in 0..self.below(4) + 1 {
            let mut ty = self.any_type();
            while !self.uniform(&ty) {
                ty = self.any_type();
            }
            let mut values = self.values(&ty);
            for (value, base) in values.iter_mut().zip(self.program.bases(&ty)) {
                if base == Base::Float && !self.d3d9() && self.chance(4) {
                    *value = self.pick(&SPECIAL);
                }
            }
            let id = self.var(ty, Kind::Uniform(values));
            self.scope.push(id);
        }
        for _ in 0..self.below(3) {
            let ty = self.any_type();
            let kind = if self.chance(50) {
                Kind::Constant(self.constant(&ty))
            } else {
                Kind::Static(self.values(&ty))
            };
            let id = self.var(ty, kind);
            self.scope.push(id);
        }
        if self.chance(15) {
            let base = self.base();
            let value = self.value(base);
            let id = self.var(Type::Num(base, Shape::Scalar), Kind::Macro(value));
            self.scope.push(id);
        }
        // wgslift reads textures only through the Direct3D 9 functions so far.
        if self.d3d9() && self.chance(25) {
            let texture = Texture {
                name: String::new(),
                dim: Dim::D2,
                size: [8, 4, 1],
                mips: self.below(3) as u32 + 1,
                format: Format::Rgba32f,
                content: self.pick(&[Content::Gradient, Content::Checker]),
                output: false,
            };
            self.var(Type::Sampler, Kind::Texture(texture));
        }
    }

    // Places and paths.

    fn writable(&self, id: Id) -> bool {
        matches!(
            self.program.vars[id].kind,
            Kind::Static(_) | Kind::Param(..) | Kind::Local | Kind::This
        )
    }

    /// True when a part of `ty` has the type `want`.
    fn contains(&self, ty: &Type, want: &Type, write: bool) -> bool {
        if ty == want {
            return true;
        }
        let write = write || once(ty);
        match ty {
            Type::Struct(s) => {
                let mut fields = self.program.structs[*s].iter();
                fields.any(|t| self.contains(t, want, write))
            }
            Type::Array(ty, _) => self.contains(ty, want, write),
            Type::Num(base, shape) => match want {
                Type::Num(other, Shape::Scalar) => base == other && *shape != Shape::Scalar,
                Type::Num(other, Shape::Vector(n)) => {
                    base == other && (!write || shape.size() >= *n)
                }
                _ => false,
            },
            Type::Sampler => false,
        }
    }

    /// A part of a variable in the scope with the type `want`.
    fn path(&mut self, want: &Type, write: bool) -> Option<Expr> {
        let fits = |id: &Id| {
            let var = &self.program.vars[*id];
            let whole = match var.kind {
                Kind::This => var.ty != *want,
                // `1u.xxx` is not one number.
                Kind::Macro(_) => var.ty == *want,
                _ => true,
            };
            whole && (!write || self.writable(*id)) && self.contains(&var.ty, want, write)
        };
        let ids: Vec<Id> = self.scope.iter().copied().filter(fits).collect();
        if ids.is_empty() {
            return None;
        }
        // Newer variables hold more interesting values.
        let i = self.below(ids.len()).max(self.below(ids.len()));
        let var = self.name(ids[i]);
        Some(self.descend(var, want, write))
    }

    fn descend(&mut self, e: Expr, want: &Type, write: bool) -> Expr {
        let ty = e.ty.clone();
        if ty == *want && (ty.num().is_none_or(|n| n.1 == Shape::Scalar) || self.chance(80)) {
            return e;
        }
        // FXC writes to a computed component only when it can unroll the loop around it,
        // and does not index the result of an assignment.
        let fixed = write && self.program.target != Target::Hlsl2021;
        let indexable = !matches!(e.op, Op::Assign(_) | Op::Step { .. });
        match &ty {
            Type::Struct(s) => {
                let fields = self.program.structs[*s].clone();
                let fits: Vec<usize> = (0..fields.len())
                    .filter(|&i| self.contains(&fields[i], want, write))
                    .collect();
                let i = self.pick(&fits);
                let field = self.make(&fields[i], Op::Field(i), vec![e]);
                self.descend(field, want, write)
            }
            Type::Array(element, n) => {
                // Shader model 3 has no registers with a computed number to write to.
                let index = self.index(*n, write && self.d3d9());
                let element = self.make(element, Op::Index, vec![e, index]);
                self.descend(element, want, write)
            }
            Type::Num(base, Shape::Matrix(rows, columns)) => {
                let (rows, columns) = (*rows, *columns);
                let n = want.num().map_or(1, |n| n.1.size());
                if matches!(want, Type::Num(_, Shape::Matrix(..))) {
                    return e;
                }
                if columns > 1 && (n == columns || n == 1) && indexable && self.chance(50) {
                    // DXC rejects its own code for a computed row of a tall uniform.
                    let index = self.index(rows, fixed || rows > columns && !self.d3d9());
                    let row = Type::vector(*base, columns);
                    let row = self.make(&row, Op::Index, vec![e, index]);
                    return if n == 1 {
                        self.descend(row, want, write)
                    } else {
                        row
                    };
                }
                let cells: Vec<usize> = (0..rows * columns)
                    .map(|i| i / columns * 4 + i % columns)
                    .collect();
                let parts = self.parts(&cells, n, write || once(&ty));
                self.make(want, Op::Swizzle(parts), vec![e])
            }
            Type::Num(_, shape) => {
                let n = want.num().map_or(1, |n| n.1.size());
                if n == 1 && shape.size() > 1 && indexable && self.chance(20) {
                    let index = self.index(shape.size(), fixed);
                    return self.make(want, Op::Index, vec![e, index]);
                }
                let all: Vec<usize> = (0..shape.size()).collect();
                // DXC loses this write.
                if n == 1 && all.len() > 1 && write && self.d3d9() && !skips(SWIZZLE_INDEX) {
                    let parts = self.parts(&all, 2, true);
                    let pair = Type::vector(want.base(), 2);
                    let pair = self.make(&pair, Op::Swizzle(parts), vec![e]);
                    let index = self.index(2, true);
                    return self.make(want, Op::Index, vec![pair, index]);
                }
                let parts = self.parts(&all, n, write);
                self.make(want, Op::Swizzle(parts), vec![e])
            }
            Type::Sampler => e,
        }
    }

    /// `n` of the components, each once when they are written.
    fn parts(&mut self, all: &[usize], n: usize, once: bool) -> Vec<usize> {
        let mut left = all.to_vec();
        (0..n)
            .map(|_| {
                let i = self.below(left.len());
                if once { left.remove(i) } else { left[i] }
            })
            .collect()
    }

    /// An index below `n`.
    fn index(&mut self, n: usize, constant: bool) -> Expr {
        let last = (n - 1) as f64;
        let fits = |id: &Id| {
            matches!(self.program.vars[*id].kind, Kind::Counter) && self.count(*id) as usize <= n
        };
        let counters: Vec<Id> = self.scope.iter().copied().filter(fits).collect();
        if !constant && !counters.is_empty() && self.chance(60) {
            let id = self.pick(&counters);
            return self.name(id);
        }
        // A computed index reads an array too, so without an end there is always another one.
        if constant || self.in_index || self.chance(50) {
            let at = self.below(n) as f64;
            return self.make(&Type::INT, Op::Literal(vec![at]), Vec::new());
        }
        let int = |v: f64| Expr::literal(&Type::INT, vec![v]);
        self.in_index = true;
        let value = self.quiet(&Type::INT);
        self.in_index = false;
        if n.is_power_of_two() && !self.d3d9() {
            let args = vec![value, int(last)];
            return self.make(&Type::INT, Op::Binary(Binary::BitAnd), args);
        }
        let args = vec![value, int(0.0), int(last)];
        self.make(&Type::INT, Op::Intrinsic("clamp"), args)
    }

    fn count(&self, counter: Id) -> u32 {
        self.counts
            .iter()
            .find(|(id, _)| *id == counter)
            .map_or(u32::MAX, |c| c.1)
    }

    // Expressions.

    /// A small expression without side effects.
    fn quiet(&mut self, ty: &Type) -> Expr {
        let pure = std::mem::replace(&mut self.pure, true);
        let e = self.expr(ty, 1);
        self.pure = pure;
        e
    }

    fn expr(&mut self, ty: &Type, depth: u32) -> Expr {
        let Some((base, shape)) = ty.num() else {
            return self.whole(ty);
        };
        self.budget = self.budget.saturating_sub(1);
        if depth == 0 || self.budget == 0 || self.chance(15) {
            return self.leaf(ty);
        }
        let depth = depth - 1;
        for _ in 0..4 {
            let found = match self.below(24) {
                0 | 1 if !self.pure => self.call(ty, depth),
                2 | 3 if !self.pure => self.assignment(ty, depth),
                4 | 5 => Some(self.select(ty, depth)),
                6 if shape.size() <= 4 && !matches!(shape, Shape::Matrix(..)) => {
                    let wide = Type::vector(base, self.below(3) + 2);
                    let object = self.expr(&wide, depth);
                    Some(self.descend(object, ty, false))
                }
                7..=9 if shape != Shape::Scalar => Some(self.construct(ty, depth)),
                10 | 11 => {
                    let from = ty.with_base(self.base());
                    let from = self.expr(&from, depth);
                    Some(self.convert(from, ty, true))
                }
                12 if !self.pure => {
                    let first = self.numeric();
                    self.assignment(&first, depth).map(|first| {
                        let second = self.expr(ty, depth);
                        self.make(ty, Op::Comma, vec![first, second])
                    })
                }
                _ => Some(self.operation(ty, depth)),
            };
            if let Some(e) = found {
                return e;
            }
        }
        self.leaf(ty)
    }

    /// A struct or an array.
    fn whole(&mut self, ty: &Type) -> Expr {
        if !self.pure
            && self.chance(30)
            && let Some(call) = self.call(ty, 1)
        {
            return call;
        }
        match self.path(ty, false) {
            Some(e) if self.chance(90) => e,
            _ if !skips("cast of 0 to a struct") && self.chance(50) => self.literal(ty),
            _ => {
                let value = self.literal(ty);
                let id = self.var(ty.clone(), Kind::Constant(value));
                self.name(id)
            }
        }
    }

    fn leaf(&mut self, ty: &Type) -> Expr {
        let other = ty.with_base(self.base());
        if self.chance(75)
            && let Some(e) = self.path(ty, false)
        {
            return e;
        }
        if self.chance(50)
            && let Some(e) = self.path(&other, false)
        {
            return self.convert(e, ty, true);
        }
        self.literal(ty)
    }

    fn convert(&mut self, e: Expr, ty: &Type, explicit: bool) -> Expr {
        if e.ty == *ty {
            return e;
        }
        self.make(ty, Op::Convert { explicit }, vec![e])
    }

    /// A value for a place where HLSL converts to `ty`.
    fn implicit(&mut self, ty: &Type, depth: u32) -> Expr {
        let Some((_, shape)) = ty.num() else {
            return self.whole(ty);
        };
        let from = match self.below(20) {
            0 | 1 => ty.with_base(self.base()),
            2 if shape != Shape::Scalar => match skips(SINGLE) || self.chance(80) {
                true => Type::Num(ty.base(), Shape::Scalar),
                false => Type::Num(ty.base(), Shape::Matrix(1, 1)),
            },
            3 => match shape {
                Shape::Scalar => Type::vector(ty.base(), self.below(3) + 2),
                Shape::Vector(n) if n < 4 => Type::vector(ty.base(), n + 1),
                Shape::Vector(4) if !skips(SQUARE) => Type::Num(ty.base(), Shape::Matrix(2, 2)),
                Shape::Matrix(2, 2) if !skips(SQUARE) => Type::vector(ty.base(), 4),
                _ => ty.clone(),
            },
            _ => ty.clone(),
        };
        let e = self.expr(&from, depth);
        self.convert(e, ty, false)
    }

    /// A scalar that HLSL converts to bool.
    fn condition(&mut self, depth: u32) -> Expr {
        let base = if self.chance(20) {
            self.base()
        } else {
            Base::Bool
        };
        let e = self.expr(&Type::Num(base, Shape::Scalar), depth);
        self.convert(e, &Type::BOOL, false)
    }

    /// A call of a finished function with this result.
    fn call(&mut self, ty: &Type, depth: u32) -> Option<Expr> {
        let fits = |i: &usize| {
            let function = &self.program.functions[*i];
            function.result.as_ref() == Some(ty)
        };
        let functions = 0..self.program.functions.len();
        let functions: Vec<usize> = functions.filter(fits).collect();
        if functions.is_empty() {
            return None;
        }
        let f = self.pick(&functions);
        self.invoke(f, depth)
    }

    fn invoke(&mut self, f: usize, depth: u32) -> Option<Expr> {
        let function = self.program.functions[f].clone();
        let name = |f: &&Function| f.name == function.name;
        let overloads = self.program.functions.iter().filter(name).count();
        if self.nesting + self.nestings[f] > MAX_NESTING || self.owner.is_some() {
            return None;
        }
        self.deepest = self.deepest.max(self.nesting + self.nestings[f]);
        let mut args = Vec::new();
        for &param in &function.params {
            let var = self.program.vars[param].clone();
            args.push(match var.kind {
                Kind::Param(Mode::In, Some(_)) if self.chance(50) => break,
                Kind::Param(Mode::In, _) => self.implicit(&var.ty, depth),
                _ => self
                    .path(&var.ty, true)
                    .filter(|e| overloads == 1 || !(matrix_swizzle(e) && skips(OVERLOAD_WRITE)))?,
            });
        }
        let ty = function.result.unwrap_or(Type::Sampler);
        Some(self.make(&ty, Op::Call(f), args))
    }

    /// A write to a place of this type.
    fn assignment(&mut self, ty: &Type, depth: u32) -> Option<Expr> {
        let place = self.path(ty, true)?;
        let base = ty.base();
        if base == Base::Bool || ty.num().is_none() || self.chance(50) {
            let value = self.implicit(ty, depth);
            return Some(self.make(ty, Op::Assign(None), vec![place, value]));
        }
        let matrix = matches!(ty, Type::Num(_, Shape::Matrix(..)));
        if self.chance(30) && !matrix {
            let add = self.chance(60);
            let prefix = self.chance(50);
            return Some(self.make(ty, Op::Step { add, prefix }, vec![place]));
        }
        let op = self.arithmetic(base);
        let from = match self.below(10) {
            0 | 1 => Type::Num(base, Shape::Scalar),
            2 if base != Base::Float && op.is_arithmetic() => ty.with_base(Base::Float),
            3 => ty.with_base(Base::Int),
            _ => ty.clone(),
        };
        let value = self.right_side(op, &from, depth);
        Some(self.make(ty, Op::Assign(Some(op)), vec![place, value]))
    }

    fn arithmetic(&mut self, base: Base) -> Binary {
        use Binary as B;
        let float = [B::Add, B::Add, B::Sub, B::Mul, B::Mul, B::Div, B::Mod];
        let int = [B::BitAnd, B::BitOr, B::BitXor, B::Shl, B::Shr];
        if base == Base::Float || self.d3d9() || self.chance(50) {
            self.pick(&float)
        } else {
            self.pick(&int)
        }
    }

    /// The right operand: one that has a chance to be valid.
    fn right_side(&mut self, op: Binary, ty: &Type, depth: u32) -> Expr {
        let size = self.program.size(ty);
        let powers = match op {
            Binary::Div | Binary::Mod => &[1.0, 2.0, 4.0, 8.0, 0.5, 0.25][..],
            Binary::Shl | Binary::Shr => &[0.0, 1.0, 2.0, 3.0, 7.0, 16.0, 31.0, 33.0][..],
            _ => return self.expr(ty, depth),
        };
        let float = ty.base() == Base::Float;
        if self.chance(if float && !self.approximate { 5 } else { 10 }) {
            let value = self.expr(ty, depth);
            if float || !matches!(op, Binary::Div | Binary::Mod) {
                return value;
            }
            if let Some(input) = self.outside(ty) {
                return self.make(ty, Op::Binary(Binary::Add), vec![value, input]);
            }
        }
        let powers = match op {
            Binary::Div | Binary::Mod if !float => &powers[..4],
            _ => powers,
        };
        let values = (0..size).map(|_| self.pick(powers)).collect();
        self.make(ty, Op::Literal(values), Vec::new())
    }

    fn select(&mut self, ty: &Type, depth: u32) -> Expr {
        let (base, shape) = ty.num().expect("a select has numbers");
        // DXC makes a vector of `c ? a : b` when `a` and `b` have one row.
        if matches!(shape, Shape::Matrix(1, _)) && !self.d3d9() {
            return self.operation(ty, depth);
        }
        let short = self.program.target == Target::Hlsl2021;
        let vector = matches!(shape, Shape::Vector(_))
            && self.chance(30)
            && !(short && skips("select, and, or"));
        let condition = match vector {
            true => self.expr(&Type::Num(Base::Bool, shape), depth),
            false => self.condition(depth),
        };
        let (a, b) = if base == Base::Bool || vector {
            (self.expr(ty, depth), self.expr(ty, depth))
        } else {
            self.operands(ty, depth)
        };
        let op = if vector && short {
            Op::Intrinsic("select")
        } else {
            Op::Select
        };
        self.make(ty, op, vec![condition, a, b])
    }

    /// Two operands, one of them perhaps with another type.
    fn operands(&mut self, ty: &Type, depth: u32) -> (Expr, Expr) {
        let (a, b) = (self.expr(ty, depth), self.implicit(ty, depth));
        if self.chance(50) { (a, b) } else { (b, a) }
    }

    fn construct(&mut self, ty: &Type, depth: u32) -> Expr {
        let (base, shape) = ty.num().expect("a constructor has numbers");
        let mut left = shape.size();
        let mut args = Vec::new();
        while left > 0 {
            let n = self.below(left.min(4)) + 1;
            // A constructor converts each argument.
            let part = Type::vector(base, n);
            let from = if self.chance(25) { self.base() } else { base };
            let arg = self.expr(&part.with_base(from), depth);
            args.push(self.convert(arg, &part, false));
            left -= n;
        }
        self.make(ty, Op::Construct, args)
    }

    /// An intrinsic whose arguments all have the type of the result.
    fn same(&mut self, name: &'static str, n: usize, ty: &Type, depth: u32) -> Expr {
        let args = (0..n).map(|_| self.expr(ty, depth)).collect();
        self.make(ty, Op::Intrinsic(name), args)
    }

    fn operation(&mut self, ty: &Type, depth: u32) -> Expr {
        match ty.base() {
            Base::Bool => self.logic(ty, depth),
            Base::Float => self.float_operation(ty, depth),
            _ => self.int_operation(ty, depth),
        }
    }

    fn binary(&mut self, ty: &Type, depth: u32) -> Expr {
        let op = self.arithmetic(ty.base());
        let (a, b) = match op {
            Binary::Div | Binary::Mod | Binary::Shl | Binary::Shr => {
                (self.expr(ty, depth), self.right_side(op, ty, depth))
            }
            _ => self.operands(ty, depth),
        };
        self.make(ty, Op::Binary(op), vec![a, b])
    }

    fn int_operation(&mut self, ty: &Type, depth: u32) -> Expr {
        let unsigned = ty.base() == Base::Uint;
        match self.below(16) {
            0 if !unsigned => {
                let arg = self.expr(ty, depth);
                self.make(ty, Op::Neg, vec![arg])
            }
            1 if !self.d3d9() => {
                let arg = self.expr(ty, depth);
                self.make(ty, Op::BitNot, vec![arg])
            }
            2 if !unsigned => self.same("abs", 1, ty, depth),
            2 | 3 => {
                let name = self.pick(&["min", "max"]);
                self.same(name, 2, ty, depth)
            }
            4 => self.clamp(ty, depth),
            5 if !unsigned => {
                let arg = ty.with_base(self.pick(&[Base::Int, Base::Float]));
                let arg = self.expr(&arg, depth);
                self.make(ty, Op::Intrinsic("sign"), vec![arg])
            }
            6 if !self.d3d9() => self.same("mad", 3, ty, depth),
            7 if unsigned
                && !self.d3d9()
                && !skips("countbits, reversebits, firstbitlow, firstbithigh") =>
            {
                let names = ["countbits", "reversebits", "firstbitlow", "firstbithigh"];
                let name = self.pick(&names);
                let signed = name == "firstbithigh" && self.chance(50);
                let from = ty.with_base(if signed { Base::Int } else { Base::Uint });
                let arg = self.expr(&from, depth);
                self.make(ty, Op::Intrinsic(name), vec![arg])
            }
            8 if !self.d3d9() && !skips("asfloat, asint, asuint") => {
                let name = if unsigned { "asuint" } else { "asint" };
                let from = self.pick(&[Base::Float, Base::Int, Base::Uint]);
                let arg = self.expr(&ty.with_base(from), depth);
                self.make(ty, Op::Intrinsic(name), vec![arg])
            }
            9 => match ty.num() {
                Some((base, Shape::Scalar)) => self.dot(base, depth),
                _ => self.binary(ty, depth),
            },
            _ => self.binary(ty, depth),
        }
    }

    fn dot(&mut self, base: Base, depth: u32) -> Expr {
        let vector = Type::vector(base, self.below(3) + 2);
        let args = vec![self.expr(&vector, depth), self.expr(&vector, depth)];
        self.make(&Type::vector(base, 1), Op::Intrinsic("dot"), args)
    }

    /// `clamp` with bounds in the right order.
    fn clamp(&mut self, ty: &Type, depth: u32) -> Expr {
        let size = self.program.size(ty);
        let low = if ty.base() == Base::Uint { 0.0 } else { -4.0 };
        let (low, high) = (low + self.below(4) as f64, self.below(20) as f64);
        let value = self.expr(ty, depth);
        let low = self.make(ty, Op::Literal(vec![low.min(high); size]), Vec::new());
        let high = self.make(ty, Op::Literal(vec![high.max(4.0); size]), Vec::new());
        self.make(ty, Op::Intrinsic("clamp"), vec![value, low, high])
    }

    fn logic(&mut self, ty: &Type, depth: u32) -> Expr {
        let (_, shape) = ty.num().expect("a condition has numbers");
        let scalar = shape == Shape::Scalar;
        match self.below(12) {
            0 | 1 => {
                let arg = self.expr(ty, depth);
                self.make(ty, Op::Not, vec![arg])
            }
            2..=4
                if scalar
                    || self.program.target != Target::Hlsl2021
                    || !skips("select, and, or") =>
            {
                let and = self.chance(50);
                let args = match scalar {
                    true => vec![self.condition(depth), self.condition(depth)],
                    false => vec![self.expr(ty, depth), self.expr(ty, depth)],
                };
                let op = match (self.program.target, and) {
                    (Target::Hlsl2021, true) if !scalar => Op::Intrinsic("and"),
                    (Target::Hlsl2021, false) if !scalar => Op::Intrinsic("or"),
                    (_, true) => Op::Binary(Binary::And),
                    (_, false) => Op::Binary(Binary::Or),
                };
                self.make(ty, op, args)
            }
            5 | 6 if scalar => {
                let base = self.base();
                let arg = Type::vector(base, self.below(3) + 2);
                let arg = self.expr(&arg, depth);
                let name = self.pick(&["any", "all"]);
                self.make(ty, Op::Intrinsic(name), vec![arg])
            }
            7 if !matches!(shape, Shape::Matrix(..)) || !skips("isnan and modf of a matrix") => {
                let name = self.pick(&["isnan", "isinf", "isfinite"]);
                let arg = self.expr(&ty.with_base(Base::Float), depth);
                self.make(ty, Op::Intrinsic(name), vec![arg])
            }
            _ => {
                let bases = [Base::Float, Base::Float, Base::Int, Base::Uint];
                let base = self.pick(&bases[..if self.d3d9() { 3 } else { 4 }]);
                let (a, b) = self.operands(&ty.with_base(base), depth);
                let op = self.pick(&[
                    Binary::Less,
                    Binary::LessEqual,
                    Binary::Greater,
                    Binary::GreaterEqual,
                    Binary::Equal,
                    Binary::NotEqual,
                ]);
                self.make(ty, Op::Binary(op), vec![a, b])
            }
        }
    }

    fn float_operation(&mut self, ty: &Type, depth: u32) -> Expr {
        let (_, shape) = ty.num().expect("arithmetic has numbers");
        if self.approximate && self.chance(35) {
            return self.approximation(ty, depth);
        }
        match self.below(26) {
            0 => {
                let arg = self.expr(ty, depth);
                self.make(ty, Op::Neg, vec![arg])
            }
            1..=5 => {
                let names = ["abs", "floor", "ceil", "trunc", "round", "frac", "saturate"];
                let name = self.pick(&names);
                self.same(name, 1, ty, depth)
            }
            6 | 7 => {
                let name = self.pick(&["min", "max", "step"]);
                self.same(name, 2, ty, depth)
            }
            8 => self.clamp(ty, depth),
            9 => {
                let name = self.pick(&["lerp", "mad"]);
                self.same(name, 3, ty, depth)
            }
            10 => {
                let args = vec![
                    self.expr(ty, depth),
                    self.right_side(Binary::Mod, ty, depth),
                ];
                self.make(ty, Op::Intrinsic("fmod"), args)
            }
            // DXC crashes when the program indexes a vector that modf wrote as a whole, and
            // frexp keeps the sign in shader model 3 only.
            11 if !self.pure
                && (self.d3d9() || shape == Shape::Scalar)
                && (!matches!(shape, Shape::Matrix(..))
                    || !skips("isnan and modf of a matrix")) =>
            {
                let names = ["modf", "frexp"];
                let name = self.pick(&names[..if self.d3d9() { 1 } else { 2 }]);
                match self.path(ty, true) {
                    Some(place) => {
                        let args = vec![self.expr(ty, depth), place];
                        self.make(ty, Op::Intrinsic(name), args)
                    }
                    None => self.binary(ty, depth),
                }
            }
            12..=14 => self.linear_algebra(ty, shape, depth),
            15 if !self.d3d9() && !skips("asfloat, asint, asuint") => {
                let from = ty.with_base(self.pick(&[Base::Int, Base::Uint]));
                let bits = ty.with_base(Base::Float);
                let bits = self.expr(&bits, depth);
                let name = if from.base() == Base::Int {
                    "asint"
                } else {
                    "asuint"
                };
                let bits = self.make(&from, Op::Intrinsic(name), vec![bits]);
                self.make(ty, Op::Intrinsic("asfloat"), vec![bits])
            }
            16 | 17 => self.texel(ty).unwrap_or_else(|| self.binary(ty, depth)),
            _ => self.binary(ty, depth),
        }
    }

    fn linear_algebra(&mut self, ty: &Type, shape: Shape, depth: u32) -> Expr {
        let float = Base::Float;
        let matrix = |rows, columns| Type::Num(float, Shape::Matrix(rows, columns));
        let inner = self.below(3) + 2;
        let (name, args) = match shape {
            Shape::Scalar => match self.below(4) {
                0 => ("determinant", vec![matrix(inner, inner)]),
                1 if !skips(SCALAR_REFLECT) => match self.chance(50) {
                    true => ("reflect", vec![ty.clone(); 2]),
                    false => ("faceforward", vec![ty.clone(); 3]),
                },
                _ => return self.dot(float, depth),
            },
            Shape::Vector(3) if self.chance(30) => ("cross", vec![ty.clone(), ty.clone()]),
            Shape::Vector(n) => match self.below(6) {
                0 => ("reflect", vec![ty.clone(); 2]),
                1 => ("faceforward", vec![ty.clone(); 3]),
                2 | 3 => ("mul", vec![Type::vector(float, inner), matrix(inner, n)]),
                _ => ("mul", vec![matrix(n, inner), Type::vector(float, inner)]),
            },
            Shape::Matrix(rows, columns) => match self.below(3) {
                0 => ("transpose", vec![matrix(columns, rows)]),
                _ => ("mul", vec![matrix(rows, inner), matrix(inner, columns)]),
            },
        };
        let args = args.iter().map(|ty| self.expr(ty, depth)).collect();
        self.make(ty, Op::Intrinsic(name), args)
    }

    /// A read from the center of a texel.
    fn texel(&mut self, ty: &Type) -> Option<Expr> {
        if self.owner.is_some() {
            return None;
        }
        let is_texture = |id: &Id| matches!(self.program.vars[*id].kind, Kind::Texture(_));
        let id = (0..self.program.vars.len()).find(is_texture)?;
        let float = Type::FLOAT;
        let mut coordinate = |side: f64| {
            let cell = self.quiet(&Type::INT);
            let cell = self.convert(cell, &Type::FLOAT, false);
            let half = Expr::literal(&float, vec![0.5]);
            let center = self.make(&float, Op::Binary(Binary::Add), vec![cell, half]);
            let side = Expr::literal(&float, vec![side]);
            self.make(&float, Op::Binary(Binary::Div), vec![center, side])
        };
        let mut args = vec![coordinate(8.0), coordinate(4.0)];
        // A texture without mips needs no derivatives to find the level.
        let one = matches!(&self.program.vars[id].kind, Kind::Texture(t) if t.mips == 1);
        let name = if one && self.chance(70) {
            "tex2D"
        } else {
            let level = self.below(3) as f64;
            args.extend([0.0, level].map(|v| Expr::literal(&float, vec![v])));
            "tex2Dlod"
        };
        let at = Type::vector(Base::Float, args.len());
        let at = self.make(&at, Op::Construct, args);
        let texture = self.name(id);
        let color = Type::vector(Base::Float, 4);
        let color = self.make(&color, Op::Intrinsic(name), vec![texture, at]);
        let n = ty.num()?.1.size();
        (n <= 4 && !matches!(ty, Type::Num(_, Shape::Matrix(..))))
            .then(|| self.descend(color, ty, false))
    }

    /// A function whose result a GPU approximates.
    fn approximation(&mut self, ty: &Type, depth: u32) -> Expr {
        let shape = ty.num().map_or(Shape::Scalar, |n| n.1);
        let names = [
            "sqrt", "rsqrt", "exp", "exp2", "log", "log2", "sin", "cos", "tan", "asin", "acos",
            "atan", "tanh", "sinh", "cosh", "log10", "degrees", "radians",
        ];
        match self.below(10) {
            0 | 1 => {
                let (a, b) = (self.expr(ty, depth), self.expr(ty, depth));
                self.make(ty, Op::Binary(Binary::Div), vec![a, b])
            }
            2 => {
                let base = self.same("abs", 1, ty, depth);
                let power = self.expr(ty, depth);
                self.make(ty, Op::Intrinsic("pow"), vec![base, power])
            }
            3 => {
                let name = self.pick(&["atan2", "ldexp"]);
                self.same(name, 2, ty, depth)
            }
            4 => self.same("smoothstep", 3, ty, depth),
            5 if matches!(shape, Shape::Vector(_)) => self.same("normalize", 1, ty, depth),
            5 | 6 if shape == Shape::Scalar => {
                let vector = Type::vector(Base::Float, self.below(3) + 2);
                let name = self.pick(&["length", "distance"]);
                let n = if name == "length" { 1 } else { 2 };
                let args = (0..n).map(|_| self.expr(&vector, depth)).collect();
                self.make(ty, Op::Intrinsic(name), args)
            }
            _ => {
                let name = self.pick(&names);
                self.same(name, 1, ty, depth)
            }
        }
    }

    // Statements.

    fn block(&mut self, count: usize, depth: usize) -> Vec<Stmt> {
        let scope = self.scope.len();
        let mut block = Vec::new();
        for _ in 0..count {
            self.statement(&mut block, depth);
            if block.last().is_some_and(Stmt::jumps) {
                break;
            }
        }
        self.scope.truncate(scope);
        block
    }

    fn statement(&mut self, out: &mut Vec<Stmt>, depth: usize) {
        if self.budget == 0 {
            return;
        }
        match self.below(if depth == 0 { 12 } else { 20 }) {
            0..=3 => self.declare(out),
            4..=8 => {
                let ty = match self.below(8) {
                    0 => self.any_type(),
                    _ => self.numeric(),
                };
                out.extend(self.assignment(&ty, 3).map(Stmt::Expr));
            }
            9 if self.approximate && self.chance(50) => out.extend(self.sincos()),
            9 | 10 => {
                let functions = self.program.functions.len();
                if functions > 0 {
                    let f = self.below(functions);
                    out.extend(self.invoke(f, 2).map(Stmt::Expr));
                }
            }
            11 | 12 => out.extend(self.jump()),
            13..=15 => {
                let condition = self.condition(2);
                let count = self.below(3) + 1;
                let yes = self.block(count, depth - 1);
                let no = match self.chance(50) {
                    true => self.block(2, depth - 1),
                    false => Vec::new(),
                };
                out.push(Stmt::If(condition, yes, no));
            }
            16 => {
                let value = match self.d3d9() {
                    true => self.selector(),
                    false => Some(self.expr(&Type::INT, 2)),
                };
                let choices = self.choices(depth);
                out.extend(value.map(|value| Stmt::Switch(value, choices)));
            }
            _ if self.nesting < MAX_NESTING => out.push(self.repeat(depth)),
            _ => self.declare(out),
        }
    }

    fn sincos(&mut self) -> Option<Stmt> {
        let ty = self.numeric().with_base(Base::Float);
        // DXC crashes for a matrix.
        if matches!(ty, Type::Num(_, Shape::Matrix(..))) && (skips(SINCOS_MATRIX) || !self.d3d9()) {
            return None;
        }
        let (sin, cos) = (self.path(&ty, true)?, self.path(&ty, true)?);
        let args = vec![self.expr(&ty, 2), sin, cos];
        let call = self.make(&Type::Sampler, Op::Intrinsic("sincos"), args);
        Some(Stmt::Expr(call))
    }

    /// A value from outside the program, which no compiler knows.
    fn outside(&mut self, ty: &Type) -> Option<Expr> {
        let outside = |id: &Id| {
            matches!(
                self.program.vars[*id].kind,
                Kind::Uniform(_) | Kind::Coordinate
            )
        };
        let inputs = self.scope.iter().copied().filter(outside).collect();
        let scope = std::mem::replace(&mut self.scope, inputs);
        let value = self
            .path(ty, false)
            .or(self.path(&ty.with_base(Base::Float), false));
        self.scope = scope;
        Some(self.convert(value?, ty, true))
    }

    /// A value for the `switch` of shader model 3; see `Rule::ConstantSwitch`.
    fn selector(&mut self) -> Option<Expr> {
        let value = self.outside(&Type::INT)?;
        let bounds = [0.0, 4.0].map(|v| Expr::literal(&Type::INT, vec![v]));
        let args = [vec![value], bounds.to_vec()].concat();
        Some(self.make(&Type::INT, Op::Intrinsic("clamp"), args))
    }

    fn declare(&mut self, out: &mut Vec<Stmt>) {
        let ty = self.any_type();
        let value = match &ty {
            Type::Num(..) => Some(self.implicit(&ty, 3)),
            _ if self.chance(40) => Some(self.whole(&ty)),
            _ if self.chance(50) => {
                let parts = match &ty {
                    Type::Struct(s) => self.program.structs[*s].clone(),
                    Type::Array(element, n) => vec![(**element).clone(); *n],
                    _ => Vec::new(),
                };
                // A list has numbers only; a nested struct or array is a variable.
                let args = parts.iter().map(|ty| self.expr(ty, 1)).collect();
                Some(self.make(&ty, Op::Construct, args))
            }
            _ => None,
        };
        let empty = value.is_none();
        let id = self.var(ty, Kind::Local);
        out.push(Stmt::Declare(id, value));
        if empty {
            let var = self.name(id);
            self.fill(var, out);
        }
        self.scope.push(id);
    }

    /// Writes every part of a variable.
    fn fill(&mut self, place: Expr, out: &mut Vec<Stmt>) {
        let parts: Vec<(Type, Op, Option<usize>)> = match &place.ty {
            Type::Struct(s) => {
                let fields = self.program.structs[*s].iter().cloned().enumerate();
                fields.map(|(i, ty)| (ty, Op::Field(i), None)).collect()
            }
            Type::Array(ty, n) => (0..*n)
                .map(|i| ((**ty).clone(), Op::Index, Some(i)))
                .collect(),
            _ => {
                let value = self.implicit(&place.ty.clone(), 1);
                let ty = place.ty.clone();
                let write = self.make(&ty, Op::Assign(None), vec![place, value]);
                out.push(Stmt::Expr(write));
                return;
            }
        };
        for (ty, op, index) in parts {
            let mut args = vec![place.clone()];
            args.extend(index.map(|i| Expr::literal(&Type::INT, vec![i as f64])));
            let part = self.make(&ty, op, args);
            self.fill(part, out);
        }
    }

    /// A condition with a jump behind it.
    fn jump(&mut self) -> Option<Stmt> {
        let jump = match self.below(6) {
            0 | 1 if self.in_loop => Stmt::Break,
            2 | 3 if self.in_loop && self.can_continue => Stmt::Continue,
            4 if self.in_main && self.program.target != Target::Compute => {
                let ty = Type::vector(Base::Float, self.below(4) + 1);
                if self.chance(30)
                    && let Some(input) = self.path(&ty, false)
                {
                    let value = self.expr(&ty, 2);
                    let value = self.make(&ty, Op::Binary(Binary::Add), vec![value, input]);
                    let clip = self.make(&Type::Sampler, Op::Intrinsic("clip"), vec![value]);
                    return Some(Stmt::Expr(clip));
                }
                Stmt::Discard
            }
            _ if self.can_return && (self.nesting > 0 || self.chance(50)) => {
                let value = self.result.clone().map(|ty| self.expr(&ty, 1));
                Stmt::Return(value)
            }
            _ => return None,
        };
        let condition = self.expr(&Type::BOOL, 2);
        Some(Stmt::If(condition, vec![jump], Vec::new()))
    }

    fn choices(&mut self, depth: usize) -> Vec<Choice> {
        let least = if self.d3d9() { 0 } else { -1 };
        let mut labels: Vec<Option<i32>> = (least..5).map(Some).collect();
        labels.push(None);
        let mut choices = Vec::new();
        for _ in 0..self.below(2) + 2 {
            let n = if self.chance(25) { 2 } else { 1 };
            let labels = (0..n)
                .map(|_| {
                    let i = self.below(labels.len());
                    labels.remove(i)
                })
                .collect();
            let count = self.below(2) + 1;
            let fxc = self.program.target != Target::Hlsl2021;
            let before = (self.can_continue, self.can_return);
            self.can_continue &= !fxc;
            self.can_return &= !self.d3d9();
            let body = self.block(count, depth - 1);
            (self.can_continue, self.can_return) = before;
            choices.push(Choice { labels, body });
        }
        choices
    }

    /// A loop with a constant number of trips. The scope has its counter, but only for
    /// reading.
    fn repeat(&mut self, depth: usize) -> Stmt {
        let most = if self.nesting == 0 { MAX_TRIPS } else { 4 };
        let count = match self.below(4) {
            0 => self.below(most as usize) as u32 + 1,
            _ => self.below(4) as u32 + 1,
        };
        // FXC for shader model 3 needs a loop that it can unroll or that has no side effects.
        let also = self.chance(20).then(|| match self.d3d9() {
            true => self.quiet(&Type::BOOL),
            false => self.condition(1),
        });
        let counter = self.var(Type::INT, Kind::Counter);
        self.counts.push((counter, count));
        self.scope.push(counter);
        self.nesting += 1;
        self.deepest = self.deepest.max(self.nesting);
        let in_loop = std::mem::replace(&mut self.in_loop, true);
        let before = (self.can_continue, self.can_return);
        self.can_continue = true;
        self.can_return &= !self.d3d9();
        let statements = self.below(3) + 1;
        let body = self.block(statements, depth - 1);
        self.in_loop = in_loop;
        (self.can_continue, self.can_return) = before;
        self.nesting -= 1;
        self.scope.pop();
        let style = match self.below(6) {
            0 if !self.d3d9() => Style::While,
            1 => Style::DoWhile,
            2 => Style::ForDown,
            _ => Style::For,
        };
        Stmt::Loop(Loop {
            style,
            counter,
            count,
            also,
            body,
        })
    }

    // Functions.

    fn function(&mut self) {
        let index = self.program.functions.len();
        let scope = self.scope.clone();
        let mut params = Vec::new();
        if !self.program.structs.is_empty() && self.chance(25) {
            // The text of a struct comes first, so its methods see nothing else.
            let owner = self.below(self.program.structs.len());
            self.owner = Some(owner);
            self.scope.clear();
            params.push(self.var(Type::Struct(owner), Kind::This));
        }
        let overload = self.owner.is_none() && index > 0 && self.chance(25);
        let model = overload.then(|| self.program.functions[index - 1].clone());
        let model = model.filter(|f| f.owner.is_none() && !f.params.is_empty());
        let count = match &model {
            Some(f) => f.params.len(),
            None => self.below(4),
        };
        let mut optional = true;
        // From the last one, because only the last ones can be optional.
        for _ in 0..count {
            let ty = match (self.owner, self.numeric()) {
                (None, _) if self.chance(20) => self.any_type(),
                (_, ty) => ty,
            };
            let mode = match self.below(10) {
                0..6 => Mode::In,
                6..9 => Mode::InOut,
                _ => Mode::Out,
            };
            optional &= mode == Mode::In
                && model.is_none()
                && matches!(ty, Type::Num(..))
                && self.chance(20);
            let default = optional.then(|| self.values(&ty));
            let id = self.var(ty, Kind::Param(mode, default));
            params.insert(usize::from(self.owner.is_some()), id);
        }
        // Two overloads need different types.
        let types = |params: &[Id]| -> Vec<Type> {
            let ty = |id: &Id| self.program.vars[*id].ty.clone();
            params.iter().map(ty).collect()
        };
        let model = model.filter(|f| types(&f.params) != types(&params));
        let has_default = |id: &Id| matches!(self.program.vars[*id].kind, Kind::Param(_, Some(_)));
        let model = model.filter(|f| !f.params.iter().any(has_default));
        let is_in = |id: &Id| matches!(self.program.vars[*id].kind, Kind::Param(Mode::In, _));
        let ins = |f: &Function| f.params.iter().chain(&params).all(is_in);
        let model = model.filter(|f| ins(f) || !skips("overload with an out parameter"));
        let name = model.map_or(index, |f| f.name);
        self.function = name;
        self.result = match self.below(10) {
            0 | 1 => None,
            2 if !self.program.structs.is_empty() && self.owner.is_none() => {
                Some(Type::Struct(self.below(self.program.structs.len())))
            }
            _ => Some(self.numeric()),
        };
        let statics = match self.owner {
            None => self.statics(),
            _ => Vec::new(),
        };
        let is_out = |id: &Id| matches!(self.program.vars[*id].kind, Kind::Param(Mode::Out, _));
        let (outs, ins): (Vec<Id>, Vec<Id>) = params.iter().partition(|id| is_out(id));
        self.scope.extend(ins);
        self.nesting = 0;
        self.deepest = 0;
        let mut body = Vec::new();
        for id in outs {
            let place = self.name(id);
            self.fill(place, &mut body);
            self.scope.push(id);
        }
        let budget = self.budget;
        self.budget = self.budget.min(50);
        let count = self.below(3) + 1;
        let scope_here = self.scope.len();
        for _ in 0..count {
            self.statement(&mut body, 2);
        }
        if let Some(ty) = self.result.clone() {
            let value = self.implicit(&ty, 2);
            body.push(Stmt::Return(Some(value)));
        }
        self.scope.truncate(scope_here);
        self.budget = budget.saturating_sub(50);
        self.scope = scope;
        self.nestings.push(self.deepest);
        self.program.functions.push(Function {
            name,
            owner: self.owner.take(),
            params,
            result: self.result.take(),
            statics,
            body,
        });
    }

    /// The `static` variables of a function, now in the scope.
    fn statics(&mut self) -> Vec<Id> {
        if !self.chance(10) {
            return Vec::new();
        }
        let ty = self.any_type();
        let values = self.values(&ty);
        let id = self.var(ty, Kind::Static(values));
        self.scope.push(id);
        vec![id]
    }

    fn main(&mut self) {
        let vector = Type::vector(Base::Float, 4);
        let mut inputs = vec![self.var(vector.clone(), Kind::Coordinate)];
        if !self.d3d9() {
            inputs.push(self.var(vector.clone(), Kind::Position));
        }
        let mut body = Vec::new();
        // The raw inputs hold fractions that rounding changes; these do not.
        for (input, base) in inputs.iter().zip([Base::Float, Base::Int]) {
            let value = self.name(*input);
            let (ty, op, value) = match base {
                Base::Float => (vector.clone(), Op::Intrinsic("floor"), value),
                _ => {
                    let float = Type::vector(Base::Float, 2);
                    let place = self.make(&float, Op::Swizzle(vec![0, 1]), vec![value]);
                    (Type::vector(base, 2), Op::Convert { explicit: true }, place)
                }
            };
            let value = self.make(&ty, op, vec![value]);
            let id = self.var(ty, Kind::Local);
            body.push(Stmt::Declare(id, Some(value)));
            self.scope.push(id);
        }
        if self.chance(15) {
            self.slope(&inputs, &mut body);
        }
        self.scope.extend(inputs);
        self.nesting = 0;
        self.function = usize::MAX;
        self.in_main = true;
        self.result = Some(vector.clone());
        let statics = self.statics();
        for _ in 0..self.below(6) + 4 {
            self.statement(&mut body, 3);
        }
        let args = (0..4).map(|_| self.observe()).collect();
        let value = self.make(&vector, Op::Construct, args);
        body.push(Stmt::Return(Some(value)));
        self.program.functions.push(Function {
            name: self.program.functions.len(),
            owner: None,
            params: Vec::new(),
            result: Some(vector),
            statics,
            body,
        });
    }

    /// A variable with a derivative of the inputs.
    fn slope(&mut self, inputs: &[Id], out: &mut Vec<Stmt>) {
        if self.program.target == Target::Compute {
            return;
        }
        let scope = std::mem::replace(&mut self.scope, inputs.to_vec());
        let ty = Type::vector(Base::Float, self.below(2) + 1);
        let value = self.quiet(&ty);
        let input = self
            .path(&ty, false)
            .expect("the inputs have four components");
        let value = self.make(&ty, Op::Binary(Binary::Add), vec![value, input]);
        let name = self.pick(&["ddx", "ddy", "fwidth"]);
        let value = self.make(&ty, Op::Intrinsic(name), vec![value]);
        let value = self.make(&ty, Op::Intrinsic("round"), vec![value]);
        self.scope = scope;
        let id = self.var(ty, Kind::Local);
        out.push(Stmt::Declare(id, Some(value)));
        self.scope.push(id);
    }

    /// A float with parts of up to three variables.
    fn observe(&mut self) -> Expr {
        let float = Type::FLOAT;
        let mut sum: Option<Expr> = None;
        for _ in 0..self.below(3) + 1 {
            let base = self.base();
            let Some(mut value) = self.path(&Type::Num(base, Shape::Scalar), false) else {
                continue;
            };
            if matches!(base, Base::Int | Base::Uint) && !self.d3d9() {
                let low = Expr::literal(&value.ty, vec![65_535.0]);
                let ty = value.ty.clone();
                value = self.make(&ty, Op::Binary(Binary::BitAnd), vec![value, low]);
            }
            let value = self.convert(value, &float, true);
            sum = Some(match sum {
                Some(sum) => self.make(&float, Op::Binary(Binary::Add), vec![sum, value]),
                None => value,
            });
        }
        sum.unwrap_or_else(|| self.literal(&float))
    }

    // Repair.

    /// Cuts out what breaks a rule until nothing does. Every cut makes the program
    /// smaller, or puts a `floor` or `clamp` around an expression that only a literal
    /// replaces, so this ends.
    fn repair(mut self) -> Program {
        self.scope.clear();
        loop {
            match check::check(&self.program, self.approximate) {
                Ok(output) => {
                    if skips(NESTED)
                        && let Some(e) = self.nested()
                    {
                        let new = self.literal(&e.ty);
                        self.put(e.id, new);
                        continue;
                    }
                    self.program.tolerance = tolerance(self.program.target, &output);
                    return self.program;
                }
                Err(violation) => self.cut(violation),
            }
        }
    }

    /// The first `?:` of `NESTED`.
    fn nested(&self) -> Option<Expr> {
        let mut found = None;
        self.program.visit(&mut |e| {
            if !matches!(e.op, Op::Select | Op::Intrinsic("select")) || !self.known(&e.args[0]) {
                return;
            }
            if self.nests(e) {
                found.get_or_insert_with(|| e.clone());
            }
        });
        found
    }

    /// True with a vector in a constructor, also in the value of a constant.
    fn nests(&self, e: &Expr) -> bool {
        let scalar = |e: &Expr| matches!(e.ty, Type::Num(_, Shape::Scalar));
        let mut found = false;
        e.visit(&mut |e| {
            found |= match e.op {
                Op::Construct => !e.args.iter().all(scalar),
                Op::Var(id) => {
                    let kind = &self.program.vars[id].kind;
                    matches!(kind, Kind::Constant(value) if self.nests(value))
                }
                _ => false,
            }
        });
        found
    }

    /// True for a value that a compiler can compute.
    fn known(&self, e: &Expr) -> bool {
        match e.op {
            Op::Var(id) => {
                let kind = &self.program.vars[id].kind;
                matches!(kind, Kind::Constant(_) | Kind::Macro(_))
            }
            Op::Call(_) | Op::Assign(_) | Op::Step { .. } => false,
            Op::Comma => self.known(&e.args[1]),
            _ => e.args.iter().all(|e| self.known(e)),
        }
    }

    /// Puts `new` in place of expression `at`.
    fn put(&mut self, at: u32, new: Expr) {
        let mut new = Some(new);
        self.program.visit_mut(&mut |e| {
            if e.id == at
                && let Some(new) = new.take()
            {
                *e = new;
            }
        });
        drop_idle(&mut self.program);
    }

    fn cut(&mut self, Violation { rule, at }: Violation) {
        let mut found = None;
        self.program.visit(&mut |e| {
            if e.id == at {
                found = Some(e.clone());
            }
        });
        let mut long = false;
        self.program.blocks_mut(&mut |block| {
            for stmt in block {
                if let Stmt::Loop(l) = stmt
                    && rule == Rule::Steps
                {
                    long |= l.count > 1;
                    l.count = l.count.div_ceil(2);
                }
            }
        });
        if long {
            return;
        }
        if matches!(rule, Rule::ConstantSwitch | Rule::LegacyFlow) {
            let good = |s: &Stmt| s.expr().is_none_or(|e| e.id != at);
            self.program.blocks_mut(&mut |block| block.retain(good));
            return;
        }
        let broken = found.expect("a violation names an expression");
        let new = match rule {
            Rule::IndexRange => Expr::literal(&broken.ty, vec![0.0]),
            Rule::Unstable => self.literal(&broken.ty),
            Rule::FloatToInt if broken.args.len() == 1 => {
                let mut e = broken.clone();
                let arg = e.args.remove(0);
                let bound = |v| Expr::literal(&arg.ty, vec![v; self.program.size(&arg.ty)]);
                let args = vec![bound(0.0), bound(100.0)];
                let args = [vec![arg.clone()], args].concat();
                e.args = vec![self.make(&arg.ty, Op::Intrinsic("clamp"), args)];
                e
            }
            Rule::Rounded if broken.op != Op::Intrinsic("floor") => {
                self.make(&broken.ty.clone(), Op::Intrinsic("floor"), vec![broken])
            }
            _ => {
                let bound = matches!(broken.op, Op::Intrinsic("floor" | "clamp"));
                let fits = |a: &&Expr| a.ty == broken.ty && !bound;
                let parts: Vec<Expr> = broken.args.iter().filter(fits).cloned().collect();
                match parts.is_empty() {
                    true => self.literal(&broken.ty),
                    false => self.pick(&parts),
                }
            }
        };
        self.put(at, new);
    }
}

fn matrix_swizzle(e: &Expr) -> bool {
    matches!(e.op, Op::Swizzle(_)) && matches!(e.args[0].ty, Type::Num(_, Shape::Matrix(..)))
}

/// True for a type that can be in a struct.
fn field(ty: &Type) -> bool {
    let matrix = |ty: &Type| matches!(ty, Type::Num(_, Shape::Matrix(..)));
    match ty {
        Type::Array(ty, _) => field(ty) && !(matrix(ty) && skips("array of matrices in a struct")),
        Type::Num(_, Shape::Matrix(_, 2)) => !skips("matrix with two columns in a struct"),
        _ => true,
    }
}

/// True for a matrix whose elements a swizzle names only one time.
fn once(ty: &Type) -> bool {
    matches!(ty, Type::Num(_, Shape::Matrix(_, 1)))
        && skips("repeated element of a matrix with one column")
}

/// Removes the statements that only compute a value.
pub fn drop_idle(program: &mut Program) {
    program.blocks_mut(&mut |block| {
        block.retain(|stmt| {
            let Stmt::Expr(e) = stmt else { return true };
            let mut active = false;
            e.visit(&mut |e| {
                active |= matches!(
                    e.op,
                    Op::Assign(_)
                        | Op::Step { .. }
                        | Op::Call(_)
                        | Op::Intrinsic("modf" | "frexp" | "sincos" | "clip")
                );
            });
            active
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::print::hlsl;
    use crate::tree::visit;

    const TARGETS: [Target; 4] = [
        Target::D3d9,
        Target::Hlsl2018,
        Target::Hlsl2021,
        Target::Compute,
    ];

    #[test]
    fn a_seed_gives_one_program() {
        for target in TARGETS {
            assert_eq!(generate(7, target, false), generate(7, target, false));
            assert_ne!(generate(7, target, false), generate(8, target, false));
        }
    }

    /// The condition in the first or the last line of a loop.
    fn loop_condition(line: &str) -> Option<&str> {
        if line.starts_with("for (") {
            return line.split("; ").nth(1);
        }
        let between = |start, end| line.strip_prefix(start)?.strip_suffix(end);
        between("while (", ") {").or(between("} while (", ");"))
    }

    /// True for `i1 < 4`, alone or in front of `&&` and one group in parentheses.
    fn is_bound(condition: &str) -> bool {
        let (bound, rest) = condition.split_once(" && ").unwrap_or((condition, "()"));
        let words: Vec<&str> = bound.split(' ').collect();
        let counter = words[0].trim_start_matches("++");
        let mut depth = 0;
        let closes = rest.bytes().enumerate().find(|(_, c)| {
            depth += i32::from(*c == b'(') - i32::from(*c == b')');
            depth == 0
        });
        words.len() == 3
            && counter.starts_with('i')
            && (words[1] == "<" && words[2].parse().is_ok_and(|n: u32| n <= MAX_TRIPS)
                || words[1..] == [">=", "0"])
            && closes.map(|c| c.0 + 1) == Some(rest.len())
    }

    /// An endless loop hangs the display of the machine, so the text itself is checked.
    #[test]
    fn every_loop_in_the_text_ends() {
        let mut loops = 0;
        for seed in 0..200 {
            let program = generate(seed, TARGETS[seed as usize % 4], false);
            let text = hlsl(&program);
            let heads = ["for (", "while (", "do {"];
            let heads: usize = heads.iter().map(|h| text.matches(h).count()).sum();
            let mut expected = 0;
            for function in &program.functions {
                visit(&function.body, &mut |stmt| {
                    let Stmt::Loop(l) = stmt else { return };
                    assert!((1..=MAX_TRIPS).contains(&l.count), "seed {seed}");
                    expected += 1 + usize::from(l.style == Style::DoWhile);
                });
            }
            loops += expected;
            assert!(heads <= expected, "seed {seed}: another loop\n{text}");
            let mut bounds = text.matches("do {").count();
            for line in text.lines().map(str::trim) {
                if let Some(condition) = loop_condition(line) {
                    assert!(is_bound(condition), "seed {seed}: {line}");
                    bounds += 1;
                }
                let counter = |word: &str| {
                    let digits = word.strip_prefix('i');
                    digits.is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
                };
                let words: Vec<&str> = line.split(' ').collect();
                let writes = words.windows(2).any(|w| {
                    counter(w[0])
                        && w[1].ends_with('=')
                        && !["==", "!=", "<=", ">="].contains(&w[1])
                });
                let head = line.starts_with("for (int i") || line.starts_with("int i");
                assert!(!writes || head, "seed {seed}: {line}");
            }
            assert_eq!(bounds, heads, "seed {seed}: a loop without a bound\n{text}");
        }
        assert!(loops > 40, "only {loops} loops");
        assert!(is_bound("++i1 < 4 && ((x || y) && z)"));
        assert!(!is_bound("i1 < 4 && x || y"));
        assert!(!is_bound("i1 < 4 && (x) || (y)"));
    }

    /// `return float4(p.x > 4.0 ? k : p.x, 0, 0, 0);` where `k` is not a number. The first
    /// pixels ask for a `floor`, and the last ones do not accept its argument.
    #[test]
    fn a_cut_does_not_put_back_what_another_one_replaced() {
        let mut g = Generator::new(0, Target::Hlsl2021, false);
        let (float, vector) = (Type::FLOAT, Type::vector(Base::Float, 4));
        let k = g.var(float.clone(), Kind::Uniform(vec![f64::NAN]));
        let p = g.var(vector.clone(), Kind::Coordinate);
        let mut input = || {
            let p = g.name(p);
            g.make(&float, Op::Swizzle(vec![0]), vec![p])
        };
        let (x, y) = (input(), input());
        let four = Expr::literal(&float, vec![4.0]);
        let right = g.make(&Type::BOOL, Op::Binary(Binary::Greater), vec![x, four]);
        let k = g.name(k);
        let select = g.make(&float, Op::Select, vec![right, k, y]);
        let zeros = Expr::literal(&Type::vector(Base::Float, 3), vec![0.0; 3]);
        let value = g.make(&vector, Op::Construct, vec![select, zeros]);
        g.program.functions.push(Function {
            name: 0,
            owner: None,
            params: Vec::new(),
            result: Some(vector),
            statics: Vec::new(),
            body: vec![Stmt::Return(Some(value))],
        });
        let mut rules = Vec::new();
        while let Err(violation) = check::check(&g.program, false) {
            rules.push(violation.rule);
            assert!(rules.len() < 10, "the repair does not end: {rules:?}");
            g.cut(violation);
        }
        assert_eq!(rules, [Rule::Rounded, Rule::Special]);
    }

    /// `true ? 0 : C`, where `C` is `bool3(0, bool2(0, 0))`.
    #[test]
    fn a_constant_can_hide_a_nested_vector() {
        let mut g = Generator::new(0, Target::Hlsl2021, false);
        let zeros = |n| Expr::literal(&Type::vector(Base::Bool, n), vec![0.0; n]);
        let ty = Type::vector(Base::Bool, 3);
        let nested = g.make(&ty, Op::Construct, vec![zeros(1), zeros(2)]);
        for (value, found) in [(nested, true), (zeros(3), false)] {
            let id = g.var(ty.clone(), Kind::Constant(value));
            let args = vec![zeros(1), zeros(3), g.name(id)];
            let select = g.make(&ty, Op::Select, args);
            assert_eq!(g.nests(&select), found);
        }
    }

    /// Each read of this array needs three more indexes.
    #[test]
    fn an_index_ends() {
        let mut g = Generator::new(0, Target::Hlsl2018, false);
        let pair = |ty| Type::Array(Box::new(ty), 2);
        let id = g.var(pair(pair(pair(Type::INT))), Kind::Local);
        g.scope.push(id);
        let mut reads = 0;
        for _ in 0..200 {
            g.index(4, false)
                .visit(&mut |e| reads += usize::from(e.op == Op::Var(id)));
        }
        assert!(reads > 20, "only {reads} reads");
    }

    #[test]
    fn a_generated_program_follows_the_rules() {
        for seed in 0..100 {
            for approximate in [false, true] {
                let program = generate(seed, TARGETS[seed as usize % 4], approximate);
                assert!(check::check(&program, approximate).is_ok(), "seed {seed}");
            }
        }
    }
}
