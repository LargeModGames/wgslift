//! The intrinsic functions: results that FXC (`ps_5_0`) and DXC (`ps_6_0`) fold to
//! constants, compared with the result of the translated shader, and wrong calls.
//! `conformance/cases` has the cases for values that are known only at run time.

mod interp;

use interp::{Machine, S, scalars};
use wgslift::{Dialect, Options, translate};

fn d3d9<'a>() -> Options<'a> {
    Options {
        dialect: Dialect::d3d9_legacy(),
        ..Options::default()
    }
}

fn shader(body: &str, dialect: Dialect) -> Result<String, String> {
    let source = format!("float4 main() : SV_Target {{ {body} }}");
    let options = Options {
        dialect,
        ..Options::default()
    };
    match translate("test.hlsl", &source, options) {
        Ok(translation) => Ok(translation.wgsl),
        Err(e) => Err(e.to_string()),
    }
}

/// The messages of the warnings for this body.
fn warnings(body: &str) -> Vec<String> {
    let source = format!("float4 main() : SV_Target {{ {body} }}");
    let options = Options {
        dialect: Dialect::modern(),
        ..Options::default()
    };
    let translation = translate("test.hlsl", &source, options).expect(body);
    let diagnostics = translation.diagnostics.into_iter();
    diagnostics.map(|d| d.message).collect()
}

/// The four components that `float4 main()` with this body returns.
fn run(body: &str, dialect: Dialect) -> Vec<f32> {
    evaluate(&shader(body, dialect).unwrap_or_else(|e| panic!("{body}\n{e}")))
}

/// The components of the result of a pixel shader.
fn evaluate(wgsl: &str) -> Vec<f32> {
    let module = naga::front::wgsl::parse_str(wgsl)
        .unwrap_or_else(|e| panic!("{}\n{wgsl}", e.emit_to_string(wgsl)));
    // `unpack2x16float` is a part of WGSL, but naga makes it optional.
    let capabilities = naga::valid::Capabilities::SHADER_FLOAT16_IN_FLOAT32;
    let mut validator =
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), capabilities);
    if let Err(e) = validator.validate(&module) {
        panic!("{}\n{wgsl}", e.emit_to_string(wgsl));
    }
    let result = Machine::new(&module).run(Vec::new()).expect("a result");
    let float = |s| match s {
        S::F(f) => f,
        other => panic!("{other:?} is not a float"),
    };
    scalars(&result).into_iter().map(float).collect()
}

/// Checks cases that give the same result in every dialect.
fn check(cases: &[(&str, [f32; 4])]) {
    check_in(
        &[Dialect::d3d9_legacy(), Dialect::d3d11(), Dialect::modern()],
        cases,
    );
}

fn check_in(dialects: &[Dialect], cases: &[(&str, [f32; 4])]) {
    for dialect in dialects {
        for (body, expected) in cases {
            let result = run(body, dialect.clone());
            assert_eq!(result, expected, "{body}\n{dialect:?}");
        }
    }
}

/// The components of a global with this value.
fn global(value: &str) -> Vec<f32> {
    let source =
        format!("static const float4 r = {value};\nfloat4 main() : SV_Target {{ return r; }}");
    let translation = translate("test.hlsl", &source, d3d9()).expect(value);
    evaluate(&translation.wgsl)
}

/// Checks that a body is an error with this message.
fn check_errors(cases: &[(&str, &str)]) {
    for (body, message) in cases {
        let error = shader(body, Dialect::modern()).expect_err(body);
        assert!(error.contains(message), "{body}\n{error}");
    }
}

#[test]
fn the_bits_of_a_number_are_counted() {
    check(&[
        (
            "return float4(countbits(255u), countbits(uint2(0,0xffffffff)), countbits(-2));",
            [8., 0., 32., 31.],
        ),
        (
            "int2 a=int2(16,-17); uint2 h=firstbithigh(a); return float4(h, firstbithigh(0x80000001u), firstbithigh(1u));",
            [4., 4., 31., 0.],
        ),
        (
            "return float4(firstbithigh(int(0))==0xffffffff, firstbithigh(int(-1))==0xffffffff, firstbithigh(0u)==0xffffffff, firstbitlow(0u)==0xffffffff);",
            [1.; 4],
        ),
        (
            "return float4(firstbitlow(48u), firstbitlow(int(-8)), firstbitlow(uint2(1,0x80000000)));",
            [4., 3., 0., 31.],
        ),
        (
            "uint2 r=reversebits(uint2(3,0x10000)); return float4(r>>16, r&0xffff);",
            [49152., 0., 0., 32768.],
        ),
        (
            "return float4(countbits(7.9), firstbithigh(-16.5), firstbitlow(12.0), countbits(true));",
            [3., 3., 2., 1.],
        ),
        (
            "return float4(countbits(uint2x2(1,3,7,15)));",
            [1., 2., 3., 4.],
        ),
    ]);
}

#[test]
fn the_bits_of_a_number_are_read_as_another_type() {
    check(&[
        (
            "return float4(asfloat(0x40490000), asfloat(int2(0x3f800000,0xc0000000)), asfloat(1.5));",
            [3.140625, 1., -2., 1.5],
        ),
        (
            "uint2 b=asuint(float2(1.5,-3)); return float4(b>>16, b&0xffff);",
            [16320., 49216., 0., 0.],
        ),
        (
            "int2 b=asint(float2(-1,0.5)); return float4(b>>16, asint(7u), asuint(int(-1))>>16);",
            [-16512., 16128., 7., 65535.],
        ),
        (
            "float2x2 m=asfloat(uint2x2(0x3f800000,0x40000000,0x40400000,0x40800000)); return float4(m);",
            [1., 2., 3., 4.],
        ),
        (
            "int2x2 m=asint(float2x2(1,2,3,4)); return float4(m[0]>>20,m[1]>>20);",
            [1016., 1024., 1028., 1032.],
        ),
    ]);
}

#[test]
fn a_constant_nan_keeps_its_bits() {
    let dialects = [Dialect::d3d11(), Dialect::modern()];
    check_in(
        &dialects,
        &[
            (
                "float4 e=float4(asfloat(0xffffffffu),asfloat(0x7f800001u),asfloat(0xff812345u),asfloat(-1u)); return float4(asuint(e)>>16);",
                [65535., 32640., 65409., 65535.],
            ),
            (
                "float4 e=float4(asfloat(0x7fc00000u),0.0/0.0,sqrt(-1.0),1.0/0.0); return float4(asuint(e)>>16);",
                [32704., 32704., 32704., 32640.],
            ),
        ],
    );
}

#[test]
fn smoothstep_with_equal_edges_is_a_step() {
    let edges = |low, high| {
        format!("float e=0.5,w=0; return float4(smoothstep({low},{high},float3(0.25,0.5,0.75)),0);")
    };
    for dialect in [Dialect::d3d9_legacy(), Dialect::modern()] {
        for body in [edges("0.5", "0.5"), edges("e-w", "e+w"), edges("e", "0.5")] {
            assert_eq!(run(&body, dialect.clone()), [0., 0., 1., 0.], "{body}");
            let wgsl = shader(&body, dialect.clone()).expect(&body);
            assert!(!wgsl.contains("smoothstep("), "{wgsl}");
        }
        let wgsl = shader(&edges("-0.0", "0.0"), dialect.clone()).expect("it translates");
        assert!(!wgsl.contains("smoothstep("), "{wgsl}");
        let wgsl = shader(&edges("0", "1"), dialect).expect("it translates");
        assert!(wgsl.contains("smoothstep("), "{wgsl}");
    }
}

#[test]
fn pow_of_two_constants_keeps_the_sign_of_the_base() {
    check(&[
        (
            "return float4(pow(-1.75,17),pow(-2,9),pow(-2,7),pow(-2.0,-5));",
            [-13540.878, -512., -128., -0.03125],
        ),
        (
            "return float4(pow(float2(-2,1),float2(9,7)),pow(-0.0,9),pow(-1.0,1e10));",
            [-512., 1., 0., 1.],
        ),
        (
            "return float4(pow(bool4(0,1,0,0),bool4(0,0,1,1)));",
            [1., 1., 0., 0.],
        ),
        (
            "return float4(pow(false,float2(0,0.5)),pow(0.0,2.5),1);",
            [1., 0., 0., 1.],
        ),
    ]);
    assert_eq!(
        global("pow(-2,9)*float4(1,2,3,4)"),
        [-512., -1024., -1536., -2048.]
    );
}

#[test]
fn clamp_of_constants_below_low_is_low() {
    check(&[
        (
            "return float4(clamp(-1.0,0.0,-1.5),clamp(5.0,3.0,1.0),clamp(2.0,3.0,1.0),clamp(0.5,0,1));",
            [0., 1., 3., 0.5],
        ),
        (
            "return float4(clamp(int(-1),int(0),int(-2)),clamp(-1,0u,float3(-1,-1.75,-0.3)));",
            [0.; 4],
        ),
        (
            "float x=2; return float4(clamp(x,3,1),clamp(x,0,1),clamp(5u,3u,2u),clamp(2,3,1));",
            [1., 1., 2., 3.],
        ),
    ]);
}

#[test]
fn a_type_with_another_size_in_wgsl_is_a_warning() {
    for ty in ["uint16_t", "int16_t", "float16_t", "uint64_t"] {
        let expected = [format!("`{ty}` is 32-bit in WGSL")];
        assert_eq!(warnings(&format!("{ty} x = 1; return x;")), expected);
    }
    for ty in ["min16uint", "min16float", "half", "uint32_t"] {
        assert!(
            warnings(&format!("{ty} x = 1; return x;")).is_empty(),
            "{ty}"
        );
    }
}

#[test]
fn half_floats_round_toward_zero() {
    check(&[
        (
            "return float4(f32tof16(1.0), f32tof16(float2(-2.5,65504)), f32tof16(0.0));",
            [15360., 49408., 31743., 0.],
        ),
        (
            "return float4(f32tof16(float4(1.0009765,70000,1e-7,-65520)));",
            [15360., 31743., 1., 64511.],
        ),
        (
            "return float4(f32tof16(float4(1.0015,-1.0015,65519,3e-5)));",
            [15361., 48129., 31743., 503.],
        ),
        (
            "return float4(f32tof16(uint2x2(1,2,3,4)));",
            [15360., 16384., 16896., 17408.],
        ),
        (
            "return f16tof32(uint4(0x3c00,0xc100,0x7bff,0x0001)) * float4(1,1,1,16777216);",
            [1., -2.5, 65504., 1.],
        ),
        (
            "return f16tof32(uint4(0xabcd3c00,0x8000,0,0x4248));",
            [1., 0., 0., 3.140625],
        ),
    ]);
}

#[test]
fn the_class_of_a_float_comes_from_its_bits() {
    let x = "float4 x=asfloat(uint4(0x7fc00000,0xff800000,0x3f800000,0x00000001));";
    let is = |name| format!("{x} return float4({name}(x));");
    // The results of FXC with `/Gis`, and the DXIL specification for `isnormal`.
    let dialects = [Dialect::d3d11(), Dialect::modern()];
    check_in(
        &dialects,
        &[
            (&is("isnan"), [1., 0., 0., 0.]),
            (&is("isinf"), [0., 1., 0., 0.]),
            (&is("isfinite"), [0., 0., 1., 1.]),
            (&is("isnormal"), [0., 0., 1., 0.]),
            ("return float4(isnan(float2x2(1,2,3,4)));", [0.; 4]),
            (
                "return float4(isfinite(1),isinf(uint(2)),isnan(true),isfinite(int(3)));",
                [1., 0., 0., 1.],
            ),
        ],
    );
}

#[test]
fn select_and_or_work_by_component() {
    check(&[
        (
            "return select(bool4(1,0,1,0), float4(1,2,3,4), float4(5,6,7,8));",
            [1., 6., 3., 8.],
        ),
        (
            "return select(int4(2,0,-1,0), 1, float4(5,6,7,8));",
            [1., 6., 1., 8.],
        ),
        (
            "int4 i=int4(1,2,3,4); return select(true, i, 7.5);",
            [1., 2., 3., 4.],
        ),
        (
            "return float4(select(bool2x2(1,0,0,1), int2x2(1,2,3,4), 9));",
            [1., 9., 9., 4.],
        ),
        (
            "return float4(select(bool2(1,0), 5, 6u), select(0.5, true, false), select(false, int(-1), 2));",
            [5., 6., 1., 2.],
        ),
        (
            "return float4(and(bool2(1,0), true), or(bool2(1,0), int2(0,3)));",
            [1., 0., 1., 1.],
        ),
        (
            "return float4(and(bool2x2(1,1,0,0), bool2x2(1,0,1,0)));",
            [1., 0., 0., 0.],
        ),
        (
            "return float4(or(0.5, 0), and(1u, 0), and(2, 4), or(false, false));",
            [1., 0., 1., 0.],
        ),
    ]);
}

#[test]
fn the_types_of_the_arguments_decide_the_type_of_the_result() {
    check(&[
        (
            "return float4(max(true,false)/2, abs(true)/2, clamp(true,false,true)/4, dot(bool3(1,1,1),bool3(1,0,1))/4);",
            [0.5, 0.5, 0.25, 0.5],
        ),
        (
            "return float4(sign(true)/2, max(true,2u)/3, min(true,int(5))/2, mul(true,true)/2);",
            [0., 0., 0., 0.5],
        ),
        (
            "return float4(mad(int(3), int(-4), int(5)), mad(3u, 4u, 5u), mad(true, int(3), int(1)), mad(2, 1.5, 0.25));",
            [-7., 17., 4., 3.25],
        ),
        (
            "return float4(mad(float2x2(1,2,3,4), 2, 1));",
            [3., 5., 7., 9.],
        ),
        (
            "return float4(mad(int3(1,2,3), 2, int4(1,2,3,4)), 0);",
            [3., 6., 9., 0.],
        ),
        (
            "return float4(fmod(7.5,2), fmod(-7.5,2), fmod(7.5,-2), fmod(-7.5,-2));",
            [1.5, -1.5, 1.5, -1.5],
        ),
        (
            "return float4(fmod(int(7),int(4)), fmod(float2x2(5,6,7,8),4)[1], fmod(5.5,float2(2,3)).y);",
            [3., 3., 0., 2.5],
        ),
        (
            "return ldexp(float4(1,-3,0.5,2), int4(3,-1,2,0));",
            [8., -1.5, 2., 2.],
        ),
    ]);
}

#[test]
fn a_scalar_is_a_vector_of_one_component() {
    check(&[
        (
            "return float4(reflect(3.0,2.0), faceforward(3.0,2.0,1.0), faceforward(3.0,-2.0,1.0), refract(0.5,-0.5,0.5));",
            [-21., -3., 3., 0.625],
        ),
        (
            "return float4(distance(3.0,-1.0), length(-2.5), dot(3.0,4.0), refract(0.5,0.25,4.0));",
            [4., 2.5, 12., 0.],
        ),
        (
            "return float4(normalize(-4.0), normalize(0.25), distance(int(2),int(5)), length(int(-3)));",
            [-1., 1., 3., 3.],
        ),
        (
            "return float4(reflect(float2(1,-1), float2(0,1)), faceforward(float2(1,2), float2(1,0), float2(-1,0)));",
            [1., 1., 1., 2.],
        ),
        (
            "return float4(transpose(2.5), transpose(int(3)), transpose(int1x2(4,5)));",
            [2.5, 3., 4., 5.],
        ),
        ("return determinant(3.5);", [3.5; 4]),
        ("return dst(2.0, float4(3,4,5,6));", [1., 8., 2., 6.]),
        ("int4 r=D3DCOLORtoUBYTE4(0.5); return float4(r);", [127.; 4]),
    ]);
}

#[test]
fn intrinsics_take_matrices() {
    // DXC writes the `out` matrices of `modf` and `frexp` transposed, and crashes on
    // `sincos`; these are the results of FXC.
    check(&[
        ("return determinant(float2x3(1,2,3,4,5,6));", [-3.; 4]),
        (
            "return determinant(float4x3(1,2,3,0,1,4,5,6,0,9,9,9));",
            [1.; 4],
        ),
        ("return determinant(int2x2(1,2,3,4));", [-2.; 4]),
        (
            "return float4(transpose(float2x3(1,2,3,4,5,6))[2], transpose(bool2x2(1,0,1,1))[0]);",
            [3., 6., 1., 1.],
        ),
        (
            "float2x2 e; float2x2 m=frexp(float2x2(5,3,0,0.375),e); return float4(m[0],e[0]);",
            [0.625, 0.75, 3., 2.],
        ),
        (
            "float2x2 e; float2x2 m=frexp(float2x2(5,3,0,0.375),e); return float4(m[1],e[1]);",
            [0., 0.75, 0., -1.],
        ),
        (
            "float2x2 w; float2x2 f=modf(float2x2(1.5,-2.25,3,-0.5),w); return float4(f[0],w[0]);",
            [0.5, -0.25, 1., -2.],
        ),
        (
            "float2x2 w; float2x2 f=modf(float2x2(1.5,-2.25,3,-0.5),w); return float4(f[1],w[1]);",
            [0., -0.5, 3., 0.],
        ),
        (
            "float2x2 s,c; sincos(float2x2(0,0,0,0),s,c); return float4(s[0],c[1]);",
            [0., 0., 1., 1.],
        ),
    ]);
}

#[test]
fn an_out_argument_can_be_shorter_and_of_another_type() {
    check(&[
        (
            "float2 w; float2 f=modf(float3(1.5,-2.25,3),w); return float4(f,w);",
            [0.5, -0.25, 1., -2.],
        ),
        (
            "int2 w; float2 f=modf(float2(1.5,-2.25),w); return float4(f,w);",
            [0.5, -0.25, 1., -2.],
        ),
        (
            "int e; float f=frexp(12.0,e); return float4(f,e,0,0);",
            [0.75, 4., 0., 0.],
        ),
        (
            "float4 v=0; sincos(0.0,v.w,v[3]); return v;",
            [0., 0., 0., 1.],
        ),
        (
            "float2 s,c; sincos(0.0,s,c); return float4(s,c);",
            [0., 0., 1., 1.],
        ),
        (
            "int s; float c; sincos(0.0,s,c); return float4(s,c,0,0);",
            [0., 1., 0., 0.],
        ),
    ]);
}

#[test]
fn msad4_sums_the_differences_of_bytes() {
    // The results of FXC; DXC does not fold `msad4`.
    check(&[
        (
            "return float4(msad4(0xff00ff01, uint2(0x04030201,0x08070605), uint4(1,2,3,4)));",
            [505.; 4],
        ),
        (
            "return float4(msad4(0x10203040, uint2(0xffeeddcc,0x01020304), 0));",
            [758., 582., 422., 278.],
        ),
    ]);
}

#[test]
fn bytes_are_packed_in_a_uint() {
    // DXC does not fold these; `packed_bytes.hlsl` compares them with Direct3D 12.
    let cases = [
        (
            "float4(unpack_u8u32(pack_u8(int4(1,256,-1,300))))",
            [1., 0., 255., 44.],
        ),
        (
            "float4(unpack_s8s32(pack_s8(int4(1,-2,200,-129))))",
            [1., -2., -56., 127.],
        ),
        (
            "float4(unpack_u8u32((uint8_t4_packed)0x01020304))",
            [4., 3., 2., 1.],
        ),
        (
            "float4(unpack_u8u16(pack_clamp_u8(int4(-5,256,255,7))))",
            [0., 255., 255., 7.],
        ),
        (
            "float4(unpack_s8s16(pack_clamp_s8(int4(-500,256,-128,7))))",
            [-128., 127., -128., 7.],
        ),
        (
            "float4(dot4add_u8packed(0x01020304u,0x05060708u,10u), dot4add_i8packed(0xff020304u,0x05fa0708u,10), 0, 0)",
            [80., 46., 0., 0.],
        ),
    ];
    for (value, expected) in cases {
        check(&[(&format!("return {value};"), expected)]);
        assert_eq!(global(value), expected, "{value}");
    }
}

#[test]
fn the_calls_in_the_value_of_a_global_run_in_order() {
    for (value, expected) in [
        ("max(next(), next())", 3.),
        ("next() * 10 + next() * next()", 32.),
        ("k * 100 + next() * 10 + k", 122.),
        ("k * 100 + pow(next(), 2)", 104.),
        ("next(next()) + next()", 9.),
    ] {
        for source in [
            format!("static float4 g={value}; float4 main() : SV_Target {{ return g; }}"),
            format!("float4 main() : SV_Target {{ static float4 g={value}; return g; }}"),
        ] {
            let source =
                format!("static float k=1; float next(float by=1) {{ return k+=by; }} {source}");
            let translation = translate("test.hlsl", &source, d3d9());
            let wgsl = translation.unwrap_or_else(|e| panic!("{source}\n{e}")).wgsl;
            assert_eq!(evaluate(&wgsl), [expected; 4], "{source}\n{wgsl}");
        }
    }
}

/// The first two components of the result of `source` in the dialects of FXC and DXC.
fn fxc_and_dxc(source: &str) -> [Vec<f32>; 2] {
    [Dialect::d3d11(), Dialect::modern()].map(|dialect| {
        let options = Options {
            dialect,
            ..Options::default()
        };
        let translation = translate("test.hlsl", source, options);
        let wgsl = translation.unwrap_or_else(|e| panic!("{source}\n{e}")).wgsl;
        evaluate(&wgsl)[..2].to_vec()
    })
}

#[test]
fn the_value_of_a_global_can_change_another_one() {
    // The value, and the `k` after it, in fxc and in dxc.
    for (value, fxc, dxc) in [
        ("modf(1.5, k)", [0.5, 1.], [0.5, 1.]),
        ("set(k)", [2., 5.], [2., 5.]),
        ("k++", [1., 2.], [1., 2.]),
        ("(k = 3)", [3., 3.], [3., 3.]),
        ("yes ? 7 : next()", [7., 2.], [7., 1.]),
        ("true ? 7 : next()", [7., 2.], [7., 1.]),
        ("false ? next() : 7", [7., 2.], [7., 1.]),
        ("!yes && next()", [0., 2.], [0., 1.]),
        ("yes || next()", [1., 2.], [1., 1.]),
        ("k + (yes ? next() : 0)", [3., 2.], [3., 2.]),
    ] {
        let source = format!(
            "static float k = 1; static bool yes = true; float next() {{ return k += 1; }}
             float set(inout float x) {{ x = 5; return 2; }} static float v = {value};
             float4 main() : SV_Target {{ return float4(v, k, 0, 0); }}"
        );
        assert_eq!(fxc_and_dxc(&source), [fxc, dxc], "{value}");
    }
    let source = "static float k = 1; float next() { return k += 1; }
        static float v = select(true, 7, next());
        float4 main() : SV_Target { return float4(v, k, 0, 0); }";
    let options = Options::default();
    let wgsl = translate("test.hlsl", source, options).unwrap().wgsl;
    assert_eq!(evaluate(&wgsl)[..2], [7., 2.]);
}

#[test]
fn a_condition_runs_before_the_values_that_it_changes() {
    let globals = "static float n = 1; float f(float a) { return n = n * 3 + a; }";
    for value in [
        "f(8) < 0 ? 5 : n",
        "f(8) > 0 ? n : 5",
        "f(8) < 0 ? 5 : f(0) < 0 ? 6 : n / 3",
        "(f(8) < 0 ? float2(5, 6) : n).y",
    ] {
        let source =
            format!("{globals} float4 main() : SV_Target {{ float r = {value}; return r; }}");
        assert_eq!(fxc_and_dxc(&source), [[11., 11.], [11., 11.]], "{value}");
    }
}

#[test]
fn a_static_local_comes_in_the_order_of_the_source_in_fxc() {
    let body = "float h() { static float s = f(1); return s; }";
    let global = "static float g = f(5);";
    for declarations in [
        format!("{body} {global}"),
        format!("float h(); {global} {body}"),
    ] {
        let source = format!(
            "static float n = 1; float f(float a) {{ return n = n * 3 + a; }} {declarations}
            float4 main() : SV_Target {{ return float4(h(), g, 0, 0); }}"
        );
        assert_eq!(fxc_and_dxc(&source), [[4., 17.], [25., 8.]]);
    }
}

#[test]
fn a_static_local_can_use_constant_locals() {
    for (body, value) in [
        (
            "static const int a = 3; static const int b = a * k; return b;",
            6.,
        ),
        (
            "static const float2 a[2] = { {1, 2}, {3, 4} }; static const float2 b = a[1] * k; return b.y;",
            8.,
        ),
        (
            "static const int a = 3; static int b = a; b += k; return b;",
            5.,
        ),
        (
            "static const float a = sqrt(16.0); static float b = a * k; return b;",
            8.,
        ),
        (
            "static const int a = k * 2; static const int b = a * k; return b;",
            8.,
        ),
        (
            "static const int N = 2; static float w[N] = { 1, 2 }; return w[1];",
            2.,
        ),
        (
            "static const int N = 2; static float w[N] = { k, k + 1 }; return w[1];",
            3.,
        ),
        ("const int a = 3; static const int b = a * 2; return b;", 6.),
        ("static float2 v; v.x += k; return v.x;", 2.),
    ] {
        let source = format!("static float k = 2; float4 main() : SV_Target {{ {body} }}");
        assert_eq!(fxc_and_dxc(&source), [[value; 2]; 2], "{body}");
    }
}

#[test]
fn a_static_local_gets_its_value_once() {
    // fxc sets it when the shader starts, and dxc where the code comes to it.
    for (body, fxc, dxc) in [
        ("k = 5; static float s = k * 2; s += 1; return float4(s, k, 0, 0);", [3., 5.], [11., 5.]),
        (
            "float r = 0; for (int i = 0; i < 3; i++) { k += 1; static const float s = k * 2; r += s; }
             return float4(r, k, 0, 0);",
            [6., 4.],
            [12., 4.],
        ),
        (
            "float r = 0; for (int i = 0; i < 3; i++) { static const float s = next(); r += s; }
             return float4(r, k, 0, 0);",
            [6., 2.],
            [6., 2.],
        ),
        ("if (k > 1) { static float s = next(); k = s; } return k;", [2., 2.], [1., 1.]),
        ("static const float s[2] = { 3, 4 }; return float4(s[1], k, 0, 0);", [4., 1.], [4., 1.]),
    ] {
        let source = format!(
            "static float k = 1; float next() {{ return k += 1; }}
             float4 main() : SV_Target {{ {body} }}"
        );
        assert_eq!(fxc_and_dxc(&source), [fxc, dxc], "{body}");
    }
    let constants = "static const int a = 2; static const int b = 2 * a + 1; return b;";
    for dialect in [Dialect::d3d11(), Dialect::modern()] {
        let wgsl = shader(constants, dialect).unwrap();
        assert!(!wgsl.contains("var<private>"), "{wgsl}");
    }
}

#[test]
fn a_global_can_hold_the_result_of_an_intrinsic() {
    // naga cannot evaluate these built-ins in the value of a global.
    for (value, expected) in [
        ("lerp(1, 3, float4(0,0.25,0.5,1))", [1., 1.5, 2., 3.]),
        ("smoothstep(0, 4, float4(-1,1,2,5))", [0., 0.15625, 0.5, 1.]),
        (
            "float4(asfloat(0x40000000), asuint(2.0)>>24, asint(-2.0)>>24, 0)",
            [2., 64., -64., 0.],
        ),
        (
            "float4(asfloat(-0x40800000u), unpack_u8u16(-2147483648).w, unpack_u8u16(-3u).xy)",
            [-1., 128., 253., 255.],
        ),
        (
            "float4(f32tof16(1.5), f16tof32(0x4200), f16tof32(0xc100), f32tof16(70000))",
            [15872., 3., -2.5, 31743.],
        ),
        (
            "float4(transpose(float2x3(1,2,3,4,5,6))[2], determinant(float2x2(1,2,3,4)), determinant(float3x3(1,2,3,0,1,4,5,6,0)))",
            [3., 6., -2., 1.],
        ),
        (
            "float4(reflect(float2(1,-1), float2(0,1)), faceforward(float2(1,2), float2(1,0), float2(0,1)))",
            [1., 1., -1., -2.],
        ),
        (
            "float4(refract(float2(0,-1), float2(0,1), 0.5), refract(0.5,0.25,4.0), refract(0.5,-0.5,0.5))",
            [0., -1., 0., 0.625],
        ),
        (
            "float4(countbits(7u), firstbithigh(int(-17)), firstbitlow(48u), reversebits(1u)>>31)",
            [3., 4., 4., 1.],
        ),
        (
            "float4(msad4(0x10203040, uint2(0xffeeddcc,0x01020304), 0))",
            [758., 582., 422., 278.],
        ),
    ] {
        assert_eq!(global(value), expected, "{value}");
    }
}

#[test]
fn a_wrong_call_names_the_intrinsic_and_the_reason() {
    check_errors(&[
        ("return sin(1, 2);", "`sin` takes 1 argument, found 2"),
        ("return lerp(1, 2);", "`lerp` takes 3 arguments, found 2"),
        ("return isnan();", "`isnan` takes 1 argument, found 0"),
        ("return asfloat(true);", "`asfloat` does not take a bool"),
        (
            "return asint(bool2(1,0)).x;",
            "`asint` does not take a bool",
        ),
        (
            "return cross(float2(1,2), float3(1,2,3)).x;",
            "`cross` takes float3 here, not float2",
        ),
        (
            "return dst(float3(1,2,3), 1.0);",
            "`dst` takes float4 here, not float3",
        ),
        (
            "return lit(float2(1,2), 1, 1);",
            "`lit` takes float here, not float2",
        ),
        (
            "return pack_u8(uint3(1,2,3));",
            "`pack_u8` takes uint4 here, not uint3",
        ),
        (
            "uint4 u=1; return pack_clamp_u8(u);",
            "`pack_clamp_u8` takes int4, not uint4",
        ),
        (
            "return pack_clamp_s8(1.5);",
            "`pack_clamp_s8` takes int4, not float",
        ),
        (
            "return length(float1x3(1,2,3));",
            "`length` does not take a matrix",
        ),
        (
            "return max(float1x2(1,2), float2(1,2)).x;",
            "`max` cannot mix vectors and matrices",
        ),
        (
            "return determinant(float4(1,2,3,4));",
            "`determinant` takes a matrix, not float4",
        ),
        (
            "float a[2]={1,2}; return max(a, 1);",
            "`max` takes scalars, vectors and matrices",
        ),
        (
            "return pow(1.5, clip(1.0));",
            "`pow` takes scalars, vectors and matrices",
        ),
        (
            "float a[2]={1,2}; return refract(0.5, 0.5, a);",
            "`refract` takes float here, not float[2]",
        ),
        (
            "float3 w; return modf(float2(1,2), w).x;",
            "the float2 of `modf` does not fill this float3",
        ),
        (
            "return AddUint64(uint3(1,2,3), 1).x;",
            "`AddUint64` takes a uint2 or a uint4",
        ),
    ]);
}

#[test]
fn an_intrinsic_that_wgsl_cannot_express_is_an_error_with_the_reason() {
    check_errors(&[
        (
            "uint a,b; asuint(1.0,a,b); return a;",
            "`asuint` is not supported: with three arguments it splits a double",
        ),
        (
            "return asdouble(1u, 2u);",
            "`asdouble` is not supported: WGSL has no 64-bit floats",
        ),
        ("return noise(1.0);", "`noise` is not supported"),
        (
            "abort(); return 1;",
            "`abort` is not supported: WGSL has no debug messages",
        ),
        (
            "return GetRenderTargetSampleCount();",
            "`GetRenderTargetSampleCount` is not supported",
        ),
        ("return IsHelperLane();", "`IsHelperLane` is not supported"),
    ]);
}
