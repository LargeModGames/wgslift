//! Bit fields of structs. Neighbours share a `uint` field of the struct in the IR.

use std::rc::Rc;

use super::{Analyzer, Named, R};
use crate::ir::{self, Expr};
use crate::types::{Precision, Scalar, Type};
use wgslift_syntax::Span;
use wgslift_syntax::ast;

/// A bit field and the bits that hold it.
#[derive(Debug, Clone)]
pub(crate) struct BitField {
    name: String,
    /// The type in the declaration.
    pub ty: Type,
    /// The `uint` field with the bits.
    word: usize,
    offset: u32,
    width: u32,
}

/// The bit fields of a struct whose fields are being declared.
#[derive(Default)]
pub(super) struct Packing {
    pub fields: Vec<Rc<BitField>>,
    words: usize,
    /// The bits left in the last field of the struct.
    pub free: u32,
}

impl Analyzer<'_> {
    /// Adds the bit field `d` to the last field of the struct, or to a new one when it does
    /// not fit.
    pub(super) fn pack(
        &mut self,
        d: &ast::Declarator,
        named: &Named,
        fields: &mut Vec<ir::Field>,
        packing: &mut Packing,
    ) -> R<()> {
        let width = d.bits.as_ref().expect("a bit field");
        let integer = matches!(named.ty, Type::Scalar(s) if s.base() != Scalar::Float);
        if !integer || !d.array.is_empty() {
            return Err(self.error(d.span, "a bit field needs an integer type"));
        }
        if named.precision != Precision::Exact {
            return Err(self.unsupported(d.span, "bit fields of 16 bits are not supported yet"));
        }
        let bits = self.const_int(width)?;
        let has_name = !d.name.name.starts_with('<');
        if !(i64::from(has_name)..=32).contains(&bits) {
            let message = format!("a bit field cannot have {bits} bits");
            return Err(self.error(width.span, message));
        }
        let width = bits as u32;
        if width == 0 {
            packing.free = 0;
            return Ok(());
        }
        if packing.free < width {
            let name = format!("<bits {}>", packing.words);
            fields.push(ir::Field::new(name, Type::Scalar(Scalar::Uint)));
            packing.words += 1;
            packing.free = 32;
        }
        if has_name {
            packing.fields.push(Rc::new(BitField {
                name: d.name.name.clone(),
                ty: named.ty.clone(),
                word: fields.len() - 1,
                offset: 32 - packing.free,
                width,
            }));
        }
        packing.free -= width;
        Ok(())
    }

    /// The field `name` of the struct `s`, also as `Base::x`: its index and type, and the
    /// bits of a bit field.
    pub fn field(&self, s: usize, name: &str) -> Option<(usize, Type, Option<Rc<BitField>>)> {
        if let Some((base, field)) = name.rsplit_once("::") {
            // The fields of a base come first in each struct that derives from it.
            return self.field(self.base_named(s, base)?, field);
        }
        let fields = &self.module.structs[s].fields;
        if let Some(i) = fields.iter().position(|f| f.name == name) {
            return Some((i, fields[i].ty.clone(), None));
        }
        let bits = self.bit_fields.get(&s)?.iter().find(|b| b.name == name)?;
        Some((bits.word, fields[bits.word].ty.clone(), Some(bits.clone())))
    }

    /// The value of a bit field in `word`.
    pub fn extract(&mut self, word: Expr, bits: &BitField) -> Expr {
        let scalar = bits.ty.scalar().expect("a bit field is a number");
        let signed = match scalar {
            Scalar::Enum(e) => e.signed_bits,
            other => other.base() == Scalar::Int,
        };
        let base = if signed { Scalar::Int } else { Scalar::Uint };
        let mut value = self.scalar_convert(word, base);
        if bits.width < 32 {
            let args = vec![value, Expr::uint(bits.offset), Expr::uint(bits.width)];
            value = Expr::builtin("extractBits", args, Type::Scalar(base));
        }
        self.scalar_convert(value, scalar)
    }

    /// `word` after `value` is stored in a bit field.
    pub fn insert(&mut self, word: Expr, value: Expr, bits: &BitField) -> Expr {
        let value = self.scalar_convert(value, Scalar::Uint);
        if bits.width == 32 {
            return value;
        }
        let ends = [Expr::uint(bits.offset), Expr::uint(bits.width)];
        let args = [word, value].into_iter().chain(ends).collect();
        Expr::builtin("insertBits", args, Type::Scalar(Scalar::Uint))
    }

    /// Fails for a struct with bit fields, whose conversions dxc mixes up.
    pub fn without_bit_fields(&mut self, s: usize, span: Span) -> R<()> {
        if self.bit_fields.contains_key(&s) {
            let message = "conversions of a struct with bit fields are not supported; \
                           assign its fields one by one";
            return Err(self.unsupported(span, message));
        }
        Ok(())
    }

    /// A struct with bit fields from the values in a `{}` list.
    pub fn build_packed(&mut self, s: usize, values: Vec<Expr>, span: Span) -> R<Expr> {
        let bit_fields = self.bit_fields[&s].clone();
        let fields = self.module.structs[s].fields.clone();
        let mut values = values.into_iter();
        let mut parts = Vec::new();
        for (i, field) in fields.iter().enumerate() {
            let mut inside = bit_fields.iter().filter(|b| b.word == i).peekable();
            if inside.peek().is_none() {
                parts.push(self.build(&field.ty, &mut values, span)?);
                continue;
            }
            let mut word = Expr::uint(0);
            for bits in inside {
                let value = self.build(&bits.ty, &mut values, span)?;
                word = self.insert(word, value, bits);
            }
            parts.push(word);
        }
        match values.count() {
            0 => Ok(Expr::construct(parts, Type::Struct(s))),
            _ => Err(self.error(span, "too many values")),
        }
    }
}
