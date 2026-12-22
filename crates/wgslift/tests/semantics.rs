//! Compares the results of translated shaders with the results of FXC (`ps_5_0`)
//! and DXC (`ps_6_0`), which fold each of these bodies to a constant.

mod interp;

use interp::{Machine, S, scalars};
use wgslift::{Dialect, Options, translate};

/// The four components that `float4 main()` with this body returns.
fn run(body: &str) -> Vec<f32> {
    let source = format!("float4 main() : SV_Target {{ {body} }}");
    let options = Options {
        dialect: Dialect::modern(),
        ..Options::default()
    };
    let wgsl = translate("test.hlsl", &source, options)
        .unwrap_or_else(|e| panic!("{body}\n{e}"))
        .wgsl;
    let module = naga::front::wgsl::parse_str(&wgsl)
        .unwrap_or_else(|e| panic!("{body}\n{}\n{wgsl}", e.emit_to_string(&wgsl)));
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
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

fn check(cases: &[(&str, [f32; 4])]) {
    for (body, expected) in cases {
        assert_eq!(run(body), expected, "{body}");
    }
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
