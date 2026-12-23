//! Tests of statements, casts, attributes and matrix layouts.

use super::decl::show;
use super::*;

/// A statement in a short form.
fn stmt(s: &Stmt) -> String {
    let opt = |e: &Option<Expr>| e.as_ref().map(sexpr).unwrap_or_default();
    match &s.kind {
        StmtKind::Empty => String::new(),
        StmtKind::Var(v) => show(&[Item::Variable(v.clone())]),
        StmtKind::Expr(e) => sexpr(e),
        StmtKind::Block(b) => {
            let stmts: Vec<String> = b.stmts.iter().map(stmt).collect();
            format!("{{{}}}", stmts.join("; "))
        }
        StmtKind::If {
            cond,
            then,
            otherwise,
        } => {
            let otherwise = otherwise.as_ref().map(|o| format!(" else {}", stmt(o)));
            let otherwise = otherwise.unwrap_or_default();
            format!("if {} {}{otherwise}", sexpr(cond), stmt(then))
        }
        StmtKind::For {
            init,
            cond,
            step,
            body,
        } => {
            let init = init.as_ref().map(|i| stmt(i)).unwrap_or_default();
            format!("for ({init}; {}; {}) {}", opt(cond), opt(step), stmt(body))
        }
        StmtKind::While { cond, body } => format!("while {} {}", sexpr(cond), stmt(body)),
        StmtKind::Switch { value, cases } => format!("switch {} {}", sexpr(value), cases.len()),
        StmtKind::Break => "break".to_string(),
        StmtKind::Return(e) => format!("return {}", opt(e)),
        other => format!("{other:?}"),
    }
}

fn first(text: &str) -> String {
    let stmts = body(&format!("void f(float a, int b) {{ {text} }}"));
    assert_eq!(stmts.len(), 1, "{text}");
    stmt(&stmts[0])
}

#[test]
fn a_declaration_as_a_condition() {
    for (text, tree) in [
        (
            "if (float x = a) return x; else return x + 1;",
            "{float x=a; if x return x else return (Add x 1)}",
        ),
        (
            "while (bool x = b--) a++;",
            "for (; ; ) {bool x=(PostDec b); if (Not x) break; (PostInc a)}",
        ),
        (
            "for (int i = 0; int j = 3 - i; i++) a += j;",
            "for (int i=0; ; (PostInc i)) {int j=(Sub 3 i); if (Not j) break; (= Some(Add) a j)}",
        ),
        (
            "switch (int x = b) { case 1: return; }",
            "{int x=b; switch x 1}",
        ),
    ] {
        assert_eq!(first(text), tree, "{text}");
    }
    assert_eq!(errors("void f() { if (float x) return; }").len(), 1);
}

#[test]
fn a_case_without_a_statement() {
    let e = errors("void f(int a) { switch (a) { case 1: return; case 2: } }");
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(e[0].contains("the last `case` needs a statement"), "{e:?}");
    ok("void f(int a) { switch (a) { case 1: return; case 2: ; } switch (a) { } }");
}

#[test]
fn casts_to_arrays_and_with_modifiers() {
    let text = "typedef float2 V; struct S { float a; }; void f(float a, S s) { \
        x = (const float)a; x = (precise row_major float2x2)a; x = (float const)a; \
        x = (float2[2][3])0; x = (V[2])a; x = (struct S)s; x = (a)[1]; }";
    let unit = ok(text);
    let Some(Item::Function(f)) = unit.items.last() else {
        panic!()
    };
    let casts: Vec<String> = f.body.as_ref().unwrap().stmts[..]
        .iter()
        .map(|s| match &s.kind {
            StmtKind::Expr(Expr {
                kind: ExprKind::Assign(_, _, value),
                ..
            }) => match &value.kind {
                ExprKind::Cast(ty, dims, _) => {
                    let dims: String = dims.iter().map(|d| format!("[{}]", sexpr(d))).collect();
                    format!("{}{dims}", ty.name.name)
                }
                _ => sexpr(value),
            },
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        casts,
        [
            "float",
            "float2x2",
            "float",
            "float2[2][3]",
            "V[2]",
            "S",
            "([] a 1)"
        ]
    );
}

#[test]
fn sizes_of_types_and_values() {
    assert_eq!(
        expr("x = sizeof(float3) * 2"),
        "(= None x (Mul (size float3) 2))"
    );
    assert_eq!(
        expr("x = sizeof(float[3]) - 1"),
        "(= None x (Sub (size float) 1))"
    );
    assert_eq!(
        expr("x = sizeof(x.y) + sizeof x"),
        "(= None x (Add (size (. x y)) (size x)))"
    );
}

#[test]
fn attributes_in_the_places_of_dxc() {
    let names = |text: &str| {
        let unit = ok(text);
        let attributes = match unit.items.last() {
            Some(Item::Variable(v)) => &v.attributes,
            Some(Item::Function(f)) => &f.attributes,
            other => panic!("{other:?}"),
        };
        let names: Vec<&str> = attributes.iter().map(|a| a.name.name.as_str()).collect();
        names.join(" ")
    };
    for (text, attributes) in [
        ("float a [[vk::binding(1)]] : register(b0);", "vk::binding"),
        ("[[a, b,]] [[]] float x;", "a b"),
        ("[[a]] struct { float a; } s;", "a"),
        ("[a] float4 f() [[b]] : SV_Target { return 1; }", "a b"),
    ] {
        assert_eq!(names(text), attributes, "{text}");
    }
    ok("[[a]] typedef float F; struct [raypayload] S { [[b]] float a; };");
    ok("void f([[a]] float x) { [] for (;;) { } }");
    for text in [
        "[a, b] float x;",
        "const [[a]] float x;",
        "[[a]] struct S { float a; };",
        "[[a]] namespace N { }",
        "float a [[b]], c;",
    ] {
        assert_eq!(errors(text).len(), 1, "{text}");
    }
}

#[test]
fn the_matrix_layout_of_a_pragma() {
    let items = |text: &str| show(&ok(text).items);
    for (text, tree) in [
        (
            "#pragma pack_matrix(row_major)\nfloat4x4 a; float4 b; column_major float2x2 c; matrix d[2];",
            "rowmajor float4x4 a; float4 b; columnmajor float2x2 c; rowmajor matrix d[2]",
        ),
        (
            "struct S { float2x2 a;\n#pragma pack_matrix(row_major)\nfloat2x2 b; };\nS s; cbuffer C { matrix<float, 2, 3> m; };",
            "struct S {float2x2 a; rowmajor float2x2 b}; S s; cbuffer C {rowmajor matrix<float,2,3> m}",
        ),
        // A typedef takes the layout where it is, or else the one where it is used.
        (
            "typedef float2x2 A;\n#pragma pack_matrix(row_major)\ntypedef float2x2 B; typedef A C[2];\n\
             #pragma pack_matrix(column_major)\nA a; B b; C c;",
            "typedef float2x2 A; typedef rowmajor float2x2 B; typedef rowmajor A C[2]; \
             columnmajor A a; B b; C c",
        ),
        (
            "#pragma pack_matrix(column_major)\nfloat2x2 a,\n#pragma pack_matrix(row_major)\nb; float2x2\n\
             #pragma pack_matrix(column_major)\nc;",
            "columnmajor float2x2 a,b; columnmajor float2x2 c",
        ),
    ] {
        assert_eq!(items(text), tree, "{text}");
    }
}
