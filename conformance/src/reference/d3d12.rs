//! DXC `*_6_x` on Direct3D 12.

use std::collections::HashMap;
use std::mem::ManuallyDrop;

use windows::Win32::Foundation::{HANDLE, RECT};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::core::{Error, Interface, PCSTR};

use crate::case::{Address, Buffer, Case, Compare, Dim, Sampler, Stage, Texture};
use crate::compare::Tensor;
use crate::layout;
use crate::report::{Class, Failure};

use super::compile::Dxc;
use super::d3d11::typed_format;
use super::reflect::{Kind, Reflection, View};
use super::{Attribute, attributes, check_dimension, created, dxgi_format, vertex_shader};

const VIEWS: u32 = 256;
const SAMPLERS: u32 = 32;

pub struct D3d12 {
    dxc: Dxc,
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    fence_value: u64,
    event: HANDLE,
    views: Heap,
    samplers: Heap,
    targets: Heap,
    /// The generated vertex shaders by their source.
    vertex: HashMap<String, Vec<u8>>,
}

/// The vertex shader of a draw and what it reads.
struct Geometry {
    code: Vec<u8>,
    attributes: Vec<Attribute>,
    vertices: u32,
    instances: u32,
}

struct Heap {
    heap: ID3D12DescriptorHeap,
    step: u32,
}

impl Heap {
    fn new(
        device: &ID3D12Device,
        ty: D3D12_DESCRIPTOR_HEAP_TYPE,
        count: u32,
    ) -> Result<Heap, Error> {
        let desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: ty,
            NumDescriptors: count,
            Flags: if ty == D3D12_DESCRIPTOR_HEAP_TYPE_RTV {
                D3D12_DESCRIPTOR_HEAP_FLAG_NONE
            } else {
                D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE
            },
            NodeMask: 0,
        };
        // SAFETY: the description is a local.
        unsafe {
            Ok(Heap {
                heap: device.CreateDescriptorHeap(&desc)?,
                step: device.GetDescriptorHandleIncrementSize(ty),
            })
        }
    }

    fn cpu(&self, index: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        // SAFETY: the call only reads the heap.
        let start = unsafe { self.heap.GetCPUDescriptorHandleForHeapStart() };
        D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: start.ptr + (index * self.step) as usize,
        }
    }
}

/// The resources of one run. They live until the queue has finished.
#[derive(Default)]
struct Run {
    ranges: Vec<D3D12_DESCRIPTOR_RANGE>,
    sampler_ranges: Vec<D3D12_DESCRIPTOR_RANGE>,
    keep: Vec<ID3D12Resource>,
    outputs: HashMap<String, ID3D12Resource>,
    images: HashMap<String, ID3D12Resource>,
}

fn failure(error: Error) -> Failure {
    Failure::execution(format!("Direct3D 12: {error}"))
}

/// A copy of the interface pointer for a descriptor that does not own it.
fn borrowed<T: Interface>(object: &T) -> ManuallyDrop<Option<T>> {
    // SAFETY: an interface is one pointer, and `ManuallyDrop` never releases it.
    unsafe { std::mem::transmute_copy(object) }
}

fn transition(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: borrowed(resource),
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

fn buffer_desc(size: u64, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
    }
}

impl super::Device for D3d12 {
    fn run(&mut self, case: &Case) -> Result<Vec<Tensor>, Failure> {
        let result = self.execute(case);
        // SAFETY: the call only reads the state of the device.
        match unsafe { self.device.GetDeviceRemovedReason() } {
            Ok(()) => result,
            Err(e) => Err(Failure::lost(format!("device lost: {e}"))),
        }
    }
}

impl D3d12 {
    pub fn new(warp: bool) -> Result<D3d12, String> {
        let dxc = Dxc::load()?;
        Self::create(dxc, warp).map_err(|e| format!("no Direct3D 12 device: {e}"))
    }

    fn create(dxc: Dxc, warp: bool) -> Result<D3d12, Error> {
        // SAFETY: the pointers are to locals, and the event stays open.
        unsafe {
            let level = D3D_FEATURE_LEVEL_12_0;
            let mut device = None;
            if warp {
                let factory: IDXGIFactory4 = CreateDXGIFactory1()?;
                let adapter: IDXGIAdapter = factory.EnumWarpAdapter()?;
                D3D12CreateDevice(&adapter, level, &mut device)?;
            } else {
                D3D12CreateDevice(None, level, &mut device)?;
            }
            let device: ID3D12Device = created(device)?;
            let kind = D3D12_COMMAND_LIST_TYPE_DIRECT;
            let queue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: kind,
                ..Default::default()
            })?;
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind)?;
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, kind, &allocator, None)?;
            list.Close()?;
            Ok(D3d12 {
                dxc,
                queue,
                allocator,
                list,
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
                fence_value: 0,
                event: CreateEventW(None, false, false, None)?,
                views: Heap::new(&device, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, VIEWS)?,
                samplers: Heap::new(&device, D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, SAMPLERS)?,
                targets: Heap::new(&device, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 8)?,
                device,
                vertex: HashMap::new(),
            })
        }
    }

    fn execute(&mut self, case: &Case) -> Result<Vec<Tensor>, Failure> {
        let kind = match case.stage {
            Stage::Compute { .. } => "cs",
            Stage::Pixel { .. } => "ps",
        };
        let code = self
            .dxc
            .compile(&case.hlsl, &format!("{kind}_6_{}", case.model), Some(case))
            .map_err(|e| Failure::new(Class::ReferenceRejects, e))?;
        let mut reflection = Reflection::read(&self.dxc.reflection(&code)?)?;
        let mut geometry = None;
        if let Some(vertex) = &case.vertex {
            let case = case.with_vertex_entry(vertex);
            let code = self
                .dxc
                .compile(&case.hlsl, &format!("vs_6_{}", case.model), Some(&case))
                .map_err(|e| Failure::new(Class::ReferenceRejects, e))?;
            let stage = Reflection::read(&self.dxc.reflection(&code)?)?;
            geometry = Some(Geometry {
                code,
                attributes: attributes(vertex, &stage.inputs)?,
                vertices: vertex.vertices,
                instances: vertex.instances,
            });
            reflection.add_stage(stage);
        }
        // SAFETY: the queue is idle, so nothing uses the allocator.
        unsafe {
            self.allocator.Reset().map_err(failure)?;
            self.list.Reset(&self.allocator, None).map_err(failure)?;
        }
        let result = self.record(case, &code, geometry, &reflection);
        if result.is_err() {
            // An open list cannot be reset.
            // SAFETY: the list is open or already closed.
            unsafe {
                let _ = self.list.Close();
            }
        }
        result
    }

    fn record(
        &mut self,
        case: &Case,
        code: &[u8],
        geometry: Option<Geometry>,
        reflection: &Reflection,
    ) -> Result<Vec<Tensor>, Failure> {
        let mut run = Run::default();
        self.bind(case, reflection, &mut run)?;
        match case.stage {
            Stage::Compute { groups } => {
                self.dispatch(case, code, &mut run, groups).map_err(failure)
            }
            Stage::Pixel {
                width,
                height,
                targets,
            } => {
                if !run.outputs.is_empty() {
                    return Err(Failure::execution("a pixel shader that writes a buffer"));
                }
                let geometry = match geometry {
                    Some(geometry) => geometry,
                    None => {
                        let source = vertex_shader(&reflection.inputs, case);
                        if !self.vertex.contains_key(&source) {
                            let code = self.dxc.compile(&source, "vs_6_0", None)?;
                            self.vertex.insert(source.clone(), code);
                        }
                        Geometry {
                            code: self.vertex[&source].clone(),
                            attributes: Vec::new(),
                            vertices: 3,
                            instances: 1,
                        }
                    }
                };
                let size = (width, height, targets);
                self.draw(code, &geometry, &mut run, size, reflection)
                    .map_err(failure)
            }
        }
    }

    fn bind(&self, case: &Case, reflection: &Reflection, run: &mut Run) -> Result<(), Failure> {
        let mut views = 0;
        let mut samplers = 0;
        let total = reflection.constants.len() + reflection.resources.len();
        if total > SAMPLERS as usize {
            return Err(Failure::execution("the shader binds too many resources"));
        }
        let range = |kind, slot, space| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: 1,
            BaseShaderRegister: slot,
            RegisterSpace: space,
            OffsetInDescriptorsFromTableStart: D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND,
        };
        for constants in &reflection.constants {
            let mut bytes = layout::write(constants.size, &constants.leaves, &case.uniforms)?;
            bytes.resize(bytes.len().next_multiple_of(256), 0);
            let buffer = self.upload(&bytes).map_err(failure)?;
            // SAFETY: the view is inside the buffer.
            unsafe {
                let desc = D3D12_CONSTANT_BUFFER_VIEW_DESC {
                    BufferLocation: buffer.GetGPUVirtualAddress(),
                    SizeInBytes: bytes.len() as u32,
                };
                self.device
                    .CreateConstantBufferView(Some(&desc), self.views.cpu(views));
            }
            views += 1;
            run.keep.push(buffer);
            let kind = D3D12_DESCRIPTOR_RANGE_TYPE_CBV;
            run.ranges
                .push(range(kind, constants.slot, constants.space));
        }
        for resource in &reflection.resources {
            let (name, slot, space) = (&resource.name, resource.slot, resource.space);
            let kind = match resource.kind {
                Kind::Sampler => {
                    self.sampler(&case.find_sampler(name), self.samplers.cpu(samplers));
                    samplers += 1;
                    let kind = D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER;
                    run.sampler_ranges.push(range(kind, slot, space));
                    continue;
                }
                Kind::Texture(dim) => {
                    let texture = case.find_texture(name)?;
                    check_dimension(name, texture.dim, dim)?;
                    self.texture(texture, false, self.views.cpu(views), run)
                        .map_err(failure)?;
                    D3D12_DESCRIPTOR_RANGE_TYPE_SRV
                }
                Kind::RwTexture(dim) => {
                    let texture = case.find_texture(name)?;
                    check_dimension(name, texture.dim, dim)?;
                    self.texture(texture, true, self.views.cpu(views), run)
                        .map_err(failure)?;
                    D3D12_DESCRIPTOR_RANGE_TYPE_UAV
                }
                Kind::Buffer(view) => {
                    self.data(case.find_buffer(name)?, view, false, views, run)?;
                    D3D12_DESCRIPTOR_RANGE_TYPE_SRV
                }
                Kind::RwBuffer(view) => {
                    self.data(case.find_buffer(name)?, view, true, views, run)?;
                    D3D12_DESCRIPTOR_RANGE_TYPE_UAV
                }
            };
            views += 1;
            match run.ranges.last_mut() {
                // An array of textures needs one range.
                Some(r)
                    if (r.RangeType, r.RegisterSpace) == (kind, space)
                        && r.BaseShaderRegister + r.NumDescriptors == slot =>
                {
                    r.NumDescriptors += 1;
                }
                _ => run.ranges.push(range(kind, slot, space)),
            }
        }
        Ok(())
    }

    fn resource(
        &self,
        heap: D3D12_HEAP_TYPE,
        desc: &D3D12_RESOURCE_DESC,
        state: D3D12_RESOURCE_STATES,
    ) -> Result<ID3D12Resource, Error> {
        let heap = D3D12_HEAP_PROPERTIES {
            Type: heap,
            ..Default::default()
        };
        let mut resource = None;
        // SAFETY: the descriptions are locals.
        unsafe {
            self.device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                desc,
                state,
                None,
                &mut resource,
            )?;
        }
        created(resource)
    }

    /// A buffer in upload memory with `bytes` in it.
    fn upload(&self, bytes: &[u8]) -> Result<ID3D12Resource, Error> {
        let desc = buffer_desc(bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
        let state = D3D12_RESOURCE_STATE_GENERIC_READ;
        let buffer = self.resource(D3D12_HEAP_TYPE_UPLOAD, &desc, state)?;
        // SAFETY: the mapped memory has the size of the buffer.
        unsafe {
            let mut pointer = std::ptr::null_mut();
            buffer.Map(0, None, Some(&mut pointer))?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast::<u8>(), bytes.len());
            buffer.Unmap(0, None);
        }
        Ok(buffer)
    }

    /// Creates a case buffer and its view at descriptor `index`.
    fn data(
        &self,
        data: &Buffer,
        view: View,
        writable: bool,
        index: u32,
        run: &mut Run,
    ) -> Result<(), Failure> {
        let bytes: Vec<u8> = data.words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let size = bytes.len() as u64;
        let (stride, format) = match view {
            View::Structured { stride } => (stride, DXGI_FORMAT_UNKNOWN),
            View::Raw => (4, DXGI_FORMAT_R32_TYPELESS),
            View::Typed { scalar, channels } => (channels * 4, typed_format(scalar, channels)),
        };
        if !(bytes.len() as u32).is_multiple_of(stride) {
            return Err(Failure::execution(format!(
                "`{}` has {} bytes and the shader reads elements of {stride}",
                data.name,
                bytes.len()
            )));
        }
        let elements = bytes.len() as u32 / stride;
        let structure = match view {
            View::Structured { stride } => stride,
            _ => 0,
        };
        let raw = view == View::Raw;
        let upload = self.upload(&bytes).map_err(failure)?;
        if !writable {
            let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_SRV {
                        FirstElement: 0,
                        NumElements: elements,
                        StructureByteStride: structure,
                        Flags: if raw {
                            D3D12_BUFFER_SRV_FLAG_RAW
                        } else {
                            D3D12_BUFFER_SRV_FLAG_NONE
                        },
                    },
                },
            };
            // SAFETY: the view is inside the buffer.
            unsafe {
                self.device
                    .CreateShaderResourceView(&upload, Some(&desc), self.views.cpu(index));
            }
            run.keep.push(upload);
            return Ok(());
        }
        let desc = buffer_desc(size, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let buffer = self
            .resource(D3D12_HEAP_TYPE_DEFAULT, &desc, D3D12_RESOURCE_STATE_COMMON)
            .map_err(failure)?;
        let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: format,
            ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_UAV {
                    FirstElement: 0,
                    NumElements: elements,
                    StructureByteStride: structure,
                    CounterOffsetInBytes: 0,
                    Flags: if raw {
                        D3D12_BUFFER_UAV_FLAG_RAW
                    } else {
                        D3D12_BUFFER_UAV_FLAG_NONE
                    },
                },
            },
        };
        // SAFETY: the view is inside the buffer, and both buffers have `size` bytes.
        unsafe {
            self.device.CreateUnorderedAccessView(
                &buffer,
                None,
                Some(&desc),
                self.views.cpu(index),
            );
            self.list.CopyBufferRegion(&buffer, 0, &upload, 0, size);
            self.list.ResourceBarrier(&[transition(
                &buffer,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            )]);
        }
        run.keep.push(upload);
        run.outputs.insert(data.name.clone(), buffer);
        Ok(())
    }

    fn sampler(&self, sampler: &Sampler, at: D3D12_CPU_DESCRIPTOR_HANDLE) {
        let address = match sampler.address {
            Address::Wrap => D3D12_TEXTURE_ADDRESS_MODE_WRAP,
            Address::Clamp => D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            Address::Mirror => D3D12_TEXTURE_ADDRESS_MODE_MIRROR,
        };
        let desc = D3D12_SAMPLER_DESC {
            Filter: match (sampler.linear, sampler.compare.is_some()) {
                (true, false) => D3D12_FILTER_MIN_MAG_MIP_LINEAR,
                (false, false) => D3D12_FILTER_MIN_MAG_MIP_POINT,
                (true, true) => D3D12_FILTER_COMPARISON_MIN_MAG_MIP_LINEAR,
                (false, true) => D3D12_FILTER_COMPARISON_MIN_MAG_MIP_POINT,
            },
            AddressU: address,
            AddressV: address,
            AddressW: address,
            MaxAnisotropy: 1,
            ComparisonFunc: match sampler.compare {
                None => D3D12_COMPARISON_FUNC_NEVER,
                Some(Compare::Less) => D3D12_COMPARISON_FUNC_LESS,
                Some(Compare::LessEqual) => D3D12_COMPARISON_FUNC_LESS_EQUAL,
                Some(Compare::Greater) => D3D12_COMPARISON_FUNC_GREATER,
                Some(Compare::GreaterEqual) => D3D12_COMPARISON_FUNC_GREATER_EQUAL,
            },
            MaxLOD: D3D12_FLOAT32_MAX,
            ..Default::default()
        };
        // SAFETY: the handle is inside the sampler heap.
        unsafe { self.device.CreateSampler(&desc, at) };
    }

    fn texture(
        &self,
        texture: &Texture,
        writable: bool,
        at: D3D12_CPU_DESCRIPTOR_HANDLE,
        run: &mut Run,
    ) -> Result<(), Error> {
        let levels = texture.levels();
        let format = dxgi_format(texture.format);
        let mips = texture.mips;
        let desc = D3D12_RESOURCE_DESC {
            Dimension: match texture.dim {
                Dim::D1 => D3D12_RESOURCE_DIMENSION_TEXTURE1D,
                Dim::D3 => D3D12_RESOURCE_DIMENSION_TEXTURE3D,
                Dim::D2 | Dim::Cube | Dim::D2Array => D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            },
            Alignment: 0,
            Width: u64::from(texture.size[0]),
            Height: texture.size[1],
            DepthOrArraySize: match texture.dim {
                Dim::D3 => texture.size[2] as u16,
                _ => texture.layers() as u16,
            },
            MipLevels: mips as u16,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: if writable {
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS
            } else {
                D3D12_RESOURCE_FLAG_NONE
            },
        };
        let state = D3D12_RESOURCE_STATE_COPY_DEST;
        let resource = self.resource(D3D12_HEAP_TYPE_DEFAULT, &desc, state)?;
        let (places, total) = self.footprints(&desc, levels.len());
        let mut bytes = vec![0; total as usize];
        for (level, place) in levels.iter().zip(&places) {
            let row = (level.size[0] * texture.format.texel_bytes()) as usize;
            let pitch = place.Footprint.RowPitch as usize;
            for (y, source) in level.bytes.chunks(row).enumerate() {
                let to = place.Offset as usize + y * pitch;
                bytes[to..to + row].copy_from_slice(source);
            }
        }
        let upload = self.upload(&bytes)?;
        for (i, place) in (0..).zip(&places) {
            let (to, from) = (subresource(&resource, i), placed(&upload, *place));
            // SAFETY: both locations are inside their resources.
            unsafe { self.list.CopyTextureRegion(&to, 0, 0, 0, &from, None) };
        }
        if writable {
            // SAFETY: the default view fits a texture with a typed format.
            unsafe {
                self.list.ResourceBarrier(&[transition(
                    &resource,
                    state,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                )]);
                self.device
                    .CreateUnorderedAccessView(&resource, None, None, at);
            }
            run.keep.push(upload);
            run.images.insert(texture.name.clone(), resource);
            return Ok(());
        }
        let (dimension, view) = match texture.dim {
            Dim::D1 => (
                D3D12_SRV_DIMENSION_TEXTURE1D,
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture1D: D3D12_TEX1D_SRV {
                        MipLevels: mips,
                        ..Default::default()
                    },
                },
            ),
            Dim::D2 => (
                D3D12_SRV_DIMENSION_TEXTURE2D,
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_SRV {
                        MipLevels: mips,
                        ..Default::default()
                    },
                },
            ),
            Dim::D3 => (
                D3D12_SRV_DIMENSION_TEXTURE3D,
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture3D: D3D12_TEX3D_SRV {
                        MipLevels: mips,
                        ..Default::default()
                    },
                },
            ),
            Dim::Cube => (
                D3D12_SRV_DIMENSION_TEXTURECUBE,
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    TextureCube: D3D12_TEXCUBE_SRV {
                        MipLevels: mips,
                        ..Default::default()
                    },
                },
            ),
            Dim::D2Array => (
                D3D12_SRV_DIMENSION_TEXTURE2DARRAY,
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2DArray: D3D12_TEX2D_ARRAY_SRV {
                        MipLevels: mips,
                        ArraySize: texture.layers(),
                        ..Default::default()
                    },
                },
            ),
        };
        let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: format,
            ViewDimension: dimension,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: view,
        };
        // SAFETY: the view covers the levels that the texture has.
        unsafe {
            self.list.ResourceBarrier(&[transition(
                &resource,
                state,
                D3D12_RESOURCE_STATE_ALL_SHADER_RESOURCE,
            )]);
            self.device
                .CreateShaderResourceView(&resource, Some(&desc), at);
        }
        run.keep.extend([upload, resource]);
        Ok(())
    }

    /// Where the subresources of a texture lie in a buffer, and the size of the buffer.
    fn footprints(
        &self,
        desc: &D3D12_RESOURCE_DESC,
        count: usize,
    ) -> (Vec<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>, u64) {
        let mut places = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); count];
        let mut total = 0;
        // SAFETY: `places` has one entry for each subresource.
        unsafe {
            self.device.GetCopyableFootprints(
                desc,
                0,
                count as u32,
                0,
                Some(places.as_mut_ptr()),
                None,
                None,
                Some(&mut total),
            );
        }
        (places, total)
    }

    /// Creates the root signature: one table for the views and one for the samplers.
    fn root_signature(&self, run: &Run) -> Result<ID3D12RootSignature, Error> {
        let parameters: Vec<_> = [&run.ranges, &run.sampler_ranges]
            .into_iter()
            .filter(|ranges| !ranges.is_empty())
            .map(|ranges| D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            })
            .collect();
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: parameters.len() as u32,
            pParameters: parameters.as_ptr(),
            Flags: D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT,
            ..Default::default()
        };
        let mut blob = None;
        // SAFETY: the parameters and ranges live past the call.
        unsafe {
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = created(blob)?;
            let pointer = blob.GetBufferPointer().cast::<u8>();
            self.device
                .CreateRootSignature(0, std::slice::from_raw_parts(pointer, blob.GetBufferSize()))
        }
    }

    /// Binds the tables in the order of `root_signature`.
    fn set_tables(&self, run: &Run, compute: bool) {
        let mut index = 0;
        // SAFETY: the heaps and the list belong to one device.
        unsafe {
            self.list.SetDescriptorHeaps(&[
                Some(self.views.heap.clone()),
                Some(self.samplers.heap.clone()),
            ]);
            for (heap, ranges) in [
                (&self.views, &run.ranges),
                (&self.samplers, &run.sampler_ranges),
            ] {
                if ranges.is_empty() {
                    continue;
                }
                let start = heap.heap.GetGPUDescriptorHandleForHeapStart();
                if compute {
                    self.list.SetComputeRootDescriptorTable(index, start);
                } else {
                    self.list.SetGraphicsRootDescriptorTable(index, start);
                }
                index += 1;
            }
        }
    }

    /// Runs the list and waits for it.
    fn submit(&mut self) -> Result<(), Error> {
        self.fence_value += 1;
        // SAFETY: the event is open and belongs to this device.
        unsafe {
            self.list.Close()?;
            self.queue
                .ExecuteCommandLists(&[Some(self.list.cast::<ID3D12CommandList>()?)]);
            self.queue.Signal(&self.fence, self.fence_value)?;
            if self.fence.GetCompletedValue() < self.fence_value {
                self.fence
                    .SetEventOnCompletion(self.fence_value, self.event)?;
                WaitForSingleObject(self.event, INFINITE);
            }
            self.device.GetDeviceRemovedReason()
        }
    }

    fn readback(&self, size: u64) -> Result<ID3D12Resource, Error> {
        let desc = buffer_desc(size, D3D12_RESOURCE_FLAG_NONE);
        let state = D3D12_RESOURCE_STATE_COPY_DEST;
        self.resource(D3D12_HEAP_TYPE_READBACK, &desc, state)
    }

    fn dispatch(
        &mut self,
        case: &Case,
        code: &[u8],
        run: &mut Run,
        groups: [u32; 3],
    ) -> Result<Vec<Tensor>, Error> {
        let root = self.root_signature(run)?;
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: borrowed(&root),
            CS: bytecode(code),
            ..Default::default()
        };
        // SAFETY: the bytecode and the root signature live past the call.
        let pipeline: ID3D12PipelineState =
            unsafe { self.device.CreateComputePipelineState(&desc)? };
        // SAFETY: every recorded object lives until `submit` returns.
        unsafe {
            self.list.SetPipelineState(&pipeline);
            self.list.SetComputeRootSignature(&root);
            self.set_tables(run, true);
            self.list.Dispatch(groups[0], groups[1], groups[2]);
        }
        let mut copies = Vec::new();
        for data in case.buffers.iter().filter(|b| b.output) {
            let size = data.words.len() as u64 * 4;
            let copy = match run.outputs.get(&data.name) {
                None => None,
                Some(buffer) => {
                    let copy = self.readback(size)?;
                    // SAFETY: both buffers have `size` bytes.
                    unsafe {
                        self.list.ResourceBarrier(&[transition(
                            buffer,
                            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                            D3D12_RESOURCE_STATE_COPY_SOURCE,
                        )]);
                        self.list.CopyBufferRegion(&copy, 0, buffer, 0, size);
                    }
                    Some(copy)
                }
            };
            copies.push((data, copy));
        }
        let mut images = Vec::new();
        for data in case.textures.iter().filter(|t| t.output) {
            let copy = match run.images.get(&data.name) {
                None => None,
                Some(image) => {
                    // SAFETY: the call only reads the description.
                    let desc = unsafe { image.GetDesc() };
                    let (places, size) = self.footprints(&desc, data.layers() as usize);
                    let copy = self.readback(size)?;
                    // SAFETY: the footprints are inside the buffer of `size` bytes.
                    unsafe {
                        self.list.ResourceBarrier(&[transition(
                            image,
                            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                            D3D12_RESOURCE_STATE_COPY_SOURCE,
                        )]);
                        for (i, place) in (0..).zip(&places) {
                            let (to, from) = (placed(&copy, *place), subresource(image, i));
                            self.list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                        }
                    }
                    Some((copy, places, size))
                }
            };
            images.push((data, copy));
        }
        self.submit()?;
        let mut result = Vec::new();
        for (data, copy) in copies {
            let words = match copy {
                Some(copy) => read(&copy, data.words.len())?,
                None => data.words.clone(),
            };
            result.push(Tensor::buffer(data, words));
        }
        for (data, copy) in images {
            let words = match copy {
                Some((copy, places, size)) => {
                    // The last row has no padding, so the size can be no multiple of 4.
                    let words = read(&copy, size as usize / 4)?;
                    let row = (data.size[0] * data.format.texel_bytes() / 4) as usize;
                    let mut tight = Vec::new();
                    for place in &places {
                        let shape = place.Footprint;
                        for y in 0..shape.Depth * shape.Height {
                            let at = (place.Offset as usize + (y * shape.RowPitch) as usize) / 4;
                            tight.extend_from_slice(&words[at..at + row]);
                        }
                    }
                    tight
                }
                None => data.words(),
            };
            result.push(Tensor::texture(data, words));
        }
        Ok(result)
    }

    fn draw(
        &mut self,
        code: &[u8],
        geometry: &Geometry,
        run: &mut Run,
        (width, height, targets): (u32, u32, u32),
        reflection: &Reflection,
    ) -> Result<Vec<Tensor>, Error> {
        let root = self.root_signature(run)?;
        let mut elements = Vec::new();
        let mut buffers = Vec::new();
        for (slot, a) in (0..).zip(&geometry.attributes) {
            elements.push(D3D12_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(a.semantic.as_ptr().cast()),
                SemanticIndex: a.index,
                Format: a.format,
                InputSlot: slot,
                AlignedByteOffset: 0,
                InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            });
            let buffer = self.upload(&a.bytes)?;
            buffers.push(D3D12_VERTEX_BUFFER_VIEW {
                // SAFETY: the call only reads the address.
                BufferLocation: unsafe { buffer.GetGPUVirtualAddress() },
                SizeInBytes: a.bytes.len() as u32,
                StrideInBytes: a.stride,
            });
            run.keep.push(buffer);
        }
        let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            pRootSignature: borrowed(&root),
            VS: bytecode(&geometry.code),
            InputLayout: D3D12_INPUT_LAYOUT_DESC {
                pInputElementDescs: elements.as_ptr(),
                NumElements: elements.len() as u32,
            },
            PS: bytecode(code),
            SampleMask: u32::MAX,
            RasterizerState: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_NONE,
                DepthClipEnable: true.into(),
                ..Default::default()
            },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: targets,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            ..Default::default()
        };
        let row = (width * 16).next_multiple_of(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT);
        let mut images = Vec::new();
        for i in 0..targets {
            let format = typed_format(reflection.target(i).0, 4);
            desc.RTVFormats[i as usize] = format;
            desc.BlendState.RenderTarget[i as usize].RenderTargetWriteMask =
                D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
            let image = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: u64::from(width),
                Height: height,
                Format: format,
                Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
                ..buffer_desc(0, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)
            };
            let state = D3D12_RESOURCE_STATE_RENDER_TARGET;
            let image = self.resource(D3D12_HEAP_TYPE_DEFAULT, &image, state)?;
            let copy = self.readback(u64::from(row * height))?;
            // SAFETY: the handle is inside the render target heap.
            unsafe {
                self.device
                    .CreateRenderTargetView(&image, None, self.targets.cpu(i));
                self.list
                    .ClearRenderTargetView(self.targets.cpu(i), &[0.0; 4], None);
            }
            images.push((image, copy, format));
        }
        // SAFETY: the bytecode and the root signature live past the call.
        let pipeline: ID3D12PipelineState =
            unsafe { self.device.CreateGraphicsPipelineState(&desc)? };
        // SAFETY: every recorded object lives until `submit` returns.
        unsafe {
            let list = &self.list;
            list.SetPipelineState(&pipeline);
            list.SetGraphicsRootSignature(&root);
            self.set_tables(run, false);
            list.OMSetRenderTargets(targets, Some(&self.targets.cpu(0)), true, None);
            list.RSSetViewports(&[D3D12_VIEWPORT {
                Width: width as f32,
                Height: height as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]);
            list.RSSetScissorRects(&[RECT {
                left: 0,
                top: 0,
                right: width.cast_signed(),
                bottom: height.cast_signed(),
            }]);
            list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            list.IASetVertexBuffers(0, Some(&buffers));
            list.DrawInstanced(geometry.vertices, geometry.instances, 0, 0);
            for (image, copy, format) in &images {
                list.ResourceBarrier(&[transition(
                    image,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
                let place = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: *format,
                        Width: width,
                        Height: height,
                        Depth: 1,
                        RowPitch: row,
                    },
                };
                let (to, from) = (placed(copy, place), subresource(image, 0));
                list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            }
        }
        self.submit()?;
        (0..)
            .zip(&images)
            .map(|(i, (_, copy, _))| {
                let words = read(copy, (row * height / 4) as usize)?;
                let words = words
                    .chunks(row as usize / 4)
                    .flat_map(|r| &r[..width as usize * 4])
                    .copied()
                    .collect();
                let (scalar, mask) = reflection.target(i);
                Ok(Tensor::image(i, width, height, scalar, mask, words))
            })
            .collect()
    }
}

fn subresource(texture: &ID3D12Resource, index: u32) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: borrowed(texture),
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: index,
        },
    }
}

fn placed(
    buffer: &ID3D12Resource,
    place: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: borrowed(buffer),
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            PlacedFootprint: place,
        },
    }
}

fn bytecode(code: &[u8]) -> D3D12_SHADER_BYTECODE {
    D3D12_SHADER_BYTECODE {
        pShaderBytecode: code.as_ptr().cast(),
        BytecodeLength: code.len(),
    }
}

fn read(buffer: &ID3D12Resource, words: usize) -> Result<Vec<u32>, Error> {
    // SAFETY: the buffer has `words` words, mapped until `Unmap`.
    unsafe {
        let mut pointer = std::ptr::null_mut();
        buffer.Map(0, None, Some(&mut pointer))?;
        let result = std::slice::from_raw_parts(pointer.cast::<u32>(), words).to_vec();
        buffer.Unmap(0, Some(&D3D12_RANGE::default()));
        Ok(result)
    }
}
