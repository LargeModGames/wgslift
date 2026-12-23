//! Compares the reflection of wgslift with what naga finds in the WGSL.

use std::collections::BTreeMap;

use naga::valid::ModuleInfo;
use naga::{AddressSpace, ImageClass, ImageDimension, Module, ScalarKind, TypeInner};
use wgslift::Reflection;
use wgslift::reflection::{
    Binding, BindingKind, IoBinding, Layout, LayoutType, Member, SampleType, SamplerType,
    StorageAccess, TextureDimension,
};

/// The first difference.
pub fn check(reflection: &Reflection, module: &Module, info: &ModuleInfo) -> Result<(), String> {
    let entry = &module.entry_points[0];
    same("entry point", &reflection.entry_point, &entry.name)?;
    if let Some(size) = reflection.workgroup_size {
        same("workgroup size", &size, &entry.workgroup_size)?;
    }
    let used = info.get_entry_point(0);
    let mut globals = BTreeMap::new();
    for (handle, global) in module.global_variables.iter() {
        if let Some(at) = &global.binding {
            globals.insert((at.group, at.binding), (handle, global));
        }
    }
    let places: Vec<(u32, u32)> = reflection
        .bindings
        .iter()
        .map(|b| (b.group, b.binding))
        .collect();
    same("bindings", &places, &globals.keys().copied().collect())?;
    for (binding, (handle, global)) in reflection.bindings.iter().zip(globals.values()) {
        if used[*handle].is_empty() {
            return Err(format!("`{}` is not used", binding.name));
        }
        let sampled = used.sampling_set.iter().any(|key| key.image == *handle);
        let ty = &module.types[global.ty].inner;
        resource(binding, ty, &global.space, sampled, module)
            .map_err(|e| format!("`{}`: {e}", binding.name))?;
    }
    let arguments = entry.function.arguments.iter();
    let arguments = arguments.map(|a| (a.binding.as_ref(), a.ty));
    let result = entry.function.result.iter();
    let result = result.map(|r| (r.binding.as_ref(), r.ty));
    interface("input", &reflection.inputs, arguments, module)?;
    interface("output", &reflection.outputs, result, module)
}

fn same<T: PartialEq + std::fmt::Debug>(what: &str, ours: &T, naga: &T) -> Result<(), String> {
    if ours == naga {
        return Ok(());
    }
    Err(format!("{what}: {ours:?}, but naga has {naga:?}"))
}

fn resource(
    binding: &Binding,
    ty: &TypeInner,
    space: &AddressSpace,
    sampled: bool,
    module: &Module,
) -> Result<(), String> {
    let access = |access: naga::StorageAccess| {
        let [load, store] =
            [naga::StorageAccess::LOAD, naga::StorageAccess::STORE].map(|a| access.contains(a));
        (load, store)
    };
    match (&binding.kind, ty, space) {
        (BindingKind::UniformBuffer { size, members }, _, AddressSpace::Uniform) => {
            same("size", size, &ty.size(module.to_ctx()).next_multiple_of(16))?;
            fits(members, *size)
        }
        (BindingKind::Counter, TypeInner::Atomic(_), AddressSpace::Storage { .. }) => Ok(()),
        (
            BindingKind::StorageBuffer {
                writable,
                stride,
                element,
            },
            TypeInner::Array { stride: found, .. },
            AddressSpace::Storage {
                access: found_access,
            },
        ) => {
            same("stride", stride, found)?;
            same("access", &(true, *writable), &access(*found_access))?;
            layout(element, *stride)
        }
        (BindingKind::Sampler { sampler_type }, TypeInner::Sampler { comparison: found }, _) => {
            same(
                "comparison",
                &(*sampler_type == SamplerType::Comparison),
                found,
            )
        }
        (
            BindingKind::Texture {
                dimension,
                sample_type,
                multisampled,
            },
            TypeInner::Image {
                dim,
                arrayed,
                class,
            },
            _,
        ) => {
            same("dimension", dimension, &dimension_of(*dim, *arrayed))?;
            let (found, multi) = match class {
                ImageClass::Depth { multi } => (SampleType::Depth, multi),
                ImageClass::Sampled { kind, multi } => match kind {
                    ScalarKind::Float if sampled => (SampleType::Float, multi),
                    ScalarKind::Float => (SampleType::UnfilterableFloat, multi),
                    ScalarKind::Sint => (SampleType::Sint, multi),
                    ScalarKind::Uint => (SampleType::Uint, multi),
                    other => return Err(format!("a texture of {other:?}")),
                },
                other => return Err(format!("a texture that is {other:?}")),
            };
            same("sample type", sample_type, &found)?;
            same("multisampled", multisampled, multi)
        }
        (
            BindingKind::StorageTexture {
                dimension,
                format,
                access: ours,
            },
            TypeInner::Image {
                dim,
                arrayed,
                class:
                    ImageClass::Storage {
                        format: found,
                        access: found_access,
                    },
            },
            _,
        ) => {
            same("dimension", dimension, &dimension_of(*dim, *arrayed))?;
            same("format", &format!("{format:?}"), &format!("{found:?}"))?;
            let ours = match ours {
                StorageAccess::Read => (true, false),
                StorageAccess::Write => (false, true),
                StorageAccess::ReadWrite => (true, true),
            };
            same("access", &ours, &access(*found_access))
        }
        (kind, ty, space) => Err(format!("{kind:?}, but naga has {ty:?} in {space:?}")),
    }
}

fn dimension_of(dim: ImageDimension, arrayed: bool) -> TextureDimension {
    match (dim, arrayed) {
        (ImageDimension::D1, _) => TextureDimension::D1,
        (ImageDimension::D2, false) => TextureDimension::D2,
        (ImageDimension::D2, true) => TextureDimension::D2Array,
        (ImageDimension::D3, _) => TextureDimension::D3,
        (ImageDimension::Cube, false) => TextureDimension::Cube,
        (ImageDimension::Cube, true) => TextureDimension::CubeArray,
    }
}

/// The members lie in `size` bytes, one after the other.
fn fits(members: &[Member], size: u32) -> Result<(), String> {
    let mut members: Vec<&Member> = members.iter().collect();
    members.sort_by_key(|m| m.offset);
    let mut end = 0;
    for m in members {
        if m.offset < end || m.offset + m.layout.size > size {
            return Err(format!("`{}` at {} is out of place", m.name, m.offset));
        }
        layout(&m.layout, m.layout.size)?;
        end = m.offset + m.layout.size;
    }
    Ok(())
}

/// What `layout` says about its parts agrees with its size.
fn layout(layout: &Layout, size: u32) -> Result<(), String> {
    let least = match &layout.ty {
        LayoutType::Vector { components, .. } => u32::from(*components) * 4,
        LayoutType::Matrix {
            rows,
            columns,
            stride,
            column_major,
            ..
        } => {
            let (lines, length) = if *column_major {
                (columns, rows)
            } else {
                (rows, columns)
            };
            (u32::from(*lines) - 1) * stride + u32::from(*length) * 4
        }
        LayoutType::Array {
            len,
            stride,
            element,
        } => {
            self::layout(element, *stride)?;
            (len - 1) * stride + element.size
        }
        LayoutType::Struct { members, .. } => return fits(members, layout.size),
        other => return Err(format!("the layout {other:?}")),
    };
    if least > layout.size || layout.size > size {
        return Err(format!("{layout:?} does not fit in {size} bytes"));
    }
    Ok(())
}

/// Compares the locations and the builtins of the entry point.
fn interface<'a>(
    what: &str,
    ours: &[IoBinding],
    values: impl Iterator<Item = (Option<&'a naga::Binding>, naga::Handle<naga::Type>)>,
    module: &'a Module,
) -> Result<(), String> {
    let mut found = Vec::new();
    for (binding, ty) in values {
        match (&module.types[ty].inner, binding) {
            (_, Some(binding)) => found.push((binding, ty)),
            (TypeInner::Struct { members, .. }, None) => {
                let bound = members
                    .iter()
                    .filter_map(|m| Some((m.binding.as_ref()?, m.ty)));
                found.extend(bound);
            }
            _ => return Err(format!("an {what} without a binding")),
        }
    }
    let mut naga: Vec<String> = found.iter().map(|(b, ty)| place(b, *ty, module)).collect();
    let mut reflected: Vec<String> = ours
        .iter()
        .map(|io| match (io.location, &io.builtin) {
            (Some(location), None) => format!("@{location} {}", io.wgsl_type),
            (None, Some(builtin)) => builtin.replace('_', ""),
            other => format!("{other:?}"),
        })
        .collect();
    // The wave functions add them, and no HLSL input declares them.
    naga.retain(|place| !place.starts_with("subgroup"));
    naga.sort();
    reflected.sort();
    same(what, &reflected, &naga)
}

fn place(binding: &naga::Binding, ty: naga::Handle<naga::Type>, module: &Module) -> String {
    match binding {
        naga::Binding::BuiltIn(builtin) => {
            let name = format!("{builtin:?}").to_lowercase();
            name.split(' ').next().unwrap_or_default().to_string()
        }
        naga::Binding::Location { location, .. } => {
            let scalar = |s: &naga::Scalar| match s.kind {
                ScalarKind::Sint => "i32",
                ScalarKind::Uint => "u32",
                _ => "f32",
            };
            match &module.types[ty].inner {
                TypeInner::Scalar(s) => format!("@{location} {}", scalar(s)),
                TypeInner::Vector { size, scalar: s } => {
                    format!("@{location} vec{}<{}>", *size as u8, scalar(s))
                }
                other => format!("@{location} {other:?}"),
            }
        }
    }
}
