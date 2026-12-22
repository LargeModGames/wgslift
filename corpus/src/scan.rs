//! A token-level view of an HLSL file: its top-level declarations and its entry
//! points. It does not use the wgslift parser, so that a shader that wgslift cannot
//! parse is counted as well.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::adapter::Tok;
use crate::sources::Stage;

/// One top-level declaration.
#[derive(Debug)]
pub struct Decl {
    pub tokens: Range<usize>,
    /// The names that it declares.
    pub names: Vec<String>,
    pub function: Option<Function>,
    /// The semantics of the fields and the names of the base and field types.
    fields: Option<Fields>,
}

#[derive(Debug)]
pub struct Function {
    pub name: String,
    return_type: String,
    return_semantic: Option<String>,
    params: Vec<Param>,
    /// The attributes in `[...]`: the lower-case name and the first string argument.
    attributes: Vec<(String, Option<String>)>,
    pub params_tokens: Range<usize>,
    template: bool,
}

#[derive(Debug)]
struct Param {
    ty: String,
    semantic: Option<String>,
    output: bool,
    input: bool,
    uniform: bool,
}

#[derive(Debug, Default)]
struct Fields {
    semantics: Vec<String>,
    types: Vec<String>,
}

/// An entry point that the source text shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Entry {
    pub name: String,
    pub stage: Stage,
    /// The shader model of a `compile ps_3_0 name()` expression, such as `3_0`.
    pub model: Option<String>,
}

const MODIFIERS: [&str; 25] = [
    "in",
    "out",
    "inout",
    "uniform",
    "const",
    "static",
    "inline",
    "extern",
    "precise",
    "linear",
    "centroid",
    "nointerpolation",
    "noperspective",
    "sample",
    "point",
    "line",
    "triangle",
    "lineadj",
    "triangleadj",
    "row_major",
    "column_major",
    "export",
    "groupshared",
    "volatile",
    "globallycoherent",
];

fn is(toks: &[Tok], i: usize, text: &str) -> bool {
    toks.get(i).is_some_and(|t| t.text == text)
}

/// The index after the bracket that closes the one at `open`.
fn close(toks: &[Tok], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, t) in toks.iter().enumerate().skip(open) {
        match t.text.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    toks.len()
}

/// The index after a `<...>` list, when one opens at `open`.
fn close_angle(toks: &[Tok], open: usize) -> usize {
    let mut depth = 0i32;
    for (i, t) in toks.iter().enumerate().skip(open) {
        match t.text.as_str() {
            "<" => depth += 1,
            ">" => depth -= 1,
            ">>" => depth -= 2,
            ";" | "{" | "}" => return i,
            _ => {}
        }
        if depth <= 0 {
            return i + 1;
        }
    }
    toks.len()
}

/// Splits preprocessed tokens into top-level declarations. Namespaces are
/// transparent.
pub fn declarations(toks: &[Tok]) -> Vec<Decl> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        match toks[i].text.as_str() {
            ";" | "}" => {
                i += 1;
                continue;
            }
            "namespace" => {
                while i < toks.len() && !is(toks, i, "{") {
                    i += 1;
                }
                i += 1;
                continue;
            }
            _ => {}
        }
        let start = i;
        let mut braces = None;
        while i < toks.len() && !is(toks, i, ";") {
            match toks[i].text.as_str() {
                "{" => {
                    let end = close(toks, i);
                    braces.get_or_insert(i);
                    i = end;
                    // A struct or an initializer goes on until `;`, a body does not.
                    if !is(toks, i, ";") && !continues(&toks[start..i], toks, i) {
                        break;
                    }
                }
                "(" | "[" => i = close(toks, i),
                "}" => break,
                _ => i += 1,
            }
        }
        out.push(declaration(toks, start..i, braces));
    }
    out
}

fn continues(decl: &[Tok], toks: &[Tok], next: usize) -> bool {
    let aggregate = decl
        .iter()
        .take_while(|t| t.text != "{" && t.text != "(")
        .any(|t| {
            matches!(
                t.text.as_str(),
                "struct" | "class" | "enum" | "interface" | "="
            )
        });
    aggregate
        && toks
            .get(next)
            .is_some_and(|t| t.word || matches!(t.text.as_str(), "," | "["))
}

fn declaration(toks: &[Tok], range: Range<usize>, braces: Option<usize>) -> Decl {
    let mut decl = Decl {
        tokens: range.clone(),
        names: Vec::new(),
        function: None,
        fields: None,
    };
    let mut i = range.start;
    let mut attributes = Vec::new();
    while is(toks, i, "[") && i < range.end {
        let end = close(toks, i).min(range.end);
        let name = toks[i..end].iter().find(|t| t.word);
        let string = toks[i..end].iter().find(|t| t.text.starts_with('"'));
        if let Some(name) = name {
            attributes.push((
                name.text.to_ascii_lowercase(),
                string.map(|s| s.text.trim_matches('"').to_ascii_lowercase()),
            ));
        }
        i = end;
    }
    let template = is(toks, i, "template");
    if template {
        i = close_angle(toks, i + 1);
    }
    while i < range.end && MODIFIERS.contains(&toks[i].text.as_str()) {
        i += 1;
    }
    let Some(first) = toks[..range.end].get(i) else {
        return decl;
    };
    match first.text.as_str() {
        "struct" | "class" | "interface" => {
            decl.names
                .extend(toks.get(i + 1).filter(|t| t.word).map(|t| t.text.clone()));
            if let Some(open) = braces {
                let end = close(toks, open);
                decl.fields = Some(fields(toks, (i + 2).min(open)..open, open..end));
                let variables = toks[end..range.end].iter().filter(|t| t.word);
                decl.names.extend(variables.map(|t| t.text.clone()));
            }
            return decl;
        }
        "cbuffer" | "tbuffer" | "enum" => {
            decl.names = toks[i..range.end]
                .windows(2)
                .filter(|w| {
                    let after = w[1].text.as_str();
                    w[0].word && matches!(after, ";" | "[" | ":" | "," | "=" | "{" | "}")
                })
                .map(|w| w[0].text.clone())
                .collect();
            return decl;
        }
        _ => {}
    }
    // `type name (`: a function, when a body follows.
    let mut at = i;
    let mut last_word = None;
    while at < range.end {
        match toks[at].text.as_str() {
            "<" => {
                at = close_angle(toks, at);
                continue;
            }
            "(" => break,
            "=" | ":" | "{" | "[" | "," => {
                at = range.end;
                break;
            }
            _ => {
                if toks[at].word {
                    last_word = Some(at);
                }
                at += 1;
            }
        }
    }
    if let (Some(name), true, Some(body)) = (last_word, at < range.end, braces)
        && body > at
        && name > i
    {
        let params_end = close(toks, at);
        decl.names.push(toks[name].text.clone());
        decl.function = Some(Function {
            name: toks[name].text.clone(),
            return_type: toks[i].text.clone(),
            return_semantic: semantic(&toks[params_end..body]),
            params: params(&toks[at + 1..params_end - 1]),
            attributes,
            params_tokens: at..params_end,
            template,
        });
        return decl;
    }
    // Variables: every name that a declarator can start.
    let mut at = i;
    while at < range.end {
        match toks[at].text.as_str() {
            "<" => at = close_angle(toks, at),
            "(" | "[" | "{" => at = close(toks, at),
            "=" => {
                while at < range.end && toks[at].text != "," {
                    at = match toks[at].text.as_str() {
                        "(" | "[" | "{" => close(toks, at),
                        _ => at + 1,
                    };
                }
            }
            _ => {
                let ends = at + 1 == range.end
                    || matches!(
                        toks[at + 1].text.as_str(),
                        "[" | ":" | "=" | "," | "<" | "{"
                    );
                if toks[at].word && at > i && ends {
                    decl.names.push(toks[at].text.clone());
                }
                at += 1;
            }
        }
    }
    decl
}

/// The word after `:`, unless it is a register or a packing.
fn semantic(toks: &[Tok]) -> Option<String> {
    let words = toks.windows(2).filter(|w| w[0].text == ":" && w[1].word);
    words
        .map(|w| w[1].text.to_ascii_uppercase())
        .find(|s| s != "REGISTER" && s != "PACKOFFSET")
}

/// The first word of the type of a field or parameter.
fn type_name(mut toks: &[Tok]) -> Option<String> {
    while is(toks, 0, "[") {
        toks = &toks[close(toks, 0)..];
    }
    let ty = toks
        .iter()
        .find(|t| t.word && !MODIFIERS.contains(&t.text.as_str()));
    ty.map(|t| t.text.clone())
}

fn fields(toks: &[Tok], head: Range<usize>, body: Range<usize>) -> Fields {
    let mut out = Fields::default();
    out.types
        .extend(toks[head].iter().filter(|t| t.word).map(|t| t.text.clone()));
    let mut i = body.start + 1;
    let mut start = i;
    while i < body.end {
        match toks[i].text.as_str() {
            "{" => {
                // The body of a method.
                i = close(toks, i);
                start = i;
            }
            ";" => {
                out.semantics.extend(semantic(&toks[start..i]));
                out.types.extend(type_name(&toks[start..i]));
                i += 1;
                start = i;
            }
            "(" | "[" => i = close(toks, i),
            _ => i += 1,
        }
    }
    out
}

fn params(toks: &[Tok]) -> Vec<Param> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i <= toks.len() {
        match toks.get(i).map(|t| t.text.as_str()) {
            None | Some(",") => {
                let part = &toks[start..i];
                let has = |word: &str| part.iter().any(|t| t.text == word);
                if let Some(ty) = type_name(part).filter(|t| t != "void") {
                    out.push(Param {
                        ty,
                        semantic: semantic(part),
                        output: has("out") || has("inout"),
                        input: !has("out"),
                        uniform: has("uniform"),
                    });
                }
                i += 1;
                start = i;
            }
            Some("(" | "[" | "{") => i = close(toks, i),
            Some("<") => i = close_angle(toks, i),
            Some(_) => i += 1,
        }
    }
    out
}

/// The entry points of a file. `hint` is the stage that the file name shows.
pub fn entries(toks: &[Tok], decls: &[Decl], hint: Option<Stage>) -> Vec<Entry> {
    let compiled = compile_expressions(toks);
    if !compiled.is_empty() {
        return compiled;
    }
    let structs: HashMap<&str, &Fields> = decls
        .iter()
        .filter_map(|d| Some((d.names.first()?.as_str(), d.fields.as_ref()?)))
        .collect();
    let called: HashSet<&str> = decls
        .iter()
        .filter(|d| d.function.is_some())
        .flat_map(|d| {
            let body = &toks[d.tokens.clone()];
            let name = d.names[0].as_str();
            body.windows(2)
                .filter(move |w| w[0].word && w[1].text == "(" && w[0].text != name)
                .map(|w| w[0].text.as_str())
        })
        .collect();
    let dispatches_mesh = toks.iter().any(|t| t.text == "DispatchMesh");
    let mut found: Vec<(bool, Entry)> = Vec::new();
    for decl in decls {
        let Some(f) = decl.function.as_ref().filter(|f| !f.template) else {
            continue;
        };
        let stage = match stage_by_attribute(f, dispatches_mesh) {
            Some(stage) => Some(stage),
            None if called.contains(f.name.as_str()) => None,
            None => stage_by_semantics(f, &structs)
                .or_else(|| hint.filter(|_| f.name == "main" && takes_input(f, &structs))),
        };
        let Some(stage) = stage else {
            continue;
        };
        let entry = Entry {
            name: f.name.clone(),
            stage,
            model: None,
        };
        if found.iter().all(|(_, e)| *e != entry) {
            found.push((toks[f.params_tokens.start].in_main, entry));
        }
    }
    // A file that only sets macros and includes the code has its entry in the include.
    let any_in_main = found.iter().any(|(in_main, _)| *in_main);
    found
        .into_iter()
        .filter(|(in_main, _)| *in_main || !any_in_main)
        .map(|(_, e)| e)
        .collect()
}

/// `compile vs_3_0 name(...)` and `CompileShader(vs_4_0, name(...))` in techniques.
fn compile_expressions(toks: &[Tok]) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for i in 0..toks.len() {
        let (profile, name) = match toks[i].text.as_str() {
            "compile" => (i + 1, i + 2),
            "CompileShader" if is(toks, i + 1, "(") && is(toks, i + 3, ",") => (i + 2, i + 4),
            _ => continue,
        };
        let (Some(profile), Some(name)) = (toks.get(profile), toks.get(name)) else {
            continue;
        };
        let Some((prefix, model)) = profile.text.split_once('_') else {
            continue;
        };
        let Some(stage) = Stage::from_profile(prefix) else {
            continue;
        };
        let model: String = model.chars().take(3).collect();
        let entry = Entry {
            name: name.text.clone(),
            stage,
            model: Some(model),
        };
        // The same function for two shader models is one shader; the higher one wins.
        match out
            .iter_mut()
            .find(|e| e.name == entry.name && e.stage == entry.stage)
        {
            Some(old) => old.model = old.model.take().max(entry.model),
            None => out.push(entry),
        }
    }
    out
}

fn stage_by_attribute(f: &Function, dispatches_mesh: bool) -> Option<Stage> {
    let has = |name: &str| f.attributes.iter().any(|(n, _)| n == name);
    let shader = f
        .attributes
        .iter()
        .find(|(n, _)| n == "shader")
        .and_then(|(_, a)| a.as_deref());
    if let Some(name) = shader {
        return Some(match name {
            "vertex" => Stage::Vertex,
            "pixel" => Stage::Pixel,
            "compute" => Stage::Compute,
            "geometry" => Stage::Geometry,
            "hull" => Stage::Hull,
            "domain" => Stage::Domain,
            "mesh" => Stage::Mesh,
            "amplification" => Stage::Amplification,
            "node" => Stage::Node,
            _ => Stage::Raytracing,
        });
    }
    if has("numthreads") {
        return Some(if has("outputtopology") {
            Stage::Mesh
        } else if dispatches_mesh {
            Stage::Amplification
        } else {
            Stage::Compute
        });
    }
    if has("maxvertexcount") {
        Some(Stage::Geometry)
    } else if has("patchconstantfunc") || has("outputcontrolpoints") {
        Some(Stage::Hull)
    } else if has("domain") {
        Some(Stage::Domain)
    } else {
        None
    }
}

fn collect<'a>(ty: &str, structs: &HashMap<&str, &'a Fields>, depth: u32, out: &mut Vec<&'a str>) {
    if let Some(fields) = structs.get(ty).filter(|_| depth < 8) {
        out.extend(fields.semantics.iter().map(String::as_str));
        for ty in &fields.types {
            collect(ty, structs, depth + 1, out);
        }
    }
}

/// Every varying parameter has a semantic, or is a struct with semantics.
fn takes_input(f: &Function, structs: &HashMap<&str, &Fields>) -> bool {
    f.params.iter().filter(|p| !p.uniform).all(|p| {
        let mut nested = Vec::new();
        collect(&p.ty, structs, 0, &mut nested);
        p.semantic.is_some() || !nested.is_empty()
    })
}

fn stage_by_semantics(f: &Function, structs: &HashMap<&str, &Fields>) -> Option<Stage> {
    if !takes_input(f, structs) {
        return None;
    }
    let mut outputs: Vec<&str> = f.return_semantic.as_deref().into_iter().collect();
    if f.return_semantic.is_none() {
        collect(&f.return_type, structs, 0, &mut outputs);
    }
    let mut inputs = Vec::new();
    for p in &f.params {
        let mut all: Vec<&str> = p.semantic.as_deref().into_iter().collect();
        collect(&p.ty, structs, 0, &mut all);
        if p.output {
            outputs.extend(&all);
        }
        if p.input {
            inputs.extend(all);
        }
    }
    let any = |list: &[&str], names: &[&str]| {
        list.iter()
            .any(|s| names.contains(&s.trim_end_matches(|c: char| c.is_ascii_digit())))
    };
    if any(&outputs, &["SV_POSITION", "POSITION", "POSITIONT"]) {
        return Some(Stage::Vertex);
    }
    if any(
        &outputs,
        &[
            "SV_TARGET",
            "SV_DEPTH",
            "SV_DEPTHGREATEREQUAL",
            "SV_DEPTHLESSEQUAL",
        ],
    ) {
        return Some(Stage::Pixel);
    }
    let pixel_only = ["SV_POSITION", "VPOS", "VFACE", "SV_ISFRONTFACE"];
    if any(&outputs, &["COLOR", "DEPTH"]) && !any(&inputs, &["POSITION", "SV_VERTEXID"])
        || outputs.is_empty() && f.return_type == "void" && any(&inputs, &pixel_only)
    {
        return Some(Stage::Pixel);
    }
    None
}

/// The stage that the file name shows, by the conventions `x_vs.hlsl`, `xVS.hlsl`,
/// `x.vs.hlsl`, `x.vert` and `x.vert.hlsl`.
pub fn stage_of_file_name(path: &str) -> Option<Stage> {
    let file = path.rsplit('/').next().unwrap_or(path);
    let by_extension = |e: &str| {
        Some(match e.to_ascii_lowercase().as_str() {
            "vert" | "vs" | "vsh" => Stage::Vertex,
            "frag" | "ps" | "psh" | "fs" => Stage::Pixel,
            "comp" | "cs" | "csh" => Stage::Compute,
            "geom" | "gs" | "gsh" => Stage::Geometry,
            "tesc" | "hs" | "tcs" | "hsh" => Stage::Hull,
            "tese" | "ds" | "tes" | "dsh" => Stage::Domain,
            "mesh" | "ms" => Stage::Mesh,
            "task" | "as" => Stage::Amplification,
            "rgen" | "rmiss" | "rchit" | "rahit" | "rint" | "rcall" | "rt" => Stage::Raytracing,
            _ => return None,
        })
    };
    let mut parts: Vec<&str> = file.split('.').collect();
    if let Some(stage) = by_extension(parts.pop()?) {
        return Some(stage);
    }
    if let Some(stage) = parts
        .last()
        .filter(|_| parts.len() > 1)
        .and_then(|e| by_extension(e))
    {
        return Some(stage);
    }
    let stem = parts.last()?;
    if let Some((_, word)) = stem.rsplit_once(['_', '-'])
        && let Some(stage) = Stage::from_profile(&word.to_ascii_lowercase())
    {
        return Some(stage);
    }
    // `BlurCS`: capitals after a small letter or a digit.
    let split = stem
        .len()
        .checked_sub(2)
        .filter(|i| stem.is_char_boundary(*i))?;
    let (head, tail) = stem.split_at(split);
    let small = head.ends_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit());
    (small && tail.chars().all(|c| c.is_ascii_uppercase()))
        .then(|| Stage::from_profile(&tail.to_ascii_lowercase()))
        .flatten()
}

/// The declarations that the entry point uses, directly or through others.
pub fn reachable<'a>(toks: &[Tok], decls: &'a [Decl], entry: &str) -> Vec<&'a Decl> {
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, decl) in decls.iter().enumerate() {
        for name in &decl.names {
            by_name.entry(name).or_default().push(i);
        }
    }
    let mut seen = HashSet::new();
    let mut open = by_name.get(entry).cloned().unwrap_or_default();
    while let Some(i) = open.pop() {
        if !seen.insert(i) {
            continue;
        }
        for t in &toks[decls[i].tokens.clone()] {
            // A string can name the patch constant function.
            let name = t.text.trim_matches('"');
            if t.word || t.text.starts_with('"') {
                open.extend(by_name.get(name).into_iter().flatten());
            }
        }
    }
    let mut seen: Vec<usize> = seen.into_iter().collect();
    seen.sort_unstable();
    seen.into_iter().map(|i| &decls[i]).collect()
}

/// A 128-bit FNV-1a hash: the same in every run and every version.
pub fn hash<'a>(parts: impl IntoIterator<Item = &'a str>) -> u128 {
    let mut hash = 0x6c62272e07bb014262b821756295c58d_u128;
    for part in parts {
        for byte in part.bytes().chain([0xff]) {
            hash = (hash ^ u128::from(byte)).wrapping_mul(0x0000000001000000000000000000013B);
        }
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::lex;

    fn found(text: &str, hint: Option<Stage>) -> Vec<(String, Stage)> {
        let toks = lex(text);
        let decls = declarations(&toks);
        entries(&toks, &decls, hint)
            .into_iter()
            .map(|e| (e.name, e.stage))
            .collect()
    }

    fn one(name: &str, stage: Stage) -> Vec<(String, Stage)> {
        vec![(name.to_string(), stage)]
    }

    #[test]
    fn stages_by_semantics() {
        let text = "struct V { float4 p : SV_Position; float2 uv : TEXCOORD0; };\n\
             struct I { float3 p : POSITION; };\n\
             V helper(I i) { V v = (V)0; return v; }\n\
             V vs(I i, uint id : SV_VertexID) { return helper(i); }\n\
             float4 ps(V v) : SV_Target0 { return 1; }\n\
             float4 plain(float2 uv) { return 1; }";
        assert_eq!(
            found(text, None),
            [one("vs", Stage::Vertex), one("ps", Stage::Pixel)].concat()
        );
    }

    #[test]
    fn stages_by_attribute() {
        assert_eq!(
            found(
                "[RootSignature(R)] [numthreads(8, 8, 1)] void main(uint3 i : X) {}",
                None
            ),
            one("main", Stage::Compute)
        );
        let hull = "[domain(\"tri\")] [patchconstantfunc(\"C\")] P main(int i : I) { return p; }";
        assert_eq!(found(hull, None), one("main", Stage::Hull));
        assert_eq!(
            found(
                "[shader(\"closesthit\")] void hit(inout P p, in A a) {}",
                None
            ),
            one("hit", Stage::Raytracing)
        );
    }

    #[test]
    fn direct3d9_colour_outputs() {
        let text = "struct O { float4 p : POSITION; float4 c : COLOR0; };\n\
             O v(float4 p : POSITION) { O o; return o; }\n\
             void p(float4 c : COLOR0, out float4 o : COLOR0) { o = c; }";
        assert_eq!(
            found(text, None),
            [one("v", Stage::Vertex), one("p", Stage::Pixel)].concat()
        );
    }

    #[test]
    fn attributes_before_a_field_are_not_its_type() {
        let text = "struct I { [[vk::location(0)]] float3 p : POSITION0; };\n\
             struct N { I i; };\n\
             float4 main(N n, [[vk::push_constant]] I j) : SV_Position { return 0; }";
        assert_eq!(found(text, None), one("main", Stage::Vertex));
    }

    #[test]
    fn a_struct_without_a_name() {
        let toks = lex("struct { float4 a; } b; float4 main() : SV_Target { return b.a; }");
        let decls = declarations(&toks);
        assert_eq!(reachable(&toks, &decls, "main").len(), 2);
    }

    #[test]
    fn a_technique_names_the_entries() {
        let text = "float4 A() : COLOR0 { return 1; }\nfloat4 B() : COLOR0 { return 1; }\n\
             technique T { pass P { PixelShader = compile ps_2_0 A(); } }\n\
             technique U { pass P { PixelShader = compile ps_3_0 A(); } }";
        let toks = lex(text);
        assert_eq!(
            entries(&toks, &declarations(&toks), None),
            [Entry {
                name: "A".to_string(),
                stage: Stage::Pixel,
                model: Some("3_0".to_string())
            }]
        );
    }

    #[test]
    fn the_file_name_helps_only_main() {
        let text = "void main(float2 uv : TEXCOORD) {} void other(float2 uv : TEXCOORD) {}";
        assert_eq!(found(text, None), []);
        assert_eq!(found(text, Some(Stage::Pixel)), one("main", Stage::Pixel));
    }

    #[test]
    fn file_names() {
        for (name, stage) in [
            ("a/BlurCS.hlsl", Some(Stage::Compute)),
            ("a/blur_ps.hlsl", Some(Stage::Pixel)),
            ("a/x.vert", Some(Stage::Vertex)),
            ("a/x.fs.hlsl", Some(Stage::Pixel)),
            ("a/x.vsh", Some(Stage::Vertex)),
            ("a/PhysicsCommon.hlsl", None),
            ("a/DOCS.hlsl", None),
            ("vs/a.hlsl", None),
        ] {
            assert_eq!(stage_of_file_name(name), stage, "{name}");
        }
    }

    #[test]
    fn reachable_declarations() {
        let text = "cbuffer A : register(b0) { float x[2]; float y; };\n\
             static const float4 k[2] = { 1, 2 }, unused = 3;\n\
             Texture2D<float4> t : register(t0);\n\
             struct S { float a; };\n\
             float f(S s) { return s.a * k[0].x; }\n\
             float g() { return t.Load(0).x; }\n\
             namespace N { float h() { return y; } }\n\
             float4 main() : SV_Target { S s; return f(s) + N::h(); }";
        let toks = lex(text);
        let decls = declarations(&toks);
        assert_eq!(decls.len(), 8);
        let names: Vec<&str> = reachable(&toks, &decls, "main")
            .iter()
            .map(|d| d.names.last().unwrap().as_str())
            .collect();
        assert_eq!(names, ["y", "unused", "S", "f", "h", "main"]);
    }
}
