//! A part that wgslift cannot translate is an error only when the entry point needs it.

use wgslift::syntax::Severity;
use wgslift::{Dialect, Options, translate};

fn errors(source: &str) -> Vec<String> {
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
    errors.map(|d| d.message).collect()
}

/// Declarations that the shader needs with the first body, and not with the second.
const PARTS: [(&str, &str, &str); 17] = [
    ("struct S { uint a : 4; };", "S s = (S)0;", "bit fields"),
    ("struct S { Texture2D t; };", "S s;", "resources in structs"),
    (
        "typedef struct { uint a : 4; } T; T f();",
        "f();",
        "bit fields",
    ),
    (
        "struct S { uint a : 4; }; void f(S s) {}",
        "S s; f(s);",
        "bit fields",
    ),
    (
        "struct S { uint a : 4; static const int n = 3; };",
        "x = S::n;",
        "bit fields",
    ),
    (
        "struct S { uint a : 4; static int f() { return 1; } };",
        "x = S::f();",
        "bit fields",
    ),
    (
        "Texture2D all[];",
        "x = all[0][uint2(0, 0)].x;",
        "without a size",
    ),
    (
        "RaytracingAccelerationStructure scene;",
        "scene;",
        "no equivalent",
    ),
    (
        "template<typename T> T f(T a) { return a; }",
        "x = f(1.0);",
        "function templates",
    ),
    (
        "template<typename T> T f(T a) { return a; } float f(float a) { return a; }",
        "x = f(1.0);",
        "function templates",
    ),
    (
        "template<typename T> struct S { T a; };",
        "S<float> s;",
        "struct templates",
    ),
    (
        "void deep() { printf(\"a\"); } void f() { deep(); }",
        "f();",
        "strings",
    ),
    (
        "struct S { float a; template<typename T> T f(T b) { return b; } };",
        "S s = (S)0; x = s.f(1);",
        "function templates",
    ),
    (
        "cbuffer B { float a; float16_t b; float c; };",
        "x = a;",
        "16-bit",
    ),
    (
        "template<> float f<int>(int a) { return a; }",
        "x = f<int>(1);",
        "function templates",
    ),
    (
        "template<> struct S<int> { int a; };",
        "S<int> s;",
        "struct templates",
    ),
    (
        "template<int N> using V = vector<int, N>;",
        "V<3> v;",
        "alias templates",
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
fn an_unsupported_part_is_found_through_values_of_globals() {
    let s = "struct S { uint a : 4; };";
    for source in [
        format!("{s} float f() {{ S s = (S)0; return 1; }} static float g = f(); BODY g; }}"),
        format!("{s} static const uint n = ((S)0).a; BODY n; }}"),
        format!("{s} static const uint n = ((S)0).a; BODY 1; float a[n]; }}"),
        format!("{s} float f(float a = ((S)0).a) {{ return a; }} BODY f(); }}"),
    ] {
        let source = source.replace("BODY", "float4 main() : SV_Target { return");
        let found = errors(&source);
        assert_eq!(found.len(), 1, "{source}: {found:?}");
        assert!(found[0].contains("bit fields"), "{source}: {found:?}");
    }
}

#[test]
fn the_uniforms_after_an_unsupported_one_have_no_offset() {
    let shader = |globals: &str, value: &str| {
        errors(&format!(
            "struct S {{ uint a : 4; }}; {globals} float4 main() : SV_Target {{ return {value}; }}"
        ))
    };
    assert_eq!(shader("float before; S s; float after;", "before"), [""; 0]);
    let found = shader("float before; S s; float after;", "after");
    assert!(found[0].contains("bit fields"), "{found:?}");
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
    let found = errors("struct S { uint a : 4; }; float4 main(S s) : SV_Target { return 1; }");
    assert_eq!(found, ["bit fields are not supported yet"]);
    let found = errors("template<typename T> float4 main() : SV_Target { return 1; }");
    assert_eq!(found, ["function templates are not supported yet"]);
}

#[test]
fn errors_after_an_unsupported_part_are_not_reported() {
    let source = "struct S { uint a : 4; }; float4 main() : SV_Target { S s; return missing(s); }";
    assert_eq!(errors(source), ["bit fields are not supported yet"]);
}

#[test]
fn wrong_code_is_an_error_in_every_function() {
    let found = errors("void f() { undeclared(); } float4 main() : SV_Target { return 1; }");
    assert_eq!(found, ["unknown function `undeclared` with 0 arguments"]);
}
