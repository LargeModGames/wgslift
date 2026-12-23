use std::error::Error;
use std::fs::File;
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;

use demos::gpu::Gpu;
use demos::scene::{self, Renderer, View};
use demos::{compute, shaders, window};

const USAGE: &str = "usage: demos scene [--frames <n>] [--png <file>] [--backend dx12|vulkan|metal]
       demos compute [--backend dx12|vulkan|metal]";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args().skip(1);
    let demo = arguments.next();
    let (mut frames, mut png, mut backends) = (None, None, wgpu::Backends::PRIMARY);
    while let Some(argument) = arguments.next() {
        let value = arguments.next().ok_or(USAGE)?;
        match argument.as_str() {
            "--frames" => frames = Some(value.parse::<u32>()?),
            "--png" => png = Some(value),
            "--backend" => backends = wgpu::Backends::from_comma_list(&value),
            _ => return Err(USAGE.into()),
        }
    }
    let folder = Path::new(shaders::FOLDER);
    match (demo.as_deref(), png) {
        (Some("scene"), None) => window::run(backends, folder.to_path_buf(), frames)?,
        (Some("scene"), Some(png)) => {
            let gpu = Gpu::new(backends, &scene::needs(folder)?)?.ok_or("no adapter")?;
            let format = wgpu::TextureFormat::Rgba8Unorm;
            let mut renderer = Renderer::new(Rc::new(gpu), folder, format)?;
            let time = frames.unwrap_or(1).saturating_sub(1) as f32 / 60.0;
            let view = View::new([1280, 720], time);
            let image = renderer.capture(&view)?;
            let mut encoder = png::Encoder::new(File::create(png)?, view.size[0], view.size[1]);
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header()?;
            writer.write_image_data(image.color.as_flattened())?;
        }
        (Some("compute"), None) => {
            let gpu = Gpu::new(backends, &Default::default())?.ok_or("no adapter")?;
            compute::report(&gpu, folder, 101)?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
