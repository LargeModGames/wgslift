//! The only module that uses the API of wgslift. When that API changes, change
//! `translate` here and nothing else.

use std::collections::BTreeMap;

use wgslift::reflection::UniformMember;

use crate::case::{Case, Dialect, Scalar, Stage, Wgsl};
use crate::layout::Leaf;

/// A WGSL module and what the executor needs to know about it.
#[derive(Debug, Clone, Default)]
pub struct Program {
    pub wgsl: String,
    pub entry: String,
    /// Warnings of the translator.
    pub diagnostics: String,
    /// The HLSL name of each texture, sampler and storage buffer, by bind group
    /// and binding.
    pub names: BTreeMap<(u32, u32), String>,
    pub uniforms: Vec<UniformBuffer>,
    /// The semantic of each pixel shader input, by location.
    pub semantics: BTreeMap<u32, String>,
}

#[derive(Debug, Clone)]
pub struct UniformBuffer {
    pub group: u32,
    pub binding: u32,
    pub size: u32,
    pub leaves: Vec<Leaf>,
}

/// Translates the HLSL of a case. The error is the text of the diagnostics.
pub fn translate(case: &Case) -> Result<Program, String> {
    let stage = match case.stage {
        Stage::Pixel { .. } => wgslift::Stage::Fragment,
        Stage::Compute { .. } => {
            return Err("wgslift has no compute stage yet".to_string());
        }
    };
    let options = wgslift::Options {
        stage,
        entry_point: case.entry.clone(),
        dialect: match case.dialect {
            Dialect::D3d9 => wgslift::Dialect::d3d9_legacy(),
            Dialect::Modern if case.hlsl_version != "2021" => wgslift::Dialect::d3d11(),
            Dialect::Modern => wgslift::Dialect::modern(),
        },
        defines: case.defines.clone(),
        loop_limit: Some(case.loop_limit),
        ..Default::default()
    };
    let output = wgslift::translate(&case.name, &case.hlsl, options).map_err(|failed| {
        let text: Vec<String> = failed
            .diagnostics
            .iter()
            .map(|d| d.render(&failed.files).to_string())
            .collect();
        text.join("\n")
    })?;
    let reflection = &output.reflection;
    let group = reflection.group;
    let mut names = BTreeMap::new();
    for t in &reflection.textures {
        names.insert((group, t.texture_binding), t.name.clone());
        names.insert((group, t.sampler_binding), t.name.clone());
    }
    let mut uniforms = Vec::new();
    if let Some(buffer) = &reflection.uniform_buffer {
        let mut leaves = Vec::new();
        for member in &buffer.members {
            let transposed = is_column_major(&case.hlsl, &member.name);
            flatten(member, &member.name, 0, transposed, &mut leaves)?;
        }
        uniforms.push(UniformBuffer {
            group,
            binding: buffer.binding,
            size: buffer.size,
            leaves,
        });
    }
    let diagnostics: Vec<String> = output
        .diagnostics
        .iter()
        .map(|d| d.render(&output.files).to_string())
        .collect();
    Ok(Program {
        entry: reflection.entry_point.clone(),
        diagnostics: diagnostics.join("\n"),
        names,
        uniforms,
        semantics: reflection
            .inputs
            .iter()
            .filter_map(|i| Some((i.location?, i.semantic.clone())))
            .collect(),
        wgsl: output.wgsl,
    })
}

/// True when the source declares `name` with `column_major`. wgslift stores such a
/// matrix transposed, and its reflection does not say so.
fn is_column_major(hlsl: &str, name: &str) -> bool {
    hlsl.split([';', '{', '}']).any(|declaration| {
        let mut words = declaration
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .skip_while(|word| *word != "column_major");
        words.next().is_some() && words.any(|word| word == name)
    })
}

/// Adds the leaves of one reflected uniform.
fn flatten(
    member: &UniformMember,
    path: &str,
    base: u32,
    transposed: bool,
    leaves: &mut Vec<Leaf>,
) -> Result<(), String> {
    let offset = base + member.offset;
    if let Some(stride) = member.stride {
        let element = member.members.first().ok_or("an array without element")?;
        let count = member.size / stride.max(1);
        if element.members.is_empty() {
            let mut leaf = plain(&element.wgsl_type, path, offset, transposed)?;
            leaf.count = count;
            leaf.array_stride = stride;
            leaves.push(leaf);
        } else {
            for i in 0..count {
                let path = format!("{path}[{i}]");
                flatten(element, &path, offset + i * stride, transposed, leaves)?;
            }
        }
    } else if member.members.is_empty() {
        leaves.push(plain(&member.wgsl_type, path, offset, transposed)?);
    } else {
        for field in &member.members {
            let path = format!("{path}.{}", field.name);
            flatten(field, &path, offset, transposed, leaves)?;
        }
    }
    Ok(())
}

/// The leaf for `f32`, `vec3<i32>`, `mat4x3<f32>` and so on.
fn plain(ty: &str, path: &str, offset: u32, transposed: bool) -> Result<Leaf, String> {
    let unknown = || format!("uniform `{path}` has the unknown type `{ty}`");
    let (shape, scalar) = match ty.split_once('<') {
        Some((shape, scalar)) => (shape, scalar.trim_end_matches('>')),
        None => ("", ty),
    };
    let scalar = match scalar {
        "f32" => Scalar::F32,
        "i32" => Scalar::I32,
        "u32" => Scalar::U32,
        _ => return Err(unknown()),
    };
    let digits: Vec<u32> = shape.chars().filter_map(|c| c.to_digit(10)).collect();
    // A WGSL matrix column holds an HLSL row, or a column when it is transposed.
    let (vectors, lanes) = match digits.as_slice() {
        [] => (1, 1),
        [n] => (1, *n),
        [vectors, lanes] => (*vectors, *lanes),
        _ => return Err(unknown()),
    };
    let (rows, columns) = if transposed {
        (lanes, vectors)
    } else {
        (vectors, lanes)
    };
    Ok(Leaf {
        path: path.to_string(),
        offset,
        scalar,
        rows,
        columns,
        count: 1,
        array_stride: 0,
        vector_stride: if lanes == 2 { 8 } else { 16 },
        column_major: transposed,
        used: true,
    })
}

/// The program for hand-written WGSL. Its variables have the names from the HLSL,
/// and the uniforms are the members of one struct or plain variables. `loc` 0 to 7
/// are `TEXCOORD0` to `TEXCOORD7`, 8 and up `COLOR0` and up.
pub fn hand_written(source: &Wgsl) -> Result<Program, String> {
    let module =
        naga::front::wgsl::parse_str(&source.text).map_err(|e| e.emit_to_string(&source.text))?;
    let mut program = Program {
        wgsl: source.text.clone(),
        entry: source.entry.clone(),
        semantics: (0..8)
            .map(|i| (i, format!("TEXCOORD{i}")))
            .chain((0..8).map(|i| (8 + i, format!("COLOR{i}"))))
            .collect(),
        ..Program::default()
    };
    for (_, global) in module.global_variables.iter() {
        let Some(at) = &global.binding else { continue };
        let name = global.name.clone().unwrap_or_default();
        if global.space != naga::AddressSpace::Uniform {
            program.names.insert((at.group, at.binding), name);
            continue;
        }
        let mut leaves = Vec::new();
        match &module.types[global.ty].inner {
            naga::TypeInner::Struct { members, .. } => {
                for m in members {
                    let name = m.name.clone().unwrap_or_default();
                    naga_leaf(&module, m.ty, &name, m.offset, &mut leaves)?;
                }
            }
            _ => naga_leaf(&module, global.ty, &name, 0, &mut leaves)?,
        }
        program.uniforms.push(UniformBuffer {
            group: at.group,
            binding: at.binding,
            size: module.types[global.ty]
                .inner
                .size(module.to_ctx())
                .next_multiple_of(16),
            leaves,
        });
    }
    Ok(program)
}

fn naga_leaf(
    module: &naga::Module,
    ty: naga::Handle<naga::Type>,
    path: &str,
    offset: u32,
    leaves: &mut Vec<Leaf>,
) -> Result<(), String> {
    use naga::TypeInner as T;
    let text = |s: naga::Scalar| match s.kind {
        naga::ScalarKind::Sint => "i32",
        naga::ScalarKind::Uint => "u32",
        _ => "f32",
    };
    match &module.types[ty].inner {
        T::Scalar(s) => leaves.push(plain(text(*s), path, offset, false)?),
        T::Vector { size, scalar } => {
            let ty = format!("vec{}<{}>", *size as u32, text(*scalar));
            leaves.push(plain(&ty, path, offset, false)?);
        }
        T::Matrix { columns, rows, .. } => {
            let ty = format!("mat{}x{}<f32>", *columns as u32, *rows as u32);
            leaves.push(plain(&ty, path, offset, false)?);
        }
        T::Array { base, size, stride } => {
            let naga::ArraySize::Constant(count) = size else {
                return Err(format!("uniform `{path}` has no constant size"));
            };
            if matches!(
                module.types[*base].inner,
                T::Struct { .. } | T::Array { .. }
            ) {
                for i in 0..count.get() {
                    let path = format!("{path}[{i}]");
                    naga_leaf(module, *base, &path, offset + i * stride, leaves)?;
                }
            } else {
                naga_leaf(module, *base, path, offset, leaves)?;
                if let Some(leaf) = leaves.last_mut() {
                    leaf.count = count.get();
                    leaf.array_stride = *stride;
                }
            }
        }
        T::Struct { members, .. } => {
            for m in members {
                let path = format!("{path}.{}", m.name.as_deref().unwrap_or_default());
                naga_leaf(module, m.ty, &path, offset + m.offset, leaves)?;
            }
        }
        _ => return Err(format!("uniform `{path}` has an unknown type")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reflection_becomes_leaves() {
        let case = Case::pixel(
            "t",
            "struct S { float3 d; float w; }; S s[2]; column_major float2x3 m; float a[3];
             float2x2 r;
             float4 main(float2 uv : TEXCOORD3) : SV_Target {
                 return float4(mul(m, s[1].d), a[1], s[0].w) + mul(transpose(r), uv).xyxy;
             }",
            Dialect::Modern,
            4,
            4,
        );
        let program = translate(&case).expect("the shader translates");
        assert_eq!(
            program.semantics.get(&3).map(String::as_str),
            Some("TEXCOORD3")
        );
        let leaves = &program.uniforms[0].leaves;
        let find = |path: &str| {
            leaves
                .iter()
                .find(|l| l.path == path)
                .unwrap_or_else(|| panic!("no {path} in {leaves:?}"))
        };
        assert_eq!(find("s[1].d").offset - find("s[0].d").offset, 16);
        assert_eq!(find("s[0].w").offset - find("s[0].d").offset, 12);
        let m = find("m");
        assert_eq!((m.rows, m.columns, m.column_major), (2, 3, true));
        assert!(!find("r").column_major);
        assert_eq!((find("a").count, find("a").array_stride), (3, 16));
    }

    #[test]
    fn hand_written_uniforms_and_names() {
        let program = hand_written(&Wgsl {
            text: "struct U { a: f32, b: vec3<i32>, c: array<vec4<f32>, 3> }
                   @group(0) @binding(0) var<uniform> u: U;
                   @group(1) @binding(2) var<storage, read_write> dst: array<u32>;
                   @compute @workgroup_size(1) fn cs() { dst[0] = u32(u.b.x); }"
                .to_string(),
            entry: "cs".to_string(),
        })
        .expect("valid WGSL");
        assert_eq!(program.names.get(&(1, 2)).map(String::as_str), Some("dst"));
        let offsets: Vec<u32> = program.uniforms[0]
            .leaves
            .iter()
            .map(|l| l.offset)
            .collect();
        assert_eq!(offsets, [0, 16, 32]);
        assert_eq!(program.uniforms[0].size, 80);
    }
}
