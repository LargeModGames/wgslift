use super::*;
use reflection::{BindingKind, Member, Register};

fn d3d9<'a>() -> Options<'a> {
    Options {
        dialect: Dialect::d3d9_legacy(),
        ..Options::default()
    }
}

/// The uniforms outside a `cbuffer`.
fn uniforms(reflection: &Reflection) -> &[Member] {
    let members = reflection.bindings.iter().find_map(|b| match &b.kind {
        BindingKind::UniformBuffer { members, .. } => Some(members.as_slice()),
        _ => None,
    });
    members.unwrap_or_default()
}

fn translate_ok(source: &str, options: Options<'_>) -> Output {
    let output = translate("test.hlsl", source, options).unwrap_or_else(|f| panic!("{f}"));
    let module = naga::front::wgsl::parse_str(&output.wgsl)
        .unwrap_or_else(|e| panic!("{}\n{}", e.emit_to_string(&output.wgsl), output.wgsl));
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default() | naga::valid::Capabilities::SHADER_FLOAT16_IN_FLOAT32,
    )
    .validate(&module)
    .unwrap_or_else(|e| panic!("{}\n{}", e.emit_to_string(&output.wgsl), output.wgsl));
    output
}

#[test]
fn the_reflection_names_a_renamed_entry_point() {
    let output = translate_ok(
        "float4 filter(float2 uv : TEXCOORD0) : COLOR0 { return uv.xyxy; }",
        Options {
            entry_point: "filter".to_string(),
            ..d3d9()
        },
    );
    assert_eq!(output.reflection.entry_point, "filter_");
    assert!(output.wgsl.contains("fn filter_("), "{}", output.wgsl);
}

#[test]
fn a_loop_limit_bounds_every_loop_with_one_budget() {
    let source = "float4 main(float2 uv : TEXCOORD0) : COLOR0 {
        float a = 0;
        for (int i = 0; i < 10; i++) { while (uv.x < 2) { a += 1; } }
        do { a -= 1; } while (a > 0);
        return a;
    }";
    let output = translate_ok(
        source,
        Options {
            loop_limit: Some(5000),
            ..d3d9()
        },
    );
    let wgsl = &output.wgsl;
    assert!(wgsl.contains("var<private> loop_budget: u32;"), "{wgsl}");
    assert!(wgsl.contains("loop_budget = 5000u;"), "{wgsl}");
    assert_eq!(
        wgsl.matches("if loop_budget == 0u { break; }").count(),
        3,
        "{wgsl}"
    );
}

#[test]
fn a_loop_with_a_barrier_has_a_budget_that_stays_uniform() {
    let source = "groupshared uint v[8]; RWStructuredBuffer<uint> o;
    void pass(uint i, uint r) {
        GroupMemoryBarrierWithGroupSync();
        for (uint k = 0; k < i; k++) { v[i] += r; }
    }
    void passes(uint i) { for (uint r = 1; r < 8; r *= 2) { pass(i, r); } }
    [numthreads(8, 1, 1)] void main(uint i : SV_GroupIndex) { passes(i); o[i] = v[i]; }";
    let options = Options {
        loop_limit: Some(50),
        stage: Stage::Compute,
        ..Options::default()
    };
    let wgsl = translate_ok(source, options).wgsl;
    for text in [
        "fn pass_(i: u32, r: u32, barrier_budget: ptr<function, u32>) {",
        "if loop_budget == 0u { break; }",
        "fn passes(i: u32, barrier_budget: ptr<function, u32>) {",
        "if *barrier_budget == 0u { break; }",
        "pass_(i, r, barrier_budget);",
        "var barrier_budget = 50u;",
        "&barrier_budget);",
    ] {
        assert_eq!(wgsl.matches(text).count(), 1, "{text}: {wgsl}");
    }
}

#[test]
fn without_a_loop_limit_no_budget_is_printed() {
    let output = translate_ok(
        "float4 main(float2 uv : TEXCOORD0) : COLOR0 { float a = 0; while (a < 3) { a += 1; } return a; }",
        d3d9(),
    );
    assert!(!output.wgsl.contains("loop_budget"), "{}", output.wgsl);
}

#[test]
fn an_entry_point_with_an_unknown_type_is_not_missing() {
    let source = "flaot4 main(float2 uv : TEXCOORD0) : SV_Target { return 0; }";
    let failed = translate("t.hlsl", source, Options::default()).unwrap_err();
    // `Debug` is what `unwrap` prints.
    assert_eq!(
        format!("{failed:?}"),
        "t.hlsl:1:1: error: unknown type `flaot4`\n"
    );
}

#[test]
fn legacy_products_print_valid_wgsl() {
    let source = "float q1; float2 v; float3x2 m;
    static const float2 k = float2(0, -1);
    float4 main(float2 uv : TEXCOORD0) : COLOR0 {
        float2x2 r = float2x2(q1, uv, q1) * q1;
        float3 n = normalize(float3(uv / q1, q1));
        return float4(mul(m, v).xy / k + mul(r, v) + mul(v, r) + uv * q1 / v, dot(n, q1), n.x);
    }";
    let output = translate_ok(source, d3d9());
    assert!(output.wgsl.contains("select("), "{}", output.wgsl);
}

#[test]
fn a_constant_legacy_product_that_overflows_still_folds() {
    let source = "static const float c = 1e20, d = 1e20;
    static const float e = c * d;
    float4 main(float2 uv : TEXCOORD0) : COLOR0 {
        return float4(c * d * 2, e * 2, uv);
    }";
    translate_ok(source, d3d9());
}

#[test]
fn a_signed_shift_by_an_unsigned_amount_keeps_the_sign() {
    let output = translate_ok(
        "float4 main(float2 uv : TEXCOORD0) : COLOR0 { int x = uv.x; int y = x >> 1u; return y; }",
        d3d9(),
    );
    assert!(
        output.wgsl.contains("i32(x >> 1u)") || output.wgsl.contains("= x >> 1u;"),
        "{}",
        output.wgsl
    );
}

#[test]
fn an_unsigned_literal_keeps_its_bits_as_an_int() {
    let output = translate_ok(
        "float4 main(float2 uv : TEXCOORD0) : COLOR0 {
            int m = 0xFFFFFFFF;
            return float4(m, 0, uv);
        }",
        d3d9(),
    );
    assert!(output.wgsl.contains("let m: i32 = -1i;"), "{}", output.wgsl);
}

#[test]
fn a_ternary_on_a_matrix_prints_valid_wgsl() {
    translate_ok(
        "float2x2 a; float2x2 b;
        float4 main(float2 uv : TEXCOORD0) : COLOR0 {
            float2x2 m = uv.x > 0 ? a : b;
            return float4(mul(m, uv), 0, 1);
        }",
        d3d9(),
    );
}

#[test]
fn a_constant_sizes_arrays_in_structs_typedefs_and_parameters() {
    translate_ok(
        "static const int N = 2;
        struct S { float a[N]; };
        typedef float Pair[N];
        float first(float v[N]) { return v[0]; }
        float4 main(float2 uv : TEXCOORD0) : COLOR0 {
            S s; s.a[0] = uv.x; s.a[1] = uv.y;
            Pair p = s.a;
            return first(p);
        }",
        d3d9(),
    );
}

#[test]
fn a_constant_with_arithmetic_or_a_sign_is_a_constant_integer() {
    translate_ok(
        "static const int N = 1 + 1; static const int K = -1;
        float4 main(float2 uv : TEXCOORD0) : COLOR0 {
            float a[N]; a[0] = uv.x; a[1] = uv.y;
            int i = uv.x;
            switch (i) { case K: return a[0]; default: return a[1]; }
        }",
        d3d9(),
    );
}

#[test]
fn constants_that_name_each_other_are_an_error() {
    let source = "static const int A = B; static const int B = A;
    float4 main(float2 uv : TEXCOORD0) : COLOR0 { float a[A]; a[0] = uv.x; return a[0]; }";
    assert!(translate("test.hlsl", source, d3d9()).is_err());
}

#[test]
fn a_case_that_ends_in_a_block_with_a_break_does_not_fall_through() {
    translate_ok(
        "float4 main(float2 uv : TEXCOORD0) : COLOR0 {
            float r = 0; int i = uv.x;
            switch (i) { case 0: { r = 1; break; } default: r = 2; break; }
            return r;
        }",
        d3d9(),
    );
}

#[test]
fn a_written_local_does_not_change_a_global_with_its_name() {
    let output = translate_ok(
        "float scale; static const float k = 2;
        float get() { return scale * k; }
        float4 main(float2 uv : TEXCOORD0) : COLOR0 {
            float scale = uv.x; scale += 1;
            float k = uv.y; k *= 2;
            return scale + k + get();
        }",
        d3d9(),
    );
    let members = uniforms(&output.reflection);
    assert!(members.iter().any(|u| u.name == "scale"), "{}", output.wgsl);
}

#[test]
fn a_write_after_the_block_of_a_local_still_writes_the_global() {
    let output = translate_ok(
        "float scale;
        float4 main(float2 uv : TEXCOORD0) : COLOR0 {
            { float scale = uv.x; scale += 1; }
            scale += 1;
            return scale;
        }",
        d3d9(),
    );
    assert!(
        output.wgsl.contains("private> scale: f32;"),
        "{}",
        output.wgsl
    );
}

#[test]
fn a_written_global_starts_with_the_value_of_the_host_when_it_is_read_first() {
    let has_uniform = |body: &str| {
        let source = format!(
            "float4 q; void set() {{ q = 1; }} float add() {{ q.y += 1; return q.x; }}
            float4 main(float2 uv : TEXCOORD0) : COLOR0 {{ {body} return q; }}"
        );
        let output = translate_ok(&source, d3d9());
        !uniforms(&output.reflection).is_empty()
    };
    assert!(has_uniform("q.x += uv.x;"));
    assert!(has_uniform("q.x = uv.x;"));
    assert!(has_uniform("q = add();"));
    assert!(has_uniform("if (uv.x > 0.5) q = 1;"));
    assert!(has_uniform(
        "for (int i = 0; i < 3; i++) { if (i > uv.x) break; q = 1; }"
    ));
    assert!(!has_uniform("float a = uv.x; q = a; q.x += add();"));
    assert!(!has_uniform(
        "if (uv.x > 0.5) { q.xy = uv; q.w = q.x; q.z = 1; } else set(), q = 1;"
    ));
    assert!(!has_uniform(
        "do { q.xz = uv; if (q.x > 1) break; } while (uv.y > 1); q.yw = q.zx;"
    ));
}

#[test]
fn a_global_that_a_function_overwrites_first_is_no_uniform() {
    let has_uniform = |functions: &str, body: &str| {
        let source = format!(
            "float4 q; {functions}
            float4 main(float2 uv : TEXCOORD0) : COLOR0 {{ {body} return q; }}"
        );
        let output = translate_ok(&source, d3d9());
        !uniforms(&output.reflection).is_empty()
    };
    let set = "void set(float a) { q = a; }";
    assert!(!has_uniform(set, "set(uv.x);"));
    assert!(has_uniform(set, "if (uv.x > 0) set(1);"));
    assert!(has_uniform(set, "set(q.x);"));
    let early = "float early(float a) { if (a > 0) { q = 1; return 2; } return a; }";
    assert!(has_uniform(early, "early(uv.x);"));
    let both = "float both(float a) { if (a > 0) { q = 1; return 2; } q = a; return a; }";
    assert!(!has_uniform(both, "float b = both(uv.x);"));
    assert!(!has_uniform(both, "q.x += both(uv.x);"));
    assert!(has_uniform(both, "q.x = q.x + both(uv.x);"));
    let parts = "void yzw(float a) { q.yzw = q.x + a; } void all(float a) { q.x = a; yzw(a); }";
    assert!(!has_uniform(parts, "all(uv.x);"));
    assert!(has_uniform(parts, "yzw(uv.x);"));
    let in_loop = "void some(float a) { for (int i = 0; i < 3; i++) { if (i > a) break; q = 1; } }";
    assert!(has_uniform(in_loop, "some(uv.x);"));
}

#[test]
fn a_vector_template_without_a_size_keeps_its_scalar_type() {
    let output = translate_ok(
        "float4 main(float2 uv : TEXCOORD0) : COLOR0 { vector<int> v = int4(uv.x, 1, 2, 3); return v; }",
        d3d9(),
    );
    assert!(output.wgsl.contains("let v: vec4<i32>"), "{}", output.wgsl);
}

#[test]
fn a_matrix_template_of_ints_is_a_matrix_of_ints() {
    let output = translate_ok(
        "float4 main(float2 uv : TEXCOORD0) : COLOR0 { matrix<int> m = uv.x; return m[1]; }",
        d3d9(),
    );
    assert!(
        output.wgsl.contains("array<vec4<i32>, 4>"),
        "{}",
        output.wgsl
    );
}

#[test]
fn non_finite_constant_vectors_print_valid_wgsl() {
    for expr in [
        "log(float2(0.0, 1.0))",
        "float2(1.0, 2.0) / float2(0.0, 0.0)",
        "normalize(float2(0.0, 0.0))",
        "float2(1e30, 1.0) * float2(1e30, 1.0)",
    ] {
        let source =
            format!("float4 main(float2 uv : TEXCOORD0) : COLOR0 {{ return float4({expr}, uv); }}");
        for dialect in [Dialect::d3d9_legacy(), {
            let mut d = Dialect::d3d9_legacy();
            d.legacy_multiply = false;
            d
        }] {
            translate_ok(
                &source,
                Options {
                    dialect,
                    ..Default::default()
                },
            );
        }
    }
}

#[test]
fn a_wrong_use_of_a_sampler_is_a_clear_error() {
    for source in [
        "sampler2D s[2]; float4 main(float2 uv : TEXCOORD0) : COLOR0 { return s[0] == s[1] ? 1 : 0; }",
        "float4 f(sampler2D p[2], float2 uv) { return 0; }
        float4 main(float2 uv : TEXCOORD0) : COLOR0 { return f(0, uv); }",
    ] {
        let error = translate("test.hlsl", source, d3d9())
            .err()
            .unwrap_or_else(|| panic!("no error for {source}"))
            .to_string();
        assert!(error.contains("sampler"), "{error}");
    }
}

#[test]
fn an_entry_value_without_a_semantic_is_an_error() {
    for (source, message) in [
        (
            "float4 main(float2 uv : TEXCOORD0) { return uv.xyxy; }",
            "the return value of the entry point has no semantic",
        ),
        (
            "float4 main(float2 uv) : COLOR0 { return uv.xyxy; }",
            "`uv` of the entry point has no semantic",
        ),
        (
            "struct O { float4 c; }; O main(float2 uv : TEXCOORD0) { O o; o.c = uv.xyxy; return o; }",
            "`c` of the entry point has no semantic",
        ),
        (
            "float4 main(float2 uv : TEXCOORD0, out float s : SV_StencilRef) : SV_Target0 { s = 0; return uv.xyxy; }",
            "SV_StencilRef has no equivalent in WebGPU",
        ),
        (
            "float4 main(float2 face : VFACE) : COLOR0 { return face.xyxy; }",
            "must be a scalar",
        ),
        (
            "float4 main(float i : SV_ViewportArrayIndex) : SV_Target { return i; }",
            "`i` with the semantic SV_ViewportArrayIndex has no equivalent in WebGPU",
        ),
        (
            "float4 main(float2 uv : TEXCOORD0, float i : SV_ClipDistance) : SV_Target0 { return i; }",
            "`i` with the semantic SV_ClipDistance has no equivalent in WebGPU",
        ),
    ] {
        let error = translate("test.hlsl", source, d3d9())
            .err()
            .unwrap_or_else(|| panic!("no error for {source}"))
            .to_string();
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn a_case_label_twice_or_out_of_range_is_an_error() {
    for (labels, message) in [
        (
            "case 1: r = 1; break; case 1: r = 2; break;",
            "the case label 1 appears twice",
        ),
        (
            "case 0: r = 1; break; case 0x100000000: r = 2; break;",
            "`0x100000000` does not fit in 32 bits",
        ),
        (
            "case 0xFFFFFFFF: r = 1; break; case -1: r = 2; break;",
            "appears twice",
        ),
        (
            "default: r = 1; break; case 2: default: r = 2; break;",
            "`default` appears twice",
        ),
    ] {
        let source = format!(
            "float4 main(float2 uv : TEXCOORD0) : COLOR0 {{
                float r = 0; int i = uv.x;
                switch (i) {{ {labels} }}
                return r;
            }}"
        );
        let error = translate("test.hlsl", &source, d3d9())
            .err()
            .unwrap_or_else(|| panic!("no error for {labels}"))
            .to_string();
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn an_overload_with_an_out_parameter_needs_a_place_and_converts_back() {
    translate_ok(
        "void f(out float x) { x = 1; }
        void f(float2 x) { }
        void g(out int2 v) { v = 1; }
        void g(out float v) { v = 2; }
        float4 main(float2 uv : TEXCOORD0) : COLOR0 {
            f(1.0);
            float2 c = 0; g(c);
            return c.xyxy;
        }",
        d3d9(),
    );
}

#[test]
fn recursion_is_an_error() {
    for source in [
        "float f(float x) { return x > 1 ? f(x - 1) : x; }
        float4 main(float2 uv : TEXCOORD0) : COLOR0 { return f(uv.x); }",
        "float g(float x);
        float f(float x) { return g(x); }
        float g(float x) { return f(x); }
        float4 main(float2 uv : TEXCOORD0) : COLOR0 { return f(uv.x); }",
    ] {
        let error = translate("test.hlsl", source, d3d9())
            .err()
            .unwrap_or_else(|| panic!("no error for {source}"))
            .to_string();
        assert!(error.contains("calls itself"), "{error}");
    }
}

#[test]
fn a_default_parameter_value_ignores_the_locals_of_the_caller() {
    let output = translate_ok(
        "static const float k = 2;
        float f(float x = k) { return x; }
        float4 main(float2 uv : TEXCOORD0) : COLOR0 { float k = uv.x; return f(); }",
        d3d9(),
    );
    assert!(
        output.wgsl.contains("const k: f32 = 2.0f;"),
        "{}",
        output.wgsl
    );
    assert!(output.wgsl.contains("vec4<f32>(f(k))"), "{}", output.wgsl);
}

#[test]
fn a_static_local_is_set_before_a_global_value_calls_its_function() {
    let output = translate_ok(
        "float u;
        float h() { static float s = u * 2; return s; }
        static float g = h();
        float4 main(float2 uv : TEXCOORD0) : COLOR0 { return g; }",
        d3d9(),
    );
    let wgsl = &output.wgsl;
    let (s, g) = (wgsl.find(" = uniforms.u * 2.0f"), wgsl.find(" = h();"));
    assert!(s.is_some() && g.is_some() && s < g, "{wgsl}");
}

#[test]
fn a_groupshared_global_is_a_clear_error() {
    let source = "groupshared float cache[64];
    float4 main(float2 uv : TEXCOORD0) : COLOR0 { return cache[0]; }";
    let error = translate("test.hlsl", source, d3d9())
        .expect_err("an error")
        .to_string();
    assert!(
        error.contains("`cache` is `groupshared`, which works only in a compute shader"),
        "{error}"
    );
}

#[test]
fn a_constant_integer_can_use_bit_logic_comparison_and_choice() {
    translate_ok(
        "static const int A = (6 & 3) | (1 ^ 0);
        static const int B = (A > 2 && true) ? ~0 + 3 : 9;
        static const int C = (int)(!0) + (bool)5;
        float4 main(float2 uv : TEXCOORD0) : COLOR0 {
            float a[A]; float b[B]; float c[C];
            a[0] = uv.x; b[0] = uv.y; c[0] = 1;
            return a[0] + b[0] + c[0];
        }",
        d3d9(),
    );
}

#[test]
fn sized_scalar_type_names_map_to_wgsl_types() {
    let output = translate_ok(
        "float4 main(float2 uv : TEXCOORD0) : COLOR0 {
            int32_t a = uv.x; uint32_t2 b = 1; float32_t c = 2; float16_t d = 3;
            min12int e = 4; int16_t f = 5; uint16_t g = 6; int64_t h = 7; float64_t i = 8;
            return a + b.x + c + d + e + f + g + h + i;
        }",
        d3d9(),
    );
    assert!(output.wgsl.contains("let b: vec2<u32>"), "{}", output.wgsl);
}

#[test]
fn a_predeclared_item_has_the_macros_of_the_dialect() {
    let decl = "float f() {\n#ifdef __HLSL_VERSION\nreturn 2;\n#else\nreturn 9;\n#endif\n}";
    for (dialect, value) in [
        (Dialect::d3d9_legacy(), "9.0f"),
        (Dialect::d3d11(), "9.0f"),
        (Dialect::modern(), "2.0f"),
    ] {
        let options = Options {
            predeclare: vec![("f".to_string(), decl.to_string())],
            dialect,
            ..Default::default()
        };
        let source = "float4 main() : COLOR0 { return f(); }";
        let wgsl = translate("test.hlsl", source, options)
            .expect("translates")
            .wgsl;
        assert!(wgsl.contains(&format!("return {value};")), "{wgsl}");
    }
}

#[test]
fn only_the_predeclared_items_that_the_source_uses_are_read() {
    let predeclare = [
        ("scale", "static const float scale = 3;"),
        ("f", "float f() { return scale; }"),
        ("broken", "float broken() { return missing; }"),
    ];
    let shader = |value: &str| {
        let options = Options {
            predeclare: predeclare
                .map(|(n, d)| (n.to_string(), d.to_string()))
                .into(),
            ..Options::default()
        };
        let source =
            format!("#define PASTE(a, b) a##b\nfloat4 main() : SV_Target {{ return {value}; }}");
        let plain = source.replace("#define PASTE(a, b) a##b\n", "");
        let source = if value.contains("PASTE") {
            source
        } else {
            plain
        };
        translate("test.hlsl", &source, options)
    };
    assert!(
        shader("f()")
            .unwrap()
            .wgsl
            .contains("const scale: f32 = 3.0f;")
    );
    assert!(!shader("1").unwrap().wgsl.contains("scale"));
    for value in ["broken()", "PASTE(bro, ken)()", "br\\\noken()"] {
        let error = shader(value).unwrap_err().to_string();
        assert!(error.contains("<predeclared broken>"), "{value}: {error}");
    }
}

#[test]
fn an_error_in_a_predeclared_item_names_its_own_file() {
    let source = "float4 main(float2 uv : TEXCOORD0) : COLOR0 { return f(); }";
    for (decl, line) in [
        ("float f() { return missing; }", "<predeclared f>:1:20"),
        ("float f() { return 1 +; }", "<predeclared f>:1:"),
    ] {
        let error = translate(
            "test.hlsl",
            source,
            Options {
                predeclare: vec![("f".to_string(), decl.to_string())],
                ..d3d9()
            },
        )
        .expect_err("an error")
        .to_string();
        assert!(error.contains(line), "{error}");
    }
}

#[test]
fn a_local_with_the_name_of_a_uniform_keeps_its_name() {
    let output = translate_ok(
        "float time;
        float4 main(float2 uv : TEXCOORD0) : COLOR0 { float t2 = time; { float time = uv.x * t2; return time; } }",
        d3d9(),
    );
    assert!(output.wgsl.contains("let time: f32 = "), "{}", output.wgsl);
    assert!(output.wgsl.contains("uniforms.time"), "{}", output.wgsl);
}

#[test]
fn an_unused_struct_is_not_printed() {
    let output = translate_ok(
        "struct Unused { float a; }; struct Used { float b; };
        float4 main(float2 uv : TEXCOORD0) : COLOR0 { Used u; u.b = uv.x; return u.b; }",
        d3d9(),
    );
    assert!(!output.wgsl.contains("Unused"), "{}", output.wgsl);
    assert!(output.wgsl.contains("struct Used"), "{}", output.wgsl);
}

#[test]
fn every_resource_goes_in_the_chosen_bind_group() {
    let output = translate_ok(
        "float k; sampler2D s;
        float4 main(float2 uv : TEXCOORD0) : COLOR0 { return tex2D(s, uv) * k; }",
        Options { group: 2, ..d3d9() },
    );
    assert!(output.reflection.bindings.iter().all(|b| b.group == 2));
    assert_eq!(
        output.wgsl.matches("@group(2)").count(),
        3,
        "{}",
        output.wgsl
    );
    assert!(!output.wgsl.contains("@group(0)"), "{}", output.wgsl);
}

#[test]
fn the_modern_dialect_has_no_direct3d_9_behaviour() {
    let source = "float k;
    float4 main(float2 uv : TEXCOORD0) : COLOR0 { return float4(uv * k, pow(uv.x, k), 1); }";
    let output = translate_ok(
        source,
        Options {
            dialect: Dialect::modern(),
            ..Default::default()
        },
    );
    assert!(!output.wgsl.contains("select("), "{}", output.wgsl);
    assert!(!output.wgsl.contains("abs("), "{}", output.wgsl);
    let written = "float k;
    float4 main(float2 uv : TEXCOORD0) : COLOR0 { k = uv.x; return k; }";
    let options = Options {
        dialect: Dialect::modern(),
        ..Default::default()
    };
    assert!(translate("test.hlsl", written, options).is_err());
}

#[test]
fn the_other_direct3d_9_intrinsics_print_valid_wgsl() {
    for dialect in [Dialect::d3d9_legacy(), Dialect::modern()] {
        let output = translate_ok(
            "float4 main(float2 uv : TEXCOORD0) : COLOR0 {
                float3 n = float3(uv, 1);
                float3 r = refract(n, n, 0.5) + faceforward(n, n, n);
                float e; float m = frexp(uv.x, e);
                float l = ldexp(uv.y, 3) + rcp(uv.x) + mad(uv.x, uv.y, 1);
                bool f = isfinite(uv.x);
                float4 d = dst(float4(uv, 1, 1), float4(1, uv, 1));
                int4 b = D3DCOLORtoUBYTE4(d);
                return float4(r.x + m + e + l + (f ? 1 : 0), d.y, b.x, 1);
            }",
            Options {
                dialect,
                ..Default::default()
            },
        );
        assert!(output.wgsl.contains("refract("), "{}", output.wgsl);
        assert!(output.wgsl.contains("faceForward("), "{}", output.wgsl);
    }
}

#[test]
fn noise_is_a_clear_error() {
    let source = "float4 main(float2 uv : TEXCOORD0) : COLOR0 { return noise(uv); }";
    let error = translate("test.hlsl", source, d3d9())
        .expect_err("an error")
        .to_string();
    assert!(error.contains("texture shaders"), "{error}");
}

#[test]
fn every_tex_function_of_shader_model_3_prints_valid_wgsl() {
    let output = translate_ok(
        "sampler1D a; sampler3D b; samplerCUBE c;
        float4 main(float2 uv : TEXCOORD0) : COLOR0 {
            float4 t = float4(uv, uv);
            return tex1Dlod(a, t) + tex1Dbias(a, t) + tex1Dproj(a, t) + tex1D(a, uv.x, 1, 1)
                + tex1Dgrad(a, uv.x, 1, 1) + tex3Dgrad(b, t.xyz, t.xyz, t.xyz) + tex3Dproj(b, t)
                + tex3D(b, t.xyz, t.xyz, t.xyz) + texCUBEgrad(c, t.xyz, t.xyz, t.xyz)
                + texCUBEproj(c, t) + texCUBE(c, t.xyz, t.xyz, t.xyz);
        }",
        d3d9(),
    );
    let count = |call: &str| output.wgsl.matches(call).count();
    let calls = ["Level", "Bias", "Grad"].map(|f| count(&format!("textureSample{f}(a_texture")));
    assert_eq!(calls, [3, 0, 0], "{}", output.wgsl);
}

#[test]
fn modf_reads_its_input_before_it_writes_the_same_variable() {
    let output = translate_ok(
        "float4 main(float2 uv : TEXCOORD0) : COLOR0 { float f = uv.x * 3; float r = modf(f, f); float s = modf(2.5, f); return float4(r, s, f, 1); }",
        d3d9(),
    );
    assert!(output.wgsl.contains("trunc(2.5f)"), "{}", output.wgsl);
}

#[test]
fn a_column_major_uniform_matrix_is_stored_by_columns() {
    let output = translate_ok(
        "column_major float4x3 m; row_major float4x3 r; column_major float2x2 a[2];
        float4 main(float2 uv : TEXCOORD0) : COLOR0 {
            float3 v = mul(float4(uv, 0, 1), m) + m[1] + r[0];
            return float4(v + float3(a[1][0], 0), 1);
        }",
        d3d9(),
    );
    let wgsl = &output.wgsl;
    assert!(wgsl.contains("m: mat3x4<f32>,"), "{wgsl}");
    assert!(wgsl.contains("r: mat4x3<f32>,"), "{wgsl}");
    assert!(wgsl.contains("transpose(uniforms.m)[1i]"), "{wgsl}");
    let members = uniforms(&output.reflection);
    let m = members.iter().find(|u| u.name == "m").expect("m");
    assert_eq!(m.layout.size, 48);
}

#[test]
fn the_reflection_reports_register_slots() {
    let output = translate_ok(
        "float4 k : register(c4); sampler2D s : register(ps_3_0, s2) : register(vs_3_0, s0);
        float4 main(float2 uv : TEXCOORD0) : COLOR0 { return tex2D(s, uv) * k; }",
        d3d9(),
    );
    let reflection = output.reflection;
    let slot = |r: Option<Register>| r.map(|r| r.to_string());
    let slots = reflection.bindings.iter().map(|b| slot(b.register));
    assert_eq!(
        slots.collect::<Vec<_>>(),
        [None, Some("s2".to_string()), Some("s2".to_string())]
    );
    assert_eq!(
        slot(uniforms(&reflection)[0].register).as_deref(),
        Some("c4")
    );
}

fn vertex() -> Options<'static> {
    Options {
        stage: Stage::Vertex,
        ..d3d9()
    }
}

#[test]
fn a_vertex_shader_prints_a_vertex_function() {
    let output = translate_ok(
        "float4x4 wvp; sampler2D height;
        struct VOut { float4 pos : POSITION; float2 uv : TEXCOORD0; float4 col : COLOR0; int k : TEXCOORD1; };
        VOut main(float3 p : POSITION, float2 uv : TEXCOORD0, float4 c : COLOR, uint id : SV_VertexID) {
            VOut o;
            float h = tex2Dlod(height, float4(uv, 0, 0)).x;
            o.pos = mul(float4(p.x, h, p.z, 1), wvp);
            o.uv = uv; o.col = c * id; o.k = id;
            return o;
        }",
        vertex(),
    );
    let wgsl = &output.wgsl;
    for needle in [
        "@vertex",
        "@builtin(vertex_index)",
        "@builtin(position) pos: vec4<f32>",
        "@location(0) uv: vec2<f32>",
        "@location(8) col: vec4<f32>",
        "@location(1) @interpolate(flat) k: i32",
    ] {
        assert!(wgsl.contains(needle), "missing `{needle}` in\n{wgsl}");
    }
    assert!(!wgsl.contains("@interpolate(flat) p"), "{wgsl}");
}

#[test]
fn pixel_shader_operations_in_functions_that_a_vertex_shader_does_not_call_are_no_error() {
    let source = "sampler2D s; sampler1D t;
        float4 ps(float2 uv : TEXCOORD) : COLOR { clip(uv.x); if (uv.y > ddx(uv.x)) discard; return tex2D(s, uv); }
        float4 main(float4 p : POSITION) : POSITION { return tex1Dlod(t, p) + tex1Dgrad(t, p.x, 1, 2); }";
    let wgsl = translate("test.hlsl", source, vertex()).unwrap().wgsl;
    let module = naga::front::wgsl::parse_str(&wgsl).unwrap();
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), Default::default())
        .validate(&module)
        .unwrap();
}

#[test]
fn a_vertex_shader_rejects_pixel_shader_operations() {
    for (body, message) in [
        (
            "return tex2D(s, p.xy);",
            "`tex2D` works only in a pixel shader",
        ),
        (
            "discard; return p;",
            "`discard` works only in a pixel shader",
        ),
        ("return ddx(p);", "`ddx` works only in a pixel shader"),
    ] {
        let source =
            format!("sampler2D s; float4 main(float4 p : POSITION) : POSITION {{ {body} }}");
        let error = translate("test.hlsl", &source, vertex())
            .expect_err("an error")
            .to_string();
        assert!(error.contains(message), "{error}");
    }
    let error = translate(
        "test.hlsl",
        "float4 main(float4 p : POSITION) : TEXCOORD0 { return p; }",
        vertex(),
    )
    .expect_err("an error")
    .to_string();
    assert!(
        error.contains("must write a float4 with the semantic POSITION"),
        "{error}"
    );
}

#[test]
fn a_long_padded_uniform_array_is_copied_in_a_loop() {
    let output = translate_ok(
        "float a[16]; float b[16];
        float4 main(float2 uv : TEXCOORD0) : COLOR0 {
            float x[16] = a; float y[16] = b; int i = uv.x * 16;
            return x[i] + y[i];
        }",
        d3d9(),
    );
    let wgsl = &output.wgsl;
    assert_eq!(wgsl.matches("fn read_").count(), 2, "{wgsl}");
    assert!(wgsl.contains("= read_a();"), "{wgsl}");
    assert!(!wgsl.contains("uniforms.a[15i]"), "{wgsl}");
}

#[test]
fn enumerators_are_integer_constants_in_values_cases_and_array_sizes() {
    let source = "enum Mode { Off, Dim = 3, Bright, Max = Bright * 2 };
    enum class Axis : uint { X = 1, Y };
    static const float weights[Max] = { 1, 2, 3, 4, 5, 6, 7, 8 };
    float4 main(float2 uv : TEXCOORD0) : COLOR0 {
        enum { Local = 2 };
        Mode m = Bright;
        int i = (int)uv.x;
        float r = 0;
        switch (i) {
        case Off: r = 1; break;
        case Mode::Dim: r = weights[Local]; break;
        case (int)Axis::Y: r = (int)Axis::X; break;
        default: r = m; break;
        }
        return float4(r, m, Mode::Max, Local);
    }";
    let wgsl = translate_ok(source, d3d9()).wgsl;
    for needle in [
        "array<f32, 8>",
        "case 3i",
        "case 2i",
        "m: i32 = 4i",
        "8.0f, 2.0f",
    ] {
        assert!(wgsl.contains(needle), "missing `{needle}` in\n{wgsl}");
    }
}

#[test]
fn a_scoped_enumerator_needs_its_enum_name() {
    let source = "enum class E { A };
    float4 main(float2 uv : TEXCOORD0) : COLOR0 { return A; }";
    let error = translate("test.hlsl", source, d3d9())
        .expect_err("an error")
        .to_string();
    assert!(error.contains("unknown name `A`"), "{error}");
}

#[test]
fn an_enum_rejects_a_bad_type_and_a_value_out_of_range() {
    for (source, message) in [
        (
            "enum E : float { A };",
            "the type of an enum must be `int` or `uint`",
        ),
        (
            "enum E : uint { A = 4294967296 };",
            "the value 4294967296 of `A` does not fit in `uint`",
        ),
        (
            "enum E { A = 2147483648, B = -1 };",
            "the value 2147483648 of `A` does not fit in `int`",
        ),
    ] {
        let source = format!("{source} float4 main() : COLOR0 {{ return 0; }}");
        let options = Options {
            dialect: Dialect::modern(),
            ..Default::default()
        };
        let error = translate("test.hlsl", &source, options)
            .expect_err("an error")
            .to_string();
        assert!(error.contains(message), "{error}");
    }
}

/// As DXC: such an enum is an `int` next to an `int` or a plain number, else a `uint`.
#[test]
fn an_enum_can_have_the_values_of_uint() {
    for (value, wgsl) in [
        ("(float)v", "f32(m.v)"),
        ("(float)-v", "f32(u32() - m.v)"),
        ("v / 3", "i32(m.v) / 3i"),
        ("v < i", "i32(m.v) < m.i"),
        ("v < u", "m.v < m.u"),
        ("v < B", "m.v < 4294967295u"),
        ("w % 7u", "m.w % 7u"),
        ("w % 7", "i32(m.w) % 7i"),
        ("(float)B", "4294967300.0f"),
        ("(float)Max", "-1.0f"),
    ] {
        let source = format!(
            "enum E {{ A, B = 0xFFFFFFFF, C = B }}; enum U : uint {{ W }}; enum I {{ Max = -1 }};
            cbuffer m {{ E v; U w; int i; uint u; }}
            float4 main() : SV_Target {{ return {value}; }}"
        );
        let options = Options {
            dialect: Dialect::modern(),
            ..Default::default()
        };
        let output = translate("test.hlsl", &source, options)
            .unwrap_or_else(|e| panic!("{value}: {e}"))
            .wgsl;
        assert!(
            output.contains(wgsl),
            "{value} has no `{wgsl}` in\n{output}"
        );
    }
}

#[test]
fn an_enumerator_cannot_be_written() {
    let source = "enum E { A };
    float4 main(float2 uv : TEXCOORD0) : COLOR0 { A = 2; return 0; }";
    let error = translate("test.hlsl", source, d3d9())
        .expect_err("an error")
        .to_string();
    assert!(
        error.contains("`A` is an enumerator and cannot be written"),
        "{error}"
    );
}

#[test]
fn namespaces_qualify_their_names_and_see_their_own_names_first() {
    let source = "static const float k = 10;
    float twice(float x) { return 2 * x; }
    namespace Color {
        static const int n = 2;
        static const float k = 0.5;
        enum Channel { Red, Green };
        struct Pair { float a, b; };
        float twice(float x) { return x + x + k; }
        namespace Inner {
            float scale(float x, float s = k) { return twice(x) * s; }
        }
        float total(Pair p) { float w[n] = { 1, 2 }; return Inner::scale(p.a) + p.b * w[1]; }
    }
    static float hidden = 2;
    float4 main(float2 uv : TEXCOORD0) : COLOR0 {
        Color::Pair p = { uv.x, uv.y };
        float a[Color::Green + Color::n] = { 1, 2, 3 };
        return float4(Color::total(p), twice(k), Color::k, a[Color::Red] + hidden);
    }";
    let wgsl = translate_ok(source, d3d9()).wgsl;
    for needle in [
        "struct Color_Pair",
        "fn Color_twice(",
        "fn twice(",
        "fn Color_Inner_scale(",
        "Color_Inner_scale(p.a, Color_k)",
        "array<f32, 3>",
    ] {
        assert!(wgsl.contains(needle), "missing `{needle}` in\n{wgsl}");
    }
    assert!(!wgsl.contains("::"), "{wgsl}");
}

#[test]
fn a_global_that_a_namespaced_function_writes_is_private() {
    let source = "namespace N { float g; void bump() { g += 1; } }
    float4 main(float2 uv : TEXCOORD0) : COLOR0 { N::bump(); return N::g; }";
    let wgsl = translate_ok(source, d3d9()).wgsl;
    assert!(wgsl.contains("var<private> N_g"), "{wgsl}");
}

#[test]
fn a_namespaced_name_needs_its_namespace_outside() {
    let source = "namespace N { float f(float x) { return x; } }
    float4 main(float2 uv : TEXCOORD0) : COLOR0 { return f(uv.x); }";
    let error = translate("test.hlsl", source, d3d9())
        .expect_err("an error")
        .to_string();
    assert!(error.contains("unknown function `f`"), "{error}");
}

#[test]
fn a_derived_struct_has_the_fields_of_its_base_first() {
    let source = "struct Base { float a; };
    namespace N { struct Derived : Base { float b; }; }
    struct Last : N::Derived { float c; };
    float4 main(float2 uv : TEXCOORD0) : COLOR0 {
        Last d = { uv.x, uv.y, 2 };
        d.a += 1;
        return float4(d.a, d.b, d.c, 1);
    }";
    let wgsl = translate_ok(source, d3d9()).wgsl;
    assert!(
        wgsl.contains("struct Last {\n    a: f32,\n    b: f32,\n    c: f32,\n}"),
        "{wgsl}"
    );
}

#[test]
fn a_base_must_be_a_struct_without_the_same_fields() {
    for (source, message) in [
        (
            "struct S : float2 { float a; };",
            "a struct can derive only from a struct",
        ),
        (
            "struct B { float a; }; struct S : B { float a; };",
            "the field `a` is also in the base struct",
        ),
    ] {
        let source = format!("{source} float4 main() : COLOR0 {{ return 0; }}");
        let error = translate("test.hlsl", &source, d3d9())
            .expect_err("an error")
            .to_string();
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn a_method_takes_its_object_by_value_unless_it_writes_a_field() {
    let source = "struct Counter {
        float n;
        float step;
        float get() { return n * 2; }
        void add(float x) { n += x * step; }
        void twice(float x) { add(x); this.add(x); }
        static float half(float x) { return x / 2; }
    };
    cbuffer Params { Counter fixed; };
    float4 main(float2 uv : TEXCOORD0) : COLOR0 {
        Counter c = { uv.x, 1 };
        c.twice(uv.y);
        return float4(c.get(), fixed.get(), Counter::half(c.n), 1);
    }";
    let wgsl = translate_ok(source, d3d9()).wgsl;
    for needle in [
        "fn Counter_get(this_: Counter) -> f32",
        "fn Counter_add(this_: ptr<function, Counter>, x: f32)",
        "fn Counter_twice(this_: ptr<function, Counter>, x: f32)",
        "fn Counter_half(x: f32) -> f32",
    ] {
        assert!(wgsl.contains(needle), "missing `{needle}` in\n{wgsl}");
    }
}

#[test]
fn a_derived_struct_inherits_the_methods_of_its_base() {
    let source = "struct Base {
        float a;
        float twice() { return a * 2; }
        static float one() { return 1; }
        void set(float v) { a = v; }
    };
    struct Derived : Base {
        float b;
        float twice() { return a + b; }
        float sum() { return Base::one() + one() + twice(); }
        void reset() { set(0); }
    };
    float4 main(float2 uv : TEXCOORD0) : COLOR0 {
        Derived d = { uv.x, uv.y };
        d.set(3);
        Base b = { uv.y };
        float t = d.twice();
        d.reset();
        return float4(t, d.sum(), b.twice(), 1);
    }";
    let wgsl = translate_ok(source, d3d9()).wgsl;
    for needle in [
        "fn Base_set(this_: ptr<function, Base>, v: f32)",
        "fn Derived_twice(this_: Derived) -> f32",
        "fn Base_twice(this_: Base) -> f32",
        "fn Derived_reset(this_: ptr<function, Derived>)",
        "Derived_twice(this_)",
        "d.a = ",
    ] {
        assert!(wgsl.contains(needle), "missing `{needle}` in\n{wgsl}");
    }
}

#[test]
fn a_method_that_writes_its_object_needs_a_writable_one() {
    for (body, message) in [
        (
            "fixed.add(1); return 0;",
            "`fixed` is a uniform and cannot be written",
        ),
        (
            "return Counter::get();",
            "`Counter::get` is a method; call it on an object",
        ),
    ] {
        let source = format!(
            "struct Counter {{ float n; void add(float x) {{ n += x; }} float get() {{ return n; }} }};
            cbuffer Params {{ Counter fixed; }};
            float4 main() : COLOR0 {{ {body} }}"
        );
        let options = Options {
            dialect: Dialect::modern(),
            ..Default::default()
        };
        let error = translate("test.hlsl", &source, options)
            .expect_err("an error")
            .to_string();
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn a_name_is_not_visible_before_its_declaration() {
    for (later, message) in [
        (
            "return f(); } float f() { return 1; }",
            "unknown function `f` with 0 arguments",
        ),
        ("return y; } static float y = 1;", "unknown name `y`"),
        ("y = 1; return 1; } static float y;", "unknown name `y`"),
        ("return E::A; } enum E { A };", "unknown name `E::A`"),
        (
            "S s; s.a = 1; return s.a; } struct S { float a; };",
            "unknown type `S`",
        ),
    ] {
        let source = format!("float g() {{ {later} float4 main() : COLOR0 {{ return g(); }}");
        let error = translate("test.hlsl", &source, d3d9())
            .expect_err("an error")
            .to_string();
        let message = format!("{message}, which is declared after this place");
        assert!(error.contains(&message), "{error}");
    }
}

#[test]
fn an_operand_of_a_logical_operator_is_tested_in_its_own_type() {
    let source = "bool b; float f; int i;
        float4 main() : SV_Target { bool x = b && f; bool y = i || f; return float4(x, y, 0, 1); }";
    let options = Options {
        dialect: Dialect::d3d11(),
        ..Options::default()
    };
    let wgsl = translate("test.hlsl", source, options)
        .expect("a translation")
        .wgsl;
    for expected in [
        "let x: bool = (uniforms.b != 0u) & (!(uniforms.f == 0.0f));",
        "let y: bool = (uniforms.i != 0i) | (!(uniforms.f == 0.0f));",
    ] {
        assert!(wgsl.contains(expected), "{wgsl}");
    }
}

#[test]
fn a_type_name_alone_must_exist() {
    let main = "float4 main() : COLOR0 { return 1; }";
    for declaration in [
        "nope;",
        "extern nope;",
        "cbuffer C { nope; }",
        "namespace n { nope; }",
        "struct S { nope; }; S s;",
    ] {
        for dialect in [Dialect::modern(), Dialect::d3d11(), Dialect::d3d9_legacy()] {
            let options = Options {
                dialect,
                ..Options::default()
            };
            let source = format!("{main} {declaration}");
            let error = translate("test.hlsl", &source, options)
                .expect_err("an error")
                .to_string();
            assert!(error.contains("unknown type `nope`"), "{error}");
        }
    }
    let declared = format!("struct T; struct S {{ float a; }}; S; float; {main}");
    translate("test.hlsl", &declared, Options::default()).expect("a translation");
}

#[test]
fn a_definition_outside_must_match_its_declaration() {
    for (definition, message) in [
        (
            "float Q::g() { return 1; }",
            "`Q` is not a struct or a namespace",
        ),
        (
            "float S::h() { return 1; }",
            "`S` does not declare `h` with this return type and these parameters",
        ),
        (
            "float S::g(int x) { return 1; }",
            "`S` does not declare `g` with this return type and these parameters",
        ),
        (
            "float N::f() { return 1; }",
            "`N` does not declare `f` with this return type and these parameters",
        ),
        ("float S::g(float x);", "`S::g` outside of `S` needs a body"),
        (
            "float2 S::g(float x) { return 1; }",
            "`S::g` is declared twice with the same parameters",
        ),
        (
            "static float N::y = 1;",
            "`N::y` is not a static field of a struct",
        ),
        (
            "float S::a = 1;",
            "`S::a` is not a static field of a struct",
        ),
        ("int S::k = 1;", "`S::k` has another type in its struct"),
        (
            "const float S::k = 1;",
            "`S::k` is `const` in only one of its two declarations",
        ),
        ("float S::k = 1; float S::k = 2;", "`S::k` has two values"),
        (
            "groupshared float S::k;",
            "`S::k` is a static field, not a uniform or `groupshared`",
        ),
        (
            "float S::k = calls();",
            "the value of `S::k` must be known before the shader runs",
        ),
        ("", "`S::k` has no definition: write `S::k = ...;` after it"),
    ] {
        let source = format!(
            "struct S {{ float a; static float k; float g(float x); }};
            namespace N {{ float z; static float y; }}
            float calls() {{ return 1; }}
            {definition}
            float4 main() : COLOR0 {{ return S::k; }}"
        );
        let error = translate("test.hlsl", &source, d3d9()).expect_err(definition);
        assert_eq!(error.diagnostics[0].message, message);
    }
    translate_ok(
        "struct S { static float k; float g(); }; float4 main() : COLOR0 { return 1; }",
        d3d9(),
    );
}

#[test]
fn nested_types_and_static_members_of_a_struct_are_reachable() {
    let source = "struct Outer {
        enum Kind { Flat, Round };
        struct Inner { float v; } inner;
        typedef float2 Pair;
        static const int Count = 2;
        Pair pair;
        Kind kind;
        float weights[Count];
        float first() { Inner i = inner; return i.v + Count + Round; }
    };
    struct Child : Outer { Inner extra; float more() { return extra.v * Count; } };
    float4 main(float2 uv : TEXCOORD0) : COLOR0 {
        Outer::Inner i = { uv.x };
        Outer o = { uv.x, uv, Outer::Round, 1, 2 };
        Outer::Pair p = o.pair;
        Child c;
        c.extra = i;
        return float4(o.first() + c.more(), p, Outer::Count);
    }";
    let wgsl = translate_ok(source, d3d9()).wgsl;
    for needle in [
        "struct Outer_Inner {",
        "inner: Outer_Inner,",
        "weights: array<f32, 2>,",
        "fn Outer_first(this_: Outer) -> f32",
        "fn Child_more(this_: Child) -> f32",
    ] {
        assert!(wgsl.contains(needle), "missing `{needle}` in\n{wgsl}");
    }
}

#[test]
fn a_function_can_define_local_structs_and_typedefs() {
    let source = "float4 main(float2 uv : TEXCOORD0) : COLOR0 {
        typedef float3 Color;
        struct Light { Color tint; float power; } key = { 1, 0.5, 0.25, 2 };
        Light fill;
        fill.tint = key.tint * uv.x;
        fill.power = 1;
        {
            struct Light { float only; } inner;
            inner.only = 3;
            fill.power += inner.only;
        }
        return float4(fill.tint * fill.power, key.power);
    }";
    let wgsl = translate_ok(source, d3d9()).wgsl;
    for needle in [
        "struct Light {\n    tint: vec3<f32>,",
        "struct Light_1 {\n    only: f32,",
    ] {
        assert!(wgsl.contains(needle), "missing `{needle}` in\n{wgsl}");
    }
}

#[test]
fn a_local_struct_cannot_have_methods() {
    let source =
        "float4 main() : COLOR0 { struct S { float a; float get() { return a; } }; return 0; }";
    let error = translate("test.hlsl", source, d3d9())
        .expect_err("an error")
        .to_string();
    assert!(
        error.contains(
            "a struct inside a function cannot have methods, nested types or static fields"
        ),
        "{error}"
    );
}

#[test]
fn a_method_call_names_the_struct_and_counts_the_arguments_without_the_object() {
    for (call, message) in [
        ("x.get()", "the struct `B` has no method `get`"),
        ("y.get(2)", "no method `get` takes 1 argument"),
    ] {
        let source = format!(
            "struct A {{ float a; float get() {{ return a; }} }};
            struct B {{ float b; }};
            float4 main(float2 uv : TEXCOORD0) : COLOR0 {{
                B x = {{ uv.x }}; A y = {{ uv.y }};
                return {call};
            }}"
        );
        let error = translate("test.hlsl", &source, d3d9())
            .expect_err("an error")
            .to_string();
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn a_long_chain_of_method_calls_lowers_each_object_once() {
    let chain = ".next()".repeat(100);
    let source = format!(
        "struct S {{ float v; S next() {{ S s = {{ v + 1 }}; return s; }} }};
        float4 main(float2 uv : TEXCOORD0) : COLOR0 {{ S s = {{ uv.x }}; return s{chain}.v; }}"
    );
    translate_ok(&source, d3d9());
}

#[test]
fn the_fields_that_derived_structs_copy_have_a_limit() {
    let fields: String = (0..2000).map(|i| format!("float f{i}; ")).collect();
    let derived: String = (0..40)
        .map(|i| format!("struct D{i} : Big {{ float g; }}; "))
        .collect();
    let source =
        format!("struct Big {{ {fields} }}; {derived} float4 main() : COLOR0 {{ return 0; }}");
    let error = translate("test.hlsl", &source, d3d9())
        .expect_err("an error")
        .to_string();
    assert!(
        error.contains("the structs copy too many fields from their bases"),
        "{error}"
    );
}

#[test]
fn a_chain_of_bases_has_a_limit() {
    let chain: String = (1..20)
        .map(|i| format!("struct S{i} : S{} {{ float f{i}; }}; ", i - 1))
        .collect();
    let source =
        format!("struct S0 {{ float f0; }}; {chain} float4 main() : COLOR0 {{ return 0; }}");
    let error = translate("test.hlsl", &source, d3d9())
        .expect_err("an error")
        .to_string();
    assert!(
        error.contains("`S17` derives through more than 16 structs"),
        "{error}"
    );
}

#[test]
fn a_private_global_that_nothing_reads_is_dropped() {
    let output = translate_ok(
        "static float unused; static float kept;
        float bump() { kept += 1; return kept; }
        float4 main(float2 uv : TEXCOORD0) : COLOR0 {
            unused = uv.x;
            if (uv.y > 0) { unused = 2; }
            static float effect;
            effect = bump();
            return kept;
        }",
        d3d9(),
    );
    let wgsl = &output.wgsl;
    assert!(!wgsl.contains("unused"), "{wgsl}");
    assert!(wgsl.contains("kept"), "{wgsl}");
    assert!(wgsl.contains("bump()"), "{wgsl}");
}

#[test]
fn a_global_whose_value_calls_a_function_keeps_the_call() {
    let output = translate_ok(
        "static float kept;
        float bump() { kept += 1; return kept; }
        float4 main(float2 uv : TEXCOORD0) : COLOR0 {
            static float once = bump();
            return kept;
        }",
        d3d9(),
    );
    assert!(output.wgsl.contains("bump()"), "{}", output.wgsl);
}

#[test]
fn a_value_that_a_later_operand_changes_is_read_first() {
    // The results fxc folds for the same bodies are in the comments.
    let cases: [(&str, &[&str]); 7] = [
        // 1 * 10 + 5
        (
            "float a = 1; return g(a, a = 5);",
            &["let v: f32 = a;", "a = 5.0f;", "g(v, a)"],
        ),
        // v[0] + v[2]
        (
            "int i = 0; float4 v = uv.xyxy; return v[i] + v[i = 2];",
            &["let v_1: f32 = v[i];", "i = 2i;", "v_1 + v[i]"],
        ),
        // a[2][2]: the last index comes first
        (
            "int i = 0; float a[3][3] = {1, 2, 3, 4, 5, 6, 7, 8, 9}; return a[i][i = 2];",
            &["i = 2i;", "a[i][i]"],
        ),
        // a[1][0]
        (
            "int i = 0; float a[2][2] = {1, 2, 3, 4}; return a[i = 1][i];",
            &["let v: i32 = i;", "i = 1i;", "a[i][v]"],
        ),
        // float2(2, 5)
        (
            "float a = 2; return float2(a, a = 5).xyxy;",
            &["let v: f32 = a;", "a = 5.0f;", "vec2<f32>(v, a)"],
        ),
        // In dxc the target's index is read after the value.
        (
            "int i = 1; float a[4] = {0, 0, 0, 0}; a[i] = i++; return a[2];",
            &["let v: i32 = i;", "i = v + 1i;", "a[i] = f32(v)"],
        ),
        // A compound assignment reads its target after the value: 3 + 3.
        (
            "float a = 2; a += (a = 3); return a;",
            &["a = 3.0f;", "a = a + a;"],
        ),
    ];
    for (body, expected) in cases {
        let source = format!(
            "float g(float a, float b) {{ return a * 10 + b; }}
            float4 main(float2 uv : TEXCOORD0) : SV_Target {{ {body} }}"
        );
        let options = Options {
            dialect: Dialect::modern(),
            ..Default::default()
        };
        let wgsl = translate_ok(&source, options).wgsl;
        let mut rest = wgsl.as_str();
        for line in expected {
            let at = rest
                .find(line)
                .unwrap_or_else(|| panic!("no `{line}` in order for `{body}`:\n{wgsl}"));
            rest = &rest[at + line.len()..];
        }
    }
}

#[test]
fn the_last_overload_with_a_body_is_the_entry_point() {
    let main = |source: &str| {
        let output = translate("test.hlsl", source, d3d9());
        output.unwrap_or_else(|f| panic!("{f}")).wgsl
    };
    let two = "float4 main(float2 x : TEXCOORD0) : COLOR0 { return 2; }";
    let seven = "float4 main(float4 x : TEXCOORD0) : COLOR0 { return main(x.xy) + 7; }";
    let declared = "float4 main(float3 x);";
    let wgsl = main(&format!("{two}{seven}{declared}"));
    assert!(wgsl.contains("main_2(input.x)"), "{wgsl}");
}

#[test]
fn nested_default_values_have_a_limit() {
    let mut source = "float g0() { return 1; }\n".to_string();
    for i in 1..=18 {
        let below = i - 1;
        source += &format!("float g{i}(float a = g{below}() + g{below}()) {{ return a; }}\n");
    }
    let main = |n: u32| format!("{source} float4 main() : COLOR0 {{ return g{n}(); }}");
    assert!(translate("test.hlsl", &main(5), d3d9()).is_ok());
    let failed = translate("test.hlsl", &main(18), d3d9()).unwrap_err();
    assert!(failed.to_string().contains("too many default values"));
}

#[test]
fn a_function_with_the_name_of_an_intrinsic_leaves_the_other_types_to_it() {
    let source = "struct Q { float4 v; }; sampler s;
        float4 mul(Q a, Q b) { return a.v + b.v; }
        float4 tex2D(float2 a) { return a.xyxy; }
        float saturate(float x) { return x * 2; }
        float4 main(float4 p : TEXCOORD0) : COLOR0 {
            Q q; q.v = p;
            return mul(q, q) + mul(p.x, p) + tex2D(s, p.xy) + tex2D(p.xy) + saturate(p);
        }";
    let output = translate_ok(source, d3d9());
    let wgsl = &output.wgsl;
    for text in [
        "mul(q, q)",
        "textureSample(s_texture",
        "tex2D(p.xy)",
        "saturate_(p.x)",
    ] {
        assert!(wgsl.contains(text), "{text}\n{wgsl}");
    }
    let warns = |dialect, call: &str| {
        let options = Options {
            dialect,
            ..Options::default()
        };
        let output = translate_ok(source, options);
        let mut warnings = output.diagnostics.iter();
        let warns = warnings.any(|d| d.message.contains("the intrinsic `saturate` and not"));
        assert!(output.wgsl.contains(call), "{}", output.wgsl);
        warns
    };
    assert!(warns(Dialect::modern(), "saturate(p)"));
    assert!(!warns(Dialect::d3d11(), "saturate_(p.x)"));
}

#[test]
fn position_without_sv_is_a_plain_value_after_direct3d_9() {
    let vertex = |dialect, source: &str| {
        let options = Options {
            stage: Stage::Vertex,
            dialect,
            ..Options::default()
        };
        translate("test.hlsl", source, options).map_err(|failed| failed.to_string())
    };
    let source = "float4 main(float4 p : POSITION) : POSITION { return p; }";
    assert!(vertex(Dialect::d3d9_legacy(), source).is_ok());
    for dialect in [Dialect::d3d11(), Dialect::modern()] {
        let error = vertex(dialect.clone(), source).unwrap_err();
        assert!(error.contains("with the semantic SV_Position"), "{error}");
        let both = "float4 main(float4 p : POSITION, out float3 world : POSITION) : SV_Position
            { world = p.xyz; return p; }";
        let output = vertex(dialect, both).unwrap();
        let places: Vec<_> = output
            .reflection
            .outputs
            .iter()
            .map(|o| o.location)
            .collect();
        assert_eq!(places, [None, Some(0)]);
    }
}

#[test]
fn modern_defines_the_stage_and_the_shader_model_as_dxc_does() {
    let source = "
        #if __SHADER_TARGET_STAGE == __SHADER_STAGE_COMPUTE && __SHADER_TARGET_MAJOR == 6
        RWStructuredBuffer<int> b;
        [numthreads(1, 1, 1)] void main() { b[0] = STAGE; }
        #else
        float4 main() : SV_Target { return STAGE; }
        #endif";
    let run = |stage, extra: Option<(&str, &str)>| {
        let given = extra.map(|(name, value)| (name.to_string(), value.to_string()));
        let stage_name = ("STAGE".to_string(), "__SHADER_TARGET_STAGE".to_string());
        let options = Options {
            stage,
            dialect: Dialect::modern(),
            defines: given.into_iter().chain([stage_name]).collect(),
            ..Options::default()
        };
        translate_ok(source, options).wgsl
    };
    assert!(run(Stage::Compute, None).contains("= 5i;"));
    assert!(run(Stage::Fragment, None).contains("vec4<f32>(0.0f)"));
    let given = run(Stage::Fragment, Some(("__SHADER_TARGET_STAGE", "9")));
    assert!(given.contains("vec4<f32>(9.0f)"));
}
