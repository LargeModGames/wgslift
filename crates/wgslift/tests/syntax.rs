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

#[test]
fn declarations_that_only_the_parser_knows_have_their_own_errors() {
    let main = "float4 main() : SV_Target { return 0; }";
    for (text, message) in [
        (
            "namespace N { } using namespace N;",
            "`using namespace` is not supported yet",
        ),
        (
            "namespace N { float x; } using N::x;",
            "`using` of a name is not supported yet",
        ),
        (
            "_Static_assert(1 + 1 == 3, \"no\");",
            "the static assertion failed: \"no\"",
        ),
    ] {
        let options = Options {
            dialect: Dialect::modern(),
            ..Options::default()
        };
        let error = translate("t.hlsl", &format!("{text}\n{main}"), options).expect_err(text);
        assert!(
            error.diagnostics[0].message.starts_with(message),
            "{:?}",
            error.diagnostics
        );
    }
    wgsl(&format!(
        "static const int N = 2; _Static_assert(N * 2 == 4, \"no\");\n{main}"
    ));
}

/// A shader with `body` before the end of its entry point.
fn shader(body: &str) -> String {
    format!(
        "float g(float a) {{ return a + 1; }}\n\
         float h(float a, inout float b) {{ b += a; return a; }}\n\
         struct S {{ float a; S f() {{ return this; }} }};\n\
         sampler tex;\n\
         float4 main(float4 t : TEXCOORD0) : COLOR0 {{\n\
           float x = t.x; float v[4] = {{ 1, 2, 3, 4 }}; S s; s.a = x;\n\
           {body}\n\
           return x;\n\
         }}"
    )
}

/// Translates on a thread with the stack that a new thread has by default.
fn translate_on_thread(texts: Vec<String>) -> Vec<String> {
    let run = move || {
        let both = || [Dialect::d3d9_legacy(), Dialect::modern()];
        let runs = texts
            .iter()
            .flat_map(|t| both().map(|dialect| (t, dialect)));
        runs.map(|(text, dialect)| {
            let options = Options {
                dialect,
                ..Options::default()
            };
            match translate("t.hlsl", text, options) {
                Ok(output) => output.wgsl,
                Err(e) if e.diagnostics[0].message.contains("for WGSL") => String::new(),
                Err(e) => panic!("{text:.600}\n{:?}", e.diagnostics[0]),
            }
        })
        .collect()
    };
    let thread = std::thread::Builder::new().stack_size(2 << 20);
    thread.spawn(run).unwrap().join().unwrap()
}

#[test]
fn the_deepest_nesting_fits_the_stack_of_a_thread() {
    let around = |before: &str, after: &str, n: usize| {
        shader(&format!("x = {}x{};", before.repeat(n), after.repeat(n)))
    };
    let blocks = |before: &str, after: &str, n: usize| {
        shader(&format!("{}x = 1;{}", before.repeat(n), after.repeat(n)))
    };
    translate_on_thread(vec![
        around("(", ")", 120),
        around("x + (", ")", 120),
        around("x < (", ")", 120),
        around("x > 1 && (", ")", 120),
        around("- ", "", 120),
        around("(float)", "", 120),
        around("sin(", ")", 120),
        around("g(", ")", 120),
        around("h(", ", t.y)", 120),
        around("float2(1, ", ").x", 60),
        around("tex2D(tex, ", ").xy", 60).replace("x = tex", "t.xy = tex"),
        around("v[", "]", 120),
        around("v[++x + ", "]", 60),
        around("x > 1 ? ", " : 2", 120),
        around("x > 1 ? (x += ", ") : 2", 60),
        shader(&format!("x = s{}.a;", ".f()".repeat(120))),
        shader(&format!("x = t{}.x;", ".xyzw".repeat(120))),
        blocks("{", "}", 120),
        blocks("if (x > 1) ", "", 120),
        blocks("for (; x < 1; x++) ", "", 120),
        blocks("switch (int(x)) { case 0: ", " break; }", 120),
    ]);
}

#[test]
fn statements_nest_as_deep_as_wgsl_allows() {
    let blocks = |before: &str, after: &str, n: usize| {
        shader(&format!("{}x = 1;{}", before.repeat(n), after.repeat(n)))
    };
    for (before, after, most) in [
        ("{", "}", 120),
        ("if (x > 1) ", "", 62),
        ("while (x > 1) ", "", 61),
        ("switch (int(x)) { case 0: ", " break; }", 41),
    ] {
        let texts = translate_on_thread(vec![blocks(before, after, most)]);
        for text in &texts {
            naga::front::wgsl::parse_str(text).expect("WGSL");
        }
        if most < 120 {
            let texts = translate_on_thread(vec![blocks(before, after, most + 1)]);
            assert_eq!(texts, ["", ""], "{before}");
        }
    }
    // An expression has fewer levels inside deep statements.
    let deep = |n: usize| format!("{}x = {}x;", "if (x > 1) ".repeat(n), "- ".repeat(60));
    for text in translate_on_thread(vec![shader(&deep(0)), shader(&deep(60))]) {
        let depth = text.lines().map(|line| {
            let open = line.bytes().filter(|b| *b == b'(').count();
            line.bytes().take_while(|b| *b == b' ').count() / 4 + 2 * open
        });
        assert!(depth.max().unwrap() <= 126, "{text}");
    }
}

#[test]
fn long_flat_code_translates() {
    let long = " + t.y".repeat(20_000);
    let tests = "if (t.y > x) x += 1; else ".repeat(5000);
    translate_on_thread(vec![
        shader(&format!("x = x{long};")),
        shader(&format!("{tests} x = 7;")),
        shader(&format!("x = {}x;", "t.y > x ? 1 : ".repeat(5000))),
        shader(&format!("x = {}x;", "t.y > x++ ? 1 : ".repeat(5000))),
        shader(&format!("x = {}x;", "s.a += s.a = ".repeat(2000))),
        (0..20_000)
            .map(|i| format!("struct S{i} {{ float a; }}; float f(S{i} s) {{ return s.a; }}\n"))
            .collect::<String>()
            + "float4 main() : SV_Target { S7 s; s.a = 1; return f(s); }",
        format!(
            "struct S {{ {} }}; float4 main() : SV_Target {{ S s = (S)0; return s.a1; }}",
            (0..50_000)
                .map(|i| format!("float a{i}; "))
                .collect::<String>()
        ),
    ]);
    let arms = |then: &str, n: usize| -> String {
        let arm = |i| format!("if (t.y > {i}) {then} else ");
        (0..n).map(arm).collect::<String>() + "x = 7;"
    };
    let texts = translate_on_thread(vec![
        shader(&format!("x = x{};", " + t.y * 2 - x".repeat(200))),
        shader(&format!("x = x{};", " && t.y > 2 || x++ > 1".repeat(200))),
        shader(&format!("x = (x{});", ", x += 1".repeat(200))),
        shader(&format!("x = {}x;", "t.y > x ? 1 : ".repeat(200))),
        shader(&format!("x = {}x;", "t.y > x++ ? 1 : ".repeat(200))),
        shader(&format!("x = {}x;", "s.a += s.a = ".repeat(200))),
        shader(&arms("x += 1;", 100)),
        shader(&arms("return x;", 100)),
        shader(&arms("{ if (x++ > 3) return 1; }", 100)),
    ]);
    for text in texts {
        naga::front::wgsl::parse_str(&text).expect("WGSL");
    }
}

#[test]
fn long_rows_inside_each_other_translate() {
    let rows = |start: &str, link: &str, levels: usize| {
        let row = format!("{})", link.repeat(63));
        format!("x = {}{start}{};", "(".repeat(levels), row.repeat(levels))
    };
    translate_on_thread(vec![
        shader(&rows("x", " + t.y", 13)),
        shader(&rows("x", " && t.y > 2", 13)),
        shader(&rows("t.xyz", " < t.yzw", 13)),
        shader(&format!(
            "x = {}x{};",
            format!("({}", "t.y > 2 ? 1 : ".repeat(63)).repeat(13),
            ")".repeat(13)
        )),
    ]);
}

#[test]
fn a_long_row_of_tests_is_split() {
    let arms = |then: &str| -> String {
        (0..40)
            .map(|i| format!("if (t.y > {i}) {then} else "))
            .collect()
    };
    let out = wgsl(&shader(&(arms("x = 1;") + "x = 7;")));
    let squeezed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(squeezed.contains("else { v_1 = true; }"), "{out}");
    assert!(
        squeezed.contains("if v_1 { v_1 = false; if t.y > 32.0f"),
        "{out}"
    );
    let out = wgsl(&shader(&(arms("return 1;") + "x = 7;")));
    assert!(!out.contains("bool"), "{out}");
}
