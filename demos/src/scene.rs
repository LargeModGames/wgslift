//! A renderer whose shaders are all HLSL: light culling, shadows, a lit pass with two
//! targets, a sky and a post-processing chain.

use std::f32::consts::TAU;
use std::mem::replace;
use std::path::Path;
use std::rc::Rc;

use bytemuck::{cast_slice, pod_collect_to_vec};
use glam::camera::rh::proj::directx::{orthographic, perspective};
use glam::camera::rh::view::look_at_mat4;
use glam::{Mat4, Vec3};
use wgpu::{BindingResource, BufferUsages, CompareFunction, TextureFormat, TextureUsages};

use crate::assets::{self, BONES, Mesh};
use crate::bridge::{Needs, Uniforms};
use crate::gpu::Gpu;
use crate::kernel::Kernel;
use crate::pass::{Pass, Recipe};
use crate::shaders::Sources;

const HDR: TextureFormat = TextureFormat::Rgba16Float;
const IDS: TextureFormat = TextureFormat::R32Uint;
const DEPTH: TextureFormat = TextureFormat::Depth32Float;
pub const SHADOW_SIZE: u32 = 2048;
/// These two are in common.hlsli too.
const TILE_SIZE: u32 = 16;
const MAX_LIGHTS: u32 = 64;
const LIGHTS: u32 = 48;
const RING: u32 = 12;

pub const SUN: Vec3 = Vec3::new(0.5, 0.75, 0.43);
pub const SUN_COLOR: [f32; 3] = [3.2, 3.0, 2.7];
pub const BLUR_WEIGHTS: [f32; 5] = [0.227, 0.1946, 0.1216, 0.0541, 0.0162];
pub const GROUND_ID: u32 = 1;
pub const SPHERE_ID: u32 = 2;
/// The first of the small spheres.
pub const RING_ID: u32 = 100;

/// What one frame shows.
#[derive(Debug, Clone, Copy)]
pub struct View {
    pub size: [u32; 2],
    pub time: f32,
    pub lights: bool,
    pub shadows: bool,
    /// The object with an outline, or 0.
    pub selected: u32,
}

impl View {
    pub fn new(size: [u32; 2], time: f32) -> View {
        View {
            size,
            time,
            lights: true,
            shadows: true,
            selected: 0,
        }
    }

    pub fn eye(&self) -> Vec3 {
        let (sin, cos) = (self.time * 0.1 + 0.3).sin_cos();
        Vec3::new(sin * 9.0, 4.0, cos * 9.0)
    }

    pub fn camera(&self) -> Mat4 {
        let aspect = self.size[0] as f32 / self.size[1] as f32;
        let view = look_at_mat4(self.eye(), Vec3::Y * 1.1, Vec3::Y);
        perspective(0.8, aspect, 0.1, 100.0) * view
    }
}

/// The permutations of the mesh shaders.
const PERMUTATIONS: [&[&str]; 3] = [&["NORMAL_MAP"], &["INSTANCED"], &["SKINNED", "NORMAL_MAP"]];
pub const INSTANCED: usize = 1;
pub const SKINNED: usize = 2;

/// The places in the list of `recipes`. The first two are followed by the other permutations.
const MESH: usize = 0;
const SHADOW: usize = 3;
const SKY: usize = 6;
const DOWNSAMPLE: usize = 7;
const BLUR: usize = 8;
const TONE_MAP: usize = 9;

fn recipes(output: TextureFormat) -> Vec<Recipe> {
    let recipe = |file, defines, vertex, pixel, formats: &[_], depth| Recipe {
        file,
        defines,
        vertex,
        pixel,
        formats: formats.to_vec(),
        depth,
    };
    let less = Some(CompareFunction::Less);
    let mesh = |defines| {
        let file = "scene/mesh.hlsl";
        recipe(file, defines, "vsMain", Some("psMain"), &[HDR, IDS], less)
    };
    let shadow = |defines| recipe("scene/mesh.hlsl", defines, "vsShadow", None, &[], less);
    let post = |pixel, format| {
        let file = "scene/post.hlsl";
        recipe(file, &[], "vsPost", Some(pixel), &[format], None)
    };
    let (sky, behind) = ("scene/sky.hlsl", Some(CompareFunction::LessEqual));
    let mut recipes = Vec::from(PERMUTATIONS.map(mesh));
    recipes.extend(PERMUTATIONS.map(shadow));
    recipes.extend([
        recipe(sky, &[], "vsSky", Some("psSky"), &[HDR, IDS], behind),
        post("psDownsample", HDR),
        post("psBlur", HDR),
        post("psToneMap", output),
    ]);
    recipes
}

const CULL: (&str, &str) = ("scene/cull.hlsl", "csCull");

/// All shaders of the scene, from one state of the files.
struct Shaders {
    passes: Vec<Pass>,
    cull: Kernel,
}

impl Shaders {
    fn new(gpu: &Gpu, sources: &mut Sources, output: TextureFormat) -> Result<Shaders, String> {
        let recipes = recipes(output);
        let passes = recipes.iter().map(|r| Pass::new(gpu, sources, r));
        Ok(Shaders {
            passes: passes.collect::<Result<_, _>>()?,
            cull: Kernel::new(gpu, sources, CULL.0, CULL.1, true)?,
        })
    }

    fn uniforms(&self, name: &str) -> Uniforms {
        let passes = self.passes.iter().flat_map(|p| [&p.vertex, &p.pixel]);
        Uniforms::new(passes.chain([&self.cull.reflection]), name)
    }
}

/// What a device needs for the shaders of the scene.
pub fn needs(shaders: &Path) -> Result<Needs, String> {
    let mut needs = Needs::default();
    let sources = &mut Sources::new(shaders);
    needs.add(&Kernel::translate(sources, CULL.0, CULL.1, true)?.reflection)?;
    for recipe in recipes(TextureFormat::Rgba8Unorm) {
        for output in recipe.translate(sources)? {
            needs.add(&output.reflection)?;
        }
    }
    Ok(needs)
}

/// The tint, the roughness, the metalness and the scale of the texture for each layer.
pub const MATERIALS: [([f32; 3], f32, f32, [f32; 2]); assets::LAYERS as usize] = [
    ([1.0, 1.0, 1.0], 1.0, 0.0, [8.0, 8.0]),
    ([1.0, 1.0, 1.0], 0.6, 0.0, [2.0, 6.0]),
    ([1.0, 0.72, 0.3], 0.3, 1.0, [6.0, 3.0]),
    ([1.0, 1.0, 1.0], 0.6, 0.0, [6.0, 3.0]),
];

pub struct Object {
    pub mesh: Mesh,
    pub permutation: usize,
    pub instances: u32,
    /// The first of the instances.
    pub id: u32,
    pub world: Mat4,
    pub layer: u32,
}

fn place(x: f32, y: f32, z: f32, size: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, z)) * Mat4::from_scale(Vec3::splat(size))
}

fn objects(gpu: &Gpu) -> Vec<Object> {
    let object = |mesh, id, world, layer| Object {
        mesh,
        permutation: 0,
        instances: 1,
        id,
        world,
        layer,
    };
    let ground = place(0.0, 0.0, 0.0, 24.0);
    let sphere = place(0.0, 1.3, 0.0, 1.2);
    let torus = place(-3.2, 1.35, 0.6, 1.0) * Mat4::from_rotation_x(1.2);
    let mut objects = vec![
        object(Mesh::plane(gpu), GROUND_ID, ground, 0),
        object(Mesh::sphere(gpu), SPHERE_ID, sphere, 3),
        object(Mesh::torus(gpu, 0.32), 3, torus, 2),
        object(Mesh::tube(gpu), 4, Mat4::IDENTITY, 1),
        object(Mesh::sphere(gpu), RING_ID, Mat4::IDENTITY, 1),
    ];
    objects[3].permutation = SKINNED;
    objects[4].permutation = INSTANCED;
    objects[4].instances = RING;
    objects
}

/// The rows of a matrix, as `Uniforms::set` takes them.
fn rows(matrix: Mat4) -> [f32; 16] {
    matrix.transpose().to_cols_array()
}

pub fn ring() -> [Mat4; RING as usize] {
    std::array::from_fn(|i| {
        let (sin, cos) = (i as f32 / RING as f32 * TAU).sin_cos();
        place(cos * 5.0, 0.45, sin * 5.0, 0.45)
    })
}

/// The matrices of a tube that waves in the wind.
pub fn bones(time: f32) -> [Mat4; BONES] {
    let mut joint = place(3.2, 0.0, 0.4, 0.45);
    std::array::from_fn(|i| {
        let bone = joint * place(0.0, -(i as f32), 0.0, 1.0);
        let bend = Mat4::from_rotation_z(0.18 * (time * 1.5 + i as f32 * 0.7).sin());
        joint = joint * place(0.0, 1.0, 0.0, 1.0) * bend;
        bone
    })
}

/// The `Light` structs of common.hlsli.
pub fn lights() -> Vec<[f32; 8]> {
    let light = |i: u32| {
        let t = i as f32;
        let (sin, cos) = (t * 2.4).sin_cos();
        let distance = 2.0 + 5.0 * t / LIGHTS as f32;
        let height = 0.35 + 0.3 * (t * 1.3).sin().abs();
        let [r, g, b] = [1.7, 2.9, 4.1].map(|f| (t * f).sin() + 1.0);
        let speed = (t * 7.7).sin() * 0.3 / distance;
        [cos * distance, height, sin * distance, 2.2, r, g, b, speed]
    };
    (0..LIGHTS).map(light).collect()
}

pub fn sun_camera() -> Mat4 {
    let view = look_at_mat4(SUN.normalize() * 20.0, Vec3::ZERO, Vec3::Y);
    orthographic(-9.0, 9.0, -9.0, 9.0, 0.1, 40.0) * view
}

/// The light from the sides +x, -x, +y, -y, +z and -z.
pub fn ambient_cube() -> [Vec3; 6] {
    let sides = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| [axis, -axis]);
    std::array::from_fn(|i| assets::sky_color(sides.as_flattened()[i]) * 0.45)
}

/// The color, the ids, the depth and two small images for the bloom.
fn targets(gpu: &Gpu, size: [u32; 2]) -> [wgpu::Texture; 5] {
    [(HDR, 1), (IDS, 1), (DEPTH, 1), (HDR, 4), (HDR, 4)]
        .map(|(format, part)| target(gpu, size.map(|s| s / part), format))
}

fn target(gpu: &Gpu, size: [u32; 2], format: TextureFormat) -> wgpu::Texture {
    let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
    gpu.texture(size, format, usage)
}

fn view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&Default::default())
}

/// The pixels of a frame that was drawn without a window.
pub struct Image {
    /// RGBA with 8 bits.
    pub color: Vec<[u8; 4]>,
    /// The linear color before the tone map, as 16-bit floats.
    pub hdr: Vec<[u16; 4]>,
    pub ids: Vec<u32>,
}

pub struct Renderer {
    gpu: Rc<Gpu>,
    sources: Sources,
    shaders: Shaders,
    output: TextureFormat,
    pub objects: Vec<Object>,
    ring: wgpu::Buffer,
    lights: wgpu::Buffer,
    pub albedo: wgpu::TextureView,
    pub surface: wgpu::TextureView,
    pub sky: wgpu::TextureView,
    shadow_map: wgpu::TextureView,
    wrap: wgpu::Sampler,
    clamp: wgpu::Sampler,
    compare: wgpu::Sampler,
    targets: [wgpu::Texture; 5],
}

impl Renderer {
    /// `shaders` is the folder with the HLSL files and `output` the format of the image.
    pub fn new(gpu: Rc<Gpu>, shaders: &Path, output: TextureFormat) -> Result<Renderer, String> {
        let sampler = |address, compare| {
            gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                address_mode_u: address,
                address_mode_v: address,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                compare,
                ..Default::default()
            })
        };
        let clamp = wgpu::AddressMode::ClampToEdge;
        let ring = ring()
            .map(|instance| rows(instance)[..12].to_vec())
            .concat();
        let mut sources = Sources::new(shaders);
        Ok(Renderer {
            shaders: Shaders::new(&gpu, &mut sources, output)?,
            sources,
            output,
            objects: objects(&gpu),
            ring: gpu.buffer(cast_slice(&ring), BufferUsages::VERTEX),
            lights: gpu.buffer(cast_slice(&lights()), BufferUsages::STORAGE),
            albedo: assets::albedo(&gpu),
            surface: assets::surface(&gpu),
            sky: assets::sky(&gpu),
            shadow_map: view(&target(&gpu, [SHADOW_SIZE; 2], DEPTH)),
            wrap: sampler(wgpu::AddressMode::Repeat, None),
            clamp: sampler(clamp, None),
            compare: sampler(clamp, Some(CompareFunction::LessEqual)),
            targets: targets(&gpu, [4, 4]),
            gpu,
        })
    }

    /// Makes all shaders again when a file changed. After an error the old ones stay, also
    /// when the error comes from the first frame, because the shaders need something that
    /// this program does not have.
    pub fn reload(&mut self) -> Result<(), String> {
        if !self.sources.changed() {
            return Ok(());
        }
        self.sources = Sources::new(&self.sources.root);
        let new = Shaders::new(&self.gpu, &mut self.sources, self.output)?;
        let old = replace(&mut self.shaders, new);
        let size = [TILE_SIZE; 2];
        let output = view(&target(&self.gpu, size, self.output));
        let first = self.draw(&View::new(size, 0.0), &output);
        first.inspect_err(|_| self.shaders = old)
    }

    fn per_frame(&self, frame: &View, tiles: [u32; 2]) -> Result<wgpu::Buffer, String> {
        let mut values = self.shaders.uniforms("PerFrame");
        values.set("g_viewProj", &rows(frame.camera()))?;
        values.set("g_invViewProj", &rows(frame.camera().inverse()))?;
        values.set("g_sunViewProj", &rows(sun_camera()))?;
        values.set("g_eye", &frame.eye().to_array())?;
        values.set("g_time", &[frame.time])?;
        values.set("g_sunDirection", &SUN.normalize().to_array())?;
        values.set("g_shadows", &[frame.shadows])?;
        values.set("g_sunColor", &SUN_COLOR)?;
        values.set("g_lightCount", &[if frame.lights { LIGHTS } else { 0 }])?;
        values.set("g_tiles", &tiles)?;
        values.set("g_viewport", &frame.size.map(|s| s as f32))?;
        values.set("g_ambientCube", cast_slice::<_, f32>(&ambient_cube()))?;
        Ok(self.uniform(&values))
    }

    fn uniform(&self, values: &Uniforms) -> wgpu::Buffer {
        self.gpu.buffer(&values.bytes, BufferUsages::UNIFORM)
    }

    fn draw_objects(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        first: usize,
        resources: &[(&str, BindingResource<'_>)],
    ) -> Result<(), String> {
        for object in &self.objects {
            let mut values = self.shaders.uniforms("PerObject");
            values.set("g_world", &rows(object.world)[..12])?;
            values.set("g_objectId", &[object.id])?;
            let per_object = self.uniform(&values);
            let mut values = self.shaders.uniforms("Material");
            let (tint, roughness, metalness, scale) = MATERIALS[object.layer as usize];
            values.set("g_tint", &tint)?;
            values.set("g_roughness", &[roughness])?;
            values.set("g_metalness", &[metalness])?;
            values.set("g_uvScale", &scale)?;
            values.set("g_layer", &[object.layer])?;
            values.set("g_checker", &[object.id == GROUND_ID])?;
            let material = self.uniform(&values);
            let own = [
                ("PerObject", per_object.as_entire_binding()),
                ("Material", material.as_entire_binding()),
            ];
            let shader = &self.shaders.passes[first + object.permutation];
            shader.bind(&self.gpu, pass, &[resources, &own].concat())?;
            pass.set_vertex_buffer(0, object.mesh.vertices.slice(..));
            pass.set_vertex_buffer(1, self.ring.slice(..));
            pass.set_index_buffer(object.mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..object.mesh.count, 0, 0..object.instances);
        }
        Ok(())
    }

    pub fn draw(&mut self, frame: &View, output: &wgpu::TextureView) -> Result<(), String> {
        self.gpu.clone().checked(|| self.record(frame, output))?
    }

    fn record(&mut self, frame: &View, output: &wgpu::TextureView) -> Result<(), String> {
        if [self.targets[0].width(), self.targets[0].height()] != frame.size {
            self.targets = targets(&self.gpu, frame.size);
        }
        let gpu = &*self.gpu;
        let [hdr, ids, depth, bloom, spare] = &self.targets.each_ref().map(view);
        let tiles = frame.size.map(|s| s.div_ceil(TILE_SIZE));
        let per_frame = self.per_frame(frame, tiles)?;
        let mut values = self.shaders.uniforms("Bones");
        for (i, bone) in bones(frame.time).iter().enumerate() {
            values.set(&format!("g_bones[{i}]"), &rows(*bone)[..12])?;
        }
        let bones = self.uniform(&values);
        let mask = vec![0; (tiles[0] * tiles[1] * MAX_LIGHTS / 8) as usize];
        let mask = gpu.buffer(&mask, BufferUsages::STORAGE);
        let (texture, sampler) = (BindingResource::TextureView, BindingResource::Sampler);
        let resources = [
            ("PerFrame", per_frame.as_entire_binding()),
            ("Bones", bones.as_entire_binding()),
            ("g_lights", self.lights.as_entire_binding()),
            ("g_tileLights", mask.as_entire_binding()),
            ("g_albedo", texture(&self.albedo)),
            ("g_surface", texture(&self.surface)),
            ("g_sky", texture(&self.sky)),
            ("g_shadowMap", texture(&self.shadow_map)),
            ("g_linearWrap", sampler(&self.wrap)),
            ("g_shadowSampler", sampler(&self.compare)),
        ];

        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            let threads = [tiles[0] * MAX_LIGHTS, tiles[1], 1];
            let cull = &self.shaders.cull;
            cull.dispatch(gpu, &mut pass, &resources, threads)?;
        }
        {
            let mut pass = begin(&mut encoder, &[], Some(&self.shadow_map));
            self.draw_objects(&mut pass, SHADOW, &resources)?;
        }
        {
            let mut pass = begin(&mut encoder, &[hdr, ids], Some(depth));
            self.draw_objects(&mut pass, MESH, &resources)?;
            self.shaders.passes[SKY].bind(gpu, &mut pass, &resources)?;
            pass.draw(0..3, 0..1);
        }
        for (shader, step, source, output) in [
            (DOWNSAMPLE, [0.0f32, 0.0], hdr, bloom),
            (BLUR, [1.0, 0.0], bloom, spare),
            (BLUR, [0.0, 1.0], spare, bloom),
            (TONE_MAP, [0.0, 0.0], hdr, output),
        ] {
            let shader = &self.shaders.passes[shader];
            let mut values = self.shaders.uniforms("Post");
            values.set("g_step", &step)?;
            values.set("g_threshold", &[1.0f32])?;
            values.set("g_exposure", &[1.0f32])?;
            values.set("g_selected", &[frame.selected])?;
            values.set("g_weights", &BLUR_WEIGHTS)?;
            let post = self.uniform(&values);
            let resources = [
                ("Post", post.as_entire_binding()),
                ("g_source", texture(source)),
                ("g_bloom", texture(bloom)),
                ("g_ids", texture(ids)),
                ("g_linearClamp", sampler(&self.clamp)),
            ];
            let mut pass = begin(&mut encoder, &[output], None);
            shader.bind(gpu, &mut pass, &resources)?;
            pass.draw(0..3, 0..1);
        }
        gpu.queue.submit([encoder.finish()]);
        Ok(())
    }

    /// Draws a frame without a window.
    pub fn capture(&mut self, frame: &View) -> Result<Image, String> {
        let gpu = self.gpu.clone();
        let output = target(&gpu, frame.size, TextureFormat::Rgba8Unorm);
        self.draw(frame, &view(&output))?;
        Ok(Image {
            color: pod_collect_to_vec(&gpu.read_texture(&output)?),
            hdr: pod_collect_to_vec(&gpu.read_texture(&self.targets[0])?),
            ids: pod_collect_to_vec(&gpu.read_texture(&self.targets[1])?),
        })
    }
}

/// Starts a pass that clears its targets.
fn begin<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    colors: &[&wgpu::TextureView],
    depth: Option<&wgpu::TextureView>,
) -> wgpu::RenderPass<'e> {
    let colors = colors.iter().map(|view| {
        Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })
    });
    let depth = depth.map(|view| wgpu::RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(wgpu::Operations {
            load: wgpu::LoadOp::Clear(1.0),
            store: wgpu::StoreOp::Store,
        }),
        stencil_ops: None,
    });
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &colors.collect::<Vec<_>>(),
        depth_stencil_attachment: depth,
        ..Default::default()
    })
}
