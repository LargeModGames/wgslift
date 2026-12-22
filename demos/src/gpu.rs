//! A wgpu device, error scopes and reads from the GPU.

use std::time::Duration;

use wgpu::util::DeviceExt;

use crate::bridge::Needs;

pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

/// The back ends that the tests compare on Windows, or the one of the platform.
pub const BACKENDS: &[wgpu::Backends] = if cfg!(windows) {
    &[wgpu::Backends::DX12, wgpu::Backends::VULKAN]
} else {
    &[wgpu::Backends::PRIMARY]
};

impl Gpu {
    /// `Ok(None)` when there is no adapter. Timestamp queries are on when the adapter has them.
    pub fn new(backends: wgpu::Backends, needs: &Needs) -> Result<Option<Gpu>, String> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        descriptor.backends = backends;
        let instance = wgpu::Instance::new(descriptor);
        let options = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        };
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&options)) else {
            return Ok(None);
        };
        let timestamps = adapter.features() & wgpu::Features::TIMESTAMP_QUERY;
        let device = adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: needs.features | timestamps,
            required_limits: needs.limits.clone(),
            ..Default::default()
        });
        let (device, queue) = pollster::block_on(device).map_err(|e| e.to_string())?;
        Ok(Some(Gpu {
            instance,
            adapter,
            device,
            queue,
        }))
    }

    /// Runs `create` and returns the validation error of wgpu, if there is one.
    pub fn checked<T>(&self, create: impl FnOnce() -> T) -> Result<T, String> {
        let internal = self.device.push_error_scope(wgpu::ErrorFilter::Internal);
        let validation = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let value = create();
        let validation = pollster::block_on(validation.pop());
        match validation.or(pollster::block_on(internal.pop())) {
            Some(error) => Err(error.to_string()),
            None => Ok(value),
        }
    }

    pub fn shader(&self, wgsl: &str) -> Result<wgpu::ShaderModule, String> {
        self.checked(|| {
            self.device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: None,
                    source: wgpu::ShaderSource::Wgsl(wgsl.into()),
                })
        })
    }

    pub fn buffer(&self, bytes: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        self.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytes,
                usage: usage | wgpu::BufferUsages::COPY_SRC,
            })
    }

    /// A texture without mips that can be read and written by the CPU too.
    pub fn texture(
        &self,
        size: [u32; 2],
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: size[0].max(1),
                height: size[1].max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: usage | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    }

    pub fn write_texture(&self, texture: &wgpu::Texture, texels: &[u8]) {
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(texels.len() as u32 / texture.height()),
            rows_per_image: None,
        };
        let target = texture.as_image_copy();
        self.queue
            .write_texture(target, texels, layout, texture.size());
    }

    pub fn read(&self, buffer: &wgpu::Buffer) -> Result<Vec<u8>, String> {
        let copy = self.readback(buffer.size());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(buffer, 0, &copy, 0, buffer.size());
        self.queue.submit([encoder.finish()]);
        self.map(&copy)
    }

    /// The texels, row by row without padding.
    pub fn read_texture(&self, texture: &wgpu::Texture) -> Result<Vec<u8>, String> {
        let texel = texture.format().block_copy_size(None).unwrap_or(0);
        let row = texture.width() * texel;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let copy = self.readback(u64::from(padded * texture.height()));
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &copy,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        self.queue.submit([encoder.finish()]);
        let bytes = self.map(&copy)?;
        let rows = bytes.chunks(padded as usize);
        Ok(rows.flat_map(|r| &r[..row as usize]).copied().collect())
    }

    fn readback(&self, size: u64) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        })
    }

    fn map(&self, buffer: &wgpu::Buffer) -> Result<Vec<u8>, String> {
        buffer.map_async(wgpu::MapMode::Read, .., |_| {});
        let wait = wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_secs(30)),
        };
        self.device.poll(wait).map_err(|e| e.to_string())?;
        let view = buffer.get_mapped_range(..).map_err(|e| e.to_string())?;
        Ok(view.to_vec())
    }
}
