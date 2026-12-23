//! `Options::bindings`: the `@group` and the `@binding` of each resource.

use wgslift::{Bindings, Dialect, Options, Output, RegisterShifts, Stage, translate};

const SHIFTS: RegisterShifts = RegisterShifts {
    b: 0,
    t: 10,
    s: 20,
    u: 30,
    counter: 40,
};

fn run(globals: &str, value: &str, group: u32, bindings: Bindings<'_>) -> Result<Output, String> {
    let source = format!("{globals} float4 main(float4 p : SV_Position) : SV_Target {{ {value} }}");
    let options = Options {
        dialect: Dialect::modern(),
        group,
        bindings,
        ..Options::default()
    };
    translate("test.hlsl", &source, options).map_err(|failed| failed.to_string())
}

/// Each binding as `name[index] group.binding`, after a check that the WGSL has it.
fn places(output: &Output) -> Vec<String> {
    let place = |b: &wgslift::reflection::Binding| {
        let attributes = format!("@group({}) @binding({})", b.group, b.binding);
        assert!(output.wgsl.contains(&attributes), "{}", output.wgsl);
        let index = b.array_index.map(|i| format!("[{i}]")).unwrap_or_default();
        format!("{}{index} {}.{}", b.name, b.group, b.binding)
    };
    output.reflection.bindings.iter().map(place).collect()
}

#[test]
fn registers_and_spaces_give_the_bindings() {
    let globals = "cbuffer A : register(b2) { float a; } cbuffer B { float b; } float g;
        Texture2D z; Texture2D y : register(t1); Texture2D arr[3]; Texture2D x; Texture2D none;
        Texture2D far : register(t0, space1); SamplerState s; SamplerState s0 : register(s0);
        RWStructuredBuffer<float> u;";
    let value = "u[0] = a + b + g; return z.Sample(s, p.xy) + y.Sample(s0, p.xy)
        + arr[1].Sample(s, p.xy) + x.Sample(s, p.xy) + far.Sample(s, p.xy);";
    let output = run(globals, value, 0, Bindings::Registers(SHIFTS)).unwrap();
    let mut found = places(&output);
    found.sort();
    let expected = [
        "$Globals 0.0",
        "A 0.2",
        "B 0.1",
        "arr[1] 0.13",
        "far 1.10",
        "s 0.21",
        "s0 0.20",
        "u 0.30",
        "x 0.15",
        "y 0.11",
        "z 0.10",
    ];
    assert_eq!(found, expected);
    let moved = run(globals, value, 2, Bindings::Registers(SHIFTS)).unwrap();
    assert!(moved.reflection.bindings.iter().all(|b| b.group >= 2));
}

#[test]
fn vulkan_bindings_count_without_a_register() {
    let globals =
        "[[vk::binding(4, 1)]] Texture2D a; [[vk::binding(5)]] Texture2D b : register(t3);
        [[vk::binding(0)]] SamplerState s; float g;";
    let value = "return a.Sample(s, p.xy) + b.Sample(s, p.xy) + g;";
    let output = run(globals, value, 0, Bindings::Registers(SHIFTS)).unwrap();
    assert_eq!(
        places(&output),
        ["s 0.0", "$Globals 0.1", "b 0.13", "a 1.4"]
    );
    let packed = run(globals, value, 0, Bindings::Packed).unwrap();
    assert_eq!(places(&packed), ["$Globals 0.0", "a 0.1", "b 0.2", "s 0.3"]);
}

#[test]
fn a_function_chooses_the_bindings() {
    let globals = "Texture2D arr[2] : register(t4); SamplerState s;";
    let value = "return arr[0].Sample(s, p.xy) + arr[1].Sample(s, p.xy);";
    let mut choose = |b: &wgslift::reflection::Binding| match b.register {
        Some(r) => (3, r.index),
        None => (1, b.binding),
    };
    let output = run(globals, value, 0, Bindings::Custom(&mut choose)).unwrap();
    assert_eq!(places(&output), ["s 1.2", "arr[0] 3.4", "arr[1] 3.5"]);
}

#[test]
fn the_elements_of_an_array_keep_their_registers() {
    let globals = "Buffer<float4> a[2] : register(t0); Texture2D r[5] : register(t4);
        StructuredBuffer<float4> b; StructuredBuffer<float4> c; StructuredBuffer<float4> d;";
    let output = run(
        globals,
        "return a[0][0] + b[0] + c[0] + d[0];",
        0,
        Bindings::Registers(SHIFTS),
    );
    assert_eq!(
        places(&output.unwrap()),
        ["a[0] 0.10", "b 0.12", "c 0.13", "d 0.14"]
    );
}

#[test]
fn an_automatic_register_has_the_class_and_the_space_of_the_declaration() {
    let globals = "tbuffer A { float4 a; } TextureBuffer<float4x4> none; struct S { float4 x; };
        TextureBuffer<S> b; Texture2D t; Texture2D far : register(space2);";
    let output = run(
        &globals.replace("TextureBuffer<float4x4> none; ", ""),
        "return a + b.x + t[uint2(0, 0)] + far[uint2(0, 0)];",
        0,
        Bindings::Registers(SHIFTS),
    );
    let mut found = places(&output.unwrap());
    found.sort();
    assert_eq!(found, ["A 0.10", "b 0.11", "far 2.10", "t 0.12"]);
}

#[test]
fn a_counter_has_the_place_of_its_buffer() {
    let globals =
        "cbuffer Frame : register(b0) { float a; } RWStructuredBuffer<float> r[2] : register(u4);
        AppendStructuredBuffer<float> far : register(u1, space1); RWStructuredBuffer<float> free;
        [[vk::binding(3, 2)]] AppendStructuredBuffer<float> vulkan;";
    let count =
        "far.Append(1); vulkan.Append(1); free.IncrementCounter(); r[1].IncrementCounter();";
    for (value, frame) in [("return 1;", false), ("return a;", true)] {
        let body = format!("{count} {value}");
        let output = run(globals, &body, 0, Bindings::Registers(SHIFTS)).unwrap();
        let mut found = places(&output);
        assert_eq!(found.first().is_some_and(|p| p == "Frame 0.0"), frame);
        found.retain(|p| p != "Frame 0.0");
        let expected = [
            "free 0.30",
            "r[1] 0.35",
            "free 0.40",
            "r[1] 0.45",
            "far 1.31",
            "far 1.41",
            "vulkan 2.3",
            "vulkan 2.43",
        ];
        assert_eq!(found, expected);
    }
}

#[test]
fn a_register_of_another_class_is_an_error() {
    for (globals, value, class) in [
        ("cbuffer A : register(t0) { float4 a; }", "a", "`b` or `c`"),
        (
            "Texture2D a : register(u0);",
            "a[uint2(0, 0)]",
            "`t` or `s`",
        ),
        ("RWBuffer<float4> a : register(t0);", "a[0]", "`u`"),
        ("StructuredBuffer<float4> a : register(b0);", "a[0]", "`t`"),
    ] {
        let error = run(globals, &format!("return {value};"), 0, Bindings::Packed).unwrap_err();
        let message = format!("this needs a register of the type {class}");
        assert!(error.contains(&message), "{error}");
    }
}

#[test]
fn two_resources_in_one_place_are_an_error() {
    let globals = "Texture2D a : register(t0); SamplerState s : register(s0);";
    let value = "return a.Sample(s, p.xy);";
    let none = RegisterShifts {
        b: 0,
        t: 0,
        s: 0,
        u: 0,
        counter: 0,
    };
    let error = run(globals, value, 0, Bindings::Registers(none)).unwrap_err();
    assert!(
        error.contains("`a` and `s` are both @group(0) @binding(0)"),
        "{error}"
    );
    let shader =
        "AppendStructuredBuffer<float> a; [numthreads(1, 1, 1)] void main() { a.Append(1); }";
    let options = Options {
        stage: Stage::Compute,
        bindings: Bindings::Registers(none),
        ..Options::default()
    };
    let error = translate("test.hlsl", shader, options)
        .unwrap_err()
        .to_string();
    let message = "`a` and the counter of `a` are both @group(0) @binding(0)";
    assert!(error.contains(message), "{error}");
    let globals = "Texture2D a : register(t4294967295); SamplerState s;";
    let error = run(globals, value, 0, Bindings::Registers(SHIFTS)).unwrap_err();
    assert!(
        error.contains("the register of `a` is too large"),
        "{error}"
    );
}

#[test]
fn a_high_group_is_a_required_limit() {
    let globals = "Texture2D a : register(t0, space5); SamplerState s;";
    let value = "return a.Sample(s, p.xy);";
    let output = run(globals, value, 0, Bindings::Registers(SHIFTS)).unwrap();
    let limits = output.reflection.limits;
    assert!(
        limits
            .iter()
            .any(|l| l.name == "maxBindGroups" && l.value == 6),
        "{limits:?}"
    );
}
