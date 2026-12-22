//! The module that an engine copies. The tests without a device need no GPU.

use std::fs;
use std::path::Path;

use demos::bridge::{
    Element, Interface, Needs, Uniforms, check_varyings, varying_locations, vertex_attributes,
};
use demos::gpu::{BACKENDS, Gpu};
use demos::pass::{Pass, Recipe};
use demos::shaders::Sources;
use wgpu::{BindingResource, BufferUsages, ShaderStages, TextureUsages, VertexFormat};
use wgslift::reflection::TextureFormat;
use wgslift::{Bindings, Dialect, Options, Output, RegisterShifts, Stage, Target, translate};

fn shader(source: &str, stage: Stage, entry: &str, set: impl FnOnce(&mut Options<'_>)) -> Output {
    let mut options = Options {
        stage,
        entry_point: entry.to_string(),
        dialect: Dialect::d3d11(),
        target: Target::Naga,
        ..Options::default()
    };
    set(&mut options);
    translate("test.hlsl", source, options).unwrap_or_else(|e| panic!("{e}"))
}

/// A device for each back end that has an adapter with the features.
fn gpus(needs: &Needs) -> impl Iterator<Item = Gpu> {
    BACKENDS.iter().filter_map(|&backend| {
        let gpu = Gpu::new(backend, needs);
        gpu.and_then(|gpu| gpu.ok_or(format!("{backend:?} has no adapter")))
            .inspect_err(|error| eprintln!("skipped: {error}"))
            .ok()
    })
}

#[test]
fn uniforms_are_written_by_name_at_their_offsets() {
    let source = "struct S { float a; float3 b[2]; };
        cbuffer C { float2 first : packoffset(c1.z); bool on : packoffset(c0.y); int n : packoffset(c0) = 7; }
        cbuffer D { float2x3 columns; row_major float2x3 rows; S s[2]; }
        float4 main() : SV_Target { return first.x * on * n + columns[0].x + rows[0].x + s[1].b[1].x; }";
    let reflection = shader(source, Stage::Fragment, "main", |_| ()).reflection;
    let word =
        |u: &Uniforms, at: usize| f32::from_le_bytes(u.bytes[at..at + 4].try_into().unwrap());

    let mut c = Uniforms::new([&reflection], "C");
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

    let mut d = Uniforms::new([&reflection], "D");
    let matrix = [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0];
    d.set("columns", &matrix).unwrap();
    d.set("rows", &matrix).unwrap();
    d.set("s[1].b[1]", &[7.0f32, 8.0, 9.0]).unwrap();
    assert!(d.set("s[2].a", &[1.0f32]).is_err());
    // The columns start at 0, 16 and 32, the rows at 48 and 64, and `s` at 80.
    assert_eq!([word(&d, 4), word(&d, 16), word(&d, 36)], [4.0, 2.0, 6.0]);
    assert_eq!([word(&d, 52), word(&d, 64)], [2.0, 4.0]);
    assert_eq!(word(&d, 80 + 48 + 32), 7.0);

    let mut unused = Uniforms::new([&reflection], "E");
    assert_eq!(unused.set("any", &[1.0f32]), Ok(()));
    assert!(unused.bytes.is_empty());
}

#[test]
fn a_pixel_shader_that_reads_some_varyings_gets_the_locations_of_the_vertex_shader() {
    let source = "struct V { float4 p : SV_Position; float3 n : NORMAL; float2 uv : UV; float4 t : TANGENT; };
        V vs(float3 p : POSITION, float2 uv : TEXCOORD) { V v = (V)0; v.p = float4(p, 1); v.uv = uv; return v; }
        float4 ps(float4 t : TANGENT, float2 uv : UV) : SV_Target { return t + uv.x; }";
    let vertex = shader(source, Stage::Vertex, "vs", |_| ()).reflection;
    let alone = shader(source, Stage::Fragment, "ps", |_| ()).reflection;
    assert!(
        check_varyings(&vertex, &alone)
            .unwrap_err()
            .contains("TANGENT")
    );
    let link = |options: &mut Options<'_>| options.locations = varying_locations(&vertex);
    let linked = shader(source, Stage::Fragment, "ps", link).reflection;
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
    let output = shader(source, Stage::Compute, "main", |_| ());
    let mut needs = Needs::default();
    needs.add(&output.reflection).unwrap();
    assert_eq!(needs.features, wgpu::Features::SUBGROUP);
    assert_eq!(needs.limits.max_compute_invocations_per_workgroup, 1024);
    assert_eq!(needs.limits.max_compute_workgroup_size_x, 1024);
    for gpu in gpus(&needs) {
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
        let [a, b] = ["pa", "pb"].map(|e| shader(source, Stage::Fragment, e, |_| ()).reflection);
        let stages = [(ShaderStages::VERTEX, &a), (ShaderStages::FRAGMENT, &b)];
        let error = Interface::new(&gpu.device, &stages).unwrap_err();
        assert_eq!(error, "`A` and `B` share @group(0) @binding(0)");
    }
}

#[test]
fn the_needs_have_every_feature_and_limit_of_a_reflection() {
    let source =
        "float4 a; float4 main(out float c : SV_ClipDistance) : SV_Position { c = a.x; return a; }";
    let output = shader(source, Stage::Vertex, "main", |options| {
        options.group = 4;
        options.bindings = Bindings::Registers(RegisterShifts {
            b: 1000,
            ..Default::default()
        });
    });
    let mut needs = Needs::default();
    needs.add(&output.reflection).unwrap();
    assert_eq!(needs.features, wgpu::Features::CLIP_DISTANCES);
    assert_eq!(needs.limits.max_bind_groups, 5);
    assert_eq!(needs.limits.max_bindings_per_bind_group, 1001);
}

#[test]
fn a_device_can_read_and_write_the_16_bit_formats() {
    let source =
        "RWTexture2D<float4> t; [numthreads(1, 1, 1)] void main() { t[uint2(0, 0)] += 1; }";
    for format in [
        "r16unorm",
        "r16snorm",
        "rg16unorm",
        "rg16snorm",
        "rgba16unorm",
        "rgba16snorm",
    ] {
        let output = shader(source, Stage::Compute, "main", |options| {
            let format = TextureFormat::from_name(format).unwrap();
            options.texture_formats = vec![("t".to_string(), format)];
        });
        let mut needs = Needs::default();
        needs.add(&output.reflection).unwrap();
        for gpu in gpus(&needs) {
            let stages = [(ShaderStages::COMPUTE, &output.reflection)];
            let interface = gpu.checked(|| Interface::new(&gpu.device, &stages));
            interface
                .unwrap_or_else(|e| panic!("{format}: {e}"))
                .unwrap();
        }
    }
}

#[test]
fn a_buffer_that_differs_between_the_stages_is_bound_by_group() {
    let vertex = "float4x4 g_wvp; float4 g_offset;
        float4 main(float4 p : POSITION) : SV_Position { return mul(p, g_wvp) + g_offset; }";
    let vertex = shader(vertex, Stage::Vertex, "main", |_| ()).reflection;
    let pixel = "float4 g_color; float4 main() : SV_Target { return g_color; }";
    let pixel = shader(pixel, Stage::Fragment, "main", |options| options.group = 1).reflection;
    let stages = [
        (ShaderStages::VERTEX, &vertex),
        (ShaderStages::FRAGMENT, &pixel),
    ];
    for gpu in gpus(&Needs::default()) {
        let interface = Interface::new(&gpu.device, &stages).unwrap();
        let [wvp, color] = [80, 16].map(|n| gpu.buffer(&vec![0; n], BufferUsages::UNIFORM));
        let [wvp, color] = [&wvp, &color].map(|b| b.as_entire_binding());
        let same = [("$Globals", wvp.clone()), ("$Globals", color.clone())];
        let error = interface.bind(&gpu.device, &same).unwrap_err();
        assert_eq!(error, "no resource for `$Globals@0`");
        let own = [("$Globals@1", color), ("$Globals@0", wvp)];
        let groups = gpu.checked(|| interface.bind(&gpu.device, &own)).unwrap();
        assert_eq!(groups.unwrap().len(), 2);
    }
}

#[test]
fn stages_that_bind_by_register_share_a_group() {
    let source = "cbuffer A : register(b1) { float4 a; } StructuredBuffer<float4> b : register(t0);
        float4 vs(uint i : SV_VertexID) : SV_Position { return a + b[i]; }
        float4 ps() : SV_Target { return a; }";
    let registers = |options: &mut Options<'_>| {
        options.bindings = Bindings::Registers(RegisterShifts::default());
    };
    let vertex = shader(source, Stage::Vertex, "vs", registers).reflection;
    let pixel = shader(source, Stage::Fragment, "ps", registers).reflection;
    let stages = [
        (ShaderStages::VERTEX, &vertex),
        (ShaderStages::FRAGMENT, &pixel),
    ];
    for gpu in gpus(&Needs::default()) {
        let interface = Interface::new(&gpu.device, &stages).unwrap();
        let [a, b] =
            [BufferUsages::UNIFORM, BufferUsages::STORAGE].map(|u| gpu.buffer(&[0; 16], u));
        let resources = [("A", a.as_entire_binding()), ("b", b.as_entire_binding())];
        let groups = gpu
            .checked(|| interface.bind(&gpu.device, &resources))
            .unwrap();
        assert_eq!(groups.unwrap().len(), 1);
    }
}

#[test]
fn direct3d_9_samplers_and_arrays_are_bound() {
    let source = "sampler2D s; float4 main(float2 uv : TEXCOORD0) : COLOR { return tex2D(s, uv); }";
    let old = shader(source, Stage::Fragment, "main", |options| {
        options.dialect = Dialect::d3d9_legacy();
    });
    let source = "Texture2D t[2]; float4 main(float4 p : SV_Position) : SV_Target { return t[0][p.xy] + t[1][p.xy]; }";
    let array = shader(source, Stage::Fragment, "main", |_| ());
    for gpu in gpus(&Needs::default()) {
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let texture = gpu.texture([1, 1], format, TextureUsages::TEXTURE_BINDING);
        let view = texture.create_view(&Default::default());
        let sampler = gpu.device.create_sampler(&Default::default());
        let (view, sampler) = (
            BindingResource::TextureView(&view),
            BindingResource::Sampler(&sampler),
        );
        let bind = |output: &Output, resources: &[_]| {
            let stages = [(ShaderStages::FRAGMENT, &output.reflection)];
            let interface = Interface::new(&gpu.device, &stages)?;
            gpu.checked(|| interface.bind(&gpu.device, resources))?
        };
        bind(&old, &[("s", view.clone()), ("s", sampler)]).unwrap();
        bind(&array, &[("t[0]", view.clone()), ("t[1]", view.clone())]).unwrap();
        let error = bind(&array, &[("t[0]", view)]).unwrap_err();
        assert_eq!(error, "no resource for `t[1]`");
    }
}

#[test]
fn a_pixel_shader_can_read_the_first_components_of_a_varying() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let source = "float4 vs(uint i : SV_VertexID, out TYPE t : TANGENT) : SV_Position { t = i; return t.xyxy; }
        float4 ps(float4 p : SV_Position, float2 t : TANGENT) : SV_Target { return t.xyxy; }";
    let recipe = |file| Recipe {
        file,
        defines: &[],
        vertex: "vs",
        pixel: Some("ps"),
        formats: vec![wgpu::TextureFormat::Rgba8Unorm],
        depth: None,
    };
    fs::write(root.join("four.hlsl"), source.replace("TYPE", "float4")).unwrap();
    fs::write(
        root.join("int.hlsl"),
        source.replace("TYPE", "nointerpolation int2"),
    )
    .unwrap();
    for gpu in gpus(&Needs::default()) {
        let pass = |file| Pass::new(&gpu, &mut Sources::new(root), &recipe(file)).map(|_| ());
        assert_eq!(pass("four.hlsl"), Ok(()));
        assert!(pass("int.hlsl").unwrap_err().contains("TANGENT"));
    }
}
