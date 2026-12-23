//! Runs a WGSL module with wgpu.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use naga::{AddressSpace, ImageClass, ImageDimension, ScalarKind, TypeInner};

use crate::case::{Address, Case, Compare, Dim, Format, Ramp, Sampler, Scalar, Stage, Texture};
use crate::compare::Tensor;
use crate::layout;
use crate::report::{Backend, Class, Failure};
use crate::translate::Program;

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    lost: Arc<AtomicBool>,
    /// An error outside every error scope.
    uncaptured: Arc<Mutex<Option<String>>>,
    /// Writes a depth texture, which WebGPU cannot upload.
    depth: Option<wgpu::RenderPipeline>,
}

/// One bound resource; it owns what the bind group borrows.
enum Bound {
    Buffer(wgpu::Buffer),
    View(wgpu::TextureView),
    Sampler(wgpu::Sampler),
}

/// What a compute shader can write, by name.
#[derive(Default)]
struct Outputs {
    buffers: BTreeMap<String, wgpu::Buffer>,
    images: BTreeMap<String, wgpu::Texture>,
}

/// The members of each bind group.
type Groups = BTreeMap<u32, Vec<(wgpu::BindGroupLayoutEntry, Bound)>>;

const VERTEX_UV: [[f32; 2]; 3] = [[0.0, 0.0], [2.0, 0.0], [0.0, 2.0]];

impl Gpu {
    pub fn new(backend: Backend, warp: bool, integrated: bool) -> Result<Gpu, String> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = match backend {
            Backend::Vulkan => wgpu::Backends::VULKAN,
            Backend::Dx12 => wgpu::Backends::DX12,
            Backend::Metal => wgpu::Backends::METAL,
        };
        descriptor.flags = wgpu::InstanceFlags::empty();
        descriptor.backend_options.dx12.shader_compiler = dx12_compiler();
        let instance = wgpu::Instance::new(descriptor);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: match integrated {
                true => wgpu::PowerPreference::LowPower,
                false => wgpu::PowerPreference::HighPerformance,
            },
            force_fallback_adapter: warp,
            ..Default::default()
        }))
        .map_err(|e| format!("wgpu has no {backend:?} adapter: {e}"))?;
        let wanted = wgpu::Features::FLOAT32_FILTERABLE
            | wgpu::Features::SHADER_F16
            | wgpu::Features::CLIP_DISTANCES
            | wgpu::Features::SUBGROUP;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: adapter.features() & wanted,
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .map_err(|e| format!("no {backend:?} device: {e}"))?;
        let lost = Arc::new(AtomicBool::new(false));
        let flag = lost.clone();
        device.set_device_lost_callback(move |_, _| flag.store(true, Ordering::Relaxed));
        let uncaptured = Arc::new(Mutex::new(None));
        let slot = uncaptured.clone();
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            if let Ok(mut slot) = slot.lock() {
                slot.get_or_insert(error.to_string());
            }
        }));
        Ok(Gpu {
            device,
            queue,
            lost,
            uncaptured,
            depth: None,
        })
    }

    /// Runs `create` and turns a wgpu error into a failure: of `class` when wgpu does not
    /// accept the call, and an `ExecutionError` when naga, DXC or the driver then fails.
    fn checked<T>(&self, class: Class, create: impl FnOnce() -> T) -> Result<T, Failure> {
        let scopes = [
            (Class::ExecutionError, wgpu::ErrorFilter::OutOfMemory),
            (Class::ExecutionError, wgpu::ErrorFilter::Internal),
            (class, wgpu::ErrorFilter::Validation),
        ]
        .map(|(class, filter)| (class, self.device.push_error_scope(filter)));
        let value = create();
        let mut found = None;
        for (class, scope) in scopes.into_iter().rev() {
            if let Some(error) = pollster::block_on(scope.pop()) {
                found.get_or_insert((class, error.to_string()));
            }
        }
        match found {
            Some((class, error)) => Err(self.failure(class, error)),
            None => Ok(value),
        }
    }

    fn failure(&self, class: Class, error: String) -> Failure {
        if self.lost.load(Ordering::Relaxed) {
            Failure::lost(format!("device lost: {error}"))
        } else {
            Failure::new(class, error)
        }
    }

    pub fn run(&mut self, case: &Case, program: &Program) -> Result<Vec<Tensor>, Failure> {
        let result = self.execute(case, program);
        let stray = self.uncaptured.lock().ok().and_then(|mut e| e.take());
        match (result, stray) {
            (Ok(_), Some(error)) => Err(self.failure(Class::ExecutionError, error)),
            (result, _) => result,
        }
    }

    /// Adds the resources of one shader to `groups`, and those that it can write to `outputs`.
    fn bind(
        &self,
        case: &Case,
        program: &Program,
        module: &naga::Module,
        visibility: wgpu::ShaderStages,
        groups: &mut Groups,
        outputs: &mut Outputs,
    ) -> Result<(), Failure> {
        for (_, global) in module.global_variables.iter() {
            let Some(at) = &global.binding else { continue };
            let name = || {
                program
                    .names
                    .get(&(at.group, at.binding))
                    .cloned()
                    .ok_or(format!(
                        "no name for @group({}) @binding({})",
                        at.group, at.binding
                    ))
            };
            let ty = &module.types[global.ty].inner;
            let (ty, bound) = match (global.space, ty) {
                (AddressSpace::Uniform, _) => {
                    let buffer = program
                        .uniforms
                        .iter()
                        .find(|u| (u.group, u.binding) == (at.group, at.binding))
                        .ok_or("a uniform buffer without reflection".to_string())?;
                    let bytes = layout::write(buffer.size, &buffer.leaves, &case.uniforms)?;
                    let buffer = self.buffer(&bytes, wgpu::BufferUsages::UNIFORM);
                    let bound = Bound::Buffer(buffer);
                    (buffer_type(wgpu::BufferBindingType::Uniform), bound)
                }
                (AddressSpace::Storage { access }, _) => {
                    let name = name()?;
                    let data = case.find_buffer(&name)?;
                    let bytes: Vec<u8> = data.words.iter().flat_map(|w| w.to_le_bytes()).collect();
                    let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC;
                    let buffer = self.buffer(&bytes, usage);
                    outputs.buffers.insert(name, buffer.clone());
                    let read_only = !access.contains(naga::StorageAccess::STORE);
                    (
                        buffer_type(wgpu::BufferBindingType::Storage { read_only }),
                        Bound::Buffer(buffer),
                    )
                }
                (_, TypeInner::Sampler { comparison }) => {
                    let sampler = self.sampler(&case.find_sampler(&name()?));
                    let kind = if *comparison {
                        wgpu::SamplerBindingType::Comparison
                    } else {
                        wgpu::SamplerBindingType::Filtering
                    };
                    (wgpu::BindingType::Sampler(kind), Bound::Sampler(sampler))
                }
                (
                    _,
                    TypeInner::Image {
                        dim,
                        arrayed,
                        class,
                    },
                ) => {
                    let name = name()?;
                    let data = case.find_texture(&name)?;
                    let view_dimension = view_dimension(*dim, *arrayed);
                    let sampled = |sample_type| wgpu::BindingType::Texture {
                        sample_type,
                        view_dimension,
                        multisampled: false,
                    };
                    let ty = match class {
                        ImageClass::Sampled { kind, .. } => sampled(match kind {
                            ScalarKind::Sint => wgpu::TextureSampleType::Sint,
                            ScalarKind::Uint => wgpu::TextureSampleType::Uint,
                            _ => wgpu::TextureSampleType::Float { filterable: true },
                        }),
                        ImageClass::Depth { .. } => sampled(wgpu::TextureSampleType::Depth),
                        ImageClass::Storage { access, .. } => wgpu::BindingType::StorageTexture {
                            access: match access.contains(naga::StorageAccess::STORE) {
                                false => wgpu::StorageTextureAccess::ReadOnly,
                                true if access.contains(naga::StorageAccess::LOAD) => {
                                    wgpu::StorageTextureAccess::ReadWrite
                                }
                                true => wgpu::StorageTextureAccess::WriteOnly,
                            },
                            format: texture_format(data.format),
                            view_dimension,
                        },
                        _ => return Err(Failure::execution("an external texture")),
                    };
                    let texture = self.checked(Class::ExecutionError, || self.texture(data))?;
                    let view = self.checked(Class::ExecutionError, || {
                        texture.create_view(&wgpu::TextureViewDescriptor {
                            dimension: Some(view_dimension),
                            ..Default::default()
                        })
                    })?;
                    if data.output {
                        outputs.images.insert(name, texture);
                    }
                    (ty, Bound::View(view))
                }
                _ => return Err(Failure::execution("an unknown kind of binding")),
            };
            let entry = wgpu::BindGroupLayoutEntry {
                binding: at.binding,
                visibility,
                ty,
                count: None,
            };
            groups.entry(at.group).or_default().push((entry, bound));
        }
        Ok(())
    }

    fn execute(&mut self, case: &Case, program: &Program) -> Result<Vec<Tensor>, Failure> {
        let module = parse(program)?;
        let entry = module
            .entry_points
            .iter()
            .find(|e| e.name == program.entry)
            .ok_or_else(|| {
                let text = format!("the WGSL has no entry point `{}`", program.entry);
                Failure::new(Class::WgslInvalid, text)
            })?;
        let shader = self.checked(Class::WgslInvalid, || {
            self.device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: None,
                    source: wgpu::ShaderSource::Wgsl(program.wgsl.as_str().into()),
                })
        })?;
        if self.depth.is_none() && case.textures.iter().any(|t| t.format == Format::Depth32f) {
            self.depth = Some(self.depth_pipeline());
        }

        let visibility = match case.stage {
            Stage::Compute { .. } => wgpu::ShaderStages::COMPUTE,
            Stage::Pixel { .. } => wgpu::ShaderStages::FRAGMENT,
        };
        let mut groups = Groups::new();
        let mut outputs = Outputs::default();
        self.bind(
            case,
            program,
            &module,
            visibility,
            &mut groups,
            &mut outputs,
        )?;
        let vertex = match program.vertex.as_deref() {
            Some(program) => {
                let module = parse(program)?;
                let visibility = wgpu::ShaderStages::VERTEX;
                self.bind(
                    case,
                    program,
                    &module,
                    visibility,
                    &mut groups,
                    &mut outputs,
                )?;
                Some(program)
            }
            None => None,
        };

        let count = groups.keys().next_back().map_or(0, |last| last + 1);
        if count > 8 {
            return Err(Failure::execution(format!("bind group {}", count - 1)));
        }
        let (layouts, bind_groups) = self.checked(Class::ExecutionError, || {
            let mut layouts = Vec::new();
            let mut bind_groups = Vec::new();
            for group in 0..count {
                let members = groups.remove(&group).unwrap_or_default();
                let entries: Vec<_> = members.iter().map(|(entry, _)| *entry).collect();
                let layout =
                    self.device
                        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                            label: None,
                            entries: &entries,
                        });
                let entries: Vec<_> = members
                    .iter()
                    .map(|(entry, bound)| wgpu::BindGroupEntry {
                        binding: entry.binding,
                        resource: match bound {
                            Bound::Buffer(b) => b.as_entire_binding(),
                            Bound::View(v) => wgpu::BindingResource::TextureView(v),
                            Bound::Sampler(s) => wgpu::BindingResource::Sampler(s),
                        },
                    })
                    .collect();
                bind_groups.push(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &layout,
                    entries: &entries,
                }));
                layouts.push(layout);
            }
            (layouts, bind_groups)
        })?;
        let layouts: Vec<_> = layouts.iter().map(Some).collect();
        let layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &layouts,
                immediate_size: 0,
            });

        match case.stage {
            Stage::Compute { groups } => {
                let pipeline = self.checked(Class::WgslInvalid, || {
                    self.device
                        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                            label: None,
                            layout: Some(&layout),
                            module: &shader,
                            entry_point: Some(&program.entry),
                            compilation_options: Default::default(),
                            cache: None,
                        })
                })?;
                let mut encoder = self.device.create_command_encoder(&Default::default());
                {
                    let mut pass = encoder.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&pipeline);
                    for (i, group) in (0..).zip(&bind_groups) {
                        pass.set_bind_group(i, group, &[]);
                    }
                    pass.dispatch_workgroups(groups[0], groups[1], groups[2]);
                }
                let wanted: Vec<_> = case.buffers.iter().filter(|b| b.output).collect();
                let mut copies = Vec::new();
                for data in &wanted {
                    // The translation can drop a buffer that nothing reads or writes.
                    let copy = outputs.buffers.get(&data.name).map(|buffer| {
                        let copy = self.readback(buffer.size());
                        encoder.copy_buffer_to_buffer(buffer, 0, &copy, 0, buffer.size());
                        copy
                    });
                    copies.push(copy);
                }
                let mut images = Vec::new();
                for data in case.textures.iter().filter(|t| t.output) {
                    let row = data.size[0] * data.format.texel_bytes();
                    let pitch = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
                    let copy = outputs.images.get(&data.name).map(|image| {
                        let slices = image.depth_or_array_layers();
                        let copy = self.readback(u64::from(pitch * data.size[1] * slices));
                        encoder.copy_texture_to_buffer(
                            image.as_image_copy(),
                            wgpu::TexelCopyBufferInfo {
                                buffer: &copy,
                                layout: wgpu::TexelCopyBufferLayout {
                                    offset: 0,
                                    bytes_per_row: Some(pitch),
                                    rows_per_image: Some(data.size[1]),
                                },
                            },
                            image.size(),
                        );
                        copy
                    });
                    images.push((data, copy, row as usize / 4, pitch as usize / 4));
                }
                self.checked(Class::ExecutionError, || {
                    self.queue.submit([encoder.finish()])
                })?;
                let mut result = Vec::new();
                for (data, copy) in wanted.iter().zip(copies) {
                    let words = match copy {
                        Some(copy) => self.read(&copy)?,
                        None => data.words.clone(),
                    };
                    result.push(Tensor::buffer(data, words));
                }
                for (data, copy, row, pitch) in images {
                    let words = match copy {
                        Some(copy) => {
                            let words = self.read(&copy)?;
                            let rows = words.chunks(pitch).flat_map(|r| &r[..row]);
                            rows.copied().collect()
                        }
                        None => data.words(),
                    };
                    result.push(Tensor::texture(data, words));
                }
                Ok(result)
            }
            Stage::Pixel {
                width,
                height,
                targets,
            } => {
                let written = targets_of(&module, &entry.function);
                let (class, text) = match vertex {
                    Some(vertex) => (Class::WgslInvalid, vertex.wgsl.clone()),
                    None => {
                        let text = vertex_shader(&module, &entry.function, case, program);
                        (Class::ExecutionError, text)
                    }
                };
                let vertex_entry = vertex.map(|v| v.entry.as_str());
                let vertex_module = self.checked(class, || {
                    self.device
                        .create_shader_module(wgpu::ShaderModuleDescriptor {
                            label: None,
                            source: wgpu::ShaderSource::Wgsl(text.as_str().into()),
                        })
                })?;
                let mut draw = (0..3, 0..1);
                let mut attributes = Vec::new();
                if let Some((source, program)) = case.vertex.as_ref().zip(vertex) {
                    draw = (0..source.vertices, 0..source.instances);
                    for (&location, semantic) in &program.semantics {
                        let data = source.attribute(semantic)?;
                        let bytes: Vec<u8> =
                            data.words.iter().flat_map(|w| w.to_le_bytes()).collect();
                        let buffer = self.buffer(&bytes, wgpu::BufferUsages::VERTEX);
                        let attribute = wgpu::VertexAttribute {
                            format: vertex_format(&data.element),
                            offset: 0,
                            shader_location: location,
                        };
                        attributes.push((data.element.len() as u64 * 4, [attribute], buffer));
                    }
                }
                let buffers: Vec<_> = attributes
                    .iter()
                    .map(|(array_stride, attributes, _)| {
                        Some(wgpu::VertexBufferLayout {
                            array_stride: *array_stride,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes,
                        })
                    })
                    .collect();
                let target = |i: u32| written.get(&i).copied().unwrap_or((Scalar::F32, 0b1111));
                let formats: Vec<_> = (0..targets)
                    .map(|i| match target(i).0 {
                        Scalar::I32 => wgpu::TextureFormat::Rgba32Sint,
                        Scalar::U32 | Scalar::Bool => wgpu::TextureFormat::Rgba32Uint,
                        Scalar::F32 => wgpu::TextureFormat::Rgba32Float,
                    })
                    .collect();
                let states: Vec<_> = (0..targets)
                    .map(|i| {
                        written.contains_key(&i).then(|| wgpu::ColorTargetState {
                            format: formats[i as usize],
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })
                    })
                    .collect();
                let pipeline = self.checked(Class::WgslInvalid, || {
                    self.device
                        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                            label: None,
                            layout: Some(&layout),
                            vertex: wgpu::VertexState {
                                module: &vertex_module,
                                entry_point: vertex_entry,
                                compilation_options: Default::default(),
                                buffers: &buffers,
                            },
                            primitive: wgpu::PrimitiveState {
                                // Direct3D counts a clockwise triangle as front.
                                front_face: wgpu::FrontFace::Cw,
                                ..Default::default()
                            },
                            depth_stencil: None,
                            multisample: Default::default(),
                            fragment: Some(wgpu::FragmentState {
                                module: &shader,
                                entry_point: Some(&program.entry),
                                compilation_options: Default::default(),
                                targets: &states,
                            }),
                            multiview_mask: None,
                            cache: None,
                        })
                })?;
                let size = wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                };
                let images: Vec<_> = formats
                    .iter()
                    .map(|&format| {
                        self.device.create_texture(&wgpu::TextureDescriptor {
                            label: None,
                            size,
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format,
                            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                                | wgpu::TextureUsages::COPY_SRC,
                            view_formats: &[],
                        })
                    })
                    .collect();
                let views: Vec<_> = images
                    .iter()
                    .map(|t| t.create_view(&Default::default()))
                    .collect();
                let attachments: Vec<_> = views
                    .iter()
                    .zip(&states)
                    .map(|(view, state)| {
                        state.as_ref().map(|_| wgpu::RenderPassColorAttachment {
                            view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                store: wgpu::StoreOp::Store,
                            },
                        })
                    })
                    .collect();
                let mut encoder = self.device.create_command_encoder(&Default::default());
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        color_attachments: &attachments,
                        ..Default::default()
                    });
                    pass.set_pipeline(&pipeline);
                    for (i, group) in (0..).zip(&bind_groups) {
                        pass.set_bind_group(i, group, &[]);
                    }
                    for (i, (.., buffer)) in (0..).zip(&attributes) {
                        pass.set_vertex_buffer(i, buffer.slice(..));
                    }
                    pass.draw(draw.0, draw.1);
                }
                let row = (width * 16).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
                let mut copies = Vec::new();
                for image in &images {
                    let copy = self.readback(u64::from(row * height));
                    encoder.copy_texture_to_buffer(
                        image.as_image_copy(),
                        wgpu::TexelCopyBufferInfo {
                            buffer: &copy,
                            layout: wgpu::TexelCopyBufferLayout {
                                offset: 0,
                                bytes_per_row: Some(row),
                                rows_per_image: None,
                            },
                        },
                        size,
                    );
                    copies.push(copy);
                }
                self.checked(Class::ExecutionError, || {
                    self.queue.submit([encoder.finish()])
                })?;
                (0..targets)
                    .zip(copies)
                    .map(|(i, copy)| {
                        let words = self.read(&copy)?;
                        let rows = words.chunks(row as usize / 4);
                        let words = rows.flat_map(|r| &r[..width as usize * 4]).copied();
                        let (scalar, mask) = target(i);
                        Ok(Tensor::image(
                            i,
                            width,
                            height,
                            scalar,
                            mask,
                            words.collect(),
                        ))
                    })
                    .collect()
            }
        }
    }

    fn buffer(&self, bytes: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes.len() as u64,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, bytes);
        buffer
    }

    fn readback(&self, size: u64) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        })
    }

    fn read(&self, buffer: &wgpu::Buffer) -> Result<Vec<u32>, Failure> {
        let mapped = Arc::new(AtomicBool::new(false));
        let flag = mapped.clone();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            flag.store(result.is_ok(), Ordering::Relaxed);
        });
        let polled = self.device.poll(wgpu::PollType::wait_indefinitely());
        if polled.is_err() || !mapped.load(Ordering::Relaxed) {
            return Err(Failure::lost("cannot read the output: the device is lost"));
        }
        let view = buffer
            .get_mapped_range(..)
            .map_err(|e| Failure::execution(e.to_string()))?;
        Ok(view
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect())
    }

    fn sampler(&self, sampler: &Sampler) -> wgpu::Sampler {
        let address = match sampler.address {
            Address::Wrap => wgpu::AddressMode::Repeat,
            Address::Clamp => wgpu::AddressMode::ClampToEdge,
            Address::Mirror => wgpu::AddressMode::MirrorRepeat,
        };
        let filter = if sampler.linear {
            wgpu::FilterMode::Linear
        } else {
            wgpu::FilterMode::Nearest
        };
        self.device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: address,
            address_mode_v: address,
            address_mode_w: address,
            mag_filter: filter,
            min_filter: filter,
            mipmap_filter: if sampler.linear {
                wgpu::MipmapFilterMode::Linear
            } else {
                wgpu::MipmapFilterMode::Nearest
            },
            compare: sampler.compare.map(|c| match c {
                Compare::Less => wgpu::CompareFunction::Less,
                Compare::LessEqual => wgpu::CompareFunction::LessEqual,
                Compare::Greater => wgpu::CompareFunction::Greater,
                Compare::GreaterEqual => wgpu::CompareFunction::GreaterEqual,
            }),
            ..Default::default()
        })
    }

    fn texture(&self, texture: &Texture) -> wgpu::Texture {
        let depth = texture.format == Format::Depth32f;
        let [width, height, slices] = texture.size;
        let mut usage = if depth {
            wgpu::TextureUsages::RENDER_ATTACHMENT
        } else {
            wgpu::TextureUsages::COPY_DST
        };
        if texture.output {
            usage |= wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC;
        }
        let result = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: slices.max(texture.layers()),
            },
            mip_level_count: texture.mips,
            sample_count: 1,
            dimension: match texture.dim {
                Dim::D1 => wgpu::TextureDimension::D1,
                Dim::D3 => wgpu::TextureDimension::D3,
                Dim::D2 | Dim::Cube | Dim::D2Array => wgpu::TextureDimension::D2,
            },
            format: texture_format(texture.format),
            usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        for level in texture.levels() {
            if depth {
                self.write_depth(&result, &level);
                continue;
            }
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &result,
                    mip_level: level.mip,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: level.layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &level.bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(level.size[0] * texture.format.texel_bytes()),
                    rows_per_image: Some(level.size[1]),
                },
                extent(level.size),
            );
        }
        result
    }

    fn depth_pipeline(&self) -> wgpu::RenderPipeline {
        let module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(
                    "@group(0) @binding(0) var source: texture_2d<f32>;
                    @vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
                        let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
                        return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
                    }
                    @fragment fn fs(@builtin(position) p: vec4<f32>) -> @builtin(frag_depth) f32 {
                        return textureLoad(source, vec2<i32>(p.xy), 0).x;
                    }"
                    .into(),
                ),
            });
        self.device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: None,
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: None,
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                multiview_mask: None,
                cache: None,
            })
    }

    fn write_depth(&self, texture: &wgpu::Texture, level: &crate::data::Level) {
        let Some(pipeline) = &self.depth else { return };
        let source = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: extent(level.size),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        self.queue.write_texture(
            source.as_image_copy(),
            &level.bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(level.size[0] * 4),
                rows_per_image: None,
            },
            extent(level.size),
        );
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &source.create_view(&Default::default()),
                ),
            }],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2),
            base_mip_level: level.mip,
            mip_level_count: Some(1),
            base_array_layer: level.layer,
            array_layer_count: Some(1),
            ..Default::default()
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
    }
}

/// DXC from the Windows SDK, or the choice in `WGPU_DX12_COMPILER`.
fn dx12_compiler() -> wgpu::Dx12Compiler {
    if let Some(compiler) = wgpu::Dx12Compiler::from_env() {
        return compiler;
    }
    let dxc_path = crate::dxc_folder().join("dxcompiler.dll");
    if dxc_path.exists() {
        wgpu::Dx12Compiler::DynamicDxc {
            dxc_path: dxc_path.display().to_string(),
        }
    } else {
        wgpu::Dx12Compiler::Fxc
    }
}

fn extent(size: [u32; 3]) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: size[0],
        height: size[1],
        depth_or_array_layers: size[2],
    }
}

fn buffer_type(ty: wgpu::BufferBindingType) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty,
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

fn texture_format(format: Format) -> wgpu::TextureFormat {
    match format {
        Format::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
        Format::Rgba16f => wgpu::TextureFormat::Rgba16Float,
        Format::Rgba32f => wgpu::TextureFormat::Rgba32Float,
        Format::Rg32f => wgpu::TextureFormat::Rg32Float,
        Format::R32f => wgpu::TextureFormat::R32Float,
        Format::Rgba32u => wgpu::TextureFormat::Rgba32Uint,
        Format::Rgba32i => wgpu::TextureFormat::Rgba32Sint,
        Format::R32u => wgpu::TextureFormat::R32Uint,
        Format::R32i => wgpu::TextureFormat::R32Sint,
        Format::Depth32f => wgpu::TextureFormat::Depth32Float,
    }
}

fn view_dimension(dim: ImageDimension, arrayed: bool) -> wgpu::TextureViewDimension {
    match (dim, arrayed) {
        (ImageDimension::D1, _) => wgpu::TextureViewDimension::D1,
        (ImageDimension::D2, false) => wgpu::TextureViewDimension::D2,
        (ImageDimension::D2, true) => wgpu::TextureViewDimension::D2Array,
        (ImageDimension::D3, _) => wgpu::TextureViewDimension::D3,
        (ImageDimension::Cube, false) => wgpu::TextureViewDimension::Cube,
        (ImageDimension::Cube, true) => wgpu::TextureViewDimension::CubeArray,
    }
}

/// Calls `visit` with the binding and type of a value or of each struct member.
fn bindings<'m>(
    module: &'m naga::Module,
    binding: Option<&'m naga::Binding>,
    ty: naga::Handle<naga::Type>,
    visit: &mut dyn FnMut(&'m naga::Binding, &'m TypeInner),
) {
    let inner = &module.types[ty].inner;
    if let Some(binding) = binding {
        visit(binding, inner);
    } else if let TypeInner::Struct { members, .. } = inner {
        for m in members {
            bindings(module, m.binding.as_ref(), m.ty, visit);
        }
    }
}

fn scalar_and_size(ty: &TypeInner) -> (Scalar, u32) {
    let scalar = |s: &naga::Scalar| match s.kind {
        ScalarKind::Sint => Scalar::I32,
        ScalarKind::Uint => Scalar::U32,
        _ => Scalar::F32,
    };
    match ty {
        TypeInner::Vector { size, scalar: s } => (scalar(s), *size as u32),
        TypeInner::Scalar(s) => (scalar(s), 1),
        _ => (Scalar::F32, 1),
    }
}

fn parse(program: &Program) -> Result<naga::Module, Failure> {
    naga::front::wgsl::parse_str(&program.wgsl)
        .map_err(|e| Failure::new(Class::WgslInvalid, e.emit_to_string(&program.wgsl)))
}

fn vertex_format(element: &[Scalar]) -> wgpu::VertexFormat {
    use wgpu::VertexFormat as F;
    let formats = match element.first() {
        Some(Scalar::I32) => [F::Sint32, F::Sint32x2, F::Sint32x3, F::Sint32x4],
        Some(Scalar::U32) => [F::Uint32, F::Uint32x2, F::Uint32x3, F::Uint32x4],
        _ => [F::Float32, F::Float32x2, F::Float32x3, F::Float32x4],
    };
    formats[element.len().clamp(1, 4) - 1]
}

/// The type and the component mask of each render target the shader writes.
fn targets_of(module: &naga::Module, function: &naga::Function) -> BTreeMap<u32, (Scalar, u32)> {
    let mut targets = BTreeMap::new();
    if let Some(result) = &function.result {
        bindings(
            module,
            result.binding.as_ref(),
            result.ty,
            &mut |binding, ty| {
                if let naga::Binding::Location { location, .. } = binding {
                    let (scalar, size) = scalar_and_size(ty);
                    targets.insert(*location, (scalar, (1 << size) - 1));
                }
            },
        );
    }
    targets
}

/// The value of an input at each corner of the full-screen triangle.
pub fn corners(value: [Ramp; 4]) -> [[f32; 4]; 3] {
    VERTEX_UV.map(|[u, v]| value.map(|r| r.at(u, v)))
}

/// The vertex shader for a full-screen triangle that writes every input of the
/// fragment shader `function`.
fn vertex_shader(
    module: &naga::Module,
    function: &naga::Function,
    case: &Case,
    program: &Program,
) -> String {
    let mut fields = String::new();
    let mut stores = String::new();
    for argument in &function.arguments {
        bindings(
            module,
            argument.binding.as_ref(),
            argument.ty,
            &mut |binding, ty| {
                let naga::Binding::Location {
                    location,
                    interpolation,
                    ..
                } = binding
                else {
                    return;
                };
                let (scalar, size) = scalar_and_size(ty);
                let scalar = match scalar {
                    Scalar::I32 => "i32",
                    Scalar::U32 | Scalar::Bool => "u32",
                    Scalar::F32 => "f32",
                };
                let ty = match size {
                    1 => scalar.to_string(),
                    n => format!("vec{n}<{scalar}>"),
                };
                let interpolation = match interpolation {
                    Some(naga::Interpolation::Flat) => "@interpolate(flat) ",
                    Some(naga::Interpolation::Linear) => "@interpolate(linear) ",
                    _ => "",
                };
                let semantic = program.semantics.get(location).map_or("", String::as_str);
                let corners = corners(case.input(semantic)).map(|corner| {
                    let parts: Vec<String> = corner[..size as usize]
                        .iter()
                        .map(|c| format!("{scalar}({c:?})"))
                        .collect();
                    format!("{ty}({})", parts.join(", "))
                });
                let _ = writeln!(
                    fields,
                    "@location({location}) {interpolation}v{location}: {ty},"
                );
                let _ = writeln!(
                    stores,
                    "var c{location} = array<{ty}, 3>({});\nout.v{location} = c{location}[i];",
                    corners.join(", ")
                );
            },
        );
    }
    format!(
        "struct Out {{
@builtin(position) position: vec4<f32>,
{fields}}}
@vertex fn vs(@builtin(vertex_index) i: u32) -> Out {{
let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
var out: Out;
out.position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.5, 1.0);
{stores}return out;
}}
"
    )
}
