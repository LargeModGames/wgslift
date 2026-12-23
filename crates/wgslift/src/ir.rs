//! The typed program after semantic analysis. Every conversion and splat is
//! explicit, every expression is free of side effects except calls, and loops are
//! WGSL `loop` blocks, so the printer only prints.

use wgslift_syntax::Span;

use crate::interface::{Builtin, Interface};
use crate::reflection::{Register, TextureFormat};
use crate::types::Type;

/// A whole translated program.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Module {
    /// Structs, by index.
    pub structs: Vec<StructDef>,
    /// Module-scope variables, constants and resources, by index.
    pub globals: Vec<Global>,
    /// Functions, by index, callees before callers.
    pub functions: Vec<Function>,
    /// The index of the entry-point function.
    pub entry: usize,
    /// The constant buffers, by index.
    pub blocks: Vec<UniformBlock>,
    /// The `numthreads` of a compute shader.
    pub workgroup_size: Option<[u32; 3]>,
    /// What carries the values of the entry point.
    pub interface: Interface,
}

/// The kinds of constant buffers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    /// All uniforms of a Direct3D 9 shader, at offsets of WGSL. A uniform that the
    /// shader does not use takes no place.
    Merged,
    /// A `cbuffer`, or the uniforms outside one, at the offsets of Direct3D 10.
    Buffer,
    /// A `ConstantBuffer<T>`: its one member is the whole buffer.
    Object,
}

/// One variable in a constant buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockMember {
    /// Its global.
    pub global: usize,
    /// The offset in bytes that a `packoffset` or a `register` gives it.
    pub offset: Option<u32>,
    /// The components of its initial value, in HLSL order.
    pub default: Option<Vec<Literal>>,
    /// Its last value has a minimum-precision type. `None` for one that the rule for
    /// these types skips.
    pub minimum: Option<bool>,
}

/// A constant buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct UniformBlock {
    /// The HLSL name. `$Globals` holds the uniforms outside a `cbuffer`.
    pub name: String,
    /// What it is.
    pub kind: BlockKind,
    /// Its members in order.
    pub members: Vec<BlockMember>,
    /// Its `register(...)`.
    pub register: Option<Register>,
    /// Where it goes without a register.
    pub automatic: Automatic,
    /// The group and the binding of its `[[vk::binding(binding, group)]]`.
    pub vulkan: Option<(u32, u32)>,
}

/// What the source says about the register of a resource without giving its number.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Automatic {
    /// It is a `tbuffer`, whose register is a `t`.
    pub texture_buffer: bool,
    /// The space in `register(space2)`.
    pub space: u32,
}

impl UniformBlock {
    /// The name of the block that holds the uniforms outside a `cbuffer`.
    pub const GLOBALS: &str = "$Globals";
}

/// A struct.
#[derive(Debug, Clone, PartialEq)]
pub struct StructDef {
    /// The HLSL name.
    pub name: String,
    /// The fields in order.
    pub fields: Vec<Field>,
}

/// A struct field.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// The HLSL name.
    pub name: String,
    /// The type.
    pub ty: Type,
    /// The HLSL semantic, for entry-point inputs and outputs.
    pub semantic: Option<String>,
    /// The arguments of WGSL `@interpolate`, for entry-point inputs and outputs.
    pub interpolation: Option<&'static str>,
    /// It is `precise`.
    pub precise: bool,
    /// A matrix, or array of them, that buffers hold column by column.
    pub column_major: bool,
    /// Its last value has a minimum-precision type, where a struct in a constant buffer
    /// starts a register for that.
    pub minimum: bool,
    /// The WGSL `@align` attribute.
    pub align: Option<u32>,
    /// The WGSL `@size` attribute.
    pub size: Option<u32>,
}

impl Field {
    /// A plain field.
    pub fn new(name: impl Into<String>, ty: Type) -> Field {
        Field {
            name: name.into(),
            ty,
            semantic: None,
            interpolation: None,
            precise: false,
            column_major: false,
            minimum: false,
            align: None,
            size: None,
        }
    }
}

/// Where a module-scope declaration lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    /// A member of a uniform block, or a uniform buffer after the lowering.
    Uniform,
    /// A `var<private>`: one copy per invocation, writable.
    Private,
    /// A module-scope `const`.
    Const,
    /// A texture, a sampler or a storage buffer.
    Resource,
    /// A `groupshared` variable: a `var<workgroup>`.
    Workgroup,
}

/// A module-scope declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct Global {
    /// The HLSL name.
    pub name: String,
    /// The type.
    pub ty: Type,
    /// Where it lives.
    pub space: Space,
    /// The value: a const-expression for `Const` and `Private`.
    pub init: Option<Expr>,
    /// For a private variable whose HLSL initializer is not a const-expression:
    /// the value that the entry point assigns first.
    pub entry_init: Option<Expr>,
    /// The input value that the entry point stores in it first.
    pub builtin: Option<Builtin>,
    /// Where it was declared.
    pub span: Span,
    /// The place in the source of its declaration, or of the first one of its function.
    pub at: usize,
    /// A matrix, or array of them, that a buffer holds column by column.
    pub column_major: bool,
    /// Its `register(...)`.
    pub register: Option<Register>,
    /// Where it goes without a register.
    pub automatic: Automatic,
    /// The group and the binding of its `[[vk::binding(binding, group)]]`.
    pub vulkan: Option<(u32, u32)>,
    /// The array of resources that it is an element of.
    pub element: Option<Element>,
    /// The format that the source asks for a storage texture.
    pub format: Option<TextureFormat>,
    /// The WGSL group and binding, set by the lowering.
    pub binding: Option<(u32, u32)>,
}

impl Global {
    /// A global without a value.
    pub fn new(name: impl Into<String>, ty: Type, space: Space, span: Span) -> Global {
        Global {
            name: name.into(),
            ty,
            space,
            init: None,
            entry_init: None,
            builtin: None,
            span,
            at: 0,
            column_major: false,
            register: None,
            automatic: Automatic::default(),
            vulkan: None,
            element: None,
            format: None,
            binding: None,
        }
    }
}

/// The place of a global in an array of resources.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    /// The global that was the array.
    pub array: usize,
    /// The HLSL name of the array.
    pub name: String,
    /// The index of this element.
    pub index: u32,
    /// The number of elements.
    pub len: u32,
}

/// How a parameter passes its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParamDir {
    /// By value.
    In,
    /// Written by the callee only.
    Out,
    /// Read and written by the callee.
    InOut,
}

/// A function parameter. Its value lives in local `local` of the function.
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    /// The local that holds the parameter.
    pub local: usize,
    /// How it passes its value.
    pub dir: ParamDir,
    /// The HLSL semantic, for the entry point.
    pub semantic: Option<String>,
    /// The arguments of WGSL `@interpolate`, for the entry point.
    pub interpolation: Option<&'static str>,
    /// It is `precise`.
    pub precise: bool,
    /// A matrix that the interface holds column by column.
    pub column_major: bool,
}

impl Param {
    /// A plain `in` parameter.
    pub fn new(local: usize) -> Param {
        Param {
            local,
            dir: ParamDir::In,
            semantic: None,
            interpolation: None,
            precise: false,
            column_major: false,
        }
    }
}

/// A local variable of a function. Parameters are locals too.
#[derive(Debug, Clone, PartialEq)]
pub struct Local {
    /// The HLSL name.
    pub name: String,
    /// The type.
    pub ty: Type,
    /// The function writes it after its declaration.
    pub written: bool,
}

/// A function.
#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    /// The HLSL name.
    pub name: String,
    /// The parameters in order.
    pub params: Vec<Param>,
    /// The return type.
    pub ret: Type,
    /// The semantic of the return value, for the entry point.
    pub ret_semantic: Option<String>,
    /// The return value is a matrix that the interface holds column by column.
    pub ret_column_major: bool,
    pub ret_precise: bool,
    /// All locals, parameters included, by index.
    pub locals: Vec<Local>,
    /// The statements.
    pub body: Block,
    /// Where it was declared.
    pub span: Span,
}

/// A list of statements.
pub type Block = Vec<Stmt>;

/// The variable at the start of a place or a read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Root {
    /// A local, by index.
    Local(usize),
    /// A global, by index.
    Global(usize),
}

/// One step from a variable into a part of it.
#[derive(Debug, Clone, PartialEq)]
pub enum Access {
    /// A struct field, by index.
    Field(usize),
    /// An array element, a matrix row or a vector component, by a value.
    Index(Expr),
    /// One vector component, 0 to 3.
    Component(u8),
}

/// Something that can be assigned: a variable or one part of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// The variable.
    pub root: Root,
    /// The path into it.
    pub path: Vec<Access>,
}

/// A statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    /// Declares local `id`, with a value or zero.
    Local {
        /// The local.
        id: usize,
        /// The value; `None` gives zero.
        init: Option<Expr>,
    },
    /// Stores a value.
    Assign(Place, Expr),
    /// Evaluates a call for its effects.
    Eval(Expr),
    /// `if`
    If(Expr, Block, Block),
    /// A WGSL `loop`. `continuing` runs after each pass and after `continue`;
    /// `break_if` ends it.
    Loop {
        /// The body.
        body: Block,
        /// The statements after each pass.
        continuing: Block,
        /// The loop ends when this is true, checked at the end of `continuing`.
        break_if: Option<Expr>,
    },
    /// `break`
    Break,
    /// `continue`
    Continue,
    /// `switch` on an `i32`: cases with their labels; `None` is `default`.
    Switch(Expr, Vec<(Vec<Option<i64>>, Block)>),
    /// `return`
    Return(Option<Expr>),
    /// `discard`
    Discard,
    /// A nested block.
    Block(Block),
}

/// A literal value. Two floats are equal when they have the same bits.
#[derive(Clone, Copy)]
pub enum Literal {
    /// A bool.
    Bool(bool),
    /// An `i32`.
    Int(i32),
    /// A `u32`.
    Uint(u32),
    /// An `f32`.
    Float(f32),
}

impl Literal {
    /// The value as an index, when it is one.
    pub fn index(self) -> Option<u32> {
        match self {
            Literal::Int(i) => u32::try_from(i).ok(),
            Literal::Uint(u) => Some(u),
            _ => None,
        }
    }

    /// Its kind and its bits.
    pub fn bits(self) -> (u8, u32) {
        match self {
            Literal::Bool(b) => (0, u32::from(b)),
            Literal::Int(i) => (1, i as u32),
            Literal::Uint(u) => (2, u),
            Literal::Float(f) => (3, f.to_bits()),
        }
    }
}

impl PartialEq for Literal {
    fn eq(&self, other: &Literal) -> bool {
        self.bits() == other.bits()
    }
}

impl std::fmt::Debug for Literal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Literal::Bool(b) => write!(f, "Bool({b})"),
            Literal::Int(i) => write!(f, "Int({i})"),
            Literal::Uint(u) => write!(f, "Uint({u})"),
            Literal::Float(x) if x.is_nan() => write!(f, "Float(NaN {:#x})", x.to_bits()),
            Literal::Float(x) => write!(f, "Float({x:?})"),
        }
    }
}

/// Unary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    /// `-x`
    Neg,
    /// `!x` on bools.
    Not,
    /// `~x` on integers.
    BitNot,
}

/// Binary operators. Both operands have the same type, except shifts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    /// A matrix product in WGSL operand order.
    MatMul,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    /// `&` on bools or integers. HLSL `&&` is not short-circuit, so it becomes this.
    And,
    /// `|` on bools or integers.
    Or,
    Xor,
    Shl,
    Shr,
}

/// How a texture is sampled.
#[derive(Debug, Clone, PartialEq)]
pub enum Sample {
    /// `textureSample`
    Plain,
    /// `textureSampleLevel` with this level.
    Level(Box<Expr>),
    /// `textureSampleBias` with this bias.
    Bias(Box<Expr>),
    /// `textureSampleGrad` with these gradients.
    Grad(Box<Expr>, Box<Expr>),
}

/// An argument of a user function call.
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    /// A value for an `in` parameter.
    Value(Expr),
    /// A local passed by pointer, for an `out` or `inout` parameter.
    Ref(usize),
}

/// An expression with its type.
#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    /// What it computes.
    pub kind: ExprKind,
    /// Its type.
    pub ty: Type,
}

/// The kinds of expressions.
#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    /// A literal.
    Literal(Literal),
    /// The value of a variable.
    Var(Root),
    /// A struct field of a value.
    Field(Box<Expr>, usize),
    /// An element of an array, a matrix row or a vector component.
    Index(Box<Expr>, Box<Expr>),
    /// Vector components, 1 to 4 of them, each 0 to 3. One component gives a scalar.
    Swizzle(Box<Expr>, Vec<u8>),
    /// A unary operator.
    Unary(UnaryOp, Box<Expr>),
    /// A binary operator.
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    /// A conversion to `ty`, which has the same shape with another component type.
    Convert(Box<Expr>),
    /// The bits of a value as another type of the same size.
    Bitcast(Box<Expr>),
    /// A scalar repeated into the vector `ty`.
    Splat(Box<Expr>),
    /// The offset of a texture function, from the place in the source. `sema::unroll`
    /// replaces it by its value.
    Constant(Box<Expr>, Span),
    /// A vector, matrix, array or struct built from parts, as WGSL constructors take them.
    Construct(Vec<Expr>),
    /// `select(reject, accept, cond)`: both values are computed.
    Select {
        /// The condition, a bool or a bool vector.
        cond: Box<Expr>,
        /// The value where the condition is true.
        accept: Box<Expr>,
        /// The value where the condition is false.
        reject: Box<Expr>,
    },
    /// A call of a user function, by index.
    Call(usize, Vec<Arg>),
    /// A call of a WGSL built-in function, by its WGSL name.
    Builtin(&'static str, Vec<Expr>),
    /// `&x`: the address of a variable or a part of one, for a built-in function. Its
    /// type is the type of `x`.
    Address(Box<Expr>),
    /// A texture sample through a Direct3D 9 sampler.
    Sample {
        /// The sampler. Its type has the dimension that the function needs.
        sampler: Box<Expr>,
        /// The coordinates.
        coords: Box<Expr>,
        /// How it samples.
        kind: Sample,
    },
}

impl Expr {
    /// The read of a variable.
    pub fn var(root: Root, ty: Type) -> Expr {
        Expr {
            kind: ExprKind::Var(root),
            ty,
        }
    }

    /// Element `index` of an array, a matrix or a vector.
    pub fn at(self, index: Expr) -> Expr {
        let ty = self.ty.element().expect("an indexed type");
        Expr {
            kind: ExprKind::Index(Box::new(self), Box::new(index)),
            ty,
        }
    }

    /// Row `row` of a matrix, or element `row` of an array.
    pub fn row(self, row: u8) -> Expr {
        self.at(Expr::int(i32::from(row)))
    }

    /// The components `comps` of a vector; a scalar gives itself for `x`.
    pub fn swizzle(self, comps: Vec<u8>) -> Expr {
        let scalar = self.ty.scalar().expect("a vector");
        if matches!(self.ty, Type::Scalar(_)) && comps == [0] {
            return self;
        }
        if let ExprKind::Swizzle(inner, outer) = self.kind {
            let comps = comps.iter().map(|c| outer[usize::from(*c)]).collect();
            return inner.swizzle(comps);
        }
        Expr {
            ty: Type::vector(scalar, comps.len() as u8),
            kind: ExprKind::Swizzle(Box::new(self), comps),
        }
    }

    /// A value built from its parts.
    pub fn construct(parts: Vec<Expr>, ty: Type) -> Expr {
        Expr {
            kind: ExprKind::Construct(parts),
            ty,
        }
    }

    /// A binary operator with the result type `ty`.
    pub fn binary(op: BinaryOp, a: Expr, b: Expr, ty: Type) -> Expr {
        Expr {
            kind: ExprKind::Binary(op, Box::new(a), Box::new(b)),
            ty,
        }
    }

    /// A float literal.
    pub fn float(value: f32) -> Expr {
        Expr {
            kind: ExprKind::Literal(Literal::Float(value)),
            ty: Type::FLOAT,
        }
    }

    /// A `u32` literal.
    pub fn uint(value: u32) -> Expr {
        Expr {
            kind: ExprKind::Literal(Literal::Uint(value)),
            ty: Type::UINT,
        }
    }

    /// A call of a WGSL built-in function.
    pub fn builtin(name: &'static str, args: Vec<Expr>, ty: Type) -> Expr {
        Expr {
            kind: ExprKind::Builtin(name, args),
            ty,
        }
    }

    /// An `i32` literal.
    pub fn int(value: i32) -> Expr {
        Expr {
            kind: ExprKind::Literal(Literal::Int(value)),
            ty: Type::INT,
        }
    }

    /// A bool literal.
    pub fn bool(value: bool) -> Expr {
        Expr {
            kind: ExprKind::Literal(Literal::Bool(value)),
            ty: Type::BOOL,
        }
    }
}
