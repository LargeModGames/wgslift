//! FXC `*_5_0` on Direct3D 11.

use std::collections::HashMap;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{Error, Interface, PCSTR};

use crate::case::{Address, Buffer, Case, Compare, Dim, Sampler, Scalar, Stage, Texture};
use crate::compare::Tensor;
use crate::layout;
use crate::report::Failure;

use super::compile::{fxc, fxc_case, fxc_reflection};
use super::reflect::{Kind, Reflection, View};
use super::{Attribute, attributes, check_dimension, created, dxgi_format, vertex_shader};

pub struct D3d11 {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    /// The generated vertex shaders by their source.
    vertex: HashMap<String, ID3D11VertexShader>,
}

/// The slots of one shader stage.
#[derive(Default)]
struct Bindings {
    constants: Vec<(u32, Option<ID3D11Buffer>)>,
    views: Vec<(u32, Option<ID3D11ShaderResourceView>)>,
    samplers: Vec<(u32, Option<ID3D11SamplerState>)>,
    writable: Vec<(u32, Option<ID3D11UnorderedAccessView>)>,
    /// The buffers behind `writable`, by name.
    outputs: HashMap<String, ID3D11Buffer>,
    images: HashMap<String, ID3D11Resource>,
}

/// The vertex shader of a draw and what it reads.
struct Geometry<'a> {
    code: &'a [u8],
    shader: &'a ID3D11VertexShader,
    attributes: Vec<Attribute>,
    vertices: u32,
    instances: u32,
}

impl super::Device for D3d11 {
    fn run(&mut self, case: &Case) -> Result<Vec<Tensor>, Failure> {
        let result = self.execute(case);
        // SAFETY: both calls only change the state of the device.
        unsafe {
            self.context.ClearState();
            match self.device.GetDeviceRemovedReason() {
                Ok(()) => result,
                Err(e) => Err(Failure::lost(format!("device lost: {e}"))),
            }
        }
    }
}

fn failure(error: Error) -> Failure {
    Failure::execution(format!("Direct3D 11: {error}"))
}

impl D3d11 {
    pub fn new(warp: bool) -> Result<D3d11, Error> {
        let mut device = None;
        let mut context = None;
        let kind = if warp {
            D3D_DRIVER_TYPE_WARP
        } else {
            D3D_DRIVER_TYPE_HARDWARE
        };
        // SAFETY: the pointers are to locals that receive the interfaces.
        unsafe {
            D3D11CreateDevice(
                None,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        Ok(D3d11 {
            device: created(device)?,
            context: created(context)?,
            vertex: HashMap::new(),
        })
    }

    fn execute(&mut self, case: &Case) -> Result<Vec<Tensor>, Failure> {
        let profile = match case.stage {
            Stage::Compute { .. } => "cs_5_0",
            Stage::Pixel { .. } => "ps_5_0",
        };
        let code = fxc_case(case, profile)?;
        let mut reflection = Reflection::read(&fxc_reflection(&code)?)?;
        let mut vertex = None;
        if let Some(source) = &case.vertex {
            let code = fxc_case(&case.with_vertex_entry(source), "vs_5_0")?;
            let stage = Reflection::read(&fxc_reflection(&code)?)?;
            vertex = Some((source, attributes(source, &stage.inputs)?, code));
            reflection.add_stage(stage);
        }
        let bindings = self.bind(case, &reflection)?;
        match case.stage {
            Stage::Compute { groups } => self
                .dispatch(case, &code, &bindings, groups)
                .map_err(failure),
            Stage::Pixel {
                width,
                height,
                targets,
            } => {
                if !bindings.writable.is_empty() {
                    return Err(Failure::execution("a pixel shader that writes a buffer"));
                }
                let size = (width, height, targets);
                if let Some((source, attributes, vertex)) = vertex {
                    let geometry = Geometry {
                        shader: &self.create_vertex_shader(&vertex).map_err(failure)?,
                        code: &vertex,
                        attributes,
                        vertices: source.vertices,
                        instances: source.instances,
                    };
                    return self
                        .draw(&code, &geometry, &bindings, size, &reflection)
                        .map_err(failure);
                }
                let source = vertex_shader(&reflection.inputs, case);
                if !self.vertex.contains_key(&source) {
                    let code = fxc(&source, "main", "vs_5_0", &[], 0)?;
                    let shader = self.create_vertex_shader(&code).map_err(failure)?;
                    self.vertex.insert(source.clone(), shader);
                }
                let geometry = Geometry {
                    code: &[],
                    shader: &self.vertex[&source],
                    attributes: Vec::new(),
                    vertices: 3,
                    instances: 1,
                };
                self.draw(&code, &geometry, &bindings, size, &reflection)
                    .map_err(failure)
            }
        }
    }

    fn create_vertex_shader(&self, code: &[u8]) -> Result<ID3D11VertexShader, Error> {
        let mut shader = None;
        // SAFETY: the pointer is to a local that receives the interface.
        unsafe {
            self.device
                .CreateVertexShader(code, None, Some(&mut shader))?;
        }
        created(shader)
    }

    /// Sets the vertex buffers and their layout.
    fn set_attributes(&self, geometry: &Geometry<'_>) -> Result<(), Error> {
        let mut elements = Vec::new();
        for (slot, a) in (0..).zip(&geometry.attributes) {
            elements.push(D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(a.semantic.as_ptr().cast()),
                SemanticIndex: a.index,
                Format: a.format,
                InputSlot: slot,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            });
            let buffer = Some(self.buffer(&a.bytes, D3D11_BIND_VERTEX_BUFFER, 0, 0)?);
            // SAFETY: the three arrays have one element, and the context keeps the buffer.
            unsafe {
                self.context
                    .IASetVertexBuffers(slot, 1, Some(&buffer), Some(&a.stride), Some(&0));
            }
        }
        if elements.is_empty() {
            return Ok(());
        }
        let mut layout = None;
        // SAFETY: the names in `elements` live in `geometry`.
        unsafe {
            self.device
                .CreateInputLayout(&elements, geometry.code, Some(&mut layout))?;
            self.context.IASetInputLayout(layout.as_ref());
        }
        Ok(())
    }

    fn bind(&self, case: &Case, reflection: &Reflection) -> Result<Bindings, Failure> {
        let mut result = Bindings::default();
        for constants in &reflection.constants {
            let bytes = layout::write(constants.size, &constants.leaves, &case.uniforms)?;
            let buffer = self
                .buffer(&bytes, D3D11_BIND_CONSTANT_BUFFER, 0, 0)
                .map_err(failure)?;
            result.constants.push((constants.slot, Some(buffer)));
        }
        for resource in &reflection.resources {
            let (name, slot) = (&resource.name, resource.slot);
            match resource.kind {
                Kind::Sampler => {
                    let state = self.sampler(&case.find_sampler(name)).map_err(failure)?;
                    result.samplers.push((slot, Some(state)));
                }
                Kind::Texture(dim) => {
                    let texture = case.find_texture(name)?;
                    check_dimension(name, texture.dim, dim)?;
                    let view = self.texture(texture).map_err(failure)?;
                    result.views.push((slot, Some(view)));
                }
                Kind::RwTexture(dim) => {
                    let texture = case.find_texture(name)?;
                    check_dimension(name, texture.dim, dim)?;
                    let (image, view) = self.image(texture).map_err(failure)?;
                    result.writable.push((slot, Some(view)));
                    result.images.insert(name.clone(), image);
                }
                Kind::Buffer(view) => {
                    let (_, view) = self.data(case.find_buffer(name)?, view, false)?;
                    let view = view.cast().map_err(failure)?;
                    result.views.push((slot, Some(view)));
                }
                Kind::RwBuffer(view) => {
                    let (buffer, view) = self.data(case.find_buffer(name)?, view, true)?;
                    let view = view.cast().map_err(failure)?;
                    result.writable.push((slot, Some(view)));
                    result.outputs.insert(name.clone(), buffer);
                }
            }
        }
        Ok(result)
    }

    fn buffer(
        &self,
        bytes: &[u8],
        bind: D3D11_BIND_FLAG,
        misc: u32,
        stride: u32,
    ) -> Result<ID3D11Buffer, Error> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: bytes.len() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: bind.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: misc,
            StructureByteStride: stride,
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: bytes.as_ptr().cast(),
            ..Default::default()
        };
        let mut buffer = None;
        // SAFETY: the data has the size of the description.
        unsafe {
            self.device
                .CreateBuffer(&desc, Some(&data), Some(&mut buffer))?;
        }
        created(buffer)
    }

    /// Creates a case buffer and its shader resource or unordered access view.
    fn data(
        &self,
        data: &Buffer,
        view: View,
        writable: bool,
    ) -> Result<(ID3D11Buffer, ID3D11View), Failure> {
        let bytes: Vec<u8> = data.words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let (stride, format, misc) = match view {
            View::Structured { stride } => (
                stride,
                DXGI_FORMAT_UNKNOWN,
                D3D11_RESOURCE_MISC_BUFFER_STRUCTURED,
            ),
            View::Raw => (
                4,
                DXGI_FORMAT_R32_TYPELESS,
                D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS,
            ),
            View::Typed { scalar, channels } => (
                channels * 4,
                typed_format(scalar, channels),
                D3D11_RESOURCE_MISC_FLAG(0),
            ),
        };
        if !(bytes.len() as u32).is_multiple_of(stride) {
            return Err(Failure::execution(format!(
                "`{}` has {} bytes and the shader reads elements of {stride}",
                data.name,
                bytes.len()
            )));
        }
        let elements = bytes.len() as u32 / stride;
        let bind = if writable {
            D3D11_BIND_UNORDERED_ACCESS
        } else {
            D3D11_BIND_SHADER_RESOURCE
        };
        let structure = match view {
            View::Structured { stride } => stride,
            _ => 0,
        };
        let raw = view == View::Raw;
        let make = || -> Result<_, Error> {
            let buffer = self.buffer(&bytes, bind, misc.0 as u32, structure)?;
            if writable {
                let desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Buffer: D3D11_BUFFER_UAV {
                            FirstElement: 0,
                            NumElements: elements,
                            Flags: if raw {
                                D3D11_BUFFER_UAV_FLAG_RAW.0 as u32
                            } else {
                                0
                            },
                        },
                    },
                };
                let mut view = None;
                // SAFETY: the description fits the buffer.
                unsafe {
                    self.device
                        .CreateUnorderedAccessView(&buffer, Some(&desc), Some(&mut view))?;
                }
                return Ok((buffer, created(view)?.cast()?));
            }
            let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: D3D_SRV_DIMENSION_BUFFEREX,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    BufferEx: D3D11_BUFFEREX_SRV {
                        FirstElement: 0,
                        NumElements: elements,
                        Flags: if raw {
                            D3D11_BUFFEREX_SRV_FLAG_RAW.0 as u32
                        } else {
                            0
                        },
                    },
                },
            };
            let mut view = None;
            // SAFETY: the description fits the buffer.
            unsafe {
                self.device
                    .CreateShaderResourceView(&buffer, Some(&desc), Some(&mut view))?;
            }
            Ok((buffer, created(view)?.cast()?))
        };
        make().map_err(failure)
    }

    fn sampler(&self, sampler: &Sampler) -> Result<ID3D11SamplerState, Error> {
        let address = match sampler.address {
            Address::Wrap => D3D11_TEXTURE_ADDRESS_WRAP,
            Address::Clamp => D3D11_TEXTURE_ADDRESS_CLAMP,
            Address::Mirror => D3D11_TEXTURE_ADDRESS_MIRROR,
        };
        let filter = match (sampler.linear, sampler.compare.is_some()) {
            (true, false) => D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            (false, false) => D3D11_FILTER_MIN_MAG_MIP_POINT,
            (true, true) => D3D11_FILTER_COMPARISON_MIN_MAG_MIP_LINEAR,
            (false, true) => D3D11_FILTER_COMPARISON_MIN_MAG_MIP_POINT,
        };
        let desc = D3D11_SAMPLER_DESC {
            Filter: filter,
            AddressU: address,
            AddressV: address,
            AddressW: address,
            MaxAnisotropy: 1,
            ComparisonFunc: match sampler.compare {
                None => D3D11_COMPARISON_NEVER,
                Some(Compare::Less) => D3D11_COMPARISON_LESS,
                Some(Compare::LessEqual) => D3D11_COMPARISON_LESS_EQUAL,
                Some(Compare::Greater) => D3D11_COMPARISON_GREATER,
                Some(Compare::GreaterEqual) => D3D11_COMPARISON_GREATER_EQUAL,
            },
            MaxLOD: D3D11_FLOAT32_MAX,
            ..Default::default()
        };
        let mut state = None;
        // SAFETY: the pointers are to locals.
        unsafe { self.device.CreateSamplerState(&desc, Some(&mut state))? };
        created(state)
    }

    fn texture(&self, texture: &Texture) -> Result<ID3D11ShaderResourceView, Error> {
        let resource = self.create_texture(texture, D3D11_BIND_SHADER_RESOURCE)?;
        let mut view = None;
        // SAFETY: the default view fits a texture with a typed format.
        unsafe {
            self.device
                .CreateShaderResourceView(&resource, None, Some(&mut view))?;
        }
        created(view)
    }

    /// A texture that a shader writes.
    fn image(
        &self,
        texture: &Texture,
    ) -> Result<(ID3D11Resource, ID3D11UnorderedAccessView), Error> {
        let resource = self.create_texture(texture, D3D11_BIND_UNORDERED_ACCESS)?;
        let mut view = None;
        // SAFETY: the default view fits a texture with a typed format.
        unsafe {
            self.device
                .CreateUnorderedAccessView(&resource, None, Some(&mut view))?;
        }
        Ok((resource, created(view)?))
    }

    /// The texture with its content. Without a use in a shader, the CPU can read it.
    fn create_texture(
        &self,
        texture: &Texture,
        bind: D3D11_BIND_FLAG,
    ) -> Result<ID3D11Resource, Error> {
        let (usage, access) = match bind.0 {
            0 => (D3D11_USAGE_STAGING, D3D11_CPU_ACCESS_READ.0 as u32),
            _ => (D3D11_USAGE_DEFAULT, 0),
        };
        let levels = texture.levels();
        let texel = texture.format.texel_bytes();
        let data: Vec<_> = levels
            .iter()
            .map(|level| D3D11_SUBRESOURCE_DATA {
                pSysMem: level.bytes.as_ptr().cast(),
                SysMemPitch: level.size[0] * texel,
                SysMemSlicePitch: level.size[0] * level.size[1] * texel,
            })
            .collect();
        let format = dxgi_format(texture.format);
        let bind = bind.0 as u32;
        let [width, height, depth] = texture.size;
        // SAFETY: `data` has one entry for each level of each layer.
        unsafe {
            match texture.dim {
                Dim::D1 => {
                    let desc = D3D11_TEXTURE1D_DESC {
                        Width: width,
                        MipLevels: texture.mips,
                        ArraySize: 1,
                        Format: format,
                        Usage: usage,
                        BindFlags: bind,
                        CPUAccessFlags: access,
                        ..Default::default()
                    };
                    let mut out = None;
                    self.device
                        .CreateTexture1D(&desc, Some(data.as_ptr()), Some(&mut out))?;
                    created(out)?.cast()
                }
                Dim::D3 => {
                    let desc = D3D11_TEXTURE3D_DESC {
                        Width: width,
                        Height: height,
                        Depth: depth,
                        MipLevels: texture.mips,
                        Format: format,
                        Usage: usage,
                        BindFlags: bind,
                        CPUAccessFlags: access,
                        ..Default::default()
                    };
                    let mut out = None;
                    self.device
                        .CreateTexture3D(&desc, Some(data.as_ptr()), Some(&mut out))?;
                    created(out)?.cast()
                }
                Dim::D2 | Dim::Cube | Dim::D2Array => {
                    let desc = D3D11_TEXTURE2D_DESC {
                        Width: width,
                        Height: height,
                        MipLevels: texture.mips,
                        ArraySize: texture.layers(),
                        Format: format,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: usage,
                        BindFlags: bind,
                        CPUAccessFlags: access,
                        MiscFlags: if texture.dim == Dim::Cube {
                            D3D11_RESOURCE_MISC_TEXTURECUBE.0 as u32
                        } else {
                            0
                        },
                    };
                    let mut out = None;
                    self.device
                        .CreateTexture2D(&desc, Some(data.as_ptr()), Some(&mut out))?;
                    created(out)?.cast()
                }
            }
        }
    }

    fn dispatch(
        &self,
        case: &Case,
        code: &[u8],
        bindings: &Bindings,
        groups: [u32; 3],
    ) -> Result<Vec<Tensor>, Error> {
        let mut shader = None;
        // SAFETY: the views and buffers live past the calls.
        unsafe {
            self.device
                .CreateComputeShader(code, None, Some(&mut shader))?;
            let context = &self.context;
            context.CSSetShader(shader.as_ref(), None);
            for (slot, buffer) in &bindings.constants {
                context.CSSetConstantBuffers(*slot, Some(std::slice::from_ref(buffer)));
            }
            for (slot, view) in &bindings.views {
                context.CSSetShaderResources(*slot, Some(std::slice::from_ref(view)));
            }
            for (slot, state) in &bindings.samplers {
                context.CSSetSamplers(*slot, Some(std::slice::from_ref(state)));
            }
            for (slot, view) in &bindings.writable {
                context.CSSetUnorderedAccessViews(*slot, 1, Some(view), None);
            }
            context.Dispatch(groups[0], groups[1], groups[2]);
        }
        let mut result = Vec::new();
        for data in case.buffers.iter().filter(|b| b.output) {
            let words = match bindings.outputs.get(&data.name) {
                Some(buffer) => self.read_buffer(buffer, data.words.len())?,
                None => data.words.clone(),
            };
            result.push(Tensor::buffer(data, words));
        }
        for data in case.textures.iter().filter(|t| t.output) {
            let words = match bindings.images.get(&data.name) {
                Some(image) => self.read_image(data, image)?,
                None => data.words(),
            };
            result.push(Tensor::texture(data, words));
        }
        Ok(result)
    }

    fn read_image(&self, texture: &Texture, image: &ID3D11Resource) -> Result<Vec<u32>, Error> {
        let staging = self.create_texture(texture, D3D11_BIND_FLAG(0))?;
        let [width, height, depth] = texture.level_size(0);
        let row = (width * texture.format.texel_bytes() / 4) as usize;
        let mut words = Vec::new();
        // SAFETY: each layer has `depth` slices of `height` rows with the mapped pitches,
        // until `Unmap`.
        unsafe {
            self.context.CopyResource(&staging, image);
            for layer in 0..texture.layers() {
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                self.context
                    .Map(&staging, layer, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                for y in 0..depth * height {
                    let at = y / height * mapped.DepthPitch + y % height * mapped.RowPitch;
                    let from = mapped.pData.cast::<u8>().add(at as usize);
                    words.extend_from_slice(std::slice::from_raw_parts(from.cast(), row));
                }
                self.context.Unmap(&staging, layer);
            }
        }
        Ok(words)
    }

    fn read_buffer(&self, buffer: &ID3D11Buffer, words: usize) -> Result<Vec<u32>, Error> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: words as u32 * 4,
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut staging = None;
        // SAFETY: the mapped memory has `words` words, until `Unmap`.
        unsafe {
            self.device.CreateBuffer(&desc, None, Some(&mut staging))?;
            let staging = created(staging)?;
            self.context.CopyResource(&staging, buffer);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let result = std::slice::from_raw_parts(mapped.pData.cast::<u32>(), words).to_vec();
            self.context.Unmap(&staging, 0);
            Ok(result)
        }
    }

    fn draw(
        &self,
        code: &[u8],
        geometry: &Geometry<'_>,
        bindings: &Bindings,
        (width, height, targets): (u32, u32, u32),
        reflection: &Reflection,
    ) -> Result<Vec<Tensor>, Error> {
        let desc = |usage, bind, access, format| D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: usage,
            BindFlags: bind,
            CPUAccessFlags: access,
            MiscFlags: 0,
        };
        let mut shader = None;
        let mut images = Vec::new();
        let mut views = Vec::new();
        self.set_attributes(geometry)?;
        // SAFETY: the views and textures live past the calls, and the mapped memory
        // has `height` rows of `RowPitch` bytes, until `Unmap`.
        unsafe {
            self.device
                .CreatePixelShader(code, None, Some(&mut shader))?;
            for i in 0..targets {
                let bind = D3D11_BIND_RENDER_TARGET.0 as u32;
                let format = typed_format(reflection.target(i).0, 4);
                let mut image = None;
                self.device.CreateTexture2D(
                    &desc(D3D11_USAGE_DEFAULT, bind, 0, format),
                    None,
                    Some(&mut image),
                )?;
                let image = created(image)?;
                let mut view = None;
                self.device
                    .CreateRenderTargetView(&image, None, Some(&mut view))?;
                self.context
                    .ClearRenderTargetView(&created(view.clone())?, &[0.0; 4]);
                images.push(image);
                views.push(view);
            }
            let context = &self.context;
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(geometry.shader, None);
            context.PSSetShader(shader.as_ref(), None);
            for (slot, buffer) in &bindings.constants {
                context.VSSetConstantBuffers(*slot, Some(std::slice::from_ref(buffer)));
                context.PSSetConstantBuffers(*slot, Some(std::slice::from_ref(buffer)));
            }
            for (slot, view) in &bindings.views {
                context.VSSetShaderResources(*slot, Some(std::slice::from_ref(view)));
                context.PSSetShaderResources(*slot, Some(std::slice::from_ref(view)));
            }
            for (slot, state) in &bindings.samplers {
                context.VSSetSamplers(*slot, Some(std::slice::from_ref(state)));
                context.PSSetSamplers(*slot, Some(std::slice::from_ref(state)));
            }
            context.OMSetRenderTargets(Some(&views), None);
            // Without a state, Direct3D 11 drops the triangles that face away.
            let both_sides = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                DepthClipEnable: true.into(),
                ..Default::default()
            };
            let mut state = None;
            self.device
                .CreateRasterizerState(&both_sides, Some(&mut state))?;
            context.RSSetState(&created(state)?);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: width as f32,
                Height: height as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            context.DrawInstanced(geometry.vertices, geometry.instances, 0, 0);
            let mut result = Vec::new();
            for (i, image) in (0..).zip(&images) {
                let (scalar, mask) = reflection.target(i);
                let access = D3D11_CPU_ACCESS_READ.0 as u32;
                let format = typed_format(scalar, 4);
                let mut staging = None;
                self.device.CreateTexture2D(
                    &desc(D3D11_USAGE_STAGING, 0, access, format),
                    None,
                    Some(&mut staging),
                )?;
                let staging = created(staging)?;
                context.CopyResource(&staging, image);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                let mut words = Vec::new();
                for y in 0..height as usize {
                    let row = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                    let row = std::slice::from_raw_parts(row.cast::<u32>(), width as usize * 4);
                    words.extend_from_slice(row);
                }
                context.Unmap(&staging, 0);
                result.push(Tensor::image(i, width, height, scalar, mask, words));
            }
            Ok(result)
        }
    }
}

/// The 32-bit format of a buffer or a render target.
pub fn typed_format(scalar: Scalar, channels: u32) -> DXGI_FORMAT {
    match (scalar, channels) {
        (Scalar::F32, 1) => DXGI_FORMAT_R32_FLOAT,
        (Scalar::F32, 2) => DXGI_FORMAT_R32G32_FLOAT,
        (Scalar::F32, 3) => DXGI_FORMAT_R32G32B32_FLOAT,
        (Scalar::F32, _) => DXGI_FORMAT_R32G32B32A32_FLOAT,
        (Scalar::I32, 1) => DXGI_FORMAT_R32_SINT,
        (Scalar::I32, 2) => DXGI_FORMAT_R32G32_SINT,
        (Scalar::I32, 3) => DXGI_FORMAT_R32G32B32_SINT,
        (Scalar::I32, _) => DXGI_FORMAT_R32G32B32A32_SINT,
        (_, 1) => DXGI_FORMAT_R32_UINT,
        (_, 2) => DXGI_FORMAT_R32G32_UINT,
        (_, 3) => DXGI_FORMAT_R32G32B32_UINT,
        _ => DXGI_FORMAT_R32G32B32A32_UINT,
    }
}
