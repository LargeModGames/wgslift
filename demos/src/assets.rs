//! Meshes and textures that are made in code.

use std::f32::consts::{PI, TAU};

use bytemuck::cast_slice;
use glam::{Vec2, Vec3};
use wgpu::util::{DeviceExt, TextureDataOrder};
use wgpu::{BufferUsages, TextureViewDimension, VertexFormat};

use crate::bridge::Element;
use crate::gpu::Gpu;

pub const BONES: usize = 8;

pub const VERTEX_SIZE: u64 = 56;
pub const VERTEX: &[Element] = &[
    Element::new("POSITION", VertexFormat::Float32x3, 0),
    Element::new("NORMAL", VertexFormat::Float32x3, 12),
    Element::new("TANGENT", VertexFormat::Float32x4, 24),
    Element::new("TEXCOORD", VertexFormat::Float32x2, 40),
    Element::new("BLENDINDICES", VertexFormat::Uint8x4, 48),
    Element::new("BLENDWEIGHT", VertexFormat::Unorm8x4, 52),
];

/// The rows of a 3x4 matrix.
pub const INSTANCE_SIZE: u64 = 48;
pub const INSTANCE: &[Element] = &[
    Element::new("INSTANCE0", VertexFormat::Float32x4, 0),
    Element::new("INSTANCE1", VertexFormat::Float32x4, 16),
    Element::new("INSTANCE2", VertexFormat::Float32x4, 32),
];

pub struct Mesh {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub count: u32,
}

impl Mesh {
    /// A grid over a surface, which gives the point, the normal and the tangent for two
    /// parameters from 0 to 1. The bones follow the second one.
    fn new(gpu: &Gpu, columns: u32, rows: u32, surface: impl Fn(f32, f32) -> [Vec3; 3]) -> Mesh {
        let mut vertices: Vec<u32> = Vec::new();
        let mut points = Vec::new();
        for i in 0..(columns + 1) * (rows + 1) {
            let u = (i % (columns + 1)) as f32 / columns as f32;
            let v = (i / (columns + 1)) as f32 / rows as f32;
            let [p, n, t] = surface(u, v);
            let floats = [p.x, p.y, p.z, n.x, n.y, n.z, t.x, t.y, t.z, 1.0, u, v];
            let bone = ((v * (BONES - 1) as f32) as u32).min(BONES as u32 - 2);
            let weight = ((v * (BONES - 1) as f32 - bone as f32) * 255.0).round() as u32;
            vertices.extend(floats.map(f32::to_bits));
            vertices.extend([bone | (bone + 1) << 8, (255 - weight) | weight << 8]);
            points.push((p, n));
        }
        let mut indices: Vec<u32> = Vec::new();
        for i in (0..columns * rows).map(|i| i + i / columns) {
            let (right, below) = (i + 1, i + columns + 1);
            for [a, b, c] in [[i, right, below], [right, below + 1, below]] {
                let [p, q, r] = [a, b, c].map(|i| points[i as usize]);
                // Direct3D counts a clockwise triangle as front.
                let side = (q.0 - p.0).cross(r.0 - p.0).dot(p.1 + q.1 + r.1);
                indices.extend(if side < 0.0 { [a, b, c] } else { [a, c, b] });
            }
        }
        Mesh {
            vertices: gpu.buffer(cast_slice(&vertices), BufferUsages::VERTEX),
            indices: gpu.buffer(cast_slice(&indices), BufferUsages::INDEX),
            count: indices.len() as u32,
        }
    }

    pub fn plane(gpu: &Gpu) -> Mesh {
        Mesh::new(gpu, 1, 1, |u, v| {
            [Vec3::new(u - 0.5, 0.0, v - 0.5), Vec3::Y, Vec3::X]
        })
    }

    pub fn sphere(gpu: &Gpu) -> Mesh {
        Mesh::new(gpu, 96, 48, |u, v| {
            let [out, around] = turn(u);
            let normal = out * (v * PI).sin() + Vec3::Y * (v * PI).cos();
            [normal, normal, around]
        })
    }

    pub fn torus(gpu: &Gpu, thickness: f32) -> Mesh {
        Mesh::new(gpu, 96, 32, |u, v| {
            let [out, around] = turn(u);
            let normal = out * (v * TAU).cos() + Vec3::Y * (v * TAU).sin();
            [out + normal * thickness, normal, around]
        })
    }

    /// A tube from y = 0 to `BONES - 1` that gets thinner.
    pub fn tube(gpu: &Gpu) -> Mesh {
        Mesh::new(gpu, 32, 64, |u, v| {
            let [out, around] = turn(u);
            let position = out * (1.0 - v * v).sqrt() + Vec3::Y * v * (BONES - 1) as f32;
            [position, out, around]
        })
    }
}

fn turn(u: f32) -> [Vec3; 2] {
    let (sin, cos) = (u * TAU).sin_cos();
    [Vec3::new(cos, 0.0, sin), Vec3::new(-sin, 0.0, cos)]
}

pub const LAYERS: u32 = 4;
const TEXTURE_SIZE: u32 = 128;

/// A texture of square layers with all mips. `texel` gets the layer and the place from
/// 0 to 1.
pub fn layered(
    gpu: &Gpu,
    layers: u32,
    dimension: TextureViewDimension,
    texel: impl Fn(u32, Vec2) -> [f32; 4],
) -> wgpu::TextureView {
    let mut data = Vec::new();
    for layer in 0..layers {
        let mut width = TEXTURE_SIZE as usize;
        let place = |i: usize| (i as f32 + 0.5) / TEXTURE_SIZE as f32;
        let mut level: Vec<[f32; 4]> = (0..width * width)
            .map(|i| texel(layer, Vec2::new(place(i % width), place(i / width))))
            .collect();
        while width > 0 {
            let bytes = level.iter().flatten();
            data.extend(bytes.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
            let half = width / 2;
            let mean = |i: usize| {
                let corner = i / half.max(1) * 2 * width + i % half.max(1) * 2;
                let four = [corner, corner + 1, corner + width, corner + width + 1];
                std::array::from_fn(|c| four.iter().map(|&i| level[i][c]).sum::<f32>() / 4.0)
            };
            level = (0..half * half).map(mean).collect();
            width = half;
        }
    }
    let descriptor = wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: TEXTURE_SIZE,
            height: TEXTURE_SIZE,
            depth_or_array_layers: layers,
        },
        mip_level_count: TEXTURE_SIZE.ilog2() + 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    };
    let order = TextureDataOrder::LayerMajor;
    let texture = gpu
        .device
        .create_texture_with_data(&gpu.queue, &descriptor, order, &data);
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(dimension),
        ..Default::default()
    })
}

/// The layers are stone, bricks, brushed metal and scales.
fn height(layer: u32, p: Vec2) -> f32 {
    let wave = |x: f32, y: f32| (TAU * (p.x * x + p.y * y)).sin();
    match layer {
        0 => 0.5 + 0.2 * wave(2.0 + wave(1.0, 3.0), 3.0) + 0.15 * wave(7.0, -5.0) * wave(4.0, 9.0),
        1 => {
            let shift = (p.y * 8.0).floor() * 0.5;
            let brick = Vec2::new((p.x * 4.0 + shift).fract(), (p.y * 8.0).fract());
            let edge = (brick.min(1.0 - brick) * Vec2::new(2.0, 1.0)).min_element();
            (edge * 10.0).min(1.0)
        }
        2 => 0.5 + 0.1 * wave(0.0, 31.0) * wave(1.0, 17.0),
        _ => 0.5 + 0.5 * wave(8.0, 8.0) * wave(8.0, -8.0),
    }
}

pub fn albedo(gpu: &Gpu) -> wgpu::TextureView {
    const COLORS: [[Vec3; 2]; LAYERS as usize] = [
        [Vec3::new(0.35, 0.33, 0.3), Vec3::new(0.6, 0.58, 0.55)],
        [Vec3::splat(0.55), Vec3::new(0.62, 0.22, 0.14)],
        [Vec3::splat(0.85), Vec3::ONE],
        [Vec3::new(0.08, 0.25, 0.22), Vec3::new(0.3, 0.75, 0.5)],
    ];
    layered(gpu, LAYERS, TextureViewDimension::D2Array, |layer, p| {
        let [low, high] = COLORS[layer as usize];
        low.lerp(high, height(layer, p)).extend(1.0).to_array()
    })
}

/// The normal in xy, the roughness and the occlusion.
pub fn surface(gpu: &Gpu) -> wgpu::TextureView {
    layered(gpu, LAYERS, TextureViewDimension::D2Array, |layer, p| {
        let step = 1.0 / TEXTURE_SIZE as f32;
        let slope = |d: Vec2| (height(layer, p - d) - height(layer, p + d)) * 1.5;
        let normal = Vec3::new(slope(Vec2::X * step), slope(Vec2::Y * step), 1.0).normalize();
        let (n, h) = (normal * 0.5 + 0.5, height(layer, p));
        [n.x, n.y, 1.0 - 0.3 * h, 0.6 + 0.4 * h]
    })
}

pub fn sky_color(direction: Vec3) -> Vec3 {
    let (horizon, up) = (Vec3::new(0.7, 0.75, 0.8), direction.y);
    if up < 0.0 {
        return horizon.lerp(Vec3::new(0.22, 0.2, 0.18), (-up * 4.0).min(1.0));
    }
    horizon.lerp(Vec3::new(0.12, 0.3, 0.65), up.sqrt())
}

pub fn sky(gpu: &Gpu) -> wgpu::TextureView {
    cube(gpu, |direction, _| sky_color(direction))
}

/// A cube map. `color` gets the direction and the place in the face.
pub fn cube(gpu: &Gpu, color: impl Fn(Vec3, Vec2) -> Vec3) -> wgpu::TextureView {
    layered(gpu, 6, TextureViewDimension::Cube, |face, p| {
        let (x, y) = (p.x * 2.0 - 1.0, p.y * 2.0 - 1.0);
        let direction = match face {
            0 => Vec3::new(1.0, -y, -x),
            1 => Vec3::new(-1.0, -y, x),
            2 => Vec3::new(x, 1.0, y),
            3 => Vec3::new(x, -1.0, -y),
            4 => Vec3::new(x, -y, 1.0),
            _ => Vec3::new(-x, -y, -1.0),
        };
        color(direction.normalize(), p).extend(1.0).to_array()
    })
}
