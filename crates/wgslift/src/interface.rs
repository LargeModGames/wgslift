//! The interface of the entry point: what each HLSL semantic is in WGSL.

use std::collections::{HashMap, HashSet};

use crate::Stage;
use crate::ir::{Expr, ExprKind, Global, Module, ParamDir, Space, StructDef};
use crate::sema::{read_locals, visit_block};
use crate::types::{BufferKind, Resource, Scalar, Type};
use wgslift_syntax::{Diagnostic, Span};

/// The problem of a semantic that HLSL allows here.
const NO_EQUIVALENT: &str = "has no equivalent in WebGPU";

/// The system values that WebGPU has in some stage.
const SYSTEM_VALUES: [&str; 14] = [
    "SV_CLIPDISTANCE",
    "SV_COVERAGE",
    "SV_DEPTH",
    "SV_DISPATCHTHREADID",
    "SV_GROUPID",
    "SV_GROUPINDEX",
    "SV_GROUPTHREADID",
    "SV_INSTANCEID",
    "SV_ISFRONTFACE",
    "SV_POSITION",
    "SV_PRIMITIVEID",
    "SV_SAMPLEINDEX",
    "SV_TARGET",
    "SV_VERTEXID",
];

/// What carries a value into or out of the entry point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    /// A `@builtin`.
    Builtin(Builtin),
    /// A `@location`: this one, or the next free one.
    Location(Option<u32>),
    /// Nothing: WebGPU has no such output, and the shader means the same without it.
    Dropped,
    /// Nothing: no code reads this input.
    Unused,
    /// The elements of `@builtin(clip_distances)` from this one.
    ClipDistances(u8),
}

/// The built-in values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Builtin {
    /// `@builtin(position)`. The fragment stage gets the reciprocal of the HLSL `w`.
    Position,
    /// The Direct3D 9 pixel position, with pixel centers at whole numbers.
    PixelIndex,
    /// The front face as a bool.
    FrontFacing,
    /// The front face as 1 or -1, from Direct3D 9.
    FaceSign,
    VertexIndex,
    InstanceIndex,
    FragDepth,
    SampleIndex,
    SampleMask,
    GlobalInvocationId,
    LocalInvocationId,
    LocalInvocationIndex,
    WorkgroupId,
    PrimitiveIndex,
    ClipDistances,
    SubgroupSize,
    SubgroupInvocationId,
}

impl Builtin {
    /// The WGSL name.
    pub fn name(self) -> &'static str {
        match self {
            Builtin::Position | Builtin::PixelIndex => "position",
            Builtin::FrontFacing | Builtin::FaceSign => "front_facing",
            Builtin::VertexIndex => "vertex_index",
            Builtin::InstanceIndex => "instance_index",
            Builtin::FragDepth => "frag_depth",
            Builtin::SampleIndex => "sample_index",
            Builtin::SampleMask => "sample_mask",
            Builtin::GlobalInvocationId => "global_invocation_id",
            Builtin::LocalInvocationId => "local_invocation_id",
            Builtin::LocalInvocationIndex => "local_invocation_index",
            Builtin::WorkgroupId => "workgroup_id",
            Builtin::PrimitiveIndex => "primitive_index",
            Builtin::ClipDistances => "clip_distances",
            Builtin::SubgroupSize => "subgroup_size",
            Builtin::SubgroupInvocationId => "subgroup_invocation_id",
        }
    }

    /// The WGSL type.
    pub fn ty(self) -> Type {
        match self {
            Builtin::Position | Builtin::PixelIndex => Type::Vector(Scalar::Float, 4),
            Builtin::FrontFacing | Builtin::FaceSign => Type::BOOL,
            Builtin::FragDepth | Builtin::ClipDistances => Type::FLOAT,
            Builtin::GlobalInvocationId | Builtin::LocalInvocationId | Builtin::WorkgroupId => {
                Type::Vector(Scalar::Uint, 3)
            }
            _ => Type::UINT,
        }
    }
}

/// One scalar or vector of the interface.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Leaf {
    /// The HLSL name of the parameter or field, with its index in an array or a matrix.
    pub name: String,
    pub semantic: String,
    pub slot: Slot,
    pub ty: Type,
    /// The arguments of `@interpolate`.
    pub interpolation: Option<&'static str>,
    /// A position with `@invariant`.
    pub invariant: bool,
}

/// How a parameter or a result is made of leaves.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tree {
    Leaf(Leaf),
    /// The fields of a struct or the elements of an array.
    Parts(Vec<Tree>),
    /// The rows of a matrix, or its columns.
    Lines(bool, Vec<Tree>),
}

/// What carries the parameters and the result of the entry point.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Interface {
    /// For each parameter, where its value comes from and where it goes.
    pub params: Vec<(Option<Tree>, Option<Tree>)>,
    pub ret: Option<Tree>,
    /// The locations that the host gives to values between the stages. Another stage can
    /// have the ones that this stage does not have.
    pub given: Vec<u32>,
}

/// A parameter or field with what its declaration says about the interface.
#[derive(Debug, Clone)]
pub(crate) struct Value<'a> {
    pub name: &'a str,
    pub ty: &'a Type,
    pub semantic: Option<&'a str>,
    pub column_major: bool,
    pub interpolation: Option<&'static str>,
    pub precise: bool,
    /// Some code can read it.
    pub is_read: bool,
}

/// A semantic without its index, and the index.
#[derive(Debug, Clone)]
struct Semantic {
    base: String,
    index: u64,
    /// The source gives the index.
    numbered: bool,
}

impl Semantic {
    fn new(text: &str) -> Semantic {
        let text = without_centroid(text).unwrap_or(text);
        let base = text.trim_end_matches(|c: char| c.is_ascii_digit());
        let index = &text[base.len()..];
        Semantic {
            base: base.to_string(),
            index: index.parse::<u32>().unwrap_or(0).into(),
            numbered: !index.is_empty(),
        }
    }

    /// This one, and moves on to the next index.
    fn next(&mut self) -> Semantic {
        let this = self.clone();
        self.index += 1;
        self.numbered = true;
        this
    }
}

/// The semantic before the suffix `_centroid`, which stands for the modifier `centroid`.
pub(crate) fn without_centroid(semantic: &str) -> Option<&str> {
    let (name, suffix) = semantic.split_at_checked(semantic.len().checked_sub(9)?)?;
    suffix.eq_ignore_ascii_case("_centroid").then_some(name)
}

/// Finds what carries the values of an entry point.
pub(crate) struct Mapper<'a> {
    pub structs: &'a [StructDef],
    pub stage: Stage,
    /// The rules of Direct3D 9: `VPOS`, `VFACE` and `POSITION` are system values.
    pub legacy: bool,
    /// The locations that the host gives to semantics.
    pub locations: &'a [(String, u32)],
    /// The fields, by struct, that some code can read.
    reads: HashSet<(usize, usize)>,
    /// The clip distances so far.
    clip_distances: u8,
    /// Where the entry point is, for the problems.
    span: Span,
    /// Why a value cannot be translated.
    pub problems: Vec<Diagnostic>,
    pub warnings: Vec<String>,
}

impl Mapper<'_> {
    /// The parts of an input, or of an output.
    pub fn tree(&mut self, value: &Value<'_>, output: bool) -> Tree {
        let mut semantic = value.semantic.map(Semantic::new);
        self.value(value, semantic.as_mut(), output)
    }

    fn value(&mut self, v: &Value<'_>, semantic: Option<&mut Semantic>, output: bool) -> Tree {
        if let Type::Struct(s) = v.ty {
            let fields = &self.structs[*s].fields;
            let mut outer = semantic;
            let parts = fields.iter().enumerate().map(|(i, f)| {
                let field = Value {
                    name: &f.name,
                    ty: &f.ty,
                    semantic: f.semantic.as_deref(),
                    column_major: f.column_major,
                    interpolation: f.interpolation.or(v.interpolation),
                    precise: f.precise || v.precise,
                    is_read: v.is_read && self.reads.contains(&(*s, i)),
                };
                // The semantic of the variable replaces the ones of its fields.
                match &mut outer {
                    Some(outer) => self.value(&field, Some(outer), output),
                    None => self.tree(&field, output),
                }
            });
            return Tree::Parts(parts.collect());
        }
        let Some(semantic) = semantic else {
            let message = format!("`{}` of the entry point has no semantic", v.name);
            self.problems.push(Diagnostic::error(self.span, message));
            return Tree::Parts(Vec::new());
        };
        let mut lines = |count: u32, ty: &Type| -> Vec<Tree> {
            let part = |i: u32| {
                let name = format!("{}_{i}", v.name);
                let part = Value {
                    name: &name,
                    ty,
                    ..v.clone()
                };
                self.value(&part, Some(&mut *semantic), output)
            };
            (0..count).map(part).collect()
        };
        match v.ty {
            Type::Array(element, len) => Tree::Parts(lines(*len, element)),
            Type::Matrix { scalar, .. } => {
                let (count, size) = crate::lower::layout::lines(v.ty, v.column_major);
                let line = Type::vector(*scalar, size);
                Tree::Lines(v.column_major, lines(u32::from(count), &line))
            }
            _ => Tree::Leaf(self.leaf(v, semantic.next(), output)),
        }
    }

    fn leaf(&mut self, v: &Value<'_>, semantic: Semantic, output: bool) -> Leaf {
        let text = match semantic.numbered {
            true => format!("{}{}", semantic.base, semantic.index),
            false => semantic.base.clone(),
        };
        let slot = match self.slot(&semantic, v, output) {
            Ok(Slot::ClipDistances(first)) => {
                self.clip_distances += v.ty.size().unwrap_or(1);
                Slot::ClipDistances(first)
            }
            Ok(slot) => slot,
            Err(problem) if problem == NO_EQUIVALENT && !output && !v.is_read => Slot::Unused,
            Err(problem) => {
                let message = format!("`{}` with the semantic {text} {problem}", v.name);
                self.problems.push(match problem == NO_EQUIVALENT {
                    true => Diagnostic::unsupported(self.span, message),
                    false => Diagnostic::error(self.span, message),
                });
                Slot::Dropped
            }
        };
        if slot == Slot::Dropped && self.problems.is_empty() {
            self.warnings.push(format!(
                "`{}` is dropped: WebGPU draws every point 1 pixel wide",
                v.name
            ));
        }
        let located = matches!(slot, Slot::Location(_));
        // A vertex attribute and a color target are not interpolated.
        let varies = located && output == (self.stage == Stage::Vertex);
        let whole = v.ty.scalar() != Some(Scalar::Float);
        Leaf {
            name: v.name.to_string(),
            semantic: text,
            invariant: output && v.precise && slot == Slot::Builtin(Builtin::Position),
            slot,
            ty: v.ty.clone(),
            interpolation: match v.interpolation {
                _ if !varies => None,
                _ if whole => Some("flat"),
                given => given,
            },
        }
    }

    /// What carries the value `v`, or why nothing does.
    fn slot(&self, semantic: &Semantic, v: &Value<'_>, output: bool) -> Result<Slot, String> {
        let base = semantic.base.to_ascii_uppercase();
        let size = v.ty.size();
        let number = v.ty.scalar().is_some_and(|s| s != Scalar::Float);
        let expect = |ok: bool, what: &str| match ok {
            true => Ok(()),
            false => Err(format!("must be {what}")),
        };
        let builtin = match (self.stage, output, base.as_str()) {
            (Stage::Vertex, false, "SV_VERTEXID") => Some(Builtin::VertexIndex),
            (Stage::Vertex, false, "SV_INSTANCEID") => Some(Builtin::InstanceIndex),
            (Stage::Vertex, true, "SV_POSITION") => Some(Builtin::Position),
            (Stage::Vertex, true, "POSITION") if self.legacy => {
                (semantic.index == 0).then_some(Builtin::Position)
            }
            (Stage::Vertex, true, "PSIZE") if self.legacy => return Ok(Slot::Dropped),
            (Stage::Fragment, false, "PSIZE") if self.legacy => {
                return Err(NO_EQUIVALENT.to_string());
            }
            (Stage::Fragment, false, "SV_POSITION") => Some(Builtin::Position),
            (Stage::Fragment, false, "POSITION") if self.legacy => Some(Builtin::Position),
            (Stage::Fragment, false, "VPOS") if self.legacy => Some(Builtin::PixelIndex),
            (Stage::Fragment, false, "VFACE") if self.legacy => Some(Builtin::FaceSign),
            (Stage::Fragment, false, "SV_ISFRONTFACE") if self.legacy => Some(Builtin::FaceSign),
            (Stage::Fragment, false, "SV_ISFRONTFACE") => Some(Builtin::FrontFacing),
            (Stage::Fragment, false, "SV_SAMPLEINDEX") => Some(Builtin::SampleIndex),
            (Stage::Fragment, false, "SV_PRIMITIVEID") => Some(Builtin::PrimitiveIndex),
            (Stage::Fragment, _, "SV_COVERAGE") => Some(Builtin::SampleMask),
            (
                Stage::Fragment,
                true,
                "DEPTH" | "SV_DEPTH" | "SV_DEPTHGREATEREQUAL" | "SV_DEPTHLESSEQUAL",
            ) => Some(Builtin::FragDepth),
            (Stage::Compute, false, "SV_DISPATCHTHREADID") => Some(Builtin::GlobalInvocationId),
            (Stage::Compute, false, "SV_GROUPTHREADID") => Some(Builtin::LocalInvocationId),
            (Stage::Compute, false, "SV_GROUPINDEX") => Some(Builtin::LocalInvocationIndex),
            (Stage::Compute, false, "SV_GROUPID") => Some(Builtin::WorkgroupId),
            _ => None,
        };
        if let Some(builtin) = builtin {
            let given = builtin.ty().size().unwrap_or(1);
            match builtin {
                Builtin::Position if output => expect(size == Some(4), "a float4")?,
                Builtin::FragDepth => {}
                Builtin::FrontFacing
                | Builtin::FaceSign
                | Builtin::LocalInvocationIndex
                | Builtin::PrimitiveIndex
                | Builtin::SampleIndex
                | Builtin::SampleMask => expect(size == Some(1), "a scalar")?,
                Builtin::VertexIndex | Builtin::InstanceIndex => {
                    expect(size == Some(1) && number, "a uint")?;
                }
                _ => expect(size.is_some_and(|n| n <= given), "a shorter vector")?,
            }
            return Ok(Slot::Builtin(builtin));
        }
        if (self.stage, output, base.as_str()) == (Stage::Vertex, true, "SV_CLIPDISTANCE") {
            expect(!number, "a float")?;
            let first = self.clip_distances;
            return match first + size.unwrap_or(1) {
                0..=8 => Ok(Slot::ClipDistances(first)),
                _ => Err("is too much: there are 8 clip distances".to_string()),
            };
        }
        let direction = if output { "output" } else { "input" };
        let stage = self.stage.hlsl_name();
        let no_value = || match SYSTEM_VALUES.contains(&base.as_str()) {
            true => format!("is not an {direction} of a {stage} shader"),
            false => NO_EQUIVALENT.to_string(),
        };
        let given = self.locations.iter().find(|(name, _)| {
            let name = Semantic::new(name);
            name.base.eq_ignore_ascii_case(&base) && name.index == semantic.index
        });
        if self.stage == Stage::Compute {
            return Err(format!("is not an {direction} of a compute shader"));
        }
        if self.stage == Stage::Fragment && output {
            return match base.as_str() {
                "COLOR" | "SV_TARGET" if semantic.index < 8 => {
                    Ok(Slot::Location(Some(semantic.index as u32)))
                }
                "COLOR" | "SV_TARGET" => Err("does not exist; the last one is 7".to_string()),
                _ if base.starts_with("SV_") => Err(no_value()),
                _ if self.legacy => Ok(Slot::Location(None)),
                _ => Err("is not an output of a pixel shader".to_string()),
            };
        }
        if let Some((_, location)) = given {
            return Ok(Slot::Location(Some(*location)));
        }
        if self.stage == Stage::Vertex && !output {
            // Vertex attributes take the locations in order, whatever their names are.
            return match base.as_str() {
                "SV_VIEWID" | "SV_STARTVERTEXLOCATION" | "SV_STARTINSTANCELOCATION" => {
                    Err(NO_EQUIVALENT.to_string())
                }
                _ => Ok(Slot::Location(None)),
            };
        }
        match base.as_str() {
            // Direct3D 9 connects the stages by the names, and the later ones by the order.
            "TEXCOORD" if self.legacy => Ok(Slot::Location(u32::try_from(semantic.index).ok())),
            "COLOR" if self.legacy => Ok(Slot::Location(u32::try_from(semantic.index + 8).ok())),
            "SV_INSTANCEID" | "SV_VERTEXID" => Ok(Slot::Location(None)),
            "SV_CLIPDISTANCE" => Err(NO_EQUIVALENT.to_string()),
            _ if base.starts_with("SV_") => Err(no_value()),
            _ => Ok(Slot::Location(None)),
        }
    }
}

/// Finds what carries the values of the entry point of `module`.
pub(crate) fn resolve(
    module: &Module,
    stage: Stage,
    legacy: bool,
    locations: &[(String, u32)],
) -> (Interface, Vec<Diagnostic>, Vec<String>) {
    let f = &module.functions[module.entry];
    let mut mapper = Mapper {
        structs: &module.structs,
        stage,
        legacy,
        locations,
        reads: read_fields(module),
        clip_distances: 0,
        span: f.span,
        problems: Vec::new(),
        warnings: Vec::new(),
    };
    let ret = Value {
        name: "result",
        ty: &f.ret,
        semantic: f.ret_semantic.as_deref(),
        column_major: f.ret_column_major,
        interpolation: None,
        precise: f.ret_precise,
        is_read: true,
    };
    let mut read = HashSet::new();
    read_locals(&f.body, &mut read);
    let params = f.params.iter().map(|p| {
        let local = &f.locals[p.local];
        let value = Value {
            name: &local.name,
            ty: &local.ty,
            semantic: p.semantic.as_deref(),
            column_major: p.column_major,
            interpolation: p.interpolation,
            precise: p.precise,
            is_read: p.dir == ParamDir::InOut || read.contains(&p.local),
        };
        (value, p.dir)
    });
    let params: Vec<(Value<'_>, ParamDir)> = params.collect();
    let mut interface = Interface {
        params: params
            .iter()
            .map(|(value, dir)| {
                let input = (*dir != ParamDir::Out).then(|| mapper.tree(value, false));
                let output = (*dir != ParamDir::In).then(|| mapper.tree(value, true));
                (input, output)
            })
            .collect(),
        ret: None,
        given: locations.iter().map(|(_, location)| *location).collect(),
    };
    if f.ret != Type::Void {
        let before = mapper.problems.len();
        interface.ret = Some(mapper.tree(&ret, true));
        for problem in &mut mapper.problems[before..] {
            let message = problem.message.replacen("`result`", "the return value", 1);
            problem.message = message;
        }
    }
    let (mut inputs, mut outputs) = (Vec::new(), Vec::new());
    for (input, output) in &mut interface.params {
        input.iter_mut().for_each(|t| t.leaves_mut(&mut inputs));
        output.iter_mut().for_each(|t| t.leaves_mut(&mut outputs));
    }
    interface
        .ret
        .iter_mut()
        .for_each(|t| t.leaves_mut(&mut outputs));
    for leaves in [inputs, outputs] {
        mapper.warnings.extend(share_locations(leaves, locations));
    }
    let outputs = interface.params.iter().filter_map(|(_, o)| o.as_ref());
    let mut position = false;
    for tree in outputs.chain(&interface.ret) {
        tree.leaves(&mut |l| position |= l.slot == Slot::Builtin(Builtin::Position));
    }
    if stage == Stage::Vertex && !position {
        mapper.problems.push(if legacy {
            let message = "a vertex shader must write a float4 with the semantic POSITION";
            Diagnostic::error(f.span, message)
        } else {
            let message = "a vertex shader must write a float4 with the semantic SV_Position; \
                           one without it feeds a hull or geometry shader, which WebGPU does \
                           not have";
            Diagnostic::unsupported(f.span, message)
        });
    }
    (interface, mapper.problems, mapper.warnings)
}

/// Leaves one of the values with the same location there, and answers a warning for each
/// other one. A location of the host comes first, and `TEXCOORD8` before `COLOR0`: a stage
/// that has both then agrees with the other one.
fn share_locations(mut leaves: Vec<&mut Leaf>, locations: &[(String, u32)]) -> Vec<String> {
    let given = |leaf: &Leaf| {
        let semantic = Semantic::new(&leaf.semantic);
        locations.iter().any(|(name, _)| {
            let name = Semantic::new(name);
            name.base.eq_ignore_ascii_case(&semantic.base) && name.index == semantic.index
        })
    };
    leaves.sort_by_key(|leaf| {
        let color = leaf.semantic.to_ascii_uppercase().starts_with("COLOR");
        (!given(leaf), color)
    });
    let mut owners: HashMap<u32, String> = HashMap::new();
    let mut warnings = Vec::new();
    for leaf in leaves {
        let Slot::Location(Some(location)) = leaf.slot else {
            continue;
        };
        let owner = owners
            .entry(location)
            .or_insert_with(|| leaf.semantic.clone());
        if *owner != leaf.semantic {
            warnings.push(format!(
                "`{}` takes a free location, because `{owner}` has location {location}; a stage \
                 without `{owner}` needs `Options::locations` to agree",
                leaf.semantic
            ));
            leaf.slot = Slot::Location(None);
        }
    }
    warnings
}

/// The fields that some code can read, by struct. A struct that goes to memory of the
/// host, to other threads or out of the entry point has all its fields read there.
fn read_fields(module: &Module) -> HashSet<(usize, usize)> {
    let mut reads = HashSet::new();
    let mut whole = vec![module.functions[module.entry].ret.clone()];
    let entry = &module.functions[module.entry];
    let outputs = entry.params.iter().filter(|p| p.dir != ParamDir::In);
    whole.extend(outputs.map(|p| entry.locals[p.local].ty.clone()));
    let shared = |g: &&Global| matches!(g.space, Space::Resource | Space::Workgroup);
    whole.extend(module.globals.iter().filter(shared).map(|g| g.ty.clone()));
    let mut read = |e: &Expr| {
        if let ExprKind::Field(x, i) = &e.kind
            && let Type::Struct(s) = x.ty
        {
            reads.insert((s, *i));
        }
    };
    for f in &module.functions {
        visit_block(&f.body, &mut read, &mut |_| {});
    }
    while let Some(ty) = whole.pop() {
        match ty {
            Type::Struct(s) => {
                for (i, field) in module.structs[s].fields.iter().enumerate() {
                    reads.insert((s, i));
                    whole.push(field.ty.clone());
                }
            }
            // `Store` can write a struct of any type to a buffer of bytes.
            Type::Resource(r)
                if matches!(
                    *r,
                    Resource::Buffer {
                        kind: BufferKind::Bytes,
                        ..
                    }
                ) =>
            {
                whole.extend((0..module.structs.len()).map(Type::Struct));
            }
            Type::Array(..) | Type::Resource(_) => whole.extend(ty.element()),
            _ => {}
        }
    }
    reads
}

impl Tree {
    fn leaves_mut<'a>(&'a mut self, out: &mut Vec<&'a mut Leaf>) {
        match self {
            Tree::Leaf(leaf) => out.push(leaf),
            Tree::Parts(parts) | Tree::Lines(_, parts) => {
                parts.iter_mut().for_each(|part| part.leaves_mut(out));
            }
        }
    }

    /// Calls `f` on every leaf.
    pub fn leaves(&self, f: &mut dyn FnMut(&Leaf)) {
        match self {
            Tree::Leaf(leaf) => f(leaf),
            Tree::Parts(parts) | Tree::Lines(_, parts) => {
                parts.iter().for_each(|part| part.leaves(f));
            }
        }
    }
}
