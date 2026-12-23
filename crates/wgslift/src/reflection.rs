//! What a host needs to run the translated module: its bindings, the layout of its
//! buffers and its interface.

use std::fmt;

/// The bindings and entry-point interface of a translated module.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
#[non_exhaustive]
pub struct Reflection {
    /// The WGSL name of the entry point. It differs from `Options::entry_point` when
    /// that name is a WGSL keyword or collides with a generated name.
    pub entry_point: String,
    /// Every buffer, texture and sampler that the entry point uses, by group and
    /// binding.
    pub bindings: Vec<Binding>,
    /// The entry-point inputs that the HLSL declares. The WGSL can have more builtins,
    /// for the wave functions.
    pub inputs: Vec<IoBinding>,
    /// The entry-point outputs.
    pub outputs: Vec<IoBinding>,
    /// The `numthreads` of a compute shader.
    pub workgroup_size: Option<[u32; 3]>,
    /// The WebGPU features that the device needs.
    pub features: Vec<Feature>,
    /// The WebGPU limits that the device needs, where the default is not enough.
    pub limits: Vec<RequiredLimit>,
}

/// An optional feature of WebGPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
#[non_exhaustive]
pub enum Feature {
    /// `primitive-index`, for `SV_PrimitiveID`.
    PrimitiveIndex,
    /// `clip-distances`, for `SV_ClipDistance`.
    ClipDistances,
    /// `subgroups`, for the wave and quad functions.
    Subgroups,
    /// `texture-formats-tier1`, for storage textures of more formats.
    TextureFormatsTier1,
    /// `texture-formats-tier2`, for storage textures that are read and written.
    TextureFormatsTier2,
    /// `bgra8unorm-storage`
    #[cfg_attr(feature = "serde", serde(rename = "bgra8unorm-storage"))]
    Bgra8UnormStorage,
}

impl Feature {
    /// The WebGPU name.
    pub fn name(self) -> &'static str {
        match self {
            Feature::PrimitiveIndex => "primitive-index",
            Feature::ClipDistances => "clip-distances",
            Feature::Subgroups => "subgroups",
            Feature::TextureFormatsTier1 => "texture-formats-tier1",
            Feature::TextureFormatsTier2 => "texture-formats-tier2",
            Feature::Bgra8UnormStorage => "bgra8unorm-storage",
        }
    }
}

/// A limit of WebGPU and the value that a module needs.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct RequiredLimit {
    /// The WebGPU name, such as `maxStorageBuffersPerShaderStage`.
    pub name: String,
    /// The least value.
    pub value: u32,
}

/// One WGSL resource variable.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
#[non_exhaustive]
pub struct Binding {
    /// The HLSL name. `$Globals` is the buffer of the uniforms outside a `cbuffer`. A
    /// Direct3D 9 sampler gives a texture and a sampler with the same name.
    pub name: String,
    /// The index of this element, for an array of resources. Each element is a binding.
    pub array_index: Option<u32>,
    /// The WGSL `@group`.
    pub group: u32,
    /// The WGSL `@binding`.
    pub binding: u32,
    /// The slot of its HLSL `register(...)`, for a host that maps Direct3D slots.
    pub register: Option<Register>,
    /// What to bind.
    pub kind: BindingKind,
}

/// The slot that a `register(...)` names, such as `t3` or `s1, space2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Register {
    /// The register type: `b`, `t`, `s`, `u`, or `c` and `i` for Direct3D 9.
    pub class: char,
    /// The number of the register.
    pub index: u32,
    /// The register space.
    pub space: u32,
}

impl fmt::Display for Register {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.class, self.index)?;
        match self.space {
            0 => Ok(()),
            space => write!(f, ", space{space}"),
        }
    }
}

/// The kinds of resource variables.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "serde",
    serde(
        tag = "type",
        rename_all = "kebab-case",
        rename_all_fields = "camelCase"
    )
)]
#[non_exhaustive]
pub enum BindingKind {
    /// A uniform buffer.
    UniformBuffer {
        /// The size in bytes, a multiple of 16.
        size: u32,
        /// The HLSL variables in the buffer.
        members: Vec<Member>,
    },
    /// A storage buffer: an array of elements up to the end of the binding.
    StorageBuffer {
        /// The shader can write it.
        writable: bool,
        /// The bytes from one element to the next.
        stride: u32,
        /// One element.
        element: Layout,
    },
    /// A texture that the shader reads.
    Texture {
        /// The dimension of the view.
        dimension: TextureDimension,
        /// What its texels give.
        sample_type: SampleType,
        /// It has more than one sample per texel.
        multisampled: bool,
    },
    /// A texture that the shader writes: an `RWTexture`.
    StorageTexture {
        /// The dimension of the view.
        dimension: TextureDimension,
        /// The format of the view. HLSL does not name it, so without an attribute or an
        /// option it is the one that holds the type of a texel exactly.
        format: TextureFormat,
        /// What the shader does with it.
        access: StorageAccess,
    },
    /// The hidden counter of the buffer with the same name, for `Append`, `Consume` and
    /// `IncrementCounter`: a storage buffer that holds one `atomic<u32>`.
    Counter,
    /// A sampler.
    Sampler {
        /// What the shader needs of it.
        sampler_type: SamplerType,
    },
}

/// A format of a storage texture, as WebGPU names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
#[non_exhaustive]
#[allow(missing_docs)]
pub enum TextureFormat {
    R8Unorm,
    R8Snorm,
    R8Uint,
    R8Sint,
    R16Unorm,
    R16Snorm,
    R16Uint,
    R16Sint,
    R16Float,
    Rg8Unorm,
    Rg8Snorm,
    Rg8Uint,
    Rg8Sint,
    R32Uint,
    R32Sint,
    R32Float,
    Rg16Unorm,
    Rg16Snorm,
    Rg16Uint,
    Rg16Sint,
    Rg16Float,
    Rgba8Unorm,
    Rgba8Snorm,
    Rgba8Uint,
    Rgba8Sint,
    Bgra8Unorm,
    Rgb10a2Uint,
    Rgb10a2Unorm,
    Rg11b10Ufloat,
    Rg32Uint,
    Rg32Sint,
    Rg32Float,
    Rgba16Unorm,
    Rgba16Snorm,
    Rgba16Uint,
    Rgba16Sint,
    Rgba16Float,
    Rgba32Uint,
    Rgba32Sint,
    Rgba32Float,
}

impl TextureFormat {
    /// Every format with its WGSL name.
    const NAMES: [(TextureFormat, &'static str); 40] = [
        (TextureFormat::R8Unorm, "r8unorm"),
        (TextureFormat::R8Snorm, "r8snorm"),
        (TextureFormat::R8Uint, "r8uint"),
        (TextureFormat::R8Sint, "r8sint"),
        (TextureFormat::R16Unorm, "r16unorm"),
        (TextureFormat::R16Snorm, "r16snorm"),
        (TextureFormat::R16Uint, "r16uint"),
        (TextureFormat::R16Sint, "r16sint"),
        (TextureFormat::R16Float, "r16float"),
        (TextureFormat::Rg8Unorm, "rg8unorm"),
        (TextureFormat::Rg8Snorm, "rg8snorm"),
        (TextureFormat::Rg8Uint, "rg8uint"),
        (TextureFormat::Rg8Sint, "rg8sint"),
        (TextureFormat::R32Uint, "r32uint"),
        (TextureFormat::R32Sint, "r32sint"),
        (TextureFormat::R32Float, "r32float"),
        (TextureFormat::Rg16Unorm, "rg16unorm"),
        (TextureFormat::Rg16Snorm, "rg16snorm"),
        (TextureFormat::Rg16Uint, "rg16uint"),
        (TextureFormat::Rg16Sint, "rg16sint"),
        (TextureFormat::Rg16Float, "rg16float"),
        (TextureFormat::Rgba8Unorm, "rgba8unorm"),
        (TextureFormat::Rgba8Snorm, "rgba8snorm"),
        (TextureFormat::Rgba8Uint, "rgba8uint"),
        (TextureFormat::Rgba8Sint, "rgba8sint"),
        (TextureFormat::Bgra8Unorm, "bgra8unorm"),
        (TextureFormat::Rgb10a2Uint, "rgb10a2uint"),
        (TextureFormat::Rgb10a2Unorm, "rgb10a2unorm"),
        (TextureFormat::Rg11b10Ufloat, "rg11b10ufloat"),
        (TextureFormat::Rg32Uint, "rg32uint"),
        (TextureFormat::Rg32Sint, "rg32sint"),
        (TextureFormat::Rg32Float, "rg32float"),
        (TextureFormat::Rgba16Unorm, "rgba16unorm"),
        (TextureFormat::Rgba16Snorm, "rgba16snorm"),
        (TextureFormat::Rgba16Uint, "rgba16uint"),
        (TextureFormat::Rgba16Sint, "rgba16sint"),
        (TextureFormat::Rgba16Float, "rgba16float"),
        (TextureFormat::Rgba32Uint, "rgba32uint"),
        (TextureFormat::Rgba32Sint, "rgba32sint"),
        (TextureFormat::Rgba32Float, "rgba32float"),
    ];

    /// The WGSL name, for example `rgba8unorm`.
    pub fn name(self) -> &'static str {
        let mut names = TextureFormat::NAMES.iter();
        names.find(|(f, _)| *f == self).map_or("", |(_, name)| name)
    }

    /// The format with this WGSL name.
    pub fn from_name(name: &str) -> Option<TextureFormat> {
        let mut names = TextureFormat::NAMES.iter();
        names.find(|(_, n)| *n == name).map(|(f, _)| *f)
    }
}

/// What a shader does with a storage texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum StorageAccess {
    /// It only reads.
    #[cfg_attr(feature = "serde", serde(rename = "read-only"))]
    Read,
    /// It only writes.
    #[cfg_attr(feature = "serde", serde(rename = "write-only"))]
    Write,
    /// It reads and writes. WebGPU has this for the formats `r32float`, `r32sint` and
    /// `r32uint`, and for some others with the feature `texture-formats-tier2`.
    #[cfg_attr(feature = "serde", serde(rename = "read-write"))]
    ReadWrite,
}

impl StorageAccess {
    /// The WGSL name.
    pub fn name(self) -> &'static str {
        match self {
            StorageAccess::Read => "read",
            StorageAccess::Write => "write",
            StorageAccess::ReadWrite => "read_write",
        }
    }
}

/// The dimension of a texture view, as WebGPU names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum TextureDimension {
    /// `texture_1d`
    #[cfg_attr(feature = "serde", serde(rename = "1d"))]
    D1,
    /// `texture_2d`
    #[cfg_attr(feature = "serde", serde(rename = "2d"))]
    D2,
    /// `texture_2d_array`
    #[cfg_attr(feature = "serde", serde(rename = "2d-array"))]
    D2Array,
    /// `texture_3d`
    #[cfg_attr(feature = "serde", serde(rename = "3d"))]
    D3,
    /// `texture_cube`
    #[cfg_attr(feature = "serde", serde(rename = "cube"))]
    Cube,
    /// `texture_cube_array`
    #[cfg_attr(feature = "serde", serde(rename = "cube-array"))]
    CubeArray,
}

/// What a texture gives when the shader reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
#[non_exhaustive]
pub enum SampleType {
    /// Floats, through a sampler that can filter them.
    Float,
    /// Floats that the shader only loads, so any float format works.
    UnfilterableFloat,
    /// `i32` values.
    Sint,
    /// `u32` values.
    Uint,
    /// Depth values: a `texture_depth_*`.
    Depth,
}

/// What a sampler does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
#[non_exhaustive]
pub enum SamplerType {
    /// It can filter.
    Filtering,
    /// It takes the nearest texel: the shader uses it with a depth texture or a texture of
    /// integers, which WebGPU cannot filter.
    NonFiltering,
    /// It compares: a `sampler_comparison`.
    Comparison,
}

/// One HLSL variable in a buffer, or one field of a struct.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
#[non_exhaustive]
pub struct Member {
    /// The HLSL name.
    pub name: String,
    /// The offset in bytes from the start of the buffer or the struct.
    pub offset: u32,
    /// The slot of its `register(...)`, such as `c4`, for a variable outside a struct.
    pub register: Option<Register>,
    /// The initial value in the source, as bytes in this layout. No Direct3D compiler
    /// applies it: the host writes it to the buffer if it wants it.
    pub default: Option<Vec<u8>>,
    /// How its value lies in memory.
    pub layout: Layout,
}

/// How a value lies in memory.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct Layout {
    /// The bytes that it takes. The next value can start after them.
    pub size: u32,
    /// Its shape.
    #[cfg_attr(feature = "serde", serde(flatten))]
    pub ty: LayoutType,
}

/// The shape of a value in memory.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "serde",
    serde(
        tag = "type",
        rename_all = "kebab-case",
        rename_all_fields = "camelCase"
    )
)]
#[non_exhaustive]
pub enum LayoutType {
    /// Up to 4 components next to each other.
    Vector {
        /// The component type.
        scalar: ScalarType,
        /// The number of components; 1 for a scalar.
        components: u8,
    },
    /// A matrix, one row or one column after the other.
    Matrix {
        /// The component type.
        scalar: ScalarType,
        /// The number of HLSL rows.
        rows: u8,
        /// The number of HLSL columns.
        columns: u8,
        /// The bytes from the start of one row, or column, to the next.
        stride: u32,
        /// The memory holds one HLSL column after the other.
        column_major: bool,
    },
    /// An array.
    Array {
        /// The number of elements.
        len: u32,
        /// The bytes from the start of one element to the next.
        stride: u32,
        /// One element.
        element: Box<Layout>,
    },
    /// A struct.
    Struct {
        /// The HLSL name.
        name: String,
        /// Its fields.
        members: Vec<Member>,
    },
}

/// A component type. Every component takes 4 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum ScalarType {
    /// A `u32` that is 0 for false and not 0 for true.
    Bool,
    /// `i32`
    Int,
    /// `u32`
    Uint,
    /// `f32`
    Float,
}

/// One input or output of the entry point.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
#[non_exhaustive]
pub struct IoBinding {
    /// The HLSL name of the parameter or field.
    pub name: String,
    /// The HLSL semantic, for example `TEXCOORD0` or `COLOR0`.
    pub semantic: String,
    /// The WGSL `@location`, for a user-defined value.
    pub location: Option<u32>,
    /// The WGSL `@builtin`, for example `position`.
    pub builtin: Option<String>,
    /// The arguments of the WGSL `@interpolate`. The vertex output and the pixel input
    /// at one location need the same.
    pub interpolation: Option<String>,
    /// The WGSL type.
    pub wgsl_type: String,
}
