//! Constant buffers: the uniforms outside a `cbuffer`, the members of each `cbuffer`,
//! and `ConstantBuffer<T>`.

use wgslift_syntax::Span;
use wgslift_syntax::ast::{self, Modifier};

use super::expr::type_name;
use super::{Analyzer, element};
use crate::Stage;
use crate::ir::{Automatic, BlockKind, BlockMember, Global, Space, UniformBlock};
use crate::reflection::Register;
use crate::types::{Precision, Type};

impl Analyzer<'_> {
    /// Adds a `cbuffer` or `tbuffer`, and answers its index.
    pub fn declare_buffer(&mut self, b: &ast::BufferBlock) -> usize {
        if !self.dialect.constant_buffers {
            return self.globals_block();
        }
        let block = self.add_block(b.name.name.clone(), BlockKind::Buffer);
        let texture_buffer = b.kind == ast::BufferKind::Texture;
        let classes = if texture_buffer { "t" } else { "bc" };
        self.module.blocks[block].register = self.register(&b.bindings, classes);
        self.module.blocks[block].automatic = Automatic {
            texture_buffer,
            space: self.register_space(&b.bindings),
        };
        self.module.blocks[block].vulkan = self.vulkan_binding(&b.attributes);
        self.ignored_attributes(&b.attributes, !b.bindings.registers.is_empty());
        block
    }

    /// The block of the uniforms outside a `cbuffer`.
    pub fn globals_block(&mut self) -> usize {
        let name = UniformBlock::GLOBALS;
        let known = self.module.blocks.iter().position(|b| b.name == name);
        known.unwrap_or_else(|| {
            let kind = if self.dialect.constant_buffers {
                BlockKind::Buffer
            } else {
                BlockKind::Merged
            };
            self.add_block(name.to_string(), kind)
        })
    }

    fn add_block(&mut self, name: String, kind: BlockKind) -> usize {
        self.module.blocks.push(UniformBlock {
            name,
            kind,
            members: Vec::new(),
            register: None,
            automatic: Automatic::default(),
            vulkan: None,
        });
        self.module.blocks.len() - 1
    }

    /// Declares the variables of `ConstantBuffer<T> a, b;` or `TextureBuffer<T> a, b;`.
    pub fn declare_object_buffers(&mut self, v: &ast::VarDecl) {
        let [ast::TypeArg::Type(inner)] = v.ty.args.as_slice() else {
            let message = format!("`{}` needs one struct type", v.ty.name.name);
            self.error(v.ty.span, message);
            return;
        };
        let Ok(named) = self.resolve(inner) else {
            return;
        };
        let mut declarators = v.declarators.iter();
        let placed = declarators.all(|d| !d.bindings.registers.is_empty());
        self.ignored_attributes(&v.attributes, placed);
        if !matches!(named.ty, Type::Struct(_)) {
            let message = format!(
                "`{}` holds a struct, not {}",
                v.ty.name.name,
                type_name(&named.ty)
            );
            self.error(inner.span, message);
            return;
        }
        if self.plain_data(&named.ty, inner.span).is_err() {
            return;
        }
        self.check_buffer_type(named.precision, inner.span);
        for d in &v.declarators {
            if !d.array.is_empty() {
                self.unsupported(d.span, "arrays of constant buffers are not supported yet");
                continue;
            }
            let texture_buffer = v.ty.name.name == "TextureBuffer";
            let register = self.register(&d.bindings, if texture_buffer { "t" } else { "b" });
            let automatic = Automatic {
                texture_buffer,
                space: self.register_space(&d.bindings),
            };
            let global = Global::new(
                d.name.name.clone(),
                named.ty.clone(),
                Space::Uniform,
                d.span,
            );
            let Some(index) = self.add_global(global) else {
                continue;
            };
            let block = self.add_block(d.name.name.clone(), BlockKind::Object);
            self.module.blocks[block].register = register;
            self.module.blocks[block].automatic = automatic;
            self.module.blocks[block].vulkan = self.vulkan_binding(&v.attributes);
            self.module.blocks[block].members.push(BlockMember {
                global: index,
                offset: None,
                default: None,
                minimum: None,
            });
        }
    }

    /// The last value in a constant buffer of a `ty` has a minimum-precision type. DXC
    /// does not look into a struct.
    pub fn ends_minimum(&self, ty: &Type) -> bool {
        match element(ty) {
            Type::Struct(s) => {
                let last = self.module.structs[*s].fields.last();
                last.is_some_and(|f| f.minimum)
            }
            ty => ty
                .scalar()
                .is_some_and(|s| s.precision() == Precision::Minimum),
        }
    }

    /// The offset that a `packoffset`, or a `register(c4)` outside a `cbuffer`, gives a
    /// variable of type `ty` in `block`.
    pub fn member_offset(
        &mut self,
        block: usize,
        bindings: &ast::Bindings,
        register: Option<Register>,
        ty: &Type,
    ) -> Option<u32> {
        let block = &self.module.blocks[block];
        if block.kind == BlockKind::Merged {
            return None;
        }
        let Some(pack) = &bindings.packoffset else {
            let r = register.filter(|r| r.class == 'c' && block.name == UniformBlock::GLOBALS)?;
            return self.register_offset(r.index, bindings.registers[0].span);
        };
        let slot = pack.slot.name.to_ascii_lowercase();
        let register = slot.strip_prefix('c').and_then(|n| match n {
            "" => Some(0),
            n => n.parse::<u32>().ok(),
        });
        let component = match pack.component.as_ref().map(|c| c.name.as_str()) {
            None | Some("x" | "r") => Some(0),
            Some("y" | "g") => Some(1),
            Some("z" | "b") => Some(2),
            Some("w" | "a") => Some(3),
            _ => None,
        };
        let Some((register, component)) = register.zip(component) else {
            self.error(pack.span, "expected an offset such as `packoffset(c4.y)`");
            return None;
        };
        // Only a vector can start inside a register, and it cannot leave it.
        let room = match ty.size() {
            Some(n) => component + u32::from(n) <= 4,
            None => component == 0,
        };
        if !room {
            let message = format!("{} does not fit at this offset", type_name(ty));
            self.error(pack.span, message);
            return None;
        }
        Some(self.register_offset(register, pack.span)? + component * 4)
    }

    /// The offset of register `index`, which must be in a constant buffer.
    fn register_offset(&mut self, index: u32, span: Span) -> Option<u32> {
        if index >= 4096 {
            self.error(span, "a constant buffer has at most 4096 registers");
            return None;
        }
        Some(index * 16)
    }

    /// A buffer holds the matrices of a declaration by columns: `modifiers` are the
    /// ones before it, and `typedef` is what its type name says.
    pub fn column_major(&self, modifiers: &[Modifier], typedef: Option<bool>, ty: &Type) -> bool {
        matches!(element(ty), Type::Matrix { .. })
            && majority(modifiers)
                .or(typedef)
                .unwrap_or(self.dialect.column_major)
    }

    /// Reports a type that has another size in WGSL, for a value in a buffer.
    pub fn check_buffer_type(&mut self, precision: Precision, span: Span) {
        if matches!(precision, Precision::Widened | Precision::Lowered) {
            self.unsupported(
                span,
                "16-bit and 64-bit values in buffers are not supported",
            );
        }
    }

    /// Warns about attributes for Vulkan that change the interface, which stays the one of
    /// Direct3D. A buffer that is `placed` by a register needs no warning.
    pub fn ignored_attributes(&mut self, attributes: &[ast::Attribute], placed: bool) {
        for a in attributes {
            let result = match a.name.name.as_str() {
                "vk::push_constant" if !placed => "this is a uniform buffer",
                "vk::offset" => "a buffer has the offsets of Direct3D",
                "vk::constant_id" => "this is not a specialization constant",
                "vk::index" => "this is a color target, not a second source of blending",
                _ => continue,
            };
            self.warning(a.span, format!("`{}` has no effect: {result}", a.name.name));
        }
    }

    /// The group and the binding of a `[[vk::binding(binding, group)]]`.
    pub fn vulkan_binding(&mut self, attributes: &[ast::Attribute]) -> Option<(u32, u32)> {
        let attribute = attributes.iter().find(|a| a.name.name == "vk::binding")?;
        let mut numbers = Vec::new();
        for arg in &attribute.args {
            numbers.push(u32::try_from(self.const_int(arg).ok()?).ok()?);
        }
        match numbers[..] {
            [binding] => Some((0, binding)),
            [binding, group] => Some((group, binding)),
            _ => {
                self.error(attribute.span, "`vk::binding` takes a binding and a set");
                None
            }
        }
    }

    /// The number in `register(space2)`, which leaves the register open, or 0.
    pub fn register_space(&self, bindings: &ast::Bindings) -> u32 {
        let registers = bindings.registers.iter();
        registers.filter_map(open_space).next().unwrap_or(0)
    }

    /// The slot of the first `register(...)` for every profile or for one of the stage. Its
    /// register type must be in `classes`, unless that is empty.
    pub fn register(&mut self, bindings: &ast::Bindings, classes: &str) -> Option<Register> {
        let stage = match self.stage {
            Stage::Fragment => "ps",
            Stage::Vertex => "vs",
            Stage::Compute => "cs",
        };
        let register = bindings.registers.iter().find(|r| {
            r.profile
                .as_ref()
                .is_none_or(|p| p.name.to_ascii_lowercase().starts_with(stage))
        })?;
        if !self.dialect.fxc && open_space(register).is_some() {
            return None;
        }
        let slot = register.slot.name.to_ascii_lowercase();
        let mut digits = slot.chars();
        let class = digits.next().filter(char::is_ascii_alphabetic);
        let number = match digits.as_str() {
            "" if register.subcomponent.is_some() => Some(0),
            n => n.parse::<u32>().ok(),
        };
        let offset = match &register.subcomponent {
            Some(e) => u32::try_from(self.const_int(e).ok()?).ok(),
            None => Some(0),
        };
        let space = match &register.space {
            Some(s) => s
                .name
                .strip_prefix("space")
                .and_then(|n| n.parse::<u32>().ok()),
            None => Some(0),
        };
        let index = number.zip(offset).and_then(|(n, o)| n.checked_add(o));
        match (class, index, space) {
            (Some(class), Some(_), Some(_)) if !classes.is_empty() && !classes.contains(class) => {
                let names: Vec<String> = classes.chars().map(|c| format!("`{c}`")).collect();
                let message = format!("this needs a register of the type {}", names.join(" or "));
                self.error(register.span, message);
                None
            }
            (Some(class), Some(index), Some(space)) => Some(Register {
                class,
                index,
                space,
            }),
            _ => {
                self.error(register.span, "expected a register such as `t0` or `c4`");
                None
            }
        }
    }
}

/// The space in `register(space2)`.
fn open_space(register: &ast::Register) -> Option<u32> {
    let number = register.slot.name.strip_prefix("space")?;
    number.parse().ok()
}

/// The order of matrices that the last `row_major` or `column_major` sets.
pub(crate) fn majority(modifiers: &[Modifier]) -> Option<bool> {
    modifiers.iter().rev().find_map(|m| match m {
        Modifier::ColumnMajor => Some(true),
        Modifier::RowMajor => Some(false),
        _ => None,
    })
}
