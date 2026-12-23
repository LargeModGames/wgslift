//! Compares the results of translated shaders with the results of FXC (`ps_5_0`)
//! and DXC (`ps_6_0`), which fold each of these bodies to a constant.

mod interp;

use interp::{Machine, S, scalars};
use wgslift::{Dialect, Options, Target, translate};

fn d3d9<'a>() -> Options<'a> {
    Options {
        dialect: Dialect::d3d9_legacy(),
        ..Options::default()
    }
}

/// The four components that `float4 main()` with this body returns.
fn run(globals: &str, body: &str, dialect: Dialect) -> Vec<f32> {
    let source = format!("{globals}\nfloat4 main() : SV_Target {{ {body} }}");
    let options = Options {
        dialect,
        ..Options::default()
    };
    let wgsl = translate("test.hlsl", &source, options)
        .unwrap_or_else(|e| panic!("{body}\n{e}"))
        .wgsl;
    let module = naga::front::wgsl::parse_str(&wgsl)
        .unwrap_or_else(|e| panic!("{body}\n{}\n{wgsl}", e.emit_to_string(&wgsl)));
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default() | naga::valid::Capabilities::SHADER_FLOAT16_IN_FLOAT32,
    );
    if let Err(e) = validator.validate(&module) {
        panic!("{body}\n{}\n{wgsl}", e.emit_to_string(&wgsl));
    }
    let result = Machine::new(&module).run(Vec::new()).expect("a result");
    let float = |s| match s {
        S::F(f) => f,
        other => panic!("{other:?} is not a float"),
    };
    scalars(&result).into_iter().map(float).collect()
}

type Case<'a> = (&'a str, [f32; 4]);

/// Checks cases that give the same result in every dialect.
fn check(cases: &[Case]) {
    check_with("", cases);
}

fn check_with(globals: &str, cases: &[Case]) {
    for dialect in [Dialect::d3d9_legacy(), Dialect::d3d11(), Dialect::modern()] {
        check_in(dialect, globals, cases);
    }
}

fn check_in(dialect: Dialect, globals: &str, cases: &[Case]) {
    for (body, expected) in cases {
        let result = run(globals, body, dialect.clone());
        assert_eq!(result, expected, "{body}\n{dialect:?}");
    }
}

/// Globals, a body, and the results of FXC and DXC. `None`: the compiler fails, it computes with
/// 64 bits, or it runs the side effects in the target of a compound assignment twice.
type Both<'a> = (&'a str, &'a str, Option<[f32; 4]>, Option<[f32; 4]>);

fn check_both(cases: &[Both]) {
    let dialects = [Dialect::d3d9_legacy(), Dialect::d3d11(), Dialect::modern()];
    let mut wrong = Vec::new();
    for (globals, body, fxc, dxc) in cases {
        for (dialect, expected) in dialects.iter().zip([fxc, fxc, dxc]) {
            if let Some(expected) = expected {
                let result = run(globals, body, dialect.clone());
                if result != expected {
                    wrong.push(format!("{globals} {body}\n{result:?} and not {expected:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_matrix_with_one_row_or_column_converts_to_a_vector() {
    check(&[
        (
            "float1x3 m={1,2,3}; float3 v=m; return float4(v,m._m02);",
            [1., 2., 3., 3.],
        ),
        (
            "float3x1 m={1,2,3}; float3 v=m; return float4(v,m[1]);",
            [1., 2., 3., 2.],
        ),
        (
            "float1x3 a={1,2,3}; float3x1 b={4,5,6}; float1x1 r=mul(a,b); float3x3 s=mul(b,a); return float4(r,s._m00,s._m12,s._m21);",
            [32., 4., 15., 12.],
        ),
        (
            "float1x2 m={3,4}; return float4(length(m[0]), length((float2)m), m[0][1], transpose(m)[1]);",
            [5., 5., 4., 4.],
        ),
        (
            "float3 v=float3(1,2,3); float1x3 a=v; float3x1 b=v; return float4(a._m02,b._m20,dot(a[0],v),mul(v,b));",
            [3., 3., 14., 14.],
        ),
    ]);
}

#[test]
fn a_matrix_of_ints_or_bools_works_by_component() {
    check(&[
        (
            "int2x2 m={1,2,3,4}; m*=2; int2 v=mul(m,int2(1,2)); return float4(v,m[1]);",
            [10., 22., 6., 8.],
        ),
        (
            "int2x2 m={7,-7,9,-9}; int2x2 n=m/2; int2x2 r=m%4; return float4(n._m00_m01,r._m10_m11);",
            [3., -3., 1., -1.],
        ),
        (
            "uint2x2 m={1,2,3,4}; m=m<<1; m=m|1; return float4(m);",
            [3., 5., 7., 9.],
        ),
        (
            "float2x2 m={1.5,-2.5,3.5,-4.5}; int2x2 i=m; return float4(i);",
            [1., -2., 3., -4.],
        ),
        (
            "bool2x2 b=float2x2(0,1,2,0); return float4(b);",
            [0., 1., 1., 0.],
        ),
        (
            "int3x3 g={-1,0,1,-2,0,2,-1,0,1}; float s=0; for(int i=0;i<3;i++) for(int j=0;j<3;j++) s+=g[i][j]*(i*3+j); return s;",
            [8.; 4],
        ),
    ]);
}

#[test]
fn matrices_compare_and_select_by_component() {
    check(&[
        (
            "float2x2 a={1,2,3,4}; float2x2 b={1,0,3,5}; bool2x2 c=a==b; return float4(c[0],all(a==b),any(a==b));",
            [1., 0., 0., 1.],
        ),
        (
            "float2x2 m=float2x2(1,2,3,4); float2x2 r = m ? m : -m; return float4(!m) + float4(r);",
            [1., 2., 3., 4.],
        ),
        (
            "half2x2 m={1,2,3,4}; float2x2 n=min(m,2.5); return float4(n);",
            [1., 2., 2.5, 2.5],
        ),
        (
            "float2x2 m={1,2,3,4}; m++; m=m*m; return float4(m);",
            [4., 9., 16., 25.],
        ),
    ]);
}

#[test]
fn matrix_elements_can_be_written_together() {
    check(&[
        (
            "float2x1 a=float2x1(3,4); return float4(a._m10_m10,a._21_11);",
            [4., 4., 4., 3.],
        ),
        (
            "float2x2 a={1,2,3,4}; a._m01_m10=a._m10_m01; return float4(a);",
            [1., 3., 2., 4.],
        ),
        (
            "float3x3 a={1,2,3,4,5,6,7,8,9}; a._11_22_33=float3(10,20,30); a[1].xz=float2(-1,-2); return float4(a[1],a._33);",
            [-1., 20., -2., 30.],
        ),
    ]);
}

#[test]
fn a_global_can_choose_between_two_matrices() {
    check_with(
        "static const int N = 3;
        static float s = 1;
        static const float2x2 A = N > 2 ? float2x2(1, 2, 3, 4) : float2x2(5, 6, 7, 8);
        static float2x2 B = s > 1 ? A : A * 2;",
        &[("return float4(A[0], B[1]);", [1., 2., 6., 8.])],
    );
}

#[test]
fn a_matrix_converts_to_smaller_and_equal_sizes() {
    check(&[
        (
            "float2x3 a={1,2,3,4,5,6}; float2x2 b=(float2x2)a; float2 v=(float2)a[1]; return float4(b[1],v);",
            [4., 5., 4., 5.],
        ),
        (
            "float4 v=float4(1,2,3,4); float2x2 m=(float2x2)v; float4 w=(float4)m; return m[1].xyxy+w;",
            [4., 6., 6., 8.],
        ),
        (
            "float2x2 m={1,2,3,4}; float x=m; float2 y=m[0]; return float4(x,y,0);",
            [1., 1., 2., 0.],
        ),
        (
            "float2x2 m=float2x2(float2(1,2),3,4); float2x2 k=float2x2(float3(5,6,7),8); return float4(m[0]+k[0],m[1]+k[1]);",
            [6., 8., 10., 12.],
        ),
    ]);
}

#[test]
fn a_value_is_read_before_a_later_call_changes_it() {
    let globals =
        "static float g=1; float f(){ g=5; return 2; } float h(inout float2 v){ v=10; return 3; }";
    check_with(
        globals,
        &[
            ("float r=g*f(); return float4(r,g,0,1);", [2., 5., 0., 1.]),
            (
                "float2 v=1; float r=v.x+h(v)*v.y; return float4(r,v,1);",
                [31., 10., 10., 1.],
            ),
            (
                "float2 v=float2(1,2); float2 w=v*h(v); return float4(w,v);",
                [3., 6., 10., 10.],
            ),
            (
                "float r=dot(float2(g,1),float2(f(),g)); return float4(r,g,0,1);",
                [7., 5., 0., 1.],
            ),
        ],
    );
    let globals = "static float g = 0; float f(float x) { g = g * 10 + x; return x; }";
    check_with(
        globals,
        &[
            ("float4 v = lit(f(1), f(2), f(3)); return g;", [123.; 4]),
            (
                "float v = f(1) + f(2) * f(3); return float4(v, g, 0, 0);",
                [7., 123., 0., 0.],
            ),
        ],
    );
}

const LOG: &str = "static float g=0; float f(float x){ g=g*10+x; return x; } bool t(out float o){ o=7; g+=1; return true; }";

#[test]
fn hlsl_before_2021_evaluates_all_operands() {
    for dialect in [Dialect::d3d9_legacy(), Dialect::d3d11()] {
        check_in(
            dialect,
            LOG,
            &[
                (
                    "bool b = false && t(g); return float4(b,g,0,0);",
                    [0., 7., 0., 0.],
                ),
                (
                    "float y=1; bool b = true || t(y); return float4(b,y,g,0);",
                    [1., 7., 1., 0.],
                ),
                (
                    "float y=1; bool b = f(1)>0 && (f(0)>0 || t(y)); return float4(b,y,g,0);",
                    [1., 7., 11., 0.],
                ),
                (
                    "float r = f(1)>0 ? f(2) : f(3); return float4(r,g,0,0);",
                    [2., 123., 0., 0.],
                ),
                (
                    "float y=1; float r=0; if (g > 0 && t(y)) r=1; else r=2; return float4(r,y,g,0);",
                    [2., 7., 1., 0.],
                ),
                (
                    "int i=0; float a[3]={5,6,7}; float r = i < 0 ? a[i++] : a[i]; return float4(r,i,0,0);",
                    [6., 1., 0., 0.],
                ),
                (
                    "float2x2 m = g>0 ? float2x2(f(1),f(2),f(3),f(4)) : float2x2(5,6,7,8); return float4(m[0],m[1].x,g);",
                    [5., 6., 7., 1234.],
                ),
                (
                    "int i=0; bool b = i++ > 0 && i++ > 0; return float4(b,i,0,0);",
                    [0., 2., 0., 0.],
                ),
            ],
        );
    }
}

#[test]
fn hlsl_2021_evaluates_only_the_operands_it_needs() {
    check_in(
        Dialect::modern(),
        LOG,
        &[
            ("bool b = false && t(g); return float4(b,g,0,0);", [0.; 4]),
            (
                "float y=1; bool b = true || t(y); return float4(b,y,g,0);",
                [1., 1., 0., 0.],
            ),
            (
                "float y=1; bool b = f(1)>0 && (f(0)>0 || t(y)); return float4(b,y,g,0);",
                [1., 7., 11., 0.],
            ),
            (
                "float r = f(1)>0 ? f(2) : f(3); return float4(r,g,0,0);",
                [2., 12., 0., 0.],
            ),
            (
                "float y=1; float r=0; if (g > 0 && t(y)) r=1; else r=2; return float4(r,y,g,0);",
                [2., 1., 0., 0.],
            ),
            (
                "int i=0; float a[3]={5,6,7}; float r = i < 0 ? a[i++] : a[i]; return float4(r,i,0,0);",
                [5., 0., 0., 0.],
            ),
            (
                "float2x2 m = g>0 ? float2x2(f(1),f(2),f(3),f(4)) : float2x2(5,6,7,8); return float4(m[0],m[1].x,g);",
                [5., 6., 7., 0.],
            ),
            (
                "int i=0; bool b = i++ > 0 && i++ > 0; return float4(b,i,0,0);",
                [0., 1., 0., 0.],
            ),
        ],
    );
}

#[test]
fn a_cast_keeps_the_components_of_a_struct_or_an_array() {
    check_with(
        "struct A { float2 p; int q; }; struct B { float x[3]; };",
        &[
            ("A a=(A)2.5; return float4(a.p,a.q,1);", [2.5, 2.5, 2., 1.]),
            (
                "B b; b.x[0]=1; b.x[1]=2; b.x[2]=3.7; A a=(A)b; return float4(a.p,a.q,1);",
                [1., 2., 3., 1.],
            ),
            (
                "A a={1,2,3}; float3 v=(float3)a; return float4(v,1);",
                [1., 2., 3., 1.],
            ),
            (
                "A a=(A)true; A b=(A)0; return float4(a.p,a.q,b.q);",
                [1., 1., 1., 0.],
            ),
        ],
    );
}

#[test]
fn integer_operators_work_on_constants_out_of_range() {
    check(&[
        (
            "int a=6,b=3; return float4(a&b,a|b,a^b,~a);",
            [2., 7., 5., -7.],
        ),
        (
            "int a=6; a&=3; a|=8; a<<=2; a>>=1; a^=1; return float4(a,-7/2,-7%4,7>>1);",
            [21., -3., -3., 3.],
        ),
        (
            "return float4(1u<<33, 0xFFu<<28 == 0xF0000000u, 7/-2, -7%4);",
            [2., 1., -3., -3.],
        ),
        (
            "uint u=0xF0000000; return float4(sign(u),abs(-3),(-u) == 0x10000000u,-1u == 0xFFFFFFFFu);",
            [1., 3., 1., 1.],
        ),
        (
            "int a=5; int n=34; return float4(a<<34, a>>33, a<<n, -2147483648 == a - 5 - 2147483647 - 1);",
            [20., 2., 20., 1.],
        ),
        (
            "return float4(mad(7,1,1)/3,mad(5,1,0)/2,sign(-2.5),sign(0));",
            [2., 2., -1., 0.],
        ),
        (
            "return float4((int)3e9 > 0,(uint)-5.0,(int)-3e9 < 0,(int)-1.9);",
            [1., 0., 1., -1.],
        ),
    ]);
}

/// The results of FXC and of DXC.
#[test]
fn plain_integers_have_32_bits_in_fxc_and_64_in_dxc() {
    let cases = [
        (
            "int x=-8; return float4(x/0x2 < 0, x > 0x5, x > 3000000000, x/010 < 0);",
            [0., 1., 1., 0.],
            [1., 0., 1., 1.],
        ),
        (
            "return float4(3000000000, 4294967295, -0x1 > 0, -2147483648);",
            [-1294967296., -1., 1., -2147483648.],
            [3e9, 4294967296., 0., -2147483648.],
        ),
        (
            "return float4(1<<33 == 2, 2147483647+1 < 0, 1<<31 < 0, 0x10-0x20 < 0);",
            [1., 1., 1., 0.],
            [0., 0., 0., 1.],
        ),
        (
            "uint u=1; return float4(-8>>u, 0x80000000>>31, max(-8,0x5), 0xFFFFFFFF > -1);",
            [-4., 1., 4294967296., 0.],
            [2147483648., 1., 5., 1.],
        ),
        (
            "int x=1; x+=0xFFFFFFFF; return float4(x, 65535*65536+65535 < 0, max(x-1,4294967294), ~0x1);",
            [0., 1., -1., 4294967296.],
            [0., 0., -1., -2.],
        ),
    ];
    for (body, fxc, dxc) in cases {
        check_in(Dialect::d3d9_legacy(), "", &[(body, fxc)]);
        check_in(Dialect::d3d11(), "", &[(body, fxc)]);
        check_in(Dialect::modern(), "", &[(body, dxc)]);
    }
}

#[test]
fn powers_with_small_constant_exponents_keep_the_sign_of_the_base() {
    check_with(
        "static const float P = 3;",
        &[
            (
                "float a=-2; return float4(pow(a,5),pow(a,6),pow(a,-3),pow(a,-1));",
                [-32., 64., -0.125, -0.5],
            ),
            (
                "float a=0; return float4(pow(a,0),pow(0.0,0.0),pow(2,8),pow(-1,4));",
                [1., 1., 256., 1.],
            ),
            (
                "float a=-2; return float4(pow(a,P),pow(float3(a,1,3),P));",
                [-8., -8., 1., 27.],
            ),
        ],
    );
}

#[test]
fn literal_floats_have_double_precision() {
    check(&[(
        "float x=1e40*1e-10; float y=16777217-16777216.0; return float4(x>9e29,y,0.1+0.2,1);",
        [1., 1., 0.3, 1.],
    )]);
}

#[test]
fn rounding_and_exponents_follow_the_dialect() {
    let body = "float a=2.5; float e; float m=frexp(-0.3,e); float e2; float m2=frexp(8,e2);";
    let split = format!("{body} return float4(m,e,m2,e2);");
    let round = format!("{body} return float4(round(a),round(-a),round(1.5),round(-0.4) + 1);");
    let light =
        "float z=0; return float4(lit(z,0.5,2).z, lit(1,z,1).z, lit(1,0.5,2).z, lit(-1,0.5,2).z);";
    check_in(
        Dialect::d3d9_legacy(),
        "",
        &[
            (&split, [-0.6, -1., 1., 3.]),
            (&round, [3., -2., 2., 1.]),
            (light, [0., 0., 0.25, 0.]),
        ],
    );
    for dialect in [Dialect::d3d11(), Dialect::modern()] {
        check_in(
            dialect,
            "",
            &[
                (&split, [0.6, -1., 0.5, 4.]),
                (&round, [2., -2., 2., 1.]),
                (light, [0.25, 0., 0.25, 0.]),
            ],
        );
    }
}

#[test]
fn a_shift_count_uses_its_low_5_bits() {
    let globals = "static uint n; void set(uint v) { n = v; }";
    let body = "set(33); int2 a = 1 << int2(35, n); uint2 b = 32u >> uint2(n, 34);
        return float4(a, b);";
    check_with(globals, &[(body, [8., 2., 16., 8.])]);
}

#[test]
fn a_remainder_by_zero_is_zero_in_direct3d_9() {
    let globals = "static float2 z; void set(float2 v) { z = v; }";
    let cases = [
        (
            "set(float2(0, 4)); return float4(5 % z, z % z.x);",
            [0., 1., 0., 0.],
        ),
        (
            "set(float2(-7.5, 2)); return float4(z % 2, z.x % z.y, 0);",
            [-1.5, 0., -1.5, 0.],
        ),
    ];
    check_in(Dialect::d3d9_legacy(), globals, &cases);
}

#[test]
fn only_the_overload_that_a_call_takes_writes_its_argument() {
    check_with(
        "static const float4 K = float4(1, 2, 3, 4);
        float f(float2 v) { return v.x + v.y; }
        float f(out int v) { v = 7; return 0.5; }",
        &[(
            "int a; float b = f(a); return float4(f(K.zz), a, b, 0);",
            [6., 7., 0.5, 0.],
        )],
    );
}

#[test]
fn infinity_and_nan_are_values() {
    let globals = "static const int N = 0; static const float X = 1.0 / N; static const float T[2] = { X, 3 };";
    for dialect in [Dialect::d3d11(), Dialect::modern()] {
        check_in(
            dialect,
            globals,
            &[
                (
                    "float x=1.0/0.0; return float4(x>1e38,isinf(x),1/x,min(x,5));",
                    [1., 1., 0., 5.],
                ),
                (
                    "float x=sqrt(-1.0); return float4(x==x,isnan(x),X>1e38,-X<-1e38);",
                    [0., 1., 1., 1.],
                ),
                (
                    "int i=1; return float4(T[0]>1e38,T[i],T[1],exp(89.0)*0==0);",
                    [1., 3., 3., 0.],
                ),
            ],
        );
    }
}

#[test]
fn comparisons_are_arguments_and_steps_can_have_equal_edges() {
    check(&[
        (
            "float a=1,b=2,c=3; bool2 r=bool2(a<b,c>b); return float4(r,all(bool2(a<b,c>=b)),any(bool2(b<a,c>9)));",
            [1., 1., 1., 0.],
        ),
        (
            "float x=0.7; return float4(smoothstep(0.5,0.5,x),smoothstep(0.5,0.5,0.2),smoothstep(0,1,0.5),1);",
            [1., 0., 0.5, 1.],
        ),
    ]);
}

#[test]
fn the_best_overload_is_the_one_fxc_calls() {
    check_with(
        "float f(int v) { return 1; } float f(float2 v) { return 2; }
        float g(uint v) { return 1; } float g(float v) { return 2; }
        float h(bool v) { return 1; } float h(int2 v) { return 2; } float h(float3 v) { return 3; }
        float o(float a, int b) { return 1; } float o(int a, int b) { return 2; }
        float p(float2 v) { return 1; } float p(out float v) { v = 4; return 2; }",
        &[
            (
                "float x = 1; int i = 1; return float4(f(x), f(i), f(float3(1, 2, 3)), f(1.5));",
                [2., 1., 2., 2.],
            ),
            (
                "int i = 1; return float4(g(1), g(1.0), g(i), g(2u));",
                [1., 2., 1., 1.],
            ),
            (
                "return float4(h(float2(1, 2)), h(int3(1, 2, 3)), h(2), h(true));",
                [2., 3., 2., 1.],
            ),
            (
                "int i = 1; float x = 1; return float4(o(x, i), o(i, i), o(1, 1), 0);",
                [1., 2., 2., 0.],
            ),
        ],
    );
}

#[test]
fn dxc_can_return_the_call_of_a_void_function() {
    let globals = "static int n = 0; void set(int i) { n = i; }
        void f(int i) { if (i > 3) return set(9); return set(i); }";
    let body = "f(2); int a = n; f(4); return float4(a, n, 0, 0);";
    let source = format!("{globals} float4 main() : SV_Target {{ {body} }}");
    assert_eq!(run(globals, body, Dialect::modern()), [2., 9., 0., 0.]);
    let failed = translate("test.hlsl", &source, d3d9()).unwrap_err();
    assert!(failed.to_string().contains("this function returns nothing"));
    let body = "(void)n; (void)set(3); return n;";
    assert_eq!(run(globals, body, Dialect::modern()), [3., 3., 3., 3.]);
}

#[test]
fn a_static_in_a_buffer_can_read_the_members() {
    let source = "cbuffer C { float4 a[2]; static float s[8] = (float[8])a; float b; };
        float4 main() : SV_Target { return s[5] + b; }";
    let options = Options {
        dialect: Dialect::d3d11(),
        ..Options::default()
    };
    let wgsl = translate("test.hlsl", source, options).unwrap().wgsl;
    let texts = [
        "a: array<vec4<f32>, 2>,\n    b: f32,",
        "let v_1: vec4<f32> = C.a[1i];",
        "v.w, v_1.x,",
    ];
    for text in texts {
        assert!(wgsl.contains(text), "no `{text}` in\n{wgsl}");
    }
}

#[test]
fn a_buffer_can_use_the_constants_and_types_in_it() {
    let source = "cbuffer C {
            static const int N = 3;
            struct S { float4 a[N]; float4 last() { return a[N - 1]; } };
            S s;
            float4 b[N];
            float4 sum() { return s.last() + b[N - 1]; }
        };
        float4 main() : SV_Target { return sum() * N; }";
    let wgsl = translate("test.hlsl", source, d3d9()).unwrap().wgsl;
    for text in ["    a: array<vec4<f32>, 3>", "    b: array<vec4<f32>, 3>"] {
        assert!(wgsl.contains(text), "no `{text}` in\n{wgsl}");
    }
}

#[test]
fn constants_are_computed_with_the_rules_of_hlsl() {
    check_with(
        "static const int N = int(3); static const float2 F[] = { float2(4, 5), 6, 7 };
        static const float K[N - 1] = { 1, 2 }; enum E { A = 2, B = A * N };
        cbuffer C { static float s = 8; float u; }",
        &[
            (
                "const int M = N * 2; float a[M] = { 1, 2, 3, 4, 5, 6 }; return a[M - 1];",
                [6.; 4],
            ),
            (
                "float a[] = { 1, 2, 3 }; float3 b[] = { float3(4, 5, 6), a }; return float4(a[2], b[1]);",
                [3., 1., 2., 3.],
            ),
            ("return float4(F[1], K[1], B);", [6., 7., 2., 6.]),
            (
                "int i = 4; switch (i) { case (int)4.0: return 7; default: return 0; }",
                [7.; 4],
            ),
            (
                "const float P = 3; float x = -2; return float4(pow(x, P), s, F[max(0, 1)].y, 0);",
                [-8., 8., 7., 0.],
            ),
        ],
    );
}

#[test]
fn a_case_can_fall_into_the_next_one() {
    check_with(
        "float f(int i) {
            float r = 0;
            switch (i) {
                case 0: r += 1;
                case 1: r += 10; if (r > 10) break;
                case 2: { r += 100; break; }
                case 3: if (r > 0) return 5; else return 6;
                default: r = 1000;
            }
            return r;
        }",
        &[(
            "return float4(f(0), f(1), f(2), f(3) + f(9));",
            [11., 110., 100., 1006.],
        )],
    );
}

#[test]
fn a_loop_variable_belongs_to_the_scope_of_the_dialect() {
    let body = "int i = 5; for (int i = 0; i < 3; i++) {} return i;";
    check_in(Dialect::d3d9_legacy(), "", &[(body, [3.; 4])]);
    check_in(Dialect::d3d11(), "", &[(body, [3.; 4])]);
    check_in(Dialect::modern(), "", &[(body, [5.; 4])]);
}

#[test]
fn a_cast_to_a_struct_has_members() {
    // The values come from FXC; DXC cannot compile these.
    check_in(
        Dialect::d3d11(),
        "struct T { float2 q; };
        struct S { T t; float a[2]; float sum() { return t.q.y + a[1]; } };
        struct F { float a; };
        static float g = ((F)3).a;",
        &[
            (
                "float2 v = float2(1, 2); return float4(((F)0).a, ((F)v.y).a, ((S)0).sum(), g);",
                [0., 2., 0., 3.],
            ),
            (
                "float4 v = float4(1, 2, 3, 4); return float4(((S)v).t.q.y, ((S)v).a[1], ((S)v).sum(), 0);",
                [2., 4., 6., 0.],
            ),
        ],
    );
}

#[test]
fn a_long_row_gives_the_result_of_a_short_one() {
    let row = |start: &str, link: &str, n: usize, end: &str| {
        let after = if start.starts_with("int") { "i" } else { "x" };
        format!(
            "{start} float v = {}{end}; return float4(v, {after}, 0, 0);",
            link.repeat(n)
        )
    };
    let compare = (0..40).map(|i| format!("x == {i} ? {i} * 2 : "));
    let pure = row("float x = 35;", &compare.collect::<String>(), 1, "-1");
    let test = row("int i = 0;", "i++ >= 30 ? i * 2 : ", 40, "(i = 7)");
    let value = row("int i = 0;", "i == 30 ? i++ : ", 40, "(i += 5)");
    for (dialect, after_test, after_value) in [
        (Dialect::d3d11(), [62., 7., 0., 0.], [30., 45., 0., 0.]),
        (Dialect::modern(), [62., 31., 0., 0.], [5., 5., 0., 0.]),
    ] {
        check_in(
            dialect,
            "",
            &[
                (&pure, [70., 35., 0., 0.]),
                (&test, after_test),
                (&value, after_value),
            ],
        );
    }
    let stores = format!(
        "float a[2] = {{ 1, 2 }}; float x = {}4; return float4(a[0], a[1], x, 0);",
        "a[0] += a[1] = ".repeat(10)
    );
    let steps = format!(
        "float a[3] = {{ 1, 2, 3 }}; int i = 0; float x = {}1; return float4(a[0], a[1], a[2], i);",
        "a[i++ % 3] += ".repeat(20)
    );
    check(&[(&stores, [2560., 1280., 2560., 0.])]);
    let fxc = Some([4429., 3022., 2062., 20.]);
    check_both(&[("", &steps, fxc, Some([2833., 4152., 1933., 20.]))]);
}

#[test]
fn a_name_is_visible_after_its_declaration() {
    check_with(
        "static float y = 1;
        static const int c = 1;
        typedef float T;
        float g() { return 1; }
        float h(int a) { return 1; }
        float g_of_h() { return h(1.0); }
        float h(float a) { return 2; }
        float low() { return saturate(3); }
        float saturate(int x) { return 5; }
        namespace N {
            float g(float2 a) { return 3; }
            float over() { return g(1); }
            float g(int a) { return 4; }
        }
        namespace A {
            struct S {
                float global() { return y; }
                float member() { return k; }
                float later();
                static const float k = 3;
            };
            float read() { return y; }
            void write() { y += 4; }
            float call() { return g(); }
            float half_of() { T t = 1.5; return t; }
            float standard(float a = c) { return a; }
            static const int size = c;
            static float y = 2;
            static const int c = 2;
            typedef int T;
            float g() { return 2; }
            float all() { return standard() + y + g(); }
        }
        float A::S::later() { return y; }",
        &[
            (
                "return float4(A::read(), A::y, A::call(), A::g());",
                [1., 2., 1., 2.],
            ),
            (
                "A::write(); A::T t = 1.5; return float4(y, A::y, A::half_of(), t);",
                [5., 2., 1.5, 1.],
            ),
            (
                "A::S s; return float4(s.global(), s.member(), s.later(), A::all());",
                [1., 3., 2., 5.],
            ),
            (
                "float a[A::size] = {7}; return float4(a[0], g_of_h(), low(), N::over());",
                [7., 1., 1., 3.],
            ),
        ],
    );
}

#[test]
fn a_definition_outside_belongs_to_the_scope_that_declares_it() {
    check_with(
        "float scale(float x) { return x * 100; }
        namespace N {
            static float k = 3;
            float twice(float x);
            float scale(float x) { return x * 10; }
            struct S {
                float a;
                static float count;
                static const float step;
                float get(float b = 2);
                float get(int2 b);
                void add(float b);
                float total() { add(step); return a; }
                static float sum(float a, float b);
                static float sum(float a);
                float unused();
            };
        }
        static float early = N::S::count;
        float N::S::get(float b) { return scale(a) + b + k; }
        float N::S::get(int2 b) { return this.a * b.y; }
        void N::S::add(float b) { a += b; count += 1; }
        static float N::S::sum(float a, float b) { return a + twice(b); }
        static float N::S::sum(float x) { return sum(x, x); }
        float N::twice(float x) { return x * 2 + k; }
        static float N::S::count = 7;
        const float N::S::step = 0.5;",
        &[
            (
                "N::S s; s.a = 1; return float4(s.get(), s.get(int2(3, 4)), N::S::sum(5), N::S::sum(1, 2));",
                [15., 4., 18., 8.],
            ),
            (
                "N::S s; s.a = 1; s.add(4); float t = s.total(); return float4(t, s.a, N::S::count, early);",
                [5.5, 5.5, 9., 7.],
            ),
        ],
    );
}

#[test]
fn fxc_assigns_to_the_parts_of_a_constructor() {
    for dialect in [Dialect::d3d9_legacy(), Dialect::d3d11()] {
        check_in(
            dialect,
            "",
            &[
                (
                    "float2 a,b; float4(a,b)=float4(1,2,3,4); return float4(b,a);",
                    [3., 4., 1., 2.],
                ),
                (
                    "int a; float b; float c=(float2(a,b)=float2(1.5,2.5)).x; return float4(a,b,c,0);",
                    [1., 2.5, 1.5, 0.],
                ),
                (
                    "float4 v=float4(1,2,3,4); float2(v.x,v.y)=v.yx; float2(v.z,v.z)*=2; return v;",
                    [2., 1., 6., 4.],
                ),
                (
                    "float2x2 m; float4(m)=float4(1,2,3,4); return float4(m);",
                    [1., 2., 3., 4.],
                ),
                (
                    "Matrix m=2; Vector v=m[0]; FLOAT f=3; return float4(v.xy,f,4);",
                    [2., 2., 3., 4.],
                ),
            ],
        );
    }
}

#[test]
fn a_value_converts_to_every_shape_that_fxc_and_dxc_allow() {
    check_both(&[
        (
            "",
            "float4 v=float2x2(1,2,3,4); float2x2 m=v; return float4(v.yz,m._m10,m._m01);",
            Some([2., 3., 3., 2.]),
            Some([2., 3., 3., 2.]),
        ),
        (
            "",
            "float2 v=float1x3(1,2,3); float3 w=float4x1(4,5,6,7); return float4(v,w.yz);",
            Some([1., 2., 5., 6.]),
            Some([1., 2., 5., 6.]),
        ),
        (
            "",
            "float1x2 a=float4(1,2,3,4); int2x1 b=int2(5,6); return float4(a,b);",
            Some([1., 2., 5., 6.]),
            Some([1., 2., 5., 6.]),
        ),
        (
            "",
            "float1x1 m=3; float4 v=m; float2x3 n=m; bool2 b=m; return float4(v.w,n._m12,b);",
            Some([3., 3., 1., 1.]),
            Some([3., 3., 1., 1.]),
        ),
        (
            "",
            "float2x2 m=float2x2(1,2,3,4); m*=float4(2,3,4,5); return m;",
            Some([2., 6., 12., 20.]),
            Some([2., 6., 12., 20.]),
        ),
        (
            "",
            "float4 v=1; v+=float2x2(1,2,3,4); return v;",
            Some([2., 3., 4., 5.]),
            Some([2., 3., 4., 5.]),
        ),
        (
            "",
            "float2x2 m=float2x2(1,2,3,4); float4 v=float4(5,6,7,8); return m*v+(true?v:m);",
            Some([10., 18., 28., 40.]),
            Some([10., 18., 28., 40.]),
        ),
        (
            "",
            "int2x2 m={1,2,3,4}; int2x2 a=m++; --m; m++; return float4(m)*10+float4(a);",
            Some([21., 32., 43., 54.]),
            Some([21., 32., 43., 54.]),
        ),
        (
            "",
            "uint1x3 m={1,2,3}; float3x1 n={4,5,6}; ++m; n--; return float4(m,1)*10+float4(n,0);",
            Some([23., 34., 45., 10.]),
            Some([23., 34., 45., 10.]),
        ),
        (
            "",
            "bool c=true; float2x2 m=float2x2(1,2,3,4); m--; m++; return m;",
            Some([1., 2., 3., 4.]),
            Some([1., 2., 3., 4.]),
        ),
        (
            "float f(float x){return 1;} float f(float4 x){return 2;}",
            "return f(float2x2(1,2,3,4));",
            Some([2., 2., 2., 2.]),
            Some([2., 2., 2., 2.]),
        ),
        (
            "float f(float1x2 x){return 1;} float f(float2x2 x){return 2;}",
            "return f(float4(1,2,3,4));",
            Some([2., 2., 2., 2.]),
            Some([2., 2., 2., 2.]),
        ),
        (
            "float f(float4 x){return 1;} float f(float2 x){return 2;}",
            "return f(float2x2(1,2,3,4));",
            Some([1., 1., 1., 1.]),
            Some([1., 1., 1., 1.]),
        ),
        (
            "float f(float x){return 1;} float f(float4 x){return 2;}",
            "return f((float1x1)3);",
            Some([1., 1., 1., 1.]),
            Some([1., 1., 1., 1.]),
        ),
        (
            "float4 f(){return int2x2(1,2,3,4);}",
            "return f();",
            Some([1., 2., 3., 4.]),
            Some([1., 2., 3., 4.]),
        ),
        (
            "",
            "return mul(int2x2(1,2,3,4),int2x2(1,0,0,1));",
            Some([1., 2., 3., 4.]),
            Some([1., 2., 3., 4.]),
        ),
        (
            "void g(out float4 x){x=float4(1,2,3,4);}",
            "float2x2 v=0; g(v); return float4(v);",
            Some([1., 2., 3., 4.]),
            None,
        ),
        (
            "struct A{float a;}; struct B{A s; float b;};",
            "B u={1,2}; A s=(A)u; return s.a;",
            Some([1., 1., 1., 1.]),
            Some([1., 1., 1., 1.]),
        ),
        (
            "struct A{float4 a;};",
            "A s; s.a=float4(5,6,7,8); float v=(float)s; return float4(v,(float2)s,((float3)s).z);",
            Some([5., 5., 6., 7.]),
            Some([5., 5., 6., 7.]),
        ),
        (
            "struct A{float4 a;}; struct C{int3 a;};",
            "C c=(C)float4(1.5,2.5,3,4); A a={5,6,7,8}; C d=(C)a; return float4(c.a,d.a.z);",
            Some([1., 2., 3., 7.]),
            Some([1., 2., 3., 7.]),
        ),
        (
            "",
            "float a[3]={1,2,3}; float b[2]=(float[2])a; return float4(b[1],(float2)a,((float[3])float4(4,5,6,7))[2]);",
            Some([2., 1., 2., 6.]),
            Some([2., 1., 2., 6.]),
        ),
        (
            "",
            "float1x1 m=2; float1 a=2; a[0]+=1; float2x1 n={1,2}; n[1][0]+=5; return float4(m[0][0],a[0],n[1][0],a);",
            Some([2., 3., 7., 3.]),
            Some([2., 3., 7., 3.]),
        ),
        (
            "",
            "float3 v=float3(1,2,3); float x=v.zyx[0]; return float4(v.yz[1],x,v.zyx.yx[1],1);",
            Some([3., 3., 3., 1.]),
            Some([3., 3., 3., 1.]),
        ),
        (
            "",
            "float x=1; (x=2)+=3; float y=1; (y+=2)+=3; float z=1; ++z=7; return float4(x,y,z,(z=2)=3);",
            None,
            Some([5., 6., 7., 3.]),
        ),
        (
            "",
            "int x=1; ++++x; int y=5; (--y)-=1; return float4(x,y,-(--y),y);",
            None,
            Some([3., 3., -2., 2.]),
        ),
        (
            "",
            "float3 a=1; float3 b=(a.xy=2).yxx; return float4(a,b.x);",
            Some([2., 2., 1., 2.]),
            Some([2., 2., 1., 2.]),
        ),
        (
            "",
            "return float4('a'/2,'a','a'-'b'<0,1);",
            Some([48., 97., 0., 1.]),
            Some([48., 97., 0., 1.]),
        ),
        (
            "float f(int x){return 2;} float f(uint x){return 3;} float f(float x){return 4;}",
            "return f('a');",
            Some([3., 3., 3., 3.]),
            Some([3., 3., 3., 3.]),
        ),
    ]);
}

#[test]
fn assignments_and_inout_arguments_run_in_the_order_of_the_dialect() {
    check_both(&[
        (
            "",
            "int a=1; float x[3]={a=5,a,a++}; return float4(x[0],x[1],x[2],a);",
            Some([5., 5., 5., 6.]),
            Some([5., 5., 5., 6.]),
        ),
        (
            "",
            "int k=0; float a[2]={1,2}; a[k++]=k; return float4(a[0],a[1],k,0);",
            Some([1., 2., 1., 0.]),
            Some([0., 2., 1., 0.]),
        ),
        (
            "",
            "int i=0; float a[3]={1,2,3}; a[i]=i++; return float4(a[0],a[1],a[2],i);",
            Some([0., 2., 3., 1.]),
            Some([1., 0., 3., 1.]),
        ),
        (
            "",
            "int i=0; float a[3]={1,2,3}; a[i++]+=a[i]; return float4(a[0],a[1],a[2],i);",
            Some([3., 2., 3., 1.]),
            Some([2., 2., 3., 1.]),
        ),
        (
            "",
            "int i=0; float a[3]={1,2,3}; a[i]+=a[++i]; return float4(a[0],a[1],a[2],i);",
            Some([3., 2., 3., 1.]),
            Some([1., 4., 3., 1.]),
        ),
        (
            "",
            "int2 s[2]={{1,2},{3,4}}; int i=0; s[i++]=s[i]; return float4(s[0],s[1].x,i);",
            Some([3., 4., 3., 1.]),
            Some([1., 2., 3., 1.]),
        ),
        (
            "",
            "int2x2 m={1,2,3,4}; int i=0; m[i++]+=m[i]; return m;",
            Some([4., 6., 3., 4.]),
            Some([2., 4., 3., 4.]),
        ),
        (
            "",
            "int4 v={1,2,3,4}; int i=0; v[i++]=v[i]+10*i; return v;",
            Some([12., 2., 3., 4.]),
            Some([1., 2., 3., 4.]),
        ),
        (
            "",
            "int a[3]={1,2,3}; int i=0; int j=0; a[i++]=a[j++]=i+j+10; return float4(a[0],a[1],i,j);",
            Some([12., 2., 1., 1.]),
            Some([10., 2., 1., 1.]),
        ),
        (
            "static int i=0; int g(){i=i+1; return 7;}",
            "int a[3]={1,2,3}; a[i]=g(); return float4(a[0],a[1],a[2],i);",
            Some([7., 2., 3., 1.]),
            Some([1., 7., 3., 1.]),
        ),
        (
            "static int i=0; int g(){i=i+1; return 7;}",
            "int a[3]={1,2,3}; a[i]+=g(); return float4(a[0],a[1],a[2],i);",
            None,
            Some([1., 9., 3., 1.]),
        ),
        (
            "static int x=1; int g(){x+=1; return 10;}",
            "x+=g(); return x;",
            Some([12., 12., 12., 12.]),
            Some([12., 12., 12., 12.]),
        ),
        (
            "static int x=1; int g(){x+=1; return 10;}",
            "x=x+g(); return x;",
            Some([11., 11., 11., 11.]),
            Some([11., 11., 11., 11.]),
        ),
        (
            "",
            "int x=1; x+=x++; int y=5; y-=y++*2; return float4(x,y,0,0);",
            Some([3., -4., 0., 0.]),
            Some([3., -4., 0., 0.]),
        ),
        (
            "void f(inout int a,int b){a=a*10+b;}",
            "int x=2; f(x,x++); return x;",
            Some([22., 22., 22., 22.]),
            Some([32., 32., 32., 32.]),
        ),
        (
            "void f(int b,inout int a){a=a*10+b;}",
            "int x=2; f(x++,x); return x;",
            Some([32., 32., 32., 32.]),
            Some([32., 32., 32., 32.]),
        ),
        (
            "struct S{int a;int b;}; void f(inout S a,int b){a.a=a.a*10+b;}",
            "S x={2,3}; f(x,x.a++); return x.a;",
            Some([22., 22., 22., 22.]),
            Some([32., 32., 32., 32.]),
        ),
        (
            "static int x=2; int g(){x+=1; return 5;} void f(inout int a,int b){a=a*10+b;}",
            "f(x,g()); return x;",
            Some([25., 25., 25., 25.]),
            Some([25., 25., 25., 25.]),
        ),
        (
            "void f(inout int a,int b){a=a*10+b;}",
            "int a[3]={1,2,3}; f(a[1],a[1]++); return float4(a[0],a[1],a[2],0);",
            Some([1., 22., 3., 0.]),
            Some([1., 32., 3., 0.]),
        ),
        (
            "void f(inout float a,int b){a=a*10+b;}",
            "int x=2; f(x,x++); return x;",
            Some([22., 22., 22., 22.]),
            Some([22., 22., 22., 22.]),
        ),
        (
            "void f(inout int a,int b){a=a*10+b;}",
            "int4 x={2,3,4,5}; f(x.x,x.x++); return x;",
            Some([22., 3., 4., 5.]),
            Some([22., 3., 4., 5.]),
        ),
        (
            "struct T{int a; int g(int b){a=a*10+b; return a;}};",
            "T t; t.a=2; return float4(t.g(t.a++),t.a,0,0);",
            Some([32., 32., 0., 0.]),
            Some([32., 32., 0., 0.]),
        ),
        (
            "struct T{int a; int g(int b){a=a*10+b; return a;}}; static T t;",
            "t.a=2; return float4(t.g(t.a++),t.a,0,0);",
            Some([32., 32., 0., 0.]),
            Some([32., 32., 0., 0.]),
        ),
        (
            "struct T{int a; int g(int b){a=a*10+b; return a;}}; struct U:T{int c;};",
            "U t; t.a=2; return float4(t.g(t.a++),t.a,0,0);",
            Some([32., 32., 0., 0.]),
            Some([32., 32., 0., 0.]),
        ),
        (
            "struct T{int a; int g(int b){return a*10+b;}};",
            "T t; t.a=2; return float4(t.g(t.a++),t.a,0,0);",
            Some([32., 3., 0., 0.]),
            Some([32., 3., 0., 0.]),
        ),
        (
            "struct T{int a; int g(int b){return a*10+b;}};",
            "T t[2]; t[0].a=2; t[1].a=3; int i=0; return float4(t[i].g(i++),t[0].a,0,0);",
            Some([20., 2., 0., 0.]),
            Some([20., 2., 0., 0.]),
        ),
        (
            "struct T{int a; int g(int b){a=a*10+b; return a;}};",
            "T t[2]; t[0].a=2; t[1].a=3; int i=0; return float4(t[i].g(i++),t[0].a,t[1].a,0);",
            Some([20., 20., 3., 0.]),
            Some([20., 20., 3., 0.]),
        ),
        (
            "struct T{int a; int g(int b){a=a*10+b; return a;} int h(){return g(a++);}};",
            "T t; t.a=2; return float4(t.h(),t.a,0,0);",
            Some([32., 32., 0., 0.]),
            Some([32., 32., 0., 0.]),
        ),
    ]);
}

#[test]
fn an_overload_can_write_an_element_of_a_swizzle() {
    check_with(
        "float f(inout float a, float b) { a += 1; return b; }
        float f(float4 a, float4 b) { return 9; }",
        &[
            (
                "float4 v = {1, 2, 3, 4}; float r = f(v.yz[1], 5); return float4(v.xyz, r);",
                [1., 2., 4., 5.],
            ),
            (
                "float2x2 m = {1, 2, 3, 4}; float r = f(m[1].yx[0], 5); return float4(m[0].x, m[1], r);",
                [1., 3., 5., 5.],
            ),
        ],
    );
}

#[test]
fn an_overload_can_write_elements_of_a_matrix() {
    check_with(
        "float f(inout float2 v) { v += 1; return v.x; }
        float f(inout float2x2 m) { m[0] += 1; return m[1][1]; }",
        &[
            (
                "float2x2 m = {1, 2, 3, 4}; float r = f(m._12_21); float q = f(m); return float4(m[0], r, q);",
                [2., 4., 3., 4.],
            ),
            (
                "float2x2 m = {1, 2, 3, 4}; float r = f(m._22_21); float q = f(m); return float4(m._21_22, r, q);",
                [4., 5., 5., 5.],
            ),
        ],
    );
}

#[test]
fn an_enum_is_a_type_that_takes_the_type_of_the_other_operand() {
    check_both(&[
        (
            "enum E{A=1,B=2}; float k(int x){return 1;} float k(uint x){return 2;} float k(float x){return 3;} float k(E x){return 4;} float k(bool x){return 5;}",
            "E e=A; int i=1; uint u=1; float f=1; bool c=true; return float4(k(e+e),k(e+1),k(e-e),k(-e));",
            None,
            Some([4., 1., 4., 4.]),
        ),
        (
            "enum E{A=1,B=2}; float k(int x){return 1;} float k(uint x){return 2;} float k(float x){return 3;} float k(E x){return 4;} float k(bool x){return 5;}",
            "E e=A; int i=1; uint u=1; float f=1; bool c=true; return float4(k(e*2),k(e*2u),k(e*1.0),k(~e));",
            None,
            Some([1., 2., 3., 4.]),
        ),
        (
            "enum E{A=1,B=2}; float k(int x){return 1;} float k(uint x){return 2;} float k(float x){return 3;} float k(E x){return 4;} float k(bool x){return 5;}",
            "E e=A; int i=1; uint u=1; float f=1; bool c=true; return float4(k(e|1),k(e&1u),k(1<<e),k(u<<e));",
            None,
            Some([1., 2., 1., 2.]),
        ),
        (
            "enum E{A=1,B=2}; float k(int x){return 1;} float k(uint x){return 2;} float k(float x){return 3;} float k(E x){return 4;} float k(bool x){return 5;}",
            "E e=A; int i=1; uint u=1; float f=1; bool c=true; return float4(k(e+i),k(e+u),k(e+f),k(e+c));",
            None,
            Some([1., 2., 3., 1.]),
        ),
        (
            "enum E{A=1,B=2}; float k(int x){return 1;} float k(uint x){return 2;} float k(float x){return 3;} float k(E x){return 4;} float k(bool x){return 5;}",
            "E e=A; int i=1; uint u=1; float f=1; bool c=true; return float4(k(e<e),k(e==e),k(!e),k(+e));",
            None,
            Some([5., 5., 5., 4.]),
        ),
        (
            "enum E{A=1,B=2}; float k(int x){return 1;} float k(uint x){return 2;} float k(float x){return 3;} float k(E x){return 4;} float k(bool x){return 5;}",
            "E e=A; int i=1; uint u=1; float f=1; bool c=true; return float4(k(c?e:e),k(c?e:1),k(c?e:u),k(c?e:f));",
            None,
            Some([4., 1., 2., 3.]),
        ),
        (
            "enum E{A=1,B=2}; float k(int x){return 1;} float k(uint x){return 2;} float k(float x){return 3;} float k(E x){return 4;} float k(bool x){return 5;}",
            "E e=A; int i=1; uint u=1; float f=1; bool c=true; return float4(k(i|e),k(u|e),k(e&&e),k(e*e));",
            None,
            Some([1., 2., 5., 4.]),
        ),
        (
            "enum E:uint{A=1,B=2}; float k(int x){return 1;} float k(uint x){return 2;} float k(float x){return 3;} float k(E x){return 4;} float k(bool x){return 5;}",
            "E e=A; int i=1; uint u=1; float f=1; bool c=true; return float4(k(e+e),k(e+1),k(e-e),k(-e));",
            None,
            Some([4., 1., 4., 4.]),
        ),
        (
            "enum E:uint{A=1,B=2}; float k(int x){return 1;} float k(uint x){return 2;} float k(float x){return 3;} float k(E x){return 4;} float k(bool x){return 5;}",
            "E e=A; int i=1; uint u=1; float f=1; bool c=true; return float4(k(e*2),k(e*2u),k(e*1.0),k(~e));",
            None,
            Some([1., 2., 3., 4.]),
        ),
        (
            "enum E:uint{A=1,B=2}; float k(int x){return 1;} float k(uint x){return 2;} float k(float x){return 3;} float k(E x){return 4;} float k(bool x){return 5;}",
            "E e=A; int i=1; uint u=1; float f=1; bool c=true; return float4(k(e|1),k(e&1u),k(1<<e),k(u<<e));",
            None,
            Some([1., 2., 1., 2.]),
        ),
        (
            "enum E:uint{A=1,B=2}; float k(int x){return 1;} float k(uint x){return 2;} float k(float x){return 3;} float k(E x){return 4;} float k(bool x){return 5;}",
            "E e=A; int i=1; uint u=1; float f=1; bool c=true; return float4(k(e+i),k(e+u),k(e+f),k(e+c));",
            None,
            Some([1., 2., 3., 1.]),
        ),
        (
            "enum E:uint{A=1,B=2}; float k(int x){return 1;} float k(uint x){return 2;} float k(float x){return 3;} float k(E x){return 4;} float k(bool x){return 5;}",
            "E e=A; int i=1; uint u=1; float f=1; bool c=true; return float4(k(e<e),k(e==e),k(!e),k(+e));",
            None,
            Some([5., 5., 5., 4.]),
        ),
        (
            "enum E:uint{A=1,B=2}; float k(int x){return 1;} float k(uint x){return 2;} float k(float x){return 3;} float k(E x){return 4;} float k(bool x){return 5;}",
            "E e=A; int i=1; uint u=1; float f=1; bool c=true; return float4(k(c?e:e),k(c?e:1),k(c?e:u),k(c?e:f));",
            None,
            Some([4., 1., 2., 3.]),
        ),
        (
            "enum E:uint{A=1,B=2}; float k(int x){return 1;} float k(uint x){return 2;} float k(float x){return 3;} float k(E x){return 4;} float k(bool x){return 5;}",
            "E e=A; int i=1; uint u=1; float f=1; bool c=true; return float4(k(i|e),k(u|e),k(e&&e),k(e*e));",
            None,
            Some([1., 2., 5., 4.]),
        ),
        (
            "enum E{A}; float f(E e){return 1;} float f(int e){return 2;}",
            "return f(A)+10*f(1);",
            None,
            Some([21., 21., 21., 21.]),
        ),
        (
            "enum E{A=5}; float f(E e){return 1;} float f(float e){return 2;}",
            "return float4(f(1),f(A+1),f(1u),f(A));",
            None,
            Some([2., 2., 2., 1.]),
        ),
        (
            "enum E{A=5}; enum F{B=6}; float f(E e){return 1;} float f(F e){return 2;}",
            "return float4(f(A),f(B),0,0);",
            None,
            Some([1., 2., 0., 0.]),
        ),
        (
            "enum class E{A=5,B=6}; float f(E e){return e==E::A?1:2;}",
            "return float4(f(E::A),f(E::B),(int)E::B,E::A!=E::B);",
            None,
            Some([1., 2., 6., 1.]),
        ),
        (
            "enum E:uint{A=-1};",
            "return A;",
            None,
            Some([4294967296., 4294967296., 4294967296., 4294967296.]),
        ),
        (
            "enum E:int{A=0xffffffff};",
            "return A;",
            None,
            Some([-1., -1., -1., -1.]),
        ),
        (
            "enum E:uint{A=1,B=0xfffffff0};",
            "E e=B; return float4(max(e,1),min(e,1),max(e,1u),max(e,1.0));",
            None,
            Some([1., -16., 4294967296., 4294967296.]),
        ),
        (
            "enum E{A=5,B=2};",
            "E e=A; return float4(min(e,e)/2,abs(e)/2,clamp(e,e,e)/2,max(e,B)/2);",
            None,
            Some([2.5, 2.5, 2.5, 2.5]),
        ),
        (
            "enum E{A=5,B=2};",
            "E e=A; return float4(max(e,2)/2,max(2,e)/2,max(e,2u)/2,max(e,2.0)/2);",
            None,
            Some([2., 2., 2., 2.5]),
        ),
        (
            "enum E{A=5,B=2};",
            "E e=A; int2 v=4; return float4(max(v,e)/2,dot(e,e)/2,mul(e,e)/2);",
            None,
            Some([2., 2., 12.5, 12.5]),
        ),
        (
            "enum E{A=5,B=2};",
            "E e=A; return float4(countbits(e),firstbithigh(e),reversebits(e)/2,sign(e)/2.0);",
            None,
            Some([2., 2., -805306368., 0.5]),
        ),
        (
            "enum E{A=5};",
            "uint u=3; u|=A; int i=A; i+=A; float f=A; f*=A; return float4(u,i,f,0);",
            None,
            Some([7., 10., 25., 0.]),
        ),
        (
            "enum E{A=1,B=2};",
            "E e=A; e|=B; E g=A|B; return float4(e,g,(E)5,0);",
            None,
            Some([3., 3., 5., 0.]),
        ),
        (
            "enum E{A=5}; template<typename T> float f(T e){return e/2;}",
            "return f(A);",
            None,
            Some([2., 2., 2., 2.]),
        ),
    ]);
}

#[test]
fn plain_numbers_are_computed_with_the_precision_of_the_compiler() {
    check_both(&[
        (
            "",
            "return float4(0.1+0.2==0.3,0.1*3>0.3,16777217==16777216.0,1);",
            Some([0., 1., 0., 1.]),
            Some([0., 1., 0., 1.]),
        ),
        (
            "",
            "return float4(0.1+0.2==0.3?1:2,1/3.0==1.0/3,(0.1<0.2)+1,!(0.1<0.2));",
            Some([2., 1., 2., 0.]),
            Some([2., 1., 2., 0.]),
        ),
        (
            "",
            "return float4(65536*65536,2147483647*2,-2147483647-10,1);",
            Some([-2147483648., -2147483648., -2147483648., 1.]),
            None,
        ),
        (
            "",
            "return float4(2147483647+1<0,(2147483647+1)/2,-(-2147483647-1),1);",
            Some([1., -1073741824., -2147483648., 1.]),
            Some([0., 1073741824., 2147483648., 1.]),
        ),
        (
            "",
            "return float4(1<<31,3<<31,-1<<31,1<<32);",
            Some([-2147483648., -2147483648., -2147483648., 1.]),
            None,
        ),
        (
            "",
            "int a=2147483647; return float4(a*2,a+1,-a-2,1);",
            Some([-2., -2147483648., 2147483648., 1.]),
            Some([-2., -2147483648., 2147483648., 1.]),
        ),
    ]);
}

#[test]
fn fxc_rounds_a_constant_half_up() {
    check_both(&[
        (
            "",
            "return float4(round(2.5),round(0.5),round(-1.5),round(-2.5));",
            Some([3., 1., -1., -2.]),
            Some([2., 0., -2., -2.]),
        ),
        (
            "static const float a=2.5;",
            "return float4(round(a),round(a*3),round(float2(0.5,1.5)));",
            Some([3., 8., 1., 2.]),
            Some([2., 8., 0., 2.]),
        ),
    ]);
    let at_run_time = [(
        "float a=2.5; return float4(round(a),round(-a),round(a-1),1);",
        [2., -2., 2., 1.],
    )];
    check_in(Dialect::d3d11(), "", &at_run_time);
    check_in(Dialect::modern(), "", &at_run_time);
}

#[test]
fn dxc_keeps_the_type_of_an_int_in_reversebits() {
    check_both(&[
        (
            "",
            "return float4(reversebits((int)3)/2,(float)reversebits(-1),reversebits(1u)==0,0);",
            Some([1610612736., 4294967296., 0., 0.]),
            Some([-536870912., -1., 0., 0.]),
        ),
        (
            "",
            "int i=3; return float4(reversebits(i)>>1,reversebits(int2(i,i))>>1,0);",
            Some([1610612736., 1610612736., 1610612736., 0.]),
            Some([-536870912., -536870912., -536870912., 0.]),
        ),
    ]);
}

#[test]
fn a_bool_next_to_a_small_type_takes_the_type_of_the_dialect() {
    check_both(&[
        (
            "float f(min16int x){return 1;} float f(int x){return 2;}",
            "min16int m=3; bool b=true; return float4(f(b+m),f(b|m),f(m+m),0);",
            Some([2., 2., 1., 0.]),
            Some([1., 1., 1., 0.]),
        ),
        (
            "float f(half x){return 1;} float f(float x){return 2;}",
            "half h=3; bool b=true; return float4(f(b+h),f(max(b,h)),0,0);",
            Some([2., 2., 0., 0.]),
            Some([1., 1., 0., 0.]),
        ),
    ]);
}

#[test]
fn a_constant_can_be_out_of_range_in_code_that_never_runs() {
    check_both(&[
        (
            "static const int N=0;",
            "float r=1; if(N!=0) r=5/N; return r;",
            Some([1., 1., 1., 1.]),
            Some([1., 1., 1., 1.]),
        ),
        (
            "static const int N=0;",
            "int k=7; float r=N!=0?k/N:3; r+=N>0&&k/N>1; return float4(r,k%5,0,0);",
            None,
            Some([3., 2., 0., 0.]),
        ),
        (
            "static const uint N=0;",
            "uint k=7; float r=2; if(N>0) r=k%N; else r=k+N; return r;",
            Some([7., 7., 7., 7.]),
            Some([7., 7., 7., 7.]),
        ),
        (
            "static const int N=5;",
            "float b[3]={1,2,3}; float r=4; if(N<3) r=b[N]; if(N>=3) r+=b[N-3]; return r;",
            Some([7., 7., 7., 7.]),
            Some([7., 7., 7., 7.]),
        ),
        (
            "static const int N=5;",
            "float b[3]={1,2,3}; if(N<3) b[N]=9; return float4(b[0],b[1],b[2],6);",
            None,
            Some([1., 2., 3., 6.]),
        ),
        (
            "",
            "int n=0; int k=5; float r=1; if(n!=0) r=k/n; return r;",
            Some([1., 1., 1., 1.]),
            Some([1., 1., 1., 1.]),
        ),
        (
            "",
            "int a=5; float b[3]={1,2,3}; float r=8; if(a<3) r=b[a]; return r;",
            Some([8., 8., 8., 8.]),
            Some([8., 8., 8., 8.]),
        ),
        (
            "",
            "int a=-1; float3 b=float3(1,2,3); float r=8; if(a>=0) r=b[a]; return r;",
            Some([8., 8., 8., 8.]),
            Some([8., 8., 8., 8.]),
        ),
        (
            "",
            "uint s=33; int k=3; return float4(k<<s,(256u>>s),k<<(s&1),0);",
            Some([6., 128., 6., 0.]),
            Some([6., 128., 6., 0.]),
        ),
        (
            "",
            "int3 d=int3(1,0,2); int3 k=int3(7,8,9); float3 r=1; if(all(d!=0)) r=k/d; return float4(r,0);",
            Some([1., 1., 1., 0.]),
            Some([1., 1., 1., 0.]),
        ),
        (
            "",
            "int a=2147483647; int b=a+1; uint c=4294967295u; uint d=c+2; return float4(b<0,d,a*2,0);",
            Some([1., 1., -2., 0.]),
            Some([1., 1., -2., 0.]),
        ),
        (
            "",
            "int n=5; float b[3]={1,2,3}; if(n<3) b[n]=9; return float4(b[0],b[1],b[2],0);",
            Some([1., 2., 3., 0.]),
            Some([1., 2., 3., 0.]),
        ),
    ]);
}

#[test]
fn indexes_conditions_and_endless_loops_run_as_in_both_compilers() {
    check_both(&[
        (
            "static float n=0; int g(){n=n*2+1;return n;} int h(){n=n*3+1;return n;}",
            "float a[4][9]; for(int i=0;i<4;i++) for(int j=0;j<9;j++) a[i][j]=i*10+j; a[g()][h()]=99; return float4(a[1][4],a[3][1],n,0);",
            Some([14., 99., 3., 0.]),
            Some([14., 99., 3., 0.]),
        ),
        (
            "static float n=0; bool g(){n=n*2+1;return n>1;} bool h(){n=n*3+1;return n>1;}",
            "bool r=g()&&h(); return float4(r,n,0,0);",
            Some([0., 4., 0., 0.]),
            Some([0., 1., 0., 0.]),
        ),
        (
            "static float n=1; bool h(){n=0;return true;}",
            "bool r=n&&h(); return float4(r,n,0,0);",
            Some([1., 0., 0., 0.]),
            Some([1., 0., 0., 0.]),
        ),
        (
            "static float n=1; bool h(){n=5;return true;}",
            "float r=n*h()+(n>1&&h()?1:0); return float4(r,n,0,0);",
            Some([2., 5., 0., 0.]),
            Some([2., 5., 0., 0.]),
        ),
        (
            "static const float a[3]={1,2,3};",
            "return a.Length;",
            Some([3., 3., 3., 3.]),
            None,
        ),
        (
            "float f(float x){if(x>0) return 1; else return 2;}",
            "return f(1);",
            Some([1., 1., 1., 1.]),
            Some([1., 1., 1., 1.]),
        ),
        (
            "float f(float x){while(true){if(x>3) return x; x++;}}",
            "return f(1);",
            Some([4., 4., 4., 4.]),
            Some([4., 4., 4., 4.]),
        ),
        (
            "float f(float x){switch((int)x){case 1: return 4; default: return 5;}}",
            "return f(1);",
            Some([4., 4., 4., 4.]),
            Some([4., 4., 4., 4.]),
        ),
        (
            "",
            "float t=0; while(true){t++; if(t>4) break;} do{t++; if(t>9) break;}while(1); return t;",
            Some([10., 10., 10., 10.]),
            Some([10., 10., 10., 10.]),
        ),
        (
            "static float n=0; int g(){n=n*2+1;return n;} int h(){n=n*3+1;return n;}",
            "float a[4][9]; for(int i=0;i<4;i++) for(int j=0;j<9;j++) a[i][j]=i*10+j; return a[g()][h()];",
            Some([31., 31., 31., 31.]),
            Some([31., 31., 31., 31.]),
        ),
        (
            "static float4x4 m={0,1,2,3,10,11,12,13,20,21,22,23,30,31,32,33};",
            "int2 c=int2(1,0); float a=m[c.x][++c.y]; int i=1; float b=m[i][++i]; i=1; float d=m[++i][i]; return float4(a,b,d,0);",
            Some([11., 22., 21., 0.]),
            Some([11., 12., 22., 0.]),
        ),
        (
            "static float4x4 m={0,1,2,3,10,11,12,13,20,21,22,23,30,31,32,33}; static int n=0; int g(){n=n+1;return n;} int h(){n=n*2;return n;}",
            "return m[g()][h()];",
            Some([10., 10., 10., 10.]),
            Some([12., 12., 12., 12.]),
        ),
    ]);
}

#[test]
fn a_struct_can_implement_interfaces() {
    let globals = "interface I { float f(float x); }; namespace N { interface J { float g(); }; }
        struct B { float b; };
        class S : I, N::J { float a; float f(float x) { return x + a; } float g() { return 2; } };
        struct T : B, I { float f(float x) { return x * b; } };";
    let body = "S s; s.a = 3; T t; t.b = 4; return float4(s.f(1), s.g(), t.f(5), 0);";
    for dialect in [Dialect::d3d11(), Dialect::modern()] {
        check_in(dialect, globals, &[(body, [4.0, 2.0, 20.0, 0.0])]);
    }
}

#[test]
fn a_struct_can_overload_operators() {
    check_both(&[
        (
            "struct V{float x;float y; V operator+(V o){V r;r.x=x+o.x;r.y=y+o.y;return r;} V operator*(float s){V r;r.x=x*s;r.y=y*s;return r;} bool operator==(V o){return x==o.x&&y==o.y;}};",
            "V a={1,2}; V b={3,4}; V c=a+b*2; return float4(c.x,c.y,a==a,a==b);",
            None,
            Some([7., 10., 1., 0.]),
        ),
        (
            "struct V{float x; float operator()(float k){return x*k;} float operator[](int i){return x+i;} float operator-(){return -x;} bool operator!(){return x==0;}};",
            "V a={3}; return float4(a(2),a[4],0,0);",
            None,
            Some([6., 7., 0., 0.]),
        ),
        (
            "struct V{float x; bool operator&&(V o){return x>o.x;} float operator<(float o){return 9;} float operator,(float o){return 5;}};",
            "V a={3}; V b={2}; return float4(a&&b,a<1,0,0);",
            None,
            Some([1., 9., 0., 0.]),
        ),
        (
            "template<typename T> struct W{T v; W<T> operator+(W<T> o){W<T> r; r.v=v+o.v; return r;} W<T> operator*(T k){W<T> r;r.v=v*k;return r;}};",
            "W<float2> a; a.v=float2(1,2); W<float2> b=a+a*float2(3,4)+a; return float4(b.v,0,0);",
            None,
            Some([5., 12., 0., 0.]),
        ),
    ]);
}

#[test]
fn sizeof_counts_the_bytes_in_a_structured_buffer() {
    check_both(&[
        (
            "struct S{float3 a; bool b;}; struct B:S{int2 c; static float d;}; enum E{A}; struct M{float3x4 m; float2 q[3];};",
            "return float4(sizeof(S),sizeof(B),sizeof(M),sizeof(E));",
            None,
            Some([16., 24., 72., 4.]),
        ),
        (
            "struct Z{};",
            "float3 v[4]; float k; return float4(sizeof(v),sizeof(float2x2),sizeof(k)+sizeof k,sizeof(Z));",
            None,
            Some([48., 16., 8., 0.]),
        ),
        (
            "",
            "int i=1; uint s=sizeof(i++); return float4(s,i,sizeof(float[3]),sizeof(bool4));",
            None,
            Some([4., 1., 12., 16.]),
        ),
        ("", "return sizeof(1.0f);", None, Some([4., 4., 4., 4.])),
    ]);
}

/// The first error for a pixel shader with this body.
fn error(globals: &str, body: &str, dialect: Dialect) -> String {
    let source = format!("{globals}\nfloat4 main() : SV_Target {{ {body} }}");
    let options = Options {
        dialect,
        ..Options::default()
    };
    match translate("test.hlsl", &source, options) {
        Ok(output) => panic!("{globals} {body}\n{}", output.wgsl),
        Err(failed) => failed.diagnostics[0].message.clone(),
    }
}

#[test]
fn both_compilers_reject_these() {
    let no_return = "not every path through `f` returns a value";
    let cases = [
        (
            "float4 k; float f(float x){if(x>0) return 1;}",
            "return f(k.x);",
            no_return,
        ),
        (
            "float4 k; float f(float x){for(int i=0;i<4;i++) if(i==x) return i;}",
            "return f(k.x);",
            no_return,
        ),
        (
            "float4 k; float f(float x){switch((int)x){case 1: return 4;}}",
            "return f(k.x);",
            no_return,
        ),
        (
            "float4 k; float f(float x){if(x>0) return 1; discard;}",
            "return f(k.x);",
            no_return,
        ),
        (
            "",
            "float t=0; while(true){t++;} return t;",
            "this loop never ends",
        ),
        (
            "",
            "float t=0; do{t++;}while(true); return t;",
            "this loop never ends",
        ),
        (
            "",
            "float2x2 m={1,2,3,4}; return float4(m._11_m11,0,0);",
            "`._11_m11` is not a matrix element",
        ),
        (
            "",
            "float4 u=0; return u._x;",
            "`._x` is not a swizzle of float4",
        ),
        (
            "static const float a[2]={1,2};",
            "return a[2];",
            "the index 2 is out of bounds for float[2]",
        ),
        (
            "struct V{float x; float operator-(){return -x;}};",
            "V a={3}; return -a;",
            "cannot negate a struct",
        ),
    ];
    for (globals, body, message) in cases {
        for dialect in [Dialect::d3d11(), Dialect::modern()] {
            assert_eq!(error(globals, body, dialect), message, "{globals} {body}");
        }
    }
    let length = error(
        "static const float a[3]={1,2,3};",
        "return a.Length;",
        Dialect::modern(),
    );
    assert_eq!(length, "float[3] has no members");
    let size = error("", "return sizeof(1);", Dialect::modern());
    assert_eq!(size, "a number without a suffix has no size");
}

#[test]
fn modern_warns_when_the_order_of_the_arguments_matters() {
    let cases = [
        ("f(i,1)+f(i,2)", 0),
        ("max(f(i,1),f(i,2))", 1),
        ("max(f(i,1),i)", 1),
        ("max(f(i,1),2)", 0),
        ("f(i,i)", 0),
    ];
    for (value, count) in cases {
        let source = format!(
            "float f(inout int a,int b){{a+=b;return a;}} \
             float4 main():SV_Target{{int i=1; return {value};}}"
        );
        for (dialect, count) in [(Dialect::modern(), count), (Dialect::d3d11(), 0)] {
            let options = Options {
                dialect,
                ..Options::default()
            };
            let output = translate("test.hlsl", &source, options).expect("a translation");
            let warnings: Vec<_> = output.diagnostics.iter().map(|d| &d.message).collect();
            assert_eq!(warnings.len(), count, "{value} {warnings:?}");
        }
    }
}

#[test]
fn constant_tables_are_at_module_scope() {
    let list = |n: u32| {
        let values: Vec<_> = (0..n).map(|i| (i * 7 % 1009).to_string()).collect();
        values.join(", ")
    };
    let (small, large) = (list(5), list(2500));
    let globals = format!(
        "static const int G[2500] = {{ {large} }};
         int at(int i) {{ static const int A[5] = {{ {small} }}; const int B[5] = {{ {small} }};
             int C[5] = {{ {small} }}; C[i] += 1; return A[i] + B[i] * 100 + C[4 - i]; }}"
    );
    let body = format!(
        "static const int L[2500] = {{ {large} }}; int i = 1; if (G[0] == 0) i += 1;
         return float4(at(i), G[i + 2000], G[G[i + 2497]], L[i]);"
    );
    let result = run(&globals, &body, Dialect::modern());
    let g = |i: u32| (i * 7 % 1009) as f32;
    assert_eq!(result, [14. + 1400. + 15., g(2002), g(g(2499) as u32), 14.]);

    let source = format!("{globals} float4 main() : SV_Target {{ {body} }}");
    let output = translate("test.hlsl", &source, Options::default()).expect("a translation");
    // The two parts of the large table, which both names share, and the small table.
    let constants = output.wgsl.matches("\nconst ").count();
    assert_eq!(constants, 3, "{}", output.wgsl);

    // Tint reads at most 32 KiB with an index: 1024 elements of 32 bytes.
    let rows = vec!["1, 2, 3, 4, 5, 6"; 1500].join(", ");
    let structs = format!(
        "struct S {{ float3 a; float3 b; }}; static const S T[1500] = {{ {rows} }};
         float4 main(float4 p : SV_Position) : SV_Target {{ return T[(uint)p.x].b.xyzz; }}"
    );
    let output = translate("test.hlsl", &structs, Options::default()).expect("a translation");
    assert!(output.wgsl.contains("T: array<S, 1024>") && output.wgsl.contains("array<S, 476>"));

    // Each pass of an unrolled loop has a table of its own, and 0 is not -0.
    let source = "Texture2D t; SamplerState s; uint k;
        static const float zeros[5] = { 0.0, 1, 2, 3, 4 };
        float4 main() : SV_Target {
            float r = 0;
            [unroll] for (int i = 0; i < 2; i++) {
                int w[5] = { i, 5, 6, 7, 8 };
                r += t.SampleLevel(s, 0, 0, int2(i, 0)).x * w[k];
            }
            const float minus[5] = { -0.0, 1, 2, 3, 4 };
            const float small[4] = { 1, 2, 3, 4 };
            return float4(r, 1 / zeros[k], 1 / minus[k], small[k & 3]);
        }";
    let output = translate("test.hlsl", source, Options::default()).expect("a translation");
    let count = |text: &str| output.wgsl.matches(text).count();
    assert_eq!(count("let w: array<i32, 5>"), 2, "{}", output.wgsl);
    assert_eq!(count("\nconst "), 2, "{}", output.wgsl);
    assert_eq!(count("let small"), 1, "{}", output.wgsl);

    // FXC fills also a short table again when its elements are large.
    let rows = vec!["1"; 4 * 600].join(", ");
    let source = format!(
        "uint k; static const uint G[2500] = {{ {large} }}; static const uint N = 2500, one = G[G[2304] + N - 1093];
         float4 main() : SV_Target {{
             const float2x2 m[2] = {{ 1, 2, 3, 4, 5, 6, 7, 8 }};
             const float t[4][600] = {{ {rows} }};
             return m[k][1].xyxy + t[k][k] + one + G[k];
         }}"
    );
    let output = translate("test.hlsl", &source, Options::default()).expect("a translation");
    let expected = [
        "const one: u32 = 656u;",
        "\nconst m: array<mat2x2<f32>, 2>",
        "\nconst t: array<array<f32, 600>, 4>",
    ];
    for part in expected {
        assert!(output.wgsl.contains(part), "{part}: {}", output.wgsl);
    }
    assert!(output.diagnostics.is_empty());

    // Tint rejects a larger constant that is no array.
    let rows = vec!["1, 2, 3, 4"; 4 * 600].join(", ");
    let source = format!(
        "struct S {{ float4x4 m[600]; }}; static const S T = {{ {rows} }};
         float4 main(float4 p : SV_Position) : SV_Target {{ return T.m[(uint)p.x][0]; }}"
    );
    let warnings = |source: &str, target| {
        let options = Options {
            target,
            ..Options::default()
        };
        let output = translate("test.hlsl", source, options).expect("a translation");
        output.diagnostics.len()
    };
    assert_eq!(warnings(&source, Target::WebGpu), 1);
    assert_eq!(warnings(&source, Target::Naga), 0);
    // It rejects a variable of this size too.
    let body = "a[k] = 5; return a[k + 1];";
    for (size, large) in [(2048, 0), (2049, 1)] {
        let array = format!("float4 a[{size}];");
        let main = "float4 main() : SV_Target";
        let local = format!("uint k; {main} {{ {array} {body} }}");
        let global = format!("uint k; static {array} {main} {{ {body} }}");
        assert_eq!(warnings(&local, Target::WebGpu), large, "{local}");
        assert_eq!(warnings(&global, Target::WebGpu), large, "{global}");
    }

    let whole = format!(
        "static const int G[2500] = {{ {large} }}; int at(int t[2500], int i) {{ return t[i]; }}
         float4 main(float4 p : SV_Position) : SV_Target {{ return at(G, p.x); }}"
    );
    let failed = translate("test.hlsl", &whole, Options::default()).unwrap_err();
    assert!(failed.to_string().contains("more than 2047 values"));
}

#[test]
fn bit_fields_share_a_word() {
    check_both(&[
        (
            "struct S{uint a:4; uint b:4;}; void f(inout uint x){x=9;}",
            "S s=(S)0; f(s.a); return float4(s.a,s.b,0,0);",
            None,
            Some([9., 0., 0., 0.]),
        ),
        (
            "struct S{int a:4; uint b:4; bool c:1;};",
            "S s={1,2,1}; s.a=9; s.b=17; return float4(s.a,s.b,s.c,sizeof(S));",
            None,
            Some([-7., 1., 1., 4.]),
        ),
        (
            "struct S{int a:4; uint b:4; bool c:1;};",
            "S s=(S)0; s.a=9; s.b=17; s.c=true; s.b+=20; s.a++; return float4(s.a,s.b,s.c,sizeof(S));",
            None,
            Some([-6., 5., 1., 4.]),
        ),
        (
            "struct S{int a:4; uint b:4;}; struct T:S{uint c:4;};",
            "T s=(T)0; s.c=3; return float4(s.a,s.b,s.c,sizeof(T));",
            None,
            Some([0., 0., 3., 8.]),
        ),
        (
            "enum E{P,Q}; struct S{E a:1; uint b:3;};",
            "S s=(S)0; s.a=Q; return float4(s.a,s.b,s.a==Q,0);",
            None,
            Some([1., 0., 1., 0.]),
        ),
        (
            "enum E{P=-1,Q=3}; struct S{E a:2; uint b:3;};",
            "S s=(S)0; s.a=P; return float4(s.a,s.b,s.a==P,(int)s.a);",
            None,
            Some([-1., 0., 1., -1.]),
        ),
        (
            "struct S{int a:4; uint b:4; bool c:1; int g(){a=5; return a+b;}};",
            "S s=(S)0; s.b=3; int r=s.g(); S t=s; S u[2]; u[1]=t; u[1].b++; return float4(r,t.a,u[1].b,(s.b=20));",
            None,
            Some([8., 5., 4., 4.]),
        ),
        (
            "struct S{uint a:4,b:5; uint c;};",
            "S s=(S)0; s.b=40; return float4(s.a,s.b,s.c,sizeof(S));",
            None,
            Some([0., 8., 0., 8.]),
        ),
        (
            "struct S{uint a:2+2; uint b:4;};",
            "S s=(S)0; s.a=20; return float4(s.a,s.b,sizeof(S),0);",
            None,
            Some([4., 0., 4., 0.]),
        ),
        (
            "struct S{bool c:8; uint d:4;};",
            "S s=(S)0; s.c=true; s.d=3; return float4(s.c,s.d,sizeof(S),0);",
            None,
            Some([1., 3., 4., 0.]),
        ),
        (
            "struct S{bool c:1; bool d:1; uint e:31;};",
            "S s=(S)0; s.c=true; return float4(s.c,s.d,sizeof(S),0);",
            None,
            Some([1., 0., 8., 0.]),
        ),
        (
            "struct S{uint a:4; uint b:4;};",
            "S s={20,1}; uint r=(s.a+=13); return float4(r,s.a,s.b,0);",
            None,
            Some([1., 1., 1., 0.]),
        ),
        (
            "struct S{uint a:4; uint b:4;};",
            "S s=(S)0; uint r=s.a--; return float4(r,s.a,s.b,0);",
            None,
            Some([0., 15., 0., 0.]),
        ),
        (
            "struct S{uint a:4;};",
            "S s={1}; return s.a.x+s.a.xxxx;",
            None,
            Some([2., 2., 2., 2.]),
        ),
        (
            "struct S{uint a:4;}; void f(out uint x){x=17;}",
            "S s={1}; f(s.a); return s.a;",
            None,
            Some([1., 1., 1., 1.]),
        ),
        (
            "struct S{int a:32; int b:1;};",
            "S s={-5,1}; return float4(s.a,s.b,0,0);",
            None,
            Some([-5., -1., 0., 0.]),
        ),
        (
            "static const uint N=3; struct S{uint a:N; uint b:4;};",
            "S s={9,1}; return float4(s.a,s.b,0,0);",
            None,
            Some([9., 1., 0., 0.]),
        ),
        (
            "struct S{uint a:4; uint b:4;};",
            "S s={1,2}; uint k=s.b<<s.a; return k;",
            None,
            Some([4., 4., 4., 4.]),
        ),
    ]);
    let errors = [
        ("uint a : 33;", "a bit field cannot have 33 bits"),
        ("uint a : 0;", "a bit field cannot have 0 bits"),
        ("float a : 4;", "a bit field needs an integer type"),
        ("uint a[2] : 4;", "a bit field needs an integer type"),
        ("uint a : 4; uint a : 4;", "the field `a` is declared twice"),
    ];
    for (fields, message) in errors {
        let globals = format!("struct S {{ {fields} }};");
        assert_eq!(error(&globals, "return 1;", Dialect::modern()), message);
    }
    let globals = "struct S { uint a : 4; uint b : 4; }; struct T { S s; float f; };";
    for body in [
        "S s = (S)3;",
        "T t = { 1, 2, 3 };",
        "S s = { uint2(1, 2) };",
    ] {
        let found = error(globals, &format!("{body} return 1;"), Dialect::modern());
        assert!(
            found.contains("conversions of a struct with bit fields"),
            "{found}"
        );
    }
}

#[test]
fn void_values_and_a_second_this_are_errors() {
    let field = "struct S { int a; void b; }; float4 main() : SV_Target { S s; return 1; }";
    let local = "float4 main() : SV_Target { void x; return 1; }";
    let global = "static void x; float4 main() : SV_Target { return 1; }";
    let method = |params: &str, body: &str| {
        format!(
            "struct S {{ int a; int f({params}) {{ {body} return a + this.a; }} }};
            static S s; float4 main() : SV_Target {{ return s.f(1); }}"
        )
    };
    let twice = "`this` is declared twice";
    let cases = [
        (
            field.to_string(),
            "the field `b` cannot have the type `void`",
        ),
        (local.to_string(), "a variable cannot have the type `void`"),
        (global.to_string(), "a variable cannot have the type `void`"),
        (
            method("int this", ""),
            "the parameter `this` is declared twice",
        ),
        (method("int x", "int this = 4;"), twice),
        (
            method("int x", "for (int this = 0; this < 4; this++) {}"),
            twice,
        ),
    ];
    for (source, message) in cases {
        for dialect in [Dialect::d3d11(), Dialect::modern()] {
            let options = Options {
                dialect,
                ..Options::default()
            };
            let error = translate("test.hlsl", &source, options).unwrap_err();
            assert!(error.to_string().contains(message), "{error}");
        }
    }
}

#[test]
fn dxc_can_call_a_static_method_on_an_object() {
    let globals = "static float n = 0;
        struct A { float w; static float f(float x) { return x * 2; } static float f(float x, float y) { return x * y; } };
        struct B : A { float v; };
        A make() { n += 1; A a; a.w = n; return a; }";
    let body = "A a = make(); B b = (B)0; return float4(a.f(4), b.f(5, 6), make().f(3), n);";
    let result = run(globals, body, Dialect::modern());
    assert_eq!(result, [8., 30., 6., 2.]);
    let both = "struct C { float w; static float f(float x) { return x * 2; } float f(float x, float y) { return x + y + w; }
        template<typename T> static T twice(T x) { return x * 2; } };";
    let calls = "C c; c.w = 1; return float4(c.f(3), c.f(3, 4), c.twice<float>(5), c.twice(6.0));";
    assert_eq!(run(both, calls, Dialect::modern()), [6., 8., 10., 12.]);
    let unclear = "struct D { float f(int x) { return 1; } static float f(float x) { return 2; } };
        float4 main() : SV_Target { D d; return d.f(1.5); }";
    let failed = translate("test.hlsl", unclear, Options::default()).unwrap_err();
    assert!(failed.diagnostics.iter().any(|d| d.unsupported), "{failed}");
    let inside = "struct E { float w; static float f(float x) { return x * 2; } float f(float x, float y) { return x + y + w; }
        float all() { return f(3) * 100 + f(3, 4); } };";
    let calls = "E e; e.w = 1; return e.all();";
    assert_eq!(run(inside, calls, Dialect::modern()), [608.; 4]);
    let base = "struct A { float w; float g(float x) { return x + w; } void set(float x) { w = x; } static float s(float x) { return x * 3; } };
        struct B : A { float g(float x) { return x * 100; } };";
    let calls = "B b; b.w = 7; float g = b.A::g(3); b.A::set(9); return float4(g, b.g(3), b.A::s(4), b.A::w);";
    assert_eq!(run(base, calls, Dialect::modern()), [10., 300., 12., 9.]);
    let source = format!("{globals} float4 main() : SV_Target {{ {body} }}");
    let options = Options {
        dialect: Dialect::d3d11(),
        ..Options::default()
    };
    let failed = translate("test.hlsl", &source, options).unwrap_err();
    assert!(failed.to_string().contains("has no method `f`"), "{failed}");
}

// naga cannot compute a constant `select` with a constructor in a constructor.
#[test]
fn a_constant_choice_leaves_no_select() {
    let globals = "static const float2 D = float2(0.5, 0.25);
        static const float4 K = 2 > 1 ? float4(D, D) : float4(D, 0, 0);";
    check_with(
        globals,
        &[
            ("return K;", [0.5, 0.25, 0.5, 0.25]),
            (
                "return 0 ? float4(1, 1, 1, 1) : float4(float3(D, 0.75), 1);",
                [0.5, 0.25, 0.75, 1.0],
            ),
            (
                "return float4(bool2(true, false) ? D : float2(2, 3), 0, 1);",
                [0.5, 3.0, 0.0, 1.0],
            ),
        ],
    );
}

#[test]
fn a_vector_condition_makes_a_vector_of_plain_numbers() {
    let globals = "static float2 p = float2(1, 2);";
    let body = "uint2 b = 1; b = b | (p.xy < p.yx ? 32 : 0); return b.xyxy;";
    check_with(globals, &[(body, [33.0, 1.0, 33.0, 1.0])]);
}
