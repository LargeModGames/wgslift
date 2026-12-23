//! Tests of the parts of effect files.

use super::decl::{show, value};
use super::*;

/// The value of the first variable.
fn first_value(text: &str) -> String {
    let unit = ok(text);
    match &unit.items[0] {
        Item::Variable(v) => value(v.declarators[0].init.as_ref().expect("a value")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn techniques_are_skipped_with_their_annotations() {
    let text = "technique T < string s = \"a > b\"; int n = 1; > {\n\
          pass P0 < bool b = true; > { PixelShader = compile ps_3_0 main(); ZEnable = FALSE; }\n\
          pass { }\n\
        }\n\
        technique { pass { } }\n\
        TECHNIQUE t1 { Pass p { } };\n\
        technique10 T10 { pass P { SetPixelShader(CompileShader(ps_4_0, main())); } }\n\
        fxgroup G { technique11 T { pass P { } } }\n\
        float x;";
    let parsed = parse("t.hlsl", text, Options::default());
    assert!(!parsed.has_errors(), "{:?}", parsed.diagnostics);
    assert_eq!(
        show(&parsed.unit.items),
        "technique; technique; technique; technique; technique; float x"
    );
    let Item::Technique(span) = &parsed.unit.items[1] else {
        panic!()
    };
    assert_eq!(parsed.files.text(*span), "technique { pass { } }");
    assert_eq!(errors("technique T { pass P { }").len(), 1);
    assert_eq!(errors("technique T;").len(), 1);
}

#[test]
fn states_of_objects() {
    for (text, tree) in [
        (
            "BlendState b { BlendEnable[0] = TRUE; SrcBlend = ONE; };",
            "{BlendEnable[0]=TRUE SrcBlend=ONE}",
        ),
        (
            "DepthStencilState d = { DepthEnable = FALSE; };",
            "{DepthEnable=FALSE}",
        ),
        (
            "RasterizerState r[2] { { CullMode = None; }, { } };",
            "{{CullMode=None} {}}",
        ),
        (
            "SamplerState s { BorderColor = {0, 0, 0, 1}; Texture = <t>; };",
            "{BorderColor=(, 0 0 0 1) Texture=t}",
        ),
        (
            "sampler s <int a = 1;> = sampler_state { Texture = (t); MinFilter = linear; ZEnable = true; };",
            "{Texture=t MinFilter=linear ZEnable=true}",
        ),
        (
            "sampler s[2] = { sampler_state { Texture = <t>; }, sampler_state { Texture = <u>; } };",
            "{{Texture=t} {Texture=u}}",
        ),
        (
            "stateblock b = stateblock_state { ZEnable = 1; };",
            "{ZEnable=1}",
        ),
        (
            "DepthStencilState d : register(s1) { Mask = 0xff; };",
            "{Mask=0xff}",
        ),
        (
            "PixelShader p = compile ps_3_0 main(1, 2);",
            "(call compile ps_3_0 (call main 1 2))",
        ),
        (
            "PixelShader p = CompileShader(ps_5_0, main());",
            "(call CompileShader ps_5_0 (call main ))",
        ),
        (
            "VertexShader v[1] = { compile vs_2_0 f() };",
            "{(call compile vs_2_0 (call f ))}",
        ),
        (
            "PixelShader p = asm { ps_2_0 ; it's 1.#Q\n mov oC0, c0 };",
            "asm",
        ),
        ("string s = \"a\" \"b\";", "\"ab\""),
        ("float a[2] = { x, y };", "{x y}"),
        (
            "float a[2] = { x = f(1, 2), y };",
            "{(= None x (call f 1 2)) y}",
        ),
        ("float a[1] = { x[1] = y };", "{(= None ([] x 1) y)}"),
    ] {
        assert_eq!(first_value(text), tree, "{text}");
    }
    assert_eq!(
        errors("BlendState b { SrcBlend = ONE };\nfloat x;").len(),
        1
    );
    assert!(errors("float x = 1 ' 2;")[0].contains("unexpected character"));
}

#[test]
fn effect_words_are_names_elsewhere() {
    ok("float f(float pass, float technique1) { float compile = pass; return compile; }");
    ok("struct S { float pass; }; float g(S s) { return s.pass; }");
}

#[test]
fn annotations_after_functions_and_parameters() {
    ok("float4 f(float2 uv : TEXCOORD0 <string s = \"x\";>) : COLOR0 <int a = 1;> { return 1; }");
}

#[test]
fn empty_states() {
    ok("SamplerState s { ; Filter = 0;; };");
}
