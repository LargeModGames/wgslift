//! Where every component of a value lies in a buffer.

use crate::ir::{Literal, StructDef};
use crate::reflection::{self, LayoutType, Member, ScalarType};
use crate::types::{Scalar, Type, round_up};

/// The rules that place values in a buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Rule {
    /// The WGSL uniform address space.
    Wgsl,
    /// The 16-byte registers of a Direct3D constant buffer. DXC places some matrices with
    /// one row or column at other offsets than FXC.
    Registers { dxc: bool },
    /// A Direct3D structured buffer: no padding.
    Tight,
}

/// A value in memory.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Layout {
    /// The bytes from its start to the end of its last component.
    pub size: u32,
    pub align: u32,
    pub shape: Shape,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Shape {
    Vector(Scalar, u8),
    /// The rows of the matrix `ty`, or its columns, one every `stride` bytes.
    Matrix {
        ty: Type,
        column_major: bool,
        stride: u32,
    },
    Array {
        element: Box<Layout>,
        len: u32,
        stride: u32,
    },
    /// A struct, by its index, with its fields and their offsets.
    Struct(usize, Vec<(u32, Layout)>),
}

/// The number of rows, or columns, that memory holds one after the other, and the
/// number of components in each.
pub(crate) fn lines(ty: &Type, column_major: bool) -> (u8, u8) {
    match *ty {
        Type::Matrix { rows, cols, .. } if column_major => (cols, rows),
        Type::Matrix { rows, cols, .. } => (rows, cols),
        _ => (1, ty.size().unwrap_or(1)),
    }
}

/// The WGSL alignment of a vector of 4-byte components.
pub(crate) fn vector_align(size: u8) -> u32 {
    match size {
        1 => 4,
        2 => 8,
        _ => 16,
    }
}

impl Layout {
    /// The layout of a value of type `ty`.
    pub fn of(ty: &Type, column_major: bool, rule: Rule, structs: &[StructDef]) -> Layout {
        match ty {
            Type::Matrix { scalar, .. } => {
                let (count, size) = lines(ty, column_major);
                let line = u32::from(size) * 4;
                let stride = match rule {
                    Rule::Tight => line,
                    Rule::Wgsl if ty.is_wgsl_matrix() => vector_align(size),
                    Rule::Wgsl | Rule::Registers { .. } => 16,
                };
                let align = match rule {
                    Rule::Registers { .. } | Rule::Tight => 4,
                    _ => stride,
                };
                debug_assert!(ty.scalar() == Some(*scalar));
                Layout {
                    size: match rule {
                        Rule::Wgsl => stride * u32::from(count),
                        _ => stride * u32::from(count - 1) + line,
                    },
                    align,
                    shape: Shape::Matrix {
                        ty: ty.clone(),
                        column_major,
                        stride,
                    },
                }
            }
            Type::Array(element, len) => {
                let element = Layout::of(element, column_major, rule, structs);
                let stride = match rule {
                    Rule::Tight => round_up(element.size, element.align),
                    _ => round_up(element.size, 16),
                };
                Layout {
                    size: match rule {
                        Rule::Registers { .. } => stride * (len - 1) + element.size,
                        _ => stride * len,
                    },
                    align: match rule {
                        Rule::Tight => element.align,
                        _ => 16,
                    },
                    shape: Shape::Array {
                        element: Box::new(element),
                        len: *len,
                        stride,
                    },
                }
            }
            Type::Struct(s) => {
                let mut placer = Placer::new(rule, true);
                let fields: Vec<(u32, Layout)> = structs[*s]
                    .fields
                    .iter()
                    .map(|f| {
                        let layout = Layout::of(&f.ty, f.column_major, rule, structs);
                        placer.precision(f.minimum);
                        (placer.place(&layout), layout)
                    })
                    .collect();
                Layout {
                    size: match rule {
                        Rule::Registers { .. } => placer.end,
                        _ => round_up(placer.end, placer.align),
                    },
                    align: match rule {
                        Rule::Tight => 4,
                        _ => 16,
                    },
                    shape: Shape::Struct(*s, fields),
                }
            }
            _ => {
                let (_, size) = lines(ty, false);
                Layout {
                    size: u32::from(size) * 4,
                    align: match rule {
                        Rule::Wgsl => vector_align(size),
                        _ => 4,
                    },
                    shape: Shape::Vector(ty.scalar().unwrap_or(Scalar::Float), size),
                }
            }
        }
    }

    /// Writes a value with these components, in HLSL order, to `out`.
    pub fn write(&self, values: &mut dyn Iterator<Item = Literal>, out: &mut [u8]) {
        let mut put = |offset: usize| {
            let bits = match values.next() {
                Some(Literal::Float(f)) => f.to_bits(),
                Some(Literal::Int(i)) => i as u32,
                Some(Literal::Uint(u)) => u,
                Some(Literal::Bool(b)) => u32::from(b),
                None => 0,
            };
            out[offset..offset + 4].copy_from_slice(&bits.to_le_bytes());
        };
        match &self.shape {
            Shape::Vector(_, n) => (0..usize::from(*n)).for_each(|i| put(i * 4)),
            Shape::Matrix {
                ty,
                column_major,
                stride,
            } => {
                let (rows, cols) = lines(ty, false);
                let stride = *stride as usize;
                for (r, c) in (0..rows).flat_map(|r| (0..cols).map(move |c| (r, c))) {
                    let (r, c) = (usize::from(r), usize::from(c));
                    put(match column_major {
                        true => c * stride + r * 4,
                        false => r * stride + c * 4,
                    });
                }
            }
            Shape::Array {
                element,
                len,
                stride,
            } => {
                for i in 0..*len as usize {
                    element.write(values, &mut out[i * *stride as usize..]);
                }
            }
            Shape::Struct(_, fields) => {
                for (offset, field) in fields {
                    field.write(values, &mut out[*offset as usize..]);
                }
            }
        }
    }

    /// Calls `f` with the component type of every part of the value.
    pub fn scalars(&self, f: &mut dyn FnMut(Scalar)) {
        match &self.shape {
            Shape::Vector(s, _) => f(*s),
            Shape::Matrix { ty, .. } => f(ty.scalar().unwrap_or(Scalar::Float)),
            Shape::Array { element, .. } => element.scalars(f),
            Shape::Struct(_, fields) => fields.iter().for_each(|(_, l)| l.scalars(f)),
        }
    }

    /// The layout for the reflection.
    pub fn reflect(&self, structs: &[StructDef]) -> reflection::Layout {
        let scalar_type = |s: Scalar| match s.base() {
            Scalar::Bool => ScalarType::Bool,
            Scalar::Int => ScalarType::Int,
            Scalar::Uint => ScalarType::Uint,
            _ => ScalarType::Float,
        };
        let ty = match &self.shape {
            Shape::Vector(s, n) => LayoutType::Vector {
                scalar: scalar_type(*s),
                components: *n,
            },
            Shape::Matrix {
                ty,
                column_major,
                stride,
            } => {
                let (rows, columns) = lines(ty, false);
                LayoutType::Matrix {
                    scalar: scalar_type(ty.scalar().unwrap_or(Scalar::Float)),
                    rows,
                    columns,
                    stride: *stride,
                    column_major: *column_major,
                }
            }
            Shape::Array {
                element,
                len,
                stride,
            } => LayoutType::Array {
                len: *len,
                stride: *stride,
                element: Box::new(element.reflect(structs)),
            },
            Shape::Struct(s, fields) => LayoutType::Struct {
                name: structs[*s].name.clone(),
                members: structs[*s]
                    .fields
                    .iter()
                    .zip(fields)
                    .map(|(f, (offset, layout))| Member {
                        name: f.name.clone(),
                        offset: *offset,
                        register: None,
                        default: None,
                        layout: layout.reflect(structs),
                    })
                    .collect(),
            },
        };
        reflection::Layout {
            size: self.size,
            ty,
        }
    }
}

/// Places the members of a struct or a buffer one after the other.
pub(crate) struct Placer {
    rule: Rule,
    in_struct: bool,
    /// The end of the last member.
    pub end: u32,
    /// The largest alignment of a member.
    pub align: u32,
    /// The last member has a minimum-precision type.
    minimum: bool,
}

impl Placer {
    /// For the members of a struct, or of a buffer.
    pub fn new(rule: Rule, in_struct: bool) -> Placer {
        Placer {
            rule,
            in_struct,
            end: 0,
            align: 4,
            minimum: false,
        }
    }

    /// Minimum-precision values do not share a register with other ones.
    pub fn precision(&mut self, minimum: bool) {
        if matches!(self.rule, Rule::Registers { .. }) && minimum != self.minimum {
            self.end = round_up(self.end, 16);
        }
        self.minimum = minimum;
    }

    /// The offset of the next member.
    pub fn place(&mut self, layout: &Layout) -> u32 {
        let start = round_up(self.end, layout.align);
        let starts_register = match self.rule {
            Rule::Tight => false,
            Rule::Wgsl => match &layout.shape {
                Shape::Vector(..) => false,
                Shape::Matrix { ty, .. } => !ty.is_wgsl_matrix(),
                Shape::Array { .. } | Shape::Struct(..) => true,
            },
            // A value that does not start a register stays inside of one.
            Rule::Registers { .. } => self
                .in_one_register(layout)
                .is_none_or(|size| start % 16 + size > 16),
        };
        let offset = if starts_register {
            round_up(start, 16)
        } else {
            start
        };
        self.end = match self.rule {
            Rule::Wgsl if starts_register => offset + round_up(layout.size, 16),
            _ => offset + layout.size,
        };
        self.align = self.align.max(layout.align);
        offset
    }

    /// The bytes that have to lie in one register, or `None` for a value that starts one.
    fn in_one_register(&self, layout: &Layout) -> Option<u32> {
        match &layout.shape {
            Shape::Vector(..) => Some(layout.size),
            Shape::Matrix {
                ty, column_major, ..
            } => {
                // In a struct, DXC looks at the columns also when the rows lie in memory.
                let dxc = self.in_struct && self.rule == Rule::Registers { dxc: true };
                let (count, size) = lines(ty, *column_major || dxc);
                (count == 1).then_some(u32::from(size) * 4)
            }
            Shape::Array { .. } | Shape::Struct(..) => None,
        }
    }

    /// Puts a member at `offset`. The next one goes after all members so far.
    pub fn place_at(&mut self, offset: u32, layout: &Layout) {
        self.end = self.end.max(offset + layout.size);
    }
}
