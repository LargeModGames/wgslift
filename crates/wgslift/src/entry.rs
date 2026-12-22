//! The functions of a source file that can be entry points.

use std::collections::HashMap;

use wgslift_syntax::ast::{
    Bindings, Expr, ExprKind, Function, Item, Literal, Modifier, StructDef, TranslationUnit,
    TypeRef,
};

use crate::Stage;

/// A function that can be the entry point of a shader.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EntryPoint {
    /// The HLSL name.
    pub name: String,
    /// The stage that its attributes or its outputs name.
    pub stage: Stage,
}

/// The functions that say that they are a pixel, vertex or compute shader: through
/// `[shader("...")]`, `[numthreads(...)]`, or an output that only one stage has, such as
/// `SV_Target`. Functions in namespaces and shaders of other stages are not in the list.
pub fn entry_points(unit: &TranslationUnit) -> Vec<EntryPoint> {
    let structs: HashMap<&str, &StructDef> = unit
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Struct(s) => Some((s.name.name.as_str(), s)),
            _ => None,
        })
        .collect();
    let mut found: Vec<EntryPoint> = Vec::new();
    for item in &unit.items {
        let Item::Function(f) = item else { continue };
        let Some(stage) = stage_of(f, &structs).filter(|_| f.body.is_some()) else {
            continue;
        };
        let name = &f.name.name;
        // An entry point is the last function with its name.
        found.retain(|e| e.name != *name);
        found.push(EntryPoint {
            name: name.clone(),
            stage,
        });
    }
    found
}

fn stage_of(f: &Function, structs: &HashMap<&str, &StructDef>) -> Option<Stage> {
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
    // A helper has parameters without a semantic.
    let semantics = |ty: &TypeRef, bindings: &Bindings| -> Vec<String> {
        match (&bindings.semantic, structs.get(ty.name.name.as_str())) {
            (Some(s), _) => vec![s.name.to_ascii_uppercase()],
            (None, Some(s)) => {
                let names = s.fields.iter().flat_map(|f| &f.declarators);
                let names = names.filter_map(|d| d.bindings.semantic.as_ref());
                names.map(|s| s.name.to_ascii_uppercase()).collect()
            }
            (None, None) => Vec::new(),
        }
    };
    let mut outputs = semantics(&f.return_type, &f.return_bindings);
    for p in &f.params {
        let names = semantics(&p.ty, &p.bindings);
        if names.is_empty() && !p.modifiers.contains(&Modifier::Uniform) {
            return None;
        }
        if p.modifiers.contains(&Modifier::Out) {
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
        let parsed = wgslift_syntax::parse("t.hlsl", source, Default::default());
        assert!(!parsed.has_errors(), "{source}: {:?}", parsed.diagnostics);
        let all = entry_points(&parsed.unit).into_iter();
        all.map(|e| (e.name, e.stage)).collect()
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
}
