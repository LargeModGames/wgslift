//! Which overload a call takes. The expected results come from dxc 1.8 and fxc 10.1,
//! which agree on all of them.

use wgslift::{Dialect, Options, translate};

const TYPES: [&str; 11] = [
    "bool",
    "int",
    "uint",
    "min16int",
    "min12int",
    "min16uint",
    "float",
    "half",
    "double",
    "min16float",
    "min10float",
];

/// The type of the parameter that `call` picks among `overloads`, or its error.
fn picked(overloads: &[&str], call: &str) -> String {
    let functions: String = overloads
        .iter()
        .map(|t| format!("float f({t} x) {{ return {}.5; }}\n", number(t)))
        .collect();
    let params: Vec<String> = TYPES
        .iter()
        .filter(|t| **t != "double")
        .map(|t| format!("nointerpolation {t} v_{t} : V{}", number(t)))
        .collect();
    let source = format!(
        "{functions}float4 main({}) : SV_Target {{ double v_double = 1.5; return {call}; }}",
        params.join(", ")
    );
    let options = Options {
        dialect: Dialect::modern(),
        ..Options::default()
    };
    match translate("test.hlsl", &source, options) {
        Ok(output) => {
            // The functions that are not called are not in the output.
            let called = |t: &&&str| output.wgsl.contains(&format!("return {}.5f;", number(t)));
            let names: Vec<&str> = overloads.iter().filter(called).copied().collect();
            names.join(" ")
        }
        Err(failed) => failed.to_string(),
    }
}

fn number(ty: &str) -> usize {
    100 + TYPES.iter().position(|t| *t == ty).expect("a known type")
}

#[test]
fn operators_and_intrinsics_have_the_type_of_their_operands() {
    for (expression, ty) in [
        ("v_half + v_half", "half"),
        ("v_half + v_float", "float"),
        ("v_half + v_min16float", "float"),
        ("v_half + v_int", "float"),
        ("v_half + 1", "half"),
        ("v_half * 2.0", "half"),
        ("v_half * 2.0f", "float"),
        ("v_double + v_half", "double"),
        ("v_min16float + v_min10float", "min16float"),
        ("v_min10float + 1", "min10float"),
        ("v_min16float + v_int", "min16float"),
        ("v_min16float * v_bool", "min16float"),
        ("v_min16int + v_int", "int"),
        ("v_min16int + v_min16uint", "min16uint"),
        ("v_min12int + v_min16int", "min16int"),
        ("v_min12int + v_min16uint", "min16uint"),
        ("v_min16uint + v_int", "uint"),
        ("v_min16int + 1", "min16int"),
        ("v_min16int + 1u", "uint"),
        ("v_min16int + 1.0", "float"),
        ("1 + v_min16uint + 1", "min16uint"),
        ("(1 + 1.0) * v_min16float", "min16float"),
        ("v_min16uint + (1 << 2)", "min16uint"),
        ("v_min16float * (v_bool ? 1.0 : 0.0)", "min16float"),
        ("v_bool ? v_min16float : 1.0", "min16float"),
        ("v_bool ? v_min16float : v_float", "float"),
        ("v_bool ? v_min16int : 1.0", "float"),
        ("v_int << v_min16uint", "int"),
        ("v_min16uint << v_int", "min16uint"),
        ("v_min16uint >> 1", "min16uint"),
        ("~v_min12int", "min12int"),
        ("-v_min16float", "min16float"),
        ("v_min16float < 1", "bool"),
        ("(min16float)v_float", "min16float"),
        ("min16float2(v_float, 1).y", "min16float"),
        ("min16float2x2(1, 2, 3, 4)[1].x", "min16float"),
        ("min16float2x2(1, 2, 3, 4)._m01", "min16float"),
        ("v_min16float.xxx.y", "min16float"),
        ("sin(v_min16float)", "min16float"),
        ("sin(v_min16int)", "float"),
        ("sqrt(v_double)", "float"),
        ("abs(v_min16int)", "min16int"),
        ("max(v_double, 1)", "double"),
        ("max(v_min16float, 1.0)", "min16float"),
        ("max(v_min16float, v_float)", "float"),
        ("max(v_min16float, v_int)", "min16float"),
        ("dot(v_half.xx, v_half.xx)", "half"),
        ("mul(v_min16float.xx, v_min16float.xx)", "min16float"),
        ("lerp(v_min16float, v_min16float, 0.5)", "min16float"),
        ("sign(v_min16int)", "int"),
        ("countbits(v_min16uint)", "uint"),
        ("isnan(v_min16float)", "bool"),
        ("1.0f", "float"),
        ("1u", "uint"),
    ] {
        assert_eq!(
            picked(&TYPES, &format!("f({expression})")),
            ty,
            "{expression}"
        );
    }
}

/// The conversions from the cheapest to the dearest; the ones in a line cost the same.
const ORDER: [&str; 10] = [
    "1>uint 1.0>half 1.0>double",
    "float>double half>float half>double min10float>min16float min10float>float \
     min16float>float min16float>double min12int>min16int min12int>int min16int>int \
     min16uint>uint",
    "uint>int",
    "min16uint>int",
    "int>uint",
    "1>bool 1.0>bool 1.0>int 1.0>min16uint double>float double>int double>bool float>half \
     float>int float>min16float half>bool int>bool int>min16int int>min12int \
     min16float>int min16float>min10float min16float>uint min16int>min12int min16int>bool \
     min16uint>min16int uint>min16int uint>min16uint",
    "half>int half>min16float min16float>half min10float>half",
    "int>min16uint",
    "1>float 1>half 1>min16int 1>min16uint 1.0>min16float bool>int bool>half bool>float \
     bool>min16int int>float int>double int>min16float min16int>float min16int>uint \
     min16int>min16uint min16int>min16float min16uint>float min12int>uint uint>float",
    "int>half min12int>half min16int>half min16uint>half uint>half",
];

#[test]
fn the_overload_with_the_cheapest_conversions_wins() {
    let conversions: Vec<(usize, &str, &str)> = ORDER
        .iter()
        .enumerate()
        .flat_map(|(i, line)| {
            let split = |c| str::split_once(c, '>').expect("from>to");
            line.split_whitespace()
                .map(split)
                .map(move |(a, b)| (i, a, b))
        })
        .collect();
    let exact = |a: &str| match a {
        "1" => "int",
        "1.0" => "float",
        _ => TYPES[number(a) - 100],
    };
    let value = |a: &str| match a {
        "1" | "1.0" => a.to_string(),
        _ => format!("v_{a}"),
    };
    let params: Vec<String> = TYPES
        .iter()
        .filter(|t| **t != "double")
        .map(|t| format!("nointerpolation {t} v_{t} : V{}", number(t)))
        .collect();
    // Two overloads for each pair of conversions, where each needs one of them.
    let (mut functions, mut calls) = (String::new(), String::new());
    let mut count = 0;
    let mut ties = Vec::new();
    for (i, (cost_a, a, to_a)) in conversions.iter().enumerate() {
        for (cost_b, b, to_b) in &conversions[i + 1..] {
            let (from_a, from_b) = (exact(a), exact(b));
            let call = format!("f{count}({}, {})", value(a), value(b));
            let pair = format!(
                "float f{count}({to_a} x, {from_b} y) {{ return 1; }}\n\
                 float f{count}({from_a} x, {to_b} y) {{ undeclared(); return 1; }}\n"
            );
            if cost_a == cost_b {
                ties.push((pair, call));
            } else {
                // The second overload has an error, which shows when it wins.
                functions += &pair.replace("undeclared();", "InterlockedAdd(t[0], 1);");
                calls += &format!("sum += {call};\n");
            }
            count += 1;
        }
    }
    let params = params.join(", ");
    let shader = |functions: &str, calls: &str| {
        let source = format!(
            "RWTexture1D<uint> t; {functions}
            float4 main({params}) : SV_Target {{ double v_double = 1.5; float sum = 0; {calls}
            return sum; }}"
        );
        let options = Options {
            dialect: Dialect::modern(),
            ..Options::default()
        };
        translate("test.hlsl", &source, options).map_err(|failed| failed.to_string())
    };
    if let Err(message) = shader(&functions, &calls) {
        panic!("{}", &message[..message.len().min(600)]);
    }
    for (pair, call) in ties.iter().step_by(17) {
        let pair = pair.replace("undeclared();", "");
        let error = shader(&pair, &format!("sum += {call};")).expect_err(call);
        assert!(error.contains("is ambiguous"), "{pair} {call}: {error}");
    }
}

#[test]
fn overloads_can_differ_in_types_that_are_equal_in_wgsl() {
    let source = "
        half3 luma(half3 c) { return c * 0.5; }
        float3 luma(float3 c) { return c * 0.25; }
        min16float3 luma(min16float3 c) { return c * 0.125; }
        struct Light { half3 color; float3 position; };
        cbuffer Scene { Light light; };
        Texture2D<min16float4> image;
        float4 main() : SV_Target {
            half3 a = luma(light.color);
            float3 b = luma(light.position);
            return float4(a + b + luma(image[uint2(0, 0)].rgb), 1);
        }";
    let options = Options {
        dialect: Dialect::modern(),
        ..Options::default()
    };
    let output = translate("test.hlsl", source, options).expect("translates");
    for part in [
        "fn luma(c: vec3<f32>) -> vec3<f32> {\n    return c * vec3<f32>(0.5f);",
        "fn luma_1(c: vec3<f32>) -> vec3<f32> {\n    return c * vec3<f32>(0.25f);",
        "luma(Scene.light.color)",
        "luma_1(Scene.light.position)",
        "+ luma_2(",
    ] {
        assert!(output.wgsl.contains(part), "{part}\n{}", output.wgsl);
    }
}

#[test]
fn the_form_of_a_number_chooses_an_overload() {
    let types = ["half", "float", "double", "int", "uint"];
    let functions: String = (types.iter().zip(1..))
        .map(|(ty, i)| format!("float f({ty} x) {{ return {i}; }}\n"))
        .collect();
    let (fxc, dxc) = (Dialect::d3d11(), Dialect::modern());
    for (number, dialect, ty) in [
        ("0x1", &fxc, "uint"),
        ("1 + 010", &fxc, "uint"),
        ("3000000000", &fxc, "int"),
        ("1u", &dxc, "uint"),
        ("1.0h", &fxc, "half"),
        ("1.0h", &dxc, "float"),
        ("1.0L", &fxc, "double"),
        ("1.0L", &dxc, "double"),
    ] {
        let options = Options {
            dialect: dialect.clone(),
            ..Options::default()
        };
        let source = format!("{functions} float4 main() : SV_Target {{ return f({number}); }}");
        let wgsl = translate("test.hlsl", &source, options)
            .unwrap_or_else(|e| panic!("{number}: {e}"))
            .wgsl;
        let value = 1 + types.iter().position(|t| *t == ty).expect("a type");
        assert!(
            wgsl.contains(&format!("return {value}.0f;")),
            "{number}\n{wgsl}"
        );
    }
}
