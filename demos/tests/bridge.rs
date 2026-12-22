//! The module that an engine copies: it needs no GPU, except for the last test.

use demos::bridge::{
    Element, Interface, Needs, Uniforms, check_varyings, varying_locations, vertex_attributes,
};
use demos::gpu::{BACKENDS, Gpu};
use wgpu::{ShaderStages, VertexFormat};
use wgslift::{Dialect, Options, Output, Stage, Target, translate};

fn shader(source: &str, stage: Stage, entry: &str, locations: Vec<(String, u32)>) -> Output {
    let options = Options {
        stage,
        entry_point: entry.to_string(),
        dialect: Dialect::d3d11(),
        target: Target::Naga,
        locations,
        ..Options::default()
    };
    translate("test.hlsl", source, options).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn uniforms_are_written_by_name_at_their_offsets() {
    let source = "struct S { float a; float3 b[2]; };
        cbuffer C { float2 first : packoffset(c1.z); bool on : packoffset(c0.y); int n : packoffset(c0) = 7; }
        cbuffer D { float2x3 columns; row_major float2x3 rows; S s[2]; }
        float4 main() : SV_Target { return first.x * on * n + columns[0].x + rows[0].x + s[1].b[1].x; }";
    let reflection = shader(source, Stage::Fragment, "main", Vec::new()).reflection;
    let word =
        |u: &Uniforms, at: usize| f32::from_le_bytes(u.bytes[at..at + 4].try_into().unwrap());

    let mut c = Uniforms::new(&reflection, "C").unwrap();
    c.set("first", &[1.5f32, 2.5]).unwrap();
    c.set("on", &[true]).unwrap();
    assert_eq!([word(&c, 24), word(&c, 28)], [1.5, 2.5]);
    assert_eq!(c.bytes[..8], [7, 0, 0, 0, 1, 0, 0, 0]);
    for (error, expected) in [
        (c.set("first", &[1.0f32]), "has 2 components"),
        (
            c.set("n", &[1.0f32]),
            "of type Some(Int), not 1 of type Float",
        ),
        (
            c.set("second", &[1.0f32]),
            "the shader has no `second` in `C`",
        ),
    ] {
        let error = error.unwrap_err();
        assert!(error.contains(expected), "{error}");
    }

    let mut d = Uniforms::new(&reflection, "D").unwrap();
    let matrix = [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0];
    d.set("columns", &matrix).unwrap();
    d.set("rows", &matrix).unwrap();
    d.set("s[1].b[1]", &[7.0f32, 8.0, 9.0]).unwrap();
    assert!(d.set("s[2].a", &[1.0f32]).is_err());
    // The columns start at 0, 16 and 32, the rows at 48 and 64, and `s` at 80.
    assert_eq!([word(&d, 4), word(&d, 16), word(&d, 36)], [4.0, 2.0, 6.0]);
    assert_eq!([word(&d, 52), word(&d, 64)], [2.0, 4.0]);
    assert_eq!(word(&d, 80 + 48 + 32), 7.0);
}

#[test]
fn a_pixel_shader_that_reads_some_varyings_gets_the_locations_of_the_vertex_shader() {
    let source = "struct V { float4 p : SV_Position; float3 n : NORMAL; float2 uv : UV; float4 t : TANGENT; };
        V vs(float3 p : POSITION, float2 uv : TEXCOORD) { V v = (V)0; v.p = float4(p, 1); v.uv = uv; return v; }
        float4 ps(float4 t : TANGENT, float2 uv : UV) : SV_Target { return t + uv.x; }";
    let vertex = shader(source, Stage::Vertex, "vs", Vec::new()).reflection;
    let alone = shader(source, Stage::Fragment, "ps", Vec::new()).reflection;
    assert!(
        check_varyings(&vertex, &alone)
            .unwrap_err()
            .contains("TANGENT")
    );
    let linked = shader(source, Stage::Fragment, "ps", varying_locations(&vertex)).reflection;
    assert_eq!(check_varyings(&vertex, &linked), Ok(()));

    let element = |semantic, offset| Element::new(semantic, VertexFormat::Float32x3, offset);
    let buffers: &[&[Element]] = &[
        &[element("POSITION0", 0), element("NORMAL", 12)],
        &[element("TEXCOORD0", 0)],
    ];
    let attributes = vertex_attributes(&vertex, buffers).unwrap();
    let places: Vec<Vec<_>> = attributes
        .iter()
        .map(|a| a.iter().map(|a| (a.shader_location, a.offset)).collect())
        .collect();
    let location = |i: usize| vertex.inputs[i].location.unwrap();
    assert_eq!(places, [[(location(0), 0)], [(location(1), 0)]]);
    let error = vertex_attributes(&vertex, &buffers[..1]).unwrap_err();
    assert_eq!(error, "no vertex data for `TEXCOORD`");
}

#[test]
fn a_device_gets_the_features_and_limits_of_the_shader() {
    let source = "RWStructuredBuffer<uint> o; [numthreads(1024, 1, 1)]
        void main(uint i : SV_GroupIndex) { o[i] = WaveActiveSum(i); }";
    let output = shader(source, Stage::Compute, "main", Vec::new());
    let mut needs = Needs::default();
    needs.add(&output.reflection).unwrap();
    assert_eq!(needs.features, wgpu::Features::SUBGROUP);
    assert_eq!(needs.limits.max_compute_invocations_per_workgroup, 1024);
    assert_eq!(needs.limits.max_compute_workgroup_size_x, 1024);
    for &backend in BACKENDS {
        let gpu = match Gpu::new(backend, &needs) {
            Ok(Some(gpu)) => gpu,
            Ok(None) => {
                eprintln!("skipped: {backend:?} has no adapter");
                continue;
            }
            Err(error) => {
                eprintln!("skipped: {error}");
                continue;
            }
        };
        let stage = (ShaderStages::COMPUTE, &output.reflection);
        let interface = Interface::new(&gpu.device, &[stage]).unwrap();
        let module = gpu.shader(&output.wgsl).unwrap();
        let descriptor = wgpu::ComputePipelineDescriptor {
            label: None,
            layout: Some(&interface.layout),
            module: &module,
            entry_point: Some(&output.reflection.entry_point),
            compilation_options: Default::default(),
            cache: None,
        };
        gpu.checked(|| gpu.device.create_compute_pipeline(&descriptor))
            .unwrap();
        assert!(
            interface
                .bind(&gpu.device, &[])
                .unwrap_err()
                .contains("no resource for `o`")
        );

        // Two shaders that count their bindings from 0 in the same group.
        let source = "cbuffer A { float a; } cbuffer B { float b; }
            float4 pa() : SV_Target { return a; } float4 pb() : SV_Target { return b; }";
        let [a, b] =
            ["pa", "pb"].map(|e| shader(source, Stage::Fragment, e, Vec::new()).reflection);
        let stages = [(ShaderStages::VERTEX, &a), (ShaderStages::FRAGMENT, &b)];
        let error = Interface::new(&gpu.device, &stages).unwrap_err();
        assert_eq!(error, "`A` and `B` share @group(0) @binding(0)");
    }
}
