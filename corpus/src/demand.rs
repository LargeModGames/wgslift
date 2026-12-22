//! Counts the HLSL features that the shaders use, with a token scan of the
//! declarations that each entry point reaches.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::time::Duration;

use crate::adapter::{self, Tok};
use crate::pool::{self, Outcome};
use crate::report::{Table, percent};
use crate::scan::{self, Decl};
use crate::shaders::{Shader, discover};
use crate::sources::{Source, SourceKind};

const LIMIT: Duration = Duration::from_secs(20);

const RESOURCES: &str = "Buffer RWBuffer ByteAddressBuffer RWByteAddressBuffer StructuredBuffer \
    RWStructuredBuffer AppendStructuredBuffer ConsumeStructuredBuffer ConstantBuffer TextureBuffer \
    Texture1D Texture1DArray Texture2D Texture2DArray Texture2DMS Texture2DMSArray Texture3D \
    TextureCube TextureCubeArray RWTexture1D RWTexture1DArray RWTexture2D RWTexture2DArray \
    RWTexture2DMS RWTexture2DMSArray RWTexture3D RasterizerOrderedBuffer \
    RasterizerOrderedByteAddressBuffer RasterizerOrderedStructuredBuffer RasterizerOrderedTexture1D \
    RasterizerOrderedTexture2D RasterizerOrderedTexture2DArray RasterizerOrderedTexture3D \
    FeedbackTexture2D FeedbackTexture2DArray SamplerState SamplerComparisonState SubpassInput \
    SubpassInputMS RaytracingAccelerationStructure RayQuery ResourceDescriptorHeap \
    SamplerDescriptorHeap sampler sampler1D sampler2D sampler3D samplerCUBE sampler_state texture \
    texture2D texture3D textureCUBE Texture InputPatch OutputPatch TriangleStream LineStream \
    PointStream";

const TYPES: &str = "half double min16float min10float min16int min12int min16uint float16_t \
    float32_t float64_t int16_t uint16_t int32_t uint32_t int64_t uint64_t dword vector matrix \
    string";

const INTRINSICS: &str = "abort abs acos all any asdouble asfloat asfloat16 asin asint asint16 \
    asuint asuint16 atan atan2 ceil clamp clip cos cosh countbits cross D3DCOLORtoUBYTE4 \
    CheckAccessFullyMapped ddx ddx_coarse ddx_fine ddy ddy_coarse ddy_fine degrees determinant dot \
    dot2add dot4add_i8packed dot4add_u8packed dst errorf EvaluateAttributeAtCentroid \
    EvaluateAttributeAtSample EvaluateAttributeSnapped exp exp2 f16tof32 f32tof16 faceforward \
    firstbithigh firstbitlow floor fma fmod frac frexp fwidth GetAttributeAtVertex \
    GetRenderTargetSampleCount GetRenderTargetSamplePosition isfinite isinf isnan IsHelperLane ldexp \
    length lerp lit log log10 log2 mad max min modf msad4 mul noise NonUniformResourceIndex \
    normalize pack_clamp_s8 pack_clamp_u8 pack_s8 pack_u8 pow printf radians rcp reflect refract \
    reversebits round rsqrt saturate select sign sin sincos sinh smoothstep sqrt step tan tanh tex1D \
    tex1Dbias tex1Dgrad tex1Dlod tex1Dproj tex2D tex2Dbias tex2Dgrad tex2Dlod tex2Dproj tex3D \
    tex3Dbias tex3Dgrad tex3Dlod tex3Dproj texCUBE texCUBEbias texCUBEgrad texCUBElod texCUBEproj \
    transpose trunc unpack_s8s16 unpack_s8s32 unpack_u8u16 unpack_u8u32 and or \
    AllMemoryBarrier AllMemoryBarrierWithGroupSync DeviceMemoryBarrier \
    DeviceMemoryBarrierWithGroupSync GroupMemoryBarrier GroupMemoryBarrierWithGroupSync";

const ATTRIBUTES: &str = "unroll loop branch flatten fastopt allow_uav_condition call forcecase \
    earlydepthstencil numthreads RootSignature WaveSize instance clipplanes noinline shader isolate";

const SEMANTICS: &str = "SV_Barycentrics SV_ClipDistance SV_Coverage SV_CullDistance SV_CullPrimitive \
    SV_Depth SV_DepthGreaterEqual SV_DepthLessEqual SV_DispatchThreadID SV_GroupID SV_GroupIndex \
    SV_GroupThreadID SV_InnerCoverage SV_InstanceID SV_IsFrontFace SV_Position SV_PrimitiveID \
    SV_RenderTargetArrayIndex SV_SampleIndex SV_ShadingRate SV_StartInstanceLocation \
    SV_StartVertexLocation SV_StencilRef SV_Target SV_VertexID SV_ViewID SV_ViewportArrayIndex";

/// Words with their own row and category.
const KEYWORDS: [(&str, &str); 34] = [
    ("groupshared", "storage"),
    ("globallycoherent", "storage"),
    ("precise", "storage"),
    ("nointerpolation", "interpolation"),
    ("noperspective", "interpolation"),
    ("centroid", "interpolation"),
    ("sample", "interpolation"),
    ("linear", "interpolation"),
    ("row_major", "layout"),
    ("column_major", "layout"),
    ("cbuffer", "layout"),
    ("tbuffer", "layout"),
    ("packoffset", "layout"),
    ("unorm", "type"),
    ("snorm", "type"),
    ("inout", "syntax"),
    ("template", "syntax"),
    ("operator", "syntax"),
    ("namespace", "syntax"),
    ("class", "syntax"),
    ("interface", "syntax"),
    ("enum", "syntax"),
    ("typedef", "syntax"),
    ("using", "syntax"),
    ("switch", "syntax"),
    ("do", "syntax"),
    ("while", "syntax"),
    ("for", "syntax"),
    ("discard", "syntax"),
    ("this", "syntax"),
    ("sizeof", "syntax"),
    ("goto", "syntax"),
    ("compile", "effects"),
    ("asm", "effects"),
];

type Feature = (&'static str, String);

fn listed(list: &'static str, word: &str) -> bool {
    list.split_ascii_whitespace().any(|w| w == word)
}

/// The scalar base of `float4x4` or `uint3`, and what follows it.
fn numeric(word: &str) -> Option<(&str, &str)> {
    let digit = word.find(|c: char| ('1'..='4').contains(&c))?;
    let (base, shape) = if let Some(rest) = word.strip_prefix("min") {
        let end = rest.find(|c: char| c.is_ascii_alphabetic())?;
        let from = 3 + end;
        let digit = from + word[from..].find(|c: char| c.is_ascii_digit())?;
        word.split_at(digit)
    } else {
        word.split_at(digit)
    };
    let scalar = [
        "float",
        "int",
        "uint",
        "bool",
        "half",
        "double",
        "min16float",
        "min10float",
        "min16int",
        "min12int",
        "min16uint",
    ]
    .contains(&base);
    let shaped = matches!(
        shape.as_bytes(),
        [b'1'..=b'4'] | [b'1'..=b'4', b'x', b'1'..=b'4']
    );
    (scalar && shaped).then_some((base, shape))
}

/// The word is part of the language, so a diagnostic about it is a group of its own.
pub fn is_language_word(word: &str) -> bool {
    let base = word.split('<').next().unwrap_or(word);
    listed(RESOURCES, base)
        || listed(TYPES, base)
        || listed(INTRINSICS, base)
        || listed(ATTRIBUTES, base)
        || KEYWORDS.iter().any(|(k, _)| *k == base)
        || numeric(base).is_some()
        || [
            "float", "int", "uint", "bool", "void", "register", "struct", "uniform", "const",
            "static", "in", "out", "pass", "_t",
        ]
        .contains(&base)
        || ["SV_", "Wave", "Quad", "Interlocked"]
            .iter()
            .any(|p| base.starts_with(p))
}

/// The features of one shader: `toks` is the preprocessed file.
fn features(toks: &[Tok], decls: &[Decl], entry: &str) -> BTreeSet<Feature> {
    let reachable = scan::reachable(toks, decls, entry);
    let mut globals: HashMap<&str, &str> = HashMap::new();
    let mut own: BTreeSet<&str> = BTreeSet::new();
    for decl in &reachable {
        let ty = toks[decl.tokens.clone()]
            .iter()
            .find(|t| t.word && listed(RESOURCES, &t.text));
        for name in &decl.names {
            own.insert(name);
            if let (Some(ty), None) = (ty, &decl.function) {
                globals.insert(name, &ty.text);
            }
        }
    }
    let mut out = BTreeSet::new();
    for decl in &reachable {
        declaration(toks, decl, &globals, &own, &mut out);
    }
    out
}

fn declaration(
    toks: &[Tok],
    decl: &Decl,
    globals: &HashMap<&str, &str>,
    own: &BTreeSet<&str>,
    out: &mut BTreeSet<Feature>,
) {
    let toks = &toks[decl.tokens.clone()];
    let at = |i: usize| toks.get(i).map_or("", |t| t.text.as_str());
    let before = |i: usize| i.checked_sub(1).map_or("", at);
    // `matrix m` or `Texture2D<float> t`, and not a variable with the name `Texture`.
    let names_type = |i: usize| toks.get(i + 1).is_some_and(|t| t.word || t.text == "<");
    let mut add = |category: &'static str, name: &str| {
        out.insert((category, name.to_string()));
    };
    // The resources among the parameters and the locals.
    let mut locals: HashMap<&str, &str> = HashMap::new();
    let mut resource = None;
    let mut angle = 0i32;
    let is_resource_decl = decl.function.is_none();
    let mut depth = 0usize;
    for (i, t) in toks.iter().enumerate() {
        let word = t.text.as_str();
        match word {
            "{" => depth += 1,
            "}" => depth = depth.saturating_sub(1),
            _ => {}
        }
        match word {
            "<" if resource.is_some() => angle += 1,
            ">" if resource.is_some() => angle -= 1,
            _ if t.word && listed(RESOURCES, word) && names_type(i) => {
                add("resource", word);
                resource = Some(word);
                angle = 0;
                let element = if at(i + 1) == "<" { at(i + 2) } else { "" };
                if ["unorm", "snorm"].contains(&element) {
                    add("resource", &format!("{word}<{element} ...>"));
                }
                if decl
                    .function
                    .as_ref()
                    .is_some_and(|f| f.params_tokens.contains(&(decl.tokens.start + i)))
                {
                    add("syntax", "resource parameter");
                }
            }
            _ if t.word && angle == 0 && resource.is_some() => {
                locals.insert(word, resource.take().unwrap_or_default());
                if is_resource_decl && depth == 0 && at(i + 1) == "[" {
                    let unbounded = at(i + 2) == "]";
                    add(
                        "resource",
                        if unbounded {
                            "unbounded resource array"
                        } else {
                            "resource array"
                        },
                    );
                }
            }
            _ if angle == 0 => resource = None,
            _ => {}
        }
    }
    let type_of = |name: &str| locals.get(name).or_else(|| globals.get(name)).copied();
    for (i, t) in toks.iter().enumerate() {
        let word = t.text.as_str();
        if !t.word {
            match word {
                "?" => add("syntax", "?:"),
                "%" => add("syntax", "%"),
                "<<" | ">>" => add("syntax", "shift"),
                "~" => add("syntax", "~"),
                // Not the argument of an attribute, also when it is in parts.
                _ if word.starts_with('"')
                    && !["(", ","].contains(&before(i))
                    && !before(i).starts_with('"') =>
                {
                    add("syntax", "string literal")
                }
                _ => {}
            }
            continue;
        }
        let call = at(i + 1) == "(";
        if before(i) == "." {
            if call {
                let receiver = receiver(toks, i - 1);
                if let Some(ty) = receiver.and_then(type_of) {
                    add("method", &format!("{ty}.{word}"));
                } else if RESOURCE_METHODS.contains(&word) {
                    add("method", &format!("?.{word}"));
                }
            } else if word.starts_with("_m") || word.starts_with("_1") || word.starts_with("_2") {
                add("syntax", "matrix element m._m00");
            }
            continue;
        }
        if before(i) == ":" && (word.starts_with("SV_") || word.starts_with("sv_")) {
            let name = word.trim_end_matches(|c: char| c.is_ascii_digit());
            let index = &word[name.len()..];
            let known = SEMANTICS
                .split_ascii_whitespace()
                .find(|s| s.eq_ignore_ascii_case(name));
            add("semantic", known.unwrap_or(name));
            if name.eq_ignore_ascii_case("SV_Target") && !["", "0"].contains(&index) {
                add("semantic", "SV_Target1 and higher");
            }
            continue;
        }
        if before(i) == ":" && ["VPOS", "VFACE"].contains(&word) {
            add("semantic", word);
        }
        if word == "register" && call {
            let slot = at(i + 2);
            let class = slot.trim_end_matches(|c: char| c.is_ascii_digit());
            add("layout", &format!("register({class}#)"));
            if at(i + 3) == "," {
                add("layout", "register space");
            }
        }
        if before(i) == "[" && listed(ATTRIBUTES, word) && (call || at(i + 1) == "]") {
            add("attribute", &format!("[{word}]"));
            continue;
        }
        if word == "vk" && at(i + 1) == "::" {
            add("attribute", &format!("vk::{}", at(i + 2)));
        }
        if let Some((_, category)) = KEYWORDS.iter().find(|(k, _)| *k == word) {
            add(category, word);
        }
        if listed(TYPES, word) && (names_type(i) || call) {
            add("type", word);
        }
        if let Some((base, shape)) = numeric(word) {
            if shape.contains('x') {
                add("matrix", word);
            } else if !["float", "int", "uint", "bool"].contains(&base) {
                add("type", &format!("{base}N"));
            } else if base == "bool" {
                add("type", "boolN");
            }
        }
        if call && !own.contains(word) {
            if word.starts_with("Interlocked") {
                add("atomic", word);
            } else if ["Wave", "Quad"].iter().any(|p| word.starts_with(p)) {
                add("wave", word);
            } else if listed(INTRINSICS, word) {
                add("intrinsic", word);
            }
        }
        let is_uav = type_of(word).is_some_and(|ty| ty.starts_with("RWTexture"));
        if is_uav && at(i + 1) == "[" && decl.function.is_some() && reads(toks, i + 1) {
            add("resource", "RWTexture read with []");
        }
        if word == "static" && depth_is_global(decl) && at(i + 1) != "const" && before(i) != "const"
        {
            add("storage", "static global that is not const");
        }
        if word == "uniform" && decl.function.is_some() {
            add("syntax", "uniform parameter");
        }
    }
    if let Some(f) = &decl.function {
        let params = &toks[f.params_tokens.start - decl.tokens.start..][..f.params_tokens.len()];
        if params.iter().any(|t| t.text == "=") {
            add("syntax", "default argument");
        }
    } else if ["struct", "class"].contains(&at(0)) {
        if at(2) == ":" {
            add("syntax", "struct inheritance");
        }
        if toks
            .windows(2)
            .any(|w| w[0].text == ")" && matches!(w[1].text.as_str(), "{" | "const"))
        {
            add("syntax", "struct method");
        }
    }
}

const RESOURCE_METHODS: [&str; 30] = [
    "Sample",
    "SampleLevel",
    "SampleBias",
    "SampleGrad",
    "SampleCmp",
    "SampleCmpLevelZero",
    "SampleCmpLevel",
    "Load",
    "Load2",
    "Load3",
    "Load4",
    "Store",
    "Store2",
    "Store3",
    "Store4",
    "Gather",
    "GatherRed",
    "GatherGreen",
    "GatherBlue",
    "GatherAlpha",
    "GatherCmp",
    "GatherCmpRed",
    "GetDimensions",
    "GetSamplePosition",
    "CalculateLevelOfDetail",
    "CalculateLevelOfDetailUnclamped",
    "Append",
    "Consume",
    "IncrementCounter",
    "DecrementCounter",
];

fn depth_is_global(decl: &Decl) -> bool {
    decl.function.is_none()
}

/// The name before the `.` at `dot`, also when it is indexed: `a[i].Load`.
fn receiver(toks: &[Tok], dot: usize) -> Option<&str> {
    let mut i = dot.checked_sub(1)?;
    while toks[i].text == "]" {
        let mut depth = 0;
        loop {
            match toks[i].text.as_str() {
                "]" => depth += 1,
                "[" => depth -= 1,
                _ => {}
            }
            i = i.checked_sub(1)?;
            if depth == 0 {
                break;
            }
        }
    }
    toks[i].word.then_some(toks[i].text.as_str())
}

/// The element at `open` (`[`) is not the target of a plain assignment.
fn reads(toks: &[Tok], open: usize) -> bool {
    let mut depth = 0;
    for (i, t) in toks.iter().enumerate().skip(open) {
        match t.text.as_str() {
            "[" => depth += 1,
            "]" => {
                depth -= 1;
                if depth == 0 {
                    let mut next = i + 1;
                    if toks.get(next).is_some_and(|t| t.text == ".") {
                        next += 2;
                    }
                    return toks.get(next).is_none_or(|t| t.text != "=");
                }
            }
            _ => {}
        }
    }
    false
}

/// The preprocessor and effect features of a file as written.
fn directives(toks: &[Tok]) -> BTreeSet<Feature> {
    let mut out = BTreeSet::new();
    for (i, t) in toks.iter().enumerate() {
        let next = toks.get(i + 1).map_or("", |t| t.text.as_str());
        match t.text.as_str() {
            "#" if ["include", "pragma", "line", "error", "if", "elif"].contains(&next) => {
                let argument = toks.get(i + 2).map_or("", |t| t.text.as_str());
                out.insert((
                    "preprocessor",
                    match next {
                        "pragma" => format!("#pragma {argument}"),
                        _ => format!("#{next}"),
                    },
                ));
            }
            "##" => {
                out.insert(("preprocessor", "##".to_string()));
            }
            "technique" | "technique10" | "technique11" => {
                out.insert(("effects", format!("{} in the file", t.text)));
            }
            "__VA_ARGS__" => {
                out.insert(("preprocessor", "__VA_ARGS__".to_string()));
            }
            _ => {}
        }
    }
    out
}

#[derive(Default)]
struct Count {
    shaders: usize,
    sources: BTreeSet<String>,
    milkdrop: usize,
}

/// Prints the ranked table for the development sources. Held-out sources are left
/// out before anything is read.
pub fn run(mut sources: Vec<Source>, cache: &Path, jobs: usize, top: usize) {
    sources.retain(|s| !s.holdout);
    let mut shaders = discover(&sources, cache, jobs).shaders;
    shaders.retain(|s| s.stage().in_webgpu());
    let origins: Vec<(String, bool)> = shaders
        .iter()
        .map(|s| (s.source.name.clone(), s.source.kind == SourceKind::Milkdrop))
        .collect();
    let results = pool::map(shaders, jobs, LIMIT, |shader: &Shader| {
        let input = &shader.input;
        let toks = adapter::expand(
            &input.path,
            &input.text,
            &input.defines,
            &input.include_dirs,
        );
        let mut found = features(&toks, &scan::declarations(&toks), &input.entry);
        found.extend(directives(&adapter::lex(&input.text)));
        found
    });
    let mut counts: BTreeMap<Feature, Count> = BTreeMap::new();
    let (mut total, mut total_milkdrop) = (0, 0);
    for ((source, is_milkdrop), result) in origins.into_iter().zip(results) {
        let Outcome::Done(found) = result else {
            continue;
        };
        *(if is_milkdrop {
            &mut total_milkdrop
        } else {
            &mut total
        }) += 1;
        for feature in found {
            let count = counts.entry(feature).or_default();
            if is_milkdrop {
                count.milkdrop += 1;
            } else {
                count.shaders += 1;
                count.sources.insert(source.clone());
            }
        }
    }
    let mut ranked: Vec<(Feature, Count)> = counts.into_iter().collect();
    ranked.sort_by_key(|(_, c)| std::cmp::Reverse((c.shaders, c.sources.len(), c.milkdrop)));
    println!("{total} development shaders and {total_milkdrop} MilkDrop shaders\n");
    let mut table = Table::new(&[
        "rank",
        "category",
        "feature",
        "shaders",
        "%",
        "sources",
        "MilkDrop shaders",
    ]);
    for (rank, ((category, name), count)) in ranked.into_iter().take(top).enumerate() {
        table.row([
            (rank + 1).to_string(),
            category.to_string(),
            format!("`{name}`"),
            count.shaders.to_string(),
            percent(count.shaders, total),
            count.sources.len().to_string(),
            count.milkdrop.to_string(),
        ]);
    }
    table.print();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Vec<String> {
        let toks = adapter::lex(text);
        features(&toks, &scan::declarations(&toks), "main")
            .into_iter()
            .map(|(_, name)| name)
            .collect()
    }

    fn has(text: &str, wanted: &[&str], not: &[&str]) {
        let found = names(text);
        for name in wanted {
            assert!(
                found.iter().any(|f| f == name),
                "{name} is not in {found:?}"
            );
        }
        for name in not {
            assert!(found.iter().all(|f| f != name), "{name} is in {found:?}");
        }
    }

    #[test]
    fn methods_have_the_type_of_their_resource() {
        has(
            "Texture2D<float4> t : register(t1, space2); SamplerState s; RWTexture2D<float> u[2];\n\
             StructuredBuffer<float> unused;\n\
             float f(ByteAddressBuffer b) { return b.Load(0); }\n\
             [numthreads(1, 1, 1)] void main(uint3 i : SV_DispatchThreadID) {\n\
             u[0][i.xy] = t.SampleLevel(s, 0, 0).x + f(x); }",
            &[
                "Texture2D.SampleLevel",
                "ByteAddressBuffer.Load",
                "SV_DispatchThreadID",
                "register(t#)",
                "register space",
                "resource array",
                "resource parameter",
                "[numthreads]",
            ],
            &["StructuredBuffer"],
        );
    }

    #[test]
    fn a_function_of_the_shader_is_not_an_intrinsic() {
        let text =
            "float lit(float x) { return x; } float4 main() : SV_Target { return lit(sin(1)); }";
        has(text, &["sin", "SV_Target"], &["lit"]);
    }

    #[test]
    fn reads_of_a_writable_texture() {
        let read = "RWTexture2D<float> u; void main() { u[p] = u[q] + 1; }";
        has(read, &["RWTexture read with []"], &[]);
        let write = "RWTexture2D<float> u; void main() { u[p] = 1; }";
        has(write, &["RWTexture2D"], &["RWTexture read with []"]);
    }

    #[test]
    fn a_name_that_is_also_a_type() {
        let text = "Texture2D<float> Texture; float matrix; \
                    float main() : sv_target { return Texture.Load(matrix); }";
        has(
            text,
            &["Texture2D.Load", "SV_Target"],
            &["Texture", "matrix"],
        );
    }

    #[test]
    fn numeric_types() {
        assert_eq!(numeric("float4x3"), Some(("float", "4x3")));
        assert_eq!(numeric("min16float2"), Some(("min16float", "2")));
        assert_eq!(numeric("min16float"), None);
        assert_eq!(numeric("float16_t"), None);
        assert_eq!(numeric("color1"), None);
        assert_eq!(numeric("minmax2"), None);
    }
}
