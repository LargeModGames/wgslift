//! Reads and writes of values in the form that memory holds them.

use std::rc::Rc;

use super::layout::{Layout, Rule, Shape, lines};
use super::repr::{Position, Repr};
use super::resources::{address, guarded};
use super::{Lower, is_empty};
use crate::ir::{
    Access, Arg, BinaryOp, Expr, ExprKind, Function, Local, Param, Place, Root, Stmt, StructDef,
    UnaryOp,
};
use crate::sema::{children_mut, component_count, has_call, zero};
use crate::types::{Resource, Scalar, Type};

/// The most components that one expression reads one by one.
const MAX_INLINE: usize = 16;

/// The most elements that code copies without a loop.
const MAX_UNROLLED: u32 = 8;

/// The constant addresses in a byte address buffer that cannot overflow with the offset
/// of a part.
const MAX_ADDRESS: u32 = 1 << 30;

/// A value in memory.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Cell {
    /// The path to the stored value.
    pub expr: Expr,
    /// The type of the value.
    ty: Type,
    pub repr: Repr,
    /// The row that this is of the matrix `ty`, which memory holds column by column.
    row: Option<Box<Expr>>,
}

/// Computing `e` twice costs little and gives the same value.
pub(super) fn is_cheap(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Literal(_) | ExprKind::Var(_) => true,
        ExprKind::Field(x, _) | ExprKind::Convert(x) | ExprKind::Swizzle(x, _) => is_cheap(x),
        ExprKind::Binary(BinaryOp::Add | BinaryOp::Mul, a, b) => is_cheap(a) && is_cheap(b),
        _ => false,
    }
}

/// Calls `f` on every index in the path `e`, first the ones that apply first.
pub(super) fn path_indexes(e: &mut Expr, f: &mut dyn FnMut(&mut Expr)) {
    match &mut e.kind {
        ExprKind::Index(x, i) => {
            path_indexes(x, f);
            f(i);
        }
        ExprKind::Field(x, _) | ExprKind::Swizzle(x, _) => path_indexes(x, f),
        _ => {}
    }
}

impl Cell {
    pub fn new(expr: Expr, ty: Type, repr: Repr) -> Cell {
        Cell {
            expr,
            ty,
            repr,
            row: None,
        }
    }

    /// The type that the program sees: a row of `ty`, or `ty`.
    fn value_type(&self) -> Type {
        match self.row {
            Some(_) => self.ty.element().expect("a row of a matrix"),
            None => self.ty.clone(),
        }
    }

    /// Calls `f` on every index of the path.
    fn indexes(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        path_indexes(&mut self.expr, f);
        if let Repr::Registers(_, position) = &mut self.repr
            && let Some(register) = &mut position.register
        {
            f(register);
        }
        if let Repr::Words(_, _, address, _) = &mut self.repr {
            f(address);
        }
        if let Some(row) = &mut self.row {
            f(row);
        }
    }

    /// The value of type `ty` at `address` in the byte address buffer that this is.
    pub fn bytes(&self, address: Expr, ty: Type, structs: &[StructDef]) -> Cell {
        let Repr::Bytes(word) = &self.repr else {
            unreachable!("a byte address buffer");
        };
        let layout = Rc::new(Layout::of(&ty, false, Rule::Tight, structs));
        let repr = match address.kind {
            ExprKind::Literal(l) if l.index().is_some_and(|a| a < MAX_ADDRESS) => {
                let offset = l.index().unwrap_or(0) & !3;
                Repr::Words(layout, offset, Box::new(Expr::uint(0)), word.clone())
            }
            _ => Repr::Words(layout, 0, Box::new(address), word.clone()),
        };
        Cell::new(self.expr.clone(), ty, repr)
    }

    /// The path to the word that this scalar takes, or else the path to the value.
    pub fn target(&self) -> Expr {
        let Repr::Words(_, offset, address, _) = &self.repr else {
            return self.expr.clone();
        };
        let word = offset / 4;
        let index = match address.kind {
            ExprKind::Literal(l) => Expr::uint(l.index().unwrap_or(0) / 4 + word),
            _ => {
                let address = (**address).clone();
                let first = Expr::binary(BinaryOp::Shr, address, Expr::uint(2), Type::UINT);
                match word {
                    0 => first,
                    _ => add(first, word),
                }
            }
        };
        Expr {
            ty: match self.expr.ty.resource() {
                Some(Resource::Buffer { element, .. }) => element.clone(),
                _ => Type::UINT,
            },
            kind: ExprKind::Index(Box::new(self.expr.clone()), Box::new(index)),
        }
    }

    /// The part at `index` steps of `stride` bytes in the words of a buffer.
    fn words(&self, index: Expr, stride: u32, layout: Layout) -> Repr {
        let Repr::Words(_, offset, address, word) = &self.repr else {
            unreachable!("words");
        };
        let (mut offset, mut address) = (*offset, address.clone());
        match index.kind {
            ExprKind::Literal(l) if l.index().is_some() => {
                offset += l.index().unwrap_or(0) * stride;
            }
            _ => {
                let index = convert(index, &Type::UINT);
                let bytes = Expr::binary(BinaryOp::Mul, index, Expr::uint(stride), Type::UINT);
                *address = match address.kind {
                    ExprKind::Literal(_) => bytes,
                    _ => Expr::binary(BinaryOp::Add, *address, bytes, Type::UINT),
                };
            }
        }
        Repr::Words(Rc::new(layout), offset, address, word.clone())
    }

    /// Every index of the path is cheap.
    fn is_cheap(&self) -> bool {
        let mut cheap = true;
        self.clone().indexes(&mut |i| cheap &= is_cheap(i));
        cheap
    }

    /// Element `index` of an array, a row of a matrix or a component of a vector.
    pub fn index(&self, index: Expr) -> Cell {
        if let Some(row) = &self.row {
            // Component `index` of a row is in column `index`.
            let row = (**row).clone();
            return self.whole().column(index).component(row);
        }
        let element = self.ty.element().expect("an indexed type");
        let mut cell = self.clone();
        match &self.repr {
            Repr::Empty => {}
            Repr::Plain | Repr::Bits => {
                let component = match index.kind {
                    ExprKind::Literal(l) if matches!(self.ty, Type::Vector(..)) => l.index(),
                    _ => None,
                };
                cell.expr = match component {
                    Some(c) => cell.expr.swizzle(vec![c as u8]),
                    None => cell.expr.at(index),
                };
            }
            Repr::Array(repr) | Repr::Lanes(repr) => {
                cell.expr = cell.expr.at(index);
                cell.repr = (**repr).clone();
            }
            Repr::Lines {
                column_major: false,
                line,
            } => {
                cell.expr = cell.expr.at(index);
                cell.repr = (**line).clone();
            }
            Repr::Transposed | Repr::Lines { .. } => {
                cell.row = Some(Box::new(index));
                return cell;
            }
            Repr::Registers(layout, position) => match &layout.shape {
                Shape::Array {
                    element: inner,
                    stride,
                    ..
                } => {
                    let position = position.step(index, *stride);
                    cell.repr = Repr::Registers(Rc::new((**inner).clone()), position);
                }
                Shape::Matrix {
                    column_major: true, ..
                } => {
                    cell.row = Some(Box::new(index));
                    return cell;
                }
                Shape::Matrix { ty, stride, .. } => {
                    cell.repr = line(ty, false, position.step(index, *stride));
                }
                Shape::Vector(scalar, _) => match index.kind {
                    ExprKind::Literal(l) if l.index().is_some() => {
                        let mut position = position.clone();
                        position.offset += l.index().unwrap_or(0) * 4;
                        cell.repr = registers(*scalar, 1, position);
                    }
                    _ => {
                        let index = match position.offset % 16 / 4 {
                            0 => index,
                            first => add(index, first),
                        };
                        cell.expr = register(&self.expr, position).at(index);
                        cell.repr = Repr::Bits;
                    }
                },
                Shape::Struct(..) => unreachable!("a struct has no index"),
            },
            Repr::Words(layout, ..) => match &layout.shape {
                Shape::Array {
                    element: inner,
                    stride,
                    ..
                } => cell.repr = self.words(index, *stride, (**inner).clone()),
                Shape::Matrix {
                    column_major: true, ..
                } => {
                    cell.row = Some(Box::new(index));
                    return cell;
                }
                Shape::Matrix { ty, stride, .. } => {
                    cell.repr = self.words(index, *stride, line_layout(ty, false));
                }
                Shape::Vector(scalar, _) => {
                    cell.repr = self.words(index, 4, vector_layout(*scalar, 1));
                }
                Shape::Struct(..) => unreachable!("a struct has no index"),
            },
            Repr::Atomic | Repr::Struct(_) | Repr::Bytes(_) => unreachable!("no index"),
        }
        cell.ty = element;
        cell
    }

    /// The matrix that this is a row of.
    fn whole(&self) -> Cell {
        Cell {
            row: None,
            ..self.clone()
        }
    }

    /// Column `index` of a matrix that memory holds column by column.
    fn column(&self, index: Expr) -> Cell {
        let mut cell = self.clone();
        let scalar = self.ty.scalar().unwrap_or(Scalar::Float);
        cell.ty = Type::vector(scalar, lines(&self.ty, true).1);
        match &self.repr {
            Repr::Transposed => {
                cell.expr = cell.expr.at(index);
                cell.repr = Repr::Plain;
            }
            Repr::Lines { line, .. } => {
                cell.expr = cell.expr.at(index);
                cell.repr = (**line).clone();
            }
            Repr::Registers(layout, position) => {
                let Shape::Matrix { ty, stride, .. } = &layout.shape else {
                    unreachable!("a matrix");
                };
                cell.repr = line(ty, true, position.step(index, *stride));
            }
            Repr::Words(layout, ..) => {
                let Shape::Matrix { ty, stride, .. } = &layout.shape else {
                    unreachable!("a matrix");
                };
                cell.repr = self.words(index, *stride, line_layout(ty, true));
            }
            _ => unreachable!("not stored column by column"),
        }
        cell
    }

    /// Component `index` of a vector; a scalar gives itself.
    fn component(&self, index: Expr) -> Cell {
        match self.ty {
            Type::Scalar(_) => self.clone(),
            _ => self.index(index),
        }
    }

    /// An index of this chooses one of two rows, or columns, in a register. Only the value of
    /// the whole matrix can take a computed one.
    pub fn shares_registers(&self) -> bool {
        matches!(&self.repr, Repr::Registers(layout, _) if matches!(
            layout.shape,
            Shape::Matrix { column_major, stride: 8, .. } if column_major == self.row.is_some()
        ))
    }

    /// Memory holds this matrix column by column.
    fn is_column_major(&self) -> bool {
        match &self.repr {
            Repr::Lines { column_major, .. } => *column_major,
            Repr::Transposed => true,
            Repr::Registers(layout, _) | Repr::Words(layout, ..) => {
                matches!(layout.shape, Shape::Matrix { column_major, .. } if column_major)
            }
            _ => false,
        }
    }

    /// Row `i`, or column `i`, of a matrix: whichever memory holds together.
    fn line(&self, i: u8) -> Cell {
        let i = Expr::int(i32::from(i));
        if self.is_column_major() {
            self.column(i)
        } else {
            self.index(i)
        }
    }
}

impl Position {
    /// `index` steps of `stride` bytes further.
    fn step(&self, index: Expr, stride: u32) -> Position {
        let mut position = self.clone();
        if let ExprKind::Literal(l) = index.kind
            && let Some(i) = l.index()
        {
            position.offset += i * stride;
            return position;
        }
        debug_assert_eq!(stride % 16, 0, "whole registers");
        let ty = index.ty.clone();
        let index = match stride / 16 {
            1 => index,
            n => {
                let by = whole(n, &ty);
                Expr::binary(BinaryOp::Mul, index, by, ty)
            }
        };
        position.register = Some(Box::new(match position.register.take() {
            None => index,
            Some(old) => {
                let ty = old.ty.clone();
                let index = convert(index, &ty);
                Expr::binary(BinaryOp::Add, *old, index, ty)
            }
        }));
        position
    }
}

/// `e` as the type `ty`, which has the same shape.
fn convert(e: Expr, ty: &Type) -> Expr {
    if e.ty == *ty {
        return e;
    }
    Expr {
        kind: ExprKind::Convert(Box::new(e)),
        ty: ty.clone(),
    }
}

/// The literal `n` of the integer type `ty`.
fn whole(n: u32, ty: &Type) -> Expr {
    match ty {
        Type::Scalar(Scalar::Uint) => Expr::uint(n),
        _ => Expr::int(n as i32),
    }
}

fn add(index: Expr, n: u32) -> Expr {
    let by = whole(n, &index.ty);
    let ty = index.ty.clone();
    Expr::binary(BinaryOp::Add, index, by, ty)
}

fn vector_layout(scalar: Scalar, size: u8) -> Layout {
    Layout {
        size: u32::from(size) * 4,
        align: 4,
        shape: Shape::Vector(scalar, size),
    }
}

/// The layout of one row, or column, of a matrix.
fn line_layout(matrix: &Type, column_major: bool) -> Layout {
    let scalar = matrix.scalar().unwrap_or(Scalar::Float);
    vector_layout(scalar, lines(matrix, column_major).1)
}

/// A vector in registers.
fn registers(scalar: Scalar, size: u8, position: Position) -> Repr {
    Repr::Registers(Rc::new(vector_layout(scalar, size)), position)
}

/// One row, or column, of a matrix in registers.
fn line(matrix: &Type, column_major: bool, position: Position) -> Repr {
    Repr::Registers(Rc::new(line_layout(matrix, column_major)), position)
}

/// The register at `position` of the register or registers `base`.
fn register(base: &Expr, position: &Position) -> Expr {
    if matches!(base.ty, Type::Vector(..)) {
        return base.clone();
    }
    let constant = position.offset / 16;
    let index = match &position.register {
        None => Expr::int(constant as i32),
        Some(i) if constant == 0 => (**i).clone(),
        Some(i) => add((**i).clone(), constant),
    };
    base.clone().at(index)
}

/// The value of type `scalar` that the bits of `stored` are.
pub(super) fn from_bits(stored: Expr, scalar: Scalar) -> Expr {
    let ty = stored.ty.with_scalar(scalar);
    if stored.ty == ty {
        return stored;
    }
    if scalar != Scalar::Bool {
        return Expr {
            kind: ExprKind::Bitcast(Box::new(stored)),
            ty,
        };
    }
    let bits = from_bits(stored, Scalar::Uint);
    let mut zero = Expr::uint(0);
    if matches!(bits.ty, Type::Vector(..)) {
        zero = Expr {
            ty: bits.ty.clone(),
            kind: ExprKind::Splat(Box::new(zero)),
        };
    }
    Expr::binary(BinaryOp::Ne, bits, zero, ty)
}

/// The matrix `ty` from its rows, or from its columns.
fn from_lines(parts: Vec<Expr>, ty: &Type, column_major: bool) -> Expr {
    if !column_major {
        return Expr::construct(parts, ty.clone());
    }
    let (count, size) = lines(ty, true);
    if ty.is_wgsl_matrix() {
        let columns = Expr::construct(parts, Type::matrix(count, size));
        return Expr::builtin("transpose", vec![columns], ty.clone());
    }
    let row = ty.element().expect("a matrix");
    let rows = (0..size)
        .map(|r| {
            let mut lanes = parts.iter().map(|p| p.clone().swizzle(vec![r]));
            match lanes.len() {
                1 => lanes.next().expect("one column"),
                _ => Expr::construct(lanes.collect(), row.clone()),
            }
        })
        .collect();
    Expr::construct(rows, ty.clone())
}

impl Lower {
    /// Field `f` of the struct in `cell`.
    pub fn field(&self, cell: &Cell, f: usize) -> Cell {
        let Type::Struct(s) = cell.ty else {
            unreachable!("a struct");
        };
        let ty = self.structs[s].fields[f].ty.clone();
        let (field, repr) = match &cell.repr {
            Repr::Registers(layout, position) => {
                let Shape::Struct(_, fields) = &layout.shape else {
                    unreachable!("a struct");
                };
                let (offset, layout) = &fields[f];
                let mut position = position.clone();
                position.offset += offset;
                let repr = Repr::Registers(Rc::new(layout.clone()), position);
                (None, repr)
            }
            Repr::Words(layout, offset, address, word) => {
                let Shape::Struct(_, fields) = &layout.shape else {
                    unreachable!("a struct");
                };
                let (start, layout) = &fields[f];
                let layout = Rc::new(layout.clone());
                let repr = Repr::Words(layout, offset + start, address.clone(), word.clone());
                (None, repr)
            }
            Repr::Struct(parts) => (parts[f].field, parts[f].repr.clone()),
            Repr::Empty => (None, Repr::Empty),
            _ => (Some(f), Repr::Plain),
        };
        let expr = match field {
            Some(field) => self.member(cell.expr.clone(), field),
            None => cell.expr.clone(),
        };
        Cell::new(expr, ty, repr)
    }

    /// Components `comps` of the vector in `cell`.
    pub fn read_components(&mut self, cell: &Cell, comps: &[u8]) -> Expr {
        let one_by_one = matches!(cell.repr, Repr::Lanes(_)) || cell.row.is_some();
        if one_by_one && (comps.len() == 1 || cell.is_cheap()) {
            let part = |c: &u8| cell.component(Expr::int(i32::from(*c)));
            let mut parts: Vec<Expr> = comps.iter().map(|c| self.read(&part(c))).collect();
            if parts.len() == 1 {
                return parts.remove(0);
            }
            let scalar = parts[0].ty.scalar().unwrap_or(Scalar::Float);
            return Expr::construct(parts, Type::vector(scalar, comps.len() as u8));
        }
        self.read(cell).swizzle(comps.to_vec())
    }

    /// The value in `cell`, or zero when it is outside of its buffer.
    pub fn read(&mut self, cell: &Cell) -> Expr {
        match self.inside(&cell.expr) {
            None => self.read_inside(cell),
            Some(inside) => {
                let small = matches!(cell.value_type(), Type::Scalar(_) | Type::Vector(..));
                if small && cell.is_cheap() {
                    return guarded(self.read_inside(cell), inside);
                }
                self.read_function(cell)
            }
        }
    }

    /// The value in `cell`, which is inside of its buffer.
    fn read_inside(&mut self, cell: &Cell) -> Expr {
        if let Some(value) = self.read_whole(cell) {
            return value;
        }
        let long = matches!(cell.ty, Type::Array(_, len) if len > MAX_UNROLLED);
        let count = component_count(&cell.ty, &self.structs);
        if long || count > MAX_INLINE || cell.row.is_some() || !cell.is_cheap() {
            return self.read_function(cell);
        }
        self.read_parts(cell)
    }

    /// The value in `cell`, when one read gives it.
    fn read_whole(&mut self, cell: &Cell) -> Option<Expr> {
        let ty = &cell.ty;
        if is_empty(ty, &self.structs) {
            return Some(zero(ty));
        }
        if let Some(row) = &cell.row {
            let whole = self.read_whole(&cell.whole())?;
            return Some(whole.at((**row).clone()));
        }
        let expr = cell.expr.clone();
        Some(match &cell.repr {
            Repr::Words(layout, ..) => {
                let Shape::Vector(scalar, size) = layout.shape else {
                    return None;
                };
                if size > 1 && !cell.is_cheap() {
                    return None;
                }
                let part = |i: u8| cell.component(Expr::int(i32::from(i))).target();
                let words: Vec<Expr> = (0..size).map(|i| self.read_word(part(i))).collect();
                let words = match size {
                    1 => words.into_iter().next().expect("one word"),
                    _ => Expr::construct(words, Type::Vector(Scalar::Uint, size)),
                };
                from_bits(words, scalar)
            }
            Repr::Plain => expr,
            Repr::Bits => from_bits(expr, ty.scalar().unwrap_or(Scalar::Uint)),
            Repr::Transposed => Expr::builtin("transpose", vec![expr], ty.clone()),
            Repr::Atomic => {
                let Type::Atomic(stored) = expr.ty else {
                    unreachable!("an atomic");
                };
                let stored = Type::Scalar(stored);
                let bits = Expr::builtin("atomicLoad", vec![address(&expr)], stored);
                from_bits(bits, ty.scalar().unwrap_or(Scalar::Uint))
            }
            Repr::Registers(layout, position) => {
                let Shape::Vector(scalar, size) = layout.shape else {
                    return None;
                };
                let first = (position.offset % 16 / 4) as u8;
                let mut value = register(&expr, position);
                if size < 4 {
                    value = value.swizzle((first..first + size).collect());
                }
                from_bits(value, scalar)
            }
            _ => return None,
        })
    }

    /// The word that the path `word` into a byte address buffer names, or 0 when it is
    /// outside.
    fn read_word(&mut self, word: Expr) -> Expr {
        let read = |word: Expr| match word.ty {
            Type::Atomic(s) => Expr::builtin("atomicLoad", vec![address(&word)], Type::Scalar(s)),
            _ => word,
        };
        if !self.bounds_checks {
            return read(word);
        }
        let ExprKind::Index(buffer, index) = word.kind else {
            unreachable!("a word");
        };
        let element = |i: Expr| Expr {
            kind: ExprKind::Index(buffer.clone(), Box::new(i)),
            ty: word.ty.clone(),
        };
        let i = Expr::var(Root::Local(0), Type::UINT);
        let value_path = element(i);
        let value = read(value_path.clone());
        let key = format!("word {buffer:?}");
        let function = match self.readers.get(&key) {
            Some(&function) => function,
            None => {
                let inside = self.inside(&value_path).expect("bounds checks");
                let name = format!("read_{}", self.path_name(&buffer));
                let give = vec![Stmt::Return(Some(value))];
                let body = vec![
                    Stmt::If(inside, give, Vec::new()),
                    Stmt::Return(Some(Expr::uint(0))),
                ];
                let index = Local {
                    name: "i".to_string(),
                    ty: Type::UINT,
                    written: false,
                };
                let function = self.add_function(name, vec![index], 1, Type::UINT, body);
                self.readers.insert(key, function);
                function
            }
        };
        Expr {
            kind: ExprKind::Call(function, vec![Arg::Value(*index)]),
            ty: Type::UINT,
        }
    }

    /// Adds the statement that stores `value` in the word that the path `word` names.
    fn write_word(&mut self, word: Expr, value: Expr, out: &mut Vec<Stmt>) {
        let write = |word: &Expr, value: Expr| match word.ty {
            Type::Atomic(_) => {
                let args = vec![address(word), value];
                Stmt::Eval(Expr::builtin("atomicStore", args, Type::Void))
            }
            _ => Stmt::Assign(place_of(word), value),
        };
        out.push(match self.inside(&word) {
            Some(inside) => Stmt::If(inside, vec![write(&word, value)], Vec::new()),
            None => write(&word, value),
        });
    }

    /// The value in `cell`, built from its parts.
    fn read_parts(&mut self, cell: &Cell) -> Expr {
        let ty = &cell.ty;
        match ty {
            Type::Matrix { .. } => {
                let column_major = cell.is_column_major();
                let count = lines(ty, column_major).0;
                let parts = (0..count)
                    .map(|i| self.read_inside(&cell.line(i)))
                    .collect();
                from_lines(parts, ty, column_major)
            }
            _ => {
                let parts = self.parts(cell);
                let parts = parts.iter().map(|part| self.read_inside(part)).collect();
                Expr::construct(parts, ty.clone())
            }
        }
    }

    /// The fields of a struct, the elements of an array, the rows of a matrix or the
    /// components of a vector.
    fn parts(&self, cell: &Cell) -> Vec<Cell> {
        let count = match &cell.ty {
            Type::Struct(s) => {
                let fields = 0..self.structs[*s].fields.len();
                return fields.map(|f| self.field(cell, f)).collect();
            }
            Type::Array(_, len) => *len,
            Type::Matrix { rows, .. } => u32::from(*rows),
            ty => u32::from(ty.size().unwrap_or(1)),
        };
        let index = |i: u32| cell.index(Expr::int(i as i32));
        (0..count).map(index).collect()
    }

    /// A call of a function that reads `cell`. Its parameters are the indexes in the
    /// path, so each one is computed once.
    fn read_function(&mut self, cell: &Cell) -> Expr {
        let mut inner = cell.clone();
        let mut args: Vec<Expr> = Vec::new();
        inner.indexes(&mut |i| {
            if !matches!(i.kind, ExprKind::Literal(_)) {
                args.push(i.clone());
                *i = Expr::var(Root::Local(args.len() - 1), i.ty.clone());
            }
        });
        let ty = cell.value_type();
        // The path and its form decide the whole function.
        let key = format!("{inner:?}");
        let index = match self.readers.get(&key) {
            Some(&index) => index,
            None => {
                let index = self.reader(&inner, &args, &ty);
                self.readers.insert(key, index);
                index
            }
        };
        Expr {
            kind: ExprKind::Call(index, args.into_iter().map(Arg::Value).collect()),
            ty,
        }
    }

    /// Makes the function that reads `cell`, whose indexes are its parameters.
    fn reader(&mut self, cell: &Cell, args: &[Expr], ty: &Type) -> usize {
        let local = |ty: &Type, name: &str, written| Local {
            name: name.to_string(),
            ty: ty.clone(),
            written,
        };
        let mut locals: Vec<Local> = args.iter().map(|a| local(&a.ty, "i", false)).collect();
        let mut body = match &cell.ty {
            Type::Array(_, len) if *len > MAX_UNROLLED && cell.repr != Repr::Plain => {
                let (result, counter) = (locals.len(), locals.len() + 1);
                locals.push(local(ty, "result", true));
                locals.push(local(&Type::UINT, "k", true));
                let k = Expr::var(Root::Local(counter), Type::UINT);
                let place = Place {
                    root: Root::Local(result),
                    path: vec![Access::Index(k.clone())],
                };
                let element = self.read_inside(&cell.index(k));
                vec![
                    Stmt::Local {
                        id: result,
                        init: None,
                    },
                    Stmt::Local {
                        id: counter,
                        init: None,
                    },
                    count_loop(counter, *len, vec![Stmt::Assign(place, element)]),
                    Stmt::Return(Some(Expr::var(Root::Local(result), ty.clone()))),
                ]
            }
            _ => {
                let whole = self.read_whole(&cell.whole());
                let mut value = whole.unwrap_or_else(|| self.read_parts(&cell.whole()));
                if let Some(row) = &cell.row {
                    value = value.at((**row).clone());
                }
                vec![Stmt::Return(Some(value))]
            }
        };
        if let Some(inside) = self.inside(&cell.expr) {
            let outside = Expr {
                kind: ExprKind::Unary(UnaryOp::Not, Box::new(inside)),
                ty: Type::BOOL,
            };
            let give = vec![Stmt::Return(Some(zero(ty)))];
            body.insert(0, Stmt::If(outside, give, Vec::new()));
        }
        let name = format!("read_{}", self.path_name(&cell.expr));
        self.add_function(name, locals, args.len(), ty.clone(), body)
    }

    /// Adds a function whose first `params` locals are its parameters.
    pub fn add_function(
        &mut self,
        name: String,
        locals: Vec<Local>,
        params: usize,
        ret: Type,
        body: Vec<Stmt>,
    ) -> usize {
        self.new_functions.push(Function {
            name,
            params: (0..params).map(Param::new).collect(),
            ret,
            ret_semantic: None,
            ret_column_major: false,
            ret_precise: false,
            locals,
            body,
            span: self.span,
        });
        self.first_reader + self.new_functions.len() - 1
    }

    /// The name of the last field, or else the variable, of the path `e`.
    pub fn path_name(&self, e: &Expr) -> &str {
        match &e.kind {
            ExprKind::Var(Root::Global(g)) => &self.globals[*g].name,
            ExprKind::Field(x, f) => match x.ty {
                Type::Struct(s) => &self.structs[s].fields[*f].name,
                _ => self.path_name(x),
            },
            ExprKind::Index(x, _) | ExprKind::Swizzle(x, _) => self.path_name(x),
            _ => "value",
        }
    }

    /// Adds the statements that store `value` in `cell`, unless it is outside of its
    /// buffer.
    pub fn write(&mut self, cell: &Cell, mut value: Expr, out: &mut Vec<Stmt>) {
        let Some(inside) = self.inside(&cell.expr) else {
            return self.write_inside(cell, value, out);
        };
        if has_call(&value) {
            value = self.keep(value, out);
        }
        drop_tests(&mut value, &inside);
        let mut stores = Vec::new();
        self.write_inside(cell, value, &mut stores);
        if !stores.is_empty() {
            out.push(Stmt::If(inside, stores, Vec::new()));
        }
    }

    /// Adds the statements that store `value` in `cell`, which is inside of its buffer.
    fn write_inside(&mut self, cell: &Cell, value: Expr, out: &mut Vec<Stmt>) {
        if is_empty(&cell.ty, &self.structs) {
            return;
        }
        if let Some(row) = &cell.row {
            let value = self.keep(value, out);
            let matrix = cell.whole();
            for c in 0..lines(&cell.ty, true).0 {
                let column = matrix.column(Expr::int(i32::from(c)));
                let part = column.component((**row).clone());
                self.write_inside(&part, value.clone().swizzle(vec![c]), out);
            }
            return;
        }
        let stored = cell.expr.ty.clone();
        let value = match &cell.repr {
            Repr::Plain => value,
            Repr::Words(layout, ..) if matches!(layout.shape, Shape::Vector(_, 1)) => {
                let bits = match value.ty.scalar() {
                    Some(Scalar::Bool) => convert(value, &Type::UINT),
                    _ => from_bits(value, Scalar::Uint),
                };
                return self.write_word(cell.target(), bits, out);
            }
            Repr::Bits if value.ty.scalar() == Some(Scalar::Bool) => convert(value, &stored),
            Repr::Bits => from_bits(value, stored.scalar().unwrap_or(Scalar::Uint)),
            Repr::Transposed => Expr::builtin("transpose", vec![value], stored),
            Repr::Atomic => {
                let Type::Atomic(scalar) = stored else {
                    unreachable!("an atomic");
                };
                let args = vec![address(&cell.expr), from_bits(value, scalar)];
                out.push(Stmt::Eval(Expr::builtin("atomicStore", args, Type::Void)));
                return;
            }
            _ => {
                let value = self.keep(value, out);
                return self.write_parts(cell, &value, out);
            }
        };
        out.push(Stmt::Assign(place_of(&cell.expr), value));
    }

    fn write_parts(&mut self, cell: &Cell, value: &Expr, out: &mut Vec<Stmt>) {
        match &cell.ty {
            Type::Array(_, len) if *len > MAX_UNROLLED => {
                let counter = self.new_local(Type::UINT, true);
                let k = Expr::var(Root::Local(counter), Type::UINT);
                let mut body = Vec::new();
                self.write_inside(&cell.index(k.clone()), value.clone().at(k), &mut body);
                out.push(Stmt::Local {
                    id: counter,
                    init: None,
                });
                out.push(count_loop(counter, *len, body));
            }
            Type::Struct(_) => {
                for (f, part) in self.parts(cell).iter().enumerate() {
                    self.write_inside(part, self.member(value.clone(), f), out);
                }
            }
            _ => {
                for (i, part) in self.parts(cell).iter().enumerate() {
                    let value = match value.ty {
                        Type::Vector(..) => value.clone().swizzle(vec![i as u8]),
                        _ => value.clone().at(Expr::int(i as i32)),
                    };
                    self.write_inside(part, value, out);
                }
            }
        }
    }

    /// `cell` with every index that is not cheap kept in a local. A call in the `values`
    /// that run next can change any other index too.
    pub fn pin(&mut self, mut cell: Cell, values: &[Expr], out: &mut Vec<Stmt>) -> Cell {
        let calls = values.iter().any(has_call);
        cell.indexes(&mut |i| {
            if calls || !is_cheap(i) || has_call(i) {
                *i = self.keep(i.clone(), out);
            }
        });
        cell
    }

    /// `value` in a new local, unless it is one already.
    pub(super) fn keep(&mut self, value: Expr, out: &mut Vec<Stmt>) -> Expr {
        if matches!(
            value.kind,
            ExprKind::Var(Root::Local(_)) | ExprKind::Literal(_)
        ) {
            return value;
        }
        let ty = value.ty.clone();
        let id = self.new_local(ty.clone(), false);
        out.push(Stmt::Local {
            id,
            init: Some(value),
        });
        Expr::var(Root::Local(id), ty)
    }

    fn new_local(&mut self, ty: Type, written: bool) -> usize {
        self.locals.push(Local {
            name: String::new(),
            ty,
            written,
        });
        self.locals.len() - 1
    }
}

/// Removes the tests of `inside` from `e`, which runs only where it is true.
fn drop_tests(e: &mut Expr, inside: &Expr) {
    children_mut(e, &mut |x| drop_tests(x, inside));
    if let ExprKind::Select { cond, accept, .. } = &e.kind
        && **cond == *inside
    {
        *e = (**accept).clone();
    }
}

/// `for (; k < len; k++) body`, for a counter that starts at 0 and a `len` above 0.
fn count_loop(counter: usize, len: u32, body: Vec<Stmt>) -> Stmt {
    let k = Expr::var(Root::Local(counter), Type::UINT);
    let place = Place {
        root: Root::Local(counter),
        path: Vec::new(),
    };
    Stmt::Loop {
        body,
        continuing: vec![Stmt::Assign(place, add(k.clone(), 1))],
        break_if: Some(Expr::binary(BinaryOp::Eq, k, Expr::uint(len), Type::BOOL)),
    }
}

/// The place that the path `e` reads.
fn place_of(e: &Expr) -> Place {
    let (base, access) = match &e.kind {
        ExprKind::Field(x, f) => (x, Access::Field(*f)),
        ExprKind::Index(x, i) => (x, Access::Index((**i).clone())),
        ExprKind::Swizzle(x, comps) => (x, Access::Component(comps[0])),
        ExprKind::Var(root) => {
            return Place {
                root: *root,
                path: Vec::new(),
            };
        }
        _ => unreachable!("a path"),
    };
    let mut place = place_of(base);
    place.path.push(access);
    place
}
