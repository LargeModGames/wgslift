//! The interface of the entry point: what each HLSL semantic is in WGSL.

use crate::Stage;
use crate::ir::{Module, ParamDir, StructDef};
use crate::types::{Scalar, Type};

/// What carries a value into or out of the entry point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    /// A `@builtin`.
    Builtin(Builtin),
    /// A `@location`: this one, or the next free one.
    Location(Option<u32>),
    /// Nothing: WebGPU has no such output, and the shader means the same without it.
    Dropped,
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
            Builtin::SubgroupSize => "subgroup_size",
            Builtin::SubgroupInvocationId => "subgroup_invocation_id",
        }
    }

    /// The WGSL type.
    pub fn ty(self) -> Type {
        match self {
            Builtin::Position | Builtin::PixelIndex => Type::Vector(Scalar::Float, 4),
            Builtin::FrontFacing | Builtin::FaceSign => Type::BOOL,
            Builtin::FragDepth => Type::FLOAT,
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
}

/// A parameter or field with what its declaration says about the interface.
#[derive(Debug, Clone)]
pub(crate) struct Value<'a> {
    pub name: &'a str,
    pub ty: &'a Type,
    pub semantic: Option<&'a str>,
    pub column_major: bool,
    pub interpolation: Option<&'static str>,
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

/// Finds what carries the values of an entry point.
pub(crate) struct Mapper<'a> {
    pub structs: &'a [StructDef],
    pub stage: Stage,
    /// The rules of Direct3D 9: `VPOS`, `VFACE` and `POSITION` are system values.
    pub legacy: bool,
    /// The vertex shader writes `SV_Position`, so `POSITION` is a plain value.
    pub has_position: bool,
    /// The locations that the host gives to semantics.
    pub locations: &'a [(String, u32)],
    /// Why a value cannot be translated.
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
}

impl Mapper<'_> {
    /// A value with this type and semantic holds an `SV_Position`.
    fn writes_position(&self, ty: &Type, semantic: Option<&str>) -> bool {
        match (semantic, ty) {
            (Some(s), _) => s.to_ascii_uppercase().starts_with("SV_POSITION"),
            (None, Type::Struct(s)) => {
                let mut fields = self.structs[*s].fields.iter();
                fields.any(|f| self.writes_position(&f.ty, f.semantic.as_deref()))
            }
            _ => false,
        }
    }

    /// The parts of an input, or of an output.
    pub fn tree(&mut self, value: &Value<'_>, output: bool) -> Tree {
        let mut semantic = value.semantic.map(Semantic::new);
        self.value(value, semantic.as_mut(), output)
    }

    fn value(&mut self, v: &Value<'_>, semantic: Option<&mut Semantic>, output: bool) -> Tree {
        if let Type::Struct(s) = v.ty {
            let fields = &self.structs[*s].fields;
            let mut outer = semantic;
            let parts = fields.iter().map(|f| {
                let field = Value {
                    name: &f.name,
                    ty: &f.ty,
                    semantic: f.semantic.as_deref(),
                    column_major: f.column_major,
                    interpolation: f.interpolation.or(v.interpolation),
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
            self.problems.push(message);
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
        let slot = self.slot(&semantic, v, output).unwrap_or_else(|problem| {
            let message = format!("`{}` with the semantic {text} {problem}", v.name);
            self.problems.push(message);
            Slot::Dropped
        });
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
            (Stage::Vertex, true, "POSITION") if self.legacy || !self.has_position => {
                (semantic.index == 0).then_some(Builtin::Position)
            }
            (Stage::Vertex, true, "PSIZE") => return Ok(Slot::Dropped),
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
        let text = format!("{base}{}", semantic.index);
        let given = self.locations.iter().find(|(name, _)| {
            let name = Semantic::new(name);
            name.base.eq_ignore_ascii_case(&base) && name.index == semantic.index
        });
        if self.stage == Stage::Compute {
            return Err("does not exist in a compute shader".to_string());
        }
        if self.stage == Stage::Fragment && output {
            return match base.as_str() {
                "COLOR" | "SV_TARGET" if semantic.index < 8 => {
                    Ok(Slot::Location(Some(semantic.index as u32)))
                }
                "COLOR" | "SV_TARGET" => Err("does not exist; the last one is 7".to_string()),
                "SV_STENCILREF" => Err("has no equivalent in WebGPU".to_string()),
                _ if base.starts_with("SV_") => Err("is not supported".to_string()),
                _ if self.legacy => Ok(Slot::Location(None)),
                _ => Err(format!("is not an output of a pixel shader: {text}")),
            };
        }
        if let Some((_, location)) = given {
            return Ok(Slot::Location(Some(*location)));
        }
        if self.stage == Stage::Vertex && !output {
            // Vertex attributes take the locations in order, whatever their names are.
            return match base.as_str() {
                "SV_VIEWID" | "SV_STARTVERTEXLOCATION" | "SV_STARTINSTANCELOCATION" => {
                    Err("has no equivalent in WebGPU".to_string())
                }
                _ => Ok(Slot::Location(None)),
            };
        }
        match base.as_str() {
            "TEXCOORD" => Ok(Slot::Location(u32::try_from(semantic.index).ok())),
            "COLOR" => Ok(Slot::Location(u32::try_from(semantic.index + 8).ok())),
            "SV_INSTANCEID" | "SV_VERTEXID" => Ok(Slot::Location(None)),
            "SV_CLIPDISTANCE" => Err("is not supported yet".to_string()),
            _ if base.starts_with("SV_") => Err("has no equivalent in WebGPU".to_string()),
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
) -> (Interface, Vec<String>, Vec<String>) {
    let f = &module.functions[module.entry];
    let mut mapper = Mapper {
        structs: &module.structs,
        stage,
        legacy,
        has_position: false,
        locations,
        problems: Vec::new(),
        warnings: Vec::new(),
    };
    let ret = Value {
        name: "result",
        ty: &f.ret,
        semantic: f.ret_semantic.as_deref(),
        column_major: f.ret_column_major,
        interpolation: None,
    };
    let params = f.params.iter().map(|p| {
        let local = &f.locals[p.local];
        let value = Value {
            name: &local.name,
            ty: &local.ty,
            semantic: p.semantic.as_deref(),
            column_major: p.column_major,
            interpolation: p.interpolation,
        };
        (value, p.dir)
    });
    let params: Vec<(Value<'_>, ParamDir)> = params.collect();
    let outputs = params.iter().filter(|(_, dir)| *dir != ParamDir::In);
    let mut outputs = outputs.map(|(value, _)| value).chain([&ret]);
    mapper.has_position = outputs.any(|v| mapper.writes_position(v.ty, v.semantic));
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
    };
    if f.ret != Type::Void {
        let before = mapper.problems.len();
        interface.ret = Some(mapper.tree(&ret, true));
        for problem in &mut mapper.problems[before..] {
            *problem = problem.replacen("`result`", "the return value", 1);
        }
    }
    let outputs = interface.params.iter().filter_map(|(_, o)| o.as_ref());
    let mut position = false;
    for tree in outputs.chain(&interface.ret) {
        tree.leaves(&mut |l| position |= l.slot == Slot::Builtin(Builtin::Position));
    }
    if stage == Stage::Vertex && !position {
        let name = if legacy { "POSITION" } else { "SV_Position" };
        let message = format!("a vertex shader must write a float4 with the semantic {name}");
        mapper.problems.push(message);
    }
    (interface, mapper.problems, mapper.warnings)
}

impl Tree {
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
