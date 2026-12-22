//! `Options::input_limit`: products without the zero rule of Direct3D 9.

use wgslift::{Dialect, Options, translate};

fn d3d9<'a>() -> Options<'a> {
    Options {
        dialect: Dialect::d3d9_legacy(),
        ..Options::default()
    }
}

/// The number of products with the rule in a pixel shader with this body, where `t` is an
/// input, `u` and `v` are uniforms and `x` is `u / v`, which can be infinite.
fn rules_with(globals: &str, body: &str, input_limit: Option<f32>) -> usize {
    let source = format!(
        "float u; float v; sampler2D s; {globals}
        float4 main(float t : TEXCOORD0) : COLOR0 {{ float x = u / v; {body} }}"
    );
    let options = Options {
        input_limit,
        ..d3d9()
    };
    let output = translate("test.hlsl", &source, options).unwrap_or_else(|f| panic!("{f}"));
    let wgsl = &output.wgsl;
    wgsl.matches("== 0.0f) | (").count() - wgsl.matches(") | (abs(").count()
}

fn rules(body: &str) -> usize {
    rules_with("", body, Some(65504.0))
}

#[test]
fn bounded_factors_need_no_rule() {
    for body in [
        "return u * v;",
        "return u * v * t * (u + 2) * -v;",
        "return tex2D(s, t).x * u;",
        "return saturate(x) * u;",
        "return clamp(x, -1, 2) * (sin(t) + frac(u)) * lerp(u, v, t);",
        "return pow(u, 2.5) * sqrt(v) * length(float2(u, v));",
        "return max(min(u, x), v) * t;",
        "x = 2; return x * u;",
        "float a; if (t > 0) a = u; else a = v; return a * t;",
        "float a = u; for (int i = 0; i < 4; i++) a = v * t; return a * u;",
        "float a[2]; a[0] = u; a[1] = v; return a[(int)t] * t;",
    ] {
        assert_eq!(rules(body), 0, "{body}");
        assert_ne!(rules_with("", body, None), 0, "{body}");
    }
}

#[test]
fn a_dot_without_the_rule_is_a_dot() {
    let source = "float3 u; float4 main(float3 t : TEXCOORD0) : COLOR0 { return dot(t, u); }";
    let options = Options {
        input_limit: Some(1e6),
        ..d3d9()
    };
    let wgsl = translate("test.hlsl", source, options).unwrap().wgsl;
    assert!(wgsl.contains("dot(t, uniforms.u)"), "{wgsl}");
}

#[test]
fn a_factor_that_can_be_infinite_keeps_the_rule() {
    for body in [
        "return x * t;",
        "return t * (x + 1);",
        "return log(u) * t;",
        "return exp(u) * t;",
        "return min(max(x, v), x) * t;",
        "return min(min(x, v), u) * t;",
        "return normalize(float2(u, v)).x * t;",
        "return sin(x) * t;",
        "return min(x, 1) * t;",
        // The variable is infinite on one path only.
        "float a = u; if (t > 0) a = x; return a * t;",
        "float a = u; if (t > 0) { a = x; } else { return 1; } return a * t;",
        "float a = u; for (int i = 0; i < 4; i++) { if (t > i) { a = x; break; } a = v; } return a * t;",
        "float a = u; for (int i = 0; i < 4; i++) { a = v; if (t > i) { a = x; continue; } } return a * t;",
        "float a[2]; a[0] = x; a[1] = v; return a[1] * t;",
        "float2 a = u; a.x = x; return a.y * t;",
        // The bound of `a` in one pass comes from the pass before.
        "float a = u, b = v; for (int i = 0; i < 4; i++) { a = b; b = x; } return a * t;",
        "float a = u; for (int i = 0; i < 99; i++) a = a + a; return a * t;",
        "float a = u; for (int i = 0; i < 4; i++) a = a / t; return a * t;",
    ] {
        assert_ne!(rules(body), 0, "{body}");
    }
}

#[test]
fn the_bounds_follow_calls_and_globals() {
    let check = |globals: &str, body: &str| rules_with(globals, body, Some(65504.0));
    let f = "float f(float a, float b) { return a * b; }";
    assert_eq!(check(f, "return f(u, v) * f(t, 2);"), 0);
    // One call with an infinite argument is enough.
    assert_eq!(check(f, "return f(u, v) + f(t, x);"), 1);
    let out = "void f(float a, out float b) { b = a; }";
    assert_eq!(check(out, "float b; f(u, b); return b * t;"), 0);
    assert_eq!(check(out, "float b = 1; f(x, b); return b * t;"), 1);
    let global = "static float g; float f(float a) { g = a; return 1; }";
    assert_eq!(check(global, "f(u); return g * t;"), 0);
    assert_eq!(check(global, "f(x); return g * t;"), 1);
    let early = "static float g; float f() { g = 1 / u; return 1; } static float h = f();";
    // `g * t` can be infinite too.
    assert_eq!(check(early, "return g * t * h;"), 2);
}

#[test]
fn a_shader_that_takes_too_long_to_follow_keeps_the_rules() {
    let mut globals = "float f0(float a) { return a * u; }".to_string();
    for i in 1..40 {
        let below = i - 1;
        globals += &format!("float f{i}(float a) {{ return f{below}(a) + f{below}(a + 1); }}");
    }
    let start = std::time::Instant::now();
    assert_eq!(rules_with(&globals, "return f39(t) * t;", Some(1.0)), 2);
    assert!(start.elapsed().as_secs() < 5);
}
