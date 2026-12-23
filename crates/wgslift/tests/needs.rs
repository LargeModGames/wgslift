//! Wave functions, and the features and limits that a module needs.

use naga::valid::{Capabilities, ShaderStages, SubgroupOperationSet, ValidationFlags, Validator};
use wgslift::reflection::{Feature, TextureFormat};
use wgslift::{Dialect, Options, Output, Stage, Target, translate};

fn run(source: &str, stage: Stage, target: Target) -> Output {
    let options = Options {
        stage,
        target,
        dialect: Dialect::modern(),
        texture_formats: vec![("small".to_string(), TextureFormat::Rg8Unorm)],
        ..Options::default()
    };
    translate("test.hlsl", source, options).unwrap_or_else(|f| panic!("{f}{source}"))
}

/// The translation of a compute shader with this body for naga, after validation.
fn compute(globals: &str, body: &str) -> Output {
    let source = format!(
        "{globals}
        [numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID, uint i : SV_GroupIndex)
        {{ {body} }}"
    );
    let output = run(&source, Stage::Compute, Target::Naga);
    let wgsl = &output.wgsl;
    let module = naga::front::wgsl::parse_str(wgsl)
        .unwrap_or_else(|e| panic!("{}\n{wgsl}", e.emit_to_string(wgsl)));
    let features = Capabilities::default() | Capabilities::SUBGROUP;
    Validator::new(ValidationFlags::all(), features)
        .subgroup_stages(ShaderStages::COMPUTE)
        .subgroup_operations(SubgroupOperationSet::all())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}\n{wgsl}", e.emit_to_string(wgsl)));
    output
}

#[test]
fn a_wave_function_becomes_a_subgroup_function() {
    for (value, wgsl) in [
        ("WaveActiveSum(i)", "subgroupAdd(i)"),
        ("WavePrefixProduct(i)", "subgroupExclusiveMul(i)"),
        ("WaveActiveBallot(i > 2).x", "subgroupBallot(i > 2u)"),
        ("WaveActiveCountBits(i > 2)", "subgroupAdd(u32(i > 2u))"),
        ("WaveReadLaneAt(i, id.y)", "subgroupShuffle(i, id.y)"),
        ("WaveIsFirstLane()", "subgroupExclusiveAdd(1u)"),
        ("WaveActiveAllEqual(id).y", "subgroupAll(v_1.y)"),
        ("WaveActiveMax((float2x2)i)[1].x", "subgroupMax(v_1[1i])"),
        ("QuadReadLaneAt(i, 2)", "quadBroadcast(i, 2u)"),
        ("QuadReadLaneAt(i, id.x)", "quadBroadcast(i, 3u)"),
        ("QuadAny(i > 2)", "quadSwapDiagonal(v)"),
    ] {
        let output = compute("RWStructuredBuffer<uint> o;", &format!("o[i] = {value};"));
        assert!(output.wgsl.contains(wgsl), "{value}\n{}", output.wgsl);
        assert_eq!(output.reflection.features, [Feature::Subgroups]);
    }
}

#[test]
fn a_wave_call_can_be_the_value_of_a_constant() {
    let globals = "RWStructuredBuffer<float> o; static const float N = WaveActiveSum(2u);
        static const float Q = QuadReadAcrossX(3.0);";
    let output = compute(globals, "o[i] = N * Q;");
    assert!(!output.wgsl.contains("const"), "{}", output.wgsl);
}

#[test]
fn a_wave_call_keeps_its_place() {
    // The sum has the threads of the branch, and it reads `x` before the write.
    let output = compute(
        "RWStructuredBuffer<uint> o;",
        "uint x = i; if (i > 3) { uint sum = WaveActiveSum(x); x = 1; o[i] = sum + x; }",
    );
    let at = |text: &str| output.wgsl.find(text).unwrap_or_else(|| panic!("{text}"));
    assert!(at("if i > 3u") < at("subgroupAdd(x)"));
    assert!(at("subgroupAdd(x)") < at("x = 1u"));
}

#[test]
fn a_lane_count_stays_uniform() {
    // A `var<private>` is never uniform, and a barrier needs uniform control flow.
    let source = "RWStructuredBuffer<uint> o; static uint first = WaveGetLaneCount();
        uint next(uint j) { return j * WaveGetLaneCount(); }
        void pass(uint i, uint j) { o[i] += next(j) + first; DeviceMemoryBarrierWithGroupSync(); }
        [numthreads(64, 1, 1)] void main(uint i : SV_GroupIndex)
        { for (uint j = 1; j < 64; j = next(j)) { pass(i, j); } }";
    for target in [Target::Naga, Target::WebGpu] {
        let wgsl = run(source, Stage::Compute, target).wgsl;
        for text in [
            "fn next(j: u32, lane_count: u32) -> u32 {",
            "fn pass_(i: u32, j: u32, lane_count: u32) {",
            "j = next(j, lane_count);",
            "@builtin(subgroup_size) lane_count: u32",
            "first = lane_count;",
        ] {
            assert_eq!(wgsl.matches(text).count(), 1, "{text}: {wgsl}");
        }
        assert!(!wgsl.contains("var<private> lane_count"), "{wgsl}");
    }
}

#[test]
fn naga_counts_the_lanes_of_a_workgroup_with_a_height() {
    let source = |size: &str| {
        format!(
            "RWStructuredBuffer<uint> o; [numthreads({size})]
            void main(uint i : SV_GroupIndex) {{ o[i] = WaveGetLaneIndex(); }}"
        )
    };
    for (size, target, wgsl, warnings) in [
        (
            "8, 8, 1",
            Target::Naga,
            "lane_index = subgroupExclusiveAdd(1u);",
            1,
        ),
        (
            "64, 1, 1",
            Target::Naga,
            "@builtin(subgroup_invocation_id)",
            0,
        ),
        (
            "8, 8, 1",
            Target::WebGpu,
            "@builtin(subgroup_invocation_id)",
            0,
        ),
    ] {
        let output = run(&source(size), Stage::Compute, target);
        assert!(output.wgsl.contains(wgsl), "{size}\n{}", output.wgsl);
        assert_eq!(output.diagnostics.len(), warnings);
    }
}

#[test]
fn only_the_text_for_browsers_enables_subgroups() {
    for source in [
        "float4 main(nointerpolation int i : I) : SV_Target { return WaveActiveMin(i); }",
        "static float c = QuadReadAcrossX(1.5); float4 main() : SV_Target { return c; }",
        "float k; static float c = WaveActiveMax(k); float4 main() : SV_Target { return c; }",
    ] {
        let [web, naga] =
            [Target::WebGpu, Target::Naga].map(|target| run(source, Stage::Fragment, target).wgsl);
        assert!(web.starts_with("enable subgroups;\n"), "{web}");
        assert!(!naga.contains("enable"), "{naga}");
    }
}

#[test]
fn a_vertex_shader_has_no_wave_functions() {
    let source = "float4 main(uint i : SV_VertexID) : SV_Position { return WaveActiveSum(i); }";
    let options = Options {
        stage: Stage::Vertex,
        dialect: Dialect::modern(),
        ..Options::default()
    };
    let failed = translate("test.hlsl", source, options).unwrap_err();
    assert!(
        failed
            .to_string()
            .contains("does not work in a vertex shader")
    );
}

#[test]
fn the_reflection_names_features_and_limits() {
    let source = "float4 main(uint p : SV_PrimitiveID) : SV_Target { return p; }";
    let output = run(source, Stage::Fragment, Target::WebGpu);
    assert_eq!(output.reflection.features, [Feature::PrimitiveIndex]);
    assert!(output.wgsl.starts_with("enable primitive_index;\n"));
    assert_eq!(output.reflection.limits, []);

    let source = "RWTexture2D<float2> small; struct S { float3 a; float b[3]; };
        groupshared S shared_[700]; StructuredBuffer<int> buffers[9];
        [numthreads(512, 1, 1)] void main(uint i : SV_GroupIndex) {
            shared_[i].a = buffers[i % 9][i]; GroupMemoryBarrierWithGroupSync();
            small[i.xx] = shared_[i + 1].a.xy;
        }";
    let output = run(source, Stage::Compute, Target::WebGpu);
    assert_eq!(output.reflection.features, [Feature::TextureFormatsTier1]);
    let limits: Vec<_> = output
        .reflection
        .limits
        .iter()
        .map(|l| (l.name.as_str(), l.value))
        .collect();
    assert_eq!(
        limits,
        [
            ("maxStorageBuffersPerShaderStage", 9),
            ("maxComputeWorkgroupStorageSize", 700 * 32),
            ("maxComputeInvocationsPerWorkgroup", 512),
            ("maxComputeWorkgroupSizeX", 512),
        ]
    );
}

#[test]
fn clip_distances_go_into_one_array() {
    let source = "struct V { float4 p : SV_Position; float2 a : SV_ClipDistance0; float b : SV_ClipDistance1; };
        V main(float3 p : POSITION) { V v; v.p = float4(p, 1); v.a = p.xy; v.b = p.z; return v; }";
    let output = run(source, Stage::Vertex, Target::WebGpu);
    assert_eq!(output.reflection.features, [Feature::ClipDistances]);
    assert!(output.wgsl.starts_with("enable clip_distances;\n"));
    for text in [
        "@builtin(clip_distances) a: array<f32, 3>",
        "output.a[1] = result.a.y;",
        "output.a[2] = result.b;",
    ] {
        assert!(output.wgsl.contains(text), "{}", output.wgsl);
    }
}

#[test]
fn an_input_that_nothing_reads_needs_no_equivalent() {
    let shader = |value: &str| {
        format!(
            "struct V {{ float4 p : SV_Position; uint layer : SV_RenderTargetArrayIndex;
                float clip : SV_ClipDistance; }};
            struct Outer {{ V v; float2 uv : TEXCOORD0; }};
            RWStructuredBuffer<V> stored; RWByteAddressBuffer bytes;
            float4 f(V v) {{ return v.p; }}
            float4 main(Outer o, uint view : SV_ViewID) : SV_Target {{ {value} }}"
        )
    };
    let options = || Options {
        dialect: Dialect::modern(),
        ..Options::default()
    };
    let wgsl = run(&shader("return f(o.v);"), Stage::Fragment, Target::Naga).wgsl;
    assert!(!wgsl.contains("layer:") || wgsl.contains("u32()"), "{wgsl}");
    for value in [
        "return o.v.layer;",
        "return o.v.clip;",
        "return view;",
        "stored[0] = o.v; return 1;",
        "bytes.Store(0, o); return 1;",
        "V copy = o.v; return copy.layer;",
    ] {
        let failed = translate("test.hlsl", &shader(value), options()).unwrap_err();
        assert!(
            failed.to_string().contains("no equivalent"),
            "{value}: {failed}"
        );
    }
}
