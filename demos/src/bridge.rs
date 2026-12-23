//! Turns the `Reflection` of wgslift into what wgpu needs. This file depends on nothing
//! else in this crate, so it can be copied into an engine.

use wgpu::{BindingResource, ShaderStages};
use wgslift::Reflection;
use wgslift::reflection::{
    Binding, BindingKind, Feature, Layout, LayoutType, Member, SampleType, SamplerType, ScalarType,
    StorageAccess, TextureDimension, TextureFormat,
};

/// The features and limits that a device needs for a set of shaders.
#[derive(Debug, Clone, Default)]
pub struct Needs {
    pub features: wgpu::Features,
    pub limits: wgpu::Limits,
}

impl Needs {
    /// Adds what a translated shader needs.
    pub fn add(&mut self, reflection: &Reflection) -> Result<(), String> {
        for feature in &reflection.features {
            self.features |= match feature {
                Feature::PrimitiveIndex => wgpu::Features::PRIMITIVE_INDEX,
                Feature::ClipDistances => wgpu::Features::CLIP_DISTANCES,
                Feature::Subgroups => wgpu::Features::SUBGROUP,
                Feature::TextureFormatsTier1 | Feature::TextureFormatsTier2 => {
                    wgpu::Features::TEXTURE_FORMAT_16BIT_NORM
                        | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
                }
                Feature::Bgra8UnormStorage => wgpu::Features::BGRA8UNORM_STORAGE,
                other => return Err(format!("unknown feature `{}`", other.name())),
            };
        }
        let l = &mut self.limits;
        for needed in &reflection.limits {
            let limit = match needed.name.as_str() {
                "maxUniformBufferBindingSize" => {
                    let size = l.max_uniform_buffer_binding_size.max(needed.value.into());
                    l.max_uniform_buffer_binding_size = size;
                    continue;
                }
                "maxBindGroups" => &mut l.max_bind_groups,
                "maxBindingsPerBindGroup" => &mut l.max_bindings_per_bind_group,
                "maxUniformBuffersPerShaderStage" => &mut l.max_uniform_buffers_per_shader_stage,
                "maxStorageBuffersPerShaderStage" => &mut l.max_storage_buffers_per_shader_stage,
                "maxSampledTexturesPerShaderStage" => &mut l.max_sampled_textures_per_shader_stage,
                "maxStorageTexturesPerShaderStage" => &mut l.max_storage_textures_per_shader_stage,
                "maxSamplersPerShaderStage" => &mut l.max_samplers_per_shader_stage,
                "maxVertexAttributes" => &mut l.max_vertex_attributes,
                "maxInterStageShaderVariables" => &mut l.max_inter_stage_shader_variables,
                "maxComputeWorkgroupStorageSize" => &mut l.max_compute_workgroup_storage_size,
                "maxComputeInvocationsPerWorkgroup" => &mut l.max_compute_invocations_per_workgroup,
                "maxComputeWorkgroupSizeX" => &mut l.max_compute_workgroup_size_x,
                "maxComputeWorkgroupSizeY" => &mut l.max_compute_workgroup_size_y,
                "maxComputeWorkgroupSizeZ" => &mut l.max_compute_workgroup_size_z,
                other => return Err(format!("unknown limit `{other}`")),
            };
            *limit = (*limit).max(needed.value);
        }
        Ok(())
    }
}

/// The layouts of one pipeline, for all of its stages.
#[derive(Debug)]
pub struct Interface {
    pub layout: wgpu::PipelineLayout,
    groups: Vec<wgpu::BindGroupLayout>,
    bindings: Vec<(Binding, ShaderStages)>,
}

impl Interface {
    /// With `Bindings::Packed` each stage needs its own `Options::group`, because wgslift
    /// then counts the bindings of every shader from 0.
    pub fn new(
        device: &wgpu::Device,
        stages: &[(ShaderStages, &Reflection)],
    ) -> Result<Interface, String> {
        let mut bindings: Vec<(Binding, ShaderStages)> = Vec::new();
        for (stage, reflection) in stages {
            for binding in &reflection.bindings {
                let same = |b: &Binding| (b.group, b.binding) == (binding.group, binding.binding);
                match bindings.iter_mut().find(|(known, _)| same(known)) {
                    Some((known, stages)) if known == binding => *stages |= *stage,
                    Some((known, _)) => {
                        return Err(format!(
                            "`{}` and `{}` share @group({}) @binding({})",
                            known.name, binding.name, binding.group, binding.binding
                        ));
                    }
                    None => bindings.push((binding.clone(), *stage)),
                }
            }
        }
        let count = bindings.iter().map(|(b, _)| b.group + 1).max();
        let mut groups = Vec::new();
        for group in 0..count.unwrap_or(0) {
            let mut entries = Vec::new();
            for (binding, visibility) in bindings.iter().filter(|(b, _)| b.group == group) {
                entries.push(wgpu::BindGroupLayoutEntry {
                    binding: binding.binding,
                    visibility: *visibility,
                    ty: binding_type(&binding.kind)?,
                    count: None,
                });
            }
            let entries = &entries;
            let descriptor = wgpu::BindGroupLayoutDescriptor {
                label: None,
                entries,
            };
            groups.push(device.create_bind_group_layout(&descriptor));
        }
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &groups.iter().map(Some).collect::<Vec<_>>(),
            immediate_size: 0,
        });
        Ok(Interface {
            layout,
            groups,
            bindings,
        })
    }

    /// Makes the bind groups, in the order of their indexes. The resources are found by
    /// their HLSL name: `a[1]` is an element of an array and `b.counter` the counter of a
    /// buffer. A texture and a sampler can have the same name, as in Direct3D 9. The name
    /// `$Globals@1` is only for group 1, which buffers need whose layout is not the same
    /// in all stages. A resource that no stage uses is skipped.
    pub fn bind(
        &self,
        device: &wgpu::Device,
        resources: &[(&str, BindingResource<'_>)],
    ) -> Result<Vec<wgpu::BindGroup>, String> {
        let mut groups = Vec::new();
        for (group, layout) in (0..).zip(&self.groups) {
            let mut entries = Vec::new();
            for (binding, _) in self.bindings.iter().filter(|(b, _)| b.group == group) {
                let sampler = matches!(binding.kind, BindingKind::Sampler { .. });
                let find = |name: &str| {
                    resources.iter().find(|(known, resource)| {
                        *known == name && matches!(resource, BindingResource::Sampler(_)) == sampler
                    })
                };
                let mut name = resource_name(binding);
                let own = format!("{name}@{group}");
                let mut found = find(&own);
                if self.differs(binding) {
                    name = own;
                } else {
                    found = found.or_else(|| find(&name));
                }
                let (_, resource) = found.ok_or(format!("no resource for `{name}`"))?;
                entries.push(wgpu::BindGroupEntry {
                    binding: binding.binding,
                    resource: resource.clone(),
                });
            }
            groups.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout,
                entries: &entries,
            }));
        }
        Ok(groups)
    }

    /// Another stage has a buffer with the same name and another layout.
    fn differs(&self, binding: &Binding) -> bool {
        let buffer = |b: &Binding| {
            matches!(
                b.kind,
                BindingKind::UniformBuffer { .. } | BindingKind::StorageBuffer { .. }
            )
        };
        let mut others = self.bindings.iter().map(|(b, _)| b);
        buffer(binding)
            && others.any(|b| b.name == binding.name && buffer(b) && b.kind != binding.kind)
    }
}

fn resource_name(binding: &Binding) -> String {
    let mut name = binding.name.clone();
    if let Some(i) = binding.array_index {
        name += &format!("[{i}]");
    }
    if binding.kind == BindingKind::Counter {
        name += ".counter";
    }
    name
}

fn binding_type(kind: &BindingKind) -> Result<wgpu::BindingType, String> {
    let buffer = |ty, size: u32| wgpu::BindingType::Buffer {
        ty,
        has_dynamic_offset: false,
        min_binding_size: wgpu::BufferSize::new(size.into()),
    };
    let storage = |read_only| wgpu::BufferBindingType::Storage { read_only };
    let float = |filterable| wgpu::TextureSampleType::Float { filterable };
    Ok(match kind {
        BindingKind::UniformBuffer { size, .. } => buffer(wgpu::BufferBindingType::Uniform, *size),
        BindingKind::StorageBuffer {
            writable, stride, ..
        } => buffer(storage(!writable), *stride),
        BindingKind::Counter => buffer(storage(false), 4),
        BindingKind::Texture {
            dimension,
            sample_type,
            multisampled,
        } => wgpu::BindingType::Texture {
            sample_type: match sample_type {
                SampleType::Float => float(true),
                SampleType::UnfilterableFloat => float(false),
                SampleType::Sint => wgpu::TextureSampleType::Sint,
                SampleType::Uint => wgpu::TextureSampleType::Uint,
                SampleType::Depth => wgpu::TextureSampleType::Depth,
                other => return Err(format!("unknown sample type {other:?}")),
            },
            view_dimension: view_dimension(*dimension)?,
            multisampled: *multisampled,
        },
        BindingKind::StorageTexture {
            dimension,
            format,
            access,
        } => wgpu::BindingType::StorageTexture {
            access: match access {
                StorageAccess::Read => wgpu::StorageTextureAccess::ReadOnly,
                StorageAccess::Write => wgpu::StorageTextureAccess::WriteOnly,
                StorageAccess::ReadWrite => wgpu::StorageTextureAccess::ReadWrite,
            },
            format: texture_format(*format)?,
            view_dimension: view_dimension(*dimension)?,
        },
        BindingKind::Sampler { sampler_type } => wgpu::BindingType::Sampler(match sampler_type {
            SamplerType::Filtering => wgpu::SamplerBindingType::Filtering,
            SamplerType::NonFiltering => wgpu::SamplerBindingType::NonFiltering,
            SamplerType::Comparison => wgpu::SamplerBindingType::Comparison,
            other => return Err(format!("unknown sampler type {other:?}")),
        }),
        other => return Err(format!("unknown binding {other:?}")),
    })
}

fn view_dimension(dimension: TextureDimension) -> Result<wgpu::TextureViewDimension, String> {
    Ok(match dimension {
        TextureDimension::D1 => wgpu::TextureViewDimension::D1,
        TextureDimension::D2 => wgpu::TextureViewDimension::D2,
        TextureDimension::D2Array => wgpu::TextureViewDimension::D2Array,
        TextureDimension::D3 => wgpu::TextureViewDimension::D3,
        TextureDimension::Cube => wgpu::TextureViewDimension::Cube,
        TextureDimension::CubeArray => wgpu::TextureViewDimension::CubeArray,
        other => return Err(format!("unknown dimension {other:?}")),
    })
}

/// wgpu has the same names.
fn texture_format(format: TextureFormat) -> Result<wgpu::TextureFormat, String> {
    macro_rules! same {
        ($($name:ident)*) => {
            match format {
                $(TextureFormat::$name => wgpu::TextureFormat::$name,)*
                other => return Err(format!("unknown format `{}`", other.name())),
            }
        };
    }
    Ok(same!(
        R8Unorm R8Snorm R8Uint R8Sint R16Unorm R16Snorm R16Uint R16Sint R16Float
        Rg8Unorm Rg8Snorm Rg8Uint Rg8Sint R32Uint R32Sint R32Float
        Rg16Unorm Rg16Snorm Rg16Uint Rg16Sint Rg16Float
        Rgba8Unorm Rgba8Snorm Rgba8Uint Rgba8Sint Bgra8Unorm
        Rgb10a2Uint Rgb10a2Unorm Rg11b10Ufloat Rg32Uint Rg32Sint Rg32Float
        Rgba16Unorm Rgba16Snorm Rgba16Uint Rgba16Sint Rgba16Float
        Rgba32Uint Rgba32Sint Rgba32Float
    ))
}

/// One element of a vertex buffer, like a `D3D11_INPUT_ELEMENT_DESC`.
#[derive(Debug, Clone, Copy)]
pub struct Element {
    pub semantic: &'static str,
    pub format: wgpu::VertexFormat,
    pub offset: u64,
}

impl Element {
    pub const fn new(semantic: &'static str, format: wgpu::VertexFormat, offset: u64) -> Element {
        Element {
            semantic,
            format,
            offset,
        }
    }
}

/// `TANGENT` and `TANGENT0` are the same semantic.
fn semantic(name: &str) -> (String, u32) {
    let base = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let index = name[base.len()..].parse().unwrap_or(0);
    (base.to_ascii_uppercase(), index)
}

/// Finds the location of each element for each vertex buffer. An element that the shader
/// does not read is left out. An input without an element is an error.
pub fn vertex_attributes(
    vertex: &Reflection,
    buffers: &[&[Element]],
) -> Result<Vec<Vec<wgpu::VertexAttribute>>, String> {
    let mut attributes = vec![Vec::new(); buffers.len()];
    for input in &vertex.inputs {
        let Some(shader_location) = input.location else {
            continue;
        };
        let same = |e: &&Element| semantic(e.semantic) == semantic(&input.semantic);
        let mut found = buffers.iter().map(|elements| elements.iter().find(same));
        let buffer = found.clone().position(|e| e.is_some());
        let element = found.find_map(|e| e);
        let (Some(buffer), Some(element)) = (buffer, element) else {
            return Err(format!("no vertex data for `{}`", input.semantic));
        };
        attributes[buffer].push(wgpu::VertexAttribute {
            format: element.format,
            offset: element.offset,
            shader_location,
        });
    }
    Ok(attributes)
}

/// The locations of the outputs of the vertex stage, for the `Options::locations` of the
/// pixel stage. The pixel shader may then read only some of them.
pub fn varying_locations(vertex: &Reflection) -> Vec<(String, u32)> {
    let outputs = vertex.outputs.iter();
    outputs
        .filter_map(|o| Some((o.semantic.clone(), o.location?)))
        .collect()
}

/// Checks that the vertex stage writes every input of the pixel stage at the same
/// location, with the same interpolation and at least as many components. A browser needs
/// the same number of components, wgpu itself does not.
pub fn check_varyings(vertex: &Reflection, pixel: &Reflection) -> Result<(), String> {
    for input in pixel.inputs.iter().filter(|i| i.location.is_some()) {
        let mut outputs = vertex.outputs.iter();
        let output = outputs.find(|o| o.location == input.location);
        let matches = output.is_some_and(|o| {
            semantic(&o.semantic) == semantic(&input.semantic)
                && shape(&o.wgsl_type).0 == shape(&input.wgsl_type).0
                && shape(&o.wgsl_type).1 >= shape(&input.wgsl_type).1
                && o.interpolation == input.interpolation
        });
        if !matches {
            return Err(format!(
                "the pixel shader reads {input:?}, but the vertex shader writes {output:?}"
            ));
        }
    }
    Ok(())
}

/// The scalar and the number of components of a type such as `vec2<f32>`.
fn shape(wgsl_type: &str) -> (&str, u32) {
    let vector = wgsl_type
        .strip_prefix("vec")
        .and_then(|v| v.split_once('<'));
    match vector {
        Some((count, scalar)) => (scalar.trim_end_matches('>'), count.parse().unwrap_or(0)),
        None => (wgsl_type, 1),
    }
}

/// The state of the color targets with these formats. Direct3D keeps a target that the
/// pixel shader does not write, and WebGPU needs an empty write mask for it.
pub fn color_targets(
    pixel: &Reflection,
    formats: &[wgpu::TextureFormat],
) -> Vec<Option<wgpu::ColorTargetState>> {
    let targets = (0..).zip(formats).map(|(i, &format)| {
        let written = pixel.outputs.iter().any(|o| o.location == Some(i));
        Some(wgpu::ColorTargetState {
            format,
            blend: None,
            write_mask: match written {
                true => wgpu::ColorWrites::ALL,
                false => wgpu::ColorWrites::empty(),
            },
        })
    });
    targets.collect()
}

/// The bytes of a uniform buffer. The variables are written by their HLSL names.
#[derive(Debug, Clone)]
pub struct Uniforms {
    buffer: String,
    members: Vec<Member>,
    pub bytes: Vec<u8>,
}

/// A type that a shader has too.
pub trait Scalar: Copy {
    const TYPE: ScalarType;
    fn word(self) -> u32;
}

macro_rules! scalar {
    ($($name:ty, $ty:ident, $value:ident => $word:expr;)*) => {
        $(impl Scalar for $name {
            const TYPE: ScalarType = ScalarType::$ty;
            fn word(self) -> u32 {
                let $value = self;
                $word
            }
        })*
    };
}

scalar! {
    f32, Float, v => v.to_bits();
    i32, Int, v => v.cast_unsigned();
    u32, Uint, v => v;
    bool, Bool, v => v.into();
}

impl Uniforms {
    /// The buffer with this name in the first of the shaders that uses it, with the
    /// initial values of the source or 0. When no shader uses it, it is empty and `set`
    /// does nothing.
    pub fn new<'r>(shaders: impl IntoIterator<Item = &'r Reflection>, name: &str) -> Uniforms {
        let bindings = shaders.into_iter().flat_map(|r| &r.bindings);
        let mut kinds = bindings.filter(|b| b.name == name).map(|b| &b.kind);
        let (size, members) = kinds
            .find_map(|kind| match kind {
                BindingKind::UniformBuffer { size, members } => Some((*size, members.clone())),
                _ => None,
            })
            .unwrap_or_default();
        let mut bytes = vec![0; size as usize];
        for member in &members {
            if let Some(value) = &member.default {
                bytes[member.offset as usize..][..value.len()].copy_from_slice(value);
            }
        }
        Uniforms {
            buffer: name.to_string(),
            members,
            bytes,
        }
    }

    /// Writes all components of a variable, such as `g_eye`, `g_lights[2].color` or a
    /// whole array. A matrix takes its values row by row.
    pub fn set<T: Scalar>(&mut self, path: &str, values: &[T]) -> Result<(), String> {
        if self.members.is_empty() {
            return Ok(());
        }
        let at = format!("`{path}` in `{}`", self.buffer);
        let (offset, layout) =
            find(&self.members, path).ok_or(format!("the shader has no {at}"))?;
        let mut places = Vec::new();
        let mut ty = None;
        components(&layout, offset, &mut |scalar, place| {
            ty.get_or_insert(scalar);
            places.push(place as usize);
        })?;
        if ty != Some(T::TYPE) || places.len() != values.len() {
            return Err(format!(
                "{at} has {} components of type {ty:?}, not {} of type {:?}",
                places.len(),
                values.len(),
                T::TYPE
            ));
        }
        for (place, value) in places.into_iter().zip(values) {
            self.bytes[place..place + 4].copy_from_slice(&value.word().to_le_bytes());
        }
        Ok(())
    }
}

/// The offset and the layout of a path such as `lights[1].color`.
fn find(mut members: &[Member], path: &str) -> Option<(u32, Layout)> {
    let mut offset = 0;
    let mut parts = path.split('.').peekable();
    loop {
        let part = parts.next()?;
        let (name, index) = match part.strip_suffix(']').and_then(|p| p.split_once('[')) {
            Some((name, index)) => (name, Some(index.parse::<u32>().ok()?)),
            None => (part, None),
        };
        let member = members.iter().find(|m| m.name == name)?;
        offset += member.offset;
        let mut layout = &member.layout;
        if let Some(index) = index {
            let LayoutType::Array {
                len,
                stride,
                element,
            } = &layout.ty
            else {
                return None;
            };
            if index >= *len {
                return None;
            }
            offset += index * stride;
            layout = element;
        }
        if parts.peek().is_none() {
            return Some((offset, layout.clone()));
        }
        let LayoutType::Struct { members: inner, .. } = &layout.ty else {
            return None;
        };
        members = inner;
    }
}

/// Visits the type and the offset of each component, a matrix row by row.
fn components(
    layout: &Layout,
    offset: u32,
    visit: &mut impl FnMut(ScalarType, u32),
) -> Result<(), String> {
    match &layout.ty {
        LayoutType::Vector { scalar, components } => {
            (0..u32::from(*components)).for_each(|i| visit(*scalar, offset + i * 4));
        }
        LayoutType::Matrix {
            scalar,
            rows,
            columns,
            stride,
            column_major,
        } => {
            for row in 0..u32::from(*rows) {
                for column in 0..u32::from(*columns) {
                    let (vector, lane) = match column_major {
                        true => (column, row),
                        false => (row, column),
                    };
                    visit(*scalar, offset + vector * stride + lane * 4);
                }
            }
        }
        LayoutType::Array {
            len,
            stride,
            element,
        } => {
            for i in 0..*len {
                components(element, offset + i * stride, visit)?;
            }
        }
        other => return Err(format!("cannot write a whole {other:?}")),
    }
    Ok(())
}
