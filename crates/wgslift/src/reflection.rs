//! What a host needs to run the translated module: bindings and interface.
//!
//! Every binding is in `Reflection::group` (`Options::group`). The uniform buffer, when there is one, is
//! binding 0; each texture and sampler pair takes the next two bindings.

use crate::types::SamplerDim;

/// The bindings and entry-point interface of a translated module.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct Reflection {
    /// The WGSL name of the `@fragment` function. It differs from
    /// `Options::entry_point` when that name is a WGSL keyword or collides with a
    /// generated name.
    pub entry_point: String,
    /// The bind group of the uniform buffer, the textures and the samplers.
    pub group: u32,
    /// The uniform buffer, when the shader has uniforms.
    pub uniform_buffer: Option<UniformBuffer>,
    /// The texture and sampler pairs, in binding order.
    pub textures: Vec<TextureBinding>,
    /// The entry-point inputs.
    pub inputs: Vec<IoBinding>,
    /// The entry-point outputs.
    pub outputs: Vec<IoBinding>,
}

/// The uniform buffer: one WGSL struct that holds every uniform.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct UniformBuffer {
    /// The binding number in `Reflection::group`.
    pub binding: u32,
    /// The size in bytes, a multiple of 16.
    pub size: u32,
    /// The members in offset order.
    pub members: Vec<UniformMember>,
}

/// One uniform in the uniform buffer.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct UniformMember {
    /// The HLSL name.
    pub name: String,
    /// The offset in bytes.
    pub offset: u32,
    /// The size in bytes.
    pub size: u32,
    /// The WGSL type, for example `vec4<f32>`.
    pub wgsl_type: String,
    /// For an array, the bytes from the start of one element to the next.
    pub stride: Option<u32>,
    /// For an array, its element, unnamed at offset 0; for a struct, its fields.
    /// Offsets are from the start of this value.
    pub members: Vec<UniformMember>,
    /// For a top-level uniform, the slot of its `register(...)`, such as `c4`.
    pub register: Option<String>,
}

/// One HLSL sampler, which becomes a WGSL texture and a WGSL sampler.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct TextureBinding {
    /// The HLSL name of the sampler.
    pub name: String,
    /// The texture dimension.
    pub dim: SamplerDim,
    /// The binding number of the texture in `Reflection::group`.
    pub texture_binding: u32,
    /// The binding number of the sampler in `Reflection::group`.
    pub sampler_binding: u32,
    /// The slot of its `register(...)`, such as `s1`, for a host that maps Direct3D 9
    /// sampler slots.
    pub register: Option<String>,
}

/// One input or output of the entry point.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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
    /// The WGSL type.
    pub wgsl_type: String,
}
