//! Resources in local variables, in structs and in the results of functions, which WGSL
//! does not have. FXC (`ps_5_0`) and DXC (`ps_6_0`) take each shader without an error here.

use naga::valid::{Capabilities, ValidationFlags, Validator};
use wgslift::{Dialect, Options, Stage, translate};

const GLOBALS: &str = "Texture2D a, b, many[3]; SamplerState s, r; cbuffer C { int k; float4 c; };
    RWStructuredBuffer<uint> u : register(u1);
    struct Tex { Texture2D t; SamplerState s; float4 size; };
    struct Pure { SamplerState s; Texture2D t; };
    struct Outer { float x; Pure p; float y; };";

fn result(functions: &str, body: &str, dialect: Dialect) -> Result<String, String> {
    let source = format!(
        "{GLOBALS} {functions}
        float4 main(float2 uv : TEXCOORD0) : SV_Target {{ {body} }}"
    );
    let options = Options {
        stage: Stage::Fragment,
        dialect,
        ..Options::default()
    };
    let wgsl = match translate("test.hlsl", &source, options) {
        Ok(output) => output.wgsl,
        Err(failed) => return Err(failed.to_string()),
    };
    let module = naga::front::wgsl::parse_str(&wgsl)
        .unwrap_or_else(|e| panic!("{body}\n{}\n{wgsl}", e.emit_to_string(&wgsl)));
    Validator::new(ValidationFlags::all(), Capabilities::default())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{body}\n{}\n{wgsl}", e.emit_to_string(&wgsl)));
    Ok(wgsl)
}

/// Checks that the WGSL of each shader has these parts, in this order.
fn check(cases: &[(&str, &str, &[&str])]) {
    for dialect in [Dialect::d3d11(), Dialect::modern()] {
        for (functions, body, parts) in cases {
            let wgsl = result(functions, body, dialect.clone())
                .unwrap_or_else(|e| panic!("{functions} {body}\n{e}"));
            let mut rest = wgsl.as_str();
            for part in *parts {
                let found = rest.find(part);
                let at = found.unwrap_or_else(|| panic!("{body}: no `{part}` in\n{wgsl}"));
                rest = &rest[at + part.len()..];
            }
        }
    }
}

#[test]
fn a_struct_can_hold_resources() {
    check(&[
        (
            "",
            "Tex x; x.t = a; x.s = s; x.size = c; return x.t.Sample(x.s, uv) * x.size;",
            &[
                "struct Tex {\n    size: vec4<f32>,\n}",
                "textureSample(a, s, uv) * x.size",
            ],
        ),
        (
            "",
            "Pure x = { r, b }; return x.t.Sample(x.s, uv);",
            &["return textureSample(b, r, uv);"],
        ),
        (
            "float4 f(Tex x, float2 uv, float n = 2) { return x.t.Sample(x.s, uv) * x.size * n; }",
            "Tex x = { a, s, c }; Tex y = x; y.t = b; return f(x, uv) + f(y, uv, 3);",
            &[
                "f(x, uv, 2.0f) + f_1(y, uv, 3.0f)",
                "textureSample(a, s",
                "textureSample(b, s",
            ],
        ),
        (
            "float4 g(Pure x, float2 uv) { return x.t.Sample(x.s, uv); }
             float4 f(Pure x, float2 uv) { return g(x, uv) + g(x, 2 * uv); }",
            "Pure x = { s, a }; Pure y = { r, b }; return f(x, uv) + f(y, uv);",
            &[
                "fn f(uv: vec2<f32>)",
                "textureSample(b, r, uv)",
                "textureSample(a, s, uv)",
            ],
        ),
        (
            "float4 f(Outer o, float2 uv) { return o.p.t.Sample(o.p.s, uv) * o.x + o.y; }",
            "Outer o; o.x = 1; o.y = 2; o.p.t = a; o.p.s = s; Outer q = o; q.y = 3;
             return f(o, uv) + f(q, uv);",
            &[
                "struct Outer {\n    x: f32,\n    y: f32,\n}",
                "q.y = 3.0f",
                "o.y",
            ],
        ),
        (
            "struct M { Texture2D t; SamplerState s; float n;
                void init(Texture2D x, SamplerState y) { t = x; s = y; n = 2; }
                float4 get(float2 uv) { return t.Sample(s, uv) * n; } };",
            "M m; m.init(b, r); return m.get(uv);",
            &[
                "fn M_init(this_: ptr<function, M>)",
                "textureSample(b, r, uv)",
            ],
        ),
        (
            "struct All { Texture2D t[3]; };",
            "All x; x.t = many; return x.t[1].Sample(s, uv);",
            &["textureSample(many_1, s, uv)"],
        ),
        (
            "struct R { RWStructuredBuffer<uint> b; uint n; };",
            "R x; x.b = u; x.n = 1; x.b[x.n] = 5; uint old; InterlockedAdd(x.b[0], 2, old);
             return x.b[2] + old;",
            &["atomicStore(&u[", "atomicAdd(&u[0", "atomicLoad(&u[2"],
        ),
    ]);
}

#[test]
fn a_buffer_in_a_struct_has_its_methods() {
    check(&[
        (
            "RWByteAddressBuffer w : register(u2);
             struct Bytes { RWByteAddressBuffer b[2]; RWByteAddressBuffer c; };",
            "Bytes x; x.c = w; x.c.Store(8, 3u); uint old; x.c.InterlockedOr(0, 4, old);
             return x.c.Load(12) + old;",
            &["atomicStore(&w[2", "atomicOr(&w[0", "atomicLoad(&w["],
        ),
        (
            "AppendStructuredBuffer<uint> p : register(u2); ConsumeStructuredBuffer<uint> q : register(u3);
             struct Both { AppendStructuredBuffer<uint> a; ConsumeStructuredBuffer<uint> c; };",
            "Both x; x.a = p; x.c = q; x.a.Append(7); return x.c.Consume();",
            &["atomicAdd(&p_counter", "p[", "atomicSub(&q_counter"],
        ),
        (
            "RWTexture2D<float4> w : register(u2); struct Image { RWTexture2D<float4> t; };",
            "Image x; x.t = w; x.t[uint2(1, 2)] = 1; x.t[uint2(1, 2)].x = 3; return 0;",
            &["textureStore(w, vec2<u32>(1u, 2u)", "textureLoad(w", "textureStore(w"],
        ),
    ]);
}

#[test]
fn a_variable_can_name_another_resource_later() {
    check(&[
        (
            "",
            "Texture2D t = a; float4 x = t.Sample(s, uv); t = b; return x + t.Sample(s, uv);",
            &["textureSample(a, s, uv)", "textureSample(b, s, uv)"],
        ),
        (
            "struct R { RWStructuredBuffer<uint> b; };",
            "RWStructuredBuffer<uint> x; x = u; x[0] = 1; R y; y.b = x;
             RWStructuredBuffer<uint> z = y.b; return z[1];",
            &["u[0i] = 1u;", "u[1i]"],
        ),
        (
            "",
            "Texture2D t; if (uv.x > 0.5) t = b; else t = b; return t.Sample(s, uv);",
            &["textureSample(b, s, uv)"],
        ),
        (
            "",
            "Texture2D t = a; if (false) t = b; return t.Sample(s, uv);",
            &["textureSample(a, s, uv)"],
        ),
        (
            "static const bool first = false; static const int n = 2;",
            "Texture2D t = first ? a : b; SamplerState q = k > 0 ? r : r;
             return t.Sample(q, uv) + (n > 1 ? a : b).Sample(first ? r : s, uv);",
            &["textureSample(b, r, uv)", "textureSample(a, s, uv)"],
        ),
        (
            "static bool first = true; static const bool K = true; static Texture2D start = K ? a : b;",
            "const int2 n = int2(1, 3); bool q = n.x == 1; static const float x = 0.5; Texture2D t = n.y > 2 ? b : a;
             float4 c = t.Sample(s, uv); if (q && x < 1 && first) t = many[1];
             return c + t.Sample(s, uv) + start.Sample(r, uv);",
            &[
                "textureSample(b, s, uv)",
                "textureSample(many_1, s, uv)",
                "textureSample(a, r, uv)",
            ],
        ),
        (
            "",
            "float4 x = 0; for (int i = 0; i < 2; i++) { Tex y = { a, s, c }; y.size += i;
             x += y.t.SampleLevel(y.s, uv, 0) * y.size; } return x;",
            &["textureSampleLevel(a, s, uv, 0.0f)"],
        ),
        (
            "",
            "Texture2D t[2] = { a, b }; t[0] = b; return t[0].Sample(s, uv) + t[1].Sample(r, uv);",
            &["textureSample(b, s, uv)", "textureSample(b, r, uv)"],
        ),
        (
            "",
            "Texture2D t[2] = { a, b }; const int i = 1; return t[i].Sample(s, uv);",
            &["textureSample(b, s, uv)"],
        ),
        (
            "static const Texture2D other = b;",
            "return other.Sample(s, uv);",
            &["textureSample(b, s, uv)"],
        ),
    ]);
}

#[test]
fn a_function_can_give_a_resource() {
    check(&[
        (
            "Texture2D get(int i) { return a; } Texture2D same(Texture2D t) { return t; }",
            "return get(1).Sample(s, uv) + same(b).Sample(s, uv);",
            &["textureSample(a, s, uv)", "textureSample(b, s, uv)"],
        ),
        (
            "Texture2D get() { return a; } Tex both() { Tex x; x.t = b; x.s = s; x.size = 1; return x; }
             struct Base { float2 size; Texture2D get() { return b; } }; struct Set : Base { float x; };
             struct Other { float2 size; SamplerState get() { return s; } };",
            "Set set; return get()[uint2(1, 2)] + both().t[uint2(3, 4)] + set.get()[uint2(5, 6)];",
            &["(a, vec2<u32>(1u, 2u)", "(b, vec2<u32>(3u, 4u)", "(b, vec2<u32>(5u, 6u)"],
        ),
        (
            "RWByteAddressBuffer w : register(u2); RWByteAddressBuffer get() { return w; }",
            "get().Store(4, 5u); return 0;",
            &["w[1u] = 5u;"],
        ),
        (
            "RWByteAddressBuffer w : register(u2); struct Pair { RWByteAddressBuffer raw; uint at; };
             Pair pair(uint at) { Pair p; p.raw = w; p.at = at; return p; }",
            "pair(8).raw.Store(pair(4).at, 5u); return 0;",
            &["let v_1: u32 = pair(4u).at;", "w[v_1 >> 2u] = 5u;"],
        ),
        (
            "RWTexture2D<float4> w : register(u2); RWTexture2D<float4> get() { return w; }",
            "get()[uint2(1, 2)] = c; return 0;",
            &["textureStore(w, vec2<u32>(1u, 2u), "],
        ),
        (
            "RWStructuredBuffer<uint> get() { return u; }
             uint add(out uint old) { InterlockedAdd(get()[0], 5, old); return 0; }",
            "uint old; return u[0] + add(old) + old;",
            &["let v_2: u32 = select(u32(), atomicLoad(&u[0", "= add("],
        ),
        (
            "RWStructuredBuffer<uint> get() { return u; }
             uint add(RWStructuredBuffer<uint> x, out uint old) { old = x[0]; x[0] = old + 5; return 0; }",
            "uint old; return u[0] + add(get(), old) + old;",
            &["let v_2: u32 = select(u32(), u[0", "= add(&v)"],
        ),
        (
            "RWStructuredBuffer<uint> w : register(u2);
             uint add(RWStructuredBuffer<uint> x, out uint old) { x = u; old = x[0]; x[0] = 5; return 0; }",
            "uint old; return u[0] + add(w, old) + old;",
            &["let v_2: u32 = select(u32(), u[0", "= add(&v)"],
        ),
        (
            "struct A { float v; float get() { return v; } };
             struct B { float v; float get() { v += 1; return v; } };
             StructuredBuffer<A> d; float f(StructuredBuffer<A> x) { return x[0].get(); }",
            "B b; b.v = 1; return f(d) + b.get();",
            &["d[0"],
        ),
        (
            "Tex make(Texture2D t, SamplerState s, float4 size)
                { Tex x; x.t = t; x.s = s; x.size = size; return x; }
             float4 f(Tex x, float2 uv) { return x.t.Sample(x.s, uv) * x.size; }",
            "return f(make(a, s, c), uv) + f(make(b, r, 2), uv);",
            &[
                "f(make(C.c), uv)",
                "textureSample(a, s, uv)",
                "textureSample(b, r, uv)",
            ],
        ),
        (
            "static float n; Texture2D get() { n += 1; return a; }",
            "Texture2D t = get(); return t.Sample(s, uv) + n;",
            &["    get_();\n", "textureSample(a, s, uv)"],
        ),
        (
            "void get(out Texture2D t, out Pure p) { t = a; p.t = b; p.s = r; }",
            "Texture2D t; Pure p; get(t, p); return t.Sample(s, uv) + p.t.Sample(p.s, uv);",
            &["textureSample(a, s, uv)", "textureSample(b, r, uv)"],
        ),
        (
            "void swap(inout Texture2D x, inout Texture2D y) { Texture2D t = x; x = y; y = t; }",
            "Texture2D x = a, y = b; swap(x, y); return x.Sample(s, uv) + y.Sample(r, uv);",
            &["textureSample(b, s, uv)", "textureSample(a, r, uv)"],
        ),
    ]);
}

#[test]
fn a_parameter_can_name_another_resource_later() {
    check(&[
        (
            "float4 f(Texture2D t, SamplerState p) { t = b; p = r; return t.Sample(p, 0.5); }",
            "return f(a, s);",
            &["textureSample(b, r, vec2<f32>(0.5f))"],
        ),
        (
            "RWStructuredBuffer<uint> w : register(u2);
             void f(RWStructuredBuffer<uint> x) { x[0] = 1; x = w; x[0] = 2; }",
            "f(u); return 0;",
            &["u[0i] = 1u", "w[0i] = 2u"],
        ),
    ]);
}

#[test]
fn the_size_of_a_buffer_is_known_next_to_a_local_resource() {
    check(&[(
        "ByteAddressBuffer raw; uint f(StructuredBuffer<uint> x) { uint n, m; x.GetDimensions(n, m); return n; }
         StructuredBuffer<uint> d;",
        "uint n; raw.GetDimensions(n); Texture2D t = a; StructuredBuffer<uint> x = d;
         return t.Sample(s, uv) * n + f(x);",
        &["arrayLength(&raw)", "arrayLength(&d)"],
    )]);
}

#[test]
fn an_index_can_come_from_another_block_or_function() {
    check(&[
        (
            "",
            "Texture2D t; { int j = k & 1; t = many[j]; } return t.Sample(s, uv);",
            &["many_at(C.k & 1i, uv)"],
        ),
        (
            "Texture2D get(int i) { int j = min(i * 2, 2); return many[j]; }",
            "int i = 0; if (k > 1) i = k; float4 x = get(i).Sample(s, uv); i = 7; return x * i;",
            &["let v: i32 = i;", "many_at(min(v * 2i, 2i), uv)"],
        ),
        (
            "struct Mat { int i; Texture2D get() { return many[i]; } };",
            "Mat m; m.i = k; Texture2D t = m.get(); m.i = 0; return t.Sample(s, uv) * m.i;",
            &["let v: Mat = m;", "m.i = 0i", "many_at(v.i, uv)"],
        ),
        (
            "void get(int i, out Texture2D t, out float2 p) { t = many[i]; p = i; }",
            "Texture2D t; float2 p; get(k, t, p); return t.Sample(s, p);",
            &["let v_2: i32 = C.k;", "many_at(v_2, p)"],
        ),
    ]);
}

#[test]
fn a_resource_that_is_not_known_is_an_error() {
    for (functions, body, message) in [
        (
            "",
            "Texture2D t; { int j = u[0]; t = many[j]; u[0] = 1; } return t.Sample(s, uv);",
            "or its index is not known here",
        ),
        (
            "Texture2D get(int i) { i++; return many[i]; }",
            "return get(k).Sample(s, uv);",
            "or its index is not known here",
        ),
        (
            "StructuredBuffer<uint> d; void f(StructuredBuffer<uint> x) { x[0] = 1; }",
            "f(d); return 0;",
            "this resource cannot be written",
        ),
        (
            "StructuredBuffer<uint> d; void inc(inout uint x) { x++; } void inc(inout float x) { x++; }
             void f(StructuredBuffer<uint> x) { inc(x[0]); }",
            "f(d); return 0;",
            "no `inc` takes arguments of these types",
        ),
        (
            "",
            "Texture2D t; return t.Sample(s, uv);",
            "`t` has no value here",
        ),
        (
            "",
            "Tex x; x.t = a; return x.t.Sample(x.s, uv);",
            "`x.s` has no value here",
        ),
        (
            "",
            "Tex x = (Tex)0; return 0;",
            "cannot convert int to a struct",
        ),
        (
            "",
            "Texture2D t = k > 0 ? a : b; return t.Sample(s, uv);",
            "is not the same resource on every path",
        ),
        (
            "",
            "return (k > 0 ? many[asuint(0.0) >> 31] : many[asuint(-0.0) >> 31]).Sample(s, uv);",
            "is not the same resource on every path",
        ),
        (
            "",
            "Texture2D t; if (k > 0) t = a; else t = b; return t.Sample(s, uv);",
            "`t` is not the same resource on every path",
        ),
        (
            "",
            "Texture2D t; float4 x = 0; for (int i = 0; i < 4; i++) { t = a; if (i == k) break;
             t = b; x += t.SampleLevel(s, uv, 0); } return x + t.SampleLevel(s, uv, 0);",
            "`t` is not the same resource on every path",
        ),
        (
            "",
            "Texture2D t = a; float4 x = 0; for (int i = 0; i < 2; i++) { x += t.Sample(s, uv);
             t = b; } return x;",
            "in the next pass of a loop",
        ),
        (
            "static float n; Texture2D get() { n += 1; return a; }",
            "return get().Sample(s, uv);",
            "has another effect",
        ),
        (
            "struct Pair { RWStructuredBuffer<uint> list; uint at; };
             Pair write(Pair p) { p.list[0] = 5; return p; }",
            "Pair p; p.list = u; p.at = 1; return write(p).list[1];",
            "has another effect",
        ),
        ("", "return sizeof(Tex);", "a struct has no size"),
    ] {
        for dialect in [Dialect::d3d11(), Dialect::modern()] {
            let error = result(functions, body, dialect).expect_err(body);
            assert!(error.contains(message), "{body}: {error}");
        }
    }
}

#[test]
fn a_part_of_a_buffer_from_a_function_or_a_choice_is_a_place() {
    check(&[
        (
            "struct Q { uint q[2]; uint w; }; RWStructuredBuffer<Q> list : register(u2);
             RWStructuredBuffer<Q> get() { return list; }",
            "get()[1].q[1] = 5; get()[2].w = 6; return get()[1].q[0];",
            &["list[1i].q[1i] = 5u;", "list[2i].w = 6u;", "list[1i].q[0i]"],
        ),
        (
            "RWStructuredBuffer<uint> w : register(u2); static const bool first = true;",
            "InterlockedAdd((first ? u : w)[1], 1); return 0;",
            &["atomicAdd(&u[1i], 1u)"],
        ),
    ]);
}

#[test]
fn a_function_can_pass_a_buffer_through() {
    check(&[(
        "RWStructuredBuffer<uint> same(RWStructuredBuffer<uint> x) { return x; }",
        "u[2] = same(u)[1]; return u[2];",
        &["u[2i] = ", "u[1i]"],
    )]);
}

#[test]
fn a_buffer_with_two_names_is_read_before_its_store() {
    for f in [
        "uint f(RWStructuredBuffer<uint> x) { return x[0] + (u[0] = 5); }",
        "struct R { RWStructuredBuffer<uint> b; };
         uint f(RWStructuredBuffer<uint> x) { R y; y.b = x; return y.b[0] + (u[0] = 5); }",
    ] {
        check(&[(
            f,
            "return f(u);",
            &["let v: u32 = ", "u[0i] = 5u", "return v + "],
        )]);
    }
}

#[test]
fn a_plain_sampler_in_a_struct_can_be_a_sampler_state() {
    check(&[(
        "sampler old; struct Old { sampler s; Texture2D t; };",
        "Old x; x.s = old; x.t = a; return x.t.Sample(x.s, uv);",
        &["textureSample(a, old, uv)"],
    )]);
}

#[test]
fn a_const_buffer_can_have_new_elements_in_dxc() {
    let functions = "void f(const RWStructuredBuffer<uint> x) { x[0] = 1; }";
    let body = "const RWStructuredBuffer<uint> x = u; x[1] = 2; f(x); return 1;";
    let wgsl = result(functions, body, Dialect::modern()).expect(body);
    assert!(
        wgsl.contains("u[0i] = 1u;") && wgsl.contains("u[1i] = 2u;"),
        "{wgsl}"
    );
    let error = result(functions, body, Dialect::d3d11()).expect_err(body);
    assert!(error.contains("`x` is `const`"), "{error}");
}

#[test]
fn functions_with_other_nan_values_are_not_shared() {
    let functions = "uint f(Texture2D x, float v) { return asuint(v) + uint(x.Load(0).x); }";
    let body = "uint n = 0; [unroll] for (int i = 0; i < 2; i++) {
        float v = asfloat(0x7fc00001u + i);
        n += f(many[k], v) + uint(a.SampleLevel(s, uv, 0, int2(i, asuint(v) & 1)).x);
    } return n;";
    let wgsl = result(functions, body, Dialect::modern()).expect("a translation");
    assert!(
        wgsl.contains("| 0x400001u") && wgsl.contains("| 0x400002u"),
        "{wgsl}"
    );
}
