//! A compute shader with its pipeline.

use std::time::{Duration, Instant};

use wgpu::ShaderStages;
use wgslift::{Dialect, Output, Reflection, Stage};

use crate::bridge::{Interface, Uniforms};
use crate::gpu::Gpu;
use crate::shaders::Sources;

pub struct Kernel {
    pub reflection: Reflection,
    /// The time that wgslift took.
    pub translation: Duration,
    /// The time that wgpu and the driver took.
    pub creation: Duration,
    interface: Interface,
    pipeline: wgpu::ComputePipeline,
}

impl Kernel {
    pub fn new(
        gpu: &Gpu,
        sources: &mut Sources,
        file: &str,
        entry: &str,
        bounds_checks: bool,
    ) -> Result<Kernel, String> {
        let start = Instant::now();
        let output = Kernel::translate(sources, file, entry, bounds_checks)?;
        let translation = start.elapsed();
        Kernel::from_wgsl(gpu, &output.wgsl, output.reflection, translation)
    }

    pub fn translate(
        sources: &mut Sources,
        file: &str,
        entry: &str,
        bounds_checks: bool,
    ) -> Result<Output, String> {
        sources.translate(file, |options| {
            options.stage = Stage::Compute;
            options.entry_point = entry.to_string();
            options.dialect = Dialect::modern();
            options.bounds_checks = bounds_checks;
        })
    }

    /// The same interface with WGSL that was written by hand.
    pub fn by_hand(&self, gpu: &Gpu, wgsl: &str) -> Result<Kernel, String> {
        Kernel::from_wgsl(gpu, wgsl, self.reflection.clone(), Duration::ZERO)
    }

    fn from_wgsl(
        gpu: &Gpu,
        wgsl: &str,
        reflection: Reflection,
        translation: Duration,
    ) -> Result<Kernel, String> {
        let start = Instant::now();
        let stages = [(ShaderStages::COMPUTE, &reflection)];
        let interface = gpu.checked(|| Interface::new(&gpu.device, &stages))??;
        let module = gpu.shader(wgsl)?;
        let pipeline = gpu.checked(|| {
            gpu.device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(&reflection.entry_point),
                    layout: Some(&interface.layout),
                    module: &module,
                    entry_point: Some(&reflection.entry_point),
                    compilation_options: Default::default(),
                    cache: None,
                })
        })?;
        Ok(Kernel {
            reflection,
            translation,
            creation: start.elapsed(),
            interface,
            pipeline,
        })
    }

    pub fn uniforms(&self, name: &str) -> Uniforms {
        Uniforms::new([&self.reflection], name)
    }

    /// Adds a dispatch that covers `size` threads.
    pub fn dispatch(
        &self,
        gpu: &Gpu,
        pass: &mut wgpu::ComputePass<'_>,
        resources: &[(&str, wgpu::BindingResource<'_>)],
        size: [u32; 3],
    ) -> Result<(), String> {
        pass.set_pipeline(&self.pipeline);
        for (index, group) in (0..).zip(self.interface.bind(&gpu.device, resources)?) {
            pass.set_bind_group(index, &group, &[]);
        }
        let group = self.reflection.workgroup_size.unwrap_or([1; 3]);
        let [x, y, z] = std::array::from_fn(|i| size[i].div_ceil(group[i]));
        pass.dispatch_workgroups(x, y, z);
        Ok(())
    }
}
