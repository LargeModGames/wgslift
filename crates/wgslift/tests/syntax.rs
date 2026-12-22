//! Declarations that the parser rewrites, through the whole translator.

use wgslift::{Dialect, Options, translate};

fn wgsl(text: &str) -> String {
    let options = Options {
        dialect: Dialect::d3d9_legacy(),
        ..Options::default()
    };
    match translate("t.hlsl", text, options) {
        Ok(output) => output.wgsl,
        Err(e) => panic!("{:#?}", e.diagnostics),
    }
}

#[test]
fn structs_without_a_name_and_global_names() {
    let out = wgsl(
        "typedef struct { float a; } S;\n\
         static struct { struct { float q; } i; } g;\n\
         static float x = 5;\n\
         namespace N { static float x = 1; float f() { return x + ::x; } }\n\
         float4 main(float4 t : TEXCOORD0) : COLOR0 {\n\
           ::S s; s.a = t.x; float x = 2; g.i.q = t.y;\n\
           return float4(s.a, ::x + x, g.i.q, ::N::f());\n\
         }",
    );
    for part in [
        "struct S {",
        "var<private> g: unnamed_struct_2;",
        "i: unnamed_struct_2_unnamed_struct_3,",
        "return N_x + x;",
        "vec4<f32>(s.a, x + x_1, g.i.q, N_f())",
    ] {
        assert!(out.contains(part), "{part}\n{out}");
    }
}
