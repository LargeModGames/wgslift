//! WGSL names: the words a declaration must not use, and a namer per scope.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::LazyLock;

/// WGSL keywords and reserved words (WGSL 16.1 and 16.2).
const RESERVED: &[&str] = &[
    "alias",
    "break",
    "case",
    "const",
    "const_assert",
    "continue",
    "continuing",
    "default",
    "diagnostic",
    "discard",
    "else",
    "enable",
    "false",
    "fn",
    "for",
    "if",
    "let",
    "loop",
    "override",
    "requires",
    "return",
    "struct",
    "switch",
    "true",
    "var",
    "while",
    "NULL",
    "Self",
    "abstract",
    "active",
    "alignas",
    "alignof",
    "as",
    "asm",
    "asm_fragment",
    "async",
    "attribute",
    "auto",
    "await",
    "become",
    "cast",
    "catch",
    "class",
    "co_await",
    "co_return",
    "co_yield",
    "coherent",
    "column_major",
    "common",
    "compile",
    "compile_fragment",
    "concept",
    "const_cast",
    "consteval",
    "constexpr",
    "constinit",
    "crate",
    "debugger",
    "decltype",
    "delete",
    "demote",
    "demote_to_helper",
    "do",
    "dynamic_cast",
    "enum",
    "explicit",
    "export",
    "extends",
    "extern",
    "external",
    "fallthrough",
    "filter",
    "final",
    "finally",
    "friend",
    "from",
    "fxgroup",
    "get",
    "goto",
    "groupshared",
    "highp",
    "impl",
    "implements",
    "import",
    "inline",
    "instanceof",
    "interface",
    "layout",
    "lowp",
    "macro",
    "macro_rules",
    "match",
    "mediump",
    "meta",
    "mod",
    "module",
    "move",
    "mut",
    "mutable",
    "namespace",
    "new",
    "nil",
    "noexcept",
    "noinline",
    "nointerpolation",
    "non_coherent",
    "noncoherent",
    "noperspective",
    "null",
    "nullptr",
    "of",
    "operator",
    "package",
    "packoffset",
    "partition",
    "pass",
    "patch",
    "pixelfragment",
    "precise",
    "precision",
    "premerge",
    "priv",
    "protected",
    "pub",
    "public",
    "readonly",
    "ref",
    "regardless",
    "register",
    "reinterpret_cast",
    "require",
    "resource",
    "restrict",
    "self",
    "set",
    "shared",
    "sizeof",
    "smooth",
    "snorm",
    "static",
    "static_assert",
    "static_cast",
    "std",
    "subroutine",
    "super",
    "target",
    "template",
    "this",
    "thread_local",
    "throw",
    "trait",
    "try",
    "type",
    "typedef",
    "typeid",
    "typename",
    "typeof",
    "union",
    "unless",
    "unorm",
    "unsafe",
    "unsized",
    "use",
    "using",
    "varying",
    "virtual",
    "volatile",
    "wgsl",
    "where",
    "with",
    "writeonly",
    "yield",
];

/// Predeclared WGSL types, enumerants and built-in functions. They can be
/// shadowed, but a declaration with one of these names hides the built-in.
const PREDECLARED: &[&str] = &[
    "bool",
    "i32",
    "u32",
    "f32",
    "f16",
    "i64",
    "u64",
    "f64",
    "array",
    "atomic",
    "vec2",
    "vec3",
    "vec4",
    "mat2x2",
    "mat2x3",
    "mat2x4",
    "mat3x2",
    "mat3x3",
    "mat3x4",
    "mat4x2",
    "mat4x3",
    "mat4x4",
    "ptr",
    "sampler",
    "sampler_comparison",
    "texture_1d",
    "texture_2d",
    "texture_2d_array",
    "texture_3d",
    "texture_cube",
    "texture_cube_array",
    "texture_multisampled_2d",
    "texture_depth_multisampled_2d",
    "texture_external",
    "texture_storage_1d",
    "texture_storage_2d",
    "texture_storage_2d_array",
    "texture_storage_3d",
    "texture_depth_2d",
    "texture_depth_2d_array",
    "texture_depth_cube",
    "texture_depth_cube_array",
    "binding_array",
    "read",
    "write",
    "read_write",
    "function",
    "private",
    "workgroup",
    "uniform",
    "storage",
    "handle",
    "immediate",
    "push_constant",
    "rgba8unorm",
    "rgba8snorm",
    "rgba8uint",
    "rgba8sint",
    "rgba16unorm",
    "rgba16snorm",
    "rgba16uint",
    "rgba16sint",
    "rgba16float",
    "rg8unorm",
    "rg8snorm",
    "rg8uint",
    "rg8sint",
    "rg16unorm",
    "rg16snorm",
    "rg16uint",
    "rg16sint",
    "rg16float",
    "r32uint",
    "r32sint",
    "r32float",
    "rg32uint",
    "rg32sint",
    "rg32float",
    "rgba32uint",
    "rgba32sint",
    "rgba32float",
    "bgra8unorm",
    "r8unorm",
    "r8snorm",
    "r8uint",
    "r8sint",
    "r16unorm",
    "r16snorm",
    "r16uint",
    "r16sint",
    "r16float",
    "rgb10a2unorm",
    "rgb10a2uint",
    "rg11b10ufloat",
    "r64uint",
    "bitcast",
    "all",
    "any",
    "select",
    "arrayLength",
    "abs",
    "acos",
    "acosh",
    "asin",
    "asinh",
    "atan",
    "atanh",
    "atan2",
    "ceil",
    "clamp",
    "cos",
    "cosh",
    "countLeadingZeros",
    "countOneBits",
    "countTrailingZeros",
    "cross",
    "degrees",
    "determinant",
    "distance",
    "dot",
    "dot4U8Packed",
    "dot4I8Packed",
    "exp",
    "exp2",
    "extractBits",
    "faceForward",
    "firstLeadingBit",
    "firstTrailingBit",
    "floor",
    "fma",
    "fract",
    "frexp",
    "insertBits",
    "inverseSqrt",
    "ldexp",
    "length",
    "log",
    "log2",
    "max",
    "min",
    "mix",
    "modf",
    "normalize",
    "pow",
    "quantizeToF16",
    "radians",
    "reflect",
    "refract",
    "reverseBits",
    "round",
    "saturate",
    "sign",
    "sin",
    "sinh",
    "smoothstep",
    "sqrt",
    "step",
    "tan",
    "tanh",
    "transpose",
    "trunc",
    "dpdx",
    "dpdxCoarse",
    "dpdxFine",
    "dpdy",
    "dpdyCoarse",
    "dpdyFine",
    "fwidth",
    "fwidthCoarse",
    "fwidthFine",
    "textureDimensions",
    "textureGather",
    "textureGatherCompare",
    "textureLoad",
    "textureNumLayers",
    "textureNumLevels",
    "textureNumSamples",
    "textureSample",
    "textureSampleBias",
    "textureSampleCompare",
    "textureSampleCompareLevel",
    "textureSampleGrad",
    "textureSampleLevel",
    "textureSampleBaseClampToEdge",
    "textureStore",
    "atomicLoad",
    "atomicStore",
    "atomicAdd",
    "atomicSub",
    "atomicMax",
    "atomicMin",
    "atomicAnd",
    "atomicOr",
    "atomicXor",
    "atomicExchange",
    "atomicCompareExchangeWeak",
    "pack4x8snorm",
    "pack4x8unorm",
    "pack4xI8",
    "pack4xU8",
    "pack4xI8Clamp",
    "pack4xU8Clamp",
    "pack2x16snorm",
    "pack2x16unorm",
    "pack2x16float",
    "unpack4x8snorm",
    "unpack4x8unorm",
    "unpack4xI8",
    "unpack4xU8",
    "unpack2x16snorm",
    "unpack2x16unorm",
    "unpack2x16float",
    "storageBarrier",
    "textureBarrier",
    "workgroupBarrier",
    "workgroupUniformLoad",
    "subgroupAdd",
    "subgroupExclusiveAdd",
    "subgroupInclusiveAdd",
    "subgroupAll",
    "subgroupAnd",
    "subgroupAny",
    "subgroupBallot",
    "subgroupBroadcast",
    "subgroupBroadcastFirst",
    "subgroupElect",
    "subgroupMax",
    "subgroupMin",
    "subgroupMul",
    "subgroupExclusiveMul",
    "subgroupInclusiveMul",
    "subgroupOr",
    "subgroupShuffle",
    "subgroupShuffleDown",
    "subgroupShuffleUp",
    "subgroupShuffleXor",
    "subgroupXor",
    "quadBroadcast",
    "quadSwapDiagonal",
    "quadSwapX",
    "quadSwapY",
];

/// A predeclared alias such as `vec3f`, `vec2i` or `mat4x4f`.
fn is_type_alias(name: &str) -> bool {
    let b = name.as_bytes();
    let dim = |c: u8| (b'2'..=b'4').contains(&c);
    match b {
        [b'v', b'e', b'c', n, s] => dim(*n) && matches!(s, b'f' | b'h' | b'i' | b'u'),
        [b'm', b'a', b't', c, b'x', r, s] => dim(*c) && dim(*r) && matches!(s, b'f' | b'h'),
        _ => false,
    }
}

static RESERVED_SET: LazyLock<HashSet<&str>> = LazyLock::new(|| RESERVED.iter().copied().collect());
static PREDECLARED_SET: LazyLock<HashSet<&str>> =
    LazyLock::new(|| PREDECLARED.iter().copied().collect());

/// True when `name` cannot name a WGSL declaration as it is.
pub(super) fn is_unsafe(name: &str) -> bool {
    name.is_empty()
        || name == "_"
        || name.starts_with("__")
        || RESERVED_SET.contains(name)
        || PREDECLARED_SET.contains(name)
        || is_type_alias(name)
}

/// True when `name` cannot name a struct member: members may reuse predeclared names.
fn is_unsafe_member(name: &str) -> bool {
    name.is_empty() || name == "_" || name.starts_with("__") || RESERVED_SET.contains(name)
}

/// Hands out unique names in one scope.
#[derive(Debug, Clone, Default)]
pub(super) struct Namer {
    used: HashSet<String>,
    /// For each stem, the lowest number suffix that may still be free.
    next: HashMap<String, usize>,
    members: bool,
    outer: Option<Rc<Namer>>,
}

impl Namer {
    /// A namer for a scope that sees the names of `outer`.
    pub(super) fn inside(outer: Rc<Namer>) -> Namer {
        Namer {
            outer: Some(outer),
            ..Namer::default()
        }
    }

    fn is_used(&self, name: &str) -> bool {
        self.used.contains(name) || self.outer.as_ref().is_some_and(|o| o.is_used(name))
    }

    fn next_suffix(&self, stem: &str) -> usize {
        let outer = || self.outer.as_ref().map(|o| o.next_suffix(stem));
        self.next.get(stem).copied().or_else(outer).unwrap_or(1)
    }

    /// A namer for struct members.
    pub(super) fn members() -> Namer {
        Namer {
            members: true,
            ..Namer::default()
        }
    }

    /// A safe, unused name close to `base`, now taken.
    pub(super) fn name(&mut self, base: &str) -> String {
        let mut stem = base.to_string();
        if stem.is_empty() {
            stem.push('v');
        }
        if stem.starts_with("__") || stem == "_" {
            stem.insert(0, 'v');
        }
        let unsafe_name = if self.members {
            is_unsafe_member(&stem)
        } else {
            is_unsafe(&stem)
        };
        if unsafe_name {
            stem.push('_');
        }
        let mut candidate = stem.clone();
        if self.is_used(&candidate) {
            let mut n = self.next_suffix(&stem);
            while self.is_used(&candidate) {
                candidate = format!("{stem}_{n}");
                n += 1;
            }
            self.next.insert(stem, n);
        }
        self.used.insert(candidate.clone());
        candidate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_names_get_a_suffix_or_prefix() {
        let mut namer = Namer::default();
        assert_eq!(namer.name("filter"), "filter_");
        assert_eq!(namer.name("sampler"), "sampler_");
        assert_eq!(namer.name("vec2"), "vec2_");
        assert_eq!(namer.name("vec3f"), "vec3f_");
        assert_eq!(namer.name("__x"), "v__x");
        assert_eq!(namer.name("_"), "v_");
        assert_eq!(namer.name("uv"), "uv");
    }

    #[test]
    fn repeated_names_get_a_number() {
        let mut namer = Namer::default();
        assert_eq!(namer.name("a"), "a");
        assert_eq!(namer.name("a"), "a_1");
        assert_eq!(namer.name("a_1"), "a_1_1");
        assert_eq!(namer.name("mod"), "mod_");
        assert_eq!(namer.name("mod_"), "mod__1");
    }

    #[test]
    fn members_may_use_predeclared_names() {
        let mut namer = Namer::members();
        assert_eq!(namer.name("sin"), "sin");
        assert_eq!(namer.name("ref"), "ref_");
    }
}
