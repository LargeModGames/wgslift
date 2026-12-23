//! One test case: an HLSL shader with every input it reads.
//!
//! A case holds concrete data, so a fuzzer can build one in Rust, and a pool can
//! send it to a worker process as JSON.

use serde::{Deserialize, Serialize};

/// The type of one 32-bit word in a buffer, a uniform or a render target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scalar {
    F32,
    I32,
    U32,
    Bool,
}

impl Scalar {
    /// The bits of `value`, a word of type `self`, converted to the type `to`.
    pub fn convert(self, bits: u32, to: Scalar) -> u32 {
        match (self, to) {
            (a, b) if a == b => bits,
            (Scalar::F32, Scalar::I32) => (f32::from_bits(bits) as i32).cast_unsigned(),
            (Scalar::F32, Scalar::U32) => f32::from_bits(bits) as u32,
            (Scalar::F32, Scalar::Bool) => u32::from(f32::from_bits(bits) != 0.0),
            (Scalar::I32, Scalar::F32) => (bits.cast_signed() as f32).to_bits(),
            (Scalar::U32 | Scalar::Bool, Scalar::F32) => (bits as f32).to_bits(),
            (Scalar::I32 | Scalar::U32, Scalar::Bool) => u32::from(bits != 0),
            _ => bits,
        }
    }

    /// The value of `bits` as text, with the bits for a float that text can hide.
    pub fn show(self, bits: u32) -> String {
        match self {
            Scalar::F32 => {
                let value = f32::from_bits(bits);
                if value.is_nan() {
                    format!("nan(0x{bits:08x})")
                } else {
                    format!("{value:?}")
                }
            }
            Scalar::I32 => bits.cast_signed().to_string(),
            Scalar::U32 | Scalar::Bool => bits.to_string(),
        }
    }
}

/// The stage of the entry point and how large it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    Compute {
        groups: [u32; 3],
    },
    /// A full-screen triangle into `targets` RGBA32F render targets.
    Pixel {
        width: u32,
        height: u32,
        targets: u32,
    },
}

/// Which HLSL the shader is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dialect {
    D3d9,
    Modern,
}

/// A compiler and API whose output counts as correct.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Reference {
    /// FXC `ps_3_0` on a Direct3D 9 device.
    D3d9,
    /// FXC `*_5_0` on Direct3D 11.
    D3d11,
    /// DXC `*_6_x` on Direct3D 12.
    D3d12,
}

/// The value of one uniform, by the name in the HLSL source. A path such as
/// `light.color` or `lights[1].color` names a struct field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Uniform {
    pub name: String,
    pub scalar: Scalar,
    /// One word for each component; a matrix row by row, an array element by element.
    pub words: Vec<u32>,
}

/// The initial content of one buffer, by the name in the HLSL source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Buffer {
    pub name: String,
    /// The type of each word of one element.
    pub element: Vec<Scalar>,
    pub words: Vec<u32>,
    /// The content after the dispatch is compared.
    pub output: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dim {
    D1,
    D2,
    D3,
    Cube,
    D2Array,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    Rgba8,
    Rgba16f,
    Rgba32f,
    Rg32f,
    R32f,
    Rgba32u,
    Rgba32i,
    R32u,
    R32i,
    /// Values from 0 to 1, for comparison sampling.
    Depth32f,
}

/// What the texels of a texture hold. Every generator depends on the mip level, so
/// a sample of the wrong level shows.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Content {
    /// Seeded random values from 0 to 1.
    Noise(u64),
    /// Seeded random values between two bounds.
    Range(u64, f32, f32),
    /// The normalized position in x, y and z, and the mip level in w.
    Gradient,
    /// Alternate 0.25 and 0.75 texels.
    Checker,
    /// The list of special floats, one per component.
    Special,
    /// One value in every texel.
    Solid([f32; 4]),
}

/// One texture, by the name in the HLSL source. For a Direct3D 9 `sampler2D`, the
/// name of the sampler.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Texture {
    pub name: String,
    pub dim: Dim,
    /// Width, height, and depth or layers.
    pub size: [u32; 3],
    pub mips: u32,
    pub format: Format,
    pub content: Content,
    /// The shader writes it, and the content after the dispatch is compared.
    pub output: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Address {
    Wrap,
    Clamp,
    Mirror,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Compare {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

/// One sampler state, by the name in the HLSL source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sampler {
    pub name: String,
    pub linear: bool,
    pub address: Address,
    pub compare: Option<Compare>,
}

/// One component of a pixel shader input over the target.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Ramp {
    Const(f32),
    /// From the left edge to the right edge.
    U(f32, f32),
    /// From the top edge to the bottom edge.
    V(f32, f32),
}

impl Ramp {
    /// The value at a position, where (0, 0) is the top left of the target and
    /// (1, 1) the bottom right.
    pub fn at(self, u: f32, v: f32) -> f32 {
        match self {
            Ramp::Const(c) => c,
            Ramp::U(a, b) => a + (b - a) * u,
            Ramp::V(a, b) => a + (b - a) * v,
        }
    }
}

/// The value of one pixel shader input, by semantic, such as `TEXCOORD1`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Input {
    pub semantic: String,
    pub value: [Ramp; 4],
}

/// What a pixel shader input has when the case does not name it: the position in
/// `xy`, 0 in `z` and 1 in `w`.
pub const DEFAULT_INPUT: [Ramp; 4] = [
    Ramp::U(0.0, 1.0),
    Ramp::V(0.0, 1.0),
    Ramp::Const(0.0),
    Ramp::Const(1.0),
];

/// How NaN compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum NanRule {
    /// NaN equals NaN, whatever the payload.
    #[default]
    Equal,
    /// The payload must be equal too.
    Bits,
    /// An element where one side is NaN is not compared.
    Ignore,
}

/// How far two floats may be apart. A float passes when one of the limits accepts
/// it. Integers must always be equal.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Tolerance {
    pub ulp: Option<u32>,
    pub abs: Option<f32>,
    pub rel: Option<f32>,
    pub nan: NanRule,
}

impl Tolerance {
    /// Every bit must be equal, the sign of zero included.
    pub const EXACT: Tolerance = Tolerance {
        ulp: None,
        abs: None,
        rel: None,
        nan: NanRule::Equal,
    };

    pub fn ulp(ulp: u32) -> Tolerance {
        Tolerance {
            ulp: Some(ulp),
            ..Tolerance::EXACT
        }
    }
}

/// The vertex shader of a pixel shader case, from the same HLSL. It draws a list of
/// triangles in place of the full-screen triangle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Vertex {
    pub entry: String,
    pub vertices: u32,
    pub instances: u32,
    /// The vertex buffers by semantic, such as `POSITION0`, with one element per vertex.
    pub attributes: Vec<Buffer>,
}

impl Vertex {
    /// The buffer of the attribute with this semantic. `POSITION` is `POSITION0`.
    pub fn attribute(&self, semantic: &str) -> Result<&Buffer, String> {
        let index = match semantic.ends_with(|c: char| c.is_ascii_digit()) {
            true => "",
            false => "0",
        };
        let semantic = format!("{semantic}{index}");
        self.attributes
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(&semantic))
            .ok_or(format!("the case has no attribute `{semantic}`"))
    }
}

/// Hand-written WGSL that runs in place of wgslift's output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wgsl {
    pub text: String,
    pub entry: String,
}

/// One HLSL shader and everything it needs to run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Case {
    pub name: String,
    pub hlsl: String,
    pub wgsl: Option<Wgsl>,
    pub stage: Stage,
    pub entry: String,
    pub vertex: Option<Vertex>,
    pub dialect: Dialect,
    /// The `-HV` value for DXC.
    pub hlsl_version: String,
    /// The `x` of the shader model 6.x for DXC.
    pub model: u32,
    pub references: Vec<Reference>,
    pub defines: Vec<(String, String)>,
    /// Switches for FXC: `ieee`, `od`, `o3`, `strict`.
    pub fxc: Vec<String>,
    /// More arguments for DXC.
    pub dxc: Vec<String>,
    pub uniforms: Vec<Uniform>,
    pub buffers: Vec<Buffer>,
    pub textures: Vec<Texture>,
    pub samplers: Vec<Sampler>,
    pub inputs: Vec<Input>,
    pub tolerance: Tolerance,
    /// The tolerance of one output, by the name of the buffer or `target0`.
    pub tolerances: Vec<(String, Tolerance)>,
    /// The loop budget that wgslift puts into the shader.
    pub loop_limit: u32,
}

impl Case {
    fn new(name: &str, hlsl: &str, stage: Stage, dialect: Dialect) -> Case {
        Case {
            name: name.to_string(),
            hlsl: hlsl.to_string(),
            wgsl: None,
            stage,
            entry: "main".to_string(),
            vertex: None,
            dialect,
            hlsl_version: "2021".to_string(),
            model: 0,
            references: match dialect {
                Dialect::D3d9 => vec![Reference::D3d9],
                Dialect::Modern => vec![Reference::D3d11, Reference::D3d12],
            },
            defines: Vec::new(),
            fxc: Vec::new(),
            dxc: Vec::new(),
            uniforms: Vec::new(),
            buffers: Vec::new(),
            textures: Vec::new(),
            samplers: Vec::new(),
            inputs: Vec::new(),
            tolerance: Tolerance::EXACT,
            tolerances: Vec::new(),
            loop_limit: 1 << 16,
        }
    }

    /// A pixel shader case with one render target.
    pub fn pixel(name: &str, hlsl: &str, dialect: Dialect, width: u32, height: u32) -> Case {
        let stage = Stage::Pixel {
            width,
            height,
            targets: 1,
        };
        Case::new(name, hlsl, stage, dialect)
    }

    /// A compute shader case.
    pub fn compute(name: &str, hlsl: &str, groups: [u32; 3]) -> Case {
        Case::new(name, hlsl, Stage::Compute { groups }, Dialect::Modern)
    }

    pub fn uniform(mut self, name: &str, values: &[f32]) -> Case {
        self.uniforms.push(Uniform {
            name: name.to_string(),
            scalar: Scalar::F32,
            words: values.iter().map(|v| v.to_bits()).collect(),
        });
        self
    }

    pub fn buffer(mut self, name: &str, element: &[Scalar], words: Vec<u32>) -> Case {
        self.buffers.push(Buffer {
            name: name.to_string(),
            element: element.to_vec(),
            words,
            output: false,
        });
        self
    }

    /// A buffer that the shader writes and the runner compares.
    pub fn output(mut self, name: &str, element: &[Scalar], words: Vec<u32>) -> Case {
        self = self.buffer(name, element, words);
        if let Some(buffer) = self.buffers.last_mut() {
            buffer.output = true;
        }
        self
    }

    pub fn tolerance(mut self, tolerance: Tolerance) -> Case {
        self.tolerance = tolerance;
        self
    }

    /// The tolerance of the output `name`.
    pub fn tolerance_of(&self, name: &str) -> Tolerance {
        self.tolerances
            .iter()
            .find(|(n, _)| n == name)
            .map_or(self.tolerance, |(_, t)| *t)
    }

    /// The value of the pixel shader input `semantic`. `NORMAL` is `NORMAL0`.
    pub fn input(&self, semantic: &str) -> [Ramp; 4] {
        let full = |name: &str| {
            let numbered = name.ends_with(|c: char| c.is_ascii_digit());
            name.to_ascii_uppercase() + if numbered { "" } else { "0" }
        };
        self.inputs
            .iter()
            .find(|i| full(&i.semantic) == full(semantic))
            .map_or(DEFAULT_INPUT, |i| i.value)
    }

    /// This case with the vertex shader as its entry point.
    pub fn with_vertex_entry(&self, vertex: &Vertex) -> Case {
        Case {
            entry: vertex.entry.clone(),
            ..self.clone()
        }
    }

    pub fn find_buffer(&self, name: &str) -> Result<&Buffer, String> {
        self.buffers
            .iter()
            .find(|b| b.name == name)
            .ok_or(format!("the case has no buffer `{name}`"))
    }

    pub fn find_texture(&self, name: &str) -> Result<&Texture, String> {
        self.textures
            .iter()
            .find(|t| t.name == name)
            .ok_or(format!("the case has no texture `{name}`"))
    }

    /// The sampler `name`; linear with clamp when the case does not name it.
    pub fn find_sampler(&self, name: &str) -> Sampler {
        let default = || Sampler {
            name: name.to_string(),
            linear: true,
            address: Address::Clamp,
            compare: None,
        };
        self.samplers
            .iter()
            .find(|s| s.name == name)
            .cloned()
            .unwrap_or_else(default)
    }

    /// Checks sizes that a GPU cannot finish or hold.
    pub fn validate(&self) -> Result<(), String> {
        match self.stage {
            Stage::Compute { groups } => {
                let total: u64 = groups.iter().map(|&g| u64::from(g)).product();
                if total == 0 || total > 4096 {
                    return Err(format!("{total} thread groups; the limit is 1 to 4096"));
                }
            }
            Stage::Pixel {
                width,
                height,
                targets,
            } => {
                if !(1..=2048).contains(&width) || !(1..=2048).contains(&height) {
                    return Err("a target side must be 1 to 2048 pixels".to_string());
                }
                if !(1..=4).contains(&targets) {
                    return Err("a case has 1 to 4 targets".to_string());
                }
            }
        }
        if let Some(vertex) = &self.vertex {
            if !matches!(self.stage, Stage::Pixel { .. }) || self.wgsl.is_some() {
                return Err("only a pixel shader in HLSL can have a vertex shader".to_string());
            }
            if self.references.contains(&Reference::D3d9) {
                return Err("a Direct3D 9 case cannot have a vertex shader yet".to_string());
            }
            if !(1..=4096).contains(&vertex.vertices) || !(1..=256).contains(&vertex.instances) {
                return Err("the draw is empty or too large".to_string());
            }
            for a in &vertex.attributes {
                if a.words.len() < a.element.len() * vertex.vertices as usize {
                    return Err(format!("`{}` has too few vertices", a.name));
                }
            }
        }
        if self.references.is_empty() {
            return Err("the case has no reference".to_string());
        }
        let attributes = self.vertex.iter().flat_map(|v| &v.attributes);
        for b in self.buffers.iter().chain(attributes) {
            if b.words.is_empty() || b.element.is_empty() || b.words.len() % b.element.len() != 0 {
                return Err(format!("`{}` does not hold whole elements", b.name));
            }
        }
        for t in &self.textures {
            let largest = t.size.into_iter().max().unwrap_or(0);
            if t.size.contains(&0) || largest > 2048 || t.mips == 0 || t.mips > 32 {
                return Err(format!("`{}` has a wrong size", t.name));
            }
            if t.mips > 1 && largest >> (t.mips - 1) == 0 {
                return Err(format!("`{}` has too many mip levels", t.name));
            }
            let fixed = t.mips > 1 || t.dim == Dim::Cube || t.format == Format::Depth32f;
            if t.output && (fixed || matches!(self.stage, Stage::Pixel { .. })) {
                return Err(format!(
                    "`{}` cannot be written: only a compute shader writes, and only a color texture with one level",
                    t.name
                ));
            }
        }
        Ok(())
    }
}
