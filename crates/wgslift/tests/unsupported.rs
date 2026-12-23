//! A part that wgslift cannot translate is an error only when the entry point needs it.

use wgslift::syntax::{Diagnostic, Severity};
use wgslift::{Dialect, Options, translate};

fn diagnostics(source: &str, severity: Severity) -> Vec<Diagnostic> {
    let options = Options {
        dialect: Dialect::modern(),
        ..Options::default()
    };
    let mut diagnostics = match translate("test.hlsl", source, options) {
        Ok(output) => output.diagnostics,
        Err(failed) => failed.diagnostics,
    };
    diagnostics.retain(|d| d.severity == severity);
    diagnostics
}

fn problems(source: &str) -> Vec<Diagnostic> {
    diagnostics(source, Severity::Error)
}

fn errors(source: &str) -> Vec<String> {
    problems(source).into_iter().map(|d| d.message).collect()
}

/// Declarations that the shader needs with the first body, and not with the second.
const PARTS: [(&str, &str, &str); 25] = [
    (
        "interface I { float f(); }; struct S : I { float f() { return 1; } };",
        "I i; x = i.f();",
        "an interface type",
    ),
    (
        "struct S { SubpassInput a; };",
        "S s = (S)0;",
        "`SubpassInput` has no equivalent",
    ),
    (
        "struct S { SubpassInput t; };",
        "S s;",
        "`SubpassInput` has no equivalent",
    ),
    (
        "typedef struct { SubpassInput a; } T; T f();",
        "f();",
        "`SubpassInput` has no equivalent",
    ),
    (
        "struct S { SubpassInput a; }; void f(S s) {}",
        "S s; f(s);",
        "`SubpassInput` has no equivalent",
    ),
    (
        "struct S { SubpassInput a; static const int n = 3; };",
        "x = S::n;",
        "`SubpassInput` has no equivalent",
    ),
    (
        "struct S { SubpassInput a; static int f() { return 1; } };",
        "x = S::f();",
        "`SubpassInput` has no equivalent",
    ),
    (
        "Texture2D all[];",
        "x = all[0][uint2(0, 0)].x;",
        "without a size",
    ),
    (
        "Texture2D one; Texture2D two;",
        "Texture2D t = one; for (int i = 0; i < 2; i++) { x += t[uint2(0, 0)].x; t = two; }",
        "names another resource",
    ),
    (
        "RaytracingAccelerationStructure scene;",
        "scene;",
        "no equivalent",
    ),
    (
        "void deep() { printf(\"a\"); } void f() { deep(); }",
        "f();",
        "strings",
    ),
    (
        "Texture2D t;",
        "uint s; x = t.Load(int3(0, 0, 0), 0, s).x;",
        "status",
    ),
    ("Buffer<float> t;", "uint s; x = t.Load(0, s);", "status"),
    (
        "Texture2DMS<float4> t;",
        "x = t.GetSamplePosition(0).x;",
        "`GetSamplePosition` has no equivalent",
    ),
    (
        "",
        "Texture2D t = ResourceDescriptorHeap[0]; x = t[uint2(0, 0)].x;",
        "`ResourceDescriptorHeap` has no equivalent",
    ),
    (
        "",
        "RayDesc r = (RayDesc)0; x = r.TMin;",
        "`RayDesc` has no equivalent",
    ),
    (
        "",
        "RayQuery<RAY_FLAG_NONE> r; r.Proceed();",
        "`RayQuery` has no equivalent",
    ),
    (
        "Texture2D one; Texture2D two;",
        "Texture2D t; if (x > 0) t = one; else t = two; x = t[uint2(0, 0)].x;",
        "on every path",
    ),
    (
        "struct S { Texture2D t; }; S s;",
        "x = s.t[uint2(0, 0)].x;",
        "a struct with a resource",
    ),
    (
        "cbuffer B { float a; float16_t b; float c; };",
        "x = a;",
        "16-bit",
    ),
    (
        "int i; void f(inout float a) { a = 1; } void f(float4 a) {}",
        "float2 v = 0; f(v.yx[i]); x = v.x;",
        "a computed index of a swizzle",
    ),
    (
        "",
        "x = 5000000000 * 2;",
        "`10000000000` does not fit in 32 bits",
    ),
    (
        "",
        "x = 0x100000000;",
        "`0x100000000` does not fit in 32 bits",
    ),
    (
        "uint u; static const uint HALF = 32;",
        "uint64_t p = (uint64_t)u * 6u; x = (uint)(p >> HALF);",
        "a shift by 32 bits or more",
    ),
    (
        "uint u;",
        "int64_t p = u; p <<= 40; x = (uint)p;",
        "a shift by 32 bits or more",
    ),
];

#[test]
fn an_unsupported_part_is_an_error_when_the_entry_point_needs_it() {
    for (declaration, body, message) in PARTS {
        let shader = |body: &str| {
            format!("{declaration}\nfloat4 main() : SV_Target {{ float x = 0; {body} return x; }}")
        };
        let found = errors(&shader(body));
        assert_eq!(found.len(), 1, "{declaration} {body}: {found:?}");
        assert!(
            found[0].contains(message),
            "{declaration} {body}: {found:?}"
        );
        assert_eq!(errors(&shader("")), [""; 0], "{declaration}");
        let helper = format!("{declaration} void unused() {{ float x = 0; {body} }}");
        let source = format!("{helper}\nfloat4 main() : SV_Target {{ return 1; }}");
        assert_eq!(errors(&source), [""; 0], "{source}");
    }
}

#[test]
fn a_diagnostic_tells_a_missing_translation_from_wrong_code() {
    let kinds = |source: &str| -> Vec<bool> {
        let problems = problems(source);
        problems.iter().map(|d| d.unsupported).collect()
    };
    let main = "float4 main() : SV_Target {";
    for (declaration, body, _) in PARTS {
        let source = format!("{declaration} {main} float x = 0; {body} return x; }}");
        assert_eq!(kinds(&source), [true], "{source}");
    }
    for source in [
        "float4 main(float4 v : SV_ViewID) : SV_Target { return v; }".to_string(),
        format!("struct S {{ float a; ~S() {{}} }}; {main} return 1; }}"),
    ] {
        assert_eq!(kinds(&source), [true], "{source}");
    }
    for source in [
        format!("{main} return nope; }}"),
        format!("groupshared float g; {main} return g; }}"),
        format!("float f(int n) {{ return n ? f(n - 1) : 1; }} {main} return f(3); }}"),
        "float4 main(float4 v) : SV_Target { return v; }".to_string(),
    ] {
        assert_eq!(kinds(&source), [false], "{source}");
    }
}

#[test]
fn an_unsupported_part_is_found_through_values_of_globals() {
    let s = "struct S { SubpassInput a; };";
    for source in [
        format!("{s} float f() {{ S s = (S)0; return 1; }} static float g = f(); BODY g; }}"),
        format!("{s} static const uint n = ((S)0).a; BODY n; }}"),
        format!("{s} static const uint n = ((S)0).a; BODY 1; float a[n]; }}"),
        format!("{s} float f(float a = ((S)0).a) {{ return a; }} BODY f(); }}"),
    ] {
        let source = source.replace("BODY", "float4 main() : SV_Target { return");
        let found = errors(&source);
        assert_eq!(found.len(), 1, "{source}: {found:?}");
        assert!(
            found[0].contains("`SubpassInput` has no equivalent"),
            "{source}: {found:?}"
        );
    }
}

#[test]
fn the_uniforms_after_an_unsupported_one_have_no_offset() {
    let shader = |globals: &str, value: &str| {
        errors(&format!(
            "struct S {{ SubpassInput a; }}; {globals} float4 main() : SV_Target {{ return {value}; }}"
        ))
    };
    assert_eq!(shader("float before; S s; float after;", "before"), [""; 0]);
    let found = shader("float before; S s; float after;", "after");
    assert!(
        found[0].contains("`SubpassInput` has no equivalent"),
        "{found:?}"
    );
    // These take no place in the buffer.
    for other in [
        "static S s;",
        "groupshared S s;",
        "Texture2D t[];",
        "BlendState b;",
    ] {
        assert_eq!(
            shader(&format!("{other} float after;"), "after"),
            [""; 0],
            "{other}"
        );
    }
    let texture = "S s; Texture2D t; static float x = 1; groupshared float y;";
    assert_eq!(shader(texture, "t[uint2(0, 0)] * x"), [""; 0]);
}

#[test]
fn an_unsupported_entry_point_is_an_error() {
    let found = errors("struct S { SubpassInput a; }; float4 main(S s) : SV_Target { return 1; }");
    assert_eq!(found, ["`SubpassInput` has no equivalent in WGSL"]);
}

#[test]
fn a_name_with_an_error_in_its_declaration_is_not_reported_again() {
    let source = "static float a = nothing; static const float b = a + 1; other f() { return 1; }
        struct S { other x; }; S s;
        float4 main() : SV_Target {
            float x = missing; float y = x; for (int i = none; i < 4; i++) y += i;
            return x + y + a + b + f() + s.x;
        }";
    let mut found = errors(source);
    found.sort();
    let unknown = [
        "name `missing`",
        "name `none`",
        "name `nothing`",
        "type `other`",
    ];
    found.dedup();
    assert_eq!(found, unknown.map(|what| format!("unknown {what}")));
    let many = format!("float4 main() : SV_Target {{ {} }}", "a = 1; ".repeat(300));
    assert_eq!(errors(&many).len(), 100);
}

#[test]
fn errors_after_an_unsupported_part_are_not_reported() {
    let source =
        "struct S { SubpassInput a; }; float4 main() : SV_Target { S s; return missing(s); }";
    assert_eq!(errors(source), ["`SubpassInput` has no equivalent in WGSL"]);
}

#[test]
fn wrong_code_is_an_error_in_every_function() {
    let found = errors("void f() { undeclared(); } float4 main() : SV_Target { return 1; }");
    assert_eq!(found, ["unknown function `undeclared` with 0 arguments"]);
}

#[test]
fn an_attribute_that_is_dropped_and_can_change_the_result_is_a_warning() {
    let main = "float4 main() : SV_Target";
    let struct_ = "struct S { float a; };";
    for (name, source) in [
        ("WaveSize", format!("[WaveSize(4)] {main} {{ return 1; }}")),
        (
            "earlydepthstencil",
            format!("[earlydepthstencil] {main} {{ return 1; }}"),
        ),
        (
            "WaveOpsIncludeHelperLanes",
            format!("[WaveOpsIncludeHelperLanes] {main} {{ return 1; }}"),
        ),
        (
            "vk::index",
            format!("[[vk::index(1)]] {main} {{ return 1; }}"),
        ),
        (
            "vk::push_constant",
            format!("[[vk::push_constant]] cbuffer C {{ float a; }}; {main} {{ return a; }}"),
        ),
        (
            "vk::push_constant",
            format!(
                "{struct_} [[vk::push_constant]] ConstantBuffer<S> c; {main} {{ return c.a; }}"
            ),
        ),
        (
            "vk::offset",
            format!("cbuffer C {{ [[vk::offset(16)]] float a; }}; {main} {{ return a; }}"),
        ),
        (
            "vk::offset",
            format!(
                "struct T {{ [[vk::offset(16)]] float a; }}; ConstantBuffer<T> c; {main} {{ return c.a; }}"
            ),
        ),
        (
            "vk::constant_id",
            format!("[[vk::constant_id(0)]] static const float a = 1; {main} {{ return a; }}"),
        ),
    ] {
        assert_eq!(errors(&source), [""; 0], "{source}");
        let warnings = diagnostics(&source, Severity::Warning);
        assert_eq!(warnings.len(), 1, "{source}: {warnings:?}");
        let start = format!("`{name}` has no effect: ");
        assert!(warnings[0].message.starts_with(&start), "{warnings:?}");
    }
}

#[test]
fn a_warning_counts_only_where_the_entry_point_gets() {
    let main = "float4 main() : SV_Target";
    for (parts, used, unused) in [
        ("struct S { uint64_t a; };", "S s = (S)0;", ""),
        (
            "struct S { uint64_t a; }; struct T { S s; };",
            "T t = (T)0;",
            "",
        ),
        ("typedef double D;", "D d = 1;", ""),
        ("static const double d = 2;", "float x = float(d);", ""),
        ("double f() { return 1; }", "f();", ""),
        ("void f(double d) {}", "f(1);", ""),
        ("void f() { double d = 1; }", "f();", ""),
        ("int f(int a) { return a / 0; }", "f(1);", ""),
        (
            "template<typename T> struct S { double d; T t; };",
            "S<float> s = (S<float>)0;",
            "",
        ),
        (
            "struct P { float a; }; ConstantBuffer<P> c; [[vk::push_constant]] ConstantBuffer<P> p;",
            "float x = p.a;",
            "float x = c.a;",
        ),
    ] {
        for (body, count) in [(used, 1), (unused, 0)] {
            let source = format!("{parts} {main} {{ {body} return 1; }}");
            let warnings = diagnostics(&source, Severity::Warning);
            assert_eq!(errors(&source), [""; 0], "{source}");
            assert_eq!(warnings.len(), count, "{source}: {warnings:?}");
        }
    }
    let placed = "struct P { float a; }; [[vk::push_constant]] ConstantBuffer<P> p : register(b4);";
    let source = format!("{placed} {main} {{ return p.a; }}");
    assert!(diagnostics(&source, Severity::Warning).is_empty());
}
