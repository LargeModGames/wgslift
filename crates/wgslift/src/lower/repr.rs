//! The WGSL types that hold a value where its layout puts it.
//!
//! A value keeps its own type when WGSL places it as the layout does. Otherwise it is
//! stored in another form: a bool as a `u32`, a tightly packed `float3` as an array of
//! three floats, and the members of a constant buffer that WGSL cannot place one by
//! one as the `vec4` registers that they share.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::layout::{Layout, Shape, lines, vector_align};
use crate::ir::{Expr, Field, StructDef};
use crate::types::{Scalar, Type, round_up};

/// How a value is stored.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Repr {
    /// As its own type.
    Plain,
    /// Not at all: it has no components.
    Empty,
    /// A scalar or vector as the bits of another component type: a bool as a `u32`.
    Bits,
    /// An integer, or the bits of a float, in an `atomic`.
    Atomic,
    /// A float matrix with one WGSL column for each HLSL column.
    Transposed,
    /// A vector as an array of its components.
    Lanes(Rc<Repr>),
    /// A matrix as an array of its rows, or of its columns.
    Lines { column_major: bool, line: Rc<Repr> },
    /// An array.
    Array(Rc<Repr>),
    /// A struct.
    Struct(Rc<[Part]>),
    /// A part of an array of registers, or of one register.
    Registers(Rc<Layout>, Position),
    /// A whole byte address buffer, with the form of one word.
    Bytes(Rc<Repr>),
    /// A part of the words of a byte address buffer. This has the constant part of its
    /// address, the computed part and the form of one word.
    Words(Rc<Layout>, u32, Box<Expr>, Rc<Repr>),
}

/// The place of a value in an array of registers.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Position {
    /// The constant part, in bytes.
    pub offset: u32,
    /// The computed part, in registers.
    pub register: Option<Box<Expr>>,
}

/// How a struct field is stored.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Part {
    /// The field of the stored struct; `None` for a value without components.
    pub field: Option<usize>,
    pub repr: Repr,
}

/// A stored value: its WGSL type with the size and alignment, and its form.
#[derive(Debug, Clone)]
pub(super) struct Stored {
    pub ty: Type,
    pub repr: Repr,
    size: u32,
    align: u32,
}

/// One step from a variable to an atomic part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Step {
    Field(usize),
    Element,
}

/// The parts of a variable that atomic operations use.
pub(super) type Atomics = HashSet<Vec<Step>>;

/// Makes the stored types of a module.
#[derive(Default)]
pub(super) struct Planner {
    /// The structs in uniform buffers, by index.
    uniform: HashMap<usize, Stored>,
    /// The structs in uniform arrays, with an alignment of 16.
    aligned: HashMap<usize, Stored>,
    /// The structs in storage buffers without atomics, by index and alignment.
    storage: HashMap<(usize, u32), Stored>,
}

/// One field of a stored uniform struct.
struct Slot {
    name: String,
    offset: u32,
    ty: Type,
    size: u32,
    align: u32,
}

impl Slot {
    /// The type must start at a multiple of 16 and fill whole registers.
    fn wide(&self) -> bool {
        matches!(self.ty, Type::Array(..) | Type::Struct(_))
    }

    /// The bytes it takes.
    fn taken(&self) -> u32 {
        if self.wide() {
            round_up(self.size, 16)
        } else {
            self.size
        }
    }
}

/// The largest power of 2 that divides `n`; no limit for 0.
pub(super) fn alignment_of(n: u32) -> u32 {
    if n == 0 {
        16
    } else {
        1 << n.trailing_zeros().min(4)
    }
}

fn vector(scalar: Scalar, size: u8) -> Stored {
    let (repr, scalar) = match scalar {
        Scalar::Bool => (Repr::Bits, Scalar::Uint),
        s => (Repr::Plain, s),
    };
    Stored {
        ty: Type::vector(scalar, size),
        repr,
        size: u32::from(size) * 4,
        align: vector_align(size),
    }
}

fn matrix(ty: &Type, column_major: bool) -> Stored {
    let (count, size) = lines(ty, column_major);
    let align = vector_align(size);
    Stored {
        ty: Type::matrix(count, size),
        repr: if column_major {
            Repr::Transposed
        } else {
            Repr::Plain
        },
        size: align * u32::from(count),
        align,
    }
}

fn array(element: Stored, len: u32, stride: u32) -> Stored {
    Stored {
        ty: Type::Array(Box::new(element.ty), len),
        repr: match element.repr {
            Repr::Plain => Repr::Plain,
            repr => Repr::Array(Rc::new(repr)),
        },
        size: stride * len,
        align: element.align,
    }
}

impl Planner {
    /// The struct of a uniform block with these members at their offsets, and how each
    /// member is stored.
    pub fn block(
        &mut self,
        name: String,
        members: &[(String, u32, Layout)],
        structs: &mut Vec<StructDef>,
    ) -> (Type, Rc<[Part]>) {
        let (fields, parts) = self.uniform_fields(members, structs);
        let fields = fields.into_iter().map(|(f, _)| f).collect();
        structs.push(StructDef { name, fields });
        (Type::Struct(structs.len() - 1), parts)
    }

    /// The struct that is a whole uniform buffer, when WGSL can place its fields.
    pub fn object(
        &mut self,
        layout: &Layout,
        structs: &mut Vec<StructDef>,
    ) -> Option<(Type, Repr)> {
        self.uniform(layout, structs).map(|s| (s.ty, s.repr))
    }

    /// A value in a uniform buffer, or `None` when no WGSL type fits its layout.
    fn uniform(&mut self, layout: &Layout, structs: &mut Vec<StructDef>) -> Option<Stored> {
        match &layout.shape {
            _ if layout.size == 0 => None,
            Shape::Vector(s, n) => Some(vector(*s, *n)),
            Shape::Matrix {
                ty,
                column_major,
                stride,
            } => {
                let fits = *stride == vector_align(lines(ty, *column_major).1);
                (ty.is_wgsl_matrix() && fits).then(|| matrix(ty, *column_major))
            }
            Shape::Array {
                element,
                len,
                stride,
            } => {
                let mut stored = self.uniform(element, structs)?;
                if let Shape::Struct(s, _) = element.shape
                    && stored.align < 16
                {
                    stored = self.aligned(s, stored, structs);
                }
                let fits = round_up(stored.size, stored.align) == *stride;
                fits.then(|| array(stored, *len, *stride))
            }
            Shape::Struct(s, fields) => {
                if let Some(stored) = self.uniform.get(s) {
                    return Some(stored.clone());
                }
                let names = structs[*s].fields.iter().map(|f| f.name.clone());
                let members: Vec<_> = names
                    .zip(fields)
                    .map(|(name, (offset, layout))| (name, *offset, layout.clone()))
                    .collect();
                let (fields, parts) = self.uniform_fields(&members, structs);
                let align = fields.iter().map(|(_, s)| s.align).max().unwrap_or(4);
                let end = fields.last().map_or(0, |(_, s)| s.offset + s.taken());
                let fields: Vec<Field> = fields.into_iter().map(|(f, _)| f).collect();
                let (ty, repr) = stored_struct(*s, fields, parts, "uniform", structs);
                let stored = Stored {
                    ty,
                    repr,
                    size: round_up(end, align),
                    align,
                };
                self.uniform.insert(*s, stored.clone());
                Some(stored)
            }
        }
    }

    /// The struct `stored`, which holds the HLSL struct `s`, with an alignment of 16.
    fn aligned(&mut self, s: usize, stored: Stored, structs: &mut Vec<StructDef>) -> Stored {
        if let Some(aligned) = self.aligned.get(&s) {
            return aligned.clone();
        }
        let Type::Struct(from) = stored.ty else {
            unreachable!("a stored struct");
        };
        let mut def = structs[from].clone();
        if stored.repr == Repr::Plain {
            def.name = format!("{}_uniform", def.name);
        }
        def.fields[0].align = Some(16);
        let repr = match stored.repr {
            Repr::Plain => Repr::Struct((0..def.fields.len()).map(super::plain_part).collect()),
            repr => repr,
        };
        structs.push(def);
        let aligned = Stored {
            ty: Type::Struct(structs.len() - 1),
            repr,
            size: round_up(stored.size, 16),
            align: 16,
        };
        self.aligned.insert(s, aligned.clone());
        aligned
    }

    /// The fields that hold `members` at their offsets, and how each member is stored.
    fn uniform_fields(
        &mut self,
        members: &[(String, u32, Layout)],
        structs: &mut Vec<StructDef>,
    ) -> (Vec<(Field, Slot)>, Rc<[Part]>) {
        let mut slots: Vec<Option<(Slot, Repr)>> = Vec::new();
        for (name, offset, layout) in members {
            let stored = self.uniform(layout, structs);
            slots.push(stored.map(|s| {
                let slot = Slot {
                    name: name.clone(),
                    offset: *offset,
                    ty: s.ty,
                    size: s.size,
                    align: s.align,
                };
                (slot, s.repr)
            }));
        }
        let mut order: Vec<usize> = (0..members.len())
            .filter(|&i| members[i].2.size > 0)
            .collect();
        order.sort_by_key(|&i| members[i].1);
        // The registers that a member lies in.
        let range = |i: usize| {
            let (_, offset, layout) = &members[i];
            (offset / 16, (offset + layout.size).div_ceil(16))
        };
        // A type that is not aligned or that covers the next member does not fit.
        for (k, &i) in order.iter().enumerate() {
            let next = order.get(k + 1).map_or(u32::MAX, |&n| members[n].1);
            let fits = |s: &Slot| {
                let align = if s.wide() || k == 0 { 16 } else { s.align };
                s.offset.is_multiple_of(align) && s.offset + s.taken() <= next
            };
            if slots[i].as_ref().is_some_and(|(s, _)| !fits(s)) {
                slots[i] = None;
            }
        }
        // Members that share a register with one that has no type have none either.
        let mut rest = order.as_slice();
        while let Some(&first) = rest.first() {
            let mut end = range(first).1;
            let shares = |i: &&usize| {
                let shares = range(**i).0 < end;
                end = end.max(range(**i).1);
                shares
            };
            let count = 1 + rest[1..].iter().take_while(shares).count();
            let (run, tail) = rest.split_at(count);
            if run.iter().any(|&i| slots[i].is_none()) {
                run.iter().for_each(|&i| slots[i] = None);
            }
            rest = tail;
        }
        let empty = Part {
            field: None,
            repr: Repr::Empty,
        };
        let mut parts = vec![empty; members.len()];
        let mut fields: Vec<Slot> = Vec::new();
        let mut rest = order.as_slice();
        while let Some((&i, tail)) = rest.split_first() {
            if fields.is_empty() && range(i).0 > 0 {
                let (ty, size) = registers(range(i).0, Scalar::Float);
                fields.push(Slot {
                    name: "unused".to_string(),
                    offset: 0,
                    ty,
                    size,
                    align: 16,
                });
            }
            if let Some((slot, repr)) = slots[i].take() {
                parts[i] = Part {
                    field: Some(fields.len()),
                    repr,
                };
                fields.push(slot);
                rest = tail;
                continue;
            }
            // A run of members that share registers.
            let (start, mut end) = range(i);
            let mut count = 1;
            while let Some(&next) = rest.get(count)
                && range(next).0 < end
            {
                end = end.max(range(next).1);
                count += 1;
            }
            let (run, tail) = rest.split_at(count);
            let mut floats = true;
            for &m in run {
                members[m].2.scalars(&mut |s| floats &= s == Scalar::Float);
                let position = Position {
                    offset: members[m].1 - start * 16,
                    register: None,
                };
                parts[m] = Part {
                    field: Some(fields.len()),
                    repr: Repr::Registers(Rc::new(members[m].2.clone()), position),
                };
            }
            let names: Vec<&str> = run.iter().map(|&m| members[m].0.as_str()).collect();
            let scalar = if floats { Scalar::Float } else { Scalar::Uint };
            let (ty, size) = registers(end - start, scalar);
            fields.push(Slot {
                name: match names.as_slice() {
                    [first, .., last] if names.len() > 3 => format!("{first}_to_{last}"),
                    names => names.join("_"),
                },
                offset: start * 16,
                ty,
                size,
                align: 16,
            });
            rest = tail;
        }
        (with_attributes(fields, structs), parts.into())
    }

    /// A value in a storage buffer, at a place with the alignment `limit`.
    pub fn storage(
        &mut self,
        layout: &Layout,
        limit: u32,
        path: &mut Vec<Step>,
        atomics: &Atomics,
        structs: &mut Vec<StructDef>,
    ) -> Stored {
        match &layout.shape {
            Shape::Vector(s, n) => lanes(*s, *n, limit, path, atomics),
            Shape::Matrix {
                ty,
                column_major,
                stride,
            } => {
                let (count, size) = lines(ty, *column_major);
                let align = vector_align(size);
                if ty.is_wgsl_matrix() && *stride == align && align <= limit {
                    return matrix(ty, *column_major);
                }
                let scalar = ty.scalar().unwrap_or(Scalar::Float);
                let limit = limit.min(alignment_of(*stride));
                let line = lanes(scalar, size, limit, path, &Atomics::new());
                Stored {
                    ty: Type::Array(Box::new(line.ty), u32::from(count)),
                    repr: Repr::Lines {
                        column_major: *column_major,
                        line: Rc::new(line.repr),
                    },
                    size: layout.size,
                    align: line.align,
                }
            }
            Shape::Array {
                element,
                len,
                stride,
            } => {
                path.push(Step::Element);
                let limit = limit.min(alignment_of(*stride));
                let element = self.storage(element, limit, path, atomics, structs);
                path.pop();
                array(element, *len, *stride)
            }
            Shape::Struct(s, fields) => {
                let limit = limit.min(alignment_of(layout.size));
                let atomic = atomics.iter().any(|a| a.starts_with(path));
                if !atomic && let Some(stored) = self.storage.get(&(*s, limit)) {
                    return stored.clone();
                }
                let names: Vec<String> =
                    structs[*s].fields.iter().map(|f| f.name.clone()).collect();
                let mut new = Vec::new();
                let mut parts = Vec::new();
                let mut align = 4;
                for (i, ((offset, field), name)) in fields.iter().zip(names).enumerate() {
                    path.push(Step::Field(i));
                    let limit = limit.min(alignment_of(*offset));
                    let stored = self.storage(field, limit, path, atomics, structs);
                    path.pop();
                    if field.size == 0 {
                        parts.push(Part {
                            field: None,
                            repr: Repr::Empty,
                        });
                        continue;
                    }
                    parts.push(Part {
                        field: Some(new.len()),
                        repr: stored.repr,
                    });
                    align = align.max(stored.align);
                    new.push(Field::new(name, stored.ty));
                }
                let (ty, repr) = stored_struct(*s, new, parts.into(), "packed", structs);
                let stored = Stored {
                    ty,
                    repr,
                    size: layout.size,
                    align,
                };
                if !atomic {
                    self.storage.insert((*s, limit), stored.clone());
                }
                stored
            }
        }
    }

    /// A workgroup variable of type `ty` with atomic parts.
    pub fn workgroup(
        &mut self,
        ty: &Type,
        path: &mut Vec<Step>,
        atomics: &Atomics,
        structs: &mut Vec<StructDef>,
    ) -> (Type, Repr) {
        if !atomics.iter().any(|a| a.starts_with(path)) {
            return (ty.clone(), Repr::Plain);
        }
        match ty {
            Type::Array(element, len) => {
                path.push(Step::Element);
                let (element, repr) = self.workgroup(element, path, atomics, structs);
                path.pop();
                (
                    Type::Array(Box::new(element), *len),
                    Repr::Array(Rc::new(repr)),
                )
            }
            Type::Struct(s) => {
                let fields: Vec<(String, Type)> = structs[*s]
                    .fields
                    .iter()
                    .map(|f| (f.name.clone(), f.ty.clone()))
                    .collect();
                let mut new = Vec::new();
                let mut parts = Vec::new();
                for (i, (name, ty)) in fields.into_iter().enumerate() {
                    path.push(Step::Field(i));
                    let (ty, repr) = self.workgroup(&ty, path, atomics, structs);
                    path.pop();
                    parts.push(Part {
                        field: Some(i),
                        repr,
                    });
                    new.push(Field::new(name, ty));
                }
                stored_struct(*s, new, parts.into(), "shared", structs)
            }
            Type::Matrix { scalar, .. } => {
                let (count, size) = lines(ty, false);
                path.push(Step::Element);
                let line = lanes(*scalar, size, 16, path, atomics);
                path.pop();
                let repr = Repr::Lines {
                    column_major: false,
                    line: Rc::new(line.repr),
                };
                (Type::Array(Box::new(line.ty), u32::from(count)), repr)
            }
            _ => {
                let scalar = ty.scalar().unwrap_or(Scalar::Uint);
                let stored = lanes(scalar, ty.size().unwrap_or(1), 16, path, atomics);
                (stored.ty, stored.repr)
            }
        }
    }
}

/// A vector in memory with the alignment `limit`: as itself, or as an array of its
/// components.
fn lanes(scalar: Scalar, size: u8, limit: u32, path: &[Step], atomics: &Atomics) -> Stored {
    let atomic = atomics.iter().any(|a| a.starts_with(path));
    if !atomic && vector_align(size) <= limit {
        return vector(scalar, size);
    }
    let lane = if atomic {
        let integer = match scalar {
            Scalar::Int => Scalar::Int,
            _ => Scalar::Uint,
        };
        Stored {
            ty: Type::Atomic(integer),
            repr: Repr::Atomic,
            size: 4,
            align: 4,
        }
    } else {
        vector(scalar, 1)
    };
    if size == 1 {
        return lane;
    }
    Stored {
        ty: Type::Array(Box::new(lane.ty), u32::from(size)),
        repr: Repr::Lanes(Rc::new(lane.repr)),
        size: u32::from(size) * 4,
        align: 4,
    }
}

/// `count` registers and their size.
fn registers(count: u32, scalar: Scalar) -> (Type, u32) {
    let register = Type::Vector(scalar, 4);
    let ty = match count {
        1 => register,
        _ => Type::Array(Box::new(register), count),
    };
    (ty, count * 16)
}

/// The type for a struct with these fields: struct `s` itself when it is the same.
fn stored_struct(
    s: usize,
    fields: Vec<Field>,
    parts: Rc<[Part]>,
    suffix: &str,
    structs: &mut Vec<StructDef>,
) -> (Type, Repr) {
    let own = &structs[s];
    let same = |(a, b): (&Field, &Field)| {
        a.name == b.name && a.ty == b.ty && b.align.is_none() && b.size.is_none()
    };
    if own.fields.len() == fields.len()
        && parts.iter().all(|p| p.repr == Repr::Plain)
        && own.fields.iter().zip(&fields).all(same)
    {
        return (Type::Struct(s), Repr::Plain);
    }
    let name = format!("{}_{suffix}", own.name);
    structs.push(StructDef { name, fields });
    (Type::Struct(structs.len() - 1), Repr::Struct(parts))
}

/// The alignment of a type without the `@align` attributes inside, which naga ignores.
fn own_align(ty: &Type, structs: &[StructDef]) -> u32 {
    match ty {
        Type::Array(element, _) => own_align(element, structs),
        Type::Struct(s) => {
            let fields = structs[*s].fields.iter();
            let aligns = fields.map(|f| own_align(&f.ty, structs));
            aligns.max().unwrap_or(4)
        }
        _ => vector_align(lines(ty, false).1),
    }
}

/// The struct fields for slots in offset order, with the attributes that put each one
/// at its offset.
fn with_attributes(slots: Vec<Slot>, structs: &[StructDef]) -> Vec<(Field, Slot)> {
    let next: Vec<Option<(u32, u32)>> = slots
        .iter()
        .skip(1)
        .map(|s| Some((s.offset, if s.wide() { 16 } else { s.align })))
        .chain([None])
        .collect();
    slots
        .into_iter()
        .zip(next)
        .map(|(slot, next)| {
            let mut field = Field::new(slot.name.clone(), slot.ty.clone());
            field.align = (slot.wide() && own_align(&slot.ty, structs) < 16).then_some(16);
            let end = slot.offset + slot.taken();
            field.size = match next {
                Some((offset, align)) if round_up(end, align) != offset => {
                    Some(offset - slot.offset)
                }
                _ => (slot.taken() != slot.size).then_some(slot.taken()),
            };
            (field, slot)
        })
        .collect()
}
