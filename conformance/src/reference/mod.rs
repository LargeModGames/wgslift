//! The reference side: Direct3D compilers and devices.

mod compile;
mod constants9;
mod d3d11;
mod d3d12;
mod d3d9;
mod reflect;

use std::ffi::CString;

use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::Error;

use crate::case::{Case, Dim, Format, Reference, Vertex};
use crate::compare::Tensor;
use crate::gpu::corners;
use crate::report::Failure;

use reflect::Input;

/// A Direct3D device that runs many cases.
pub trait Device {
    fn run(&mut self, case: &Case) -> Result<Vec<Tensor>, Failure>;
}

/// Creates the device of a reference on the GPU, or on WARP.
pub fn create(reference: Reference, warp: bool) -> Result<Box<dyn Device>, String> {
    let device: Result<Box<dyn Device>, Error> = match reference {
        Reference::D3d9 => d3d9::D3d9::new(warp).map(|d| Box::new(d) as _),
        Reference::D3d11 => d3d11::D3d11::new(warp).map(|d| Box::new(d) as _),
        Reference::D3d12 => return d3d12::D3d12::new(warp).map(|d| Box::new(d) as _),
    };
    device.map_err(|e| format!("no {reference:?} device: {e}"))
}

/// The `windows` functions return a created object through an `Option`.
fn created<T>(object: Option<T>) -> Result<T, Error> {
    object.ok_or_else(Error::empty)
}

/// The generated vertex shader for `vs_5_0` and `vs_6_x`: a full-screen triangle
/// that writes the inputs of the pixel shader in their order.
fn vertex_shader(inputs: &[Input], case: &Case) -> String {
    let mut fields = String::new();
    let mut stores = String::new();
    let mut position = false;
    for (i, input) in inputs.iter().enumerate() {
        if input.semantic.eq_ignore_ascii_case("SV_Position") {
            fields += "float4 position : SV_Position;\n";
            position = true;
            continue;
        }
        if input.semantic.to_ascii_uppercase().starts_with("SV_") {
            continue;
        }
        let (scalar, flat) = match input.scalar {
            crate::case::Scalar::F32 => ("float", ""),
            crate::case::Scalar::I32 => ("int", "nointerpolation "),
            _ => ("uint", "nointerpolation "),
        };
        let semantic = format!("{}{}", input.semantic, input.index);
        let size = input.size as usize;
        let rows = corners(case.input(&semantic)).map(|corner| {
            let parts: Vec<String> = corner[..size].iter().map(|c| format!("{c:?}")).collect();
            format!("{{{}}}", parts.join(", "))
        });
        fields += &format!("{flat}{scalar}{size} v{i} : {semantic};\n");
        stores += &format!(
            "static const float{size} c{i}[3] = {{{}}};\nresult.v{i} = ({scalar}{size})c{i}[id];\n",
            rows.join(", ")
        );
    }
    if !position {
        fields += "float4 position : SV_Position;\n";
    }
    format!(
        "struct Result {{\n{fields}}};
Result main(uint id : SV_VertexID) {{
float2 uv = float2((id << 1) & 2, id & 2);
Result result;
result.position = float4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.5, 1.0);
{stores}return result;
}}
"
    )
}

/// The vertex buffer for each attribute that the vertex shader reads: the semantic and its
/// index, the format, the stride and the bytes.
fn attributes(vertex: &Vertex, inputs: &[Input]) -> Result<Vec<Attribute>, String> {
    let own = |i: &&Input| !i.semantic.to_ascii_uppercase().starts_with("SV_");
    inputs
        .iter()
        .filter(own)
        .map(|i| {
            let data = vertex.attribute(&format!("{}{}", i.semantic, i.index))?;
            let size = data.element.len() as u32;
            Ok(Attribute {
                semantic: CString::new(i.semantic.as_str()).map_err(|e| e.to_string())?,
                index: i.index,
                format: d3d11::typed_format(data.element[0], size),
                stride: size * 4,
                bytes: data.words.iter().flat_map(|w| w.to_le_bytes()).collect(),
            })
        })
        .collect()
}

struct Attribute {
    semantic: CString,
    index: u32,
    format: DXGI_FORMAT,
    stride: u32,
    bytes: Vec<u8>,
}

/// Checks a texture dimension against the declaration in the shader.
fn check_dimension(name: &str, case: Dim, shader: Dim) -> Result<(), Failure> {
    if case == shader {
        return Ok(());
    }
    Err(Failure::execution(format!(
        "texture `{name}` is {case:?} in the case and {shader:?} in the shader"
    )))
}

fn dxgi_format(format: Format) -> DXGI_FORMAT {
    use windows::Win32::Graphics::Dxgi::Common as dxgi;
    match format {
        Format::Rgba8 => dxgi::DXGI_FORMAT_R8G8B8A8_UNORM,
        Format::Rgba16f => dxgi::DXGI_FORMAT_R16G16B16A16_FLOAT,
        Format::Rgba32f => dxgi::DXGI_FORMAT_R32G32B32A32_FLOAT,
        Format::Rg32f => dxgi::DXGI_FORMAT_R32G32_FLOAT,
        Format::R32f | Format::Depth32f => dxgi::DXGI_FORMAT_R32_FLOAT,
        Format::Rgba32u => dxgi::DXGI_FORMAT_R32G32B32A32_UINT,
        Format::Rgba32i => dxgi::DXGI_FORMAT_R32G32B32A32_SINT,
        Format::R32u => dxgi::DXGI_FORMAT_R32_UINT,
        Format::R32i => dxgi::DXGI_FORMAT_R32_SINT,
    }
}
