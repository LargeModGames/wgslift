//! The functions of a source file that can be entry points.

use std::collections::{HashMap, HashSet};

use wgslift_syntax::ast::{
    Bindings, Expr, ExprKind, Function, Item, Literal, Modifier, StructDef, TranslationUnit,
    TypeRef,
};

use crate::{Failed, Options, Stage};

/// A function that can be the entry point of a shader.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EntryPoint {
    /// The HLSL name.
    pub name: String,
    /// The stage that its attributes or its outputs name.
    pub stage: Stage,
}

/// The functions in the source `text` that say that they are a pixel, vertex or compute
/// shader: through `[shader("...")]`, `[numthreads(...)]`, or an output that only one stage
/// has, such as `SV_Target`. Functions in namespaces and shaders of other stages are not in
/// the list. Nor is a function with a parameter that has no semantic, because that is a
/// helper, except [`Options::entry_point`].
///
/// The dialect, the macros, the prelude and the includes of `options` count as in
/// [`translate`](crate::translate).
///
/// # Errors
///
/// The source has an error that keeps the parser from reading it.
pub fn entry_points(
    name: &str,
    text: &str,
    options: &mut Options<'_>,
) -> Result<Vec<EntryPoint>, Failed> {
    let mut found = Vec::new();
    for stage in [Stage::Fragment, Stage::Vertex, Stage::Compute] {
        let parsed = crate::parse(name, text, stage, options);
        if parsed.has_errors() {
            return Err(Failed {
                diagnostics: parsed.diagnostics,
                files: parsed.files,
            });
        }
        let all = in_unit(&parsed.unit, &options.entry_point);
        // The macros of the stage are files too, with names such as `<define NAME>`.
        let mut files = parsed.files.iter().filter(|f| !f.name.starts_with('<'));
        if !files.any(|f| f.text.contains("__SHADER_TARGET_STAGE")) {
            return Ok(all);
        }
        found.extend(all.into_iter().filter(|e| e.stage == stage));
    }
    Ok(found)
}

/// The structs and the typedefs of a file, by qualified name.
#[derive(Default)]
struct Types<'a> {
    structs: HashMap<String, &'a StructDef>,
    typedefs: HashMap<String, &'a str>,
}

impl<'a> Types<'a> {
    fn add(&mut self, items: &'a [Item], scope: &str) {
        for item in items {
            match item {
                Item::Struct(s) => {
                    self.structs.insert(format!("{scope}{}", s.name.name), s);
                }
                Item::Typedef(t) => {
                    let names = t.names.iter().filter(|(_, array)| array.is_empty());
                    let ty = t.ty.name.name.as_str();
                    let names = names.map(|(name, _)| (format!("{scope}{}", name.name), ty));
                    self.typedefs.extend(names);
                }
                Item::Namespace(n) => self.add(&n.items, &format!("{scope}{}::", n.name.name)),
                _ => {}
            }
        }
    }

    /// The scope that has the type `name`, from `scope` outwards.
    fn find<'s>(&self, mut scope: &'s str, name: &str) -> &'s str {
        loop {
            let full = format!("{scope}{name}");
            let outer = scope.trim_end_matches("::");
            if outer.is_empty()
                || self.structs.contains_key(&full)
                || self.typedefs.contains_key(&full)
            {
                return scope;
            }
            scope = &scope[..outer.rfind("::").map_or(0, |at| at + 2)];
        }
    }

    /// The semantics in the struct `name`, its bases and the structs in it, in upper case.
    fn semantics(&self, name: &'a str) -> Vec<String> {
        let mut all = Vec::new();
        let mut names = vec![(String::new(), name)];
        let mut seen = HashSet::new();
        while let Some((scope, name)) = names.pop() {
            let full = match name.strip_prefix("::") {
                Some(name) => name.to_string(),
                None => format!("{}{name}", self.find(&scope, name)),
            };
            if !seen.insert(full.clone()) {
                continue;
            }
            let scope = &full[..full.rfind("::").map_or(0, |at| at + 2)];
            let mut add = |name| names.push((scope.to_string(), name));
            if let Some(ty) = self.typedefs.get(&full) {
                add(ty);
            }
            let Some(s) = self.structs.get(&full) else {
                continue;
            };
            if let Some(base) = s.bases.first() {
                add(&base.name.name);
            }
            for f in &s.fields {
                for d in &f.declarators {
                    match &d.bindings.semantic {
                        Some(s) => all.push(s.name.to_ascii_uppercase()),
                        None => add(&f.ty.name.name),
                    }
                }
            }
        }
        all
    }
}

fn in_unit(unit: &TranslationUnit, entry_point: &str) -> Vec<EntryPoint> {
    let mut types = Types::default();
    types.add(&unit.items, "");
    let mut found: Vec<EntryPoint> = Vec::new();
    for item in &unit.items {
        let Item::Function(f) = item else { continue };
        let name = &f.name.name;
        let stage = stage_of(f, &types, name == entry_point);
        let Some(stage) = stage.filter(|_| f.body.is_some()) else {
            continue;
        };
        // An entry point is the last function with its name.
        found.retain(|e| e.name != *name);
        found.push(EntryPoint {
            name: name.clone(),
            stage,
        });
    }
    found
}

/// The stage of `f`. Without `named`, a function that can be a helper has none.
fn stage_of<'a>(f: &'a Function, types: &Types<'a>, named: bool) -> Option<Stage> {
    let attribute = |name: &str| {
        let mut all = f.attributes.iter();
        all.find(|a| a.name.name.eq_ignore_ascii_case(name))
    };
    if let Some(shader) = attribute("shader") {
        return shader.args.first().and_then(named_stage);
    }
    // Attributes of the stages that WebGPU does not have.
    if ["domain", "maxvertexcount", "outputtopology"]
        .iter()
        .any(|name| attribute(name).is_some())
    {
        return None;
    }
    if attribute("numthreads").is_some() {
        return Some(Stage::Compute);
    }
    let semantics = |ty: &'a TypeRef, bindings: &Bindings| match &bindings.semantic {
        Some(s) => vec![s.name.to_ascii_uppercase()],
        None => types.semantics(&ty.name.name),
    };
    let mut outputs = semantics(&f.return_type, &f.return_bindings);
    for p in &f.params {
        let names = semantics(&p.ty, &p.bindings);
        if names.is_empty() && !named && !p.modifiers.contains(&Modifier::Uniform) {
            return None;
        }
        if p.modifiers.contains(&Modifier::Out) || p.modifiers.contains(&Modifier::Inout) {
            outputs.extend(names);
        }
    }
    let has = |names: &[&str]| {
        let mut all = outputs.iter();
        all.any(|o| names.contains(&o.trim_end_matches(|c: char| c.is_ascii_digit())))
    };
    let depth = [
        "DEPTH",
        "SV_DEPTH",
        "SV_DEPTHGREATEREQUAL",
        "SV_DEPTHLESSEQUAL",
    ];
    if has(&["SV_POSITION", "POSITION"]) {
        Some(Stage::Vertex)
    } else if has(&["SV_TARGET", "COLOR"]) || has(&depth) {
        Some(Stage::Fragment)
    } else {
        None
    }
}

/// The stage in `[shader("pixel")]`.
pub(crate) fn named_stage(name: &Expr) -> Option<Stage> {
    match &name.kind {
        ExprKind::Literal(Literal::Str(name)) => match name.trim_matches('"') {
            "pixel" => Some(Stage::Fragment),
            "vertex" => Some(Stage::Vertex),
            "compute" => Some(Stage::Compute),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(source: &str) -> Vec<(String, Stage)> {
        let all = entry_points("t.hlsl", source, &mut Options::default()).unwrap();
        all.into_iter().map(|e| (e.name, e.stage)).collect()
    }

    #[test]
    fn attributes_and_outputs_name_the_stage() {
        let vertex = "struct V { float4 p : SV_Position; float4 c : COLOR0; };";
        for (source, stage) in [
            ("[shader(\"pixel\")] void f() {}", Some(Stage::Fragment)),
            ("[shader(\"miss\")] void f() {}", None),
            ("[numthreads(1, 1, 1)] void f() {}", Some(Stage::Compute)),
            (
                "float4 f() : SV_Target0 { return 0; }",
                Some(Stage::Fragment),
            ),
            (
                "float4 f(float2 u : TEXCOORD) : COLOR { return 0; }",
                Some(Stage::Fragment),
            ),
            (
                "void f(out float d : SV_Depth) { d = 0; }",
                Some(Stage::Fragment),
            ),
            (
                "V f(uint i : SV_VertexID) { return (V)0; }",
                Some(Stage::Vertex),
            ),
            (
                "void f(float4 p : POSITION, out V o) { o = (V)0; }",
                Some(Stage::Vertex),
            ),
            ("V f(float3 p) { return (V)0; }", None),
            (
                "typedef V W; struct X : V {}; X f(W v) { return (X)0; }",
                Some(Stage::Vertex),
            ),
            (
                "struct O { V v; }; O f(O i) { return i; }",
                Some(Stage::Vertex),
            ),
            (
                "namespace N { struct O { V v; }; } N::O f() { return (N::O)0; }",
                Some(Stage::Vertex),
            ),
            (
                "namespace N { struct T { V v; }; struct V { float4 p : SV_Target; };
                 struct B { V v; }; struct O : B {}; typedef O W; } N::W f() { return (N::W)0; }",
                Some(Stage::Fragment),
            ),
            (
                "struct V { float4 p : SV_Position; }; namespace N { struct V { float4 p : SV_Target; };
                 struct O { ::V v; }; } N::O f() { return (N::O)0; }",
                Some(Stage::Vertex),
            ),
            (
                "void f(inout float4 p : SV_Position) { p *= 2; }",
                Some(Stage::Vertex),
            ),
            ("[domain(\"tri\")] V f() { return (V)0; }", None),
            ("float4 f() { return 0; }", None),
            ("float4 f() : SV_Target;", None),
        ] {
            let expected: Vec<_> = stage.into_iter().map(|s| ("f".to_string(), s)).collect();
            assert_eq!(found(&format!("{vertex} {source}")), expected, "{source}");
        }
    }

    #[test]
    fn the_last_function_with_a_name_counts() {
        let source = "[numthreads(1, 1, 1)] void f() {} float4 g() : SV_Target { return 1; }
            float4 f(float2 u : TEXCOORD) : SV_Target { return 0; }";
        let expected = ["g", "f"].map(|name| (name.to_string(), Stage::Fragment));
        assert_eq!(found(source), expected);
    }

    #[test]
    fn the_named_entry_point_can_have_a_mistake_in_its_parameters() {
        let source = "float4 main(float2 uv) : SV_Target { return 0; }
            float4 f(float2 uv) : SV_Target { return 0; }";
        assert_eq!(found(source), [("main".to_string(), Stage::Fragment)]);
    }

    #[test]
    fn the_macros_are_those_of_a_translation() {
        let source = "#if __SHADER_TARGET_MAJOR >= 6
            float4 ps() : SV_Target { return 0; }
            #endif";
        assert_eq!(found(source), [("ps".to_string(), Stage::Fragment)]);
        let source = "#if __SHADER_TARGET_STAGE == __SHADER_STAGE_VERTEX
            float4 vs() : SV_Position { return 0; }
            #elif __SHADER_TARGET_STAGE == __SHADER_STAGE_PIXEL
            float4 ps() : SV_Target { return 0; }
            #endif";
        let expected = [("ps", Stage::Fragment), ("vs", Stage::Vertex)];
        assert_eq!(
            found(source),
            expected.map(|(name, stage)| (name.to_string(), stage))
        );
    }

    #[test]
    fn a_source_with_an_error_has_no_list() {
        let mut options = Options::default();
        let failed = entry_points("t.hlsl", "#include \"no.hlsli\"", &mut options).unwrap_err();
        assert!(failed.to_string().contains("no.hlsli"), "{failed}");
    }
}
