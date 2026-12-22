//! Shows the scene in a window.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use wgpu::CurrentSurfaceTexture;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};

use crate::gpu::Gpu;
use crate::scene::{self, Renderer, SPHERE_ID, View};

struct App {
    backends: wgpu::Backends,
    shaders: PathBuf,
    /// The number of frames until the window closes.
    frames: Option<u32>,
    drawn: u32,
    state: Option<State>,
    result: Result<(), String>,
}

struct State {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Rc<Gpu>,
    renderer: Renderer,
    start: Instant,
}

/// Opens the window and draws until it closes.
pub fn run(backends: wgpu::Backends, shaders: PathBuf, frames: Option<u32>) -> Result<(), String> {
    let mut app = App {
        backends,
        shaders,
        frames,
        drawn: 0,
        state: None,
        result: Ok(()),
    };
    let events = EventLoop::new().map_err(|e| e.to_string())?;
    events.run_app(&mut app).map_err(|e| e.to_string())?;
    app.result
}

impl App {
    fn open(&self, events: &ActiveEventLoop) -> Result<State, String> {
        let attributes = Window::default_attributes().with_title("wgslift");
        let window = Arc::new(
            events
                .create_window(attributes)
                .map_err(|e| e.to_string())?,
        );
        let needs = scene::needs(&self.shaders)?;
        let gpu = Rc::new(Gpu::new(self.backends, &needs)?.ok_or("no adapter")?);
        let surface = gpu.instance.create_surface(window.clone());
        let surface = surface.map_err(|e| e.to_string())?;
        let size = window.inner_size();
        let config =
            surface.get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1));
        let mut config = config.ok_or("the adapter cannot draw to the window")?;
        // The tone map writes sRGB values.
        config.format = config.format.remove_srgb_suffix();
        surface.configure(&gpu.device, &config);
        Ok(State {
            renderer: Renderer::new(gpu.clone(), &self.shaders, config.format)?,
            window,
            surface,
            config,
            gpu,
            start: Instant::now(),
        })
    }
}

impl State {
    fn draw(&mut self) -> Result<(), String> {
        let current = self.surface.get_current_texture();
        let suboptimal = matches!(current, CurrentSurfaceTexture::Suboptimal(_));
        let texture = match current {
            CurrentSurfaceTexture::Success(t) | CurrentSurfaceTexture::Suboptimal(t) => t,
            CurrentSurfaceTexture::Timeout | CurrentSurfaceTexture::Occluded => return Ok(()),
            _ => {
                self.surface.configure(&self.gpu.device, &self.config);
                return Ok(());
            }
        };
        let size = [self.config.width, self.config.height];
        let view = View {
            selected: SPHERE_ID,
            ..View::new(size, self.start.elapsed().as_secs_f32())
        };
        let target = texture.texture.create_view(&Default::default());
        self.renderer.draw(&view, &target)?;
        self.gpu.queue.present(texture);
        // DirectX 12 cannot configure a surface that still has a view.
        drop(target);
        if suboptimal {
            self.surface.configure(&self.gpu.device, &self.config);
        }
        Ok(())
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        match self.open(events) {
            Ok(state) => self.state = Some(state),
            Err(error) => {
                self.result = Err(error);
                events.exit();
            }
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(state) = &mut self.state else { return };
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
                (state.config.width, state.config.height) = (size.width, size.height);
                state.surface.configure(&state.gpu.device, &state.config);
            }
            WindowEvent::RedrawRequested => {
                if self.drawn.is_multiple_of(15) {
                    let errors = state.renderer.reload();
                    errors.iter().for_each(|error| eprintln!("{error}"));
                }
                self.drawn += 1;
                self.result = state.draw();
                if self.result.is_err() || self.frames == Some(self.drawn) {
                    events.exit();
                }
                state.window.request_redraw();
            }
            _ => {}
        }
    }
}
