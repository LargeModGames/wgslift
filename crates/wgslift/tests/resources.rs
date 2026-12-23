//! Textures, samplers, buffers and compute shaders of Direct3D 10 and later.

use naga::TypeInner;
use naga::valid::{Capabilities, ValidationFlags, Validator};
use wgslift::reflection::{
    BindingKind, Feature, SampleType, SamplerType, StorageAccess, TextureDimension, TextureFormat,
};
use wgslift::{Dialect, Options, Output, Stage, translate};

fn d3d9<'a>() -> Options<'a> {
    Options {
        dialect: Dialect::d3d9_legacy(),
        ..Options::default()
    }
}

fn options(stage: Stage) -> Options<'static> {
    Options {
        stage,
        dialect: Dialect::d3d11(),
        ..Options::default()
    }
}

fn valid(source: &str, options: Options<'_>) -> (Output, naga::Module) {
    let output = translate("test.hlsl", source, options).unwrap_or_else(|f| panic!("{f}{source}"));
    let wgsl = &output.wgsl;
    let module = naga::front::wgsl::parse_str(wgsl)
        .unwrap_or_else(|e| panic!("{}\n{wgsl}", e.emit_to_string(wgsl)));
    Validator::new(
        ValidationFlags::all(),
        Capabilities::default() | Capabilities::SHADER_FLOAT16_IN_FLOAT32,
    )
    .validate(&module)
    .unwrap_or_else(|e| panic!("{}\n{wgsl}", e.emit_to_string(wgsl)));
    (output, module)
}

fn error(source: &str, stage: Stage) -> String {
    match translate("test.hlsl", source, options(stage)) {
        Ok(output) => panic!("no error for {source}\n{}", output.wgsl),
        Err(failed) => failed.to_string(),
    }
}

/// A pixel shader with these resources that returns `value`.
fn pixel(resources: &str, value: &str) -> Output {
    let source = format!(
        "{resources} SamplerState s; SamplerComparisonState c;
        float4 main(float4 p : SV_Position, float4 uv : TEXCOORD0, nointerpolation int4 i : I) : SV_Target
        {{ return {value}; }}"
    );
    valid(&source, options(Stage::Fragment)).0
}

/// A compute shader with these globals and this body.
fn compute(globals: &str, body: &str) -> Output {
    let source = format!(
        "{globals}
        [numthreads(4, 2, 1)] void main(uint3 id : SV_DispatchThreadID, uint g : SV_GroupIndex)
        {{ {body} }}"
    );
    valid(&source, options(Stage::Compute)).0
}

#[test]
fn a_texture_method_becomes_a_wgsl_function() {
    for (resources, value, wgsl) in [
        (
            "Texture2D t;",
            "t.Sample(s, uv.xy)",
            "textureSample(t, s, uv.xy)",
        ),
        (
            "Texture2D<float3> t;",
            "t.Sample(s, uv.xy, int2(1, -8)).xyzz",
            "textureSample(t, s, uv.xy, vec2<i32>(1i, -8i)).xyz.xyzz",
        ),
        (
            "Texture2D t;",
            "t.SampleBias(s, uv.xy, uv.z)",
            "textureSampleBias(t, s, uv.xy, uv.z)",
        ),
        (
            "Texture2D t;",
            "t.SampleLevel(s, uv.xy, 1)",
            "textureSampleLevel(t, s, uv.xy, 1.0f)",
        ),
        (
            "Texture3D t;",
            "t.SampleGrad(s, uv.xyz, uv.x, uv.yzw)",
            "textureSampleGrad(t, s, uv.xyz, vec3<f32>(uv.x), uv.yzw)",
        ),
        (
            "Texture2DArray t;",
            "t.Sample(s, uv.xyz)",
            "textureSample(t, s, uv.xy, i32(round(uv.z)))",
        ),
        (
            "TextureCubeArray t;",
            "t.SampleLevel(s, uv, 0)",
            "textureSampleLevel(t, s, uv.xyz, i32(round(uv.w)), 0.0f)",
        ),
        (
            "Texture1D t;",
            "t.SampleBias(s, uv.x, 3)",
            "textureSample(t, s, uv.x)",
        ),
        (
            "Texture1DArray t;",
            "t.Sample(s, uv.xy)",
            "textureSample(t, s, vec2<f32>(uv.x, 0.5f), i32(round(uv.y)))",
        ),
        (
            "Texture2D t;",
            "t.SampleCmp(c, uv.xy, uv.z)",
            "textureSampleCompare(t, c, uv.xy, uv.z)",
        ),
        (
            "TextureCube t;",
            "t.SampleCmpLevelZero(c, uv.xyz, uv.w)",
            "textureSampleCompareLevel(t, c, uv.xyz, uv.w)",
        ),
        (
            "Texture2D t;",
            "t.GatherBlue(s, uv.xy)",
            "textureGather(2i, t, s, uv.xy)",
        ),
        (
            "Texture2D t;",
            "t.GatherCmp(c, uv.xy, 0.5, int2(1, 2))",
            "textureGatherCompare(t, c, uv.xy, 0.5f, vec2<i32>(1i, 2i))",
        ),
        // Component i comes from the gather at offset i.
        (
            "Texture2D t;",
            "t.GatherRed(s, uv.xy, int2(1, 0), int2(2, 0), int2(3, 0), int2(4, 0))",
            "textureGather(0i, t, s, uv.xy, vec2<i32>(3i, 0i)).z",
        ),
        (
            "Texture2D t;",
            "t.SampleCmp(c, uv.xy, 1) + t.Sample(s, uv.xy).x",
            "textureSampleCompare(t, c, uv.xy, 1.0f) + textureSample(t, s, uv.xy)",
        ),
    ] {
        let output = pixel(resources, value);
        assert!(
            output.wgsl.contains(wgsl),
            "no `{wgsl}` in\n{}",
            output.wgsl
        );
    }
}

#[test]
fn a_load_outside_of_a_texture_gives_zero() {
    for (resources, value, wgsl) in [
        (
            "Texture2D t;",
            "t.Load(i.xyz)",
            "select(vec4<f32>(), textureLoad(t, i.xy, i.z), all(vec2<u32>(i.xy) < textureDimensions(t, i.z)) & (u32(i.z) < textureNumLevels(t)))",
        ),
        (
            "Texture2D<float2> t;",
            "t[p.xy].xyxy",
            "select(vec2<f32>(), textureLoad(t, vec2<u32>(p.xy), 0u).xy, all(vec2<u32>(p.xy) < textureDimensions(t, 0u)))",
        ),
        (
            "Texture2DArray<int4> t;",
            "t.mips[1][i.xyz]",
            "textureLoad(t, i.xy, i.z, 1u)",
        ),
        (
            "Texture2DMS<float4> t;",
            "t.Load(i.xy, i.z)",
            "all(vec2<u32>(i.xy) < textureDimensions(t)) & (u32(i.z) < textureNumSamples(t))",
        ),
    ] {
        let output = pixel(resources, value);
        assert!(
            output.wgsl.contains(wgsl),
            "no `{wgsl}` in\n{}",
            output.wgsl
        );
    }
    let source = "Texture2D t; float4 main(float4 p : SV_Position) : SV_Target { return t[p.xy]; }";
    let output = valid(
        source,
        Options {
            bounds_checks: false,
            ..options(Stage::Fragment)
        },
    );
    assert!(
        !output.0.wgsl.contains("textureDimensions"),
        "{}",
        output.0.wgsl
    );
}

#[test]
fn textures_and_samplers_are_reflected_by_their_use() {
    let output = pixel(
        "Texture2D color : register(t3); Texture2D shadow; Texture2D<uint> ids; Texture2DMS<float> depths;
        Texture1DArray lines; Texture2D data;
        uint samples() { uint w, h, n; depths.GetDimensions(w, h, n); return n; }",
        "color.Sample(s, uv.xy) + shadow.SampleCmp(c, uv.xy, 0) + ids[i.xy] + depths.Load(i.xy, 0)
        + lines.Sample(s, uv.xy) + data[i.xy] + samples()",
    );
    let texture = |name: &str| {
        let mut bindings = output.reflection.bindings.iter();
        let binding = bindings.find(|b| b.name == name).expect("a binding");
        match &binding.kind {
            BindingKind::Texture {
                dimension,
                sample_type,
                multisampled,
            } => (*dimension, *sample_type, *multisampled),
            kind => panic!("{kind:?}"),
        }
    };
    use SampleType as T;
    use TextureDimension as D;
    assert_eq!(texture("color"), (D::D2, T::Float, false));
    assert_eq!(texture("shadow"), (D::D2, T::Depth, false));
    assert_eq!(texture("ids"), (D::D2, T::Uint, false));
    assert_eq!(texture("depths"), (D::D2, T::UnfilterableFloat, true));
    assert_eq!(texture("lines"), (D::D2Array, T::Float, false));
    assert_eq!(texture("data"), (D::D2, T::UnfilterableFloat, false));
    let samplers = sampler_types(&output);
    assert_eq!(samplers, [SamplerType::Filtering, SamplerType::Comparison]);
}

fn sampler_types(output: &Output) -> Vec<SamplerType> {
    let bindings = output.reflection.bindings.iter();
    let samplers = bindings.filter_map(|b| match b.kind {
        BindingKind::Sampler { sampler_type } => Some(sampler_type),
        _ => None,
    });
    samplers.collect()
}

#[test]
fn a_sampler_of_a_depth_or_integer_texture_cannot_filter() {
    let resources = "Texture2D<float> shadow; Texture2D<uint> ids; Texture2D color; SamplerState d; SamplerState n;";
    let output = pixel(
        resources,
        "shadow.SampleLevel(d, uv.xy, 0) + shadow.SampleCmpLevelZero(c, uv.xy, 0.5)
            + ids.Gather(n, uv.xy) + color.Sample(s, uv.xy)",
    );
    use SamplerType as S;
    let expected = [
        S::NonFiltering,
        S::NonFiltering,
        S::Filtering,
        S::Comparison,
    ];
    assert_eq!(sampler_types(&output), expected);
}

#[test]
fn what_wgsl_cannot_sample_is_an_error() {
    for (resources, value, message) in [
        (
            "Texture2D<uint4> t;",
            "t.Sample(s, uv.xy)",
            "a texture of integers cannot be sampled",
        ),
        (
            "Texture2D t;",
            "t.Sample(s, uv.xy, i.xy)",
            "an offset must be a constant from -8 to 7",
        ),
        (
            "Texture2D t;",
            "t.Sample(s, uv.xy, int2(8, 0))",
            "an offset must be a constant",
        ),
        (
            "Texture2D t;",
            "t.Sample(s, uv.xy, int2(1, 0), 2)",
            "no LOD clamp",
        ),
        (
            "Texture2D t;",
            "t.Sample(c, uv.xy)",
            "expected SamplerState, found SamplerComparisonState",
        ),
        (
            "Texture2D t;",
            "t.CalculateLevelOfDetail(s, uv.xy)",
            "has no equivalent in WGSL",
        ),
        (
            "Texture2D t;",
            "t.Fetch(uv)",
            "this object has no method `Fetch`",
        ),
        (
            "Texture2D t;",
            "t.SampleCmp(c, uv.xy, 0) + t.SampleBias(s, uv.xy, 1)",
            "WGSL has no `textureSampleBias` for a texture that is compared",
        ),
        (
            "Texture2D t;",
            "t.SampleCmp(c, uv.xy, 0) + t.SampleLevel(s, uv.xy, uv.z)",
            "a whole number as the mip level",
        ),
        (
            "Texture2DMSArray<float4> t;",
            "t.Load(i.xyz, 0)",
            "has no equivalent in WGSL",
        ),
        (
            "Texture2D t[2][2];",
            "t[0][1].Sample(s, uv.xy)",
            "nested arrays of resources are not supported",
        ),
        ("Texture2D t = 1;", "0", "a resource cannot have a value"),
    ] {
        let source = format!(
            "{resources} SamplerState s; SamplerComparisonState c;
            float4 main(float4 uv : TEXCOORD0, nointerpolation int4 i : I) : SV_Target {{ return {value}; }}"
        );
        let error = error(&source, Stage::Fragment);
        assert!(error.contains(message), "{value}: {error}");
    }
}

#[test]
fn a_method_for_another_stage_matters_only_when_it_is_reached() {
    let entry = |name: &str, stage| Options {
        entry_point: name.to_string(),
        ..options(stage)
    };
    for (declaration, value) in [
        ("float4 lit() { return t.Sample(s, k); }", "lit()"),
        ("static float4 lit = t.Sample(s, k);", "lit"),
        ("static float4 lit = t.Sample(s, k) * ddx(k.x);", "lit"),
    ] {
        let source = format!(
            "Texture2D t; SamplerState s; float2 k; {declaration}
            float4 ps() : SV_Target {{ return {value}; }}
            float4 vs(float4 p : POSITION) : SV_Position {{ return p; }}"
        );
        valid(&source, entry("ps", Stage::Fragment));
        valid(&source, entry("vs", Stage::Vertex));
        let source = source.replace("return p;", &format!("return {value};"));
        let failed = translate("test.hlsl", &source, entry("vs", Stage::Vertex));
        let error = failed.expect_err("an error").to_string();
        assert!(
            error.contains("`Sample` works only in a pixel shader"),
            "{error}"
        );
    }
}

#[test]
fn a_function_gets_a_copy_for_each_set_of_resources() {
    let output = pixel(
        "Texture2D a; Texture2D b; Texture2D shadow; SamplerState s_;
        float4 get(Texture2D t, SamplerState x, float2 uv) { return t.Sample(x, uv); }
        float4 twice(Texture2D t, float2 uv) { return get(t, s_, uv) + get(b, s_, uv); }
        float lit(Texture2D t, SamplerComparisonState x, float2 uv) { return t.SampleCmp(x, uv, 0.5); }",
        "twice(a, uv.xy) + twice(b, uv.xy) + get(a, s, uv.xy) + lit(shadow, c, uv.xy)",
    );
    let count = |text: &str| output.wgsl.matches(text).count();
    assert_eq!(count("textureSample(a, s_, uv)"), 1, "{}", output.wgsl);
    assert_eq!(count("textureSample(b, s_, uv)"), 1);
    assert_eq!(count("textureSample(a, s, uv)"), 1);
    assert_eq!(count("textureSampleCompare(shadow, c, uv, 0.5f)"), 1);
    assert!(!output.wgsl.contains("t: texture"));
}

#[test]
fn a_local_can_name_a_resource() {
    let source = "Texture2D a; SamplerState s;
        float4 main(float2 uv : TEXCOORD0) : SV_Target { Texture2D t = a; return t.Sample(s, uv); }";
    let (output, _) = valid(source, options(Stage::Fragment));
    assert!(output.wgsl.contains("textureSample(a, s, uv)"));
    // An element of an array stays the same when the index changes.
    let output = compute(
        "Texture2D<uint> t[2]; RWStructuredBuffer<uint> b[2];",
        "uint i = g; Texture2D<uint> a = t[i]; RWStructuredBuffer<uint> w = b[i];
        i++; w[i] = a[id.xy];",
    );
    for text in [
        "let v: u32 = i;\n",
        "= t_at(v, ",
        "switch i32(v_1) {",
        "b_1[i] = ",
    ] {
        let wgsl = &output.wgsl;
        assert!(wgsl.contains(text), "no `{text}` in\n{wgsl}");
    }
}

#[test]
fn an_array_of_textures_has_a_binding_for_each_element() {
    let output = pixel(
        "Texture2D t[3] : register(t4);",
        "t[2].Sample(s, uv.xy) + t[i.x].Sample(s, uv.xy)",
    );
    assert!(
        output
            .wgsl
            .contains("textureSample(t_2, s, uv.xy) + t_at(i.x, uv.xy)")
    );
    assert!(
        output
            .wgsl
            .contains("case 1i {\n            return textureSample(t_1, s, ")
    );
    let bindings = output.reflection.bindings.iter();
    let registers: Vec<(&str, u32, u32)> = bindings
        .filter_map(|b| Some((b.name.as_str(), b.array_index?, b.register?.index)))
        .collect();
    assert_eq!(registers, [("t", 0, 4), ("t", 1, 5), ("t", 2, 6)]);
    // An element that nothing uses has no binding.
    let output = pixel("Texture2D t[3];", "t[2].Sample(s, uv.xy)");
    assert_eq!(output.reflection.bindings.len(), 2);
}

#[test]
fn a_computed_index_into_writable_resources_becomes_a_switch() {
    let output = compute(
        "RWTexture2D<uint> t[2]; RWStructuredBuffer<float4> b[2]; RWByteAddressBuffer r[2];",
        "t[id.z][id.xy] += 1; b[id.x][3].yz = id.xy; r[g].Store(id.x, id.y);",
    );
    for text in [
        "case 1i {\n                textureStore(t_1, ",
        "return select(u32(), textureLoad(t_0, p_1).x, all(p_1 < textureDimensions(t_0)));",
        "b_1[3i].y = ",
        "r_0[v_",
    ] {
        assert!(
            output.wgsl.contains(text),
            "no `{text}` in\n{}",
            output.wgsl
        );
    }
    let source = "RWBuffer<uint> b[2]; [numthreads(1, 1, 1)] void main(uint3 id : SV_GroupID) { InterlockedAdd(b[id.x][0], 1); }";
    let error = error(source, Stage::Compute);
    assert!(error.contains("`b` needs a constant index here"), "{error}");
}

#[test]
fn a_typed_buffer_that_the_shader_uses_is_a_warning() {
    let source = "Buffer<unorm float4> a; RWBuffer<uint> b[2]; Buffer<int> unused;
        StructuredBuffer<uint> c;
        [numthreads(1, 1, 1)] void main() { b[1][0] = a[0].x + c[0]; }";
    let (output, _) = valid(source, options(Stage::Compute));
    let messages: Vec<&str> = output.diagnostics.iter().map(|d| &d.message[..]).collect();
    let expected = ["Buffer<float4>", "RWBuffer<uint>"].map(|ty| {
        format!(
            "`{ty}` has 32 bits for each component in WGSL; convert the data if the view has \
             another format"
        )
    });
    assert_eq!(messages, expected);
}

/// Element types of a structured buffer, and the strides that FXC reports.
const STRIDES: &[(&str, u32)] = &[
    ("float", 4),
    ("float2", 8),
    ("float3", 12),
    ("float4", 16),
    ("int3", 12),
    ("bool", 4),
    ("float2x3", 24),
    ("float4x4", 64),
    ("float3x3", 36),
    ("float1x3", 12),
    ("float3x1", 12),
    ("A", 12),
    ("B", 12),
    ("C", 28),
    ("D", 16),
    ("E", 36),
    ("F", 20),
    ("G", 48),
    ("H", 32),
    ("I", 20),
    ("J", 52),
    ("K", 36),
];

const STRUCTS: &str =
    "struct A{float3 a;}; struct B{float2 a;float b;}; struct C{float2x3 m;bool b;};
    struct D{A a;float b;}; struct E{row_major float3x2 m;float3 v;}; struct F{float a;float4 b;};
    struct G{float3 a[2];B b[2];}; struct H{A a[2];int2 c;}; struct I{float4 a;float b;};
    struct J{column_major float3x2 m[2];uint u;}; struct K{D d;I i;};";

/// The offsets of the 4-byte words of a value of type `ty` at `offset`.
fn words(module: &naga::Module, ty: naga::Handle<naga::Type>, offset: u32, out: &mut Vec<u32>) {
    match &module.types[ty].inner {
        TypeInner::Scalar(_) | TypeInner::Atomic(_) => out.push(offset),
        TypeInner::Vector { size, .. } => {
            out.extend((0..*size as u32).map(|i| offset + i * 4));
        }
        TypeInner::Matrix { columns, rows, .. } => {
            let stride = if *rows as u32 == 2 { 8 } else { 16 };
            for c in 0..*columns as u32 {
                out.extend((0..*rows as u32).map(|r| offset + c * stride + r * 4));
            }
        }
        TypeInner::Array {
            base,
            size: naga::ArraySize::Constant(len),
            stride,
        } => (0..len.get()).for_each(|i| words(module, *base, offset + i * stride, out)),
        TypeInner::Struct { members, .. } => {
            for m in members {
                words(module, m.ty, offset + m.offset, out);
            }
        }
        inner => panic!("{inner:?}"),
    }
}

#[test]
fn a_structured_buffer_has_no_padding() {
    for (ty, expected) in STRIDES {
        let source = format!(
            "{STRUCTS} StructuredBuffer<{ty}> b; RWStructuredBuffer<{ty}> o;
            [numthreads(1, 1, 1)] void main(uint3 id : SV_DispatchThreadID) {{ o[id.y] = b[id.x]; }}"
        );
        let (output, module) = valid(&source, options(Stage::Compute));
        let BindingKind::StorageBuffer {
            stride, element, ..
        } = &output.reflection.bindings[0].kind
        else {
            panic!("a buffer");
        };
        assert_eq!((stride, element.size), (expected, *expected), "{ty}");
        for (_, var) in module.global_variables.iter() {
            let TypeInner::Array { base, stride, .. } = module.types[var.ty].inner else {
                panic!("an array");
            };
            let mut found = Vec::new();
            words(&module, base, 0, &mut found);
            found.sort_unstable();
            let all: Vec<u32> = (0..expected / 4).map(|i| i * 4).collect();
            assert_eq!((stride, found), (*expected, all), "{ty}:\n{}", output.wgsl);
        }
    }
}

#[test]
fn an_access_outside_of_a_buffer_reads_zero_or_does_nothing() {
    let output = compute(
        "struct S { float4 a; float b; }; StructuredBuffer<S> b; RWStructuredBuffer<float> o;
        float k; float side() { o[9] = 1; return k; }",
        "S s = b[id.x]; o[id.x] = b[id.y].b + s.b; o[id.x + 1] += 2; o[id.z] = side();",
    );
    for text in [
        "select(f32(), b[id.y].b, id.y < arrayLength(&b))",
        "if !(i < arrayLength(&b)) {\n        return S_packed();",
        "if v_1 < arrayLength(&o) {\n        o[v_1] = o[v_1] + 2.0f;",
    ] {
        let text = text.replace("S_packed", "S");
        assert!(
            output.wgsl.contains(&text),
            "no `{text}` in\n{}",
            output.wgsl
        );
    }
    // The call of `side` stays when the store does not happen.
    let call = output.wgsl.find("= side();").expect("the call");
    let store = output.wgsl[call..].find("if ").expect("the check after it");
    assert!(store < 60, "{}", output.wgsl);
}

#[test]
fn a_plain_number_is_unsigned_in_an_atomic_on_bytes() {
    let result = |value: &str, dialect| {
        let source = format!(
            "RWByteAddressBuffer b; [numthreads(1, 1, 1)] void main() {{ b.InterlockedMax(4, {value}); }}"
        );
        let options = Options {
            stage: Stage::Compute,
            dialect,
            ..Options::default()
        };
        translate("test.hlsl", &source, options)
    };
    for (value, wgsl) in [("1", "1u"), ("1 + 1", "2u"), ("~0", "4294967295u")] {
        let output = result(value, Dialect::modern()).expect(value);
        let call = format!("atomicMax(&b[1u], {wgsl})");
        assert!(output.wgsl.contains(&call), "{}", output.wgsl);
        assert!(result(value, Dialect::d3d11()).is_err(), "{value}");
    }
    for value in ["-1", "-1 + 5", "1.5", "int(1)"] {
        assert!(result(value, Dialect::modern()).is_err(), "{value}");
    }
}

#[test]
fn a_byte_address_buffer_is_read_and_written_by_words() {
    let output = compute(
        "ByteAddressBuffer b; RWByteAddressBuffer o;",
        "uint4 v = b.Load4(id.x); o.Store2(8, v.xy); o.Store(id.y, v.z); uint n; b.GetDimensions(n); o.Store(0, n);",
    );
    for text in [
        "vec4<u32>(read_b(id.x >> 2u), read_b((id.x >> 2u) + 1u), read_b((id.x >> 2u) + 2u), read_b((id.x >> 2u) + 3u))",
        "if 3u < arrayLength(&o) {\n        o[3u] = ",
        "if (id.y >> 2u) < arrayLength(&o) {\n        o[id.y >> 2u] = v.z;",
        "arrayLength(&b) * 4u",
    ] {
        assert!(
            output.wgsl.contains(text),
            "no `{text}` in\n{}",
            output.wgsl
        );
    }
}

#[test]
fn atomic_operations_change_only_the_types_that_need_it() {
    let output = compute(
        "struct S { float a; uint n; int m; }; RWStructuredBuffer<S> b; RWByteAddressBuffer raw;
        groupshared uint total; groupshared int4 parts[2]; groupshared float plain;",
        "uint old; InterlockedAdd(b[id.x].n, 2, old); InterlockedMin(b[id.x].m, -1); b[id.y].n = old + b[id.z].n;
        InterlockedMax(total, id.x); InterlockedXor(parts[1].z, 5); plain = total + parts[0].x;
        InterlockedCompareExchange(total, 1, 2, old); InterlockedCompareStore(total, old, 3);
        raw.InterlockedAdd(id.x, 1, old); raw.InterlockedExchange(4, old, old);",
    );
    for text in [
        "    a: f32,\n    n: atomic<u32>,\n    m: atomic<i32>,\n",
        "var<workgroup> total: atomic<u32>;",
        "var<workgroup> parts: array<array<atomic<i32>, 4>, 2>;",
        "var<workgroup> plain: f32;",
        "atomicStore(&b[v_3].n, old + ",
        "atomicXor(&parts[1i][2i], 5i)",
        "atomicCompareExchangeWeak(&total, compare, value).exchanged",
        "= atomicAdd(&raw[id.x >> 2u], 1u);",
    ] {
        assert!(
            output.wgsl.contains(text),
            "no `{text}` in\n{}",
            output.wgsl
        );
    }
}

#[test]
fn append_and_consume_use_a_counter() {
    let output = compute(
        "AppendStructuredBuffer<uint2> a; ConsumeStructuredBuffer<float> c; RWStructuredBuffer<float> r;",
        "a.Append(id.xy); r[r.IncrementCounter()] = c.Consume(); r.DecrementCounter();",
    );
    let counters: Vec<&str> = output
        .reflection
        .bindings
        .iter()
        .filter(|b| b.kind == BindingKind::Counter)
        .map(|b| b.name.as_str())
        .collect();
    assert_eq!(counters, ["a", "c", "r"]);
    assert!(
        output
            .wgsl
            .contains("var<storage, read_write> a_counter: atomic<u32>;")
    );
    assert!(output.wgsl.contains("atomicSub(&c_counter, 1u);"));
}

#[test]
fn the_value_of_a_global_can_change_a_counter() {
    let output = compute(
        "RWStructuredBuffer<uint> r; ConsumeStructuredBuffer<uint> c;
        static uint a = r.IncrementCounter(); static uint b = c.Consume() + r[a]++;",
        "r[0] = a + b;",
    );
    for change in ["atomicAdd(&r_counter, 1u)", "atomicSub(&c_counter, 1u)"] {
        assert_eq!(output.wgsl.matches(change).count(), 1, "{}", output.wgsl);
    }
}

#[test]
fn the_value_of_a_global_can_use_an_array_of_resources() {
    for (value, code, count) in [
        ("t[k].Sample(s[0], uv)", "textureSample(t", 2),
        (
            "t[NonUniformResourceIndex(k)].Sample(s[0], uv)",
            "textureSampleGrad(t",
            2,
        ),
        (
            "t[1].SampleLevel(s[1], uv, 0)",
            "textureSampleLevel(t_1, s_1",
            1,
        ),
        ("w[1][uint2(0, 0)]", "textureLoad(w_1", 1),
        ("b[1][k]", "b_1[", 1),
    ] {
        for body in ["return c;", "static const float4 d = c + 1; return d;"] {
            let source = format!(
                "Texture2D t[2]; SamplerState s[2]; RWTexture2D<float4> w[2]; StructuredBuffer<float4> b[2];
                uint k; float2 uv; static float4 c = {value}; float4 main() : SV_Target {{ {body} }}"
            );
            let (output, _) = valid(&source, options(Stage::Fragment));
            assert_eq!(output.wgsl.matches(code).count(), count, "{}", output.wgsl);
        }
    }
}

#[test]
fn a_counter_changes_only_when_its_operand_runs() {
    let globals =
        "RWStructuredBuffer<uint> r, o; ConsumeStructuredBuffer<uint> c; cbuffer C { uint n; };
        uint next() { return r.IncrementCounter(); }";
    for value in [
        "n > 1 ? r.IncrementCounter() : 7",
        "n > 1 ? next() : 7",
        "n > 1 ? c.Consume() : 7",
        "n > 1 && r.DecrementCounter() > 2",
    ] {
        let source = format!("{globals} [numthreads(1, 1, 1)] void main() {{ o[0] = {value}; }}");
        let options = Options {
            dialect: Dialect::modern(),
            ..options(Stage::Compute)
        };
        let wgsl = valid(&source, options).0.wgsl;
        let main = &wgsl[wgsl.find("fn main").expect("an entry point")..];
        let change = main.find("_counter, 1u)").or(main.find("next()"));
        let choice = main.find("if ").expect("a choice");
        assert!(change.is_some_and(|c| choice < c), "{wgsl}");
    }
}

#[test]
fn a_storage_texture_gets_its_format_and_access() {
    let source = "RWTexture2D<float4> a; RWTexture2D<unorm float4> b; RWTexture2D<uint> n; RWTexture3D<float2> v;
        [[vk::image_format(\"rgba16f\")]] RWTexture2DArray<float4> l; RWTexture1D<int> o; RWTexture2D<float4> named;
        [numthreads(1, 1, 1)] void main(uint3 id : SV_DispatchThreadID)
        { a[id.xy] = 1; b[id.xy].x = 1; n[id.xy] += 1; v[id] = 1; l[id] = 1; o[id.x] = 2; named[id.xy] = 0; }";
    let named = vec![("named".to_string(), TextureFormat::Rgba8Unorm)];
    let options = Options {
        texture_formats: named,
        ..options(Stage::Compute)
    };
    let (output, _) = valid(source, options);
    let found: Vec<(&str, StorageAccess)> = output
        .reflection
        .bindings
        .iter()
        .filter_map(|b| match b.kind {
            BindingKind::StorageTexture { format, access, .. } => Some((format.name(), access)),
            _ => None,
        })
        .collect();
    use StorageAccess::{ReadWrite, Write};
    assert_eq!(
        found,
        [
            ("rgba32float", Write),
            ("rgba8unorm", ReadWrite),
            ("r32uint", ReadWrite),
            ("rg32float", Write),
            ("rgba16float", Write),
            ("r32sint", Write),
            ("rgba8unorm", Write),
        ]
    );
    // Only the format of `b` is not one that WebGPU can always read and write.
    let warnings: Vec<&str> = output
        .diagnostics
        .iter()
        .map(|d| d.message.as_str())
        .collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("`b` is read and written with the format rgba8unorm"));
}

#[test]
fn a_format_that_needs_a_feature_gives_a_warning() {
    let source = "RWTexture2D<unorm float> a; RWTexture2D<unorm float4> b;
        [numthreads(1, 1, 1)] void main() { a[uint2(0, 0)] = 1; b[uint2(0, 0)] = 1; }";
    let (output, _) = valid(source, options(Stage::Compute));
    let warnings: Vec<&str> = output
        .diagnostics
        .iter()
        .map(|d| d.message.as_str())
        .collect();
    let message =
        "`a` has the format r8unorm, which needs the WebGPU feature `texture-formats-tier1`";
    assert_eq!(warnings, [message]);
    assert_eq!(output.reflection.features, [Feature::TextureFormatsTier1]);
}

#[test]
fn a_format_that_webgpu_cannot_read_and_write_is_an_error() {
    let body = "RWTexture2D<float2> v; [numthreads(1, 1, 1)] void main() { v[uint2(0, 0)] = v[uint2(1, 1)]; }";
    let (output, _) = valid(body, options(Stage::Compute));
    let text = "var v: texture_storage_2d<rgba32float, read_write>;";
    assert!(output.wgsl.contains(text), "{}", output.wgsl);
    let error = error(
        &format!("[[vk::image_format(\"rg32f\")]] {body}"),
        Stage::Compute,
    );
    assert!(
        error.contains(
            "`v` is read and written, which WebGPU does not allow with the format rg32float"
        ),
        "{error}"
    );
}

#[test]
fn a_call_in_a_stored_value_does_not_move_the_target() {
    let globals = "RWStructuredBuffer<uint> b; static uint n = 0; uint next() { return n++; }";
    let store = compute(globals, "b[n] = next() + 100;").wgsl;
    let index = store.find("= n;").expect("the index in a local");
    assert!(index < store.rfind("next()").unwrap(), "{store}");
    let atomic = compute(globals, "InterlockedAdd(b[n], next());").wgsl;
    let index = atomic.find("= n;").expect("the index in a local");
    let call = atomic.rfind("next()").unwrap();
    assert!(
        index < call && call < atomic.find("atomicAdd").unwrap(),
        "{atomic}"
    );
}

#[test]
fn a_resource_goes_through_nested_calls() {
    let source =
        "Texture2D t; SamplerState s; float4 at(Texture2D q, float2 u) { return q.Sample(s, u); }
        float4 twice(Texture2D q, float2 u) { return at(q, at(q, u).xy); }
        float4 main(float2 u : TEXCOORD0) : SV_Target { return twice(t, u); }";
    let (output, _) = valid(source, options(Stage::Fragment));
    assert!(output.wgsl.contains("at(at(u).xy)"), "{}", output.wgsl);
}

#[test]
fn a_compute_shader_has_its_size_and_built_in_values() {
    let source = "RWBuffer<uint> o;
        [numthreads(8, 4, 2)] void main(uint2 a : SV_DispatchThreadID, int3 b : SV_GroupID, uint c : SV_GroupIndex, uint3 d : SV_GroupThreadID)
        { o[c] = a.x + b.y + d.z; }";
    let (output, _) = valid(source, options(Stage::Compute));
    assert_eq!(output.reflection.workgroup_size, Some([8, 4, 2]));
    assert!(output.wgsl.contains("@compute @workgroup_size(8, 4, 2)"));
    let call = "main_1(a.xy, vec3<i32>(b), c, d);";
    assert!(output.wgsl.contains(call), "{}", output.wgsl);
}

#[test]
fn a_wrong_compute_shader_is_an_error() {
    let body = "(uint3 id : SV_DispatchThreadID) { }";
    for (source, message) in [
        (format!("void main{body}"), "needs `[numthreads(x, y, z)]`"),
        (format!("[numthreads(0, 1, 1)] void main{body}"), "needs 3 sizes from 1"),
        (format!("[numthreads(1024, 2, 1)] void main{body}"), "a product up to 1024"),
        (
            "[numthreads(1, 1, 1)] void main(float2 uv : TEXCOORD0) { }".to_string(),
            "is not an input of a compute shader",
        ),
        (
            "RWTexture2D<uint> t; [numthreads(1, 1, 1)] void main() { InterlockedAdd(t[uint2(0, 0)], 1); }".to_string(),
            "WGSL has no atomic operations on textures",
        ),
        (
            "[numthreads(1, 1, 1)] void main() { uint x = 0; InterlockedAdd(x, 1); }".to_string(),
            "needs a `groupshared` variable or an RW buffer",
        ),
        (
            "StructuredBuffer<float> b; [numthreads(1, 1, 1)] void main() { b[0] = 1; }".to_string(),
            "`b` is a resource and cannot be written",
        ),
        (
            "struct S { float16_t h; }; StructuredBuffer<S> b; [numthreads(1, 1, 1)] void main() { b[0]; }".to_string(),
            "16-bit and 64-bit values in buffers are not supported",
        ),
    ] {
        let error = error(&source, Stage::Compute);
        assert!(error.contains(message), "{source}: {error}");
    }
    let source =
        "RWBuffer<uint> o; float4 main(uint i : SV_VertexID) : SV_Position { o[0] = i; return 0; }";
    let error = error(source, Stage::Vertex);
    assert!(
        error.contains("`o` is writable, which WebGPU does not allow in a vertex shader"),
        "{error}"
    );
}

#[test]
fn an_operand_keeps_its_value_when_shared_memory_changes() {
    let output = compute(
        "RWStructuredBuffer<uint> b; groupshared uint n;",
        "uint x = b[0] + (b[0] = 5); uint y = n; GroupMemoryBarrierWithGroupSync(); b[1] = x + y + n;",
    );
    let wgsl = &output.wgsl;
    let read = wgsl.find(": u32 = select(u32(), b[0i]").expect("the read");
    let store = wgsl.find("b[0i] = 5u;").expect("the store");
    assert!(read < store, "{wgsl}");
    let (y, barrier) = (
        wgsl.find("let y: u32 = n;"),
        wgsl.find("workgroupBarrier();"),
    );
    assert!(y.is_some() && y < barrier, "{wgsl}");
}

// In a struct, the id of the workgroup is not uniform for Tint and Chrome.
#[test]
fn a_compute_shader_has_a_parameter_for_each_input() {
    let source = "RWStructuredBuffer<uint> id;
        struct In { uint3 group : SV_GroupID; uint2 id : SV_DispatchThreadID; };
        [numthreads(4, 1, 1)] void main(In v, uint3 again : SV_GroupID, uint index : SV_GroupIndex)
        { if (v.group.x < 2) { GroupMemoryBarrierWithGroupSync(); } id[index] = v.id.y + again.z; }";
    let (output, _) = valid(source, options(Stage::Compute));
    let text = "fn main(@builtin(workgroup_id) group: vec3<u32>, \
        @builtin(global_invocation_id) id_1: vec3<u32>, @builtin(local_invocation_index) index: u32) {
    main_1(In(group, id_1.xy), group, index);";
    assert!(output.wgsl.contains(text), "{}", output.wgsl);
    let names: Vec<&str> = output.reflection.inputs.iter().map(|i| &*i.name).collect();
    assert_eq!(names, ["group", "id", "index"]);
}

#[test]
fn the_interface_follows_the_semantics_and_modifiers() {
    let source = "struct V { float3x2 m : M; noperspective float2 a : A; centroid float b : B; sample float c : C; uint d : D; float4 p : SV_Position; };
        float2 main(V v, uint i : SV_SampleIndex, bool f : SV_IsFrontFace, inout uint mask : SV_Coverage, out float depth : SV_DepthLessEqual) : SV_Target1
        { depth = v.p.w; mask &= i; return v.m[2] + v.a + v.b + v.c + v.d * f; }";
    let (output, _) = valid(source, options(Stage::Fragment));
    for text in [
        "@location(0) m_0: vec3<f32>,",
        "@location(1) m_1: vec3<f32>,",
        "@location(2) @interpolate(linear) a: vec2<f32>,",
        "@location(3) @interpolate(perspective, centroid) b: f32,",
        "@location(4) @interpolate(perspective, sample) c: f32,",
        "@location(5) @interpolate(flat) d: u32,",
        "vec4<f32>(input.p.xyz, 1.0f / input.p.w)",
        "transpose(mat2x3<f32>(input.m_0, input.m_1))",
        "@builtin(sample_index) i: u32,",
        "@builtin(sample_mask) mask: u32,",
        "@builtin(frag_depth) depth: f32,",
        "@location(1) result: vec4<f32>,",
        "output.result = vec4<f32>(result, 0.0f, 1.0f);",
    ] {
        assert!(
            output.wgsl.contains(text),
            "no `{text}` in\n{}",
            output.wgsl
        );
    }
}

#[test]
fn two_semantics_do_not_share_a_location() {
    let source = "void main(float4 v : POSITION, out float4 p : POSITION, out float4 c : COLOR0, out float4 t : TEXCOORD8) { p = c = t = v; }";
    let places = |locations| {
        let options = Options {
            dialect: Dialect::d3d9_legacy(),
            locations,
            ..options(Stage::Vertex)
        };
        let (output, _) = valid(source, options);
        let outputs = output.reflection.outputs.iter();
        let found: Vec<_> = outputs
            .filter_map(|o| Some((o.semantic.clone(), o.location?)))
            .collect();
        (found, output.diagnostics.len())
    };
    let named = |c, t| vec![("COLOR0".to_string(), c), ("TEXCOORD8".to_string(), t)];
    let (found, warnings) = places(Vec::new());
    assert_eq!(found, named(0, 8));
    assert_eq!(warnings, 1);
    assert_eq!(places(vec![("COLOR".to_string(), 3)]), (named(3, 8), 0));
}

#[test]
fn a_pixel_shader_can_leave_out_the_last_values() {
    let shared =
        "float4 p : SV_Position; float3 w : WORLDPOS; float4 c : COLOR0; float2 uv : TEXCOORD0;";
    let source = format!(
        "struct Out {{ {shared} float3 fog : TEXCOORD1; }}; struct In {{ {shared} }};
        Out vs(float4 v : POSITION) {{ Out o = (Out)0; o.p = v; return o; }}
        float4 ps(In i) : SV_Target {{ return i.uv.x + i.c; }}"
    );
    let entry = |name: &str, stage| Options {
        entry_point: name.to_string(),
        ..options(stage)
    };
    let (vs, _) = valid(&source, entry("vs", Stage::Vertex));
    let (ps, _) = valid(&source, entry("ps", Stage::Fragment));
    let locations = |values: &[wgslift::reflection::IoBinding]| -> Vec<_> {
        let mut values: Vec<_> = values
            .iter()
            .map(|v| (v.semantic.clone(), v.location))
            .collect();
        values.retain(|(_, location)| location.is_some());
        values
    };
    let outputs = locations(&vs.reflection.outputs);
    assert_eq!(outputs[..3], locations(&ps.reflection.inputs)[..]);
    assert_eq!(outputs[3], ("TEXCOORD1".to_string(), Some(3)));
}

#[test]
fn a_point_size_does_not_move_the_values_after_it() {
    let source = |position: &str| {
        format!(
            "struct V {{ float4 p : {position}; float2 a : A; float s : PSIZE; float3 n : NORMAL; }};
             V vs(float4 p : POSITION) {{ V v; v.p = p; v.a = p.xy; v.s = 1; v.n = p.xyz; return v; }}
             float4 ps(V v) : COLOR {{ return float4(v.n, v.a.x); }}
             float4 size(V v) : COLOR {{ return v.s; }}"
        )
    };
    for (dialect, position, count) in [
        (Dialect::d3d9_legacy(), "POSITION", 2),
        (Dialect::d3d11(), "SV_Position", 3),
        (Dialect::modern(), "SV_Position", 3),
    ] {
        let entry = |name: &str, stage| Options {
            entry_point: name.to_string(),
            dialect: dialect.clone(),
            ..options(stage)
        };
        let source = source(position).replace(
            "COLOR",
            match dialect.constant_buffers {
                true => "SV_Target",
                false => "COLOR",
            },
        );
        let (vs, _) = valid(&source, entry("vs", Stage::Vertex));
        let (ps, _) = valid(&source, entry("ps", Stage::Fragment));
        let locations = |values: &[wgslift::reflection::IoBinding]| -> Vec<_> {
            let located = values.iter().filter(|v| v.location.is_some());
            located.map(|v| (v.semantic.clone(), v.location)).collect()
        };
        let outputs = locations(&vs.reflection.outputs);
        assert_eq!(outputs, locations(&ps.reflection.inputs));
        assert_eq!(outputs.len(), count);
        // As in ps_3_0, where only an unused one compiles.
        let read = translate("t.hlsl", &source, entry("size", Stage::Fragment));
        assert_eq!(read.is_ok(), dialect.constant_buffers);
    }
}

#[test]
fn two_stages_can_share_the_list_of_locations() {
    let shared = "float4 p : SV_Position; float2 a : A; float2 b : B;";
    let source = format!(
        "struct Out {{ {shared} float2 c : C; }}; struct In {{ {shared} }};
         Out vs(float3 p : POSITION) {{ Out o = (Out)0; o.p.xyz = p; return o; }}
         float4 ps(In i) : SV_Target {{ return float4(i.a, i.b); }}"
    );
    let entry = |name: &str, stage| Options {
        entry_point: name.to_string(),
        locations: vec![("C".to_string(), 0)],
        ..options(stage)
    };
    let (vs, _) = valid(&source, entry("vs", Stage::Vertex));
    let (ps, _) = valid(&source, entry("ps", Stage::Fragment));
    let locations = |values: &[wgslift::reflection::IoBinding]| -> Vec<u32> {
        values.iter().filter_map(|v| v.location).collect()
    };
    assert_eq!(locations(&vs.reflection.outputs), [1, 2, 0]);
    assert_eq!(locations(&ps.reflection.inputs), [1, 2]);
    // The attributes and the color targets have numbers of their own.
    assert_eq!(locations(&vs.reflection.inputs), [0]);
    assert_eq!(locations(&ps.reflection.outputs), [0]);
}

#[test]
fn a_precise_position_is_invariant() {
    let member = "struct V { precise float4 p : SV_Position; precise float4 t : TEXCOORD0; };
        V main(float4 p : POSITION) { V v; v.p = v.t = p; return v; }";
    let parameter = "void main(float4 p : POSITION, out precise float4 o : SV_Position) { o = p; }";
    let result = "precise float4 main(float4 p : POSITION) : SV_Position { return p; }";
    for source in [member, parameter, result] {
        let (output, _) = valid(source, options(Stage::Vertex));
        let count = output.wgsl.matches("@invariant").count();
        assert_eq!(count, 1, "{}", output.wgsl);
        assert!(output.wgsl.contains("@invariant @builtin(position)"));
    }
    let source = "struct V { precise float4 p : SV_Position; };
        float4 main(V v) : SV_Target { return v.p; }";
    let (output, _) = valid(source, options(Stage::Fragment));
    assert!(!output.wgsl.contains("@invariant"), "{}", output.wgsl);
}

#[test]
fn the_host_can_set_the_locations() {
    let source = "float4 main(float3 n : NORMAL, float2 uv : TEXCOORD1, float4 t : TANGENT0) : SV_Target { return n.xyzz + uv.x + t; }";
    let options = Options {
        locations: vec![("normal".to_string(), 7), ("TANGENT".to_string(), 2)],
        ..options(Stage::Fragment)
    };
    let (output, _) = valid(source, options);
    let inputs = output.reflection.inputs.iter();
    let locations: Vec<_> = inputs.map(|i| (i.semantic.as_str(), i.location)).collect();
    assert_eq!(
        locations,
        [
            ("NORMAL", Some(7)),
            ("TEXCOORD1", Some(0)),
            ("TANGENT0", Some(2))
        ]
    );
}

#[test]
fn uniform_and_resource_parameters_of_the_entry_point_are_globals() {
    let source = "float4 main(float2 uv : TEXCOORD0, uniform float4 k, Texture2D t : register(t2), SamplerState s) : SV_Target
        { return t.Sample(s, uv) * k; }";
    let (output, _) = valid(source, options(Stage::Fragment));
    let names: Vec<&str> = output
        .reflection
        .bindings
        .iter()
        .map(|b| b.name.as_str())
        .collect();
    assert_eq!(names, ["$Globals", "t", "s"]);
    assert_eq!(output.reflection.inputs.len(), 1);
}

#[test]
fn a_struct_converts_to_one_with_the_same_scalars() {
    let source = "struct A { float4 p : SV_Position; float2 uv : TEXCOORD; };
        struct B { float4 q : SV_Position; float x : X; float y : Y; };
        float get(B b) { return b.y; }
        B main(A a) { B b = a; b.x = get(a); return a; }";
    valid(source, options(Stage::Vertex));
    let error = error(
        "struct A { float4 a; }; struct B { int4 b; }; float4 main(A a : A) : SV_Target { B b = a; return b.b; }",
        Stage::Fragment,
    );
    assert!(error.contains("cannot convert"), "{error}");
}

#[test]
fn a_divisor_can_have_a_constant_zero() {
    let globals = "StructuredBuffer<int> a; RWStructuredBuffer<int4> r;";
    let body = "int2 d = int2(a[2], 0); uint3 u = uint3(a[1], uint2(1 - 1, 1));
        r[0] = int4(int2(a[0], 5) / int2(a[1], 0), int2(a[0], 5) % d);
        r[1] = (uint3(a[0], 5, 3) / u).xyzx;";
    for dialect in [Dialect::d3d9_legacy(), Dialect::d3d11(), Dialect::modern()] {
        let source = format!("{globals} [numthreads(1, 1, 1)] void main() {{ {body} }}");
        let options = Options {
            dialect,
            ..options(Stage::Compute)
        };
        valid(&source, options);
    }
}

#[test]
fn an_unsigned_division_by_zero_gives_all_ones() {
    let buffers = "RWStructuredBuffer<uint> o;";
    for (value, wgsl) in [
        ("g / id.x", "select(g / v, 4294967295u, v == 0u)"),
        ("(id % id.y).z", "id % v"),
        ("g / 7", "g / 7u"),
    ] {
        let wgsl_text = compute(buffers, &format!("uint x = {value}; o[g] = x;")).wgsl;
        assert!(wgsl_text.contains(wgsl), "{value}\n{wgsl_text}");
        assert_eq!(wgsl_text.contains("4294967295u"), value != "g / 7");
    }
}

#[test]
fn functions_of_the_other_stages_do_not_matter() {
    let geometry = "struct V { float4 p : SV_Position; };
        [maxvertexcount(3)] void gs(triangle V v[3], inout TriangleStream<V> o) { o.Append(v[0]); }
        float corner(InputPatch<V, 3> patch) { return patch[0].p.x; }
        V main(uint i : SV_VertexID) { V v; v.p = i; return v; }";
    valid(geometry, options(Stage::Vertex));
    let message = error(
        "struct V { float4 p : SV_Position; };
        [maxvertexcount(3)] void main(triangle V v[3], inout TriangleStream<V> o) {}",
        Stage::Vertex,
    );
    assert!(
        message.contains("no geometry and tessellation shaders"),
        "{message}"
    );
}

#[test]
fn direct3d_9_samplers_are_parameters_and_arrays() {
    let source = "sampler2D a; sampler sky; sampler2D many[3]; sampler any[2];
        float4 read(sampler2D t, float2 uv) { return tex2D(t, uv); }
        float4 cube(samplerCUBE t, float3 d) { return texCUBE(t, d); }
        float4 last(sampler2D t[3], float2 uv) { return tex2D(t[2], uv); }
        float4 main(float3 p : TEXCOORD0) : COLOR0 {
            float4 c = read(a, p.xy) + cube(sky, p) + texCUBE(any[1], p) + last(many, p.xy);
            for (int i = 0; i < 3; i++) c += tex2D(many[i], p.xy);
            return c;
        }";
    let (output, _) = valid(source, d3d9());
    let wgsl = &output.wgsl;
    for text in [
        "var many_1_texture: texture_2d<f32>;",
        "var any_1_texture: texture_cube<f32>;",
        "return textureSample(sky_texture, sky_sampler, d);",
        "return textureSample(many_2_texture, many_2_sampler, uv);",
    ] {
        assert!(wgsl.contains(text), "{text}\n{wgsl}");
    }
    assert!(!wgsl.contains("var any_0_"), "{wgsl}");
}

#[test]
fn a_direct3d_9_sampler_has_one_dimension() {
    let error = |body: &str| {
        let source = format!(
            "sampler s; sampler2D flat; float4 f(samplerCUBE t, float3 d) {{ return texCUBE(t, d); }}
            float4 main(float3 p : TEXCOORD0) : COLOR0 {{ return {body}; }}"
        );
        match translate("test.hlsl", &source, d3d9()) {
            Ok(output) => panic!("no error for {body}\n{}", output.wgsl),
            Err(failed) => failed.to_string(),
        }
    };
    for (body, message) in [
        (
            "tex2D(s, p.xy) + texCUBE(s, p)",
            "`s` is used as a sampler2D and as a samplerCUBE",
        ),
        ("tex2D(s, p.xy) + f(s, p)", "`s` is used as a"),
        ("texCUBE(flat, p)", "must be a samplerCUBE, not sampler2D"),
        ("f(flat, p)", "cannot convert sampler2D to samplerCUBE"),
    ] {
        let found = error(body);
        assert!(found.contains(message), "{body}: {found}");
    }
}

#[test]
fn a_sampler_parameter_can_be_a_sampler_state() {
    let source = "sampler old; Texture2D t;
        float4 f(sampler x, float2 uv) { return t.Sample(x, uv); }
        float4 main(float2 uv : TEXCOORD0) : SV_Target { return f(old, uv); }";
    let (output, _) = valid(source, options(Stage::Fragment));
    assert!(output.wgsl.contains("textureSample(t, old, uv)"));
}

#[test]
fn a_buffer_parameter_can_have_atomic_operations() {
    let output = compute(
        "RWStructuredBuffer<uint> u; void f(RWStructuredBuffer<uint> x) { InterlockedAdd(x[0], 1); x[1] = 2; }",
        "f(u);",
    );
    for text in ["atomicAdd(&u[0", "atomicStore(&u[1"] {
        assert!(output.wgsl.contains(text), "{}", output.wgsl);
    }
}

#[test]
fn a_constant_index_can_be_far_outside_of_a_buffer() {
    for index in ["-1", "0xFFFFFFFF", "0x7FFFFFFE", "K"] {
        let wgsl = compute(
            "RWStructuredBuffer<float> u; static const int K = -5;",
            &format!("u[{index}] = u[{index}] + 1;"),
        )
        .wgsl;
        assert!(wgsl.contains(" < arrayLength(&u) {"), "{wgsl}");
    }
}

#[test]
fn modern_warns_when_the_order_of_an_atomic_matters() {
    for (call, count) in [
        ("InterlockedAdd(b[i], i++, old);", 1),
        ("InterlockedAdd(b[next(1)], next(2), old);", 1),
        ("w.InterlockedAdd(i * 4, i++ + 5);", 1),
        ("InterlockedAdd(b[i], i, i);", 0),
        ("InterlockedAdd(b[i++], 5, old);", 0),
    ] {
        let source = format!(
            "RWStructuredBuffer<uint> b; RWByteAddressBuffer w; static uint n;
             uint next(uint k) {{ n += k; return n; }}
             [numthreads(1, 1, 1)] void main(uint i : SV_GroupIndex) {{ uint old; {call} }}"
        );
        for (dialect, count) in [(Dialect::modern(), count), (Dialect::d3d11(), 0)] {
            let options = Options {
                dialect,
                ..options(Stage::Compute)
            };
            let diagnostics = valid(&source, options).0.diagnostics;
            assert_eq!(diagnostics.len(), count, "{call} {diagnostics:?}");
        }
    }
}

#[test]
fn the_dialect_decides_the_order_of_the_indexes() {
    let globals = "Texture2D t[2]; RWStructuredBuffer<uint> b[2]; RWStructuredBuffer<float4> o;";
    let body = "uint i = id.x; o[0] = t[i][uint2(i++, 0)]; i = id.y; o[1] = b[i][i++];";
    let source = format!(
        "{globals} [numthreads(1, 1, 1)] void main(uint3 id : SV_DispatchThreadID) {{ {body} }}"
    );
    let options = Options {
        dialect: Dialect::modern(),
        ..options(Stage::Compute)
    };
    let modern = valid(&source, options).0.wgsl;
    assert!(modern.contains("t_at(v_1, vec2<u32>(v, 0u))"), "{modern}");
    assert!(modern.contains("b_at(v_3, v_2)"), "{modern}");
    let fxc = compute(globals, body).wgsl;
    assert!(fxc.contains("t_at(v_1, vec2<u32>(v, 0u))"), "{fxc}");
    assert!(fxc.contains("b_at(i, v_2)"), "{fxc}");
}

#[test]
fn a_non_uniform_index_keeps_the_mip_level() {
    let count = |output: &Output, text: &str| output.wgsl.matches(text).count();
    let resources = "Texture2D t[2]; Texture2D u;";
    let output = pixel(
        resources,
        "t[NonUniformResourceIndex(i.x)].Sample(s, uv.xy) + u.Sample(s, uv.xy)
            + t[i.x].SampleBias(s, uv.xy, uv.z) + t[1].Sample(s, uv.xy)",
    );
    assert_eq!(count(&output, "textureSampleGrad(t"), 4, "{}", output.wgsl);
    assert_eq!(count(&output, "textureSample("), 2, "{}", output.wgsl);
    assert_eq!(count(&output, "exp2("), 1, "{}", output.wgsl);
    assert!(output.diagnostics.is_empty());
    let output = pixel(
        "Texture2D t[2]; struct M { Texture2D a; }; SamplerState f[2];
            M get(uint k) { M m; m.a = t[k]; return m; }",
        "get(NonUniformResourceIndex(i.x)).a.Sample(s, uv.xy)
            + t[1].SampleBias(f[NonUniformResourceIndex(i.x)], uv.xy, uv.z)",
    );
    assert_eq!(count(&output, "textureSampleGrad(t"), 4, "{}", output.wgsl);
    let output = pixel(resources, "t[i.x].Sample(s, uv.xy)");
    assert_eq!(count(&output, "textureSample(t"), 2, "{}", output.wgsl);
    let value = "t[NonUniformResourceIndex(i.x)].SampleCmp(c, uv.xy, uv.z)";
    let output = pixel("Texture2D<float> t[2];", value);
    let warning = output.diagnostics[0].to_owned();
    assert!(
        warning.message.contains("SampleCmpLevelZero"),
        "{warning:?}"
    );
}
