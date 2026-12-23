//! Tests of declarations: types, templates, functions and buffers.

use super::*;

fn words(modifiers: &[Modifier]) -> String {
    modifiers
        .iter()
        .map(|m| format!("{m:?} ").to_lowercase())
        .collect()
}

fn arg(a: &TypeArg) -> String {
    match a {
        TypeArg::Type(t) => ty(t),
        TypeArg::Expr(e) => sexpr(e),
        TypeArg::Modified(m, t) => format!("{}{}", words(m), ty(t)),
        TypeArg::Array(t, sizes) => {
            let sizes: Vec<String> = sizes.iter().map(|e| format!("[{}]", sexpr(e))).collect();
            ty(t) + &sizes.concat()
        }
    }
}

fn ty(t: &TypeRef) -> String {
    match &t.args[..] {
        [] => t.name.name.clone(),
        args => {
            let args: Vec<String> = args.iter().map(arg).collect();
            format!("{}<{}>", t.name.name, args.join(","))
        }
    }
}

fn dims(dims: &[Option<Expr>]) -> String {
    dims.iter()
        .map(|d| format!("[{}]", d.as_ref().map(sexpr).unwrap_or_default()))
        .collect()
}

pub(super) fn value(init: &Initializer) -> String {
    let join = |list: Vec<String>| format!("{{{}}}", list.join(" "));
    match init {
        Initializer::Expr(e) => sexpr(e),
        Initializer::List(list, _) => join(list.iter().map(value).collect()),
        Initializer::SamplerState(states, _) => join(
            states
                .iter()
                .map(|s| {
                    let index = s.index.as_ref().map(|i| format!("[{}]", sexpr(i)));
                    let name = &s.name.name;
                    format!("{name}{}={}", index.unwrap_or_default(), sexpr(&s.value))
                })
                .collect(),
        ),
    }
}

fn variable(v: &VarDecl) -> String {
    let names: Vec<String> = v
        .declarators
        .iter()
        .map(|d| {
            let init = d.init.as_ref().map(|i| format!("={}", value(i)));
            let name = &d.name.name;
            format!("{name}{}{}", dims(&d.array), init.unwrap_or_default())
        })
        .collect();
    format!("{}{} {}", words(&v.modifiers), ty(&v.ty), names.join(","))
}

fn template(params: &[TemplateParam]) -> String {
    if params.is_empty() {
        return String::new();
    }
    let params: Vec<String> = params
        .iter()
        .map(|p| {
            let kind = p.ty.as_ref().map_or("typename".to_string(), ty);
            let name = p.name.as_ref().map(|n| format!(" {}", n.name));
            let default = p.default.as_ref().map(|d| format!("={}", arg(d)));
            format!(
                "{kind}{}{}",
                name.unwrap_or_default(),
                default.unwrap_or_default()
            )
        })
        .collect();
    format!("<{}>", params.join(","))
}

/// The arguments of a specialization, after its name.
fn special(args: &Option<Vec<TypeArg>>) -> String {
    let args = args.as_ref().map(|args| args.iter().map(arg).collect());
    args.map_or(String::new(), |a: Vec<String>| {
        format!("!<{}>", a.join(","))
    })
}

fn function(f: &Function) -> String {
    let params: Vec<String> = f
        .params
        .iter()
        .map(|p| {
            let name = p.name.as_ref().map(|n| format!(" {}", n.name));
            let name = name.unwrap_or_default();
            format!(
                "{}{}{name}{}",
                words(&p.modifiers),
                ty(&p.ty),
                dims(&p.array)
            )
        })
        .collect();
    format!(
        "{}{}{} {}{}({}){}",
        template(&f.template),
        words(&f.modifiers),
        ty(&f.return_type),
        f.name.name,
        special(&f.specialization),
        params.join(", "),
        if f.body.is_some() { "{}" } else { "" }
    )
}

/// The items in a short form, with a `; ` between them.
pub(super) fn show(items: &[Item]) -> String {
    let shown: Vec<String> = items
        .iter()
        .map(|item| match item {
            Item::Variable(v) => variable(v),
            Item::Function(f) => function(f),
            Item::Struct(s) => {
                let bases: Vec<String> = s.bases.iter().map(ty).collect();
                let members: Vec<String> = [show(&s.nested)]
                    .into_iter()
                    .chain(s.fields.iter().map(variable))
                    .chain(s.methods.iter().map(function))
                    .filter(|m| !m.is_empty())
                    .collect();
                format!(
                    "{}struct {}{}{}{} {{{}}}",
                    template(&s.template),
                    s.name.name,
                    special(&s.specialization),
                    if bases.is_empty() { "" } else { ":" },
                    bases.join(","),
                    members.join("; ")
                )
            }
            Item::Typedef(t) => {
                let names: Vec<String> = t
                    .names
                    .iter()
                    .map(|(n, d)| format!("{}{}", n.name, dims(d)))
                    .collect();
                format!(
                    "{}typedef {}{} {}",
                    template(&t.template),
                    words(&t.modifiers),
                    ty(&t.ty),
                    names.join(",")
                )
            }
            Item::Buffer(b) => {
                let members: Vec<String> = b.members.iter().map(variable).collect();
                let nested = match b.nested.as_slice() {
                    [] => String::new(),
                    nested => format!(" [{}]", show(nested)),
                };
                format!("cbuffer {} {{{}{nested}}}", b.name.name, members.join("; "))
            }
            Item::Enum(e) => {
                let names: Vec<&str> = e.enumerators.iter().map(|e| e.name.name.as_str()).collect();
                let name = e.name.as_ref().map_or("", |n| &n.name);
                format!("enum {name} {{{}}}", names.join(","))
            }
            Item::Namespace(n) => {
                let name = &n.name.name;
                format!("namespace {name} {{{}}}", show(&n.items))
            }
            Item::Interface(i) => {
                let methods: Vec<String> = i.methods.iter().map(function).collect();
                format!("interface {} {{{}}}", i.name.name, methods.join("; "))
            }
            Item::Using(u) if u.namespace => format!("using namespace {}", u.name.name),
            Item::Using(u) => format!("using {}", u.name.name),
            Item::StaticAssert(a) => format!("assert {}", sexpr(&a.cond)),
            Item::Technique(_) => "technique".to_string(),
        })
        .collect();
    shown.join("; ")
}

fn items(text: &str) -> String {
    show(&ok(text).items)
}

/// The first error for `text`, without its place.
fn error(text: &str) -> String {
    let e = errors(text);
    let first = e.first().unwrap_or_else(|| panic!("no error: {text}"));
    first.split("error: ").last().unwrap_or(first).to_string()
}

#[test]
fn a_struct_definition_is_a_type() {
    for (text, tree) in [
        (
            "groupshared struct { float a; } g[4];",
            "struct <unnamed struct 1> {float a}; groupshared <unnamed struct 1> g[4]",
        ),
        (
            "static const struct T { float a; } x = { 1 };",
            "struct T {float a}; static const T x={1}",
        ),
        (
            "typedef struct { float a; } S; S s;",
            "struct S {float a}; S s",
        ),
        (
            "typedef struct { float a; } S, A[2];",
            "struct S {float a}; typedef S A[2]",
        ),
        (
            "typedef struct T { float a; } S;",
            "struct T {float a}; typedef T S",
        ),
        (
            "struct S { struct { float a; } i; };",
            "struct S {struct <unnamed struct 2> {float a}; <unnamed struct 2> i}",
        ),
        (
            "struct { float a; } f() { }",
            "struct <unnamed struct 1> {float a}; <unnamed struct 1> f(){}",
        ),
        (
            "struct S { float a; }; struct S s, f(struct S x);",
            "struct S {float a}; S f(S x); S s",
        ),
        (
            "struct S; S f(); struct S { float a; };",
            "S f(); struct S {float a}",
        ),
        ("enum E { A } e = A; enum E f;", "enum E {A}; E e=A; E f"),
        ("enum : uint { A } e;", "enum  {A}; uint e"),
        ("enum struct E { A };", "enum E {A}"),
        ("float const a = 1, b; float;", "const float a=1,b; float "),
        ("::S f(::N::T x);", "::S f(::N::T x)"),
        (
            "unsigned int2 a; unsigned int b; unsigned int3x3 c;",
            "uint2 a; uint b; uint3x3 c",
        ),
        ("using V = float2; V v;", "typedef float2 V; V v"),
    ] {
        // The outer struct takes the first number.
        let tree = if text.starts_with("struct S { struct") {
            tree.replace("struct 2>", "struct 1>")
        } else {
            tree.to_string()
        };
        assert_eq!(items(text), tree, "{text}");
    }
    assert_eq!(
        error("struct { float a; };"),
        "a struct without a name needs a variable"
    );
    assert_eq!(
        error("struct S { float a; } f() { }"),
        "a type cannot be defined as the result of a function"
    );
    assert_eq!(
        error("struct S { float a; } const s;"),
        "expected a name, found `const`"
    );
    for (text, found) in [
        ("unsigned b = 1;", "`int` after `unsigned`, found `b`"),
        ("unsigned dword b;", "`int` after `unsigned`, found `dword`"),
        ("signed int b;", "a type, found `signed`"),
    ] {
        assert_eq!(error(text), format!("expected {found}"));
        let local = format!("void f() {{ {text} }}");
        assert_eq!(error(&local), format!("expected {found}"));
    }
}

#[test]
fn a_local_type_definition_with_variables() {
    let stmts = body(
        "void f() { const struct { float x; } a = { 1 }; enum E { P } e = P; \
         if (e) struct T { int y; } t; float g(float x); for (struct { int i; } s = { 0 }; s.i < 2; s.i++) ; }",
    );
    let StmtKind::Struct {
        vars: Some(vars), ..
    } = &stmts[0].kind
    else {
        panic!("{stmts:#?}")
    };
    assert_eq!(variable(vars), "const <unnamed struct 1> a={1}");
    assert!(matches!(&stmts[1].kind, StmtKind::Enum(_)));
    assert!(matches!(&stmts[2].kind, StmtKind::Var(v) if variable(v) == "E e=P"));
    assert!(matches!(&stmts[3].kind, StmtKind::If { then, .. }
        if matches!(then.kind, StmtKind::Struct { .. })));
    assert!(matches!(&stmts[4].kind, StmtKind::For { init: Some(i), .. }
        if matches!(i.kind, StmtKind::Struct { .. })));
    assert_eq!(stmts.len(), 5);
}

#[test]
fn classes_interfaces_and_operators() {
    for (text, tree) in [
        (
            "interface I { float f(float x); }; interface E { };",
            "interface I {float f(float x)}; interface E {}",
        ),
        (
            "class C : B, I { float a; static float b; float f(float x) { return this.a; }; float g(); };",
            "struct C:B,I {float a; static float b; float f(float x){}; float g()}",
        ),
        (
            "struct S { S operator+(S o) { } float operator[](int i); bool operator()(); operator float(); };",
            "struct S {S operator+(S o){}; float operator[](int i); bool operator()(); float operator float()}",
        ),
        (
            "float A::B::f() { } A A::operator==(A o) { } const float S::k = 2;",
            "float A::B::f(){}; A A::operator==(A o){}; const float S::k=2",
        ),
        (
            "float f(float), g(float x), y;",
            "float f(float); float g(float x); float y",
        ),
        (
            "float static f(float const a) { }",
            "static float f(const float a){}",
        ),
        ("float4 f() : SV_Target <int a = 1;> { }", "float4 f(){}"),
    ] {
        assert_eq!(items(text), tree, "{text}");
    }
    let method = "struct S { float a; S operator+(S o) { return o; } struct B { float f(); }; };";
    ok(&format!(
        "{method} float g(S s) {{ return s.operator+(s).a; }}"
    ));
    for (text, message) in [
        (
            "S operator+(S a, S b) { }",
            "only a struct can overload an operator",
        ),
        (
            "struct S { S operator+=(S b) { } };",
            "expected an operator that a struct can overload, found `+=`",
        ),
        ("struct S { const float a; };", "a field cannot be `const`"),
        ("struct S { float a = 1; };", "a field cannot have a value"),
        (
            "float f() const { return 1; }",
            "expected `{`, found `const`",
        ),
        (
            "struct S { float f() const { return 1; } };",
            "expected `{`, found `const`",
        ),
        ("namespace { float a; }", "expected a name, found `{`"),
        (
            "namespace A::B { float a; }",
            "each namespace needs its own `namespace Name { }`",
        ),
        (
            "interface I { float a; };",
            "an interface can have only methods without a body",
        ),
        (
            "struct S : public B { };",
            "expected a type, found `public`",
        ),
        (
            "void f(void x) { }",
            "a parameter cannot have the type `void`",
        ),
        ("float a[1, 2];", "expected `]`, found `,`"),
    ] {
        assert_eq!(error(text), message, "{text}");
    }
}

#[test]
fn a_buffer_keeps_its_types_statics_and_functions_apart() {
    assert_eq!(
        items(
            "cbuffer C { struct S { float a; } s; static const int N = 2; float b[N];; \
             float f() { return b[0]; } cbuffer D { float d; } typedef float2 V; V v; };"
        ),
        "cbuffer C {S s; float b[N]; V v [struct S {float a}; static const int N=2; \
         float f(){}; cbuffer D {float d}; typedef float2 V]}"
    );
    assert_eq!(
        items("cbuffer C <int a = 1;> { float x; }"),
        "cbuffer C {float x}"
    );
}

#[test]
fn templates_and_their_arguments() {
    for (text, tree) in [
        (
            "template<typename T, class U = float, uint N = 4, int> T f(T a, U b[N]) { }",
            "<typename T,typename U=float,uint N=4,int>T f(T a, U b[N]){}",
        ),
        (
            "template<typename T> struct S { T a; template<int N> T get() { } }; S<float2> s; S<S<int> > t;",
            "<typename T>struct S {T a; <int N>T get(){}}; S<float2> s; S<S<int>> t",
        ),
        (
            "template<typename T> struct S; template<typename T> struct S { T a; }; S<S<int>> t;",
            "<typename T>struct S {T a}; S<S<int>> t",
        ),
        (
            "template<int N> struct S { float a[N]; }; S<(8>>1)> a; S<8>>1> b; S<(3>2)?4:5> c;",
            "<int N>struct S {float a[N]}; S<(Shr 8 1)> a; S<(Shr 8 1)> b; S<(? (Gt 3 2) 4 5)> c",
        ),
        (
            "Texture2D<const float4> a; RWTexture2D<unorm float4> b; StructuredBuffer<struct S> c;",
            "Texture2D<float4> a; RWTexture2D<unorm float4> b; StructuredBuffer<S> c",
        ),
        ("Unknown<float> a;", "Unknown<float> a"),
        (
            "template<> float f<float>(float a) { } template<> float f(int a);",
            "float f!<float>(float a){}; float f!<>(int a)",
        ),
        (
            "template<typename T> struct S { T a; }; template<typename T> struct S<T[2]> { T a; }; template<> struct S<int>;",
            "<typename T>struct S {T a}; <typename T>struct S!<T[2]> {T a}",
        ),
        (
            "template<typename T, int N> struct S { T f(); }; template<typename T, int N> T S<T, N>::f() { } template<> int S<int, 1>::f() { }",
            "<typename T,int N>struct S {T f()}; <typename T,int N>T S::f(){}; int S::f!<int,1>(){}",
        ),
        (
            "template<uint N> using V = vector<float, N>; V<3> v; StructuredBuffer<float[4][2]> b;",
            "<uint N>typedef vector<float,N> V; V<3> v; StructuredBuffer<float[4][2]> b",
        ),
    ] {
        assert_eq!(items(text), tree, "{text}");
    }
    for (text, message) in [
        (
            "template<typename T> static const T x = 1;",
            "variable templates are not supported",
        ),
        (
            "template<typename T> struct S { T a; } s;",
            "expected `;`, found `s`",
        ),
        (
            "struct S { float a; }; S<float> s;",
            "expected a name, found `<`",
        ),
        (
            "template<typename T> T f<T, 1>(T a) { }",
            "a partial specialization must be a struct",
        ),
        (
            "template<> struct S { float a; };",
            "the specialization of a struct needs its arguments",
        ),
        (
            "template<typename T,> T f(T a);",
            "expected a type, found `>`",
        ),
    ] {
        assert_eq!(error(text), message, "{text}");
    }
}

#[test]
fn template_arguments_in_expressions() {
    let decls = "template<typename T, int N> T f(T a) { return a; } \
         template<typename T> struct S { T a; template<int N> T get(); }; ByteAddressBuffer b; ";
    let value = |e: &str| {
        let unit = ok(&format!(
            "{decls} float g(S<float> s, float x) {{ float a, c; return {e}; }}"
        ));
        let Some(Item::Function(g)) = unit.items.last() else {
            panic!()
        };
        match &g.body.as_ref().unwrap().stmts[1].kind {
            StmtKind::Return(Some(e)) => sexpr(e),
            other => panic!("{other:?}"),
        }
    };
    for (text, tree) in [
        ("f<int, 3>(x)", "(call (<2> f) x)"),
        ("f<int, (3 > 2)>(x) > 1", "(Gt (call (<2> f) x) 1)"),
        ("b.Load<float4>(4).x", "(. (call (<1> (. b Load)) 4) x)"),
        ("b.Load<S<int>>(4).a", "(. (call (<1> (. b Load)) 4) a)"),
        ("s.get<3>()", "(call (<1> (. s get)) )"),
        ("s.template get<3>()", "(call (<1> (. s get)) )"),
        ("((S<float>)0).a", "(. (cast S 0) a)"),
        ("s.a < c > (1)", "(Gt (Lt (. s a) c) 1)"),
        ("a < c > (1)", "(Gt (Lt a c) 1)"),
        ("a < c", "(Lt a c)"),
        ("s.B::f()", "(call (. s B::f) )"),
        ("vector<float, 2>(1, 2).x", "(. (new vector 1 2) x)"),
    ] {
        assert_eq!(value(text), tree, "{text}");
    }
    // The type parameter is a type only in its template.
    ok("template<typename T> T f(T a) { return (T)a; } void g() { float T; T = (T) + 1; }");
    assert_eq!(
        error("template<int N> int f(); float g() { return f<3>; }"),
        "expected `(`, found `;`"
    );
}

#[test]
fn reserved_words_are_not_names() {
    for word in [
        "static",
        "in",
        "out",
        "inout",
        "register",
        "uniform",
        "inline",
        "class",
        "template",
        "goto",
        "groupshared",
        "unsigned",
        "linear",
        "point",
        "void",
        "asm",
        "new",
        "auto",
    ] {
        for text in [
            format!("void f() {{ float {word} = 3; }}"),
            format!("float {word};"),
            format!("void f(float {word}) {{ }}"),
            format!("void f() {{ float x = {word}; }}"),
        ] {
            assert_eq!(errors(&text).len(), 1, "{text}");
        }
    }
    for word in [
        "precise",
        "sample",
        "globallycoherent",
        "payload",
        "vertices",
        "indices",
        "primitives",
        "pass",
        "Pass",
        "TECHNIQUE",
        "fxgroup",
        "compile",
        "stateblock",
        "texture",
        "Texture2D",
        "float4",
        "string",
        "CompileShader",
    ] {
        ok(&format!(
            "float {word}(float {word}) {{ float a = {word} * 2; {word} = a; return {word}; }}"
        ));
    }
}

#[test]
fn bit_fields() {
    let struct_of = |text: &str| match ok(text).items.remove(0) {
        Item::Struct(s) => s,
        other => panic!("{other:?}"),
    };
    let s = struct_of("struct S { uint a : 4, b : (3 + 1); uint : 8; uint c : TEXCOORD0; };");
    let fields: Vec<(&str, Option<String>)> = s
        .fields
        .iter()
        .flat_map(|f| &f.declarators)
        .map(|d| (d.name.name.as_str(), d.bits.as_ref().map(sexpr)))
        .collect();
    let some = |s: &str| Some(s.to_string());
    assert_eq!(
        fields,
        [
            ("a", some("4")),
            ("b", some("(Add 3 1)")),
            ("<unnamed field 1>", some("8")),
            ("c", None),
        ]
    );
    for text in [
        "uint a : 4;",
        "cbuffer C { uint a : 4; };",
        "struct S { void f() { uint a : 4; } };",
        "struct S { uint a : 4 : TEXCOORD0; };",
    ] {
        assert!(errors(text)[0].contains("expected"), "{text}");
    }
    let fxc = Options {
        fxc: true,
        ..Options::default()
    };
    let parsed = parse("t.hlsl", "struct S { uint a : 4; };", fxc);
    assert_eq!(parsed.diagnostics[0].message, "a bit field needs HLSL 2021");
}

#[test]
fn static_members_of_a_struct_template() {
    let source = "template<typename T> struct S { static float v; static float f(float a) { return a; } };\n\
         float x = S<float>::v + S<int>::f(1);";
    let Item::Variable(v) = &ok(source).items[1] else {
        panic!()
    };
    assert_eq!(
        value(v.declarators[0].init.as_ref().unwrap()),
        "(Add (. (<1> S) v) (call (. (<1> S) f) 1))"
    );
}

#[test]
fn using_and_static_assertions() {
    for (text, tree) in [
        (
            "namespace N { struct S { }; } using namespace ::N; using typename N::S; S s;",
            "namespace N {struct S {}}; using namespace ::N; using N::S; S s",
        ),
        (
            "_Static_assert(1 < 2, \"x\"); struct S { _Static_assert(1); float a; };",
            "assert (Lt 1 2); struct S {assert 1; float a}",
        ),
    ] {
        assert_eq!(items(text), tree, "{text}");
    }
    let kinds = |s: &Stmt| match &s.kind {
        StmtKind::Using(u) => u.name.name.clone(),
        StmtKind::StaticAssert(a) => sexpr(&a.cond),
        other => panic!("{other:?}"),
    };
    let stmts = body("void f() { using namespace N; using N::x; _Static_assert(1, \"x\"); }");
    assert_eq!(
        stmts.iter().map(kinds).collect::<Vec<_>>(),
        ["N", "N::x", "1"]
    );
    let message = "`_Static_assert` takes a condition and a message";
    assert_eq!(error("_Static_assert(1, \"x\", 2);"), message);
    assert_eq!(
        error("struct S { ~S() { } };"),
        "destructors are not supported"
    );
}

#[test]
fn payload_access() {
    let source = "struct [raypayload] P { float a : read(caller, anyhit) : write(); float read : TEXCOORD0; };";
    let Item::Struct(s) = &ok(source).items[0] else {
        panic!()
    };
    let access = |i: usize| -> Vec<String> {
        let list = s.fields[i].declarators[0].bindings.access.iter();
        list.map(|a| {
            let args: Vec<String> = a.args.iter().map(sexpr).collect();
            format!("{}({})", a.name.name, args.join(","))
        })
        .collect()
    };
    assert_eq!(access(0), ["read(caller,anyhit)", "write()"]);
    assert!(access(1).is_empty());
}
