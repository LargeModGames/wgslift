//! The layout of constant buffers, as FXC and DXC report it.

use naga::TypeInner;
use naga::valid::{Capabilities, ValidationFlags, Validator};
use wgslift::reflection::{BindingKind, Layout, LayoutType, Member};
use wgslift::{Dialect, Options, translate};

const STRUCTS: &str = "struct S1{float a;}; struct S2{float2 a;float b;}; struct S3{float3 a;};
    struct S4{float4 a;}; struct S5{float4 a;float b;}; struct SA{float a[2];};
    struct N{S1 s;float b;}; struct NN{float2 p;S5 s;float q;}; struct M{float3x3 m;float b;};
    struct A1{float a;float2 b;}; struct A2{float3 a;float2 b;}; struct A3{float a;};
    struct A4{row_major float1x2 m;}; struct A5{row_major float1x2 m;float b;}; struct A6{float2 a;};
    struct A7{A3 t[2];float b;}; struct A8{float3 a[2];float b;};
    struct P1{min16float a;}; struct P2{min16float a;float b;}; struct P3{P2 s;min16float c;};
    struct R1{float a;row_major float1x3 m;}; struct R2{float a;row_major float3x1 m;};
    struct R3{float2 a;row_major float3x1 m;}; struct R4{float a;bool2x1 m;};";

/// Members of a constant buffer that ends in `float zz;` (at c9 after a `packoffset`), and what FXC reports: the
/// offset and size of each variable, and the offset of each field of a struct.
const ROWS: &[(&str, &str)] = &[
    ("float a;float3 b;", "a@0:4 b@4:12 zz@16:4"),
    ("float2 a;float3 b;", "a@0:8 b@16:12 zz@28:4"),
    ("float3 a;float b;", "a@0:12 b@12:4 zz@16:4"),
    ("float2 a;float2 b;float c;", "a@0:8 b@8:8 c@16:4 zz@20:4"),
    ("float a;float2 b;float2 c;", "a@0:4 b@4:8 c@16:8 zz@24:4"),
    ("float a[2];", "a[2]@0:20 zz@20:4"),
    ("float a[2];float2 b;", "a[2]@0:20 b@20:8 zz@28:4"),
    ("float2 a[2];float2 b;", "a[2]@0:24 b@24:8 zz@32:4"),
    ("float3 a[2];float b;", "a[2]@0:28 b@28:4 zz@32:4"),
    ("float3 a[2];float2 b;", "a[2]@0:28 b@32:8 zz@40:4"),
    ("float4 a[2];", "a[2]@0:32 zz@32:4"),
    ("float a[3];float3 b;", "a[3]@0:36 b@36:12 zz@48:4"),
    ("float a[2][3];float b;", "a[6]@0:84 b@84:4 zz@88:4"),
    ("float x;float a[1];", "x@0:4 a[1]@16:4 zz@20:4"),
    ("S1 s;", "a@0 zz@4:4"),
    ("float x;S1 s;", "x@0:4 a@16 zz@20:4"),
    ("S3 s;", "a@0 zz@12:4"),
    ("S5 s;", "a@0 b@16 zz@20:4"),
    ("S2 s;", "a@0 b@8 zz@12:4"),
    ("S1 s[2];", "a@0 zz@20:4"),
    ("S3 s[2];", "a@0 zz@28:4"),
    ("S5 s[2];", "a@0 b@16 zz@52:4"),
    ("SA s;", "a[2]@0 zz@20:4"),
    ("N s;", "a@0 b@4 zz@8:4"),
    ("NN s;", "p@0 a@16 b@32 q@36 zz@40:4"),
    ("NN s[2];", "p@0 a@16 b@32 q@36 zz@88:4"),
    ("float x;SA s;", "x@0:4 a[2]@16 zz@36:4"),
    ("column_major float2x2 m;", "m@0:24 zz@24:4"),
    ("row_major float2x2 m;", "m@0:24 zz@24:4"),
    ("column_major float3x3 m;", "m@0:44 zz@44:4"),
    ("row_major float3x3 m;", "m@0:44 zz@44:4"),
    ("column_major float2x3 m;", "m@0:40 zz@40:4"),
    ("row_major float2x3 m;", "m@0:28 zz@28:4"),
    ("column_major float3x2 m;", "m@0:28 zz@28:4"),
    ("row_major float3x2 m;", "m@0:40 zz@40:4"),
    ("column_major float4x3 m;", "m@0:48 zz@48:4"),
    ("row_major float4x3 m;", "m@0:60 zz@60:4"),
    ("column_major float3x4 m;", "m@0:60 zz@60:4"),
    ("row_major float3x4 m;", "m@0:48 zz@48:4"),
    ("column_major float4x1 m;", "m@0:16 zz@16:4"),
    ("row_major float4x1 m;", "m@0:52 zz@52:4"),
    ("column_major float1x4 m;", "m@0:52 zz@52:4"),
    ("row_major float1x4 m;", "m@0:16 zz@16:4"),
    ("column_major float3x1 m;", "m@0:12 zz@12:4"),
    ("row_major float3x1 m;", "m@0:36 zz@36:4"),
    ("column_major float1x3 m;", "m@0:36 zz@36:4"),
    ("row_major float1x3 m;", "m@0:12 zz@12:4"),
    ("column_major float2x1 m;", "m@0:8 zz@8:4"),
    ("row_major float1x2 m;", "m@0:8 zz@8:4"),
    ("column_major float1x1 m;", "m@0:4 zz@4:4"),
    ("float x;row_major float1x2 m;", "x@0:4 m@4:8 zz@12:4"),
    ("float x;column_major float2x1 m;", "x@0:4 m@4:8 zz@12:4"),
    ("float x;row_major float1x3 m;", "x@0:4 m@4:12 zz@16:4"),
    ("column_major float3x3 m[2];", "m[2]@0:92 zz@92:4"),
    ("row_major float2x3 m[2];", "m[2]@0:60 zz@60:4"),
    ("row_major float1x2 m[2];", "m[2]@0:24 zz@24:4"),
    ("M s;", "m@0 b@44 zz@48:4"),
    ("M s[2];", "m@0 b@44 zz@96:4"),
    ("bool a;bool3 b;", "a@0:4 b@4:12 zz@16:4"),
    ("bool a[2];bool b;", "a[2]@0:20 b@20:4 zz@24:4"),
    ("bool2 a;float2 b;", "a@0:8 b@8:8 zz@16:4"),
    ("int a;uint3 b;", "a@0:4 b@4:12 zz@16:4"),
    ("min16float a;min16float b;", "a@0:4 b@4:4 zz@16:4"),
    ("min16float3 a;min16float b;", "a@0:12 b@12:4 zz@16:4"),
    ("min16float a;float b;", "a@0:4 b@16:4 zz@20:4"),
    ("min16int4 a;float b;", "a@0:16 b@16:4 zz@20:4"),
    ("float1 a;float1 b;", "a@0:4 b@4:4 zz@8:4"),
    ("A1 s;", "a@0 b@4 zz@12:4"),
    ("A2 s;", "a@0 b@16 zz@24:4"),
    ("float3 q;A3 s;", "q@0:12 a@16 zz@20:4"),
    ("A4 s;", "m@0 zz@8:4"),
    ("float x;A5 s;", "x@0:4 m@16 b@24 zz@28:4"),
    (
        "row_major float1x2 m;row_major float1x2 n;row_major float1x3 o;",
        "m@0:8 n@8:8 o@16:12 zz@28:4",
    ),
    (
        "row_major float1x2 m;row_major float1x3 n;",
        "m@0:8 n@16:12 zz@28:4",
    ),
    (
        "row_major float2x2 m;float2 b;float c;",
        "m@0:24 b@24:8 c@32:4 zz@36:4",
    ),
    ("row_major bool2x2 m;", "m@0:24 zz@24:4"),
    ("row_major int2x3 m;int b;", "m@0:28 b@28:4 zz@32:4"),
    ("min16float a[2];min16float b;", "a[2]@0:20 b@20:4 zz@32:4"),
    ("min16float a;min16int b;", "a@0:4 b@4:4 zz@16:4"),
    ("min16float a[2];", "a[2]@0:20 zz@32:4"),
    ("P1 s;", "a@0 zz@16:4"),
    ("P1 s;min16float b;", "a@0 b@4:4 zz@16:4"),
    ("P2 s;", "a@0 b@16 zz@20:4"),
    ("P3 s[2];min16float b;", "a@0 b@16 c@32 b@84:4 zz@96:4"),
    (
        "float a;min16float b;float c;",
        "a@0:4 b@16:4 c@32:4 zz@36:4",
    ),
    ("min16float4 a;min16float2 b;", "a@0:16 b@16:8 zz@32:4"),
    (
        "column_major min16float2x2 m;min16float c;",
        "m@0:24 c@24:4 zz@32:4",
    ),
    ("A6 s[2];float2 b;", "a@0 b@24:8 zz@32:4"),
    ("A7 s;float c;", "a@0 b@20 c@24:4 zz@28:4"),
    ("A8 s[2];float c;", "a[2]@0 b@28 c@64:4 zz@68:4"),
    ("float4x4 m;", "m@0:64 zz@64:4"),
    ("matrix m;", "m@0:64 zz@64:4"),
    ("matrix<float,2,3> m;", "m@0:40 zz@40:4"),
    ("vector<float,3> a;", "a@0:12 zz@12:4"),
    ("row_major float4x4 m;float b;", "m@0:64 b@64:4 zz@68:4"),
    (
        "uint a;float2 b;bool c;float3 d;",
        "a@0:4 b@4:8 c@12:4 d@16:12 zz@28:4",
    ),
    ("float a:packoffset(c1);", "a@16:4 zz@144:4"),
    (
        "float a:packoffset(c0.y);float2 b:packoffset(c0.z);",
        "a@4:4 b@8:8 zz@144:4",
    ),
    (
        "float2 a:packoffset(c0.z);float b:packoffset(c0.x);",
        "a@8:8 b@0:4 zz@144:4",
    ),
    ("float4x4 a:packoffset(c2);", "a@32:64 zz@144:4"),
    ("R1 s;", "a@0 m@4 zz@16:4"),
    ("R2 s;", "a@0 m@16 zz@52:4"),
];

/// The same for DXC, where it differs from FXC.
const DXC_ROWS: &[(&str, &str)] = &[
    ("R1 s;", "a@0 m@16 zz@28:4"),
    ("R2 s;", "a@0 m@4 zz@40:4"),
    ("R3 s;", "a@0 m@16 zz@52:4"),
    ("R4 s;", "a@0 m@4 zz@12:4"),
    ("float a;row_major float1x3 m;", "a@0:4 m@4:12 zz@16:4"),
    ("float a;row_major float3x1 m;", "a@0:4 m@16:36 zz@52:4"),
    ("float a;bool2x1 m;", "a@0:4 m@16:8 zz@32:4"),
    ("bool1x1 m;bool1x1 n;", "m@0:4 n@4:4 zz@16:4"),
    ("bool2x2 m;min16float b;", "m@0:24 b@24:4 zz@32:4"),
    ("bool2x2 m[2];", "m[2]@0:56 zz@56:4"),
    ("P1 s;", "a@0 zz@4:4"),
];

/// The offset of the first component of each named value, with array lengths.
fn describe(m: &Member, base: u32, top: bool, out: &mut Vec<String>) {
    let mut len = 1;
    let mut layout: &Layout = &m.layout;
    while let LayoutType::Array {
        len: n, element, ..
    } = &layout.ty
    {
        len *= n;
        layout = element;
    }
    let offset = base + m.offset;
    if let LayoutType::Struct { members, .. } = &layout.ty {
        members.iter().for_each(|f| describe(f, offset, false, out));
        return;
    }
    let array = if len > 1 || !std::ptr::eq(layout, &m.layout) {
        format!("[{len}]")
    } else {
        String::new()
    };
    let size = if top {
        format!(":{}", m.layout.size)
    } else {
        String::new()
    };
    out.push(format!("{}{array}@{offset}{size}", m.name));
}

#[test]
fn constant_buffers_have_the_layout_of_fxc() {
    check_layouts(Dialect::d3d11(), ROWS);
}

#[test]
fn constant_buffers_have_the_layout_of_dxc() {
    check_layouts(Dialect::modern(), DXC_ROWS);
}

fn check_layouts(dialect: Dialect, rows: &[(&str, &str)]) {
    let mut wrong = Vec::new();
    for (members, expected) in rows {
        let last = match members.contains("packoffset") {
            true => ":packoffset(c9)",
            false => "",
        };
        let source = format!(
            "{STRUCTS} cbuffer B {{ {members} float zz{last}; }}
             float4 main() : SV_Target {{ return zz; }}"
        );
        let options = Options {
            dialect: dialect.clone(),
            ..Options::default()
        };
        let out =
            translate("layout.hlsl", &source, options).unwrap_or_else(|e| panic!("{members}: {e}"));
        let BindingKind::UniformBuffer { members: found, .. } = &out.reflection.bindings[0].kind
        else {
            panic!("a uniform buffer");
        };
        let mut text = Vec::new();
        found.iter().for_each(|m| describe(m, 0, true, &mut text));
        if text.join(" ") != *expected {
            wrong.push(format!(
                "{members}\n  want {expected}\n  got  {}",
                text.join(" ")
            ));
        }
        // The WGSL fields with the names of the variables are at the same offsets.
        let module = naga::front::wgsl::parse_str(&out.wgsl).expect(&out.wgsl);
        Validator::new(
            ValidationFlags::all(),
            Capabilities::default() | Capabilities::SHADER_FLOAT16_IN_FLOAT32,
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{members}: {e:?}\n{}", out.wgsl));
        let (_, buffer) = module.global_variables.iter().next().expect("a buffer");
        let TypeInner::Struct {
            members: fields, ..
        } = &module.types[buffer.ty].inner
        else {
            panic!("a struct");
        };
        for f in fields {
            let variable = found.iter().find(|m| f.name.as_ref() == Some(&m.name));
            if let Some(v) = variable.filter(|v| v.offset != f.offset) {
                wrong.push(format!(
                    "{members}\n  {} is at {} in {}",
                    v.name, f.offset, out.wgsl
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn d3d11(source: &str) -> wgslift::Output {
    let options = Options {
        dialect: Dialect::d3d11(),
        ..Options::default()
    };
    translate("layout.hlsl", source, options).unwrap_or_else(|e| panic!("{e}"))
}

fn members(out: &wgslift::Output, name: &str) -> String {
    let binding = out.reflection.bindings.iter().find(|b| b.name == name);
    let BindingKind::UniformBuffer { members, .. } = &binding.expect("a buffer").kind else {
        panic!("a uniform buffer");
    };
    let mut text = Vec::new();
    members.iter().for_each(|m| describe(m, 0, true, &mut text));
    text.join(" ")
}

#[test]
fn dxc_looks_for_minimum_precision_only_outside_of_arrays_and_structs() {
    for (globals, expected) in [
        ("min16float a[2];float b;", "a[2]@0:20 b@20:4 zz@24:4"),
        ("min16float a;float b[2];", "a@0:4 b[2]@16:20 zz@48:4"),
        (
            "float a;min16float b[2];min16float c;",
            "a@0:4 b[2]@16:20 c@48:4 zz@64:4",
        ),
        ("P2 s;min16float c;", "a@0 b@4 c@16:4 zz@32:4"),
        (
            "min16float a;S1 s;min16float c;",
            "a@0:4 a@16 c@32:4 zz@48:4",
        ),
        (
            "min16float a;S1 s[2];min16float c;",
            "a@0:4 a@16 c@36:4 zz@48:4",
        ),
    ] {
        let source = format!(
            "{STRUCTS} cbuffer B {{ {globals} float zz; }}
             float4 main() : SV_Target {{ return zz; }}"
        );
        let out = translate("layout.hlsl", &source, Options::default());
        assert_eq!(members(&out.expect(globals), "B"), expected, "{globals}");
    }
}

#[test]
fn a_global_with_a_register_comes_first() {
    let out = d3d11(
        "float a; float3 b; float c; float2 e : register(c5); float f; int g : register(c1);
         static float s; static const float k = 2;
         float4 main() : SV_Target { return a + b.x + c + e.x + f + g + s + k; }",
    );
    let expected = "a@88:4 b@96:12 c@108:4 e@80:8 f@112:4 g@16:4";
    assert_eq!(members(&out, "$Globals"), expected);
}

#[test]
fn each_buffer_has_its_own_binding() {
    let out = d3d11(
        "struct Light { float3 position; float range; };
         cbuffer Unused { float4 u; }
         ConstantBuffer<Light> light : register(b3, space1);
         cbuffer Frame : register(b2) { float4 tint; float time; }
         float4 main() : SV_Target { return tint * light.range; }",
    );
    let bindings = &out.reflection.bindings;
    let names: Vec<_> = bindings
        .iter()
        .map(|b| (b.binding, b.name.as_str()))
        .collect();
    assert_eq!(names, [(0, "light"), (1, "Frame")]);
    assert_eq!(bindings[0].register.unwrap().to_string(), "b3, space1");
    // The members of `T` are the ones of the buffer, and an unused member keeps its place.
    assert_eq!(members(&out, "light"), "position@0:12 range@12:4");
    assert_eq!(members(&out, "Frame"), "tint@0:16 time@16:4");
    assert!(
        out.wgsl.contains("Frame.tint * vec4<f32>(light.range)"),
        "{}",
        out.wgsl
    );
}

#[test]
fn a_function_can_take_a_constant_buffer() {
    let source = "struct Light { float3 position; float2 range[2]; }; ConstantBuffer<Light> light;
         float far(ConstantBuffer<Light> l) { ConstantBuffer<Light> k = l; return k.range[1].y; }
         float4 main() : SV_Target { return far(light); }";
    let out = translate("test.hlsl", source, Options::default()).expect("it translates");
    assert_eq!(members(&out, "light"), "position@0:12 range[2]@16:24");
    let body = &out.wgsl[out.wgsl.find("fn far").expect("the function")..];
    assert!(body.contains("range[1i].y"), "{}", out.wgsl);
    let source = source.replace("ConstantBuffer", "TextureBuffer");
    translate("test.hlsl", &source, Options::default()).expect("a texture buffer translates");
}

#[test]
fn an_array_of_narrow_matrices_starts_at_a_register() {
    for matrix in ["float4x2", "float2x2", "column_major float2x4"] {
        let source = format!(
            "int a; {matrix} m[4]; struct S {{ int b; {matrix} n[4]; }}; S s;
             float4 main() : COLOR0 {{ return a + m[1][0].x + s.b + s.n[1][0].x; }}"
        );
        let options = Options {
            dialect: Dialect::d3d9_legacy(),
            ..Options::default()
        };
        let wgsl = translate("test.hlsl", &source, options).expect(matrix).wgsl;
        let module = naga::front::wgsl::parse_str(&wgsl).expect(&wgsl);
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), Default::default())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{matrix}\n{}", e.emit_to_string(&wgsl)));
    }
}

#[test]
fn a_computed_index_finds_a_row_in_half_a_register() {
    let read = |declaration: &str, value: &str| {
        let source = format!(
            "{declaration} m[3];
             float4 main(float4 p : TEXCOORD0) : COLOR0 {{ int i = p.x; return {value}; }}"
        );
        let options = Options {
            dialect: Dialect::d3d9_legacy(),
            ..Options::default()
        };
        translate("test.hlsl", &source, options).expect(value).wgsl
    };
    let rows = "mat3x2<f32>(uniforms.m[2i].xy, uniforms.m[2i].zw, uniforms.m[3i].xy)";
    let wgsl = read("float3x2", "m[1][i].x");
    assert!(wgsl.contains(&format!("{rows}[i].x")), "{wgsl}");
    let wgsl = read("column_major float2x3", "m[1][0][i]");
    assert!(wgsl.contains(&format!("transpose({rows})[0i]")), "{wgsl}");
    let wgsl = read("column_major float2x3", "m[1][i].y");
    assert!(wgsl.contains("uniforms.m[2i][i + 2i]"), "{wgsl}");
}

#[test]
fn the_initial_value_of_a_global_is_reflected() {
    let out = d3d11(
        "float2x2 m = { 1, 2, 3, 4 }; const int k[2] = { 5, 6 };
         float4 main() : SV_Target { return m[0][1] + k[1]; }",
    );
    let BindingKind::UniformBuffer { members, .. } = &out.reflection.bindings[0].kind else {
        panic!("a uniform buffer");
    };
    let f = |x: f32| x.to_le_bytes();
    let m = [f(1.0), f(3.0), [0; 4], [0; 4], f(2.0), f(4.0)].concat();
    assert_eq!(members[0].default.as_deref(), Some(m.as_slice()));
    let k = [[5, 0, 0, 0], [0; 4], [0; 4], [0; 4], [6, 0, 0, 0]].concat();
    assert_eq!(members[1].default.as_deref(), Some(k.as_slice()));
}
