//! Expressions: types, HLSL's implicit conversions, places and side effects.
//!
//! A side effect inside an expression (an assignment, `++`, a call with `out`
//! arguments) becomes a statement before the current statement. HLSL evaluates
//! every operand of `&&`, `||` and `?:`, so this keeps the meaning. Operands and
//! arguments are evaluated from left to right, and the indexes of `a[i][j]` from
//! right to left, as fxc does: `settle` keeps a value that a later operand changes.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use wgslift_syntax::ast::{self, BinaryOp as AstBinary, ExprKind as K, UnaryOp as AstUnary};
use wgslift_syntax::{Diagnostic, FileId, Span};

use super::bitfields::BitField;
use super::lowerer::{IntrinsicArg, Lowered, Lowerer};
use super::scope::{enumerator, qualify, unqualified};
use super::{
    Analyzer, R, Reported, element, fold, has_call, intrinsic_out_args, intrinsics, is_const_expr,
    is_resource, visit_block, visit_expr, zero,
};
use crate::ir::{
    Access, Arg, BinaryOp, Block, Expr, ExprKind, Global, Literal, Module, Param, ParamDir, Place,
    Root, Space, Stmt, UnaryOp,
};
use crate::lower::layout::{Layout, Rule};
use crate::types::{
    BufferKind, Precision, Resource, SamplerDim, Scalar, TextureShape, Type, round_up,
};
use crate::{Dialect, Stage};

const COMPUTED_PICK: &str = "a computed index of a swizzle that is written is not supported";

/// An assignment target with its type. A swizzle of more than one component is
/// stored one component at a time.
#[derive(Debug, Clone)]
pub(crate) struct Target {
    pub place: Place,
    /// The type of the place, before the swizzle.
    pub ty: Type,
    /// The components of a vector or matrix place that the target names.
    pub swizzle: Option<Vec<Component>>,
    /// The bit field in a place of the type `uint`.
    pub bits: Option<Rc<BitField>>,
}

/// One component of a vector, or of a row of a matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Component {
    row: Option<u8>,
    index: u8,
}

impl Component {
    fn read(self, value: Expr) -> Expr {
        match self.row {
            Some(row) => value.row(row).swizzle(vec![self.index]),
            None => value.swizzle(vec![self.index]),
        }
    }

    /// The place of this component in a place of type `ty`.
    fn of(self, place: &Place, ty: &Type) -> Place {
        let mut place = place.clone();
        if let Some(row) = self.row {
            place.path.push(Access::Index(Expr::int(i32::from(row))));
        }
        // The rows of a matrix with one column are scalars.
        if !matches!(ty, Type::Matrix { cols: 1, .. }) {
            place.path.push(Access::Component(self.index));
        }
        place
    }
}

/// Each call computes the default values again, and they can call functions that have
/// default values.
const MAX_DEFAULT_VALUES: usize = 16384;

/// A value of type `to` from its scalar components, in HLSL order.
pub(crate) fn from_scalars(parts: Vec<Expr>, to: &Type) -> Expr {
    match to {
        Type::Matrix { cols, .. } if !to.is_wgsl_matrix() => {
            let row = to.element().expect("a matrix has rows");
            let rows = parts.chunks(usize::from(*cols));
            let rows = rows.map(|r| from_scalars(r.to_vec(), &row)).collect();
            Expr::construct(rows, to.clone())
        }
        Type::Scalar(_) => parts.into_iter().next().expect("one component"),
        _ => Expr::construct(parts, to.clone()),
    }
}

impl Target {
    /// The type of the target, after the swizzle.
    pub fn value_type(&self) -> Type {
        if let Some(bits) = &self.bits {
            return bits.ty.clone();
        }
        match (&self.swizzle, &self.ty) {
            (Some(s), ty) => Type::vector(ty.scalar().unwrap_or(Scalar::Float), s.len() as u8),
            (None, ty) => ty.clone(),
        }
    }

    fn indexes(&mut self) -> impl DoubleEndedIterator<Item = &mut Expr> {
        self.place.path.iter_mut().filter_map(|a| match a {
            Access::Index(i) => Some(i),
            _ => None,
        })
    }
}

/// An argument of a user call, lowered.
enum CallArg {
    Value(Expr),
    Place(Target),
}

impl CallArg {
    fn ty(&self) -> Type {
        match self {
            CallArg::Value(v) => v.ty.clone(),
            CallArg::Place(t) => t.value_type(),
        }
    }
}

/// The place of an `out` or `inout` argument, and the local that the call gets for it.
struct Output {
    target: Target,
    tmp: usize,
    /// The local gets its value after all arguments, and not in their row.
    late: bool,
    span: Span,
}

/// The variables that code reads and writes, through its calls too.
#[derive(Debug, Clone, Default)]
pub(crate) struct Effects {
    reads: HashSet<Root>,
    writes: HashSet<Root>,
    /// The parameters whose resource the function writes.
    written_params: HashSet<usize>,
    /// It can discard the fragment.
    discards: bool,
    /// It calls a function whose body is not analyzed yet.
    unknown: bool,
}

impl Effects {
    /// The effects of a function whose body is not analyzed yet.
    pub fn unknown() -> Effects {
        Effects {
            unknown: true,
            ..Effects::default()
        }
    }

    pub fn of_body(stmts: &[Stmt], module: &Module, functions: &[Effects]) -> Effects {
        let mut effects = Effects::default();
        effects.add_block(stmts, module, functions);
        effects
    }

    /// Leaves the effects on globals and on the resources in `params`, for the callers of
    /// a function.
    pub fn keep_globals(&mut self, params: &[Param]) {
        let written = |p: &Param| self.writes.contains(&Root::Local(p.local));
        let written = params.iter().enumerate().filter(|(_, p)| written(p));
        self.written_params = written.map(|(i, _)| i).collect();
        self.reads.retain(|r| matches!(r, Root::Global(_)));
        self.writes.retain(|r| matches!(r, Root::Global(_)));
    }

    /// Adds every writable resource among the globals to the uses of a local that can be
    /// another name for one, which `names` tells.
    pub fn widen(&mut self, module: &Module, names: impl Fn(usize) -> bool) {
        for set in [&mut self.reads, &mut self.writes] {
            if (set.iter()).any(|r| matches!(r, Root::Local(id) if names(*id))) {
                set.extend(writable_globals(module));
            }
        }
    }

    fn add_block(&mut self, stmts: &[Stmt], module: &Module, functions: &[Effects]) {
        let mut roots = Vec::new();
        visit_block(
            stmts,
            &mut |e| self.add_node(e, module, functions),
            &mut |root| roots.push(root),
        );
        self.writes.extend(roots);
        self.discards |= has_discard(stmts);
    }

    /// Adds what runs after `self`.
    fn add(&mut self, other: Effects) {
        self.reads.extend(other.reads);
        self.writes.extend(other.writes);
        self.discards |= other.discards;
        self.unknown |= other.unknown;
    }

    pub fn of_value(value: &Expr, module: &Module, functions: &[Effects]) -> Effects {
        let mut effects = Effects::default();
        visit_expr(value, &mut |e| effects.add_node(e, module, functions));
        effects
    }

    /// Adds the effects of an atomic operation, a barrier or a subgroup function.
    fn add_builtin(&mut self, name: &str, args: &[Expr], module: &Module) {
        if name.ends_with("Barrier") {
            // The writes of the other threads become visible.
            let shared = |g: &usize| is_shared(&module.globals[*g]);
            let globals = (0..module.globals.len()).filter(shared);
            self.writes.extend(globals.map(Root::Global));
        } else if name.starts_with("subgroup") || name.starts_with("quad") {
            // The result depends on the threads that run it.
            self.unknown = true;
        } else if (name.starts_with("atomic") || name == "compareExchange")
            && let Some(ExprKind::Address(part)) = args.first().map(|a| &a.kind)
        {
            self.writes.extend(path_root(part));
        }
    }

    /// The code does more than compute its value.
    pub fn changes(&self) -> bool {
        self.unknown || self.discards || !self.writes.is_empty()
    }

    pub fn reads_global(&self, global: usize) -> bool {
        self.unknown || self.reads.contains(&Root::Global(global))
    }

    /// Adds what the expression `e` does itself, without its operands.
    fn add_node(&mut self, e: &Expr, module: &Module, functions: &[Effects]) {
        match &e.kind {
            ExprKind::Var(root @ Root::Local(_)) => {
                self.reads.insert(*root);
            }
            ExprKind::Var(root @ Root::Global(g))
                if module.globals[*g].space == Space::Private || is_shared(&module.globals[*g]) =>
            {
                self.reads.insert(*root);
            }
            ExprKind::Builtin(name, args) => self.add_builtin(name, args, module),
            ExprKind::Call(f, args) => {
                for (i, arg) in args.iter().enumerate() {
                    match arg {
                        Arg::Ref(id) => {
                            self.reads.insert(Root::Local(*id));
                            self.writes.insert(Root::Local(*id));
                        }
                        Arg::Value(v) if is_writable(&v.ty) => {
                            let callee = functions.get(*f);
                            let set = match callee.is_none_or(|c| c.written_params.contains(&i)) {
                                true => &mut self.writes,
                                false => &mut self.reads,
                            };
                            match path_root(v) {
                                Some(root) => drop(set.insert(root)),
                                None => set.extend(writable_globals(module)),
                            }
                        }
                        Arg::Value(_) => {}
                    }
                }
                match functions.get(*f) {
                    Some(callee) => {
                        self.reads.extend(&callee.reads);
                        self.writes.extend(&callee.writes);
                        self.discards |= callee.discards;
                        self.unknown |= callee.unknown;
                    }
                    None => self.unknown = true,
                }
            }
            _ => {}
        }
    }

    /// Running `self` after `later` instead of before it can give another result.
    fn conflicts(&self, later: &Effects) -> bool {
        let global = |e: &Effects| {
            let any = |set: &HashSet<Root>| set.iter().any(|r| matches!(r, Root::Global(_)));
            e.unknown || any(&e.reads) || any(&e.writes)
        };
        self.shares(later) || (self.unknown && global(later)) || (later.unknown && global(self))
    }

    /// One of the two writes a variable that the other one uses.
    fn shares(&self, other: &Effects) -> bool {
        !self.reads.is_disjoint(&other.writes)
            || !self.writes.is_disjoint(&other.writes)
            || !self.writes.is_disjoint(&other.reads)
    }
}

/// The arguments of a method that is called on the object of the current one.
fn with_this(args: &[ast::Expr], span: Span) -> Vec<ast::Expr> {
    let this = ast::Expr {
        kind: K::Ident("this".to_string()),
        span,
    };
    std::iter::once(this).chain(args.iter().cloned()).collect()
}

/// The functions and the function templates that a call can mean.
#[derive(Default)]
struct Overloads<'e> {
    functions: Vec<usize>,
    templates: Vec<usize>,
    /// The arguments that the call gives to a template.
    targs: &'e [ast::TypeArg],
}

impl Overloads<'_> {
    fn is_empty(&self) -> bool {
        self.functions.is_empty() && self.templates.is_empty()
    }
}

fn is_old(root: &Root, first_new: usize) -> bool {
    !matches!(root, Root::Local(id) if *id >= first_new)
}

/// Memory that other threads can write too.
fn is_shared(global: &Global) -> bool {
    match super::element(&global.ty).resource() {
        Some(Resource::Buffer { writable, .. }) => *writable,
        Some(Resource::Texture(t)) => t.writable(),
        Some(Resource::Sampler { .. }) => false,
        None => global.space == Space::Workgroup,
    }
}

/// An operand with the statements before it, and whether it does more than give its
/// value.
struct Branch {
    value: Expr,
    pre: Block,
    effects: bool,
}

/// The most levels of a long row in one IR expression. A walk over an expression uses
/// the stack for each level.
const CHAIN_PART: usize = 64;

/// The levels of an expression.
fn levels(e: &Expr) -> usize {
    let mut below = 0;
    super::children(e, &mut |x| below = below.max(levels(x)));
    below + 1
}

/// A number without a type suffix.
#[derive(Clone, Copy)]
pub(super) enum Number {
    Bool(bool),
    Int(i64),
    Float(f64),
}

/// The value of an integer literal without its suffix.
fn parse_int(digits: &str) -> Option<u64> {
    let hex = digits.strip_prefix("0x").or(digits.strip_prefix("0X"));
    match (hex, digits.strip_prefix('0')) {
        (Some(hex), _) => u64::from_str_radix(hex, 16).ok(),
        (None, Some(octal)) if !octal.is_empty() => u64::from_str_radix(octal, 8).ok(),
        _ => digits.parse().ok(),
    }
}

/// A hexadecimal or octal literal.
fn has_radix(text: &str) -> bool {
    text.len() > 1 && text.starts_with('0')
}

/// `1 argument`, `2 arguments`
pub(super) fn arguments(count: usize) -> String {
    format!("{count} argument{}", if count == 1 { "" } else { "s" })
}

/// The value of a void call: it has no use.
pub(crate) fn void() -> Expr {
    zero(&Type::Void)
}

fn has_discard(block: &[Stmt]) -> bool {
    block.iter().any(|s| match s {
        Stmt::Discard => true,
        Stmt::If(_, a, b) => has_discard(a) || has_discard(b),
        Stmt::Loop {
            body, continuing, ..
        } => has_discard(body) || has_discard(continuing),
        Stmt::Switch(_, cases) => cases.iter().any(|(_, b)| has_discard(b)),
        Stmt::Block(b) => has_discard(b),
        _ => false,
    })
}

/// HLSL's name of a type, for messages.
pub(crate) fn type_name(ty: &Type) -> String {
    match ty {
        Type::Void => "void".into(),
        Type::Scalar(s) => s.hlsl().into(),
        Type::Vector(s, n) => format!("{}{n}", s.hlsl()),
        Type::Matrix {
            scalar: s,
            rows,
            cols,
        } => format!("{}{rows}x{cols}", s.hlsl()),
        Type::Array(t, n) => format!("{}[{n}]", type_name(t)),
        Type::Struct(_) => "a struct".into(),
        Type::Sampler(dim) => dim.name().into(),
        Type::Resource(r) => resource_name(r),
        Type::Atomic(s) => s.hlsl().into(),
    }
}

fn resource_name(r: &Resource) -> String {
    let rw = |writable| if writable { "RW" } else { "" };
    match r {
        Resource::Sampler { comparison: false } => "SamplerState".into(),
        Resource::Sampler { comparison: true } => "SamplerComparisonState".into(),
        Resource::Texture(t) => {
            let shape = match t.shape {
                TextureShape::D1 => "1D",
                TextureShape::D2 => "2D",
                TextureShape::D3 => "3D",
                TextureShape::Cube => "Cube",
            };
            let samples = if t.multisampled { "MS" } else { "" };
            let array = if t.array { "Array" } else { "" };
            let texel = type_name(&t.texel);
            format!(
                "{}Texture{shape}{samples}{array}<{texel}>",
                rw(t.writable())
            )
        }
        Resource::Buffer {
            kind,
            element,
            writable,
            ..
        } => {
            let rw = rw(*writable);
            match kind {
                BufferKind::Structured => format!("{rw}StructuredBuffer<{}>", type_name(element)),
                BufferKind::Typed => format!("{rw}Buffer<{}>", type_name(element)),
                BufferKind::Bytes => format!("{rw}ByteAddressBuffer"),
            }
        }
    }
}

/// The components that a swizzle names: `xyzw` or `rgba`, not mixed.
fn parse_swizzle(name: &str) -> Option<Vec<u8>> {
    if name.is_empty() || name.len() > 4 {
        return None;
    }
    for set in ["xyzw", "rgba"] {
        let comps: Option<Vec<u8>> = name.chars().map(|c| set.find(c).map(|i| i as u8)).collect();
        if comps.is_some() {
            return comps;
        }
    }
    None
}

/// The elements a matrix member such as `_m01` or `_12_21` names, as (row, col).
fn parse_matrix_member(name: &str) -> Option<Vec<(u8, u8)>> {
    let mut out = Vec::new();
    let mut rest = name;
    // One name counts the elements from 0 or from 1, not both.
    if name.contains("_m") && name.split('_').skip(1).any(|part| !part.starts_with('m')) {
        return None;
    }
    while !rest.is_empty() {
        let (zero_based, tail) = if let Some(t) = rest.strip_prefix("_m") {
            (true, t)
        } else {
            (false, rest.strip_prefix('_')?)
        };
        let b = tail.as_bytes();
        if b.len() < 2 || !b[0].is_ascii_digit() || !b[1].is_ascii_digit() {
            return None;
        }
        let (r, c) = (b[0] - b'0', b[1] - b'0');
        let (r, c) = if zero_based {
            (r, c)
        } else {
            (r.checked_sub(1)?, c.checked_sub(1)?)
        };
        out.push((r, c));
        rest = &tail[2..];
    }
    (!out.is_empty() && out.len() <= 4).then_some(out)
}

/// The elements that the member `name` of a matrix names.
fn matrix_elements(name: &str, rows: u8, cols: u8) -> Option<Vec<Component>> {
    let elements = parse_matrix_member(name)?;
    let inside = elements.iter().all(|&(r, c)| r < rows && c < cols);
    inside.then(|| {
        let component = |(row, index)| Component {
            row: Some(row),
            index,
        };
        elements.into_iter().map(component).collect()
    })
}

fn distinct<T: PartialEq>(items: &[T]) -> bool {
    (1..items.len()).all(|i| !items[..i].contains(&items[i]))
}

/// The number of scalar components of a numeric type.
fn components(ty: &Type) -> Option<u32> {
    match ty {
        Type::Scalar(_) => Some(1),
        Type::Vector(_, n) => Some(u32::from(*n)),
        Type::Matrix { rows, cols, .. } => Some(u32::from(rows * cols)),
        _ => None,
    }
}

/// The shape of a numeric type, without its component type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Scalar,
    Vector(u8),
    Matrix(u8, u8),
}

fn shape(ty: &Type) -> Option<Shape> {
    match ty {
        Type::Scalar(_) => Some(Shape::Scalar),
        Type::Vector(_, n) => Some(Shape::Vector(*n)),
        Type::Matrix { rows, cols, .. } => Some(Shape::Matrix(*rows, *cols)),
        _ => None,
    }
}

impl Shape {
    fn size(self) -> u8 {
        match self {
            Shape::Scalar => 1,
            Shape::Vector(n) => n,
            Shape::Matrix(rows, cols) => rows * cols,
        }
    }

    /// A value of this shape converts to `to`, which has fewer components or as many. One
    /// component fills every shape.
    fn converts(self, to: Shape) -> bool {
        match (self, to) {
            _ if self.size() == 1 || to.size() == 1 => true,
            (Shape::Vector(n), Shape::Vector(m)) => m <= n,
            (Shape::Matrix(r1, c1), Shape::Matrix(r2, c2)) => r2 <= r1 && c2 <= c1,
            (Shape::Vector(n), Shape::Matrix(r, c)) => {
                r * c == n || (r == 1 || c == 1) && r * c <= n
            }
            (Shape::Matrix(r, c), Shape::Vector(n)) => {
                r * c == n || (r == 1 || c == 1) && n <= r * c
            }
            _ => false,
        }
    }
}

fn with_shape(scalar: Scalar, shape: Shape) -> Type {
    match shape {
        Shape::Scalar => Type::Scalar(scalar),
        Shape::Vector(n) => Type::Vector(scalar, n),
        Shape::Matrix(rows, cols) => Type::Matrix { scalar, rows, cols },
    }
}

/// The conversions that a call needs, by kind, from the worst kind to the best: lost
/// components, an int to a float or a bool to a number, a loss of precision or a float
/// to an int, an int to an uint, an uint to an int, a gain of precision, and a repeated
/// scalar. As in fxc and dxc, the best overload is the one with the lowest sum over all
/// arguments.
type Cost = [u32; 7];

/// The cost of passing `arg` to a parameter of type `param`, or `None` when it does not
/// convert. `literal` is the type of a plain number, which fits several types.
fn conversion_cost(arg: &Type, param: &Type, literal: Option<Scalar>) -> Option<Cost> {
    let mut cost = Cost::default();
    if arg == param {
        return Some(cost);
    }
    if *arg == Type::Sampler(SamplerDim::Any) {
        return is_sampler(param).then_some(cost);
    }
    let (from, into) = (shape(arg)?, shape(param)?);
    if !from.converts(into) {
        return None;
    }
    let to = param.scalar()?;
    if !converts_implicitly(arg.scalar()?, to) {
        return None;
    }
    cost = match literal {
        Some(from) => literal_cost(from, to),
        None => scalar_cost(arg.scalar()?, to),
    };
    match from.size().cmp(&into.size()) {
        Ordering::Less => cost[6] = 1,
        Ordering::Equal => {}
        Ordering::Greater => cost[0] = 1,
    }
    Some(cost)
}

/// The cost of a conversion between two scalar types, as measured with dxc. The order in
/// fxc differs only for a bool to a `half`.
fn scalar_cost(from: Scalar, to: Scalar) -> Cost {
    use Scalar::{Bool, Float, Half, Int, Int16, Min12Int, Min16Int, Min16Uint, Uint};
    const TO_FLOAT: Cost = [0, 1, 0, 0, 0, 0, 0];
    const LOSS: Cost = [0, 0, 1, 0, 0, 0, 0];
    const TO_UINT: Cost = [0, 0, 0, 1, 0, 0, 0];
    const TO_INT: Cost = [0, 0, 0, 0, 1, 0, 0];
    const GAIN: Cost = [0, 0, 0, 0, 0, 1, 0];
    let minimum = |s: Scalar| s.rank() < Half.rank();
    let gains = to.rank() > from.rank();
    let loses = to.rank() < from.rank();
    match (from.base(), to.base()) {
        _ if from == to => Cost::default(),
        _ if matches!(from, Scalar::Enum(_)) => TO_FLOAT,
        (Bool, _) => TO_FLOAT,
        (_, Bool) => LOSS,
        (Float, Float) if to == Half && minimum(from) => plus(LOSS, GAIN),
        (Float, Float) if gains => GAIN,
        (Float, _) if from == Half => plus(LOSS, GAIN),
        (Float, _) => LOSS,
        (_, Float) if to == Half => plus(TO_FLOAT, LOSS),
        (_, Float) => TO_FLOAT,
        (Int, to_base) if matches!(from, Min16Int | Min12Int) => match gains {
            true if to_base == Int && to != Int16 => GAIN,
            false if to == Min12Int => LOSS,
            _ => TO_FLOAT,
        },
        _ if gains && (from.base() == to.base() || to.base() == Uint) => GAIN,
        (Uint, Int) if gains => plus(TO_INT, GAIN),
        (Uint, Int) if !loses && from != Min16Uint => TO_INT,
        (Int, Uint) if loses => plus(LOSS, TO_UINT),
        (Int, Uint) => TO_UINT,
        _ => LOSS,
    }
}

/// How the source writes `op`.
fn symbol(op: AstBinary) -> &'static str {
    match op {
        AstBinary::Mul => "*",
        AstBinary::Div => "/",
        AstBinary::Rem => "%",
        AstBinary::Add => "+",
        AstBinary::Sub => "-",
        AstBinary::Shl => "<<",
        AstBinary::Shr => ">>",
        AstBinary::Lt => "<",
        AstBinary::Gt => ">",
        AstBinary::Le => "<=",
        AstBinary::Ge => ">=",
        AstBinary::Eq => "==",
        AstBinary::Ne => "!=",
        AstBinary::BitAnd => "&",
        AstBinary::BitXor => "^",
        AstBinary::BitOr => "|",
        AstBinary::And => "&&",
        AstBinary::Or => "||",
        _ => "?",
    }
}

/// Nothing converts to an enum, and a scoped enum to nothing, without a cast.
fn converts_implicitly(from: Scalar, to: Scalar) -> bool {
    let scoped = matches!(from, Scalar::Enum(e) if e.scoped);
    from == to || !scoped && !matches!(to, Scalar::Enum(_))
}

/// The cost of passing a plain number, such as `1` or `1.0`.
fn literal_cost(from: Scalar, to: Scalar) -> Cost {
    let exact = !matches!(to.rank(), 1 | 2);
    match (from, to.base()) {
        (_, Scalar::Bool) => [0, 0, 1, 0, 0, 0, 0],
        (Scalar::Float, Scalar::Int | Scalar::Uint) => [0, 0, 1, 0, 0, 0, 0],
        (Scalar::Float, _) | (_, Scalar::Int | Scalar::Uint) if exact => Cost::default(),
        _ => [0, 1, 0, 0, 0, 0, 0],
    }
}

fn is_sampler(ty: &Type) -> bool {
    match ty {
        Type::Sampler(_) => true,
        Type::Resource(r) => matches!(**r, Resource::Sampler { .. }),
        _ => false,
    }
}

/// The sum of two costs.
fn plus(a: Cost, b: Cost) -> Cost {
    std::array::from_fn(|i| a[i] + b[i])
}

/// The common shape of two operands: one component takes the other shape, and the larger
/// operand converts to the smaller one. A vector goes before a matrix of its size.
fn common_shape(a: Shape, b: Shape) -> Option<Shape> {
    let (a, b) = match (a, b) {
        (_, Shape::Vector(_)) | (Shape::Matrix(..), Shape::Scalar) => (b, a),
        _ => (a, b),
    };
    match (a.size(), b.size()) {
        (1, 1) => Some(a),
        (1, _) => Some(b),
        (_, 1) => Some(a),
        _ if b.converts(a) => Some(a),
        _ => a.converts(b).then_some(b),
    }
}

/// The type of an operation on two scalars, as in fxc and dxc.
fn common_scalar(a: Scalar, b: Scalar, fxc: bool) -> Scalar {
    use Scalar::*;
    if a == b {
        return a;
    }
    let number = |s| match s {
        Enum(_) => None,
        Bool if fxc => Some(Int),
        s => Some(s),
    };
    let (a, b) = match (number(a), number(b)) {
        (Some(a), Some(b)) => (a, b),
        (Some(Bool), None) | (None, Some(Bool)) => return Int,
        (a, b) => return a.or(b).unwrap_or(Int),
    };
    let (low, high) = if a.rank() <= b.rank() { (a, b) } else { (b, a) };
    match (a.base(), b.base()) {
        _ if a == b || low == Bool => high,
        // `half` with a type of less precision, and with any integer.
        (Float, Float) if high == Half && low != Float16 => Float,
        (Float, Float) => high,
        (Float, _) if a == Half => Float,
        (_, Float) if b == Half => Float,
        (Float, _) => a,
        (_, Float) => b,
        (Uint, Uint) | (Int, Int) => high,
        _ => match high {
            Min12Int | Min16Int => Min16Uint,
            Int16 => Uint16,
            Int => Uint,
            Int64 => Uint64,
            unsigned => unsigned,
        },
    }
}

/// The indexes in a path of fields and elements.
pub(super) fn path_indexes(path: &mut Expr) -> Vec<&mut Expr> {
    let mut indexes = Vec::new();
    let mut next = Some(path);
    while let Some(e) = next {
        next = match &mut e.kind {
            ExprKind::Index(x, i) => {
                indexes.push(&mut **i);
                Some(x)
            }
            ExprKind::Field(x, _) | ExprKind::Swizzle(x, _) => Some(x),
            _ => None,
        };
    }
    indexes
}

/// A buffer or a texture that code can write, or an array of them.
fn is_writable(ty: &Type) -> bool {
    element(ty).resource().is_some_and(Resource::writable)
}

fn writable_globals(module: &Module) -> impl Iterator<Item = Root> {
    let globals = module.globals.iter().enumerate();
    let writable = globals.filter(|(_, g)| is_writable(&g.ty));
    writable.map(|(g, _)| Root::Global(g))
}

/// `e` is the result of a function or of `?:`, or a part of it.
fn from_call(e: &ast::Expr) -> bool {
    match &e.kind {
        K::Call(..) | K::Ternary(..) => true,
        K::Member(x, _) | K::Index(x, _) => from_call(x),
        _ => false,
    }
}

/// The variable at the start of the path `e`.
pub(super) fn path_root(e: &Expr) -> Option<Root> {
    match &e.kind {
        ExprKind::Var(root) => Some(*root),
        ExprKind::Field(x, _) | ExprKind::Index(x, _) => path_root(x),
        ExprKind::Builtin("counter", args) => path_root(&args[0]),
        _ => None,
    }
}

fn is_path(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Var(_) => true,
        ExprKind::Field(x, _) | ExprKind::Index(x, _) => is_path(x),
        _ => false,
    }
}

impl Analyzer<'_> {
    /// The type both operands of an arithmetic operator convert to. A bool takes part
    /// as an int.
    fn arith_type(&self, a: &Type, b: &Type) -> Option<Type> {
        let shape = common_shape(shape(a)?, shape(b)?)?;
        let scalar = match (a.scalar()?, b.scalar()?) {
            (Scalar::Enum(a), Scalar::Enum(b)) if a != b => return None,
            (Scalar::Bool, Scalar::Bool) => Scalar::Int,
            (a, b) => common_scalar(a, b, self.dialect.fxc),
        };
        Some(with_shape(scalar, shape))
    }

    // Plain numbers.

    /// The value of an expression of plain numbers. FXC and DXC compute the ones with a
    /// float in double precision, and DXC the others with 64 bits.
    pub(super) fn literal_number(&self, e: &ast::Expr) -> Option<Number> {
        use Number::{Float, Int};
        match &e.kind {
            K::Literal(ast::Literal::Float(text)) => Some(Float(text.parse().ok()?)),
            K::Literal(ast::Literal::Int(text)) if self.dialect.fxc && has_radix(text) => None,
            K::Literal(ast::Literal::Int(text)) => self.int(i64::try_from(parse_int(text)?).ok()),
            K::Unary(AstUnary::Plus, x) => self.literal_number(x),
            K::Unary(AstUnary::Neg, x) => match self.literal_number(x)? {
                Int(i) => self.int_result(i.checked_neg()),
                Float(f) => Some(Float(-f)),
                Number::Bool(_) => None,
            },
            K::Unary(AstUnary::BitNot, x) => match self.literal_number(x)? {
                Int(i) => Some(Int(!i)),
                _ => None,
            },
            K::Binary(op, a, b) => {
                let b = self.literal_number(b)?;
                self.fold_numbers(*op, self.literal_number(a)?, b)
            }
            K::Chain(first, rest) => {
                let fold = |a, (op, b): &_| self.fold_numbers(*op, a, self.literal_number(b)?);
                rest.iter().try_fold(self.literal_number(first)?, fold)
            }
            _ => None,
        }
    }

    /// An integer that a plain number can have.
    fn int(&self, value: Option<i64>) -> Option<Number> {
        let fits = |n: &i64| !self.dialect.fxc || i32::try_from(*n).is_ok();
        value.filter(fits).map(Number::Int)
    }

    /// The result of an operation. FXC computes in double precision, and gives the lowest
    /// `int` for a result out of range.
    fn int_result(&self, value: Option<i64>) -> Option<Number> {
        let lowest = Number::Int(i64::from(i32::MIN));
        self.int(value).or(self.dialect.fxc.then_some(lowest))
    }

    fn fold_numbers(&self, op: AstBinary, a: Number, b: Number) -> Option<Number> {
        use Number::{Bool, Float, Int};
        let (a, b) = match (a, b) {
            (Int(a), Int(b)) => {
                let bits = b as u32 & if self.dialect.fxc { 31 } else { 63 };
                return match op {
                    AstBinary::Add => self.int_result(a.checked_add(b)),
                    AstBinary::Sub => self.int_result(a.checked_sub(b)),
                    AstBinary::Mul => self.int_result(a.checked_mul(b)),
                    AstBinary::Div => self.int(a.checked_div(b)),
                    AstBinary::Rem => self.int(a.checked_rem(b)),
                    AstBinary::Shl => self.int(Some(a << bits)),
                    AstBinary::Shr => self.int(Some(a >> bits)),
                    AstBinary::BitAnd => self.int(Some(a & b)),
                    AstBinary::BitOr => self.int(Some(a | b)),
                    AstBinary::BitXor => self.int(Some(a ^ b)),
                    AstBinary::Lt => Some(Bool(a < b)),
                    AstBinary::Gt => Some(Bool(a > b)),
                    AstBinary::Le => Some(Bool(a <= b)),
                    AstBinary::Ge => Some(Bool(a >= b)),
                    AstBinary::Eq => Some(Bool(a == b)),
                    AstBinary::Ne => Some(Bool(a != b)),
                    _ => None,
                };
            }
            (Float(a), Float(b)) => (a, b),
            (Int(a), Float(b)) => (a as f64, b),
            (Float(a), Int(b)) => (a, b as f64),
            _ => return None,
        };
        Some(match op {
            AstBinary::Add => Float(a + b),
            AstBinary::Sub => Float(a - b),
            AstBinary::Mul => Float(a * b),
            AstBinary::Div => Float(a / b),
            AstBinary::Lt => Bool(a < b),
            AstBinary::Gt => Bool(a > b),
            AstBinary::Le => Bool(a <= b),
            AstBinary::Ge => Bool(a >= b),
            AstBinary::Eq => Bool(a == b),
            AstBinary::Ne => Bool(a != b),
            _ => return None,
        })
    }

    /// DXC computes with 64 bits before a plain integer gets its type.
    fn too_wide(&mut self, number: &str, span: Span) -> Reported {
        let message = format!("`{number}` does not fit in 32 bits");
        if self.dialect.fxc {
            return self.error(span, message);
        }
        self.unsupported(span, format!("{message}, and WGSL has no wider integers"))
    }

    /// The constant for a computed plain number.
    fn number(&mut self, value: Number, span: Span) -> R<Expr> {
        let literal = match value {
            // The sign of a computed NaN depends on the machine.
            Number::Float(f) if f.is_nan() => return Ok(Expr::float(f32::NAN)),
            Number::Float(f) => return Ok(Expr::float(f as f32)),
            Number::Bool(b) => Literal::Bool(b),
            Number::Int(n) => match (i32::try_from(n), u32::try_from(n)) {
                (Ok(n), _) => Literal::Int(n),
                (_, Ok(n)) => Literal::Uint(n),
                _ => return Err(self.too_wide(&n.to_string(), span)),
            },
        };
        let scalar = match literal {
            Literal::Bool(_) => Scalar::Bool,
            Literal::Uint(_) => Scalar::Uint,
            _ => Scalar::Int,
        };
        Ok(Expr {
            kind: ExprKind::Literal(literal),
            ty: Type::Scalar(scalar),
        })
    }

    /// The type of an expression of plain numbers, which takes the type of what it is
    /// combined with. In FXC a hexadecimal or octal number is a `uint`, and one above the
    /// range of `int` is an `int`.
    pub fn literal_type(&self, e: &ast::Expr) -> Option<Scalar> {
        use AstBinary::{And, Eq, Ge, Gt, Le, Lt, Ne, Or};
        let keeps_type = |op: &AstBinary| !matches!(op, Lt | Gt | Le | Ge | Eq | Ne | And | Or);
        let both = |a, b| Some(self.literal_type(a)?.max(self.literal_type(b)?));
        match &e.kind {
            K::Literal(ast::Literal::Float(text)) => {
                (!text.ends_with(['f', 'F', 'h', 'H', 'l', 'L'])).then_some(Scalar::Float)
            }
            K::Literal(ast::Literal::Int(text)) => {
                let typed = self.dialect.fxc && self.literal_number(e).is_none();
                (!typed && !text.ends_with(['u', 'U', 'l', 'L'])).then_some(Scalar::Int)
            }
            K::Unary(AstUnary::Plus | AstUnary::Neg | AstUnary::BitNot, x) => self.literal_type(x),
            K::Binary(op, a, b) if keeps_type(op) => both(a, b),
            K::Chain(first, rest) => rest
                .iter()
                .try_fold(self.literal_type(first)?, |ty, (op, x)| {
                    keeps_type(op).then_some(ty.max(self.literal_type(x)?))
                }),
            K::Ternary(_, a, b) => both(a, b),
            _ => None,
        }
    }

    // Building blocks.

    pub fn emit_stmt(&mut self, stmt: Stmt, span: Span) {
        if self.takes_statements(span).is_ok() {
            self.state().pre.push(stmt);
        }
    }

    pub fn takes_statements(&mut self, span: Span) -> R<()> {
        if self.in_function() {
            return Ok(());
        }
        self.needs_function = true;
        Err(self.error(span, "this is not allowed in the value of a global"))
    }

    /// Keeps `value` for more than one use: a simple value as it is, anything else
    /// in a new local.
    pub fn reuse(&mut self, value: Expr) -> Expr {
        if matches!(value.kind, ExprKind::Var(_)) {
            return value;
        }
        self.snapshot(value)
    }

    /// Keeps the current `value` in a new local, so later stores cannot change it.
    /// In the value of a global it is a new global, set before the current one.
    pub fn snapshot(&mut self, value: Expr) -> Expr {
        if matches!(value.kind, ExprKind::Literal(_)) {
            return value;
        }
        let ty = value.ty.clone();
        if !self.in_function() {
            let constant = is_const_expr(&value, &self.module.globals);
            self.needs_function |= !constant;
            let (space, init, entry_init) = if constant {
                (Space::Const, Some(value), None)
            } else {
                (Space::Private, None, Some(value))
            };
            let g = self.module.globals.len();
            let span = Span::new(FileId(0), 0, 0);
            self.module.globals.push(Global {
                init,
                entry_init,
                ..Global::new("", ty.clone(), space, span)
            });
            return Expr::var(Root::Global(g), ty);
        }
        let id = self.new_local("", ty.clone());
        self.state().pre.push(Stmt::Local {
            id,
            init: Some(value),
        });
        Expr {
            kind: ExprKind::Var(Root::Local(id)),
            ty,
        }
    }

    /// The values of operands, evaluated from left to right.
    pub fn operands(&mut self, list: &[&ast::Expr]) -> R<Vec<Expr>> {
        Ok(self.operands_with_doubts(list)?.0)
    }

    /// The operands, and the number of doubts before each one.
    fn operands_with_doubts(&mut self, list: &[&ast::Expr]) -> R<(Vec<Expr>, Vec<usize>)> {
        let (mut values, mut doubts) = (Vec::new(), Vec::new());
        for e in list {
            doubts.push(self.doubts.len());
            values.push((self.expr(e)?, self.pending_len()));
        }
        self.settle(values.iter_mut().map(|(v, mark)| (v, *mark)));
        Ok((values.into_iter().map(|(v, _)| v).collect(), doubts))
    }

    /// Drops the `doubts` in code that never runs, because it needs the constant `cond` to
    /// be `needed`.
    pub fn drop_doubts(&mut self, cond: &Expr, needed: bool, doubts: Range<usize>) {
        if doubts.is_empty() {
            return;
        }
        let Some(value) = self.value_of(cond) else {
            return;
        };
        let is_true = |c: &Literal| match *c {
            Literal::Bool(b) => b,
            Literal::Int(i) => i != 0,
            Literal::Uint(u) => u != 0,
            Literal::Float(f) => f != 0.0,
        };
        if value.iter().all(|c| is_true(c) != needed) {
            self.doubts.drain(doubts);
        }
    }

    /// The arguments of a method of a resource.
    pub fn arguments(&mut self, args: &[ast::Expr], span: Span) -> R<Vec<Expr>> {
        let start = self.pending_len();
        let mut values = Vec::new();
        for e in args {
            values.push((self.expr(e)?, self.pending_len()));
        }
        let parts = values.iter().map(|(v, mark)| (vec![v], *mark));
        self.warn_order(start, parts.collect(), span);
        self.settle(values.iter_mut().map(|(v, mark)| (v, *mark)));
        Ok(values.into_iter().map(|(v, _)| v).collect())
    }

    /// Warns when the values of the arguments depend on the order in which they run: the
    /// outputs of dxc for DXIL and SPIR-V differ then. Each argument has its values and the
    /// number of pending statements after it.
    pub fn warn_order(&mut self, start: usize, args: Vec<(Vec<&Expr>, usize)>, span: Span) {
        let Some(state) = self.func.as_ref().filter(|_| !self.dialect.fxc) else {
            return;
        };
        let mut start = start;
        let mut before: Vec<Effects> = Vec::new();
        let mut shared = false;
        for (values, mark) in args {
            let mut effects = Effects::default();
            effects.add_block(&state.pre[start..mark], &self.module, &self.effects);
            for v in values {
                effects.add(Effects::of_value(v, &self.module, &self.effects));
            }
            start = mark;
            shared |= before.iter().any(|b| b.shares(&effects));
            before.push(effects);
        }
        if shared {
            let message = "an argument changes a variable that another argument uses; the \
                arguments run from first to last, as in fxc and in dxc for SPIR-V, but dxc \
                for DXIL runs them from last to first";
            self.warning(span, message);
        }
    }

    /// Keeps each value that later code changes in a local at its mark: the pending
    /// statements after the mark, and the calls in the later values. The marks go up.
    pub fn settle<'e>(&mut self, values: impl DoubleEndedIterator<Item = (&'e mut Expr, usize)>) {
        let mut end = self.pending_len();
        let mut later = Effects::default();
        // A resource cannot change, but its indexes can.
        let values = values.flat_map(|(value, mark)| {
            let parts = match is_resource(element(&value.ty)) {
                true => path_indexes(value),
                false => vec![value],
            };
            parts.into_iter().map(move |part| (part, mark))
        });
        for (value, mark) in values.rev() {
            if mark < end {
                let pre = &self.func.as_ref().expect("has statements").pre[mark..end];
                later.add_block(pre, &self.module, &self.effects);
                self.widen(&mut later);
                end = mark;
            }
            let mut effects = Effects::of_value(value, &self.module, &self.effects);
            self.widen(&mut effects);
            if effects.conflicts(&later) {
                if !self.in_function() {
                    self.needs_function = true;
                    return;
                }
                let id = self.new_local("", value.ty.clone());
                let kept = Expr {
                    kind: ExprKind::Var(Root::Local(id)),
                    ty: value.ty.clone(),
                };
                let init = Some(std::mem::replace(value, kept));
                self.state().pre.insert(mark, Stmt::Local { id, init });
            }
            later.add(effects);
        }
    }

    /// A local with a writable resource can name one that the code uses by its own name.
    fn widen(&self, effects: &mut Effects) {
        if let Some(state) = &self.func {
            let names = |id: usize| self.holds_resource(&state.locals[id].ty) == Some(true);
            effects.widen(&self.module, names);
        }
    }

    /// Keeps the indexes in the path `object` that `args`, which run after it, can change.
    pub fn keep_before(&mut self, mut object: Expr, args: &[ast::Expr]) -> Expr {
        if args.is_empty() {
            return object;
        }
        let mut scan = super::Scan::default();
        args.iter().for_each(|a| self.scan_expr(a, &mut scan));
        let mut methods = scan.this_calls.iter();
        let writes = !scan.written.is_empty() || methods.any(|m| self.inout_methods.contains(m));
        for index in path_indexes(&mut object) {
            let effects = Effects::of_value(index, &self.module, &self.effects);
            let global = effects.reads.iter().any(|r| matches!(r, Root::Global(_)));
            if effects.unknown || global || writes && !effects.reads.is_empty() {
                let now = std::mem::replace(index, Expr::int(0));
                *index = self.snapshot(now);
            }
        }
        object
    }

    pub fn scalar_convert(&mut self, v: Expr, to: Scalar) -> Expr {
        if v.ty.scalar().map(Scalar::base) == Some(to.base()) {
            return Expr {
                ty: Type::Scalar(to),
                ..v
            };
        }
        if let ExprKind::Literal(lit) = v.kind {
            return Expr {
                kind: ExprKind::Literal(fold::convert(lit, to, &mut true)),
                ty: Type::Scalar(to),
            };
        }
        Expr {
            kind: ExprKind::Convert(Box::new(v)),
            ty: Type::Scalar(to),
        }
    }

    /// Converts `v` to `to` as HLSL does. An implicit narrowing warns; an explicit
    /// one (a cast) does not. A conversion that does not exist is an error.
    pub fn convert(&mut self, v: Expr, to: &Type, span: Span, explicit: bool) -> Expr {
        if v.ty == *to {
            return v;
        }
        if let (Some(from), Some(into)) = (v.ty.scalar(), to.scalar())
            && !explicit
            && !converts_implicitly(from, into)
        {
            let (from, into) = (type_name(&v.ty), type_name(to));
            self.error(
                span,
                format!("cannot convert {from} to {into} without a cast"),
            );
            return zero(to);
        }
        if v.ty.same_in_wgsl(to) {
            return Expr {
                ty: to.clone(),
                ..v
            };
        }
        let warn_truncation = |a: &mut Self, from: &Type| {
            if !explicit {
                a.warning(
                    span,
                    format!(
                        "implicit truncation from {} to {}",
                        type_name(from),
                        type_name(to)
                    ),
                );
            }
        };
        match (v.ty.clone(), to) {
            (Type::Sampler(SamplerDim::Any), Type::Sampler(_)) => v,
            (Type::Sampler(SamplerDim::Any), Type::Resource(r))
                if matches!(**r, Resource::Sampler { .. }) =>
            {
                let comparison = matches!(**r, Resource::Sampler { comparison: true });
                self.sampler(v.clone(), comparison, span).unwrap_or(v)
            }
            (Type::Scalar(_), Type::Scalar(t)) => self.scalar_convert(v, *t),
            (Type::Scalar(_), Type::Vector(t, _)) => {
                let s = self.scalar_convert(v, *t);
                Expr {
                    kind: ExprKind::Splat(Box::new(s)),
                    ty: to.clone(),
                }
            }
            (Type::Scalar(_), Type::Matrix { scalar, rows, cols }) => {
                let s = self.scalar_convert(v, *scalar);
                let s = self.reuse(s);
                from_scalars(vec![s; usize::from(rows * cols)], to)
            }
            (Type::Vector(..) | Type::Matrix { .. }, Type::Scalar(t)) => {
                if components(&v.ty) > Some(1) {
                    warn_truncation(self, &v.ty);
                }
                let v = match v.ty {
                    Type::Matrix { .. } => v.row(0),
                    _ => v,
                };
                self.scalar_convert(v.swizzle(vec![0]), *t)
            }
            (
                Type::Matrix {
                    rows: 1, cols: 1, ..
                },
                Type::Vector(..) | Type::Matrix { .. },
            ) => {
                let one = v.row(0).swizzle(vec![0]);
                self.convert(one, to, span, explicit)
            }
            (Type::Vector(s, n), Type::Vector(t, m)) if *m <= n => {
                let mut v = v;
                if *m < n {
                    warn_truncation(self, &v.ty);
                    v = Expr {
                        kind: ExprKind::Swizzle(Box::new(v), (0..*m).collect()),
                        ty: Type::Vector(s, *m),
                    };
                }
                let kind = match s.base() == t.base() {
                    true => v.kind,
                    false => ExprKind::Convert(Box::new(v)),
                };
                let ty = to.clone();
                Expr { kind, ty }
            }
            (
                Type::Matrix {
                    rows: r1, cols: c1, ..
                },
                Type::Matrix {
                    scalar,
                    rows: r2,
                    cols: c2,
                },
            ) if *r2 <= r1 && *c2 <= c1 => {
                if (*r2, *c2) != (r1, c1) {
                    warn_truncation(self, &v.ty);
                }
                let m = self.reuse(v);
                let row_ty = Type::vector(*scalar, *c2);
                let rows = (0..*r2)
                    .map(|i| {
                        let row = m.clone().row(i);
                        self.convert(row, &row_ty, span, true)
                    })
                    .collect();
                Expr::construct(rows, to.clone())
            }
            (Type::Vector(s, n), Type::Matrix { rows, cols, .. })
                if Shape::Vector(n).converts(Shape::Matrix(*rows, *cols)) =>
            {
                let part = self.convert(v, &Type::vector(s, rows * cols), span, explicit);
                self.reshape(part, to, span)
            }
            (Type::Matrix { scalar, rows, cols }, Type::Vector(_, n))
                if Shape::Matrix(rows, cols).converts(Shape::Vector(*n)) =>
            {
                let whole = self.reshape(v, &Type::vector(scalar, rows * cols), span);
                self.convert(whole, to, span, explicit)
            }
            (Type::Scalar(_), Type::Struct(_) | Type::Array(..))
                if explicit && self.holds_resource(to).is_none() =>
            {
                let is_zero = |c: &Literal| matches!(c, Literal::Int(0) | Literal::Bool(false));
                if self.value_of(&v).is_some_and(|v| v.iter().all(is_zero)) {
                    return zero(to);
                }
                let parts = vec![self.reuse(v); fold::count(to, &self.module.structs)];
                self.rebuild(parts, to, span)
            }
            (from, to_ty)
                if self.same_scalars(&from, to_ty)
                    || explicit
                        && (from.is_aggregate() || to_ty.is_aggregate())
                        && fold::count(&from, &self.module.structs)
                            >= fold::count(to_ty, &self.module.structs) =>
            {
                let parts = self.flatten(v, span);
                self.rebuild(parts, to, span)
            }
            _ => {
                self.error(
                    span,
                    format!("cannot convert {} to {}", type_name(&v.ty), type_name(to)),
                );
                zero(to)
            }
        }
    }

    /// A value of type `to` from as many scalars as it has.
    fn rebuild(&mut self, parts: Vec<Expr>, to: &Type, span: Span) -> Expr {
        self.build(to, &mut parts.into_iter(), span)
            .unwrap_or_else(|_| zero(to))
    }

    /// The components of `v` in another shape with as many components.
    fn reshape(&mut self, v: Expr, to: &Type, span: Span) -> Expr {
        let scalar = to.scalar().expect("a vector or matrix");
        let scalars = self
            .flatten(v, span)
            .into_iter()
            .map(|s| self.scalar_convert(s, scalar))
            .collect();
        from_scalars(scalars, to)
    }

    /// The scalar components of a scalar, vector or matrix value, in HLSL order.
    pub fn flatten(&mut self, v: Expr, span: Span) -> Vec<Expr> {
        match v.ty.clone() {
            Type::Scalar(_) => vec![v],
            Type::Vector(s, n) => {
                let v = match v.kind {
                    ExprKind::Construct(parts)
                        if parts.iter().all(|p| matches!(p.ty, Type::Scalar(_))) =>
                    {
                        return parts;
                    }
                    _ => self.reuse(v),
                };
                (0..n)
                    .map(|i| Expr {
                        kind: ExprKind::Swizzle(Box::new(v.clone()), vec![i]),
                        ty: Type::Scalar(s),
                    })
                    .collect()
            }
            Type::Matrix { rows, cols, .. } => {
                let m = self.reuse(v);
                (0..rows)
                    .flat_map(|r| (0..cols).map(move |c| (r, c)))
                    .map(|(r, c)| m.clone().row(r).swizzle(vec![c]))
                    .collect()
            }
            Type::Array(_, n) => {
                let v = self.reuse(v);
                (0..n as i32)
                    .flat_map(|i| self.flatten(v.clone().at(Expr::int(i)), span))
                    .collect()
            }
            Type::Struct(s) => {
                if self.without_bit_fields(s, span).is_err() {
                    return Vec::new();
                }
                let v = self.reuse(v);
                let fields = self.module.structs[s].fields.clone();
                (0..fields.len())
                    .flat_map(|i| {
                        let field = Expr {
                            kind: ExprKind::Field(Box::new(v.clone()), i),
                            ty: fields[i].ty.clone(),
                        };
                        self.flatten(field, span)
                    })
                    .collect()
            }
            Type::Sampler(_) | Type::Resource(_) => vec![self.keep_element(v)],
            other => {
                self.error(span, format!("{} has no components", type_name(&other)));
                Vec::new()
            }
        }
    }

    /// Builds a matrix from its rows, which `f` computes from the rows of `values`.
    /// A scalar among them is repeated to a row.
    fn by_rows(
        &mut self,
        values: &[Expr],
        mut f: impl FnMut(&mut Self, Vec<Expr>) -> Expr,
    ) -> Expr {
        let values: Vec<Expr> = values.iter().map(|v| self.reuse(v.clone())).collect();
        let (rows, cols) = values
            .iter()
            .find_map(|v| match v.ty {
                Type::Matrix { rows, cols, .. } => Some((rows, cols)),
                _ => None,
            })
            .expect("a matrix");
        let rows_of = |r: u8| -> Vec<Expr> {
            let row = |v: &Expr| match v.ty {
                Type::Matrix { .. } => v.clone().row(r),
                _ => intrinsics::splat(v.clone(), &Type::vector(a_scalar(&v.ty), cols)),
            };
            values.iter().map(row).collect()
        };
        let out: Vec<Expr> = (0..rows).map(|r| f(self, rows_of(r))).collect();
        let scalar = out[0].ty.scalar().expect("a row of numbers");
        Expr::construct(out, Type::Matrix { scalar, rows, cols })
    }

    /// The value as a bool of the same shape: a number is true when it is not 0.
    pub fn truth(&mut self, v: Expr, span: Span) -> Expr {
        if matches!(v.ty, Type::Matrix { .. }) && v.ty.scalar() != Some(Scalar::Bool) {
            return self.by_rows(&[v], |a, mut row| a.truth(row.remove(0), span));
        }
        let Some(sh) = shape(&v.ty) else {
            self.error(
                span,
                format!("expected a condition, found {}", type_name(&v.ty)),
            );
            return Expr::bool(false);
        };
        if v.ty.scalar() == Some(Scalar::Bool) {
            return v;
        }
        let zero_value = {
            let z = self.scalar_convert(Expr::int(0), v.ty.scalar().unwrap_or(Scalar::Float));
            self.convert(z, &v.ty, span, true)
        };
        Expr {
            kind: ExprKind::Binary(BinaryOp::Ne, Box::new(v), Box::new(zero_value)),
            ty: with_shape(Scalar::Bool, sh),
        }
    }

    /// A scalar bool condition, for `if` and loops.
    pub fn condition(&mut self, e: &ast::Expr) -> R<Expr> {
        let v = self.expr(e)?;
        if components(&v.ty).is_some_and(|n| n > 1) {
            let message = format!("a condition must be a scalar, found {}", type_name(&v.ty));
            return Err(self.error(e.span, message));
        }
        let v = self.truth(v, e.span);
        Ok(self.convert(v, &Type::BOOL, e.span, true))
    }

    // Expressions.

    pub fn expr(&mut self, e: &ast::Expr) -> R<Expr> {
        if matches!(e.kind, K::Unary(..) | K::Binary(..))
            && let Some(n) = self.literal_number(e)
        {
            return self.number(n, e.span);
        }
        match &e.kind {
            K::Literal(lit) => self.literal(lit, e.span),
            K::Ident(name) => self.ident(name, e.span),
            K::Unary(op, x) => self.unary(*op, x, e.span, true),
            K::Binary(op, a, b) if self.is_short_circuit(*op) => self.logic(*op, a, b, e.span),
            K::Binary(op, a, b) => {
                let mut x = self.expr(a)?;
                if matches!(x.ty, Type::Struct(_)) {
                    return self.operator_call(x, a, symbol(*op), std::slice::from_ref(b), e.span);
                }
                let mark = self.pending_len();
                let mut y = self.expr(b)?;
                let end = self.pending_len();
                self.settle([(&mut x, mark), (&mut y, end)].into_iter());
                self.adapt(a, &mut x, &y.ty);
                self.adapt(b, &mut y, &x.ty);
                self.binary(*op, x, y, e.span)
            }
            K::Chain(first, rest) => self.chain(first, rest),
            K::Assign(op, target, value) => self.assign(*op, target, value, e.span, true),
            K::AssignChain(targets, value) => self.assign_chain(targets, value, e.span),
            K::Ternary(c, a, b) => self.ternary(c, a, b, e.span),
            K::TernaryChain(arms, last) => self.ternary_chain(arms, last, e.span),
            K::Comma(list) => {
                let (last, rest) = list.split_last().expect("a comma has two parts");
                for x in rest {
                    self.effect(x)?;
                }
                self.expr(last)
            }
            K::Call(callee, args) => self.call(callee, args, e.span),
            K::Construct(t, args) => {
                let args = self.operands(&args.iter().collect::<Vec<_>>())?;
                let ty = self.resolve_type(t)?;
                self.construct(ty, args, e.span)
            }
            K::Cast(t, dims, x) => {
                let v = self.expr(x)?;
                let ty = self.sized_type(t, dims)?;
                if ty == Type::Void {
                    if has_call(&v) {
                        self.emit_stmt(Stmt::Eval(v), e.span);
                    }
                    return Ok(void());
                }
                Ok(self.convert(v, &ty, e.span, true))
            }
            K::SizeOfType(t, dims) => {
                let ty = self.sized_type(t, dims)?;
                self.size_of(&ty, e.span)
            }
            K::SizeOf(x) => {
                if self.literal_type(x).is_some_and(|t| t != Scalar::Bool) {
                    let message = "a number without a suffix has no size";
                    return Err(self.error(x.span, message));
                }
                let ty = self.type_of(x)?;
                self.size_of(&ty, e.span)
            }
            K::Member(x, name) if matches!(x.kind, K::Specialize(..)) => {
                let name = self.static_member(x, name)?;
                self.ident(&name, e.span)
            }
            K::Member(x, name) => {
                let base = self.expr(x)?;
                self.member(base, name)
            }
            K::Index(x, i) => self.element(x, i, e.span),
            _ => Err(self.unsupported(e.span, "this expression is not supported yet")),
        }
    }

    /// The value of `x[i]`.
    fn element(&mut self, x: &ast::Expr, i: &ast::Expr, span: Span) -> R<Expr> {
        self.supported_root(x)?;
        if let Some(texel) = self.level_read(x, i, span)? {
            return Ok(texel);
        }
        let overloaded = self.methods.contains_key("operator[]");
        if overloaded && matches!(self.type_of(x)?, Type::Struct(_)) {
            let object = self.expr(x)?;
            return self.operator_call(object, x, "[]", std::slice::from_ref(i), span);
        }
        if self.object_first(x) {
            let mut base = self.expr(x)?;
            if let Some(Resource::Texture(t)) = base.ty.resource().cloned() {
                return self.texel_read(base, &t, i);
            }
            let start = self.pending_len();
            let mut index = self.index_value(i)?;
            let mark = self.pending_len();
            // An object with a place is read after its index.
            let parts = match path_root(&base) {
                Some(_) => path_indexes(&mut base),
                None => vec![&mut base],
            };
            let parts = parts.into_iter().rev().map(|e| (e, start));
            self.settle(parts.chain([(&mut index, mark)]));
            let mark = self.pending_len();
            return self.index(base, index, mark, span);
        }
        let index = self.index_value(i)?;
        let mark = self.pending_len();
        let base = self.expr(x)?;
        self.index(base, index, mark, span)
    }

    /// The type `t`, or an array of it when there are `dims`.
    fn sized_type(&mut self, t: &ast::TypeRef, dims: &[ast::Expr]) -> R<Type> {
        let base = self.resolve_type(t)?;
        let dims: Vec<_> = dims.iter().cloned().map(Some).collect();
        self.array_type(base, &dims, t.span)
    }

    /// The type of `e`, which does not run.
    fn type_of(&mut self, e: &ast::Expr) -> R<Type> {
        let state = self.func.as_ref().map(|s| (s.pre.len(), s.locals.len()));
        let doubts = self.doubts.len();
        let ty = self.expr(e)?.ty;
        self.doubts.truncate(doubts);
        if let Some((pre, locals)) = state {
            self.state().pre.truncate(pre);
            self.state().locals.truncate(locals);
        }
        Ok(ty)
    }

    /// The bytes of a value in a structured buffer.
    fn size_of(&mut self, ty: &Type, span: Span) -> R<Expr> {
        if *ty == Type::Void || self.holds_resource(ty).is_some() {
            let message = format!("{} has no size", type_name(ty));
            return Err(self.error(span, message));
        }
        let layout = Layout::of(ty, false, Rule::Tight, &self.module.structs);
        let mut other_size = false;
        layout.scalars(&mut |s| {
            other_size |= !matches!(s.precision(), Precision::Exact | Precision::Raised);
        });
        if other_size {
            let message = "`sizeof` of a type with 16-bit or 64-bit values is not supported";
            return Err(self.unsupported(span, message));
        }
        Ok(Expr::uint(round_up(layout.size, layout.align)))
    }

    fn logic(&mut self, op: AstBinary, a: &ast::Expr, b: &ast::Expr, span: Span) -> R<Expr> {
        let object = a;
        let a = self.expr(a)?;
        if matches!(a.ty, Type::Struct(_)) {
            return self.operator_call(a, object, symbol(op), std::slice::from_ref(b), span);
        }
        let doubts = self.doubts.len();
        let b = self.branch(b)?;
        self.drop_doubts(&a, op == AstBinary::And, doubts..self.doubts.len());
        self.short_circuit(op, a, b, span)
    }

    /// Gives `value`, when `e` is a plain number, the type of the `other` operand.
    fn adapt(&mut self, e: &ast::Expr, value: &mut Expr, other: &Type) {
        self.adapt_number(self.literal_type(e), value, other);
    }

    fn adapt_number(&mut self, literal: Option<Scalar>, value: &mut Expr, other: &Type) {
        let (Some(literal), Some(scalar)) = (literal, other.scalar()) else {
            return;
        };
        // `?:` with a vector condition makes a vector of plain numbers.
        if shape(&value.ty) != Some(Shape::Scalar) {
            return;
        }
        let adapts = match scalar.base() {
            Scalar::Bool => false,
            _ if matches!(scalar, Scalar::Enum(_)) => false,
            Scalar::Float => scalar != Scalar::Float,
            // In FXC it stays an `int`, which decides how `-8 >> u` shifts.
            base => literal == Scalar::Int && (scalar != base || !self.dialect.fxc),
        };
        if adapts {
            *value = self.scalar_convert(value.clone(), scalar);
        }
    }

    /// A long row of operators, each with all before it as its left operand.
    fn chain(&mut self, first: &ast::Expr, rest: &[(AstBinary, ast::Expr)]) -> R<Expr> {
        // The literals at the start fold in double precision, as they do in a short row.
        let mut folded = 0;
        let mut number = self.literal_number(first);
        while let (Some(a), Some((op, b))) = (number, rest.get(folded)) {
            let b = self.literal_number(b);
            match b.and_then(|b| self.fold_numbers(*op, a, b)) {
                Some(n) => number = Some(n),
                None => break,
            }
            folded += 1;
        }
        let mut value = match number {
            Some(n) if folded > 0 => self.number(n, first.span)?,
            _ => self.expr(first)?,
        };
        let literal = match number {
            Some(Number::Bool(_)) => None,
            Some(Number::Float(_)) => Some(Scalar::Float),
            _ => self.literal_type(first),
        };
        let mut depth = levels(&value);
        for (i, (op, e)) in rest[folded..].iter().enumerate() {
            if matches!(value.ty, Type::Struct(_)) {
                let args = std::slice::from_ref(e);
                value = self.operator_call(value, first, symbol(*op), args, e.span)?;
                depth = levels(&value);
            } else if self.is_short_circuit(*op) {
                let b = self.branch(e)?;
                depth = depth.max(levels(&b.value)) + 1;
                value = self.short_circuit(*op, value, b, e.span)?;
            } else {
                let mark = self.pending_len();
                let mut b = self.expr(e)?;
                let end = self.pending_len();
                self.settle([(&mut value, mark), (&mut b, end)].into_iter());
                if i == 0 {
                    self.adapt_number(literal, &mut value, &b.ty);
                }
                self.adapt(e, &mut b, &value.ty);
                depth = depth.max(levels(&b)) + 1;
                value = self.binary(*op, value, b, e.span)?;
            }
            if depth > CHAIN_PART {
                value = self.snapshot(value);
                depth = 1;
            }
        }
        Ok(value)
    }

    /// Evaluates an expression for its effects only, as an expression statement.
    pub fn effect(&mut self, e: &ast::Expr) -> R<()> {
        match &e.kind {
            K::Assign(op, target, value) => {
                self.assign(*op, target, value, e.span, false)?;
            }
            K::Unary(
                op @ (AstUnary::PreInc | AstUnary::PreDec | AstUnary::PostInc | AstUnary::PostDec),
                x,
            ) => {
                self.unary(*op, x, e.span, false)?;
            }
            K::Comma(list) => {
                for x in list {
                    self.effect(x)?;
                }
            }
            _ => {
                let v = self.expr(e)?;
                if v.ty != Type::Void || !matches!(&v.kind, ExprKind::Construct(l) if l.is_empty())
                {
                    self.keep_effects(v, e.span);
                }
            }
        }
        Ok(())
    }

    /// Keeps the calls in an unused value.
    pub fn keep_effects(&mut self, v: Expr, span: Span) {
        let mut has_call = false;
        visit_expr(&v, &mut |x| {
            has_call |= matches!(x.kind, ExprKind::Call(..))
        });
        if matches!(v.kind, ExprKind::Call(..)) {
            self.emit_stmt(Stmt::Eval(v), span);
        } else if has_call {
            self.reuse(v);
        }
    }

    fn literal(&mut self, lit: &ast::Literal, span: Span) -> R<Expr> {
        let (kind, ty) = match lit {
            ast::Literal::Bool(b) => (Literal::Bool(*b), Type::BOOL),
            ast::Literal::Float(text) => {
                let digits = text.trim_end_matches(['f', 'F', 'h', 'H', 'l', 'L']);
                let value: f64 = digits
                    .parse()
                    .map_err(|_| self.error(span, format!("a bad number `{text}`")))?;
                let scalar = match text.as_bytes().last() {
                    Some(b'l' | b'L') => Scalar::Double,
                    Some(b'h' | b'H') if self.dialect.fxc => Scalar::Half,
                    _ => Scalar::Float,
                };
                (Literal::Float(value as f32), Type::Scalar(scalar))
            }
            ast::Literal::Int(text) => {
                let digits = text.trim_end_matches(['u', 'U', 'l', 'L']);
                let value = parse_int(digits)
                    .ok_or_else(|| self.error(span, format!("a bad integer `{text}`")))?;
                let value = u32::try_from(value).map_err(|_| self.too_wide(text, span))?;
                // `3000000000` is a negative `int` in FXC. In DXC it has 64 bits.
                let unsigned = if self.dialect.fxc {
                    has_radix(digits)
                } else {
                    value > i32::MAX as u32
                };
                if unsigned || text[digits.len()..].contains(['u', 'U']) {
                    (Literal::Uint(value), Type::Scalar(Scalar::Uint))
                } else {
                    (Literal::Int(value as i32), Type::INT)
                }
            }
            ast::Literal::Str(_) => return Err(self.unsupported(span, "strings are not supported")),
            _ => return Err(self.unsupported(span, "this literal is not supported")),
        };
        Ok(Expr {
            kind: ExprKind::Literal(kind),
            ty,
        })
    }

    fn ident(&mut self, name: &str, span: Span) -> R<Expr> {
        if let Some((v, s)) = self
            .open_enumerator(name)
            .or_else(|| self.local_enumerator(name))
        {
            return Ok(enumerator(v, s));
        }
        let scoped = self.lookup_scoped(name);
        if let Some(Root::Local(id)) = scoped {
            let ty = self.state().locals[id].ty.clone();
            return Ok(Expr {
                kind: ExprKind::Var(Root::Local(id)),
                ty,
            });
        }
        if scoped.is_none()
            && let Some(field) = self.this_field(name)
        {
            return Ok(self.read(&field));
        }
        let key = self.resolve_name(name, |n| {
            self.globals.contains_key(n)
                || self.enumerators.contains_key(n)
                || self.unsupported_names.contains_key(n)
                || (self.folding && self.constants.contains_key(n))
        });
        if scoped.is_none()
            && let Some(key) = &key
        {
            self.supported(key)?;
        }
        let global = match scoped {
            Some(Root::Global(g)) => Some(g),
            _ => key.as_ref().and_then(|k| self.globals.get(k).copied()),
        };
        if let Some(g) = global {
            let value = Expr {
                kind: ExprKind::Var(Root::Global(g)),
                ty: self.module.globals[g].ty.clone(),
            };
            return Ok(value);
        }
        if let Some(key) = key {
            if let Some(&(v, s)) = self.enumerators.get(&key) {
                return Ok(enumerator(v, s));
            }
            let value = self.global_constant(&key);
            return value.ok_or_else(|| self.error(span, format!("`{name}` is not a constant")));
        }
        if self
            .resolve_name(name, |n| self.functions.contains_key(n))
            .is_some()
        {
            return Err(self.error(span, format!("`{name}` is a function, not a value")));
        }
        Err(self.unknown(span, name, format!("unknown name `{name}`")))
    }

    fn unary(&mut self, op: AstUnary, x: &ast::Expr, span: Span, want_value: bool) -> R<Expr> {
        match op {
            AstUnary::PreInc | AstUnary::PreDec => {
                let target = self.prefix_step(op, x, span)?;
                Ok(self.read(&target))
            }
            AstUnary::PostInc | AstUnary::PostDec => {
                let target = self.place(x)?;
                let old = self.read(&target);
                let old = if want_value { self.snapshot(old) } else { old };
                self.step(op, &target, old.clone(), span)?;
                Ok(old)
            }
            AstUnary::Plus => {
                let v = self.expr(x)?;
                Ok(match v.ty.scalar() {
                    Some(Scalar::Bool) => {
                        let ty = v.ty.with_scalar(Scalar::Int);
                        self.convert(v, &ty, span, true)
                    }
                    _ => v,
                })
            }
            AstUnary::Neg => {
                let mut v = self.expr(x)?;
                if components(&v.ty).is_none() {
                    return Err(self.error(span, format!("cannot negate {}", type_name(&v.ty))));
                }
                if v.ty.scalar() == Some(Scalar::Bool) {
                    let ty = v.ty.with_scalar(Scalar::Int);
                    v = self.convert(v, &ty, span, true);
                }
                if v.ty.is_wgsl_matrix() {
                    let ty = v.ty.clone();
                    return Ok(Expr::binary(BinaryOp::Mul, v, Expr::float(-1.0), ty));
                }
                Ok(self.prefix(UnaryOp::Neg, v))
            }
            AstUnary::Not => {
                let v = self.expr(x)?;
                let b = self.truth(v, span);
                Ok(self.prefix(UnaryOp::Not, b))
            }
            AstUnary::BitNot => {
                let mut v = self.expr(x)?;
                if v.ty.scalar() == Some(Scalar::Bool) {
                    let ty = v.ty.with_scalar(Scalar::Int);
                    v = self.convert(v, &ty, span, true);
                }
                if !is_integer(&v.ty) {
                    return Err(self.error(
                        span,
                        format!("`~` needs an integer, found {}", type_name(&v.ty)),
                    ));
                }
                Ok(self.prefix(UnaryOp::BitNot, v))
            }
            _ => Err(self.unsupported(span, "this operator is not supported")),
        }
    }

    /// `++x` or `--x`, whose result can be assigned.
    fn prefix_step(&mut self, op: AstUnary, x: &ast::Expr, span: Span) -> R<Target> {
        let target = self.place(x)?;
        let old = self.read(&target);
        self.step(op, &target, old, span)?;
        Ok(target)
    }

    /// Stores the value after `old` or before it.
    fn step(&mut self, op: AstUnary, target: &Target, old: Expr, span: Span) -> R<()> {
        let ty = old.ty.clone();
        if components(&ty).is_none() || matches!(ty.scalar(), Some(Scalar::Bool | Scalar::Enum(_)))
        {
            return Err(self.error(span, format!("cannot increment {}", type_name(&ty))));
        }
        let op = match op {
            AstUnary::PreInc | AstUnary::PostInc => AstBinary::Add,
            _ => AstBinary::Sub,
        };
        let one = self.convert(Expr::int(1), &ty, span, true);
        let new = self.binary(op, old, one, span)?;
        self.store(target, new, span);
        Ok(())
    }

    /// A prefix operator, on each row of a matrix.
    pub fn prefix(&mut self, op: UnaryOp, v: Expr) -> Expr {
        if matches!(v.ty, Type::Matrix { .. }) {
            return self.by_rows(&[v], |a, mut row| a.prefix(op, row.remove(0)));
        }
        if op == UnaryOp::Neg && v.ty.scalar().map(Scalar::base) == Some(Scalar::Uint) {
            let ty = v.ty.clone();
            return Expr::binary(BinaryOp::Sub, zero(&ty), v, ty);
        }
        Expr {
            ty: v.ty.clone(),
            kind: ExprKind::Unary(op, Box::new(v)),
        }
    }

    pub fn binary(&mut self, op: AstBinary, a: Expr, b: Expr, span: Span) -> R<Expr> {
        let skips = matches!(op, AstBinary::And | AstBinary::Or) && self.dialect.short_circuit;
        self.needs_function |= skips && has_call(&b);
        let mismatch = |s: &mut Self| {
            s.error(
                span,
                format!(
                    "cannot use `{}` on {} and {}",
                    symbol(op),
                    type_name(&a.ty),
                    type_name(&b.ty)
                ),
            )
        };
        let Some(ty) = self.arith_type(&a.ty, &b.ty) else {
            return Err(mismatch(self));
        };
        let sh = shape(&ty).expect("numeric");
        let bop = match op {
            AstBinary::Add => BinaryOp::Add,
            AstBinary::Sub => BinaryOp::Sub,
            AstBinary::Mul => BinaryOp::Mul,
            AstBinary::Div => BinaryOp::Div,
            AstBinary::Rem => BinaryOp::Rem,
            AstBinary::Lt => BinaryOp::Lt,
            AstBinary::Gt => BinaryOp::Gt,
            AstBinary::Le => BinaryOp::Le,
            AstBinary::Ge => BinaryOp::Ge,
            AstBinary::Eq => BinaryOp::Eq,
            AstBinary::Ne => BinaryOp::Ne,
            AstBinary::And | AstBinary::Or => {
                let mut truth = |v: Expr| {
                    let ty = with_shape(a_scalar(&v.ty), sh);
                    let v = self.convert(v, &ty, span, false);
                    self.truth(v, span)
                };
                let (a, b) = (truth(a), truth(b));
                let bop = if op == AstBinary::And {
                    BinaryOp::And
                } else {
                    BinaryOp::Or
                };
                return Ok(self.componentwise(bop, a, b));
            }
            AstBinary::BitAnd
            | AstBinary::BitOr
            | AstBinary::BitXor
            | AstBinary::Shl
            | AstBinary::Shr => {
                if !is_integer(&ty) {
                    return Err(mismatch(self));
                }
                let bop = match op {
                    AstBinary::BitAnd => BinaryOp::And,
                    AstBinary::BitOr => BinaryOp::Or,
                    AstBinary::BitXor => BinaryOp::Xor,
                    AstBinary::Shl => BinaryOp::Shl,
                    _ => BinaryOp::Shr,
                };
                let wide = matches!(a_scalar(&a.ty), Scalar::Int64 | Scalar::Uint64);
                // A shift has the type of its left side.
                let ty = match (bop, a_scalar(&a.ty)) {
                    (BinaryOp::Shl | BinaryOp::Shr, Scalar::Bool) => ty.with_scalar(Scalar::Int),
                    (BinaryOp::Shl | BinaryOp::Shr, left) => ty.with_scalar(left),
                    _ => ty,
                };
                let a = self.convert(a, &ty, span, false);
                // WGSL shifts by an unsigned amount.
                let b_ty = match bop {
                    BinaryOp::Shl | BinaryOp::Shr => ty.with_scalar(Scalar::Uint),
                    _ => ty,
                };
                let b = self.convert(b, &b_ty, span, false);
                let shifts = wide && matches!(bop, BinaryOp::Shl | BinaryOp::Shr);
                let upper = |n: &Literal| matches!(n, Literal::Uint(n) if n % 64 >= 32);
                if shifts && self.value_of(&b).is_some_and(|b| b.iter().any(upper)) {
                    let message = "a shift by 32 bits or more needs the upper half of a 64-bit \
                                   integer, and WGSL has only 32 bits";
                    return Err(self.unsupported(span, message));
                }
                return Ok(self.componentwise(bop, a, b));
            }
            _ => return Err(self.unsupported(span, "this operator is not supported")),
        };
        let compare = matches!(
            bop,
            BinaryOp::Lt | BinaryOp::Gt | BinaryOp::Le | BinaryOp::Ge | BinaryOp::Eq | BinaryOp::Ne
        );
        if matches!(sh, Shape::Matrix(..)) && ty.is_wgsl_matrix() && !compare {
            // WGSL scales a matrix by a scalar, and adds and subtracts matrices.
            let scale = [&a, &b]
                .into_iter()
                .find(|e| shape(&e.ty) == Some(Shape::Scalar));
            let is_scale = matches!(bop, BinaryOp::Mul)
                && scale.is_some_and(|s| {
                    !self.dialect.legacy_multiply || intrinsics::nonzero_literal(s)
                });
            if matches!(bop, BinaryOp::Add | BinaryOp::Sub) || is_scale {
                let to = |e: &Expr| match shape(&e.ty) {
                    Some(Shape::Scalar) if is_scale => Type::FLOAT,
                    _ => ty.clone(),
                };
                let (a_ty, b_ty) = (to(&a), to(&b));
                let a = self.convert(a, &a_ty, span, false);
                let b = self.convert(b, &b_ty, span, false);
                return Ok(Expr::binary(bop, a, b, ty));
            }
        }
        // A scalar operand of a matrix is repeated for each row.
        let to = |e: &Expr| match (sh, shape(&e.ty)) {
            (Shape::Matrix(..), Some(Shape::Scalar)) => Type::Scalar(a_scalar(&ty)),
            _ => ty.clone(),
        };
        let (a_ty, b_ty) = (to(&a), to(&b));
        let a = self.convert(a, &a_ty, span, false);
        let b = self.convert(b, &b_ty, span, false);
        if matches!(bop, BinaryOp::Div | BinaryOp::Rem)
            && is_integer(&ty)
            && let Some(divisor) = self.value_of(&b)
            && (divisor.iter()).any(|c| matches!(c, Literal::Int(0) | Literal::Uint(0)))
        {
            let message = "integer division by zero";
            self.doubts.push(match self.in_function() {
                true => Diagnostic::warning(span, message),
                false => Diagnostic::error(span, message),
            });
        }
        Ok(self.componentwise(bop, a, b))
    }

    /// `a bop b` on each component of two values of one type, with the products of
    /// the dialect. WGSL has no such operators on matrices, so they go row by row.
    fn componentwise(&mut self, bop: BinaryOp, a: Expr, b: Expr) -> Expr {
        if [&a, &b].iter().any(|e| matches!(e.ty, Type::Matrix { .. })) {
            return self.by_rows(&[a, b], |s, row| {
                let [a, b] = row.try_into().expect("two rows");
                s.componentwise(bop, a, b)
            });
        }
        if let Some(scalar) = a.ty.scalar().filter(|s| *s != s.base()) {
            let (mut a, mut b) = (a, b);
            a.ty.erase();
            b.ty.erase();
            let mut value = self.componentwise(bop, a, b);
            restore(&mut value.ty, scalar);
            return value;
        }
        let ty = match bop {
            BinaryOp::Div | BinaryOp::Rem
                if a.ty.scalar().map(Scalar::base) == Some(Scalar::Uint)
                    && self.dialect.constant_buffers
                    && self
                        .value_of(&b)
                        .is_none_or(|v| v.contains(&Literal::Uint(0))) =>
            {
                return self.unsigned_division(bop, a, b);
            }
            BinaryOp::Mul => return intrinsics::product(self, a, b),
            BinaryOp::Div => return intrinsics::quotient(self, a, b),
            BinaryOp::Rem => return intrinsics::remainder(self, a, b),
            BinaryOp::Lt
            | BinaryOp::Gt
            | BinaryOp::Le
            | BinaryOp::Ge
            | BinaryOp::Eq
            | BinaryOp::Ne => a.ty.with_scalar(Scalar::Bool),
            _ => a.ty.clone(),
        };
        Expr::binary(bop, a, b, ty)
    }

    /// `a / b` or `a % b`, where Direct3D gives all ones for a `b` of 0.
    fn unsigned_division(&mut self, bop: BinaryOp, a: Expr, b: Expr) -> Expr {
        let ty = a.ty.clone();
        let splat = |n: u32| intrinsics::splat(Expr::uint(n), &ty);
        let b = self.reuse(b);
        let bools = ty.with_scalar(Scalar::Bool);
        let by_zero = Expr::binary(BinaryOp::Eq, b.clone(), splat(0), bools);
        Expr {
            kind: ExprKind::Select {
                cond: Box::new(by_zero),
                accept: Box::new(splat(u32::MAX)),
                reject: Box::new(Expr::binary(bop, a, b, ty.clone())),
            },
            ty,
        }
    }

    fn assign(
        &mut self,
        op: Option<AstBinary>,
        target: &ast::Expr,
        value: &ast::Expr,
        span: Span,
        want_value: bool,
    ) -> R<Expr> {
        if let K::Construct(t, parts) = &target.kind
            && self.dialect.fxc
        {
            return self.assign_parts(op, (t, parts), value, span);
        }
        let target = self.assign_to(op, target, value, span)?;
        Ok(if want_value {
            self.read(&target)
        } else {
            void()
        })
    }

    /// Stores `value` in `target`, and returns the place.
    fn assign_to(
        &mut self,
        op: Option<AstBinary>,
        target: &ast::Expr,
        value: &ast::Expr,
        span: Span,
    ) -> R<Target> {
        if self.names_global_resource(target) {
            let message = "a global that names another resource later is not supported";
            return Err(self.unsupported(span, message));
        }
        let literal = self.literal_type(value);
        if !self.dialect.fxc {
            let v = self.expr(value)?;
            let v = self.keep_element(v);
            return self.assign_after(op, target, (v, literal), span);
        }
        let place = self.place(target)?;
        let mark = self.pending_len();
        let v = self.expr(value)?;
        let v = self.keep_element(v);
        self.assign_before(op, (place, mark), (v, literal), span)
    }

    /// `e` is the name of a global resource.
    fn names_global_resource(&mut self, e: &ast::Expr) -> bool {
        let K::Ident(name) = &e.kind else {
            return false;
        };
        let global = match self.lookup_scoped(name) {
            Some(Root::Local(_)) => None,
            Some(Root::Global(g)) => Some(g),
            None if self.this_field(name).is_some() => None,
            None => self
                .resolve_name(name, |n| self.globals.contains_key(n))
                .map(|key| self.globals[&key]),
        };
        global.is_some_and(|g| is_resource(element(&self.module.globals[g].ty)))
    }

    /// Keeps the indexes in a path to a resource as they are now.
    pub fn keep_element(&mut self, mut v: Expr) -> Expr {
        if is_resource(&v.ty) {
            for index in path_indexes(&mut v) {
                let now = std::mem::replace(index, Expr::int(0));
                *index = self.snapshot(now);
            }
        }
        v
    }

    /// Stores `v`, which runs after the indexes of `place`, as in fxc.
    fn assign_before(
        &mut self,
        op: Option<AstBinary>,
        (mut place, mark): (Target, usize),
        (mut v, literal): (Expr, Option<Scalar>),
        span: Span,
    ) -> R<Target> {
        let end = self.pending_len();
        // Without an operator the store itself keeps this order.
        let value = op.map(|_| (&mut v, end));
        let indexes = place.indexes().map(|i| (i, mark));
        self.settle(indexes.chain(value));
        self.assign_value(op, &place, (v, literal), span)?;
        Ok(place)
    }

    /// Stores `v`, which runs before the indexes of `target`, as in dxc.
    fn assign_after(
        &mut self,
        op: Option<AstBinary>,
        target: &ast::Expr,
        (mut v, literal): (Expr, Option<Scalar>),
        span: Span,
    ) -> R<Target> {
        let mark = self.pending_len();
        let mut place = self.place(target)?;
        let end = self.pending_len();
        let indexes = place.indexes().map(|i| (i, end));
        self.settle(std::iter::once((&mut v, mark)).chain(indexes));
        self.assign_value(op, &place, (v, literal), span)?;
        Ok(place)
    }

    /// `float4(a, b) = value` of FXC, where each part takes its components.
    fn assign_parts(
        &mut self,
        op: Option<AstBinary>,
        (t, parts): (&ast::TypeRef, &[ast::Expr]),
        value: &ast::Expr,
        span: Span,
    ) -> R<Expr> {
        let ty = self.resolve_type(t)?;
        let mut places = Vec::new();
        for part in parts {
            places.push((self.place(part)?, self.pending_len()));
        }
        let mut v = self.expr(value)?;
        let indexes = places.iter_mut().flat_map(|(place, mark)| {
            let mark = *mark;
            place.indexes().map(move |i| (i, mark))
        });
        self.settle(indexes);
        let count = |place: &Target| components(&place.value_type()).unwrap_or(0);
        let total = places.iter().map(|(place, _)| count(place)).sum();
        if matches!(ty, Type::Matrix { .. }) || components(&ty) != Some(total) {
            let message = format!("the parts do not have the components of {}", type_name(&ty));
            return Err(self.error(span, message));
        }
        if let Some(op) = op {
            let parts = places.iter().map(|(place, _)| self.read(place)).collect();
            let current = self.construct(ty.clone(), parts, span)?;
            self.adapt(value, &mut v, &ty);
            v = self.binary(op, current, v, span)?;
        }
        let v = self.convert(v, &ty, span, false);
        let v = self.snapshot(v);
        let mut next = 0;
        for (place, _) in &places {
            let end = next + count(place) as u8;
            let part = v.clone().swizzle((next..end).collect());
            let part = self.convert(part, &place.value_type(), span, true);
            self.store(place, part, span);
            next = end;
        }
        Ok(v)
    }

    /// `target op= value` for each target, the last one first.
    fn assign_chain(
        &mut self,
        targets: &[(ast::Expr, Option<AstBinary>)],
        value: &ast::Expr,
        span: Span,
    ) -> R<Expr> {
        let mut places = Vec::new();
        if self.dialect.fxc {
            for (target, _) in targets {
                places.push((self.place(target)?, self.pending_len()));
            }
        }
        let mut v = (self.expr(value)?, self.literal_type(value));
        for (target, op) in targets.iter().rev() {
            let place = match places.pop() {
                Some(place) => self.assign_before(*op, place, v, span)?,
                None => self.assign_after(*op, target, v, span)?,
            };
            v = (self.read(&place), None);
        }
        Ok(v.0)
    }

    /// Stores `v`, with its type as a plain number.
    fn assign_value(
        &mut self,
        op: Option<AstBinary>,
        place: &Target,
        (mut v, literal): (Expr, Option<Scalar>),
        span: Span,
    ) -> R<()> {
        if let Some(op) = op {
            let mut current = self.read(place);
            let bitwise = matches!(op, AstBinary::BitAnd | AstBinary::BitOr | AstBinary::BitXor);
            let fits = bitwise && !self.dialect.fxc;
            if current.ty.scalar() == Some(Scalar::Bool) && !fits {
                return Err(self.error(span, "a bool cannot be the target of this operator"));
            }
            self.adapt_number(literal, &mut v, &current.ty);
            let end = self.pending_len();
            self.settle([(&mut v, end), (&mut current, end)].into_iter());
            v = self.binary(op, current, v, span)?;
        }
        let ty = place.value_type();
        let v = self.convert(v, &ty, span, false);
        self.store(place, v, span);
        Ok(())
    }

    /// The value of an operand, with its statements held back.
    fn branch(&mut self, e: &ast::Expr) -> R<Branch> {
        let mark = self.pending_len();
        let first_new = self.state().locals.len();
        let value = self.expr(e)?;
        let pre = self.state().pre.split_off(mark);
        let mut effects = Effects::of_value(&value, &self.module, &self.effects);
        effects.add_block(&pre, &self.module, &self.effects);
        self.widen(&mut effects);
        let old = |r: &Root| is_old(r, first_new);
        Ok(Branch {
            effects: effects.unknown || effects.discards || effects.writes.iter().any(old),
            value,
            pre,
        })
    }

    /// `value` after `pre` can be another one later, or it changes something. The locals
    /// from `first_new` on are new in `pre`.
    pub fn varies(&self, value: &Expr, pre: &[Stmt], first_new: usize) -> bool {
        let mut effects = Effects::of_value(value, &self.module, &self.effects);
        effects.add_block(pre, &self.module, &self.effects);
        let mut roots = effects.reads.iter().chain(&effects.writes);
        effects.unknown || effects.discards || roots.any(|r| is_old(r, first_new))
    }

    /// The statements that store the value of `branch` in the local `id`.
    fn store_branch(&mut self, id: usize, branch: Branch, span: Span) -> Block {
        let ty = self.state().locals[id].ty.clone();
        let outer = std::mem::replace(&mut self.state().pre, branch.pre);
        let value = match ty {
            Type::BOOL => self.truth(branch.value, span),
            _ => self.convert(branch.value, &ty, span, false),
        };
        let place = Place {
            root: Root::Local(id),
            path: Vec::new(),
        };
        self.state().pre.push(Stmt::Assign(place, value));
        std::mem::replace(&mut self.state().pre, outer)
    }

    fn is_short_circuit(&self, op: AstBinary) -> bool {
        matches!(op, AstBinary::And | AstBinary::Or)
            && self.dialect.short_circuit
            && self.in_function()
    }

    /// `a && b` or `a || b`, where `b` runs only when `a` does not decide.
    fn short_circuit(&mut self, op: AstBinary, a: Expr, mut b: Branch, span: Span) -> R<Expr> {
        if !b.effects || a.ty.size() != Some(1) || b.value.ty.size() != Some(1) {
            let mut a = a;
            let mark = self.pending_len();
            self.state().pre.append(&mut b.pre);
            let end = self.pending_len();
            self.settle([(&mut a, mark), (&mut b.value, end)].into_iter());
            return self.binary(op, a, b.value, span);
        }
        let first = self.truth(a, span);
        let id = self.new_local("", Type::BOOL);
        self.state().locals[id].written = true;
        let result = Expr::var(Root::Local(id), Type::BOOL);
        self.emit_stmt(
            Stmt::Local {
                id,
                init: Some(first),
            },
            span,
        );
        let then = self.store_branch(id, b, span);
        let go_on = match op {
            AstBinary::And => result.clone(),
            _ => self.prefix(UnaryOp::Not, result.clone()),
        };
        self.emit_stmt(Stmt::If(go_on, then, Vec::new()), span);
        Ok(result)
    }

    /// The type of `c ? a : b`.
    fn common_type(&mut self, a: &Type, b: &Type, span: Span) -> R<Type> {
        if a == b && (a.is_numeric() || is_resource(a) && self.in_function()) {
            return Ok(a.clone());
        }
        self.arith_type(a, b).ok_or_else(|| {
            if self.holds_resource(a).is_some() {
                return self.error(span, "`?:` cannot choose between resources");
            }
            let (a, b) = (type_name(a), type_name(b));
            self.error(
                span,
                format!("the two values of `?:` have the types {a} and {b}"),
            )
        })
    }

    /// A value of type `ty` that one of two branches gives.
    fn either(&mut self, cond: Expr, a: Branch, b: Branch, ty: Type, span: Span) -> Expr {
        let cond = self.truth(cond, span);
        let id = self.new_local("", ty.clone());
        self.state().locals[id].written = true;
        self.emit_stmt(Stmt::Local { id, init: None }, span);
        let then = self.store_branch(id, a, span);
        let otherwise = self.store_branch(id, b, span);
        self.emit_stmt(Stmt::If(cond, then, otherwise), span);
        Expr::var(Root::Local(id), ty)
    }

    fn ternary(&mut self, c: &ast::Expr, a: &ast::Expr, b: &ast::Expr, span: Span) -> R<Expr> {
        let numbers = self.literal_type(a).and(self.literal_type(b)).is_some();
        if self.dialect.short_circuit && self.in_function() {
            let cond = self.expr(c)?;
            let mark = self.pending_len();
            let start = self.doubts.len();
            let mut x = self.branch(a)?;
            let middle = self.doubts.len();
            let mut y = self.branch(b)?;
            self.drop_doubts(&cond, false, middle..self.doubts.len());
            self.drop_doubts(&cond, true, start..middle);
            if !numbers {
                self.adapt(a, &mut x.value, &y.value.ty);
                self.adapt(b, &mut y.value, &x.value.ty);
            }
            return self.select_branch(cond, mark, x, y, span);
        }
        let (mut values, doubts) = self.operands_with_doubts(&[c, a, b])?;
        self.drop_doubts(&values[0], false, doubts[2]..self.doubts.len());
        self.drop_doubts(&values[0], true, doubts[1]..doubts[2]);
        if let [_, x, y] = values.as_mut_slice()
            && !numbers
        {
            self.adapt(a, x, &y.ty);
            self.adapt(b, y, &x.ty);
        }
        self.select(values.try_into().expect("three operands"), span)
    }

    /// A long row of `cond ? a : ...`, which nests neither here nor in WGSL.
    fn ternary_chain(
        &mut self,
        arms: &[(ast::Expr, ast::Expr)],
        last: &ast::Expr,
        span: Span,
    ) -> R<Expr> {
        let all: Vec<&ast::Expr> = arms
            .iter()
            .flat_map(|(c, a)| [c, a])
            .chain([last])
            .collect();
        let mut values = if self.dialect.short_circuit && self.in_function() {
            let branches = all.into_iter().map(|e| self.branch(e));
            let branches = branches.collect::<R<Vec<Branch>>>()?;
            if branches[1..].iter().any(|b| b.effects) {
                return self.first_of(branches, span);
            }
            let mut values = Vec::new();
            for mut b in branches {
                self.state().pre.append(&mut b.pre);
                values.push((b.value, self.pending_len()));
            }
            self.settle(values.iter_mut().map(|(v, mark)| (v, *mark)));
            values.into_iter().map(|(v, _)| v).collect()
        } else {
            self.operands(&all)?
        };
        let mut value = values.pop().expect("the last value");
        let mut depth = levels(&value);
        while let (Some(a), Some(cond)) = (values.pop(), values.pop()) {
            depth = depth.max(levels(&a)).max(levels(&cond)) + 1;
            value = self.select([cond, a, value], span)?;
            if depth > CHAIN_PART {
                value = self.snapshot(value);
                depth = 1;
            }
        }
        Ok(value)
    }

    /// The value after the first true condition, and nothing after that value runs.
    /// `branches` has each condition with its value, and the last value.
    fn first_of(&mut self, mut branches: Vec<Branch>, span: Span) -> R<Expr> {
        let last = branches.pop().expect("the last value");
        let mut ty = last.value.ty.clone();
        for a in branches.iter().skip(1).step_by(2).rev() {
            ty = self.common_type(&a.value.ty, &ty, span)?;
        }
        let id = self.new_local("", ty.clone());
        self.state().locals[id].written = true;
        self.emit_stmt(Stmt::Local { id, init: None }, span);
        let mut tests = Vec::new();
        let mut branches = branches.into_iter();
        while let (Some(cond), Some(a)) = (branches.next(), branches.next()) {
            if components(&cond.value.ty) != Some(1) {
                let message = "a condition of `?:` must be a scalar when a value has effects";
                return Err(self.error(span, message));
            }
            let outer = std::mem::replace(&mut self.state().pre, cond.pre);
            let cond = self.truth(cond.value, span);
            let cond = self.convert(cond, &Type::BOOL, span, true);
            let pre = std::mem::replace(&mut self.state().pre, outer);
            tests.push((pre, cond, self.store_branch(id, a, span)));
        }
        let otherwise = self.store_branch(id, last, span);
        let mut statements = Vec::new();
        self.tests(tests, otherwise, &mut statements);
        self.state().pre.append(&mut statements);
        Ok(Expr::var(Root::Local(id), ty))
    }

    /// `cond ? a : b`, where only one value is computed when they have effects. `mark` is
    /// the number of pending statements after the condition.
    fn select_branch(
        &mut self,
        mut cond: Expr,
        mark: usize,
        mut a: Branch,
        mut b: Branch,
        span: Span,
    ) -> R<Expr> {
        if (a.effects || b.effects) && cond.ty.size() == Some(1) {
            let ty = self.common_type(&a.value.ty, &b.value.ty, span)?;
            return Ok(self.either(cond, a, b, ty, span));
        }
        self.state().pre.append(&mut a.pre);
        let after_a = self.pending_len();
        self.state().pre.append(&mut b.pre);
        let end = self.pending_len();
        let values = [
            (&mut cond, mark),
            (&mut a.value, after_a),
            (&mut b.value, end),
        ];
        self.settle(values.into_iter());
        self.select([cond, a.value, b.value], span)
    }

    fn select(&mut self, [cond, a, b]: [Expr; 3], span: Span) -> R<Expr> {
        // The value of a global has no branches.
        if !self.in_function()
            && is_resource(&a.ty)
            && a.ty == b.ty
            && let Some([Literal::Bool(first)]) = self.value_of(&cond).as_deref()
        {
            return Ok(if *first { a } else { b });
        }
        let ty = self.common_type(&a.ty, &b.ty, span)?;
        // A matrix condition selects per component, as a vector condition does.
        if let Some(cond_shape @ Shape::Matrix(..)) = shape(&cond.ty) {
            let common = shape(&ty).and_then(|s| common_shape(s, cond_shape));
            let Some(common @ Shape::Matrix(..)) = common else {
                let message = "a matrix condition needs matrix values";
                return Err(self.error(span, message));
            };
            let ty = with_shape(a_scalar(&ty), common);
            let cond = self.convert(cond, &with_shape(Scalar::Bool, common), span, false);
            let accept = self.convert(a, &ty, span, false);
            let reject = self.convert(b, &ty, span, false);
            return Ok(self.by_rows(&[cond, accept, reject], |_, row| {
                let [cond, accept, reject] = row.try_into().expect("three rows");
                Expr {
                    ty: accept.ty.clone(),
                    kind: ExprKind::Select {
                        cond: Box::new(cond),
                        accept: Box::new(accept),
                        reject: Box::new(reject),
                    },
                }
            }));
        }
        // A vector condition selects per component.
        let ty = match (shape(&cond.ty), shape(&ty)) {
            (Some(Shape::Vector(n)), Some(Shape::Scalar)) => {
                Type::vector(ty.scalar().unwrap_or(Scalar::Float), n)
            }
            (Some(Shape::Vector(n)), Some(Shape::Vector(m))) if n != m => {
                let message = format!("a condition of {n} components selects between {m}");
                return Err(self.error(span, message));
            }
            _ => ty,
        };
        let cond_ty = match shape(&ty) {
            Some(Shape::Vector(n)) if matches!(shape(&cond.ty), Some(Shape::Vector(_))) => {
                Type::Vector(cond.ty.scalar().unwrap_or(Scalar::Bool), n)
            }
            _ => Type::Scalar(cond.ty.scalar().unwrap_or(Scalar::Bool)),
        };
        let cond = self.convert(cond, &cond_ty, span, false);
        // WGSL `select` takes only scalars and vectors.
        if matches!(ty, Type::Matrix { .. }) || is_resource(&ty) {
            if let (false, Some(all)) = (self.in_function(), shape(&ty)) {
                // The value of a global has no branches, so each row is selected.
                let cond = self.convert(cond, &with_shape(Scalar::Bool, all), span, false);
                return self.select([cond, a, b], span);
            }
            // Both values are computed, also when a call in one has effects.
            let mut side = |value: Expr| {
                let effects = Effects::of_value(&value, &self.module, &self.effects);
                let pure = effects.writes.is_empty() && !effects.unknown && !effects.discards;
                Branch {
                    value: if pure { value } else { self.snapshot(value) },
                    pre: Vec::new(),
                    effects: false,
                }
            };
            let (a, b) = (side(a), side(b));
            return Ok(self.either(cond, a, b, ty, span));
        }
        let cond = self.truth(cond, span);
        let accept = self.convert(a, &ty, span, false);
        let reject = self.convert(b, &ty, span, false);
        Ok(Expr {
            kind: ExprKind::Select {
                cond: Box::new(cond),
                accept: Box::new(accept),
                reject: Box::new(reject),
            },
            ty,
        })
    }

    pub fn construct(&mut self, ty: Type, args: Vec<Expr>, span: Span) -> R<Expr> {
        let Some(needed) = components(&ty) else {
            return Err(self.error(span, format!("{} has no constructor", type_name(&ty))));
        };
        let total: u32 = args.iter().map(|a| components(&a.ty).unwrap_or(0)).sum();
        if args.iter().any(|a| components(&a.ty).is_none()) {
            return Err(self.error(span, "a constructor takes numbers only"));
        }
        let scalar = ty.scalar().expect("a numeric type");
        if let ([single], true) = (args.as_slice(), total == needed) {
            return Ok(self.convert(single.clone(), &ty, span, true));
        }
        if total != needed {
            return Err(self.error(
                span,
                format!("{} needs {needed} values, found {total}", type_name(&ty)),
            ));
        }
        let part_ty = |size: u8| Type::vector(scalar, size);
        match ty {
            // A vector takes scalars and vectors, and a matrix takes its rows.
            Type::Matrix { cols, .. } if args.iter().all(|a| a.ty.size() == Some(cols)) => {
                let rows = args.into_iter();
                let rows = rows.map(|a| self.convert(a, &part_ty(cols), span, true));
                Ok(Expr::construct(rows.collect(), ty))
            }
            _ => {
                let split = matches!(ty, Type::Matrix { .. });
                let mut parts = Vec::new();
                for a in args {
                    let pieces = if split || matches!(a.ty, Type::Matrix { .. }) {
                        self.flatten(a, span)
                    } else {
                        vec![a]
                    };
                    for piece in pieces {
                        let to = part_ty(piece.ty.size().expect("a scalar or vector"));
                        parts.push(self.convert(piece, &to, span, true));
                    }
                }
                Ok(from_scalars(parts, &ty))
            }
        }
    }

    fn member(&mut self, base: Expr, name: &ast::Ident) -> R<Expr> {
        match base.ty.clone() {
            Type::Struct(s) => {
                let Some((i, ty, bits)) = self.field(s, &name.name) else {
                    return Err(self.error(
                        name.span,
                        format!("the struct has no field `{}`", name.name),
                    ));
                };
                let field = Expr {
                    kind: ExprKind::Field(Box::new(base), i),
                    ty,
                };
                Ok(match bits {
                    Some(bits) => self.extract(field, &bits),
                    None => field,
                })
            }
            Type::Scalar(s) | Type::Vector(s, _) => {
                let size = base.ty.size().expect("scalar or vector");
                let comps = parse_swizzle(&name.name).filter(|c| c.iter().all(|&i| i < size));
                let Some(comps) = comps else {
                    return Err(self.error(
                        name.span,
                        format!(
                            "`.{}` is not a swizzle of {}",
                            name.name,
                            type_name(&base.ty)
                        ),
                    ));
                };
                let ty = Type::vector(s, comps.len() as u8);
                if size == 1 {
                    // `x.xxx` repeats a scalar.
                    let b = base;
                    return Ok(if comps.len() == 1 {
                        b
                    } else {
                        self.convert(b, &ty, name.span, true)
                    });
                }
                Ok(Expr {
                    kind: ExprKind::Swizzle(Box::new(base), comps),
                    ty,
                })
            }
            Type::Matrix { rows, cols, scalar } => {
                let Some(elements) = matrix_elements(&name.name, rows, cols) else {
                    return Err(self.error(
                        name.span,
                        format!("`.{}` is not a matrix element", name.name),
                    ));
                };
                let row = elements[0].row.expect("a matrix element");
                if elements.iter().all(|e| e.row == Some(row)) {
                    if cols == 1 {
                        // The rows are scalars.
                        let ty = Type::vector(scalar, elements.len() as u8);
                        return Ok(self.convert(base.row(row), &ty, name.span, true));
                    }
                    let comps = elements.iter().map(|e| e.index).collect();
                    return Ok(base.row(row).swizzle(comps));
                }
                let m = self.reuse(base);
                let parts: Vec<Expr> = elements.iter().map(|e| e.read(m.clone())).collect();
                let ty = Type::vector(scalar, parts.len() as u8);
                Ok(Expr::construct(parts, ty))
            }
            Type::Array(_, n) if name.name == "Length" && self.dialect.fxc => Ok(Expr::uint(n)),
            other => Err(self.error(name.span, format!("{} has no members", type_name(&other)))),
        }
    }

    fn index_value(&mut self, i: &ast::Expr) -> R<Expr> {
        let v = self.expr(i)?;
        self.as_index(v, i.span)
    }

    fn as_index(&mut self, v: Expr, span: Span) -> R<Expr> {
        if v.ty.size() != Some(1) {
            return Err(self.error(
                span,
                format!("an index must be a number, found {}", type_name(&v.ty)),
            ));
        }
        let v = match v.ty {
            _ if is_integer(&v.ty) => v,
            _ => self.convert(v, &Type::INT, span, true),
        };
        Ok(v)
    }

    /// `base[index]`, where `mark` is the number of pending statements after the index.
    fn index(&mut self, mut base: Expr, mut index: Expr, mark: usize, span: Span) -> R<Expr> {
        let end = self.pending_len();
        self.settle([(&mut index, mark), (&mut base, end)].into_iter());
        // `float1` is `float` here.
        if matches!(base.ty, Type::Scalar(_)) {
            self.check_index(&index, &base.ty, span);
            return Ok(base);
        }
        if base.ty.element().is_none() {
            let message = format!("cannot index {}", type_name(&base.ty));
            return Err(self.error(span, message));
        }
        self.check_index(&index, &base.ty, span);
        Ok(base.at(index))
    }

    /// Reports a constant index that is out of bounds.
    fn check_index(&mut self, index: &Expr, ty: &Type, span: Span) {
        let len = match *ty {
            Type::Array(_, n) => n,
            Type::Vector(_, n) | Type::Matrix { rows: n, .. } => u32::from(n),
            Type::Scalar(_) => 1,
            _ => return,
        };
        let i = match self.value_of(index).as_deref() {
            Some([Literal::Int(i)]) => i64::from(*i),
            Some([Literal::Uint(i)]) => i64::from(*i),
            _ => return,
        };
        if !(0..i64::from(len)).contains(&i) {
            let message = format!("the index {i} is out of bounds for {}", type_name(ty));
            self.doubts.push(Diagnostic::error(span, message));
        }
    }

    // Places.

    /// The field `name` of the struct of the current method, also as `Base::x`.
    pub fn own_field(&self, name: &str) -> Option<(usize, Type, Option<Rc<BitField>>)> {
        self.field(self.this_struct?, name)
    }

    /// The struct `s` or the base of it that has the name `name` here.
    pub fn base_named(&self, s: usize, name: &str) -> Option<usize> {
        let mut chain = std::iter::successors(Some(s), |s| self.base_of.get(s).copied());
        let names = |s: usize| self.module.structs[s].name.as_str();
        let name = self.resolve_name(name, |n| chain.clone().any(|s| names(s) == n))?;
        chain.find(|&s| names(s) == name)
    }

    /// The path `e` starts at a field of the object, as in `Base<T>::x[1]`.
    pub fn starts_at_base(&self, e: &ast::Expr) -> bool {
        match &e.kind {
            K::Member(x, name) if matches!(x.kind, K::Specialize(..)) => {
                self.own_field(&name.name).is_some()
            }
            K::Member(x, _) | K::Index(x, _) => self.starts_at_base(x),
            _ => false,
        }
    }

    /// The field `name` of the object of the current method.
    pub fn this_field(&self, name: &str) -> Option<Target> {
        let (i, ty, bits) = self.own_field(name)?;
        let Some(Root::Local(this)) = self.lookup_scoped("this") else {
            return None;
        };
        Some(Target {
            place: Place {
                root: Root::Local(this),
                path: vec![Access::Field(i)],
            },
            ty,
            swizzle: None,
            bits,
        })
    }

    /// Fails when the global at the root of the path `e` has an unsupported declaration.
    fn supported_root(&mut self, e: &ast::Expr) -> R<()> {
        let Some(name) = super::root_name(e) else {
            return Ok(());
        };
        if self.lookup_scoped(name).is_some() || self.this_field(name).is_some() {
            return Ok(());
        }
        let known =
            |n: &str| self.globals.contains_key(n) || self.unsupported_names.contains_key(n);
        match self.resolve_name(name, known) {
            Some(key) => self.supported(&key),
            None => Ok(()),
        }
    }

    /// The place that `S<float>::x` names.
    fn static_place(&mut self, object: &ast::Expr, member: &ast::Ident) -> R<Target> {
        let name = self.static_member(object, member)?;
        self.place(&ast::Expr {
            kind: K::Ident(name),
            span: member.span,
        })
    }

    /// The assignment target that `e` names. Its writes count for the root.
    pub fn place(&mut self, e: &ast::Expr) -> R<Target> {
        let target = match &e.kind {
            K::Ident(name) => {
                let scoped = self.lookup_scoped(name);
                let global = match scoped {
                    Some(Root::Global(g)) => Some(g),
                    _ => self
                        .resolve_name(name, |n| self.globals.contains_key(n))
                        .map(|k| self.globals[&k]),
                };
                let field = if scoped.is_none() {
                    self.this_field(name)
                } else {
                    None
                };
                if let Some(Root::Local(id)) = scoped {
                    let state = self.state();
                    if state.consts.contains_key(&id) {
                        return Err(self.error(e.span, format!("`{name}` is `const`")));
                    }
                    state.locals[id].written = true;
                    Target {
                        place: Place {
                            root: Root::Local(id),
                            path: Vec::new(),
                        },
                        ty: state.locals[id].ty.clone(),
                        swizzle: None,
                        bits: None,
                    }
                } else if let Some(field) = field {
                    if let Root::Local(this) = field.place.root {
                        self.state().locals[this].written = true;
                    }
                    field
                } else if let Some(g) = global {
                    let global = &self.module.globals[g];
                    if global.space != Space::Private && !is_shared(global) {
                        let what = match global.space {
                            Space::Uniform => "a uniform",
                            Space::Const => "a constant",
                            _ => "a resource",
                        };
                        let message = format!("`{name}` is {what} and cannot be written");
                        return Err(self.error(e.span, message));
                    }
                    Target {
                        place: Place {
                            root: Root::Global(g),
                            path: Vec::new(),
                        },
                        ty: global.ty.clone(),
                        swizzle: None,
                        bits: None,
                    }
                } else if self.local_enumerator(name).is_some()
                    || self
                        .resolve_name(name, |n| self.enumerators.contains_key(n))
                        .is_some()
                {
                    return Err(self.error(
                        e.span,
                        format!("`{name}` is an enumerator and cannot be written"),
                    ));
                } else {
                    self.supported_root(e)?;
                    return Err(self.unknown(e.span, name, format!("unknown name `{name}`")));
                }
            }
            K::Member(x, name) if matches!(x.kind, K::Specialize(..)) => {
                self.static_place(x, name)?
            }
            K::Member(x, name) => {
                let mut t = self.place(x)?;
                if let Some(sw) = &t.swizzle {
                    let comps = parse_swizzle(&name.name)
                        .filter(|c| c.iter().all(|&i| usize::from(i) < sw.len()));
                    let Some(comps) = comps else {
                        return Err(self
                            .error(name.span, format!("`.{}` is not a swizzle here", name.name)));
                    };
                    t.swizzle = Some(comps.iter().map(|&i| sw[usize::from(i)]).collect());
                    return Ok(t);
                }
                match t.ty.clone() {
                    Type::Struct(s) => {
                        let Some((i, ty, bits)) = self.field(s, &name.name) else {
                            return Err(self.error(
                                name.span,
                                format!("the struct has no field `{}`", name.name),
                            ));
                        };
                        t.ty = ty;
                        t.bits = bits;
                        t.place.path.push(Access::Field(i));
                    }
                    Type::Vector(_, n) => {
                        let comps = parse_swizzle(&name.name).filter(|c| c.iter().all(|&i| i < n));
                        let Some(comps) = comps else {
                            return Err(self.error(
                                name.span,
                                format!(
                                    "`.{}` is not a swizzle of {}",
                                    name.name,
                                    type_name(&t.ty)
                                ),
                            ));
                        };
                        let mut unique = comps.clone();
                        unique.sort_unstable();
                        unique.dedup();
                        if unique.len() != comps.len() {
                            return Err(self.error(
                                name.span,
                                "a swizzle that is written cannot repeat a component",
                            ));
                        }
                        let component = |index| Component { row: None, index };
                        t.swizzle = Some(comps.into_iter().map(component).collect());
                    }
                    Type::Scalar(_) if matches!(name.name.as_str(), "x" | "r") => {}
                    Type::Matrix { rows, cols, .. } => {
                        let elements = matrix_elements(&name.name, rows, cols);
                        let Some(elements) = elements.filter(|e| distinct(e)) else {
                            let message = format!("`.{}` cannot be written", name.name);
                            return Err(self.error(name.span, message));
                        };
                        if let [one] = elements.as_slice() {
                            t.place = one.of(&t.place, &t.ty);
                            t.ty = Type::Scalar(t.ty.scalar().expect("a matrix"));
                        } else {
                            t.swizzle = Some(elements);
                        }
                    }
                    other => {
                        return Err(
                            self.error(name.span, format!("{} has no members", type_name(&other)))
                        );
                    }
                }
                t
            }
            K::Index(x, i) => self.element_place(x, i, e.span)?,
            K::Assign(op, target, value) => self.assign_to(*op, target, value, e.span)?,
            K::Unary(op @ (AstUnary::PreInc | AstUnary::PreDec), x) => {
                self.prefix_step(*op, x, e.span)?
            }
            _ => return Err(self.error(e.span, "this cannot be assigned")),
        };
        Ok(target)
    }

    /// The place `x[i]`.
    fn element_place(&mut self, x: &ast::Expr, i: &ast::Expr, span: Span) -> R<Target> {
        self.supported_root(x)?;
        let first = match self.object_first(x) {
            true => Some(self.object_place(x)?),
            false => None,
        };
        let start = self.pending_len();
        let resource = match &first {
            Some(t) => t.ty.resource().cloned(),
            None => self.path_resource(x),
        };
        let mut index = match resource {
            Some(Resource::Texture(t)) => self.texel_position(&t, i)?,
            _ => {
                let index = self.index_value(i)?;
                self.reuse(index)
            }
        };
        let mark = self.pending_len();
        let mut t = if let Some(mut t) = first {
            let inner = t.indexes().map(|i| (i, start));
            self.settle(inner.chain([(&mut index, mark)]));
            t
        } else {
            let mut t = self.object_place(x)?;
            let end = self.pending_len();
            let inner = t.indexes().map(|i| (i, end));
            self.settle(std::iter::once((&mut index, mark)).chain(inner));
            t
        };
        if t.ty.resource().is_some_and(|r| !r.writable()) {
            return Err(self.error(span, "this resource cannot be written"));
        }
        if let Some(picks) = &t.swizzle {
            let Some(value) = self.value_of(&index) else {
                return Err(self.unsupported(span, COMPUTED_PICK));
            };
            self.check_index(&index, &t.value_type(), span);
            let pick = fold::index(&value).and_then(|i| picks.get(i).cloned());
            t.swizzle = Some(pick.into_iter().collect());
            return Ok(t);
        }
        if matches!(t.ty, Type::Scalar(_)) {
            self.check_index(&index, &t.ty, span);
            return Ok(t);
        }
        let Some(ty) = t.ty.element() else {
            let message = format!("cannot index {}", type_name(&t.ty));
            return Err(self.error(span, message));
        };
        self.check_index(&index, &t.ty, span);
        let access = Access::Index(index);
        t.ty = ty;
        t.place.path.push(access);
        Ok(t)
    }

    /// The place of `x` in `x[i]`. A resource from a function gets a name.
    fn object_place(&mut self, x: &ast::Expr) -> R<Target> {
        let is_data = self.path_type(x).is_some_and(|t| !is_resource(&t));
        if is_data || !from_call(x) {
            return self.place(x);
        }
        let object = self.expr(x)?;
        if object.ty.resource().is_none() {
            return Err(self.error(x.span, "this cannot be assigned"));
        }
        let named = self.snapshot(object);
        Ok(self.target_of(named))
    }

    /// `x` runs before `i` in `x[i]`, so the indexes in `x` do too.
    fn object_first(&self, x: &ast::Expr) -> bool {
        match self.path_type(x) {
            Some(Type::Resource(r)) => !self.dialect.fxc || matches!(*r, Resource::Texture(_)),
            Some(Type::Vector(..) | Type::Matrix { .. }) => !self.dialect.fxc,
            // A vector: an array has a name.
            None => !self.dialect.fxc,
            _ => false,
        }
    }

    /// The current value of a target.
    pub fn read(&mut self, t: &Target) -> Expr {
        let root_ty = match t.place.root {
            Root::Local(id) => self.state().locals[id].ty.clone(),
            Root::Global(g) => self.module.globals[g].ty.clone(),
        };
        let mut value = Expr::var(t.place.root, root_ty);
        for access in &t.place.path {
            value = match access {
                Access::Field(i) => {
                    let Type::Struct(s) = value.ty else {
                        unreachable!("a field of a struct")
                    };
                    let ty = self.module.structs[s].fields[*i].ty.clone();
                    Expr {
                        kind: ExprKind::Field(Box::new(value), *i),
                        ty,
                    }
                }
                Access::Index(i) => value.at(i.clone()),
                Access::Component(c) => value.swizzle(vec![*c]),
            };
        }
        if let Some(bits) = &t.bits {
            return self.extract(value, bits);
        }
        match &t.swizzle {
            None => value,
            Some(sw) if sw.iter().all(|c| c.row.is_none()) => {
                value.swizzle(sw.iter().map(|c| c.index).collect())
            }
            Some(sw) => {
                let parts = sw.iter().map(|c| c.read(value.clone())).collect();
                Expr::construct(parts, t.value_type())
            }
        }
    }

    /// Stores a value of the target's type. A swizzle stores each component.
    pub fn store(&mut self, t: &Target, value: Expr, span: Span) {
        if let Root::Local(id) = t.place.root
            && is_resource(element(&t.ty))
        {
            self.state().renamed.insert(id);
        }
        if let Some(bits) = &t.bits {
            let word = Target {
                bits: None,
                ..t.clone()
            };
            let old = self.read(&word);
            let new = self.insert(old, value, bits);
            self.emit_stmt(Stmt::Assign(word.place, new), span);
            return;
        }
        let whole = Target {
            swizzle: None,
            ..t.clone()
        };
        if let Some(sw) = &t.swizzle
            && let old = self.read(&whole)
            && let Some(Resource::Texture(_)) = super::resources::path_resource_type(&old)
        {
            // A store to a texture writes the whole texel.
            let value = self.snapshot(value);
            let old = self.snapshot(old);
            let size = t.ty.size().unwrap_or(1);
            let parts = (0..size).map(|i| match sw.iter().position(|c| c.index == i) {
                Some(k) => value.clone().swizzle(vec![k as u8]),
                None => old.clone().swizzle(vec![i]),
            });
            let texel = Expr::construct(parts.collect(), t.ty.clone());
            self.emit_stmt(Stmt::Assign(t.place.clone(), texel), span);
            return;
        }
        match &t.swizzle {
            None => self.emit_stmt(Stmt::Assign(t.place.clone(), value), span),
            Some(sw) if sw.len() == 1 => {
                self.emit_stmt(Stmt::Assign(sw[0].of(&t.place, &t.ty), value), span);
            }
            Some(sw) => {
                let value = self.snapshot(value);
                for (k, c) in sw.iter().enumerate() {
                    let part = value.clone().swizzle(vec![k as u8]);
                    self.emit_stmt(Stmt::Assign(c.of(&t.place, &t.ty), part), span);
                }
            }
        }
    }

    // Calls.

    fn call(&mut self, callee: &ast::Expr, args: &[ast::Expr], span: Span) -> R<Expr> {
        let (function, targs) = match &callee.kind {
            K::Specialize(function, targs) => (&**function, Some(targs.as_slice())),
            _ => (callee, None),
        };
        let name = match &function.kind {
            K::Ident(name) => name,
            K::Member(object, method) if matches!(object.kind, K::Specialize(..)) => {
                let name = self.static_member(object, method)?;
                return self.named_call(&name, callee.span, targs, args, span);
            }
            K::Member(object, method) => {
                return self.method_call(object, method, targs, args, span);
            }
            _ => return Err(self.error(callee.span, "this cannot be called")),
        };
        self.named_call(name, callee.span, targs, args, span)
    }

    /// Calls what `name` means here. `at` is the place of the name.
    fn named_call(
        &mut self,
        name: &str,
        at: Span,
        targs: Option<&[ast::TypeArg]>,
        args: &[ast::Expr],
        span: Span,
    ) -> R<Expr> {
        let key = self.resolve_name(name, |n| {
            self.globals.contains_key(n)
                || self.functions.contains_key(n)
                || self.unsupported_names.contains_key(n)
                || self.templates.contains(n)
        });
        // In an instance, the types of the arguments find later functions too.
        let key = key.or_else(|| {
            let later = |n: &str| self.functions.contains_key(n);
            self.in_instance().then(|| self.find_name(name, later))?
        });
        if let Some(key) = &key {
            self.supported(key)?;
        }
        let global = key.as_ref().is_some_and(|k| self.globals.contains_key(k));
        if self.lookup_scoped(name).is_some() || self.this_field(name).is_some() || global {
            let object = ast::Expr {
                kind: K::Ident(name.to_string()),
                span: at,
            };
            let value = self.expr(&object)?;
            if matches!(value.ty, Type::Struct(_)) {
                return self.operator_call(value, &object, "()", args, span);
            }
            return Err(self.error(at, format!("`{name}` is a variable, not a function")));
        }
        let intrinsic = intrinsics::takes(name, args.len());
        let written = intrinsic_out_args(name, args.len());
        let overloads = key.map(|k| self.overloads(&k, targs)).unwrap_or_default();
        let user = |a: &Self| {
            // DXC does not look at functions when the intrinsic takes the arguments.
            let hidden = written.is_some() && a.dialect.short_circuit;
            let function = |&f: &usize| {
                let sig = &a.signatures[f];
                sig.method || (!hidden && sig.takes(args.len()))
            };
            let template = |&t: &usize| {
                let template = a.templates.get(t);
                template.is_method() || (!hidden && template.takes(args.len()))
            };
            overloads.functions.iter().any(function) || overloads.templates.iter().any(template)
        };
        if !overloads.is_empty() && (!intrinsic || user(self)) {
            let [statics, methods] = self.split_overloads(&overloads);
            if methods.is_empty() {
                return self.user_call(name, &statics, args, None, span);
            }
            // A method of the object of the current method.
            if self.this_struct.is_none() {
                if !statics.is_empty() {
                    return self.user_call(name, &statics, args, None, span);
                }
                return Err(self.error(at, format!("`{name}` is a method; call it on an object")));
            }
            if self.means_static(&statics, &methods, args.len(), at)? {
                return self.user_call(name, &statics, args, None, span);
            }
            if !self.takes(&methods, args.len() + 1) {
                let message = format!("no method `{name}` takes {}", arguments(args.len()));
                return Err(self.error(span, message));
            }
            let args = with_this(args, at);
            return self.user_call(name, &methods, &args, None, span);
        }
        self.intrinsic_call(name, args, span)
    }

    fn intrinsic_call(&mut self, name: &str, args: &[ast::Expr], span: Span) -> R<Expr> {
        if let Some(value) = self.memory_function(name, args, span)? {
            return Ok(value);
        }
        if let Some(value) = self.wave_function(name, args, span)? {
            return Ok(value);
        }
        let outs = intrinsic_out_args(name, args.len()).unwrap_or(&[]);
        let mut lowered = Vec::new();
        let mut marks = vec![self.pending_len()];
        let mut write_back = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let (value, place) = if outs.contains(&i) {
                let (value, place) = self.out_argument(a, &mut write_back)?;
                (value, Some(place))
            } else {
                (self.expr(a)?, None)
            };
            lowered.push(IntrinsicArg {
                value,
                place,
                span: a.span,
            });
            marks.push(self.pending_len());
        }
        let result = self.intrinsic(name, args, lowered, marks, span)?;
        for (target, tmp, arg_span) in write_back {
            let value = Expr {
                kind: ExprKind::Var(Root::Local(tmp)),
                ty: target.value_type(),
            };
            self.store(&target, value, arg_span);
        }
        Ok(result)
    }

    /// What a call of the qualified name `key`, with the arguments `targs` of a template,
    /// can mean here.
    fn overloads<'e>(&self, key: &str, targs: Option<&'e [ast::TypeArg]>) -> Overloads<'e> {
        let functions = self.functions.get(key).into_iter().flatten().copied();
        let by_argument = |f: usize| {
            let mut params = self.signatures[f].params.iter();
            self.in_instance() && params.any(|p| matches!(p.ty, Type::Struct(_)))
        };
        let functions = functions.filter(|&f| self.sees(self.signatures[f].at) || by_argument(f));
        let templates = self.templates.named(key).iter().copied();
        let seen = |&t: &usize| self.sees(self.templates.get(t).flat.at);
        Overloads {
            functions: functions.filter(|_| targs.is_none()).collect(),
            templates: templates.filter(seen).collect(),
            targs: targs.unwrap_or_default(),
        }
    }

    /// The ones that are not methods, and the methods.
    fn split_overloads<'e>(&self, all: &Overloads<'e>) -> [Overloads<'e>; 2] {
        [false, true].map(|method| {
            let functions = all.functions.iter().copied();
            let templates = all.templates.iter().copied();
            let templates = templates.filter(|&t| self.templates.get(t).is_method() == method);
            Overloads {
                functions: (functions.filter(|&f| self.signatures[f].method == method)).collect(),
                templates: templates.collect(),
                targs: all.targs,
            }
        })
    }

    /// A call with `count` arguments means one of the `statics`, and none of the `methods`.
    fn means_static(
        &mut self,
        statics: &Overloads<'_>,
        methods: &Overloads<'_>,
        count: usize,
        span: Span,
    ) -> R<bool> {
        let is_method = self.takes(methods, count + 1);
        if is_method && self.takes(statics, count) {
            let message = "a method and a `static` function with the same name and number of \
                           arguments are not supported";
            return Err(self.unsupported(span, message));
        }
        Ok(!is_method && !statics.is_empty())
    }

    /// Calls an intrinsic. `marks` tells where the first argument started and where each
    /// one ended.
    fn intrinsic(
        &mut self,
        name: &str,
        source: &[ast::Expr],
        mut args: Vec<IntrinsicArg>,
        marks: Vec<usize>,
        span: Span,
    ) -> R<Expr> {
        let parts = args.iter().zip(&marks[1..]);
        let parts = parts.map(|(a, mark)| (vec![&a.value], *mark)).collect();
        self.warn_order(marks[0], parts, span);
        let marks = marks.into_iter().skip(1);
        self.settle(args.iter_mut().zip(marks).map(|(a, m)| (&mut a.value, m)));
        let count = args.len();
        let scalars = args.iter().zip(source).filter_map(|(a, e)| {
            let scalar = a.value.ty.scalar()?;
            (scalar != scalar.base() || self.literal_type(e).is_none()).then_some(scalar)
        });
        let fxc = self.dialect.fxc;
        let scalar = scalars.reduce(|a, b| common_scalar(a, b, fxc));
        let mut scalar = scalar.unwrap_or(Scalar::Float);
        // An enum takes the type of the other arguments. Without one it is a float.
        if let (Scalar::Enum(_), "abs" | "clamp" | "dot" | "mad" | "max" | "min" | "mul") =
            (scalar, name)
        {
            let literals = source.iter().filter_map(|e| self.literal_type(e));
            scalar = literals.max().unwrap_or(Scalar::Float);
        }
        for (a, e) in args.iter_mut().zip(source) {
            self.adapt(e, &mut a.value, &Type::Scalar(scalar));
            if matches!(a.value.ty.scalar(), Some(Scalar::Enum(_))) && a.place.is_none() {
                let ty = a.value.ty.with_scalar(scalar);
                a.value = self.convert(a.value.clone(), &ty, a.span, true);
            }
        }
        args.iter_mut().for_each(|a| a.value.ty.erase());
        if let ("NonUniformResourceIndex", Some(state)) = (name, &mut self.func) {
            state.non_uniform = true;
        }
        match intrinsics::lower(self, name, args, span) {
            Lowered::Done(mut e) => {
                restore(&mut e.ty, intrinsic_scalar(name, scalar));
                Ok(e)
            }
            Lowered::Failed => Err(Reported),
            Lowered::NotIntrinsic => {
                let message = format!("unknown function `{name}` with {}", arguments(count));
                Err(self.unknown(span, name, message))
            }
        }
    }

    /// The intrinsic takes arguments of these types.
    fn intrinsic_fits(
        &mut self,
        name: &str,
        lowered: &[Option<(CallArg, usize)>],
        span: Span,
    ) -> bool {
        let mut args = Vec::new();
        for (arg, _) in lowered.iter().flatten() {
            let mut value = zero(&arg.ty());
            value.ty.erase();
            args.push(IntrinsicArg {
                value,
                place: None,
                span,
            });
        }
        let (errors, count) = (self.errors, self.diagnostics.len());
        let pending = self.pending_len();
        let result = intrinsics::lower(self, name, args, span);
        if let Some(state) = &mut self.func {
            state.pre.truncate(pending);
        }
        self.diagnostics.truncate(count);
        self.errors = errors;
        let fits = matches!(result, Lowered::Done(_));
        if fits {
            let message =
                format!("this calls the intrinsic `{name}` and not the function, as dxc does");
            self.warning(span, message);
        }
        fits
    }

    /// Adds the functions that `templates` give for these arguments to `candidates`.
    fn add_instances(
        &mut self,
        candidates: &mut Vec<usize>,
        templates: &[usize],
        targs: &[ast::TypeArg],
        args: &[ast::Expr],
        lowered: &[Option<(CallArg, usize)>],
        span: Span,
    ) -> R<()> {
        let types = lowered.iter().flatten().zip(args);
        let types: Vec<(Type, bool)> = types
            .map(|((arg, _), a)| (arg.ty(), self.literal_type(a).is_some()))
            .collect();
        for &t in templates {
            candidates.extend(self.function_instance(t, targs, &types, span)?);
        }
        Ok(())
    }

    /// An argument that an intrinsic writes: its value and its place.
    fn out_argument(
        &mut self,
        a: &ast::Expr,
        write_back: &mut Vec<(Target, usize, Span)>,
    ) -> R<(Expr, Place)> {
        self.takes_statements(a.span)?;
        let t = self.place(a)?;
        let later = write_back
            .iter()
            .any(|(o, ..)| o.place.root == t.place.root);
        if t.swizzle.is_some() || t.bits.is_some() || later {
            // The intrinsic writes a whole place; a part of one takes the value after, and so
            // does a place of the same variable, to keep the order.
            let ty = t.value_type();
            let tmp = self.new_local("", ty.clone());
            self.state().locals[tmp].written = true;
            self.emit_stmt(
                Stmt::Local {
                    id: tmp,
                    init: None,
                },
                a.span,
            );
            write_back.push((t, tmp, a.span));
            let place = Place {
                root: Root::Local(tmp),
                path: Vec::new(),
            };
            let value = Expr {
                kind: ExprKind::Var(place.root),
                ty,
            };
            Ok((value, place))
        } else {
            Ok((self.read(&t), t.place))
        }
    }

    /// A call `object.method(args)` of a method of the object's struct.
    fn method_call(
        &mut self,
        object: &ast::Expr,
        method: &ast::Ident,
        template: Option<&[ast::TypeArg]>,
        args: &[ast::Expr],
        span: Span,
    ) -> R<Expr> {
        if self.path_resource(object).is_some() {
            let object = self.expr(object)?;
            return self.resource_method(object, method, template, args, span);
        }
        let name = unqualified(&method.name);
        let all = self.methods.get(name).cloned();
        let all = all.unwrap_or_default();
        // Lowered once, as a place only when a method can write it.
        let writes =
            all.iter().any(|&f| self.writes_param(f, 0)) || self.inout_methods.contains(name);
        let receiver = if writes && self.writable_root(object) {
            CallArg::Place(self.place(object)?)
        } else {
            let value = self.expr(object)?;
            if value.ty.resource().is_some() {
                return self.resource_method(value, method, template, args, span);
            }
            CallArg::Value(value)
        };
        self.call_on(receiver, object, method, template, args, span)
    }

    /// Calls the operator `name` that the struct of `object` overloads.
    fn operator_call(
        &mut self,
        value: Expr,
        object: &ast::Expr,
        name: &str,
        args: &[ast::Expr],
        span: Span,
    ) -> R<Expr> {
        let method = ast::Ident {
            name: format!("operator{name}"),
            span,
        };
        self.call_on(CallArg::Value(value), object, &method, None, args, span)
    }

    /// Calls `method` on the lowered `receiver`, which is `object` in the source.
    fn call_on(
        &mut self,
        receiver: CallArg,
        object: &ast::Expr,
        method: &ast::Ident,
        template: Option<&[ast::TypeArg]>,
        args: &[ast::Expr],
        span: Span,
    ) -> R<Expr> {
        let plain = unqualified(&method.name);
        let all = self.methods.get(plain).cloned();
        let all = all.unwrap_or_default();
        let ty = receiver.ty();
        // The methods of the struct, or of the nearest base that has one with this
        // name: a method hides the ones of its bases.
        let mut class = match (&ty, method.name.rsplit_once("::")) {
            (Type::Struct(s), None) => Some(*s),
            (Type::Struct(s), Some((base, _))) if !self.dialect.fxc => self.base_named(*s, base),
            _ => None,
        };
        let mut overloads = Overloads::default();
        while let Some(s) = class
            && overloads.is_empty()
        {
            let this = Type::Struct(s);
            let name = qualify(&self.module.structs[s].name, plain);
            self.supported(&name)?;
            let mine = |&f: &usize| self.signatures[f].params[0].ty == this;
            let mine = all.iter().copied().filter(mine);
            let templates = self.templates.named(&name).iter().copied();
            let templates = templates.filter(|&t| self.templates.get(t).is_method());
            overloads = Overloads {
                functions: mine.filter(|_| template.is_none()).collect(),
                templates: templates.collect(),
                targs: template.unwrap_or_default(),
            };
            let [statics, _] = self.split_overloads(&self.overloads(&name, template));
            if !self.dialect.fxc
                && self.means_static(&statics, &overloads, args.len(), method.span)?
            {
                if let CallArg::Value(object) = receiver
                    && has_call(&object)
                {
                    self.emit_stmt(Stmt::Eval(object), span);
                }
                return self.user_call(&name, &statics, args, None, span);
            }
            class = self.base_of.get(&s).copied();
        }
        if overloads.is_empty() {
            let message = match ty {
                Type::Struct(s) => format!(
                    "the struct `{}` has no method `{}`",
                    self.module.structs[s].name, method.name
                ),
                other => format!("{} has no methods", type_name(&other)),
            };
            return Err(self.error(method.span, message));
        }
        if !self.takes(&overloads, args.len() + 1) {
            let message = format!(
                "no method `{}` takes {}",
                method.name,
                arguments(args.len())
            );
            return Err(self.error(span, message));
        }
        let with_object: Vec<ast::Expr> = std::iter::once(object).chain(args).cloned().collect();
        self.user_call(&method.name, &overloads, &with_object, Some(receiver), span)
    }

    /// `e` is a part of a resource that a shader can only read.
    fn is_read_only(&self, e: &ast::Expr) -> bool {
        let (K::Member(x, _) | K::Index(x, _)) = &e.kind else {
            return false;
        };
        self.path_resource(x).is_some_and(|r| !r.writable()) || self.is_read_only(x)
    }

    /// The variable at the root of the place `e` names can be written.
    fn writable_root(&self, e: &ast::Expr) -> bool {
        if self.is_read_only(e) {
            return false;
        }
        let Some(name) = super::root_name(e) else {
            return self.starts_at_base(e);
        };
        let private = |g: usize| {
            let global = &self.module.globals[g];
            global.space == Space::Private || is_shared(global)
        };
        match self.lookup_scoped(name) {
            Some(Root::Local(_)) => true,
            Some(Root::Global(g)) => private(g),
            None => {
                self.this_field(name).is_some()
                    || self
                        .resolve_name(name, |n| self.globals.contains_key(n))
                        .is_some_and(|k| private(self.globals[&k]))
            }
        }
    }

    /// Some function in `overloads` takes `count` arguments, with the object of a method.
    fn takes(&self, overloads: &Overloads<'_>, count: usize) -> bool {
        let mut functions = overloads.functions.iter();
        let mut templates = overloads.templates.iter();
        functions.any(|&f| self.signatures[f].takes(count))
            || templates.any(|&t| self.templates.get(t).takes(count))
    }

    /// A call argument: a place when the parameter writes it, otherwise a value.
    fn call_arg(&mut self, a: &ast::Expr, writes: bool) -> R<CallArg> {
        if writes {
            return Ok(CallArg::Place(self.place(a)?));
        }
        Ok(CallArg::Value(self.expr(a)?))
    }

    /// An argument that some overloads write: a place when it can be written,
    /// otherwise a value.
    fn overload_arg(&mut self, a: &ast::Expr, writes: bool) -> R<CallArg> {
        if writes
            && let K::Member(x, name) = &a.kind
            && parse_matrix_member(&name.name).is_some_and(|e| e.len() > 1)
        {
            // The value of several elements does not show that they are a place.
            let base = self.expr(x)?;
            if let Type::Matrix { rows, cols, .. } = base.ty
                && self.is_place(&base)
                && let Some(elements) = matrix_elements(&name.name, rows, cols)
                && distinct(&elements)
            {
                let mut target = self.target_of(base);
                target.swizzle = Some(elements);
                return Ok(CallArg::Place(target));
            }
            return Ok(CallArg::Value(self.member(base, name)?));
        }
        let value = self.expr(a)?;
        let named = matches!(a.kind, K::Ident(_) | K::Member(..) | K::Index(..));
        if writes && named && self.is_place(&value) {
            if let ExprKind::Index(x, i) = &value.kind
                && matches!(x.kind, ExprKind::Swizzle(..))
                && self.value_of(i).is_none()
            {
                return Err(self.unsupported(a.span, COMPUTED_PICK));
            }
            return Ok(CallArg::Place(self.target_of(value)));
        }
        Ok(CallArg::Value(value))
    }

    /// The value reads a variable or a part of one that can be written.
    fn is_place(&self, value: &Expr) -> bool {
        match &value.kind {
            ExprKind::Var(Root::Local(id)) => {
                let state = self.func.as_ref();
                state.is_some_and(|s| !s.consts.contains_key(id))
            }
            ExprKind::Var(Root::Global(g)) => {
                let global = &self.module.globals[*g];
                global.space == Space::Private || is_shared(global)
            }
            ExprKind::Field(x, _) | ExprKind::Index(x, _) => {
                x.ty.resource().is_none_or(Resource::writable) && self.is_place(x)
            }
            ExprKind::Swizzle(x, picks) => distinct(picks) && self.is_place(x),
            _ => false,
        }
    }

    /// The target that a value for which `is_place` holds reads.
    fn target_of(&mut self, value: Expr) -> Target {
        let ty = value.ty.clone();
        let mut target = match value.kind {
            ExprKind::Var(root) => {
                if let Root::Local(id) = root {
                    self.state().locals[id].written = true;
                }
                let path = Vec::new();
                Target {
                    place: Place { root, path },
                    ty,
                    swizzle: None,
                    bits: None,
                }
            }
            ExprKind::Field(x, i) => {
                let mut target = self.target_of(*x);
                target.place.path.push(Access::Field(i));
                Target { ty, ..target }
            }
            ExprKind::Index(x, i) => {
                let index = self.reuse(*i);
                let mut target = self.target_of(*x);
                if let Some(picks) = &target.swizzle {
                    let pick = self.value_of(&index).and_then(|i| fold::index(&i));
                    let pick = pick.and_then(|i| picks.get(i).copied());
                    target.swizzle = Some(pick.into_iter().collect());
                } else {
                    target.place.path.push(Access::Index(index));
                    target.ty = ty;
                }
                target
            }
            ExprKind::Swizzle(x, picks) => {
                let target = self.target_of(*x);
                let component = |&i: &u8| match &target.swizzle {
                    Some(outer) => outer[usize::from(i)],
                    None => Component {
                        row: None,
                        index: i,
                    },
                };
                let swizzle = Some(picks.iter().map(component).collect());
                Target { swizzle, ..target }
            }
            _ => unreachable!("checked by `is_place`"),
        };
        if matches!(target.ty, Type::Scalar(_)) {
            target.swizzle = None;
        }
        target
    }

    pub fn pending_len(&self) -> usize {
        self.func.as_ref().map_or(0, |s| s.pre.len())
    }

    /// Runs `f` with the statements it adds placed at `at` among the pending ones,
    /// and answers how many it added.
    fn insert_at<T>(&mut self, at: usize, f: impl FnOnce(&mut Self) -> R<T>) -> R<(T, usize)> {
        let tail = match self.func.as_mut() {
            Some(s) => s.pre.split_off(at),
            None => Vec::new(),
        };
        let before = self.pending_len();
        let result = f(self);
        let added = self.pending_len() - before;
        if let Some(s) = self.func.as_mut() {
            s.pre.extend(tail);
        }
        result.map(|t| (t, added))
    }

    /// The overload whose parameters fit the lowered arguments best, or `None` to call
    /// the `intrinsic` with this name.
    fn choose(
        &mut self,
        name: &str,
        many: &[usize],
        args: &[ast::Expr],
        lowered: &[Option<(CallArg, usize)>],
        intrinsic: bool,
        span: Span,
    ) -> R<Option<usize>> {
        // An `out` value converts from the parameter to the argument, which
        // must be a place.
        let cost = |p: &super::SigParam, a: &CallArg, literal: Option<Scalar>| {
            let t = a.ty();
            let base = self.base_cost(&t, &p.ty);
            let into = conversion_cost(&t, &p.ty, literal).or(base);
            let back = conversion_cost(&p.ty, &t, None).or(base);
            let same_size = components(&t) == components(&p.ty);
            match p.dir {
                ParamDir::In => into,
                _ if !matches!(a, CallArg::Place(_)) || !same_size => None,
                ParamDir::Out => back,
                ParamDir::InOut => into.zip(back).map(|(x, y)| plus(x, y)),
            }
        };
        let literals: Vec<Option<Scalar>> = args.iter().map(|a| self.literal_type(a)).collect();
        let costs: Vec<Option<Cost>> = many
            .iter()
            .map(|&f| {
                let params = self.signatures[f].params.iter();
                let args = lowered.iter().flatten().zip(&literals);
                params
                    .zip(args)
                    .map(|(p, ((a, _), literal))| cost(p, a, *literal))
                    .try_fold(Cost::default(), |sum, c| Some(plus(sum, c?)))
            })
            .collect();
        let least = costs.iter().flatten().min();
        let best: Vec<usize> = (0..many.len())
            .filter(|&i| costs[i].is_some() && costs[i].as_ref() == least)
            .collect();
        match best.as_slice() {
            [i] => Ok(Some(many[*i])),
            [] if intrinsic => Ok(None),
            [] if costs.iter().all(Option::is_none) => {
                let message = format!("no `{name}` takes arguments of these types");
                Err(self.error(span, message))
            }
            _ => Err(self.error(span, format!("the call to `{name}` is ambiguous"))),
        }
    }

    /// The value of a parameter without an argument.
    fn default_argument(
        &mut self,
        p: &super::SigParam,
        scope: &(String, usize),
        span: Span,
    ) -> R<Arg> {
        if p.dir != ParamDir::In {
            return Err(self.error(span, "an `out` parameter needs an argument"));
        }
        self.default_values += 1;
        if self.default_values > MAX_DEFAULT_VALUES {
            return Err(self.error(span, "too many default values of parameters"));
        }
        let default = p.default.clone().expect("checked by fits()");
        // Names in the value are the ones of the declaration, not the caller's locals.
        let names = self.func.as_mut().map(|s| {
            let scopes = std::mem::replace(&mut s.scopes, vec![Default::default()]);
            (scopes, std::mem::take(&mut s.local_names))
        });
        let outer = self.set_scope(scope.clone());
        let this_struct = self.this_struct.take();
        let v = self.expr(&default);
        self.this_struct = this_struct;
        self.set_scope(outer);
        if let Some((scopes, names)) = names {
            self.state().scopes = scopes;
            self.state().local_names = names;
        }
        let v = v?;
        Ok(Arg::Value(self.convert(v, &p.ty, span, false)))
    }

    /// The call of the function `index`, and the copies to its `out` arguments. `marks`
    /// are the numbers of pending statements before the first and after each argument.
    fn finish_call(
        &mut self,
        index: usize,
        mut call_args: Vec<Arg>,
        marks: Vec<usize>,
        mut outputs: Vec<Output>,
        span: Span,
    ) -> R<Expr> {
        let ret = self.signatures[index].ret.clone();
        let end = self.pending_len();
        let mut targets = outputs.iter_mut();
        let parts = call_args.iter().zip(&marks[1..]).map(|(arg, mark)| {
            let values = match arg {
                Arg::Value(v) => vec![v],
                Arg::Ref(_) => {
                    let output = targets.next().expect("an output for each reference");
                    output.target.indexes().map(|i| &*i).collect()
                }
            };
            (values, *mark)
        });
        let parts = parts.collect();
        self.warn_order(marks[0], parts, span);
        let marks = marks.into_iter().skip(1);
        let late = outputs.iter().filter(|o| o.late);
        let mut late: Vec<Expr> = late.map(|o| self.read(&o.target)).collect();
        // A method reads its object after the arguments.
        let object = match call_args.first() {
            Some(Arg::Value(v)) if self.signatures[index].method && is_path(v) => Some(v.clone()),
            _ => None,
        };
        let in_place = object.is_some();
        late.extend(object);
        let mut values = Vec::new();
        let mut targets = outputs.iter_mut();
        for (i, (arg, mark)) in call_args.iter_mut().zip(marks).enumerate() {
            match arg {
                Arg::Value(v) => {
                    let parts = if i == 0 && in_place {
                        path_indexes(v)
                    } else {
                        vec![v]
                    };
                    values.extend(parts.into_iter().map(|part| (part, mark)));
                }
                Arg::Ref(_) => {
                    let output = targets.next().expect("an output for each reference");
                    if output.late || !self.dialect.fxc {
                        values.extend(output.target.indexes().map(|i| (i, mark)));
                    }
                }
            }
        }
        values.extend(late.iter_mut().map(|v| (v, end)));
        self.settle(values.into_iter());
        for o in outputs.iter().filter(|o| o.late) {
            let init = Some(self.copy_in(o));
            self.emit_stmt(Stmt::Local { id: o.tmp, init }, o.span);
        }
        let params = self.signatures[index].params.iter();
        let mut results = params.filter(|p| p.dir != ParamDir::In).map(|p| &p.ty);
        if self.in_function()
            && (self.holds_resource(&ret).is_some()
                || results.any(|ty| self.holds_resource(ty).is_some()))
        {
            // The index of a resource in a result can be an argument.
            for arg in &mut call_args {
                if let Arg::Value(v) = arg
                    && (matches!(v.ty.scalar(), Some(Scalar::Int | Scalar::Uint))
                        || matches!(v.ty, Type::Struct(_)) && self.holds_resource(&v.ty).is_none())
                {
                    *v = self.snapshot(v.clone());
                }
            }
        }
        let call = Expr {
            kind: ExprKind::Call(index, call_args),
            ty: ret.clone(),
        };
        if outputs.is_empty() {
            return Ok(call);
        }
        let result = if ret == Type::Void {
            self.emit_stmt(Stmt::Eval(call), span);
            void()
        } else {
            let id = self.new_local("", ret.clone());
            self.emit_stmt(
                Stmt::Local {
                    id,
                    init: Some(call),
                },
                span,
            );
            Expr {
                kind: ExprKind::Var(Root::Local(id)),
                ty: ret.clone(),
            }
        };
        for o in outputs {
            let (target, arg_span) = (o.target, o.span);
            let ty = self.state().locals[o.tmp].ty.clone();
            let v = Expr {
                kind: ExprKind::Var(Root::Local(o.tmp)),
                ty: ty.clone(),
            };
            if let Some(base) = self.base_struct(&target.value_type(), &ty) {
                // The base part of a derived struct: its first fields.
                let fields = self.module.structs[base].fields.clone();
                for (i, f) in fields.into_iter().enumerate() {
                    let mut place = target.place.clone();
                    place.path.push(Access::Field(i));
                    let part = Expr {
                        kind: ExprKind::Field(Box::new(v.clone()), i),
                        ty: f.ty,
                    };
                    self.emit_stmt(Stmt::Assign(place, part), arg_span);
                }
                continue;
            }
            let to = target.value_type();
            // DXC lets one component of a longer value fill a scalar.
            let cut = to.size() == Some(1) && !self.dialect.fxc;
            if components(&ty) != components(&to) && !(cut && components(&ty) > Some(1)) {
                let (from, to) = (type_name(&ty), type_name(&to));
                let message = format!("an `out` value of type {from} cannot fill {to}");
                return Err(self.error(arg_span, message));
            }
            let v = self.convert(v, &to, arg_span, false);
            self.store(&target, v, arg_span);
        }
        Ok(result)
    }

    /// A call of a user function. `receiver` is the first argument, already lowered.
    fn user_call(
        &mut self,
        name: &str,
        overloads: &Overloads<'_>,
        args: &[ast::Expr],
        receiver: Option<CallArg>,
        span: Span,
    ) -> R<Expr> {
        let functions = overloads.functions.iter().copied();
        let mut candidates: Vec<usize> = functions
            .filter(|&f| self.signatures[f].takes(args.len()))
            .collect();
        let templates = overloads.templates.iter().copied();
        let templates: Vec<usize> = templates
            .filter(|&t| self.templates.get(t).takes(args.len()))
            .collect();
        // The function can have the name of an intrinsic that takes other types.
        let intrinsic = intrinsics::takes(name, args.len())
            && intrinsic_out_args(name, args.len()).is_none()
            && !candidates.iter().any(|&f| self.signatures[f].method);
        let start = self.pending_len();
        // With more than one candidate the arguments are lowered once, before the
        // choice, and what each parameter adds goes in where its argument ended.
        let mut lowered: Vec<Option<(CallArg, usize)>> = receiver
            .map(|r| Some((r, self.pending_len())))
            .into_iter()
            .collect();
        let index = match candidates.as_slice() {
            [] if templates.is_empty() => {
                let message = format!("no `{name}` takes {}", arguments(args.len()));
                return Err(self.error(span, message));
            }
            [one] if !intrinsic && templates.is_empty() => *one,
            _ => {
                for (i, a) in args.iter().enumerate().skip(lowered.len()) {
                    let template = |&t: &usize| {
                        let template = self.templates.get(t);
                        let object = i == 0 && template.is_method();
                        (object && self.inout_methods.contains(name)) || template.writes(i)
                    };
                    let writes = candidates.iter().any(|&f| self.writes_param(f, i))
                        || templates.iter().any(template);
                    let arg = self.overload_arg(a, writes)?;
                    lowered.push(Some((arg, self.pending_len())));
                }
                // DXC does not look at functions when the intrinsic takes the arguments.
                if intrinsic
                    && self.dialect.short_circuit
                    && self.intrinsic_fits(name, &lowered, span)
                {
                    candidates.clear();
                } else {
                    let targs = overloads.targs;
                    self.add_instances(&mut candidates, &templates, targs, args, &lowered, span)?;
                }
                match self.choose(name, &candidates, args, &lowered, intrinsic, span)? {
                    Some(index) => index,
                    None => {
                        let (mut values, mut marks) = (Vec::new(), vec![start]);
                        for ((arg, mark), a) in lowered.into_iter().flatten().zip(args) {
                            values.push(IntrinsicArg {
                                value: match arg {
                                    CallArg::Value(v) => v,
                                    CallArg::Place(t) => self.read(&t),
                                },
                                place: None,
                                span: a.span,
                            });
                            marks.push(mark);
                        }
                        return self.intrinsic(name, args, values, marks, span);
                    }
                }
            }
        };
        if !self.has_body(index) {
            return Err(self.unsupported(span, format!("`{name}` is declared but has no body")));
        }
        self.use_function(index);
        let sig = self.signatures[index].clone();
        let mut call_args = Vec::new();
        let mut marks = vec![start];
        let mut outputs = Vec::new();
        let mut shift = 0;
        for (i, p) in sig.params.iter().enumerate() {
            let Some(a) = args.get(i) else {
                call_args.push(self.default_argument(p, &sig.scope, span)?);
                marks.push(self.pending_len());
                continue;
            };
            let (arg, at) = match lowered.get_mut(i).and_then(Option::take) {
                Some((arg, mark)) => (arg, mark + shift),
                None => {
                    let writes = p.dir != ParamDir::In && !is_resource(element(&p.ty));
                    (self.call_arg(a, writes)?, self.pending_len())
                }
            };
            let (call_arg, added) = self.insert_at(at, |s| {
                if p.dir == ParamDir::In {
                    let v = match arg {
                        CallArg::Value(v) => v,
                        CallArg::Place(t) => s.read(&t),
                    };
                    let v = s.base_part(v, &p.ty);
                    return Ok(Arg::Value(s.convert(v, &p.ty, a.span, false)));
                }
                s.takes_statements(a.span)?;
                let target = match arg {
                    CallArg::Place(t) => t,
                    CallArg::Value(v) if is_resource(element(&v.ty)) && is_path(&v) => {
                        s.target_of(v)
                    }
                    CallArg::Value(_) => s.place(a)?,
                };
                let tmp = s.new_local("", p.ty.clone());
                s.state().locals[tmp].written = true;
                let copies = p.dir == ParamDir::InOut;
                let object = i == 0 && s.signatures[index].method;
                let output = Output {
                    late: copies && (object || s.is_reference(&target, &p.ty)),
                    target,
                    tmp,
                    span: a.span,
                };
                if !output.late {
                    let init = copies.then(|| s.copy_in(&output));
                    s.emit_stmt(Stmt::Local { id: tmp, init }, a.span);
                }
                outputs.push(output);
                Ok(Arg::Ref(tmp))
            })?;
            shift += added;
            call_args.push(call_arg);
            marks.push(at + added);
        }
        self.finish_call(index, call_args, marks, outputs, span)
    }

    /// The value that an `inout` parameter starts with.
    fn copy_in(&mut self, output: &Output) -> Expr {
        let ty = self.state().locals[output.tmp].ty.clone();
        let current = self.read(&output.target);
        let current = self.base_part(current, &ty);
        self.convert(current, &ty, output.span, false)
    }

    /// An `inout` parameter of type `ty` is a reference to `target` in dxc, so it has the
    /// value after all arguments. In fxc it has a copy from its place in the row.
    fn is_reference(&mut self, target: &Target, ty: &Type) -> bool {
        let whole = |e: &Expr| match &e.kind {
            ExprKind::Index(x, _) => !matches!(x.ty, Type::Vector(..)),
            _ => true,
        };
        !self.dialect.fxc
            && matches!(target.place.root, Root::Local(_))
            && target.swizzle.is_none()
            && target.ty == *ty
            && whole(&self.read(target))
    }

    fn has_body(&self, index: usize) -> bool {
        self.signatures[index].has_body
    }

    /// The struct `to`, when `from` is a struct derived from it.
    fn base_struct(&self, from: &Type, to: &Type) -> Option<usize> {
        match (from, to) {
            (Type::Struct(d), Type::Struct(b)) if d != b && self.derives_from(*d, *b) => Some(*b),
            _ => None,
        }
    }

    /// The cost of passing a derived struct for its base, or a struct or an array for
    /// another one with the same scalars.
    fn base_cost(&self, from: &Type, to: &Type) -> Option<Cost> {
        let converts = self.base_struct(from, to).is_some() || self.same_scalars(from, to);
        converts.then_some([0, 0, 0, 0, 0, 0, 1])
    }

    /// Both are structs or arrays, with the same scalars in the same order.
    fn same_scalars(&self, a: &Type, b: &Type) -> bool {
        let structs = &self.module.structs;
        a.is_aggregate()
            && b.is_aggregate()
            && fold::count(a, structs) == fold::count(b, structs)
            && fold::scalars(a, structs) == fold::scalars(b, structs)
    }

    /// The base part of a value of a derived struct, when `to` is its base.
    fn base_part(&mut self, v: Expr, to: &Type) -> Expr {
        let Some(base) = self.base_struct(&v.ty, to) else {
            return v;
        };
        let v = self.reuse(v);
        let parts = self.module.structs[base]
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| Expr {
                kind: ExprKind::Field(Box::new(v.clone()), i),
                ty: f.ty.clone(),
            })
            .collect();
        Expr {
            kind: ExprKind::Construct(parts),
            ty: to.clone(),
        }
    }
}

/// Gives `ty` the component type `scalar` that `Type::erase` replaced.
fn restore(ty: &mut Type, scalar: Scalar) {
    if ty.scalar() == Some(scalar.base()) {
        *ty = ty.with_scalar(scalar);
    }
}

/// The type of the result of an intrinsic on components of the type `scalar`, when its
/// components have the same `base`.
fn intrinsic_scalar(name: &str, scalar: Scalar) -> Scalar {
    match name {
        "asfloat16" => Scalar::Float16,
        "asint16" | "unpack_s8s16" => Scalar::Int16,
        "asuint16" | "unpack_u8u16" => Scalar::Uint16,
        "countbits" | "firstbithigh" | "firstbitlow" | "reversebits" | "sign" => scalar.base(),
        "abs" | "clamp" | "dot" | "fma" | "mad" | "max" | "min" | "mul" | "rcp" | "saturate" => {
            scalar
        }
        _ if scalar == Scalar::Double => Scalar::Float,
        _ => scalar,
    }
}

/// The components are ints or uints.
fn is_integer(ty: &Type) -> bool {
    let base = ty.scalar().map(Scalar::base);
    matches!(base, Some(Scalar::Int | Scalar::Uint))
}

/// The component type of an arithmetic type.
fn a_scalar(ty: &Type) -> Scalar {
    ty.scalar().unwrap_or(Scalar::Float)
}

impl Lowerer for Analyzer<'_> {
    fn dialect(&self) -> &Dialect {
        self.dialect
    }

    fn stage(&self) -> Stage {
        self.stage
    }

    fn coerce(&mut self, value: Expr, to: &Type, span: Span) -> Expr {
        self.convert(value, to, span, false)
    }

    fn constant(&self, value: &Expr) -> Option<Vec<Literal>> {
        self.value_of(value).map(|v| v.to_vec())
    }

    fn error(&mut self, span: Span, message: String) {
        Analyzer::error(self, span, message);
    }

    fn unsupported(&mut self, span: Span, message: String) {
        Analyzer::unsupported(self, span, message);
    }

    fn stage_error(&mut self, span: Span, message: String) {
        Analyzer::stage_error(self, span, message);
    }

    fn temp(&mut self, value: Expr) -> Expr {
        self.snapshot(value)
    }

    fn emit(&mut self, stmt: Stmt, span: Span) {
        self.emit_stmt(stmt, span);
    }
}
