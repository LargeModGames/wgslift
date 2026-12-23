//! What the WGSL of each pipeline costs in wgpu: making the pipeline object (`create`), and
//! running three shaders of our own (`run`). Nothing else may use the graphics card.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use wgpu::util::DeviceExt;

use crate::coverage::{LIMIT, Row, entries_of_stage, entry_point};
use crate::log::{Run, today};
use crate::quiet::Quiet;
use crate::shaders::{self, Listed, Shader};
use crate::stats::{Random, SEED};
use crate::tools::{Command, End, Files, Pipeline, Tools};
use crate::totals::{common, modern};

/// The card is given back after this time.
const LONGEST: Duration = Duration::from_secs(270);
/// A shader with a slower pipeline object is left out for every pipeline: it would use up the
/// time of all others.
pub const SLOW: Duration = Duration::from_secs(1);
/// Rounds that are not recorded.
const WARM_UP: usize = 2;
/// wgpu on Direct3D 12 gives its HLSL to one of two compilers, and the times depend on it. So
/// each one has its own table.
pub const BACKENDS: [&str; 3] = ["dx12-dxc", "dx12-fxc", "vulkan"];
/// The second row of wgslift.
pub const UNCHECKED: &str = "wgslift --no-bounds-checks";
const NO_CHECKS: &str = "--no-bounds-checks";

pub struct Options {
    /// The file `shaders.jsonl` of `corpus export`, for `create`.
    pub shaders: Option<PathBuf>,
    /// The folder with the shaders of `run`.
    pub own: PathBuf,
    pub results: PathBuf,
    pub work: PathBuf,
    pub note: String,
    pub table: String,
    pub backend: String,
    pub warp: bool,
    /// Measures `create` on a busy machine too, only to try the program.
    pub busy: bool,
    pub limit: usize,
    pub rounds: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Sample {
    pub tool: String,
    pub shader: String,
    pub round: usize,
    /// Reading and validating the WGSL, only in `create`.
    pub module_ns: u64,
    /// The pipeline object in `create`, the compute pass on the card in `run`.
    pub ns: u64,
}

/// `gpu-<table>-<backend>.json`, with a backend of `BACKENDS`.
#[derive(Debug, Serialize, Deserialize)]
pub struct Card {
    pub table: String,
    pub backend: String,
    pub adapter: String,
    pub driver: String,
    pub date: String,
    pub note: String,
    pub samples: Vec<Sample>,
    /// The pipeline, the shader and the message of wgpu, or the wrong result.
    pub failed: Vec<(String, String, String)>,
    /// The shaders that `SLOW` leaves out.
    pub slow: Vec<String>,
    /// The largest part of the processor time that other programs used in a round of `create`,
    /// and whether each round was quiet. `run` has the clock of the card.
    pub load: Option<(f64, bool)>,
}

struct Gpu {
    info: wgpu::AdapterInfo,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// The WGSL of one pipeline for one shader.
struct Text {
    tool: String,
    shader: String,
    wgsl: String,
    /// The name of the entry point in the WGSL.
    entry: String,
}

pub fn run(tools: &Tools, options: &Options) -> Result<(), String> {
    if !BACKENDS.contains(&options.backend.as_str()) {
        return Err(format!("--backend is one of {}", BACKENDS.join(", ")));
    }
    Run::open(&options.results, tools, "")?;
    let files = Files::new(options.work.join("gpu"))?;
    let (mut slow, mut load) = (Vec::new(), None);
    let (samples, failed, info) = match options.table.as_str() {
        "create" => create(tools, options, &files, &mut slow, &mut load)?,
        "run" => run_own(tools, options, &files)?,
        other => return Err(format!("`{other}` is not a table: create or run")),
    };
    for (tool, shader, message) in &failed {
        eprintln!("{tool} {shader}: {message}");
    }
    let card = Card {
        table: options.table.clone(),
        backend: options.backend.clone(),
        adapter: info.name,
        driver: format!("{} {}", info.driver, info.driver_info),
        date: today(),
        note: options.note.clone(),
        samples,
        failed,
        slow,
        load,
    };
    let name = format!("gpu-{}-{}.json", options.table, options.backend);
    crate::log::write(&options.results.join(name), &card)
}

type Measured = (
    Vec<Sample>,
    Vec<(String, String, String)>,
    wgpu::AdapterInfo,
);

/// The compute shaders that every pipeline translates, with a new device in each round. Every
/// object gets its own name for the entry point. wgpu keeps compiled HLSL and the driver keeps
/// its results, so a second pipeline with the same text would cost nothing.
fn create(
    tools: &Tools,
    options: &Options,
    files: &Files,
    slow: &mut Vec<String>,
    load: &mut Option<(f64, bool)>,
) -> Result<Measured, String> {
    let file = options.results.join("shaders.jsonl");
    let listed: Vec<Listed> = shaders::listed(&file, &tools.manifest.family)?;
    let languages = shaders::by_id(&listed);
    let rows: Vec<Row> = shaders::lines(&options.results.join("coverage.jsonl"))?;
    let names: Vec<&str> = tools.pipelines().map(|p| p.name.as_str()).collect();
    let export = options.shaders.as_ref().ok_or("--shaders is missing")?;
    let all = shaders::read(export, &tools.manifest.project)?;
    let all: HashMap<&str, &Shader> = all.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut texts = Vec::new();
    let ids = common(&modern(&rows, &listed), &names);
    let compute = ids.iter().filter_map(|id| all.get(id.as_str()));
    for shader in compute.filter(|s| s.stage == "compute").take(options.limit) {
        let mut shader = (*shader).clone();
        shader.language = languages[shader.id.as_str()].language.clone();
        for pipeline in tools.pipelines() {
            let more = &pipeline.step[0].more;
            let text = |tool: &str, more: &str| {
                let wgsl = translate(tools, &shader, &pipeline.command, more, files)?;
                let listing = pipeline.entries.as_slice();
                let listing = match listing.is_empty() {
                    true => None,
                    false => Some(translate(tools, &shader, listing, "", files)?),
                };
                Text::new(tool, &shader.id, &shader, wgsl, listing.as_deref())
            };
            texts.push(text(&pipeline.name, more)?);
            if pipeline.name == "wgslift" {
                texts.push(text(UNCHECKED, NO_CHECKS)?);
            }
        }
    }
    let salt = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |t| t.as_secs());
    let (mut samples, mut failed) = (Vec::new(), Vec::new());
    let (mut info, mut number) = (None, 0);
    let quiet = Quiet {
        busy: options.busy,
        ..Quiet::default()
    };
    // Without the time to wait for a quiet machine, which does not use the card.
    let mut used = Duration::ZERO;
    for round in 0..WARM_UP + options.rounds.unwrap_or(8) {
        Random(SEED + round as u64).shuffle(&mut texts);
        let (new, now) = quiet.round("create", || {
            let start = Instant::now();
            let gpu = Gpu::new(tools, options)?;
            info = Some(gpu.info.clone());
            let mut new = Vec::new();
            for text in &texts {
                let known = |(tool, shader, _): &(String, String, String)| {
                    (tool, shader) == (&text.tool, &text.shader)
                };
                if slow.contains(&text.shader) || failed.iter().any(known) {
                    continue;
                }
                if used + start.elapsed() > LONGEST {
                    return Ok(None);
                }
                number += 1;
                let entry = format!("main_{salt}_{number}");
                let old = format!("fn {}(", text.entry);
                let wgsl = text.wgsl.replacen(&old, &format!("fn {entry}("), 1);
                match gpu.pipeline(&wgsl, &entry) {
                    Ok((_, [_, pipeline])) if pipeline > SLOW => slow.push(text.shader.clone()),
                    Ok((_, [module, pipeline])) => new.push((text, module, pipeline)),
                    Err(message) => failed.push((text.tool.clone(), text.shader.clone(), message)),
                }
            }
            used += start.elapsed();
            Ok(Some(new))
        })?;
        // Only complete rounds count.
        let Some(new) = new else {
            eprintln!("stopped in round {} after {LONGEST:?}", round + 1);
            break;
        };
        if round >= WARM_UP {
            let new = new.iter();
            samples.extend(new.map(|(t, m, p)| t.sample(round - WARM_UP, *m, *p)));
            let (others, all_quiet) = load.unwrap_or((0.0, true));
            *load = Some((others.max(now.others), all_quiet && now.quiet));
        }
        eprintln!("round {} done after {:.0?}", round + 1, used);
    }
    samples.retain(|s: &Sample| !slow.contains(&s.shader));
    if samples.is_empty() {
        return Err("no complete round".to_string());
    }
    Ok((samples, failed, info.ok_or("no round")?))
}

/// A shader of ours, its data and the check of its result.
struct Case {
    name: &'static str,
    file: &'static str,
    entry: &'static str,
    /// Register `b0`, padded for every layout.
    constants: Vec<u8>,
    inputs: Vec<Data>,
    /// The size of `u0`, which starts with zeros.
    output: Data,
    groups: [u32; 3],
    check: Check,
}

type Check = Box<dyn Fn(&[u8]) -> Result<(), String>>;

enum Data {
    Buffer(Vec<u8>),
    /// `rgba32float`.
    Texture([u32; 2], Vec<u8>),
}

fn run_own(tools: &Tools, options: &Options, files: &Files) -> Result<Measured, String> {
    let gpu = Gpu::new(tools, options)?;
    let (mut samples, mut failed) = (Vec::new(), Vec::new());
    let start = Instant::now();
    for case in [filter(), multiply(), histogram()] {
        let shader = Shader::of_file(
            options.own.join(case.file),
            case.entry,
            "compute",
            "hlsl-2021",
        );
        let steps = |p: &'_ Pipeline| p.step.iter().map(|s| s.more.clone()).collect();
        let pipelines = tools.pipelines().map(|p| (p, p.name.as_str(), steps(p)));
        let first = tools.pipelines().find(|p| p.name == "wgslift");
        let unchecked = first.map(|p| (p, UNCHECKED, vec![NO_CHECKS.to_string()]));
        let resources = case.resources(&gpu);
        let mut ready = Vec::new();
        for (pipeline, name, steps) in pipelines.chain(unchecked) {
            let make = |more: &String| {
                let wgsl = translate(tools, &shader, &pipeline.command, more, files)?;
                let text = Text::new(name, case.name, &shader, wgsl, None)?;
                let own_numbers = pipeline.names;
                let (pipeline, _) = gpu.pipeline(&text.wgsl, &text.entry)?;
                let group = case.bind(&gpu, &pipeline, &resources, own_numbers)?;
                gpu.pass(&pipeline, &group, case.groups)?;
                // The next pipeline has to write its own result.
                (case.check)(&resources.take(&gpu)?)?;
                Ok::<_, String>((text, pipeline, group))
            };
            let mut messages = Vec::new();
            for more in &steps {
                match make(more) {
                    Ok(made) => {
                        ready.push(made);
                        break;
                    }
                    Err(message) => messages.push(message),
                }
            }
            if messages.len() == steps.len() {
                messages.dedup();
                let messages = messages.join("; then ");
                failed.push((name.to_string(), case.name.to_string(), messages));
            }
        }
        for round in 0..WARM_UP + options.rounds.unwrap_or(60) {
            Random(SEED + round as u64).shuffle(&mut ready);
            for (text, pipeline, group) in &ready {
                let time = gpu.pass(pipeline, group, case.groups)?;
                if round >= WARM_UP {
                    samples.push(text.sample(round - WARM_UP, Duration::ZERO, time));
                }
                if start.elapsed() > LONGEST {
                    return Err(format!("not done after {LONGEST:?}: use fewer rounds"));
                }
            }
        }
        eprintln!("{} done after {:.0?}", case.name, start.elapsed());
    }
    Ok((samples, failed, gpu.info))
}

/// The library of the pinned DXC.
fn dxc(tools: &Tools) -> Result<PathBuf, String> {
    let program = tools.program("dxc").ok_or("no DXC for wgpu")?;
    Ok(program.with_file_name("dxcompiler.dll"))
}

/// What the last of some commands writes, such as the WGSL of a pipeline.
fn translate(
    tools: &Tools,
    shader: &Shader,
    commands: &[Command],
    more: &str,
    files: &Files,
) -> Result<String, String> {
    files.clear();
    for command in commands {
        let done = tools.run(command, shader, more, files, LIMIT)?;
        if done.end != End::Success {
            return Err(format!("{} fails: {:?}", command.tool, done.end));
        }
    }
    std::fs::read_to_string(&files.wgsl).map_err(|e| format!("no WGSL: {e}"))
}

/// The entry point whose name has the same place in a CrossGL text, where the functions of
/// each block such as `compute {` are in the order of the WGSL. CrossTL marks them only when the
/// file has more than one.
fn listed_entry(module: &naga::Module, shader: &Shader, listing: &str) -> Option<usize> {
    let block = match shader.stage.as_str() {
        "pixel" => "fragment {",
        "vertex" => "vertex {",
        _ => "compute {",
    };
    let (mut inside, mut names) = (false, Vec::new());
    for line in listing.lines().map(str::trim) {
        if ["vertex {", "fragment {", "compute {"].contains(&line) {
            inside = line == block;
        }
        if inside && line.contains("@ stage_entry") {
            names.push(line.split('(').next()?.split_whitespace().last()?);
        }
    }
    let own = entries_of_stage(module, &shader.stage);
    let place = names.iter().position(|n| *n == shader.entry)?;
    (own.len() == names.len()).then(|| own[place])
}

impl Text {
    /// `listing` has the names of the entry points when the program gave them others.
    fn new(
        tool: &str,
        name: &str,
        shader: &Shader,
        wgsl: String,
        listing: Option<&str>,
    ) -> Result<Text, String> {
        let module = naga::front::wgsl::parse_str(&wgsl).map_err(|e| e.to_string())?;
        let entry = entry_point(&module, shader)
            .or_else(|| listed_entry(&module, shader, listing?))
            .ok_or_else(|| format!("{tool} {name}: no single entry point"))?;
        Ok(Text {
            tool: tool.into(),
            shader: name.into(),
            entry: module.entry_points[entry].name.clone(),
            wgsl,
        })
    }

    fn sample(&self, round: usize, module: Duration, time: Duration) -> Sample {
        Sample {
            tool: self.tool.clone(),
            shader: self.shader.clone(),
            round,
            module_ns: module.as_nanos() as u64,
            ns: time.as_nanos() as u64,
        }
    }
}

impl Gpu {
    fn new(tools: &Tools, options: &Options) -> Result<Gpu, String> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = match options.backend.as_str() {
            "vulkan" => wgpu::Backends::VULKAN,
            _ => wgpu::Backends::DX12,
        };
        descriptor.flags = wgpu::InstanceFlags::empty();
        // Never the default of wgpu, which takes FXC without a message when it finds no DXC.
        descriptor.backend_options.dx12.shader_compiler = match options.backend.as_str() {
            "dx12-fxc" => wgpu::Dx12Compiler::Fxc,
            _ => wgpu::Dx12Compiler::DynamicDxc {
                dxc_path: dxc(tools)?.display().to_string(),
            },
        };
        let instance = wgpu::Instance::new(descriptor);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: options.warp,
            ..Default::default()
        }))
        .map_err(|e| format!("no adapter: {e}"))?;
        let features = adapter.features() - wgpu::Features::all_experimental_mask();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: features,
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .map_err(|e| format!("no device: {e}"))?;
        // Nothing after this is a result, and another try could hurt the desktop.
        device.set_device_lost_callback(|reason, message| {
            if reason != wgpu::DeviceLostReason::Destroyed {
                eprintln!("the device is lost: {message}");
                std::process::exit(3);
            }
        });
        Ok(Gpu {
            info: adapter.get_info(),
            device,
            queue,
        })
    }

    fn checked<T>(&self, call: impl FnOnce() -> T) -> Result<T, String> {
        use wgpu::ErrorFilter::{Internal, OutOfMemory, Validation};
        let scopes = [OutOfMemory, Internal, Validation].map(|f| self.device.push_error_scope(f));
        let value = call();
        let mut found = None;
        for scope in scopes.into_iter().rev() {
            if let Some(error) = pollster::block_on(scope.pop()) {
                found.get_or_insert(error.to_string());
            }
        }
        found.map_or(Ok(value), Err)
    }

    /// A pipeline object, with the time for the module and the one for the pipeline.
    fn pipeline(
        &self,
        wgsl: &str,
        entry: &str,
    ) -> Result<(wgpu::ComputePipeline, [Duration; 2]), String> {
        self.checked(|| {
            let start = Instant::now();
            let module = self
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: None,
                    source: wgpu::ShaderSource::Wgsl(wgsl.into()),
                });
            let first = start.elapsed();
            let pipeline = self
                .device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: None,
                    layout: None,
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: None,
                });
            (pipeline, [first, start.elapsed() - first])
        })
    }

    /// The time of one compute pass, from the timestamps of the card.
    fn pass(
        &self,
        pipeline: &wgpu::ComputePipeline,
        group: &wgpu::BindGroup,
        [x, y, z]: [u32; 3],
    ) -> Result<Duration, String> {
        let queries = self.device.create_query_set(&wgpu::QuerySetDescriptor {
            label: None,
            ty: wgpu::QueryType::Timestamp,
            count: 2,
        });
        let times = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        self.checked(|| {
            let mut encoder = self.device.create_command_encoder(&Default::default());
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: None,
                timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                    query_set: &queries,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: Some(1),
                }),
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(x, y, z);
            drop(pass);
            encoder.resolve_query_set(&queries, 0..2, &times, 0);
            self.queue.submit([encoder.finish()]);
        })?;
        let bytes = self.read(16, |encoder, copy| {
            encoder.copy_buffer_to_buffer(&times, 0, copy, 0, 16);
        })?;
        let tick = |i: usize| u64::from_le_bytes(bytes[i..i + 8].try_into().expect("8 bytes"));
        let ticks = tick(8).saturating_sub(tick(0)) as f64;
        let period = f64::from(self.queue.get_timestamp_period());
        Ok(Duration::from_secs_f64(ticks * period * 1e-9))
    }

    /// Copies something into a buffer that this program can read.
    fn read(
        &self,
        size: u64,
        copy: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::Buffer),
    ) -> Result<Vec<u8>, String> {
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        self.checked(|| {
            let mut encoder = self.device.create_command_encoder(&Default::default());
            copy(&mut encoder, &buffer);
            self.queue.submit([encoder.finish()]);
            buffer.map_async(wgpu::MapMode::Read, .., |_| {});
        })?;
        let wait = wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_secs(10)),
        };
        self.device.poll(wait).map_err(|e| e.to_string())?;
        let view = buffer.get_mapped_range(..).map_err(|e| e.to_string())?;
        Ok(view.to_vec())
    }
}

/// What a case binds: `b0`, then `t0` and so on, then `u0`.
struct Resources {
    constants: wgpu::Buffer,
    inputs: Vec<Resource>,
    output: Resource,
}

enum Resource {
    Buffer(wgpu::Buffer),
    Texture(wgpu::Texture, wgpu::TextureView),
}

impl Resource {
    fn new(gpu: &Gpu, data: &Data) -> Resource {
        match data {
            Data::Buffer(bytes) => Resource::Buffer(buffer(
                gpu,
                bytes,
                wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
            )),
            Data::Texture([width, height], bytes) => {
                let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: None,
                    size: wgpu::Extent3d {
                        width: *width,
                        height: *height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba32Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::STORAGE_BINDING
                        | wgpu::TextureUsages::COPY_SRC
                        | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                write(gpu, &texture, bytes);
                let view = texture.create_view(&Default::default());
                Resource::Texture(texture, view)
            }
        }
    }

    fn binding(&self) -> wgpu::BindingResource<'_> {
        match self {
            Resource::Buffer(buffer) => buffer.as_entire_binding(),
            Resource::Texture(_, view) => wgpu::BindingResource::TextureView(view),
        }
    }
}

fn buffer(gpu: &Gpu, contents: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
    let descriptor = wgpu::util::BufferInitDescriptor {
        label: None,
        contents,
        usage,
    };
    gpu.device.create_buffer_init(&descriptor)
}

/// The rows of the texture. A width of 1920 texels needs no padding.
fn layout(texture: &wgpu::Texture) -> wgpu::TexelCopyBufferLayout {
    wgpu::TexelCopyBufferLayout {
        offset: 0,
        bytes_per_row: Some(16 * texture.width()),
        rows_per_image: None,
    }
}

fn write(gpu: &Gpu, texture: &wgpu::Texture, bytes: &[u8]) {
    let (target, size) = (texture.as_image_copy(), texture.size());
    gpu.queue
        .write_texture(target, bytes, layout(texture), size);
}

impl Resources {
    /// Reads `u0` and fills it with zeros.
    fn take(&self, gpu: &Gpu) -> Result<Vec<u8>, String> {
        match &self.output {
            Resource::Buffer(buffer) => {
                let bytes = gpu.read(buffer.size(), |encoder, copy| {
                    encoder.copy_buffer_to_buffer(buffer, 0, copy, 0, buffer.size());
                })?;
                gpu.queue.write_buffer(buffer, 0, &vec![0; bytes.len()]);
                Ok(bytes)
            }
            Resource::Texture(texture, _) => {
                let size = u64::from(16 * texture.width() * texture.height());
                let bytes = gpu.read(size, |encoder, copy| {
                    let target = wgpu::TexelCopyBufferInfo {
                        buffer: copy,
                        layout: layout(texture),
                    };
                    encoder.copy_texture_to_buffer(texture.as_image_copy(), target, texture.size());
                })?;
                write(gpu, texture, &vec![0; bytes.len()]);
                Ok(bytes)
            }
        }
    }
}

impl Case {
    fn resources(&self, gpu: &Gpu) -> Resources {
        Resources {
            constants: buffer(gpu, &self.constants, wgpu::BufferUsages::UNIFORM),
            inputs: self.inputs.iter().map(|d| Resource::new(gpu, d)).collect(),
            output: Resource::new(gpu, &self.output),
        }
    }

    /// The numbers are the registers with the shifts of `tools.toml`.
    fn bind(
        &self,
        gpu: &Gpu,
        pipeline: &wgpu::ComputePipeline,
        resources: &Resources,
        own_numbers: bool,
    ) -> Result<wgpu::BindGroup, String> {
        let mut entries = vec![(0, resources.constants.as_entire_binding())];
        let inputs = (100..).zip(&resources.inputs);
        entries.extend(inputs.map(|(n, r)| (n, r.binding())));
        entries.push((500, resources.output.binding()));
        if own_numbers {
            // CrossTL counts the resources in the order of the source.
            (0..).zip(&mut entries).for_each(|(n, entry)| entry.0 = n);
        }
        let entries: Vec<_> = entries
            .into_iter()
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
            .collect();
        gpu.checked(|| {
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &entries,
            })
        })
    }
}

fn bytes<T: Copy, const N: usize>(values: &[T], to_bytes: fn(T) -> [u8; N]) -> Vec<u8> {
    values.iter().flat_map(|v| to_bytes(*v)).collect()
}

fn floats(bytes: &[u8]) -> Vec<f32> {
    let (words, _) = bytes.as_chunks();
    words.iter().map(|w| f32::from_le_bytes(*w)).collect()
}

/// Floats from -1 to 1.
fn random_floats(seed: u64, count: usize) -> Vec<f32> {
    let mut random = Random(seed);
    let float = |x: u64| (x >> 40) as f32 / (1 << 23) as f32 - 1.0;
    (0..count).map(|_| float(random.next())).collect()
}

/// Every element of `found` is as close to the exact value as its bound says.
fn compare(found: &[u8], expected: &[(f64, f64)]) -> Result<(), String> {
    for (i, (found, (exact, bound))) in floats(found).iter().zip(expected).enumerate() {
        let error = (f64::from(*found) - exact).abs();
        if error.is_nan() || error > *bound {
            return Err(format!("element {i} is {found}, not {exact} +- {bound:e}"));
        }
    }
    Ok(())
}

/// WGSL rounds a sum or a product to one of the two nearest floats.
const ROUNDING: f64 = f32::EPSILON as f64;

/// 17 texels of an image in a row, for each texel.
fn filter() -> Case {
    const RADIUS: usize = 8;
    let (width, height) = (1920, 1080);
    let weights: [f32; RADIUS + 1] =
        std::array::from_fn(|i| 0.14 * (-((i * i) as f32) / 16.0).exp());
    let image = random_floats(1, width * height * 4);
    let mut expected = Vec::with_capacity(image.len());
    for row in image.chunks(width * 4) {
        for x in 0..width {
            for channel in 0..4 {
                let at = |x: usize| f64::from(row[x.min(width - 1) * 4 + channel]);
                let mut sum = at(x) * f64::from(weights[0]);
                for (i, weight) in weights.iter().enumerate().skip(1) {
                    sum += (at(x.saturating_sub(i)) + at(x + i)) * f64::from(*weight);
                }
                // The image is below 1, and the weights add up to less than 1.01.
                expected.push((sum, (RADIUS + 2) as f64 * ROUNDING * 1.03));
            }
        }
    }
    let mut constants = bytes(&[1i32, 0, RADIUS as i32, 0], i32::to_le_bytes);
    for weight in weights {
        constants.extend(bytes(&[weight, 0.0, 0.0, 0.0], f32::to_le_bytes));
    }
    let size = [width as u32, height as u32];
    Case {
        name: "filter",
        file: "filter.hlsl",
        entry: "csFilter",
        constants,
        inputs: vec![Data::Texture(size, bytes(&image, f32::to_le_bytes))],
        output: Data::Texture(size, vec![0; image.len() * 4]),
        groups: [size[0].div_ceil(8), size[1].div_ceil(8), 1],
        check: Box::new(move |found| compare(found, &expected)),
    }
}

/// The product of two matrices.
fn multiply() -> Case {
    let (rows, inner, columns) = (511, 512, 513);
    let left = random_floats(2, rows * inner);
    let right = random_floats(3, inner * columns);
    let mut expected = vec![(0.0, 0.0); rows * columns];
    for (row, left) in expected.chunks_mut(columns).zip(left.chunks(inner)) {
        for (l, right) in left.iter().zip(right.chunks(columns)) {
            for ((sum, bound), r) in row.iter_mut().zip(right) {
                let product = f64::from(*l) * f64::from(*r);
                *sum += product;
                *bound += product.abs() * (inner + 1) as f64 * ROUNDING * 1.01;
            }
        }
    }
    Case {
        name: "multiply",
        file: "multiply.hlsl",
        entry: "csMultiply",
        constants: bytes(
            &[rows as u32, inner as u32, columns as u32, 0],
            u32::to_le_bytes,
        ),
        inputs: [&left, &right]
            .map(|m| Data::Buffer(bytes(m, f32::to_le_bytes)))
            .into(),
        output: Data::Buffer(vec![0; expected.len() * 4]),
        groups: [columns.div_ceil(8) as u32, rows.div_ceil(8) as u32, 1],
        check: Box::new(move |found| compare(found, &expected)),
    }
}

/// How often each byte is in 64 MiB. The passes after the checked one add to the same bins.
fn histogram() -> Case {
    let size: usize = 64 << 20;
    let mut random = Random(4);
    let data: Vec<u64> = (0..size / 8)
        .map(|_| random.next())
        .map(|x| x & (x >> 3))
        .collect();
    let data = bytes(&data, u64::to_le_bytes);
    let mut expected = vec![0u32; 256];
    for byte in &data {
        expected[usize::from(*byte)] += 1;
    }
    let expected = bytes(&expected, u32::to_le_bytes);
    Case {
        name: "histogram",
        file: "histogram.hlsl",
        entry: "csHistogram",
        constants: bytes(&[size as u32, 0, 0, 0], u32::to_le_bytes),
        inputs: vec![Data::Buffer(data)],
        output: Data::Buffer(vec![0; 1024]),
        // A group reads 16 KiB.
        groups: [size.div_ceil(16 << 10) as u32, 1, 1],
        check: Box::new(move |found| match found == expected {
            true => Ok(()),
            false => Err("the bins are wrong".to_string()),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renamed_entry_point_is_found_by_its_place() {
        let listing = "vertex {\n vec4 A(int a) @ gl_Position @ stage_entry {\n}\n}\n\
            compute {\n @ numthreads(1, 1, 1)\n void B(uvec3 id @ gl_X) @ stage_entry {\n}\n}\n\
            compute {\n void helper() {\n}\n void C() @ stage_entry {\n}\n}\n";
        let entry = "@compute @workgroup_size(1) fn";
        let entry = |wgsl: &str, own: &str| {
            let wgsl = wgsl.replace('#', entry);
            let module = naga::front::wgsl::parse_str(&wgsl).unwrap();
            let shader = Shader::of_file(PathBuf::new(), own, "compute", "hlsl-2021");
            let at = listed_entry(&module, &shader, listing);
            at.map(|e| module.entry_points[e].name.clone())
        };
        let both = "# main_0() {}\n# main_1() {}";
        assert_eq!(entry(both, "B").as_deref(), Some("main_0"));
        assert_eq!(entry(both, "C").as_deref(), Some("main_1"));
        assert_eq!(entry(both, "A"), None);
        assert_eq!(entry("# main_0() {}", "B"), None);
    }

    #[test]
    fn an_entry_point_called_main_has_no_mark() {
        let listing = "compute {\n @ numthreads(1, 1, 1)\n void main(uvec3 id @ gl_X) {\n}\n}\n";
        let shader = Shader::of_file(PathBuf::new(), "main", "compute", "hlsl-2021");
        let text = |wgsl: String| Text::new("", "", &shader, wgsl, Some(listing));
        let one = "@compute @workgroup_size(1) fn compute_main() {}\n".to_string();
        let two = one.clone() + &one.replace("_main", "_main_1");
        assert_eq!(text(one).unwrap().entry, "compute_main");
        assert!(text(two).is_err());
    }
}
