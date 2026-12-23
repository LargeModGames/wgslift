//! The syntax tree. Every node has the span of the source text it came from.

use crate::span::Span;

/// A name with its place in the source.
#[derive(Debug, Clone, PartialEq)]
pub struct Ident {
    /// The name.
    pub name: String,
    /// Where it is.
    pub span: Span,
}

/// One parsed file after preprocessing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TranslationUnit {
    /// The top-level items in source order.
    pub items: Vec<Item>,
}

/// A top-level item.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Item {
    /// Global variables, constants, textures and samplers.
    Variable(VarDecl),
    /// A function definition or declaration.
    Function(Function),
    /// A struct definition.
    Struct(StructDef),
    /// `typedef T name;`
    Typedef(Typedef),
    /// A `cbuffer` or `tbuffer` block.
    Buffer(BufferBlock),
    /// An `enum` or `enum class` definition.
    Enum(EnumDef),
    /// `namespace Name { items }`.
    Namespace(Namespace),
    /// `interface Name { methods };`
    Interface(InterfaceDef),
    /// `using namespace N;` or `using N::x;`
    Using(Using),
    /// `_Static_assert(cond, "message");`
    StaticAssert(StaticAssert),
    /// A `technique` block of an effect file. It chooses entry points and render
    /// states for a host, so only its place is kept.
    Technique(Span),
}

/// `namespace Name { items }`. The items can refer to each other without the
/// namespace name; from outside, their names are written `Name::x`.
#[derive(Debug, Clone, PartialEq)]
pub struct Namespace {
    /// The name. FXC also takes `A::B`.
    pub name: Ident,
    /// The items in source order.
    pub items: Vec<Item>,
    /// The whole namespace.
    pub span: Span,
}

/// `using namespace N;`, which makes all names of `N` visible, or `using N::x;`, which
/// makes one visible.
#[derive(Debug, Clone, PartialEq)]
pub struct Using {
    /// The form with `namespace`.
    pub namespace: bool,
    /// The namespace, or the qualified name.
    pub name: Ident,
    /// The whole line.
    pub span: Span,
}

/// `_Static_assert(cond, "message");`
#[derive(Debug, Clone, PartialEq)]
pub struct StaticAssert {
    /// The constant that must not be zero.
    pub cond: Expr,
    /// The message, a string literal.
    pub message: Option<Expr>,
    /// The whole line.
    pub span: Span,
}

/// A type as written, for example `float4`, `vector<float, 3>` or `MyStruct`.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeRef {
    /// The type's name. A qualified name keeps its `::`, for example `N::T`, or `::T`
    /// for a type outside of all namespaces.
    pub name: Ident,
    /// Arguments in `<>`, for example `float` and `3` in `vector<float, 3>`.
    pub args: Vec<TypeArg>,
    /// The whole type.
    pub span: Span,
}

/// One argument of a template type.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum TypeArg {
    /// A type argument.
    Type(TypeRef),
    /// A constant argument.
    Expr(Expr),
    /// A type with modifiers, for example in `RWTexture2D<unorm float4>` or
    /// `Load<row_major float2x2>`.
    Modified(Vec<Modifier>, TypeRef),
    /// An array type with its sizes, for example in `Load<float[4]>`.
    Array(TypeRef, Vec<Expr>),
}

/// A keyword before a declaration that changes its storage, layout or use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
#[non_exhaustive]
pub enum Modifier {
    Static,
    Uniform,
    Extern,
    Const,
    Shared,
    Volatile,
    Groupshared,
    Precise,
    Inline,
    RowMajor,
    ColumnMajor,
    Nointerpolation,
    Linear,
    Centroid,
    Noperspective,
    Sample,
    In,
    Out,
    Inout,
    Snorm,
    Unorm,
    Point,
    Line,
    Triangle,
    LineAdj,
    TriangleAdj,
    Globallycoherent,
    Reordercoherent,
    Export,
    Payload,
    Vertices,
    Indices,
    Primitives,
}

impl Modifier {
    /// The modifier with this keyword.
    pub fn from_word(word: &str) -> Option<Modifier> {
        Some(match word {
            "static" => Modifier::Static,
            "uniform" => Modifier::Uniform,
            "extern" => Modifier::Extern,
            "const" => Modifier::Const,
            "shared" => Modifier::Shared,
            "volatile" => Modifier::Volatile,
            "groupshared" => Modifier::Groupshared,
            "precise" => Modifier::Precise,
            "inline" => Modifier::Inline,
            "row_major" => Modifier::RowMajor,
            "column_major" => Modifier::ColumnMajor,
            "nointerpolation" => Modifier::Nointerpolation,
            "linear" => Modifier::Linear,
            "centroid" => Modifier::Centroid,
            "noperspective" => Modifier::Noperspective,
            "sample" => Modifier::Sample,
            "in" => Modifier::In,
            "out" => Modifier::Out,
            "inout" => Modifier::Inout,
            "snorm" => Modifier::Snorm,
            "unorm" => Modifier::Unorm,
            "point" => Modifier::Point,
            "line" => Modifier::Line,
            "triangle" => Modifier::Triangle,
            "lineadj" => Modifier::LineAdj,
            "triangleadj" => Modifier::TriangleAdj,
            "globallycoherent" => Modifier::Globallycoherent,
            "reordercoherent" => Modifier::Reordercoherent,
            "export" => Modifier::Export,
            "payload" => Modifier::Payload,
            "vertices" => Modifier::Vertices,
            "indices" => Modifier::Indices,
            "primitives" => Modifier::Primitives,
            _ => return None,
        })
    }
}

/// `register(c0)`, `register(ps_3_0, s1)` or `register(t0, space1)` after a declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct Register {
    /// The shader profile, if one is given.
    pub profile: Option<Ident>,
    /// The register, for example `c0` or `s1`.
    pub slot: Ident,
    /// The number in brackets after the register, for example `8` in `s[8]`.
    pub subcomponent: Option<Expr>,
    /// The register space, for example `space1`.
    pub space: Option<Ident>,
    /// The whole `register(...)`.
    pub span: Span,
}

/// `packoffset(c0.y)` after a member of a constant buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct PackOffset {
    /// The register, for example `c0`.
    pub slot: Ident,
    /// The component, for example `y`.
    pub component: Option<Ident>,
    /// The whole `packoffset(...)`.
    pub span: Span,
}

/// The things that can follow `:` after a declarator, a parameter or a function.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Bindings {
    /// A semantic, for example `TEXCOORD0` or `SV_Target`.
    pub semantic: Option<Ident>,
    /// The `register(...)` bindings: one for each shader profile, or one for all.
    pub registers: Vec<Register>,
    /// A `packoffset(...)` binding.
    pub packoffset: Option<PackOffset>,
    /// `read(...)` and `write(...)` of a ray payload, with the names of the stages.
    pub access: Vec<Attribute>,
}

/// One declaration statement: modifiers, a type and its names. `float;` has none.
#[derive(Debug, Clone, PartialEq)]
pub struct VarDecl {
    /// Attributes before the declaration, for example `[[vk::binding(0)]]`.
    pub attributes: Vec<Attribute>,
    /// Keywords before the type.
    pub modifiers: Vec<Modifier>,
    /// The type of all declarators.
    pub ty: TypeRef,
    /// The declared names.
    pub declarators: Vec<Declarator>,
    /// The whole declaration.
    pub span: Span,
}

/// One declared name, with its array sizes, bindings and initializer.
#[derive(Debug, Clone, PartialEq)]
pub struct Declarator {
    /// The name.
    pub name: Ident,
    /// One entry for each `[...]`; `None` for `[]`.
    pub array: Vec<Option<Expr>>,
    /// The width of a bit field, `uint flags : 4`. One without a name is padding and
    /// has a name such as `<unnamed field 1>`.
    pub bits: Option<Expr>,
    /// Semantic, register and packoffset.
    pub bindings: Bindings,
    /// The span of an annotation block `<...>`, which is kept as text.
    pub annotations: Option<Span>,
    /// The value after `=`.
    pub init: Option<Initializer>,
    /// The whole declarator.
    pub span: Span,
}

/// One parameter in `template<...>`.
#[derive(Debug, Clone, PartialEq)]
pub struct TemplateParam {
    /// The name. HLSL lets a declaration leave it out.
    pub name: Option<Ident>,
    /// The type of a constant parameter, for example `uint` in `template<uint N>`;
    /// `None` for `typename T`.
    pub ty: Option<TypeRef>,
    /// The argument after `=`.
    pub default: Option<TypeArg>,
    /// The whole parameter.
    pub span: Span,
}

/// `interface Name { methods };`
#[derive(Debug, Clone, PartialEq)]
pub struct InterfaceDef {
    /// The interface's name.
    pub name: Ident,
    /// The methods, without bodies.
    pub methods: Vec<Function>,
    /// The whole definition.
    pub span: Span,
}

/// The value of a declaration.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Initializer {
    /// `= expr`
    Expr(Expr),
    /// `= { a, b, ... }`
    List(Vec<Initializer>, Span),
    /// `= sampler_state { Name = value; ... }`, or the D3D10 form
    /// `SamplerState s { Name = value; ... };`, also for `BlendState` and the other
    /// state objects.
    SamplerState(Vec<StateAssignment>, Span),
}

/// One `Name = value;` line in a `sampler_state` block.
#[derive(Debug, Clone, PartialEq)]
pub struct StateAssignment {
    /// The state, for example `MinFilter`.
    pub name: Ident,
    /// The index in `BlendEnable[1] = TRUE;`.
    pub index: Option<Expr>,
    /// The value. A texture reference `<tex>` or `(tex)` is an identifier expression,
    /// `{0, 0}` is a `Comma`, `compile vs_3_0 f()` is the call `compile(vs_3_0, f())`
    /// and `asm { ... }` is the identifier `asm` with the span of the block.
    pub value: Expr,
    /// The whole line.
    pub span: Span,
}

/// An attribute in `[]` or `[[]]`, for example `[unroll]`, `[numthreads(8, 8, 1)]`
/// or `[[vk::binding(0, 1)]]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Attribute {
    /// The attribute's name. A qualified name keeps its `::`, for example `vk::binding`.
    pub name: Ident,
    /// Its arguments, if it has parentheses.
    pub args: Vec<Expr>,
    /// The whole attribute, with the brackets when it is alone in them. In
    /// `[[a, b]]`, each span covers only the name and the arguments.
    pub span: Span,
}

/// A function.
#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    /// The parameters of `template<...>` before the function.
    pub template: Vec<TemplateParam>,
    /// The arguments of a template specialization, for example `float` in
    /// `template<> float f<float>(float x)` or `template<> float S<float>::f()`; `None`
    /// for all else. A function can leave them out.
    pub specialization: Option<Vec<TypeArg>>,
    /// Attributes before the function.
    pub attributes: Vec<Attribute>,
    /// Keywords before the return type.
    pub modifiers: Vec<Modifier>,
    /// The return type.
    pub return_type: TypeRef,
    /// The function's name: `f`, `operator+`, or `S::f` for a method that is defined
    /// outside of its struct, also for `S<T>::f` of a struct template.
    pub name: Ident,
    /// The parameters.
    pub params: Vec<Param>,
    /// The semantic or register of the return value.
    pub return_bindings: Bindings,
    /// The body; `None` for a declaration that ends in `;`.
    pub body: Option<Block>,
    /// The whole function.
    pub span: Span,
}

/// A function parameter.
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    /// Attributes before the parameter, for example `[[vk::location(0)]]`.
    pub attributes: Vec<Attribute>,
    /// Keywords such as `in`, `out`, `inout` and `uniform`.
    pub modifiers: Vec<Modifier>,
    /// The type.
    pub ty: TypeRef,
    /// The name. HLSL lets a declaration leave it out.
    pub name: Option<Ident>,
    /// One entry for each `[...]`.
    pub array: Vec<Option<Expr>>,
    /// Semantic and register.
    pub bindings: Bindings,
    /// The default value after `=`.
    pub default: Option<Expr>,
    /// The whole parameter.
    pub span: Span,
}

/// `struct Name : Base { members };` or `class Name : Base, Interface { members };`
#[derive(Debug, Clone, PartialEq)]
pub struct StructDef {
    /// The parameters of `template<...>` before the struct.
    pub template: Vec<TemplateParam>,
    /// The arguments of a template specialization, for example `float` in
    /// `template<> struct S<float> { ... };`; `None` for all else.
    pub specialization: Option<Vec<TypeArg>>,
    /// Attributes after `struct`, for example `[raypayload]`.
    pub attributes: Vec<Attribute>,
    /// The struct's name. A struct without one has a name such as `<unnamed struct 1>`,
    /// and its variables have a type with this name.
    pub name: Ident,
    /// The base struct and the interfaces after `:`.
    pub bases: Vec<TypeRef>,
    /// The fields, as declarations.
    pub fields: Vec<VarDecl>,
    /// The member functions, with their bodies.
    pub methods: Vec<Function>,
    /// The structs, enums, typedefs and static assertions inside, in source order.
    pub nested: Vec<Item>,
    /// The whole definition.
    pub span: Span,
}

/// `typedef T name;` or `using name = T;`
#[derive(Debug, Clone, PartialEq)]
pub struct Typedef {
    /// The parameters of `template<...>` before `using`.
    pub template: Vec<TemplateParam>,
    /// Modifiers such as `const`.
    pub modifiers: Vec<Modifier>,
    /// The type that gets the new name.
    pub ty: TypeRef,
    /// The new names, with their array sizes.
    pub names: Vec<(Ident, Vec<Option<Expr>>)>,
    /// The whole typedef.
    pub span: Span,
}

/// `enum Name : Type { A, B = 2 };`, or `enum class Name { ... };`.
#[derive(Debug, Clone, PartialEq)]
pub struct EnumDef {
    /// `enum class`: the enumerators are written `Name::A`, not `A`.
    pub scoped: bool,
    /// The enum's name; `None` for `enum { ... }`.
    pub name: Option<Ident>,
    /// The underlying type after `:`.
    pub base: Option<TypeRef>,
    /// The enumerators in source order.
    pub enumerators: Vec<Enumerator>,
    /// The whole definition.
    pub span: Span,
}

/// One name in an enum, with its value.
#[derive(Debug, Clone, PartialEq)]
pub struct Enumerator {
    /// The name.
    pub name: Ident,
    /// The constant after `=`.
    pub value: Option<Expr>,
    /// The name and the value.
    pub span: Span,
}

/// The kind of a buffer block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BufferKind {
    /// `cbuffer`
    Constant,
    /// `tbuffer`
    Texture,
}

/// `cbuffer Name : register(b0) { members };`
#[derive(Debug, Clone, PartialEq)]
pub struct BufferBlock {
    /// Attributes before the block, for example `[[vk::push_constant]]`.
    pub attributes: Vec<Attribute>,
    /// `cbuffer` or `tbuffer`.
    pub kind: BufferKind,
    /// The block's name.
    pub name: Ident,
    /// The register binding.
    pub bindings: Bindings,
    /// The members.
    pub members: Vec<VarDecl>,
    /// The types, `static` variables, functions and buffers in it. They are ordinary
    /// global declarations.
    pub nested: Vec<Item>,
    /// The whole block.
    pub span: Span,
}

/// A block of statements in `{}`.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// The statements.
    pub stmts: Vec<Stmt>,
    /// The block, with the braces.
    pub span: Span,
}

/// A statement, with the attributes written before it.
#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    /// Attributes such as `[unroll]` or `[branch]`.
    pub attributes: Vec<Attribute>,
    /// What the statement does.
    pub kind: StmtKind,
    /// The whole statement.
    pub span: Span,
}

/// The kinds of statements.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum StmtKind {
    /// `;`
    Empty,
    /// A local declaration.
    Var(VarDecl),
    /// An expression and `;`.
    Expr(Expr),
    /// `{ ... }`
    Block(Block),
    /// `if (cond) then else otherwise`
    If {
        /// The condition.
        cond: Expr,
        /// The statement for a true condition.
        then: Box<Stmt>,
        /// The statement after `else`.
        otherwise: Option<Box<Stmt>>,
    },
    /// More than 16 tests in a row, `if (a) x else if (b) y ... else z`. A list does not
    /// nest, so its length has no limit.
    IfChain {
        /// Each condition with its statement.
        arms: Vec<(Expr, Stmt)>,
        /// The statement after the last `else`.
        otherwise: Option<Box<Stmt>>,
    },
    /// `for (init; cond; step) body`
    For {
        /// The first part: a declaration or an expression.
        init: Option<Box<Stmt>>,
        /// The condition.
        cond: Option<Expr>,
        /// The expression after each pass.
        step: Option<Expr>,
        /// The loop body.
        body: Box<Stmt>,
    },
    /// `while (cond) body`
    While {
        /// The condition.
        cond: Expr,
        /// The loop body.
        body: Box<Stmt>,
    },
    /// `do body while (cond);`
    DoWhile {
        /// The loop body.
        body: Box<Stmt>,
        /// The condition.
        cond: Expr,
    },
    /// `switch (value) { cases }`
    Switch {
        /// The value to compare.
        value: Expr,
        /// The cases in order.
        cases: Vec<SwitchCase>,
    },
    /// `break;`
    Break,
    /// `continue;`
    Continue,
    /// `discard;`
    Discard,
    /// `return;` or `return value;`
    Return(Option<Expr>),
    /// A local enum.
    Enum(EnumDef),
    /// A local struct, with the variables declared after it.
    Struct {
        /// The definition.
        def: Box<StructDef>,
        /// The variables in `struct S { ... } a, b;`.
        vars: Option<VarDecl>,
    },
    /// A local `using namespace N;` or `using N::x;`.
    Using(Using),
    /// A local `_Static_assert`.
    StaticAssert(StaticAssert),
    /// A local typedef.
    Typedef(Typedef),
}

/// One `case`/`default` label group and its statements.
#[derive(Debug, Clone, PartialEq)]
pub struct SwitchCase {
    /// The labels; `None` is `default`.
    pub labels: Vec<Option<Expr>>,
    /// The statements after the labels.
    pub stmts: Vec<Stmt>,
    /// The labels and statements.
    pub span: Span,
}

/// An expression.
#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    /// What the expression is.
    pub kind: ExprKind,
    /// The whole expression.
    pub span: Span,
}

/// A literal value. The text keeps the suffix, for example `1.5f` or `2u`.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Literal {
    /// An integer literal.
    Int(String),
    /// A floating-point literal.
    Float(String),
    /// `true` or `false`.
    Bool(bool),
    /// A string literal, with its quotes.
    Str(String),
}

/// Prefix operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
#[non_exhaustive]
pub enum UnaryOp {
    Neg,
    Plus,
    Not,
    BitNot,
    PreInc,
    PreDec,
    PostInc,
    PostDec,
}

/// Binary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
#[non_exhaustive]
pub enum BinaryOp {
    Mul,
    Div,
    Rem,
    Add,
    Sub,
    Shl,
    Shr,
    Lt,
    Gt,
    Le,
    Ge,
    Eq,
    Ne,
    BitAnd,
    BitXor,
    BitOr,
    And,
    Or,
}

/// The kinds of expressions.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ExprKind {
    /// A literal.
    Literal(Literal),
    /// A name. A qualified name keeps its `::`, for example `N::f`, `E::A` or `::x`.
    Ident(String),
    /// A prefix or postfix operator.
    Unary(UnaryOp, Box<Expr>),
    /// A binary operator.
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    /// More than 16 binary operators in a row, `((a + b) - c) * d ...`: the first operand,
    /// then each operator with its right operand. A list does not nest, so its length has
    /// no limit.
    Chain(Box<Expr>, Vec<(BinaryOp, Expr)>),
    /// `target = value`, or a compound form such as `+=` with its operator.
    Assign(Option<BinaryOp>, Box<Expr>, Box<Expr>),
    /// More than 16 assignments in a row, `a = b += c ... = value`: each target with its
    /// operator, then the value.
    AssignChain(Vec<(Expr, Option<BinaryOp>)>, Box<Expr>),
    /// `cond ? a : b`
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    /// More than 16 conditions in a row, `a ? x : b ? y ... : z`: each condition with its
    /// value, then the last value.
    TernaryChain(Vec<(Expr, Expr)>, Box<Expr>),
    /// `a, b`
    Comma(Vec<Expr>),
    /// A call of a function or method: `f(x)` or `tex.Sample(s, uv)`.
    Call(Box<Expr>, Vec<Expr>),
    /// A name with template arguments, before the `(` of a call: `f<int>` or
    /// `buffer.Load<float4>`. `S<int>::x` is the member `x` of the name `S<int>`.
    Specialize(Box<Expr>, Vec<TypeArg>),
    /// A constructor: `float4(a, b)`.
    Construct(Box<TypeRef>, Vec<Expr>),
    /// `(type)value`, or `(type[2])value` with the array sizes.
    Cast(Box<TypeRef>, Vec<Expr>, Box<Expr>),
    /// `sizeof(type)`, with the array sizes of the type.
    SizeOfType(Box<TypeRef>, Vec<Expr>),
    /// `sizeof value`. The value is not computed.
    SizeOf(Box<Expr>),
    /// `value.name`, which includes swizzles.
    Member(Box<Expr>, Ident),
    /// `value[index]`
    Index(Box<Expr>, Box<Expr>),
}
