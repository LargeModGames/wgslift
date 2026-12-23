//! A typed HLSL program as a tree.

use crate::case::{Ramp, Reference, Texture, Tolerance};

/// The render target is this many pixels wide and high.
pub const SIDE: u32 = 8;

pub type Id = usize;

/// In the order of the implicit conversions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Base {
    Bool,
    Int,
    Uint,
    Float,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shape {
    Scalar,
    Vector(usize),
    /// Rows and columns.
    Matrix(usize, usize),
}

impl Shape {
    pub fn size(self) -> usize {
        match self {
            Shape::Scalar => 1,
            Shape::Vector(n) => n,
            Shape::Matrix(rows, columns) => rows * columns,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    Num(Base, Shape),
    Struct(usize),
    Array(Box<Type>, usize),
    Sampler,
}

impl Type {
    pub const BOOL: Type = Type::Num(Base::Bool, Shape::Scalar);
    pub const INT: Type = Type::Num(Base::Int, Shape::Scalar);
    pub const FLOAT: Type = Type::Num(Base::Float, Shape::Scalar);

    pub fn vector(base: Base, n: usize) -> Type {
        let shape = if n == 1 {
            Shape::Scalar
        } else {
            Shape::Vector(n)
        };
        Type::Num(base, shape)
    }

    /// The base and the shape of a numeric type.
    pub fn num(&self) -> Option<(Base, Shape)> {
        match self {
            Type::Num(base, shape) => Some((*base, *shape)),
            _ => None,
        }
    }

    pub fn base(&self) -> Base {
        self.num().map_or(Base::Float, |n| n.0)
    }

    pub fn with_base(&self, base: Base) -> Type {
        match self {
            Type::Num(_, shape) => Type::Num(base, *shape),
            other => other.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Shl,
    Shr,
    BitAnd,
    BitXor,
    BitOr,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
    NotEqual,
    And,
    Or,
}

impl Binary {
    pub fn is_arithmetic(self) -> bool {
        use Binary as B;
        matches!(self, B::Add | B::Sub | B::Mul | B::Div | B::Mod)
    }

    /// The operands become bool, each on its own.
    pub fn is_logic(self) -> bool {
        matches!(self, Binary::And | Binary::Or)
    }
}

/// What an expression does with its arguments.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// One value for each component.
    Literal(Vec<f64>),
    Var(Id),
    Field(usize),
    /// The array, vector or matrix, and the index.
    Index,
    /// Components of a vector, or `row * 4 + column` of a matrix.
    Swizzle(Vec<usize>),
    Neg,
    Not,
    BitNot,
    Step {
        add: bool,
        prefix: bool,
    },
    Binary(Binary),
    Assign(Option<Binary>),
    Select,
    Convert {
        explicit: bool,
    },
    /// `float3(a, b)`, or an initializer list for an array or a struct.
    Construct,
    Intrinsic(&'static str),
    /// A function by index. A method takes its object as the first argument.
    Call(usize),
    Comma,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    /// Names the expression in a `Violation`.
    pub id: u32,
    pub ty: Type,
    pub op: Op,
    pub args: Vec<Expr>,
}

impl Expr {
    pub fn literal(ty: &Type, values: Vec<f64>) -> Expr {
        Expr {
            id: 0,
            ty: ty.clone(),
            op: Op::Literal(values),
            args: Vec::new(),
        }
    }

    /// The expression without its implicit conversions.
    pub fn strip(&self) -> &Expr {
        match self.op {
            Op::Convert { explicit: false } => self.args[0].strip(),
            _ => self,
        }
    }

    /// Calls `f` for this expression and everything below it.
    pub fn visit(&self, f: &mut dyn FnMut(&Expr)) {
        f(self);
        self.args.iter().for_each(|a| a.visit(f));
    }

    pub fn visit_mut(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        f(self);
        self.args.iter_mut().for_each(|a| a.visit_mut(f));
    }

    /// The variable at the start of a chain of fields, indexes and swizzles.
    pub fn root(&self) -> Option<Id> {
        match self.op {
            Op::Var(id) => Some(id),
            Op::Field(_) | Op::Index | Op::Swizzle(_) => self.args[0].root(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    /// `None` is `default`.
    pub labels: Vec<Option<i32>>,
    /// Ends with a jump, or gets a `break`.
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    For,
    ForDown,
    While,
    DoWhile,
}

/// A loop that ends in the HLSL itself: the body runs `count` times at most and
/// cannot write to `counter`, which goes from 0 to `count - 1` or back. `also` is a second
/// condition behind the one of the counter, and can only end the loop earlier.
#[derive(Debug, Clone, PartialEq)]
pub struct Loop {
    pub style: Style,
    pub counter: Id,
    pub count: u32,
    pub also: Option<Expr>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Declare(Id, Option<Expr>),
    Expr(Expr),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    Switch(Expr, Vec<Choice>),
    Loop(Loop),
    Break,
    Continue,
    Discard,
    Return(Option<Expr>),
}

impl Stmt {
    pub fn blocks(&self) -> Vec<&Vec<Stmt>> {
        match self {
            Stmt::If(_, yes, no) => vec![yes, no],
            Stmt::Switch(_, choices) => choices.iter().map(|c| &c.body).collect(),
            Stmt::Loop(l) => vec![&l.body],
            _ => Vec::new(),
        }
    }

    pub fn blocks_mut(&mut self) -> Vec<&mut Vec<Stmt>> {
        match self {
            Stmt::If(_, yes, no) => vec![yes, no],
            Stmt::Switch(_, choices) => choices.iter_mut().map(|c| &mut c.body).collect(),
            Stmt::Loop(l) => vec![&mut l.body],
            _ => Vec::new(),
        }
    }

    /// The expression of the statement itself.
    pub fn expr(&self) -> Option<&Expr> {
        match self {
            Stmt::Declare(_, e) | Stmt::Return(e) => e.as_ref(),
            Stmt::Expr(e) | Stmt::If(e, ..) | Stmt::Switch(e, _) => Some(e),
            Stmt::Loop(l) => l.also.as_ref(),
            _ => None,
        }
    }

    pub fn expr_mut(&mut self) -> Option<&mut Expr> {
        match self {
            Stmt::Declare(_, e) | Stmt::Return(e) => e.as_mut(),
            Stmt::Expr(e) | Stmt::If(e, ..) | Stmt::Switch(e, _) => Some(e),
            Stmt::Loop(l) => l.also.as_mut(),
            _ => None,
        }
    }

    /// Control does not reach the next statement.
    pub fn jumps(&self) -> bool {
        matches!(self, Stmt::Break | Stmt::Continue | Stmt::Return(_))
    }
}

/// Calls `f` for every statement, a statement before its blocks.
pub fn visit(block: &[Stmt], f: &mut dyn FnMut(&Stmt)) {
    for stmt in block {
        f(stmt);
        stmt.blocks().into_iter().for_each(|b| visit(b, f));
    }
}

/// Calls `f` for every expression in the order of `Program::visit`.
fn visit_exprs_mut(block: &mut [Stmt], f: &mut dyn FnMut(&mut Expr)) {
    for stmt in block {
        if let Some(e) = stmt.expr_mut() {
            e.visit_mut(f);
        }
        for inner in stmt.blocks_mut() {
            visit_exprs_mut(inner, f);
        }
    }
}

/// Calls `f` for every block, from the outside to the inside.
pub fn visit_blocks_mut(block: &mut Vec<Stmt>, f: &mut dyn FnMut(&mut Vec<Stmt>)) {
    f(block);
    for stmt in block {
        for inner in stmt.blocks_mut() {
            visit_blocks_mut(inner, f);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    In,
    Out,
    InOut,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Uniform(Vec<f64>),
    Static(Vec<f64>),
    /// `static const`. The value reads only constants and macros with a smaller id.
    Constant(Expr),
    /// A number behind a `#define`.
    Macro(f64),
    Texture(Texture),
    /// The pixel position plus 0.5 in `xy`.
    Position,
    /// `TEXCOORD0`: see `COORDINATE`.
    Coordinate,
    /// A value for `None` makes the argument optional.
    Param(Mode, Option<Vec<f64>>),
    /// The object of a method.
    This,
    Local,
    Counter,
}

/// The ramps of `TEXCOORD0`. Every pixel is at a number plus 0.5 in `x` and `y`.
pub const COORDINATE: [Ramp; 4] = [
    Ramp::U(0.0, SIDE as f32),
    Ramp::V(0.0, SIDE as f32),
    Ramp::U(-4.0, 4.0),
    Ramp::V(2.0, -2.0),
];

#[derive(Debug, Clone, PartialEq)]
pub struct Var {
    pub ty: Type,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    /// Overloads have the same name.
    pub name: usize,
    /// The struct of a method.
    pub owner: Option<usize>,
    /// The first parameter of a method is its object.
    pub params: Vec<Id>,
    pub result: Option<Type>,
    /// The `static` variables inside the function.
    pub statics: Vec<Id>,
    pub body: Vec<Stmt>,
}

/// The language and the compilers that a program is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Shader model 3 with FXC.
    D3d9,
    /// HLSL 2018 with FXC and DXC.
    Hlsl2018,
    /// HLSL 2021 with DXC.
    Hlsl2021,
    /// A compute shader, HLSL 2018 with FXC and DXC.
    Compute,
}

impl Target {
    /// The compilers for this language. FXC does not know HLSL 2021.
    pub fn references(self) -> &'static [Reference] {
        match self {
            Target::D3d9 => &[Reference::D3d9],
            Target::Hlsl2018 | Target::Compute => &[Reference::D3d11, Reference::D3d12],
            Target::Hlsl2021 => &[Reference::D3d12],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub target: Target,
    /// The types of the fields of each struct.
    pub structs: Vec<Vec<Type>>,
    pub vars: Vec<Var>,
    /// A function calls only earlier ones. The last one is `main`.
    pub functions: Vec<Function>,
    pub tolerance: Tolerance,
}

/// The type of an operation with operands of two types.
pub fn common(a: &Type, b: &Type) -> Option<Type> {
    let ((x, s), (y, t)) = (a.num()?, b.num()?);
    let shape = match (s, t) {
        (Shape::Scalar, other) | (other, Shape::Scalar) => other,
        (Shape::Vector(n), Shape::Vector(m)) => Shape::Vector(n.min(m)),
        _ if s == t => s,
        _ => return None,
    };
    Some(Type::Num(x.max(y).max(Base::Int), shape))
}

impl Program {
    pub fn size(&self, ty: &Type) -> usize {
        match ty {
            Type::Num(_, shape) => shape.size(),
            Type::Struct(s) => self.structs[*s].iter().map(|t| self.size(t)).sum(),
            Type::Array(ty, n) => self.size(ty) * n,
            Type::Sampler => 0,
        }
    }

    /// The base of each component of a type.
    pub fn bases(&self, ty: &Type) -> Vec<Base> {
        match ty {
            Type::Num(base, shape) => vec![*base; shape.size()],
            Type::Struct(s) => self.structs[*s]
                .iter()
                .flat_map(|t| self.bases(t))
                .collect(),
            Type::Array(ty, n) => self.bases(ty).repeat(*n),
            Type::Sampler => Vec::new(),
        }
    }

    pub fn main(&self) -> &Function {
        self.functions.last().expect("a program has a main")
    }

    /// Calls `f` for every expression, an expression before its arguments.
    pub fn visit(&self, f: &mut dyn FnMut(&Expr)) {
        for var in &self.vars {
            if let Kind::Constant(e) = &var.kind {
                e.visit(f);
            }
        }
        for function in &self.functions {
            visit(&function.body, &mut |s| {
                if let Some(e) = s.expr() {
                    e.visit(f);
                }
            });
        }
    }

    pub fn visit_mut(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        for var in &mut self.vars {
            if let Kind::Constant(e) = &mut var.kind {
                e.visit_mut(f);
            }
        }
        for function in &mut self.functions {
            visit_exprs_mut(&mut function.body, f);
        }
    }

    /// Calls `f` for every block of every function.
    pub fn blocks_mut(&mut self, f: &mut dyn FnMut(&mut Vec<Stmt>)) {
        for function in &mut self.functions {
            visit_blocks_mut(&mut function.body, f);
        }
    }

    /// The functions and the variables that `main` reaches.
    pub fn used(&self) -> (Vec<bool>, Vec<bool>) {
        let mut functions = vec![false; self.functions.len()];
        let mut vars = vec![false; self.vars.len()];
        *functions.last_mut().expect("a program has a main") = true;
        for (i, function) in self.functions.iter().enumerate().rev() {
            if !functions[i] {
                continue;
            }
            for &param in &function.params {
                vars[param] = true;
            }
            visit(&function.body, &mut |stmt| {
                if let Stmt::Declare(id, _) = stmt {
                    vars[*id] = true;
                }
                if let Some(e) = stmt.expr() {
                    e.visit(&mut |e| match e.op {
                        Op::Call(f) => functions[f] = true,
                        Op::Var(id) => vars[id] = true,
                        _ => {}
                    });
                }
            });
        }
        for (id, var) in self.vars.iter().enumerate().rev() {
            if vars[id]
                && let Kind::Constant(e) = &var.kind
            {
                e.visit(&mut |e| {
                    if let Op::Var(id) = e.op {
                        vars[id] = true;
                    }
                });
            }
        }
        (functions, vars)
    }
}
