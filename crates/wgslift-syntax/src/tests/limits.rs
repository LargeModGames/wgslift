//! Tests of deep nesting, long flat code, many errors and long lines.

use super::*;
use crate::parser::MAX_DEPTH;

fn function(statements: &str) -> String {
    format!("void f() {{ {statements} }}")
}

/// Inputs with `n` levels of each kind.
fn nested(n: usize) -> Vec<String> {
    let around = |before: &str, after: &str| {
        let (before, after) = (before.repeat(n), after.repeat(n));
        function(&format!("x = {before}1{after};"))
    };
    vec![
        around("(", ")"),
        around("a[", "]"),
        around("f(", ")"),
        around("x + (", ")"),
        around("float4(", ")"),
        around("f<int>(", ")"),
        around("a ? ", " : 2"),
        around("- ", ""),
        around("(float)", ""),
        around("sizeof ", ""),
        function(&format!("x = a{};", ".x".repeat(n))),
        function(&format!("x = a{};", "[0]".repeat(n))),
        function(&format!("{}{}", "{".repeat(n), "}".repeat(n))),
        function(&format!("{}x = 1;", "if (a) ".repeat(n))),
        function(&format!("{}x = 1;", "for (;;) ".repeat(n))),
        function(&format!(
            "{}{}",
            "do ".repeat(n) + "x = 1;",
            " while (a);".repeat(n)
        )),
        function(&format!(
            "{}{}",
            "switch (a) { case 1: ".repeat(n) + ";",
            "}".repeat(n)
        )),
        function(&format!("float a = {}1{};", "{".repeat(n), "}".repeat(n))),
        format!("{}float x;{}", "namespace a { ".repeat(n), "}".repeat(n)),
        format!("{}float x;{}", "struct a { ".repeat(n), "};".repeat(n)),
        format!("{}float x;{}", "cbuffer a { ".repeat(n), "};".repeat(n)),
        format!("{}float{} v;", "vector<".repeat(n), "> ".repeat(n)),
    ]
}

/// Runs `f` with the stack of a small thread.
fn on_small_stack(kib: usize, f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(kib * 1024)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn deep_nesting_is_one_error() {
    on_small_stack(2048, || {
        for n in [MAX_DEPTH + 1, 20_000] {
            for text in nested(n) {
                let e = errors(&text);
                assert_eq!(e.len(), 1, "{text:.60} {e:?}");
                let message = format!("nested more than {MAX_DEPTH} levels");
                assert!(e[0].contains(&message), "{text:.60} {e:?}");
            }
        }
    });
}

#[test]
fn the_deepest_accepted_nesting_fits_a_small_stack() {
    on_small_stack(1536, || {
        for text in nested(MAX_DEPTH - 6) {
            let parsed = parse("t.hlsl", &text, Options::default());
            assert!(!parsed.has_errors(), "{text:.60} {:?}", parsed.diagnostics);
            let copy = parsed.unit.clone();
            assert!(copy == parsed.unit);
        }
    });
}

#[test]
fn a_namespace_with_many_parts_is_one_error() {
    let parsed = |n: usize| {
        let options = Options {
            fxc: true,
            ..Options::default()
        };
        let text = format!("namespace {}N {{ float a; }}", "N::".repeat(n));
        parse("t.hlsl", &text, options)
    };
    let two = parsed(1);
    assert!(!two.has_errors(), "{:?}", two.diagnostics);
    assert!(matches!(&two.unit.items[0], Item::Namespace(n) if n.name.name == "N::N"));
    let many = parsed(20_000);
    assert_eq!(many.diagnostics.len(), 1);
    assert!(many.diagnostics[0].message.contains("nested more than"));
}

#[test]
fn functions_in_functions_do_not_overflow() {
    on_small_stack(2048, || {
        let e = errors(&"void f() { ".repeat(20_000));
        assert!(e[0].contains("nested more than"), "{e:?}");
    });
}

#[test]
fn rows_inside_brackets_add_up() {
    let row = "a + a * (".repeat(MAX_DEPTH / 2);
    let text = function(&format!("x = {row}a{};", ")".repeat(MAX_DEPTH / 2)));
    assert!(errors(&text)[0].contains("nested more than"));
}

#[test]
fn long_flat_code_has_no_limit() {
    let n = 20_000;
    on_small_stack(256, move || {
        for text in [
            format!("x = a{};", " + b * 2 - c".repeat(n)),
            format!("x = a{};", " && b > 2 || c".repeat(n)),
            format!(
                "if (a) x = 1;{} else x = 3;",
                " else if (b) x = 2;".repeat(n)
            ),
            format!("x = {}a;", "a ? b * 2 : ".repeat(n)),
            format!("x = (1{});", ", 1".repeat(n)),
            format!("f(1{});", ", 1".repeat(n)),
            format!("float a[] = {{ 1{} }};", ", 1".repeat(n)),
            format!("float a{};", ", a".repeat(n)),
            "x = 1; ".repeat(n),
            format!("switch (a) {{ {} }}", "case 1: x = 1; break; ".repeat(n)),
        ] {
            let unit = ok(&function(&text));
            assert!(unit.clone() == unit);
        }
        ok(&"float a; ".repeat(n));
        ok(&format!("struct S {{ {} }};", "float a; ".repeat(n)));
    });
}

#[test]
fn a_long_row_is_a_list() {
    let row = |n: usize| expr(&format!("a{}", " - b * c".repeat(n)));
    assert!(row(16).starts_with("(Sub (Sub"));
    assert_eq!(row(17), format!("[a {}]", ["Sub (Mul b c)"; 17].join(" ")));
    let values = |n: usize| expr(&format!("{}c", "a ? b : ".repeat(n)));
    assert!(values(16).starts_with("(? a b (? a b"));
    assert_eq!(values(17), format!("[? {}c]", "a b ".repeat(17)));
    let stores = |n: usize| expr(&format!("{}c", "a = b += ".repeat(n)));
    assert!(stores(8).starts_with("(= None a (= Some(Add) b (= None a"));
    assert_eq!(
        stores(9),
        format!("[= {}c]", "None a Some(Add) b ".repeat(9))
    );
    ok(&function(&format!("{}1;", "a = ".repeat(4096))));
    let e = errors(&function(&format!("{}1;", "a = ".repeat(4097))));
    assert!(e.len() == 1 && e[0].contains("more than 4096 assignments"));
    let tests = |n: usize| {
        let text = format!("if (a) x = 1;{}", " else if (b) x = 2;".repeat(n - 1));
        body(&function(&text)).remove(0)
    };
    let StmtKind::IfChain { arms, otherwise } = tests(17).kind else {
        panic!()
    };
    assert!(arms.len() == 17 && otherwise.is_none());
    let mut depth = 1;
    let mut statement = tests(16);
    while let StmtKind::If {
        otherwise: Some(o), ..
    } = statement.kind
    {
        statement = *o;
        depth += 1;
    }
    assert_eq!(depth, 16);
}

#[test]
fn else_if_forms_keep_their_structure() {
    let stmts = body(&function(
        "if (a) x = 1; else if (b) { x = 2; } else if (float c = 3) x = 4; else [branch] if (d) x = 5;",
    ));
    let StmtKind::If {
        otherwise: Some(second),
        ..
    } = &stmts[0].kind
    else {
        panic!()
    };
    let StmtKind::If {
        otherwise: Some(third),
        ..
    } = &second.kind
    else {
        panic!()
    };
    let StmtKind::Block(third) = &third.kind else {
        panic!()
    };
    let StmtKind::If {
        otherwise: Some(last),
        ..
    } = &third.stmts[1].kind
    else {
        panic!()
    };
    assert_eq!(last.attributes[0].name.name, "branch");
}

#[test]
fn errors_stop_after_a_hundred() {
    for text in ["}".repeat(5000), "@ ".repeat(5000), "#foo\n".repeat(5000)] {
        let e = errors(&text);
        assert!((100..=202).contains(&e.len()), "{}", e.len());
    }
    let e = errors(&"}".repeat(5000));
    assert!(e[100].ends_with("there are too many errors"), "{e:?}");
}

#[test]
fn a_long_line_is_cut_around_the_error() {
    for text in [
        format!("{} ] {}", "float a; ".repeat(500), "x ".repeat(500)),
        format!("/*{}*/ ] // {}", "\u{e9}".repeat(301), "\u{e9}".repeat(301)),
    ] {
        let parsed = parse("t.hlsl", &text, Options::default());
        let shown = parsed.diagnostics[0].render(&parsed.files).to_string();
        assert!(shown.len() < 700, "{shown}");
        let lines: Vec<&str> = shown.lines().collect();
        let caret = lines[2].chars().position(|c| c == '^');
        assert_eq!(lines[1].chars().position(|c| c == ']'), caret, "{shown}");
    }
}

#[test]
fn a_message_cuts_a_long_name() {
    let e = errors(&format!("float a {};", "\u{e9}b".repeat(5000)));
    assert!(e[0].len() < 700, "{}", e[0]);
    let e = errors(&format!("float a {};", "b".repeat(5000)));
    assert!(e[0].contains("expected `;`, found `bb"), "{}", e[0]);
    assert!(e[0].ends_with("bb`") && e[0].len() < 700, "{}", e[0]);
}
