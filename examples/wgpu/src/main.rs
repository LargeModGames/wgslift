//! Draws a triangle with an HLSL vertex and pixel shader and prints the color in its middle.

use std::collections::BTreeMap;
use std::error::Error;

use wgpu::util::DeviceExt;
use wgslift::reflection::{Binding, BindingKind, SampleType, SamplerType, TextureDimension};
use wgslift::{Bindings, Options, Output, Stage, Target};

const HLSL: &str = include_str!("../shaders/triangle.hlsl");
const SIZE: u32 = 64;

/// The layout of the `cbuffer` in C++: 80 bytes.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Frame {
    /// Column by column.
    transform: [[f32; 4]; 4],
    tint: [f32; 3],
    brightness: f32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    position: [f32; 3],
    uv: [f32; 2],
}

fn translate(stage: Stage, entry_point: &str) -> Result<Output, wgslift::Failed> {
    let options = Options {
        stage,
        entry_point: entry_point.to_string(),
        // Both stages find `Frame` at the same place, because `register(b0)` names it.
        bindings: Bindings::Registers(Default::default()),
        target: Target::Naga,
        ..Default::default()
    };
    wgslift::translate("triangle.hlsl", HLSL, options)
}

fn layout_entry(binding: &Binding) -> Result<wgpu::BindGroupLayoutEntry, String> {
    let ty = match &binding.kind {
        BindingKind::UniformBuffer { size, .. } => wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: wgpu::BufferSize::new(u64::from(*size)),
        },
        BindingKind::Texture {
            dimension: TextureDimension::D2,
            sample_type: SampleType::Float,
            multisampled,
        } => wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: *multisampled,
        },
        BindingKind::Sampler {
            sampler_type: SamplerType::Filtering,
        } => wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        other => return Err(format!("`{}` is {other:?}", binding.name)),
    };
    Ok(wgpu::BindGroupLayoutEntry {
        binding: binding.binding,
        visibility: wgpu::ShaderStages::NONE,
        ty,
        count: None,
    })
}

async fn draw(instance: &wgpu::Instance) -> Result<[u8; 4], Box<dyn Error>> {
    let adapter = instance.request_adapter(&Default::default()).await?;
    let (device, queue) = adapter.request_device(&Default::default()).await?;

    // Translate both stages, and make one layout from their reflections.
    let vertex = translate(Stage::Vertex, "vs")?;
    let pixel = translate(Stage::Fragment, "ps")?;
    let mut entries = BTreeMap::new();
    for (output, stage) in [
        (&vertex, wgpu::ShaderStages::VERTEX),
        (&pixel, wgpu::ShaderStages::FRAGMENT),
    ] {
        for binding in &output.reflection.bindings {
            let (known, entry) = entries
                .entry(binding.binding)
                .or_insert((binding, layout_entry(binding)?));
            if *known != binding {
                let (a, b) = (&known.name, &binding.name);
                return Err(format!("`{a}` and `{b}` need different bindings").into());
            }
            entry.visibility |= stage;
        }
    }
    let entries: Vec<_> = entries.into_values().map(|(_, entry)| entry).collect();
    let group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &entries,
    });

    // The names of the bindings are the names in the HLSL.
    let frame = Frame {
        transform: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        tint: [1.0, 0.5, 0.25],
        brightness: 0.8,
    };
    let frame = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Frame"),
        contents: bytemuck::bytes_of(&frame),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let image = device.create_texture_with_data(
        &queue,
        &texture(1, wgpu::TextureUsages::TEXTURE_BINDING),
        Default::default(),
        &[255; 4],
    );
    let image = image.create_view(&Default::default());
    let nearest = device.create_sampler(&Default::default());
    let bindings = vertex
        .reflection
        .bindings
        .iter()
        .chain(&pixel.reflection.bindings);
    let resources: BTreeMap<u32, wgpu::BindingResource> = bindings
        .map(|b| {
            let resource = match b.name.as_str() {
                "Frame" => frame.as_entire_binding(),
                "image" => wgpu::BindingResource::TextureView(&image),
                "nearest" => wgpu::BindingResource::Sampler(&nearest),
                other => unreachable!("the shader has no `{other}`"),
            };
            (b.binding, resource)
        })
        .collect();
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &group_layout,
        entries: &resources
            .into_iter()
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
            .collect::<Vec<_>>(),
    });

    let module = |output: &Output| {
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(output.wgsl.as_str().into()),
        })
    };
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: Some(
            &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(&group_layout)],
                immediate_size: 0,
            }),
        ),
        vertex: wgpu::VertexState {
            module: &module(&vertex),
            entry_point: Some(&vertex.reflection.entry_point),
            compilation_options: Default::default(),
            // The locations count the inputs in the order of the HLSL.
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2],
            })],
        },
        primitive: wgpu::PrimitiveState {
            // Direct3D counts a clockwise triangle as front.
            front_face: wgpu::FrontFace::Cw,
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module(&pixel),
            entry_point: Some(&pixel.reflection.entry_point),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
        }),
        multiview_mask: None,
        cache: None,
    });

    let vertices = [
        ([-1.0, -1.0], [0.0, 1.0]),
        ([0.0, 1.0], [0.5, 0.0]),
        ([1.0, -1.0], [1.0, 1.0]),
    ]
    .map(|([x, y], uv)| Vertex {
        position: [x, y, 0.5],
        uv,
    });
    let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: bytemuck::cast_slice(&vertices),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
    let target = device.create_texture(&texture(SIZE, usage));
    let mut encoder = device.create_command_encoder(&Default::default());
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &target.create_view(&Default::default()),
            depth_slice: None,
            resolve_target: None,
            ops: Default::default(),
        })],
        ..Default::default()
    });
    pass.set_pipeline(&pipeline);
    pass.set_bind_group(0, &group, &[]);
    pass.set_vertex_buffer(0, vertices.slice(..));
    pass.draw(0..3, 0..1);
    drop(pass);

    // Read the image. A row of 64 texels has 256 bytes, as copies need it.
    let copy = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(SIZE * SIZE * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &copy,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIZE * 4),
                rows_per_image: None,
            },
        },
        target.size(),
    );
    queue.submit([encoder.finish()]);
    copy.map_async(wgpu::MapMode::Read, .., |_| {});
    device.poll(wgpu::PollType::wait_indefinitely())?;
    let texels = copy.get_mapped_range(..)?.to_vec();
    let middle = ((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize;
    Ok(texels[middle..middle + 4].try_into()?)
}

fn texture(size: u32, usage: wgpu::TextureUsages) -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let descriptor = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    let color = pollster::block_on(draw(&wgpu::Instance::new(descriptor)))?;
    println!("{color:?}");
    Ok(())
}

/// wgpu checks every object also with the back end that draws nothing, so this needs no GPU.
#[test]
fn wgpu_accepts_the_layouts_and_the_shaders() {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wgpu::Backends::NOOP;
    descriptor.backend_options.noop = wgpu::NoopBackendOptions::enabled();
    let color = pollster::block_on(draw(&wgpu::Instance::new(descriptor)));
    color.expect("wgpu reports no error");
}
