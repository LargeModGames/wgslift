//! A part that wgslift cannot translate is an error only when the entry point needs it.

use wgslift::syntax::{Diagnostic, Severity};
use wgslift::{Dialect, Options, translate};

fn problems(source: &str) -> Vec<Diagnostic> {
    let options = Options {
        dialect: Dialect::modern(),
        ..Options::default()
    };
    let diagnostics = match translate("test.hlsl", source, options) {
        Ok(output) => output.diagnostics,
        Err(failed) => failed.diagnostics,
    };
    let errors = diagnostics
        .into_iter()
        .filter(|d| d.severity == Severity::Error);
    errors.collect()
}

fn errors(source: &str) -> Vec<String> {
    problems(source).into_iter().map(|d| d.message).collect()
}

/// Declarations that the shader needs with the first body, and not with the second.
const PARTS: [(&str, &str, &str); 22] = [
    (
        "struct S { Texture2D a; };",
        "S s = (S)0;",
        "resources in structs",
    ),
    ("struct S { Texture2D t; };", "S s;", "resources in structs"),
    (
        "typedef struct { Texture2D a; } T; T f();",
        "f();",
        "resources in structs",
    ),
    (
        "struct S { Texture2D a; }; void f(S s) {}",
        "S s; f(s);",
        "resources in structs",
    ),
    (
        "struct S { Texture2D a; static const int n = 3; };",
        "x = S::n;",
        "resources in structs",
    ),
    (
        "struct S { Texture2D a; static int f() { return 1; } };",
        "x = S::f();",
        "resources in structs",
    ),
    (
        "Texture2D all[];",
        "x = all[0][uint2(0, 0)].x;",
        "without a size",
    ),
    (
        "Texture2D one; Texture2D two;",
        "Texture2D t = one; t = two; x = t[uint2(0, 0)].x;",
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
        "Texture2D one;",
        "Texture2D t; t = one; x = t[uint2(0, 0)].x;",
        "without a value",
    ),
    (
        "Texture2D one; static Texture2D t = one;",
        "x = t[uint2(0, 0)].x;",
        "`static` resource",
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
    let s = "struct S { Texture2D a; };";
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
            found[0].contains("resources in structs"),
            "{source}: {found:?}"
        );
    }
}

#[test]
fn the_uniforms_after_an_unsupported_one_have_no_offset() {
    let shader = |globals: &str, value: &str| {
        errors(&format!(
            "struct S {{ Texture2D a; }}; {globals} float4 main() : SV_Target {{ return {value}; }}"
        ))
    };
    assert_eq!(shader("float before; S s; float after;", "before"), [""; 0]);
    let found = shader("float before; S s; float after;", "after");
    assert!(found[0].contains("resources in structs"), "{found:?}");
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
    let found = errors("struct S { Texture2D a; }; float4 main(S s) : SV_Target { return 1; }");
    assert_eq!(found, ["resources in structs are not supported yet"]);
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
    let source = "struct S { Texture2D a; }; float4 main() : SV_Target { S s; return missing(s); }";
    assert_eq!(
        errors(source),
        ["resources in structs are not supported yet"]
    );
}

#[test]
fn wrong_code_is_an_error_in_every_function() {
    let found = errors("void f() { undeclared(); } float4 main() : SV_Target { return 1; }");
    assert_eq!(found, ["unknown function `undeclared` with 0 arguments"]);
}
