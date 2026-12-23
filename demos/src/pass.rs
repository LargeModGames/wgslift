//! A vertex shader and a pixel shader with their pipeline.

use wgpu::{BindingResource, CompareFunction, ShaderStages, TextureFormat, VertexStepMode};
use wgslift::{Dialect, Output, Reflection, Stage};

use crate::assets::{INSTANCE, INSTANCE_SIZE, VERTEX, VERTEX_SIZE};
use crate::bridge::{
    Interface, check_varyings, color_targets, varying_locations, vertex_attributes,
};
use crate::gpu::Gpu;
use crate::shaders::Sources;

/// What makes a pipeline: the HLSL and the state that Direct3D sets outside of it.
#[derive(Clone)]
pub struct Recipe {
    pub file: &'static str,
    pub defines: &'static [&'static str],
    pub vertex: &'static str,
    pub pixel: Option<&'static str>,
    pub formats: Vec<TextureFormat>,
    pub depth: Option<CompareFunction>,
}

impl Recipe {
    /// Translates the two stages on their own. Each one gets its own bind group, and the
    /// pixel shader takes the locations of the vertex shader.
    pub fn translate(&self, sources: &mut Sources) -> Result<Vec<Output>, String> {
        let defines = self.defines.iter();
        let defines: Vec<_> = defines.map(|d| (d.to_string(), "1".to_string())).collect();
        let mut translate = |stage, entry: &str, group, locations| {
            sources.translate(self.file, |options| {
                options.stage = stage;
                options.entry_point = entry.to_string();
                options.dialect = Dialect::d3d11();
                options.defines = defines.clone();
                options.group = group;
                options.locations = locations;
            })
        };
        let mut outputs = vec![translate(Stage::Vertex, self.vertex, 0, Vec::new())?];
        if let Some(entry) = self.pixel {
            let locations = varying_locations(&outputs[0].reflection);
            outputs.push(translate(Stage::Fragment, entry, 1, locations)?);
            check_varyings(&outputs[0].reflection, &outputs[1].reflection)?;
        }
        Ok(outputs)
    }
}

pub struct Pass {
    pub vertex: Reflection,
    /// Empty without a pixel shader.
    pub pixel: Reflection,
    interface: Interface,
    pipeline: wgpu::RenderPipeline,
}

impl Pass {
    pub fn new(gpu: &Gpu, sources: &mut Sources, recipe: &Recipe) -> Result<Pass, String> {
        let outputs = recipe.translate(sources)?;
        let modules = outputs.iter().map(|o| gpu.shader(&o.wgsl));
        let modules = modules.collect::<Result<Vec<_>, _>>()?;
        let mut reflections = outputs.into_iter().map(|o| o.reflection);
        let vertex = reflections.next().unwrap_or_default();
        let pixel = reflections.next().unwrap_or_default();

        let stages = [
            (ShaderStages::VERTEX, &vertex),
            (ShaderStages::FRAGMENT, &pixel),
        ];
        let interface = gpu.checked(|| Interface::new(&gpu.device, &stages))??;
        let targets = color_targets(&pixel, &recipe.formats);
        let attributes = vertex_attributes(&vertex, &[VERTEX, INSTANCE])?;
        let buffer = |i: usize, array_stride, step_mode| {
            (!attributes[i].is_empty()).then(|| wgpu::VertexBufferLayout {
                array_stride,
                step_mode,
                attributes: &attributes[i],
            })
        };
        let descriptor = wgpu::RenderPipelineDescriptor {
            label: Some(recipe.pixel.unwrap_or(recipe.vertex)),
            layout: Some(&interface.layout),
            vertex: wgpu::VertexState {
                module: &modules[0],
                entry_point: Some(&vertex.entry_point),
                compilation_options: Default::default(),
                buffers: &[
                    buffer(0, VERTEX_SIZE, VertexStepMode::Vertex),
                    buffer(1, INSTANCE_SIZE, VertexStepMode::Instance),
                ],
            },
            primitive: wgpu::PrimitiveState {
                front_face: wgpu::FrontFace::Cw,
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: recipe.depth.map(|compare| wgpu::DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(compare),
                stencil: Default::default(),
                // A pass without a pixel shader draws a shadow map.
                bias: wgpu::DepthBiasState {
                    constant: if recipe.pixel.is_none() { 2 } else { 0 },
                    slope_scale: if recipe.pixel.is_none() { 2.0 } else { 0.0 },
                    clamp: 0.0,
                },
            }),
            multisample: Default::default(),
            fragment: modules.get(1).map(|module| wgpu::FragmentState {
                module,
                entry_point: Some(&pixel.entry_point),
                compilation_options: Default::default(),
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        };
        let pipeline = gpu.checked(|| gpu.device.create_render_pipeline(&descriptor))?;
        Ok(Pass {
            vertex,
            pixel,
            interface,
            pipeline,
        })
    }

    pub fn bind(
        &self,
        gpu: &Gpu,
        pass: &mut wgpu::RenderPass<'_>,
        resources: &[(&str, BindingResource<'_>)],
    ) -> Result<(), String> {
        pass.set_pipeline(&self.pipeline);
        for (index, group) in (0..).zip(self.interface.bind(&gpu.device, resources)?) {
            pass.set_bind_group(index, &group, &[]);
        }
        Ok(())
    }
}
