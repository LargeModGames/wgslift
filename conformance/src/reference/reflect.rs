//! The reflection of shader model 4 and later, from FXC and from DXC.

use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_SHADER_BUFFER_DESC, D3D12_SHADER_DESC, D3D12_SHADER_INPUT_BIND_DESC,
    D3D12_SHADER_TYPE_DESC, D3D12_SHADER_VARIABLE_DESC, D3D12_SIGNATURE_PARAMETER_DESC,
    ID3D12ShaderReflection, ID3D12ShaderReflectionType,
};
use windows::core::{Error, PCSTR};

use crate::case::{Dim, Scalar};
use crate::layout::Leaf;

/// What a shader binds and passes on.
#[derive(Debug, Default)]
pub struct Reflection {
    pub constants: Vec<ConstantBuffer>,
    pub resources: Vec<Resource>,
    pub inputs: Vec<Input>,
    /// The type and the component mask of each `SV_Target`.
    pub targets: Vec<(u32, Scalar, u32)>,
}

#[derive(Debug)]
pub struct ConstantBuffer {
    pub slot: u32,
    pub space: u32,
    pub size: u32,
    pub leaves: Vec<Leaf>,
}

#[derive(Debug, PartialEq)]
pub struct Resource {
    pub name: String,
    pub slot: u32,
    pub space: u32,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Texture(Dim),
    RwTexture(Dim),
    Sampler,
    Buffer(View),
    RwBuffer(View),
}

/// How a shader reads a buffer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum View {
    Structured { stride: u32 },
    Raw,
    Typed { scalar: Scalar, channels: u32 },
}

#[derive(Debug)]
pub struct Input {
    pub semantic: String,
    pub index: u32,
    pub scalar: Scalar,
    pub size: u32,
}

fn text(name: PCSTR) -> String {
    if name.is_null() {
        return String::new();
    }
    // SAFETY: the reflection returns zero-terminated names that it owns.
    unsafe { name.to_string() }.unwrap_or_default()
}

fn fail(error: Error) -> String {
    format!("the reflection failed: {error}")
}

fn found<T>(object: Option<T>) -> Result<T, String> {
    object.ok_or("the reflection has a gap".to_string())
}

fn component(ty: D3D_REGISTER_COMPONENT_TYPE) -> Scalar {
    match ty {
        D3D_REGISTER_COMPONENT_SINT32 => Scalar::I32,
        D3D_REGISTER_COMPONENT_UINT32 => Scalar::U32,
        _ => Scalar::F32,
    }
}

impl Reflection {
    /// Adds what the vertex shader binds. Both stages share the registers.
    pub fn add_stage(&mut self, other: Reflection) {
        for buffer in other.constants {
            let same = |b: &&mut ConstantBuffer| (b.slot, b.space) == (buffer.slot, buffer.space);
            match self.constants.iter_mut().find(same) {
                Some(known) => {
                    for (a, b) in known.leaves.iter_mut().zip(&buffer.leaves) {
                        a.used |= b.used;
                    }
                }
                None => self.constants.push(buffer),
            }
        }
        for resource in other.resources {
            if !self.resources.contains(&resource) {
                self.resources.push(resource);
            }
        }
    }

    pub fn read(from: &ID3D12ShaderReflection) -> Result<Reflection, String> {
        let mut result = Reflection::default();
        // SAFETY: every descriptor is a local that the call fills.
        unsafe {
            let mut shader = D3D12_SHADER_DESC::default();
            from.GetDesc(&mut shader).map_err(fail)?;
            for i in 0..shader.BoundResources {
                let mut bind = D3D12_SHADER_INPUT_BIND_DESC::default();
                from.GetResourceBindingDesc(i, &mut bind).map_err(fail)?;
                let name = text(bind.Name);
                let buffers = bind.Type == D3D_SIT_CBUFFER;
                if bind.BindCount == 0 || bind.BindCount > 1 && buffers {
                    return Err(format!("`{name}` is an array of resources"));
                }
                if buffers {
                    result.constants.push(constant_buffer(from, &name, &bind)?);
                    continue;
                }
                let kind = kind(&bind).ok_or(format!("the kind of `{name}` is not supported"))?;
                for i in 0..bind.BindCount {
                    result.resources.push(Resource {
                        kind,
                        slot: bind.BindPoint + i,
                        space: bind.Space,
                        name: match bind.BindCount {
                            1 => name.clone(),
                            _ => format!("{name}[{i}]"),
                        },
                    });
                }
            }
            let mut inputs = Vec::new();
            for i in 0..shader.InputParameters {
                let mut input = D3D12_SIGNATURE_PARAMETER_DESC::default();
                from.GetInputParameterDesc(i, &mut input).map_err(fail)?;
                inputs.push(input);
            }
            inputs.sort_by_key(|i| (i.Register, i.Mask.trailing_zeros()));
            result.inputs = inputs
                .iter()
                .map(|i| Input {
                    semantic: text(i.SemanticName),
                    index: i.SemanticIndex,
                    scalar: component(i.ComponentType),
                    size: i.Mask.count_ones(),
                })
                .collect();
            for i in 0..shader.OutputParameters {
                let mut output = D3D12_SIGNATURE_PARAMETER_DESC::default();
                from.GetOutputParameterDesc(i, &mut output).map_err(fail)?;
                if text(output.SemanticName).eq_ignore_ascii_case("SV_Target") {
                    let scalar = component(output.ComponentType);
                    result
                        .targets
                        .push((output.SemanticIndex, scalar, u32::from(output.Mask)));
                }
            }
        }
        Ok(result)
    }

    /// The type and mask of a render target.
    pub fn target(&self, index: u32) -> (Scalar, u32) {
        self.targets
            .iter()
            .find(|t| t.0 == index)
            .map_or((Scalar::F32, 0b1111), |t| (t.1, t.2))
    }
}

fn kind(bind: &D3D12_SHADER_INPUT_BIND_DESC) -> Option<Kind> {
    let typed = || {
        let scalar = match bind.ReturnType {
            D3D_RETURN_TYPE_SINT => Scalar::I32,
            D3D_RETURN_TYPE_UINT => Scalar::U32,
            D3D_RETURN_TYPE_FLOAT => Scalar::F32,
            _ => return None,
        };
        let channels = ((bind.uFlags >> 2) & 3) + 1;
        Some(View::Typed { scalar, channels })
    };
    let stride = bind.NumSamples;
    Some(match bind.Type {
        D3D_SIT_SAMPLER => Kind::Sampler,
        D3D_SIT_STRUCTURED => Kind::Buffer(View::Structured { stride }),
        D3D_SIT_BYTEADDRESS => Kind::Buffer(View::Raw),
        D3D_SIT_UAV_RWSTRUCTURED => Kind::RwBuffer(View::Structured { stride }),
        D3D_SIT_UAV_RWBYTEADDRESS => Kind::RwBuffer(View::Raw),
        D3D_SIT_UAV_RWTYPED if bind.Dimension == D3D_SRV_DIMENSION_BUFFER => {
            Kind::RwBuffer(typed()?)
        }
        D3D_SIT_UAV_RWTYPED => Kind::RwTexture(dimension(bind)?),
        D3D_SIT_TEXTURE if bind.Dimension == D3D_SRV_DIMENSION_BUFFER => Kind::Buffer(typed()?),
        D3D_SIT_TEXTURE => Kind::Texture(dimension(bind)?),
        _ => return None,
    })
}

fn dimension(bind: &D3D12_SHADER_INPUT_BIND_DESC) -> Option<Dim> {
    Some(match bind.Dimension {
        D3D_SRV_DIMENSION_TEXTURE1D => Dim::D1,
        D3D_SRV_DIMENSION_TEXTURE2D => Dim::D2,
        D3D_SRV_DIMENSION_TEXTURE2DARRAY => Dim::D2Array,
        D3D_SRV_DIMENSION_TEXTURE3D => Dim::D3,
        D3D_SRV_DIMENSION_TEXTURECUBE => Dim::Cube,
        _ => return None,
    })
}

unsafe fn constant_buffer(
    from: &ID3D12ShaderReflection,
    name: &str,
    bind: &D3D12_SHADER_INPUT_BIND_DESC,
) -> Result<ConstantBuffer, String> {
    // SAFETY: every descriptor is a local that the call fills, and the reflection
    // owns the buffers, variables and types.
    unsafe {
        let buffer = found(from.GetConstantBufferByName(bind.Name))?;
        let mut desc = D3D12_SHADER_BUFFER_DESC::default();
        buffer.GetDesc(&mut desc).map_err(fail)?;
        let mut leaves = Vec::new();
        for i in 0..desc.Variables {
            let variable = found(buffer.GetVariableByIndex(i))?;
            let mut var = D3D12_SHADER_VARIABLE_DESC::default();
            variable.GetDesc(&mut var).map_err(fail)?;
            let ty = found(variable.GetType())?;
            let used = var.uFlags & D3D_SVF_USED.0 as u32 != 0;
            flatten(&ty, &text(var.Name), var.StartOffset, used, &mut leaves)
                .map_err(|e| format!("in `{name}`: {e}"))?;
        }
        Ok(ConstantBuffer {
            slot: bind.BindPoint,
            space: bind.Space,
            size: desc.Size.next_multiple_of(16),
            leaves,
        })
    }
}

/// Adds the leaves of a type at `offset`. Returns the size without the padding
/// after the last register.
unsafe fn flatten(
    ty: &ID3D12ShaderReflectionType,
    path: &str,
    offset: u32,
    used: bool,
    leaves: &mut Vec<Leaf>,
) -> Result<u32, String> {
    let mut desc = D3D12_SHADER_TYPE_DESC::default();
    // SAFETY: as in `constant_buffer`.
    unsafe { ty.GetDesc(&mut desc) }.map_err(fail)?;
    let count = desc.Elements.max(1);
    if desc.Class == D3D_SVC_STRUCT {
        let mut stride = 0;
        let mut size = 0;
        for i in 0..count {
            let path = match desc.Elements {
                0 => path.to_string(),
                _ => format!("{path}[{i}]"),
            };
            size = 0;
            for m in 0..desc.Members {
                // SAFETY: as in `constant_buffer`.
                unsafe {
                    let member = found(ty.GetMemberTypeByIndex(m))?;
                    let mut place = D3D12_SHADER_TYPE_DESC::default();
                    member.GetDesc(&mut place).map_err(fail)?;
                    let path = format!("{path}.{}", text(ty.GetMemberTypeName(m)));
                    let at = offset + i * stride + place.Offset;
                    let member_size = flatten(&member, &path, at, used, leaves)?;
                    size = size.max(place.Offset + member_size);
                }
            }
            stride = size.next_multiple_of(16);
        }
        return Ok((count - 1) * stride + size);
    }
    let scalar = match desc.Type {
        D3D_SVT_FLOAT | D3D_SVT_MIN16FLOAT => Scalar::F32,
        D3D_SVT_INT | D3D_SVT_MIN16INT => Scalar::I32,
        D3D_SVT_UINT | D3D_SVT_MIN16UINT => Scalar::U32,
        D3D_SVT_BOOL => Scalar::Bool,
        _ => return Err(format!("the type of `{path}` is not supported")),
    };
    let column_major = desc.Class == D3D_SVC_MATRIX_COLUMNS;
    let (vectors, lanes) = if column_major {
        (desc.Columns, desc.Rows)
    } else {
        (desc.Rows, desc.Columns)
    };
    let array_stride = vectors * 16;
    leaves.push(Leaf {
        path: path.to_string(),
        offset,
        scalar,
        rows: desc.Rows,
        columns: desc.Columns,
        count,
        array_stride,
        vector_stride: 16,
        column_major,
        used,
        end: u32::MAX,
    });
    Ok((count - 1) * array_stride + (vectors - 1) * 16 + lanes * 4)
}
