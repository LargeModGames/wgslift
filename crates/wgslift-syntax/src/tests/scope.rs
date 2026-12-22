//! Tests of the scopes that tell a type from a value.

use super::*;

/// The value that the last statement of the last function in `items` returns.
fn returned(items: &[Item]) -> String {
    let last = items.iter().rev().find_map(|item| match item {
        Item::Function(f) => f.body.as_ref()?.stmts.last(),
        Item::Namespace(n) => match n.items.last() {
            Some(Item::Function(f)) => f.body.as_ref()?.stmts.last(),
            _ => None,
        },
        _ => None,
    });
    match last.map(|s| &s.kind) {
        Some(StmtKind::Return(Some(e))) => sexpr(e),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_name_is_looked_up_in_its_scopes() {
    for (text, tree) in [
        // The type is in another scope, so the name is a function or a value here.
        (
            "namespace N { struct S { float a; }; } float S(float a); float f() { return S(1); }",
            "(call S 1)",
        ),
        (
            "float g() { struct S { float a; }; } float S(float a); float f() { return S(1); }",
            "(call S 1)",
        ),
        (
            "struct T { struct S { float a; } s; }; float S(float a); float f() { return S(1); }",
            "(call S 1)",
        ),
        (
            "struct S { float a; }; namespace N { float S(float a); float f() { return S(1); } }",
            "(call S 1)",
        ),
        (
            "typedef float2 V; namespace N { float V; float f() { return (V) - 1; } }",
            "(Sub V 1)",
        ),
        (
            "typedef float2 V; struct S { float V; }; float S::f() { return (V) - 1; }",
            "(Sub V 1)",
        ),
        (
            "typedef float2 V; struct B { float V; }; struct S : B { }; float S::f() { return (V) - 1; }",
            "(Sub V 1)",
        ),
        // The value is in another scope, so the name is a type here.
        (
            "namespace N { static float S; enum E { V }; } struct S { }; S f() { return (S)0; }",
            "(cast S 0)",
        ),
        (
            "namespace N { static float S; enum E { V }; } typedef int V; int f() { return (V)-1; }",
            "(cast V (Neg 1))",
        ),
        (
            "static float S; float f() { struct S { float a; }; return (S)0; }",
            "(cast S 0)",
        ),
        (
            "Texture2D T; template<typename T> T f(uint a) { return (T)a; }",
            "(cast T a)",
        ),
        // The names of a namespace and a struct stay known after their end.
        (
            "namespace N { struct S { }; } namespace N { float f() { return (S)0; } }",
            "(cast S 0)",
        ),
        (
            "namespace N { struct S { typedef int V; }; } int f() { return (N::S::V)-1; }",
            "(cast N::S::V (Neg 1))",
        ),
        (
            "namespace N { struct S { typedef int V; }; typedef S T; } int f() { return (::N::T::V)-1; }",
            "(cast ::N::T::V (Neg 1))",
        ),
        (
            "namespace N { typedef int V; } using namespace N; int f() { return (V)-1; }",
            "(cast V (Neg 1))",
        ),
        (
            "namespace N { typedef int V; } using N::V; int f() { return (V)-1; }",
            "(cast V (Neg 1))",
        ),
        (
            "float4 f() { return ::float4(1, 2, 3, 4); }",
            "(new float4 1 2 3 4)",
        ),
        ("float4 f() { return (::float4)1; }", "(cast float4 1)"),
    ] {
        assert_eq!(returned(&ok(text).items), tree, "{text}");
    }
}

#[test]
fn a_method_sees_the_later_members() {
    let text = "typedef float2 V; float f(float a);\n\
        struct S {\n\
          float g() { return (V)-1; } float h(int f), V;\n\
          template<typename T> T k(T a) { return this.m<T>((T)a); }\n\
          template<typename T> T m(T a) { struct V { float g() { return x; } float x; } v; return (V)a; }\n\
        };";
    let unit = ok(text);
    let [.., Item::Struct(s)] = &unit.items[..] else {
        panic!()
    };
    let last = |i: usize| match &s.methods[i]
        .body
        .as_ref()
        .unwrap()
        .stmts
        .last()
        .unwrap()
        .kind
    {
        StmtKind::Return(Some(e)) => sexpr(e),
        other => panic!("{other:?}"),
    };
    assert_eq!(last(0), "(Sub V 1)");
    assert!(s.methods[1].body.is_none());
    assert_eq!(last(2), "(call (<1> (. this m)) (cast T a))");
    assert_eq!(last(3), "(cast V a)");
    assert_eq!(
        errors("struct S { float f() { x +; } float g() { z } } s").len(),
        3
    );
}

#[test]
fn a_variable_ends_with_its_statement() {
    for statement in [
        "if (float V = x) x = 1;",
        "if (x) float V = 1;",
        "while (float V = x) x = 0;",
        "for (int V = 0; V < 2; V++) x = 1;",
        "switch (1) { case 1: float V = 1; break; }",
        "{ float V = 1; }",
    ] {
        let text = format!("typedef int V; int f(float x) {{ {statement} return (V)-1; }}");
        assert_eq!(returned(&ok(&text).items), "(cast V (Neg 1))", "{text}");
    }
}

#[test]
fn a_comparison_of_a_member_is_not_a_template_call() {
    for (text, tree) in [
        ("b.Load<row_major float4x4>(0)", "(call (<1> (. b Load)) 0)"),
        ("b.Store<const float>(0, x)", "(call (<1> (. b Store)) 0 x)"),
        ("b.Load<struct S>(0)", "(call (<1> (. b Load)) 0)"),
        (
            "t.x < float(3) && t.y > (1)",
            "(And (Lt (. t x) (new float 3)) (Gt (. t y) 1))",
        ),
        (
            "f(t.x < int(n), t.y > (2))",
            "(call f (Lt (. t x) (new int n)) (Gt (. t y) 2))",
        ),
        (
            "t.x < float2(3, 4).x || t.y > (2)",
            "(Or (Lt (. t x) (. (new float2 3 4) x)) (Gt (. t y) 2))",
        ),
    ] {
        assert_eq!(expr(text), tree);
    }
    // A template with the name of the member changes nothing.
    let text = "template<typename T> T x(T a); bool f(float2 t) { return t.x < N && t.y > (1); }";
    assert_eq!(
        returned(&ok(text).items),
        "(And (Lt (. t x) N) (Gt (. t y) 1))"
    );
}

#[test]
fn names_of_many_scopes_stay_fast() {
    let n = 3000;
    let chain: String = (1..n)
        .map(|i| format!("struct S{i} : S{} {{ }};\n", i - 1))
        .collect();
    let used: String = (0..n)
        .map(|i| {
            format!(
                "namespace N{i} {{ using namespace N{}; }}\nusing namespace N{i};\n",
                (i + 1) % n
            )
        })
        .collect();
    let last = n - 1;
    ok(&format!(
        "struct S0 {{ }};\n{chain}{used}float S{last}::f() {{ {} }}",
        "x = (y) - z; ".repeat(n)
    ));
}
