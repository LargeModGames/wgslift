//! The scene on the CPU: a rasterizer for its triangles, and the formulas of its shaders
//! written again in Rust.

use std::f32::consts::{PI, TAU};

use bytemuck::pod_collect_to_vec;
use demos::assets;
use demos::gpu::Gpu;
use demos::scene::{
    BLUR_WEIGHTS, GROUND_ID, INSTANCED, MATERIALS, Renderer, SHADOW_SIZE, SKINNED, SUN, SUN_COLOR,
    View, ambient_cube, bones, lights, ring, sun_camera,
};
use glam::{DMat3, DVec3, Mat3, Mat4, Vec2, Vec3, Vec3Swizzles};
use wgpu::TextureViewDimension;

/// Gives the scene textures that are so smooth that the filter of the GPU hardly matters.
pub fn smooth_textures(gpu: &Gpu, renderer: &mut Renderer) {
    let array = |texel: fn(u32, Vec2) -> [f32; 4]| {
        assets::layered(gpu, assets::LAYERS, TextureViewDimension::D2Array, texel)
    };
    renderer.albedo = array(|layer, uv| albedo(layer, uv).extend(1.0).to_array());
    renderer.surface = array(surface);
    // The pattern is only in the first mip.
    renderer.sky = assets::cube(gpu, |direction, place| {
        let texel = (place * 128.0).as_uvec2();
        let odd = (texel.x + texel.y) % 2 == 1;
        sky(direction) + if odd { 0.1 } else { -0.1 }
    });
}

fn albedo(layer: u32, uv: Vec2) -> Vec3 {
    let waves = [uv.x, uv.y, uv.x + uv.y].map(|x| 0.1 * (TAU * x).sin());
    Vec3::new(0.5, 0.3 + 0.1 * layer as f32, 0.6) + Vec3::from(waves)
}

/// The normal in xy, the roughness and the occlusion.
fn surface(layer: u32, uv: Vec2) -> [f32; 4] {
    let [x, y] = (TAU * uv).to_array();
    let roughness = 0.55 + 0.05 * x.cos();
    let occlusion = 0.6 + 0.1 * layer as f32 + 0.1 * y.cos();
    [
        0.5 + 0.1 * x.sin(),
        0.5 + 0.1 * y.sin(),
        roughness,
        occlusion,
    ]
}

fn sky(direction: Vec3) -> Vec3 {
    0.5 + 0.3 * direction
}

/// A vertex in the world. The last component of `uv` is 0.
#[derive(Clone, Copy)]
struct Vertex {
    position: Vec3,
    normal: Vec3,
    tangent: Vec3,
    uv: Vec3,
}

struct Triangle {
    id: u32,
    permutation: usize,
    layer: u32,
    corners: [Vertex; 3],
}

fn triangles(gpu: &Gpu, renderer: &Renderer, time: f32) -> Vec<Triangle> {
    let (ring, bones) = (ring(), bones(time));
    let mut triangles = Vec::new();
    for object in &renderer.objects {
        let read = |buffer| gpu.read(buffer).unwrap();
        let vertices: Vec<[u32; 14]> = pod_collect_to_vec(&read(&object.mesh.vertices));
        let indices: Vec<[u32; 3]> = pod_collect_to_vec(&read(&object.mesh.indices));
        for instance in 0..object.instances {
            let place = |vertex: &[u32; 14]| {
                let [joints, weights] = [vertex[12], vertex[13]].map(u32::to_le_bytes);
                let bone =
                    |i: usize| bones[usize::from(joints[i])] * (f32::from(weights[i]) / 255.0);
                let world: Mat4 = match object.permutation {
                    INSTANCED => ring[instance as usize],
                    SKINNED => (0..4).map(bone).sum(),
                    _ => object.world,
                };
                let [x, y, z, nx, ny, nz, tx, ty, tz, _, u, v, ..] = vertex.map(f32::from_bits);
                Vertex {
                    position: world.transform_point3(Vec3::new(x, y, z)),
                    normal: world.transform_vector3(Vec3::new(nx, ny, nz)),
                    tangent: world.transform_vector3(Vec3::new(tx, ty, tz)),
                    uv: Vec3::new(u, v, 0.0),
                }
            };
            let placed: Vec<Vertex> = vertices.iter().map(place).collect();
            triangles.extend(indices.iter().map(|corners| Triangle {
                id: object.id + instance,
                permutation: object.permutation,
                layer: object.layer,
                corners: corners.map(|i| placed[i as usize]),
            }));
        }
    }
    triangles
}

/// The nearest triangle at a pixel.
#[derive(Clone, Copy)]
struct Hit {
    depth: f64,
    triangle: usize,
    /// The barycentric coordinates divided by w.
    weights: DVec3,
}

const NOTHING: Hit = Hit {
    depth: 1.0,
    triangle: usize::MAX,
    weights: DVec3::ZERO,
};

/// Draws the triangles. The depth grows by `slope_bias` times the slope of the triangle.
fn rasterize(camera: Mat4, size: [u32; 2], triangles: &[Triangle], slope_bias: f64) -> Vec<Hit> {
    let [width, height] = size.map(f64::from);
    let mut hits = vec![NOTHING; (size[0] * size[1]) as usize];
    for (index, triangle) in triangles.iter().enumerate() {
        let corners = triangle
            .corners
            .map(|c| (camera * c.position.extend(1.0)).as_dvec4());
        let inverse = DMat3::from_cols_array_2d(&corners.map(|c| [c.x, c.y, c.w])).inverse();
        // The depth is this vector times (x, y, 1).
        let plane = inverse.transpose() * DVec3::from(corners.map(|c| c.z));
        let bias = slope_bias * (plane.x.abs() * 2.0 / width).max(plane.y.abs() * 2.0 / height);
        let range = |ends: [f64; 3], size: f64| {
            let ends = ends.map(|end| end * size);
            let (low, high) = (
                ends[0].min(ends[1]).min(ends[2]),
                ends[0].max(ends[1]).max(ends[2]),
            );
            match corners.iter().all(|c| c.w > 0.0) {
                true => low.max(0.0) as usize..high.ceil().clamp(0.0, size) as usize,
                false => 0..size as usize,
            }
        };
        let columns = range(corners.map(|c| c.x / c.w * 0.5 + 0.5), width);
        for y in range(corners.map(|c| 0.5 - c.y / c.w * 0.5), height) {
            for x in columns.clone() {
                let across = (x as f64 + 0.5) / width * 2.0 - 1.0;
                let up = 1.0 - (y as f64 + 0.5) / height * 2.0;
                let at = DVec3::new(across, up, 1.0);
                let weights = inverse * at;
                let depth = plane.dot(at) + bias;
                let hit = &mut hits[y * size[0] as usize + x];
                if weights.cmpge(DVec3::ZERO).all() && depth < hit.depth {
                    *hit = Hit {
                        depth,
                        triangle: index,
                        weights,
                    };
                }
            }
        }
    }
    hits
}

/// What `Surface` is in mesh.hlsl.
struct Material {
    diffuse: Vec3,
    f0: Vec3,
    normal: Vec3,
    to_eye: Vec3,
    a2: f32,
    nv: f32,
}

impl Material {
    fn fresnel(&self, cosine: f32) -> Vec3 {
        self.f0 + (1.0 - self.f0) * (1.0 - cosine).powi(5)
    }

    fn reflectance(&self, light: Vec3) -> Vec3 {
        let (a2, nv) = (self.a2, self.nv);
        let h = (light + self.to_eye).normalize();
        let nl = self.normal.dot(light).clamp(0.0, 1.0);
        let nh = self.normal.dot(h).clamp(0.0, 1.0);
        let distribution = a2 / (PI * (nh * nh * (a2 - 1.0) + 1.0).powi(2));
        let smith = |a: f32, b: f32| a * (b * b * (1.0 - a2) + a2).sqrt();
        let visibility = 0.5 / (smith(nl, nv) + smith(nv, nl)).max(1e-4);
        let f = self.fresnel(self.to_eye.dot(h).clamp(0.0, 1.0));
        ((1.0 - f) * self.diffuse / PI + f * distribution * visibility) * nl
    }
}

pub struct Reference {
    triangles: Vec<Triangle>,
    hits: Vec<Hit>,
    shadow_map: Vec<Hit>,
}

impl Reference {
    pub fn new(gpu: &Gpu, renderer: &Renderer, view: &View) -> Reference {
        let triangles = triangles(gpu, renderer, view.time);
        Reference {
            hits: rasterize(view.camera(), view.size, &triangles, 0.0),
            shadow_map: rasterize(sun_camera(), [SHADOW_SIZE; 2], &triangles, 2.0),
            triangles,
        }
    }

    /// The id and the linear color of a pixel, or `None` where the sky is.
    pub fn pixel(&self, index: usize, view: &View) -> Option<(u32, Vec3)> {
        let hit = &self.hits[index];
        let triangle = self.triangles.get(hit.triangle)?;
        let weights = (hit.weights / hit.weights.element_sum()).as_vec3();
        let mix = |value: fn(Vertex) -> Vec3| {
            let [a, b, c] = triangle.corners.map(value);
            Mat3::from_cols(a, b, c) * weights
        };
        let world = mix(|v| v.position);
        let (tint, roughness, metalness, scale) = MATERIALS[triangle.layer as usize];
        let uv = mix(|v| v.uv).xy() * Vec2::from(scale);
        let mut albedo = albedo(triangle.layer, uv) * Vec3::from(tint);
        if triangle.id == GROUND_ID && (world.x.floor() + world.z.floor()) as i32 & 1 == 1 {
            albedo *= 0.6;
        }
        let [x, y, rough, occlusion] = surface(triangle.layer, uv);
        let mut normal = mix(|v| v.normal).normalize();
        if triangle.permutation != INSTANCED {
            let bump = Vec2::new(x, y) * 2.0 - 1.0;
            let tangent = mix(|v| v.tangent);
            let tangent = (tangent - normal * normal.dot(tangent)).normalize();
            let frame = Mat3::from_cols(tangent, normal.cross(tangent), normal);
            normal = (frame * bump.extend((1.0 - bump.length_squared()).sqrt())).normalize();
        }
        let roughness = (roughness * rough).clamp(0.05, 1.0);
        let to_eye = (view.eye() - world).normalize();
        let material = Material {
            diffuse: albedo * (1.0 - metalness),
            f0: Vec3::splat(0.04).lerp(albedo, metalness),
            normal,
            to_eye,
            a2: roughness.powi(4),
            nv: normal.dot(to_eye).clamp(0.0, 1.0) + 1e-3,
        };

        let mut color = material.reflectance(SUN.normalize()) * Vec3::from(SUN_COLOR);
        if view.shadows {
            color *= self.sun_visibility(world + normal * 0.03);
        }
        let lights = if view.lights { lights() } else { Vec::new() };
        for [x, y, z, radius, r, g, b, speed] in lights {
            let (sin, cos) = (view.time * speed).sin_cos();
            let to_light = Vec3::new(x * cos - z * sin, y, x * sin + z * cos) - world;
            let distance = to_light.length();
            if distance < radius {
                let edge = 1.0 - (distance / radius).powi(4);
                let attenuation = edge * edge / (distance * distance + 0.01);
                let reflected = material.reflectance(to_light / distance);
                color += reflected * Vec3::new(r, g, b) * attenuation;
            }
        }

        let sides = [0, 1, 2].map(|i| ambient_cube()[i * 2 + usize::from(normal[i] < 0.0)]);
        let ambient = Mat3::from_cols(sides[0], sides[1], sides[2]) * (normal * normal);
        let mirror = sky((-to_eye).reflect(normal));
        let mirror = mirror * material.fresnel(material.nv) * (1.0 - 0.7 * roughness);
        color += (ambient * material.diffuse + mirror) * occlusion;
        Some((triangle.id, color))
    }

    /// The mean of 3x3 comparisons, each with a bilinear filter: 4x4 texels.
    fn sun_visibility(&self, world: Vec3) -> f32 {
        let p = sun_camera().transform_point3(world);
        if p.x.abs() > 1.0 || p.y.abs() > 1.0 {
            return 1.0;
        }
        let texel = (p.xy() * Vec2::new(0.5, -0.5) + 0.5) * SHADOW_SIZE as f32 - 0.5;
        let weights = |f: f32| [1.0 - f, 1.0, 1.0, f];
        let last = SHADOW_SIZE as f32 - 1.0;
        let mut sum = 0.0;
        for (j, across) in (-1..).zip(weights(texel.y.rem_euclid(1.0))) {
            for (i, along) in (-1..).zip(weights(texel.x.rem_euclid(1.0))) {
                let at = texel.floor() + Vec2::new(i as f32, j as f32);
                let at = at.clamp(Vec2::ZERO, Vec2::splat(last)).as_uvec2();
                let depth = self.shadow_map[(at.y * SHADOW_SIZE + at.x) as usize].depth;
                sum += if f64::from(p.z.min(1.0)) <= depth {
                    along * across
                } else {
                    0.0
                };
            }
        }
        sum / 9.0
    }
}

/// The image that post.hlsl makes, from 0 to 255.
pub fn post(hdr: &[Vec3], ids: &[u32], [width, height]: [u32; 2], selected: u32) -> Vec<Vec3> {
    const LUMINANCE: Vec3 = Vec3::new(0.2126, 0.7152, 0.0722);
    let (width, height) = (width as i32, height as i32);
    let (columns, rows) = (width / 4, height / 4);
    let small = |image: &[Vec3], x: i32, y: i32| {
        image[(y.clamp(0, rows - 1) * columns + x.clamp(0, columns - 1)) as usize]
    };
    let bright = |i: i32| {
        let first = i / columns * 4 * width + i % columns * 4;
        let color: Vec3 = (0..16)
            .map(|t| hdr[(first + t / 4 * width + t % 4) as usize])
            .sum();
        let bright = (color.dot(LUMINANCE) / 16.0 - 1.0).max(0.0);
        color / 16.0 * bright / (bright + 1.0)
    };
    let mut bloom: Vec<Vec3> = (0..columns * rows).map(bright).collect();
    for [dx, dy] in [[1, 0], [0, 1]] {
        let blurred = |i: i32| {
            let taps = (-4..=4).map(|t: i32| {
                let texel = small(&bloom, i % columns + t * dx, i / columns + t * dy);
                texel * BLUR_WEIGHTS[t.unsigned_abs() as usize]
            });
            taps.sum()
        };
        bloom = (0..columns * rows).map(blurred).collect();
    }
    let pixel = |i: i32| {
        let (x, y) = (i % width, i / width);
        let inside = |dx: i32, dy: i32| {
            let (x, y) = (x + dx, y + dy);
            let id = (0..width).contains(&x) && (0..height).contains(&y);
            (if id { ids[(y * width + x) as usize] } else { 0 }) == selected
        };
        let around = [(-2, 0), (2, 0), (0, -2), (0, 2)];
        if selected != 0
            && around
                .iter()
                .any(|&(dx, dy)| inside(dx, dy) != inside(0, 0))
        {
            return Vec3::new(1.0, 0.6, 0.1) * 255.0;
        }
        let at = (Vec2::new(x as f32, y as f32) + 0.5) / 4.0 - 0.5;
        let ([left, top], f) = (at.floor().as_ivec2().to_array(), at - at.floor());
        let row = |y| small(&bloom, left, y).lerp(small(&bloom, left + 1, y), f.x);
        let color = hdr[i as usize] + row(top).lerp(row(top + 1), f.y);
        let l = color.dot(LUMINANCE);
        let mapped = color * (1.0 + l / 36.0) / (1.0 + l);
        let srgb = |c: f32| match c.min(1.0) {
            c if c <= 0.0031308 => c * 12.92,
            c => 1.055 * c.powf(1.0 / 2.4) - 0.055,
        };
        Vec3::from(mapped.to_array().map(srgb)) * 255.0
    };
    (0..width * height).map(pixel).collect()
}
