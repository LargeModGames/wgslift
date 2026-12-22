//! The intrinsic functions: results that FXC (`ps_5_0`) and DXC (`ps_6_0`) fold to
//! constants, compared with the result of the translated shader, and wrong calls.
//! `conformance/cases` has the cases for values that are known only at run time.

mod interp;

use interp::{Machine, S, scalars};
use wgslift::{Dialect, Options, translate};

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

/// Checks that a body is an error with this message.
fn check_errors(cases: &[(&str, &str)]) {
    for (body, message) in cases {
        let error = shader(body, Dialect::modern()).expect_err(body);
        assert!(error.contains(message), "{body}\n{error}");
    }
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
fn a_wrong_call_names_the_intrinsic_and_the_reason() {
    check_errors(&[
        ("return sin(1, 2);", "`sin` takes 1 argument, found 2"),
        ("return lerp(1, 2);", "`lerp` takes 3 arguments, found 2"),
        ("return isnan();", "`isnan` takes 1 argument, found 0"),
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
            "float a[2]={1,2}; return refract(0.5, 0.5, a);",
            "`refract` takes float here, not float[2]",
        ),
        (
            "float3 w; return modf(float2(1,2), w).x;",
            "the float2 of `modf` does not fill this float3",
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
