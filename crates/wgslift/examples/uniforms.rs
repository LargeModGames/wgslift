//! Fills a constant buffer by the names of its members, for a host that does not know the
//! shader when it is built.

use std::collections::HashMap;

use wgslift::Reflection;
use wgslift::reflection::{BindingKind, Layout, LayoutType, ScalarType};

const HLSL: &str = "
cbuffer Material : register(b0) {
    float roughness;
    float3 color;          // Fits behind `roughness`, in the same 16 bytes.
    float2x2 rotation;     // Two columns with 16 bytes from one to the next.
    float weights[3];      // Each element starts a new 16 bytes.
};

float4 main(float2 uv : TEXCOORD0) : SV_Target {
    float2 p = mul(rotation, uv);
    return float4(color * roughness * (weights[0] + weights[1] * p.x + weights[2] * p.y), 1);
}
";

/// The offset of each float in a value, in the order of the HLSL: a matrix row by row.
fn floats(layout: &Layout, start: u32, offsets: &mut Vec<u32>) {
    match &layout.ty {
        LayoutType::Vector {
            scalar: ScalarType::Float,
            components,
        } => {
            offsets.extend((0..u32::from(*components)).map(|i| start + 4 * i));
        }
        LayoutType::Matrix {
            scalar: ScalarType::Float,
            rows,
            columns,
            stride,
            column_major,
        } => {
            for row in 0..u32::from(*rows) {
                for column in 0..u32::from(*columns) {
                    offsets.push(match column_major {
                        true => start + column * stride + 4 * row,
                        false => start + row * stride + 4 * column,
                    });
                }
            }
        }
        LayoutType::Array {
            len,
            stride,
            element,
        } => {
            for i in 0..*len {
                floats(element, start + i * stride, offsets);
            }
        }
        LayoutType::Struct { members, .. } => {
            for member in members {
                floats(&member.layout, start + member.offset, offsets);
            }
        }
        other => panic!("this host sets only floats, not {other:?}"),
    }
}

/// The bytes of the constant buffer `name`. A value that is missing stays 0.
fn fill(reflection: &Reflection, name: &str, values: &HashMap<&str, Vec<f32>>) -> Vec<u8> {
    let binding = reflection.bindings.iter().find(|b| b.name == name);
    let Some(BindingKind::UniformBuffer { size, members }) = binding.map(|b| &b.kind) else {
        panic!("the shader does not use a constant buffer `{name}`");
    };
    let mut bytes = vec![0; *size as usize];
    for member in members {
        let Some(values) = values.get(member.name.as_str()) else {
            continue;
        };
        let mut offsets = Vec::new();
        floats(&member.layout, member.offset, &mut offsets);
        for (offset, value) in offsets.into_iter().zip(values) {
            let at = offset as usize;
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

fn main() {
    let output = wgslift::translate("material.hlsl", HLSL, Default::default()).unwrap();
    let values = HashMap::from([
        ("roughness", vec![0.5]),
        ("color", vec![1.0, 0.8, 0.6]),
        ("rotation", vec![0.0, -1.0, 1.0, 0.0]),
        ("weights", vec![0.2, 0.3, 0.4]),
    ]);
    let bytes = fill(&output.reflection, "Material", &values);
    for (i, row) in bytes.chunks(16).enumerate() {
        let floats = row
            .chunks(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()));
        println!("{:3}: {:?}", i * 16, floats.collect::<Vec<_>>());
    }
}

#[test]
fn each_value_lies_at_its_direct3d_offset() {
    let output = wgslift::translate("material.hlsl", HLSL, Default::default()).unwrap();
    let values = HashMap::from([
        ("color", vec![1.0, 2.0, 3.0]),
        ("rotation", vec![4.0, 5.0, 6.0, 7.0]),
        ("weights", vec![8.0, 9.0, 10.0]),
    ]);
    let bytes = fill(&output.reflection, "Material", &values);
    let at = |offset: usize| f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
    let found = [4, 8, 12, 16, 20, 32, 36, 48, 64, 80].map(at);
    assert_eq!(found, [1.0, 2.0, 3.0, 4.0, 6.0, 5.0, 7.0, 8.0, 9.0, 10.0]);
    main();
}
