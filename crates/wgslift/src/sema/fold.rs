//! Evaluates const-expressions with the rules of HLSL. WGSL evaluates them when it
//! creates the shader and rejects a result that is infinite, NaN or out of range,
//! where HLSL has a value, so those are replaced by the value.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use super::const_expr_builtin;
use crate::ir::{
    Access, BinaryOp, Expr, ExprKind, Function, Global, Literal, Local, Module, Place, Root, Space,
    Stmt, StructDef, UnaryOp,
};
use crate::types::{Resource, Scalar, Type};
use crate::wgsl::written_locals;

/// The scalar components of a constant, in HLSL order.
#[derive(Debug, Clone)]
pub(crate) struct Value {
    all: Rc<[Literal]>,
    range: Range<usize>,
}

impl Value {
    fn new(components: Vec<Literal>) -> Value {
        Value {
            range: 0..components.len(),
            all: components.into(),
        }
    }

    /// Part `index` of a value that is made of parts of `len` components.
    fn part(&self, index: usize, len: usize) -> Option<Value> {
        let start = index
            .checked_mul(len)?
            .checked_add(self.range.start)
            .filter(|s| s + len <= self.range.end)?;
        Some(Value {
            all: self.all.clone(),
            range: start..start + len,
        })
    }

    /// Zero in every component of `ty`.
    pub fn zero(ty: &Type, structs: &[StructDef]) -> Value {
        let zero = |scalar| convert(Literal::Int(0), scalar, &mut true);
        Value::new(scalars(ty, structs).into_iter().map(zero).collect())
    }

    /// This value of `count` components with the ones in `range` from `part`.
    pub fn with(&self, count: usize, range: &Range<usize>, part: &Value) -> Option<Value> {
        let component = |i: usize| match range.contains(&i) {
            true => part.at(i - range.start),
            false => self.at(i),
        };
        (0..count)
            .map(component)
            .collect::<Option<_>>()
            .map(Value::new)
    }

    /// Component `i`; a scalar stands for all components.
    fn at(&self, i: usize) -> Option<Literal> {
        self.get(if self.len() == 1 { 0 } else { i }).copied()
    }

    fn floats(&self) -> Option<Vec<f32>> {
        self.iter().map(|c| float(*c)).collect()
    }
}

impl std::ops::Deref for Value {
    type Target = [Literal];

    fn deref(&self) -> &[Literal] {
        &self.all[self.range.clone()]
    }
}

/// Elements of 2048 bytes, the largest of Direct3D, up to this one have an offset that fits
/// into a `u32`. The HLSL writer of naga multiplies a constant index without a check.
const MAX_BUFFER_INDEX: usize = 1 << 21;

/// The built-ins that naga cannot evaluate in the value of a global. It cannot
/// evaluate `bitcast` there either.
const NOT_IN_GLOBALS: [&str; 16] = [
    "determinant",
    "extractBits",
    "faceForward",
    "insertBits",
    "mix",
    "pack4xI8",
    "pack4xI8Clamp",
    "pack4xU8",
    "pack4xU8Clamp",
    "reflect",
    "refract",
    "smoothstep",
    "transpose",
    "unpack2x16float",
    "unpack4xI8",
    "unpack4xU8",
];

/// What folding an expression found.
#[derive(Default)]
struct Folded {
    value: Option<Value>,
    /// The expression holds an infinity or NaN, so it is not a const-expression.
    special: bool,
}

pub(crate) struct Folder<'a> {
    structs: &'a [StructDef],
    /// The globals whose constants are read on demand.
    globals: &'a [Global],
    constants: HashMap<usize, Folded>,
    /// The `const` locals of the function.
    locals: Option<&'a Locals>,
    /// The locals that the function being folded never writes.
    lets: Locals,
    /// Those of them that are integer vectors with a constant 0 in a component.
    zeros: HashSet<usize>,
    /// The types of all locals of that function.
    types: Vec<Type>,
    /// The constants that become variables of that function, with the first new local.
    variables: Vec<Expr>,
    /// The expression is the value of a global.
    in_global: bool,
}

/// `const` locals, with their values when these are constant.
type Locals = HashMap<usize, Option<Value>>;

/// The index that a constant gives.
pub(super) fn index(value: &[Literal]) -> Option<usize> {
    match *value.first()? {
        Literal::Int(i) => usize::try_from(i).ok(),
        Literal::Uint(i) => Some(i as usize),
        _ => None,
    }
}

/// An integer constant with a 0 in it.
fn is_zero(value: &[Literal]) -> bool {
    value.contains(&Literal::Int(0)) || value.contains(&Literal::Uint(0))
}

/// The value of `e`, when it is a constant.
pub(crate) fn value(e: &Expr, module: &Module, locals: Option<&Locals>) -> Option<Value> {
    let mut folder = Folder {
        structs: &module.structs,
        globals: &module.globals,
        constants: HashMap::new(),
        locals,
        lets: HashMap::new(),
        zeros: HashSet::new(),
        types: Vec::new(),
        variables: Vec::new(),
        in_global: false,
    };
    folder.fold(&mut e.clone()).value
}

/// Replaces the const-expressions that WGSL rejects. With `finite` an infinity
/// becomes the largest number and NaN becomes 0. Otherwise they stay, and a
/// constant that holds one becomes a private variable.
pub(crate) fn fold_module(module: &mut Module, finite: bool) {
    let mut folder = Folder {
        structs: &module.structs,
        globals: &[],
        constants: HashMap::new(),
        locals: None,
        lets: HashMap::new(),
        zeros: HashSet::new(),
        types: Vec::new(),
        variables: Vec::new(),
        in_global: true,
    };
    for (g, global) in module.globals.iter_mut().enumerate() {
        if let Some(value) = &mut global.entry_init {
            folder.fold(value);
        }
        if let Some(value) = &mut global.init {
            let folded = folder.fold(value);
            let special = folded.special;
            if global.space == Space::Const {
                folder.constants.insert(g, folded);
            }
            if special && !finite {
                global.space = Space::Private;
                global.entry_init = global.init.take();
            }
        }
    }
    folder.in_global = false;
    folder.globals = &module.globals;
    for f in &mut module.functions {
        folder.function(f);
    }
    if finite {
        super::visit_module_mut(module, &|e| {
            if let ExprKind::Literal(Literal::Float(f)) = &mut e.kind {
                *f = if f.is_nan() {
                    0.0
                } else {
                    f.clamp(f32::MIN, f32::MAX)
                };
            }
        });
    }
}

impl Folder<'_> {
    fn function(&mut self, f: &mut Function) {
        self.types = f.locals.iter().map(|l| l.ty.clone()).collect();
        let mut written = HashSet::new();
        written_locals(&f.body, &mut written);
        self.lets.clear();
        self.zeros.clear();
        self.block(&mut f.body, &written);
        let mut start = Vec::new();
        for value in self.variables.drain(..) {
            let id = f.locals.len();
            f.locals.push(Local {
                name: String::new(),
                ty: value.ty.clone(),
                written: true,
            });
            start.push(Stmt::Local { id, init: None });
            let place = Place {
                root: Root::Local(id),
                path: Vec::new(),
            };
            start.push(Stmt::Assign(place, value));
        }
        f.body.splice(0..0, start);
    }

    fn block(&mut self, block: &mut [Stmt], written: &HashSet<usize>) {
        for s in block {
            match s {
                Stmt::Local { id, init } => {
                    let value = init.as_mut().and_then(|e| self.fold(e).value);
                    if let Some(init) = init
                        && !written.contains(id)
                    {
                        if value.is_none() && self.holds_zero(init) {
                            self.zeros.insert(*id);
                        }
                        self.lets.insert(*id, value);
                    }
                }
                Stmt::Assign(place, value) => {
                    self.place(place);
                    self.fold(value);
                }
                Stmt::Eval(e) | Stmt::Return(Some(e)) => {
                    self.fold(e);
                }
                Stmt::If(cond, a, b) => {
                    self.fold(cond);
                    self.block(a, written);
                    self.block(b, written);
                }
                Stmt::Loop {
                    body,
                    continuing,
                    break_if,
                } => {
                    self.block(body, written);
                    self.block(continuing, written);
                    if let Some(e) = break_if {
                        self.fold(e);
                    }
                }
                Stmt::Switch(e, cases) => {
                    self.fold(e);
                    for (_, b) in cases {
                        self.block(b, written);
                    }
                }
                Stmt::Block(b) => self.block(b, written),
                Stmt::Return(None) | Stmt::Break | Stmt::Continue | Stmt::Discard => {}
            }
        }
    }

    /// Folds the indexes of `place`.
    fn place(&mut self, place: &mut Place) {
        let mut ty = match place.root {
            Root::Local(id) => self.types.get(id).cloned(),
            Root::Global(g) => self.globals.get(g).map(|g| g.ty.clone()),
        };
        for access in &mut place.path {
            ty = match (access, ty) {
                (Access::Index(i), ty) => {
                    let at = self.fold(i).value;
                    if let (Some(at), Some(ty)) = (at, &ty) {
                        self.in_bounds(i, &at, ty);
                    }
                    ty.and_then(|t| t.element())
                }
                (Access::Field(i), Some(Type::Struct(s))) => {
                    Some(self.structs[s].fields[*i].ty.clone())
                }
                _ => None,
            };
        }
    }

    /// Whether the constant index `at` exists in a value of type `ty`. WGSL rejects one that
    /// does not, also where it never runs, so such an index becomes a variable.
    fn in_bounds(&mut self, i: &mut Expr, at: &Value, ty: &Type) -> bool {
        let len = match *ty {
            Type::Array(_, n) => n as usize,
            Type::Vector(_, n) | Type::Matrix { rows: n, .. } => usize::from(n),
            Type::Resource(ref r) if matches!(**r, Resource::Buffer { .. }) => MAX_BUFFER_INDEX,
            _ => return true,
        };
        let inside = len == 0 || index(at).is_some_and(|at| at < len);
        if !inside {
            *i = self.variable(at, &i.ty);
        }
        inside
    }

    /// A variable with a constant value, which WGSL does not use while it creates the shader.
    fn variable(&mut self, value: &Value, ty: &Type) -> Expr {
        let value = literal(value, ty, self.structs);
        let known = self.variables.iter().position(|v| *v == value);
        let i = known.unwrap_or_else(|| {
            self.variables.push(value);
            self.variables.len() - 1
        });
        Expr::var(Root::Local(self.types.len() + i), ty.clone())
    }

    /// `e`, which is no constant, is an integer vector with a constant 0 in a component.
    fn holds_zero(&mut self, e: &mut Expr) -> bool {
        match &mut e.kind {
            ExprKind::Var(Root::Local(id)) => self.zeros.contains(id),
            ExprKind::Construct(parts) if matches!(e.ty, Type::Vector(..)) => {
                parts.iter_mut().any(|part| match self.fold(part).value {
                    Some(value) => is_zero(&value),
                    None => self.holds_zero(part),
                })
            }
            _ => false,
        }
    }

    fn fold(&mut self, e: &mut Expr) -> Folded {
        let mut special = false;
        let mut valid = true;
        let mut parts = Vec::new();
        super::children_mut(e, &mut |x| {
            let folded = self.fold(x);
            special |= folded.special;
            parts.push(folded.value);
        });
        let chosen = match (&e.kind, parts.first()) {
            (ExprKind::Select { cond, .. }, Some(Some(value)))
                if matches!(cond.ty, Type::Scalar(_)) =>
            {
                value.first().copied()
            }
            _ => None,
        };
        let Some(value) = self.apply(e, parts, &mut special, &mut valid) else {
            return Folded {
                value: None,
                special,
            };
        };
        let not_finite = |c: &Literal| matches!(c, Literal::Float(f) if !f.is_finite());
        if (special || !valid || value.iter().any(not_finite))
            && e.ty.is_numeric()
            && !matches!(e.kind, ExprKind::Literal(_))
        {
            *e = literal(&value, &e.ty, self.structs);
            special = false;
        }
        special |= value.iter().any(not_finite);
        // naga cannot compute every constant `select`.
        if let ExprKind::Select { accept, reject, .. } = &e.kind {
            *e = match chosen {
                Some(Literal::Bool(true)) => (**accept).clone(),
                Some(_) => (**reject).clone(),
                None => literal(&value, &e.ty, self.structs),
            };
        }
        Folded {
            value: Some(value),
            special,
        }
    }

    /// Computes the value of `e` from the values of its parts. `special` tells that a
    /// part holds an infinity or NaN, and `valid` that WGSL can compute the value.
    fn apply(
        &mut self,
        e: &mut Expr,
        parts: Vec<Option<Value>>,
        special: &mut bool,
        valid: &mut bool,
    ) -> Option<Value> {
        let mut parts = parts.into_iter();
        let mut part = || parts.next().flatten();
        let count = |ty: &Type| count(ty, self.structs);
        let n = count(&e.ty);
        let components = match &mut e.kind {
            ExprKind::Literal(l) => vec![*l],
            ExprKind::Var(Root::Global(g)) => {
                let folded = self.constant(*g)?;
                *special |= folded.special;
                return folded.value.clone();
            }
            ExprKind::Var(Root::Local(id)) => {
                let known = self.lets.get(id).or_else(|| self.locals?.get(id));
                return known?.clone();
            }
            ExprKind::Field(x, i) => {
                let Type::Struct(s) = x.ty else { return None };
                let fields = &self.structs[s].fields;
                let start = fields[..*i].iter().map(|f| count(&f.ty)).sum::<usize>();
                let x = part()?;
                let start = x.range.start + start;
                return Some(Value {
                    range: start..start + n,
                    ..x
                });
            }
            ExprKind::Index(x, i) => {
                let (value, at) = (part(), part()?);
                if !self.in_bounds(i, &at, &x.ty) {
                    return None;
                }
                return value?.part(index(&at)?, n);
            }
            ExprKind::Swizzle(_, picks) => {
                let x = part()?;
                let picks = picks.iter().map(|&i| x.get(usize::from(i)).copied());
                picks.collect::<Option<_>>()?
            }
            ExprKind::Splat(_) => vec![*part()?.first()?; n],
            // The zero value, such as `u32()`.
            ExprKind::Construct(list) if list.is_empty() => {
                vec![convert(Literal::Int(0), e.ty.scalar()?, valid); n]
            }
            ExprKind::Construct(_) => {
                let mut all = Vec::with_capacity(n);
                for x in parts {
                    all.extend_from_slice(&x?);
                }
                all
            }
            ExprKind::Constant(..) => return part(),
            ExprKind::Convert(_) => {
                let to = e.ty.scalar()?;
                let x = part()?;
                x.iter().map(|c| convert(*c, to, valid)).collect()
            }
            ExprKind::Bitcast(_) => {
                let to = e.ty.scalar()?;
                *valid &= !self.in_global;
                part()?.iter().map(|c| bits(*c, to)).collect()
            }
            ExprKind::Unary(op, _) => {
                let x = part()?;
                let one = |c: &Literal| unary(*op, *c, valid);
                x.iter().map(one).collect::<Option<_>>()?
            }
            ExprKind::Binary(op, a, b) => {
                let (left, right) = (part(), part());
                if let (BinaryOp::Shl | BinaryOp::Shr, None, Some(by)) = (*op, &left, &right) {
                    // HLSL shifts by the low 5 bits, and WGSL rejects a constant above.
                    let low = |c: &Literal| match c {
                        Literal::Uint(u) => Literal::Uint(u % 32),
                        other => *other,
                    };
                    let masked: Vec<Literal> = by.iter().map(low).collect();
                    if masked != by[..] {
                        **b = literal(&masked, &b.ty, self.structs);
                    }
                }
                if let (BinaryOp::Shl | BinaryOp::Shr, None, ExprKind::Construct(parts)) =
                    (*op, &right, &mut b.kind)
                {
                    for part in parts {
                        if let ExprKind::Literal(Literal::Uint(count)) = &mut part.kind {
                            *count %= 32;
                        }
                    }
                }
                if matches!(op, BinaryOp::Div | BinaryOp::Rem) {
                    match &right {
                        Some(by) if is_zero(by) => {
                            **b = self.variable(by, &b.ty);
                            return None;
                        }
                        None if self.holds_zero(b) => {
                            // naga looks through a constructor and a `let`, but not through this.
                            let ty = b.ty.clone();
                            let divisor = std::mem::replace(&mut **b, Expr::uint(0));
                            **b = Expr {
                                kind: ExprKind::Bitcast(Box::new(divisor)),
                                ty,
                            };
                        }
                        _ => {}
                    }
                }
                let (left, right) = (left?, right?);
                if *op == BinaryOp::MatMul {
                    let floats = mat_mul(&a.ty, &b.ty, &left.floats()?, &right.floats()?)?;
                    floats.into_iter().map(computed).collect()
                } else {
                    let one = |i| binary(*op, left.at(i)?, right.at(i)?, valid);
                    (0..n).map(one).collect::<Option<_>>()?
                }
            }
            ExprKind::Select { .. } => {
                let (cond, accept, reject) = (part()?, part(), part());
                // The value of a global has no effects, so the other side is not needed.
                if !self.in_global && (accept.is_none() || reject.is_none()) {
                    return None;
                }
                let pick = |i| match cond.at(i)? {
                    Literal::Bool(true) => accept.as_ref()?.at(i),
                    _ => reject.as_ref()?.at(i),
                };
                (0..n).map(pick).collect::<Option<_>>()?
            }
            ExprKind::Builtin(name, _) => {
                if !const_expr_builtin(name) {
                    return None;
                }
                let args = parts.collect::<Option<Vec<_>>>()?;
                *valid &= !(self.in_global && NOT_IN_GLOBALS.contains(name));
                if let ("transpose", Type::Matrix { rows, cols, .. }) = (*name, &e.ty) {
                    let (rows, cols) = (usize::from(*rows), usize::from(*cols));
                    let from = (0..n).map(|i| args[0][i % cols * rows + i / cols]);
                    return Some(Value::new(from.collect()));
                }
                builtin(name, &args, n, valid)?
            }
            ExprKind::Address(_) | ExprKind::Call(..) | ExprKind::Sample { .. } => return None,
        };
        Some(Value::new(components))
    }

    fn constant(&mut self, g: usize) -> Option<&Folded> {
        if !self.constants.contains_key(&g) {
            let global = self.globals.get(g)?;
            if global.space != Space::Const {
                return None;
            }
            let folded = self.fold(&mut global.init.clone()?);
            self.constants.insert(g, folded);
        }
        self.constants.get(&g)
    }
}

/// The number of scalar components of a type.
pub(crate) fn count(ty: &Type, structs: &[StructDef]) -> usize {
    match ty {
        Type::Void | Type::Sampler(_) | Type::Resource(_) => 0,
        Type::Scalar(_) | Type::Atomic(_) => 1,
        Type::Vector(_, n) => usize::from(*n),
        Type::Matrix { rows, cols, .. } => usize::from(rows * cols),
        Type::Array(element, n) => count(element, structs) * *n as usize,
        Type::Struct(s) => {
            let fields = structs[*s].fields.iter();
            fields.map(|f| count(&f.ty, structs)).sum()
        }
    }
}

/// The WGSL types of the scalar components of a type.
pub(crate) fn scalars(ty: &Type, structs: &[StructDef]) -> Vec<Scalar> {
    match ty {
        Type::Array(element, n) => scalars(element, structs).repeat(*n as usize),
        Type::Struct(s) => {
            let fields = structs[*s].fields.iter();
            fields.flat_map(|f| scalars(&f.ty, structs)).collect()
        }
        _ => ty
            .scalar()
            .map(Scalar::base)
            .into_iter()
            .cycle()
            .take(count(ty, structs))
            .collect(),
    }
}

/// The value of type `ty` with these components.
pub(crate) fn literal(components: &[Literal], ty: &Type, structs: &[StructDef]) -> Expr {
    let mut rest = components;
    let mut part = |ty: &Type| {
        let (part, tail) = rest.split_at(count(ty, structs));
        rest = tail;
        literal(part, ty, structs)
    };
    match ty {
        Type::Array(element, n) => {
            let parts = (0..*n).map(|_| part(element)).collect();
            return Expr::construct(parts, ty.clone());
        }
        Type::Struct(s) => {
            let parts = structs[*s].fields.iter().map(|f| part(&f.ty)).collect();
            return Expr::construct(parts, ty.clone());
        }
        _ => {}
    }
    let one = |l: Literal| Expr {
        kind: ExprKind::Literal(l),
        ty: Type::Scalar(ty.scalar().expect("a numeric type")),
    };
    match ty {
        Type::Vector(..) if components.iter().all(|c| *c == components[0]) => Expr {
            kind: ExprKind::Splat(Box::new(one(components[0]))),
            ty: ty.clone(),
        },
        _ => super::expr::from_scalars(components.iter().map(|c| one(*c)).collect(), ty),
    }
}

fn float(c: Literal) -> Option<f32> {
    match c {
        Literal::Float(f) => Some(f),
        _ => None,
    }
}

/// The result of a computation. The bits of its NaN depend on the machine that runs
/// this code, so all are one; only `asfloat` gives another NaN.
fn computed(f: f32) -> Literal {
    Literal::Float(if f.is_nan() { f32::NAN } else { f })
}

/// The conversion of a component, where a float saturates to the integer range.
pub(super) fn convert(c: Literal, to: Scalar, valid: &mut bool) -> Literal {
    let number = match c {
        Literal::Float(f) => f64::from(f),
        Literal::Int(i) => f64::from(i),
        Literal::Uint(u) => f64::from(u),
        Literal::Bool(b) => f64::from(u8::from(b)),
    };
    let whole = number.trunc();
    match (c, to.base()) {
        (_, Scalar::Bool) => Literal::Bool(number != 0.0),
        (Literal::Uint(u), Scalar::Int) => Literal::Int(u as i32),
        (Literal::Int(i), Scalar::Uint) => Literal::Uint(i as u32),
        (_, Scalar::Int) => {
            *valid &= whole >= f64::from(i32::MIN) && whole <= f64::from(i32::MAX);
            Literal::Int(number as i32)
        }
        (_, Scalar::Uint) => {
            *valid &= whole >= 0.0 && whole <= f64::from(u32::MAX);
            Literal::Uint(number as u32)
        }
        _ => Literal::Float(number as f32),
    }
}

/// The bits of a component as another type.
fn bits(c: Literal, to: Scalar) -> Literal {
    let (_, bits) = c.bits();
    match to.base() {
        Scalar::Int => Literal::Int(bits as i32),
        Scalar::Uint | Scalar::Bool => Literal::Uint(bits),
        _ => Literal::Float(f32::from_bits(bits)),
    }
}

fn unary(op: UnaryOp, c: Literal, valid: &mut bool) -> Option<Literal> {
    Some(match (op, c) {
        (UnaryOp::Neg, Literal::Float(f)) => Literal::Float(-f),
        (UnaryOp::Neg, Literal::Int(i)) => {
            *valid &= i != i32::MIN;
            Literal::Int(i.wrapping_neg())
        }
        (UnaryOp::Not, Literal::Bool(b)) => Literal::Bool(!b),
        (UnaryOp::BitNot, Literal::Int(i)) => Literal::Int(!i),
        (UnaryOp::BitNot, Literal::Uint(u)) => Literal::Uint(!u),
        _ => return None,
    })
}

fn binary(op: BinaryOp, a: Literal, b: Literal, valid: &mut bool) -> Option<Literal> {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let order = match (a, b) {
        (Literal::Float(a), Literal::Float(b)) => a.partial_cmp(&b),
        (Literal::Int(a), Literal::Int(b)) => Some(a.cmp(&b)),
        (Literal::Uint(a), Literal::Uint(b)) => Some(a.cmp(&b)),
        (Literal::Bool(a), Literal::Bool(b)) => Some(a.cmp(&b)),
        _ => None,
    };
    let compared = match op {
        BinaryOp::Eq => Some(order == Some(Equal)),
        BinaryOp::Ne => Some(order != Some(Equal)),
        BinaryOp::Lt => Some(order == Some(Less)),
        BinaryOp::Le => Some(matches!(order, Some(Less | Equal))),
        BinaryOp::Gt => Some(order == Some(Greater)),
        BinaryOp::Ge => Some(matches!(order, Some(Greater | Equal))),
        _ => None,
    };
    if let Some(b) = compared {
        return Some(Literal::Bool(b));
    }
    Some(match (a, b) {
        (Literal::Float(a), Literal::Float(b)) => computed(match op {
            BinaryOp::Add => a + b,
            BinaryOp::Sub => a - b,
            BinaryOp::Mul => a * b,
            BinaryOp::Div => a / b,
            BinaryOp::Rem => a % b,
            _ => return None,
        }),
        (Literal::Int(a), Literal::Int(b)) => {
            let (value, overflow) = match op {
                BinaryOp::Add => a.overflowing_add(b),
                BinaryOp::Sub => a.overflowing_sub(b),
                BinaryOp::Mul => a.overflowing_mul(b),
                BinaryOp::Div if b != 0 => a.overflowing_div(b),
                BinaryOp::Rem if b != 0 => a.overflowing_rem(b),
                BinaryOp::And => (a & b, false),
                BinaryOp::Or => (a | b, false),
                BinaryOp::Xor => (a ^ b, false),
                _ => return None,
            };
            *valid &= !overflow;
            Literal::Int(value)
        }
        (Literal::Uint(a), Literal::Uint(b)) => {
            let (value, overflow) = match op {
                BinaryOp::Add => a.overflowing_add(b),
                BinaryOp::Sub => a.overflowing_sub(b),
                BinaryOp::Mul => a.overflowing_mul(b),
                BinaryOp::Div if b != 0 => (a / b, false),
                BinaryOp::Rem if b != 0 => (a % b, false),
                BinaryOp::And => (a & b, false),
                BinaryOp::Or => (a | b, false),
                BinaryOp::Xor => (a ^ b, false),
                BinaryOp::Shl => {
                    let value = a.wrapping_shl(b);
                    (value, b > 31 || value >> b != a)
                }
                BinaryOp::Shr => (a.wrapping_shr(b), b > 31),
                _ => return None,
            };
            *valid &= !overflow;
            Literal::Uint(value)
        }
        (Literal::Int(a), Literal::Uint(b)) => {
            let (value, overflow) = match op {
                BinaryOp::Shl => {
                    let value = a.wrapping_shl(b);
                    (value, b > 31 || value >> b != a)
                }
                BinaryOp::Shr => (a.wrapping_shr(b), b > 31),
                _ => return None,
            };
            *valid &= !overflow;
            Literal::Int(value)
        }
        (Literal::Bool(a), Literal::Bool(b)) => Literal::Bool(match op {
            BinaryOp::And => a & b,
            BinaryOp::Or => a | b,
            _ => return None,
        }),
        _ => return None,
    })
}

/// The WGSL product `a * b`, where each HLSL row of a matrix is a column.
fn mat_mul(a_ty: &Type, b_ty: &Type, a: &[f32], b: &[f32]) -> Option<Vec<f32>> {
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    let cols = |ty: &Type| match ty {
        Type::Matrix { cols, .. } => Some(usize::from(*cols)),
        _ => None,
    };
    Some(match (cols(a_ty), cols(b_ty)) {
        (None, Some(len)) => b.chunks(len).map(|column| dot(a, column)).collect(),
        (Some(len), b_cols) => {
            let columns = b.chunks(b_cols.unwrap_or(b.len()));
            let column = |c: &[f32]| {
                let row = |r: usize| a.chunks(len).zip(c).map(|(m, x)| m[r] * x).sum::<f32>();
                (0..len).map(row).collect::<Vec<_>>()
            };
            columns.flat_map(column).collect()
        }
        _ => return None,
    })
}

/// A WGSL built-in function with a result of `n` components.
fn builtin(name: &str, args: &[Value], n: usize, valid: &mut bool) -> Option<Vec<Literal>> {
    let bools = |v: &Value| -> Option<Vec<bool>> {
        v.iter()
            .map(|c| match c {
                Literal::Bool(b) => Some(*b),
                _ => None,
            })
            .collect()
    };
    match (name, args) {
        ("all", [x]) => return Some(vec![Literal::Bool(bools(x)?.iter().all(|b| *b))]),
        ("any", [x]) => return Some(vec![Literal::Bool(bools(x)?.iter().any(|b| *b))]),
        _ => {}
    }
    let lanes = |f: &mut dyn FnMut(&[Literal]) -> Option<Literal>| {
        (0..n)
            .map(|i| f(&args.iter().map(|a| a.at(i)).collect::<Option<Vec<_>>>()?))
            .collect::<Option<Vec<_>>>()
    };
    if let Some(v) = bytes(name, args) {
        return Some(v);
    }
    if !matches!(args.first()?.first()?, Literal::Float(_)) {
        if name == "dot" {
            let products = (0..args[0].len())
                .map(|i| binary(BinaryOp::Mul, args[0].at(i)?, args[1].at(i)?, valid))
                .collect::<Option<Vec<_>>>()?;
            let mut sum = products[0];
            for p in &products[1..] {
                sum = binary(BinaryOp::Add, sum, *p, valid)?;
            }
            return Some(vec![sum]);
        }
        return lanes(&mut |c| int_math(name, c));
    }
    let floats: Vec<Vec<f32>> = args.iter().map(Value::floats).collect::<Option<_>>()?;
    if let Some(v) = vector_math(name, &floats) {
        return Some(v.into_iter().map(computed).collect());
    }
    lanes(&mut |c| {
        let c: Vec<f32> = c.iter().map(|c| float(*c)).collect::<Option<_>>()?;
        if name == "pow" {
            // WGSL has no value for these, but HLSL has one for a constant.
            *valid &= c[0] > 0.0 || (c[0] == 0.0 && c[1] > 0.0);
        }
        scalar_math(name, &c).map(computed)
    })
}

/// A built-in on the bytes or the halves of a uint.
fn bytes(name: &str, args: &[Value]) -> Option<Vec<Literal>> {
    let parts = |x: &Value| match x[..] {
        [Literal::Uint(x)] => Some(x.to_le_bytes()),
        _ => None,
    };
    let pack = |x: &Value, byte: fn(i64) -> u8| {
        let bytes = x.iter().map(|c| match c {
            Literal::Int(i) => Some(byte(i64::from(*i))),
            Literal::Uint(u) => Some(byte(i64::from(*u))),
            _ => None,
        });
        let bytes: Vec<u8> = bytes.collect::<Option<_>>()?;
        Some(vec![Literal::Uint(u32::from_le_bytes(
            bytes.try_into().ok()?,
        ))])
    };
    let signed = |b: u8| i32::from(b as i8);
    Some(match (name, args) {
        ("unpack2x16float", [x]) => {
            let [a, b, c, d] = parts(x)?;
            let halves = [u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d])];
            halves.map(|h| Literal::Float(half(h))).to_vec()
        }
        ("unpack4xU8", [x]) => parts(x)?.map(|b| Literal::Uint(b.into())).to_vec(),
        ("unpack4xI8", [x]) => parts(x)?.map(|b| Literal::Int(signed(b))).to_vec(),
        ("pack4xU8" | "pack4xI8", [x]) => pack(x, |i| i as u8)?,
        ("pack4xU8Clamp", [x]) => pack(x, |i| i.min(255) as u8)?,
        ("pack4xI8Clamp", [x]) => pack(x, |i| i.clamp(-128, 127) as u8)?,
        ("dot4U8Packed", [a, b]) => {
            let products = parts(a)?.into_iter().zip(parts(b)?);
            let products = products.map(|(a, b)| u32::from(a) * u32::from(b));
            vec![Literal::Uint(products.sum())]
        }
        ("dot4I8Packed", [a, b]) => {
            let products = parts(a)?.into_iter().zip(parts(b)?);
            let products = products.map(|(a, b)| signed(a) * signed(b));
            vec![Literal::Int(products.sum())]
        }
        _ => return None,
    })
}

/// The value of a 16-bit float.
fn half(bits: u16) -> f32 {
    let mantissa = f32::from(bits & 0x3ff);
    let size = match i32::from(bits >> 10 & 31) {
        0 => mantissa * 2f32.powi(-24),
        31 if mantissa == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1024.0 + mantissa) * 2f32.powi(e - 25),
    };
    if bits >> 15 == 1 { -size } else { size }
}

/// A component-wise built-in on integers.
fn int_math(name: &str, args: &[Literal]) -> Option<Literal> {
    Some(match (name, args) {
        ("countOneBits", [Literal::Uint(x)]) => Literal::Uint(x.count_ones()),
        ("reverseBits", [Literal::Uint(x)]) => Literal::Uint(x.reverse_bits()),
        ("firstTrailingBit", [Literal::Uint(0)]) => Literal::Uint(u32::MAX),
        ("firstTrailingBit", [Literal::Uint(x)]) => Literal::Uint(x.trailing_zeros()),
        ("firstLeadingBit", [Literal::Uint(x)]) => {
            Literal::Uint(31u32.wrapping_sub(x.leading_zeros()))
        }
        ("firstLeadingBit", [Literal::Int(x)]) => {
            let other = if *x < 0 { !x } else { *x };
            Literal::Int(31 - other.leading_zeros() as i32)
        }
        ("extractBits", [x, Literal::Uint(offset), Literal::Uint(width)])
            if (1..=32).contains(width) && *offset <= 32 - width =>
        {
            let left = 32 - width - offset;
            match x {
                Literal::Int(x) => Literal::Int(x << left >> (32 - width)),
                Literal::Uint(x) => Literal::Uint(x << left >> (32 - width)),
                _ => return None,
            }
        }
        (
            "insertBits",
            [
                Literal::Uint(old),
                Literal::Uint(new),
                Literal::Uint(offset),
                Literal::Uint(width),
            ],
        ) if (1..=32).contains(width) && *offset <= 32 - width => {
            let mask = u32::MAX >> (32 - width) << offset;
            Literal::Uint((old & !mask) | ((new << offset) & mask))
        }
        ("abs", [Literal::Int(x)]) => Literal::Int(x.wrapping_abs()),
        ("sign", [Literal::Int(x)]) => Literal::Int(x.signum()),
        ("min", [Literal::Int(a), Literal::Int(b)]) => Literal::Int(*a.min(b)),
        ("max", [Literal::Int(a), Literal::Int(b)]) => Literal::Int(*a.max(b)),
        ("abs", [x @ Literal::Uint(_)]) => *x,
        ("min", [Literal::Uint(a), Literal::Uint(b)]) => Literal::Uint(*a.min(b)),
        ("max", [Literal::Uint(a), Literal::Uint(b)]) => Literal::Uint(*a.max(b)),
        _ => return None,
    })
}

/// A built-in that works on whole float vectors.
fn vector_math(name: &str, args: &[Vec<f32>]) -> Option<Vec<f32>> {
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    let length = |v: &[f32]| dot(v, v).sqrt();
    Some(match (name, args) {
        ("length", [x]) => vec![length(x)],
        ("distance", [a, b]) => {
            let d: Vec<f32> = a.iter().zip(b).map(|(a, b)| a - b).collect();
            vec![length(&d)]
        }
        ("dot", [a, b]) => vec![dot(a, b)],
        ("normalize", [x]) => {
            let l = length(x);
            x.iter().map(|c| c / l).collect()
        }
        ("cross", [a, b]) => [(1, 2), (2, 0), (0, 1)]
            .map(|(i, j)| a[i] * b[j] - a[j] * b[i])
            .to_vec(),
        ("reflect", [i, n]) => {
            let k = 2.0 * dot(n, i);
            i.iter().zip(n).map(|(i, n)| i - k * n).collect()
        }
        ("refract", [i, n, eta]) => {
            let (eta, d) = (eta[0], dot(n, i));
            let k = 1.0 - eta * eta * (1.0 - d * d);
            let one = |(i, n)| match k < 0.0 {
                true => 0.0,
                false => eta * i - (eta * d + k.sqrt()) * n,
            };
            i.iter().zip(n).map(one).collect()
        }
        ("faceForward", [n, i, ng]) => {
            let sign = if dot(ng, i) < 0.0 { 1.0 } else { -1.0 };
            n.iter().map(|n| n * sign).collect()
        }
        ("determinant", [m]) => vec![determinant(m)],
        _ => return None,
    })
}

/// The determinant of a square matrix, by its first row.
fn determinant(m: &[f32]) -> f32 {
    let size = m.len().isqrt();
    if size == 1 {
        return m[0];
    }
    let term = |c: usize| {
        let minor = m.iter().enumerate().skip(size);
        let minor = minor.filter(|(i, _)| i % size != c).map(|(_, x)| *x);
        let sign = if c.is_multiple_of(2) { 1.0 } else { -1.0 };
        sign * m[c] * determinant(&minor.collect::<Vec<_>>())
    };
    (0..size).map(term).sum()
}

/// `x` between 0 and 1. NaN gives 0, as in HLSL.
fn saturate(x: f32) -> f32 {
    if x > 0.0 { x.min(1.0) } else { 0.0 }
}

/// A component-wise built-in on one float; NaN stands for an argument out of its
/// domain.
fn scalar_math(name: &str, args: &[f32]) -> Option<f32> {
    Some(match (name, args) {
        ("abs", [x]) => x.abs(),
        ("sign", [x]) if *x == 0.0 => 0.0,
        ("sign", [x]) => x.signum(),
        ("exp", [x]) => x.exp(),
        ("exp2", [x]) => x.exp2(),
        ("log", [x]) => x.ln(),
        ("log2", [x]) => x.log2(),
        ("sqrt", [x]) => x.sqrt(),
        ("inverseSqrt", [x]) => x.sqrt().recip(),
        ("pow", [x, y]) => x.powf(*y),
        ("sin", [x]) => x.sin(),
        ("cos", [x]) => x.cos(),
        ("tan", [x]) => x.tan(),
        ("asin", [x]) => x.asin(),
        ("acos", [x]) => x.acos(),
        ("atan", [x]) => x.atan(),
        ("atan2", [y, x]) => y.atan2(*x),
        ("sinh", [x]) => x.sinh(),
        ("cosh", [x]) => x.cosh(),
        ("tanh", [x]) => x.tanh(),
        ("floor", [x]) => x.floor(),
        ("ceil", [x]) => x.ceil(),
        ("round", [x]) => x.round_ties_even(),
        ("trunc", [x]) => x.trunc(),
        ("fract", [x]) => x - x.floor(),
        ("min", [a, b]) => a.min(*b),
        ("max", [a, b]) => a.max(*b),
        ("saturate", [x]) => saturate(*x),
        ("degrees", [x]) => x.to_degrees(),
        ("radians", [x]) => x.to_radians(),
        ("fma", [a, b, c]) => a * b + c,
        ("mix", [a, b, t]) => a + (b - a) * t,
        ("step", [edge, x]) => f32::from(u8::from(x >= edge)),
        ("smoothstep", [low, high, x]) => {
            let t = saturate((x - low) / (high - low));
            t * t * (3.0 - 2.0 * t)
        }
        _ => return None,
    })
}
