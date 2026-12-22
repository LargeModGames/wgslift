//! `Options::bindings`: the `@group` and the `@binding` of each resource.

use wgslift::{Bindings, Dialect, Options, Output, RegisterShifts, translate};

const SHIFTS: RegisterShifts = RegisterShifts {
    b: 0,
    t: 10,
    s: 20,
    u: 30,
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
fn two_resources_in_one_place_are_an_error() {
    let globals = "Texture2D a : register(t0); SamplerState s : register(s0);";
    let value = "return a.Sample(s, p.xy);";
    let none = RegisterShifts {
        b: 0,
        t: 0,
        s: 0,
        u: 0,
    };
    let error = run(globals, value, 0, Bindings::Registers(none)).unwrap_err();
    assert!(
        error.contains("`a` and `s` are both @group(0) @binding(0)"),
        "{error}"
    );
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
