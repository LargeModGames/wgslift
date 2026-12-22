//! Runs both demos without a window. The scene is compared with the same formulas on the
//! CPU, not with a stored image.

mod reference;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard};

use demos::assets::sky_color;
use demos::compute::JOBS;
use demos::gpu::{BACKENDS, Gpu};
use demos::scene::{self, GROUND_ID, Image, RING_ID, Renderer, SPHERE_ID, View};
use demos::shaders::FOLDER;
use glam::{Vec3, Vec4Swizzles};
use reference::{Reference, post, smooth_textures};

const SIZE: [u32; 2] = [640, 360];

/// One test at a time uses the GPU.
fn turn() -> MutexGuard<'static, ()> {
    static GPU: Mutex<()> = Mutex::new(());
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

/// Runs `test` on each back end that has an adapter.
fn each_gpu(mut test: impl FnMut(Rc<Gpu>)) {
    let _turn = turn();
    for &backend in BACKENDS {
        match Gpu::new(backend, &scene::needs(Path::new(FOLDER)).unwrap()).unwrap() {
            Some(gpu) => test(Rc::new(gpu)),
            None => eprintln!("skipped: {backend:?} has no adapter"),
        }
    }
}

fn renderer(gpu: Rc<Gpu>, shaders: &Path) -> Renderer {
    Renderer::new(gpu, shaders, wgpu::TextureFormat::Rgba8Unorm).unwrap()
}

/// The ray through the center of each pixel.
fn rays(view: &View) -> impl Iterator<Item = Vec3> {
    let (inverse, eye, [width, height]) = (view.camera().inverse(), view.eye(), view.size);
    (0..width * height).map(move |i| {
        let x = ((i % width) as f32 + 0.5) / width as f32 * 2.0 - 1.0;
        let y = 1.0 - ((i / width) as f32 + 0.5) / height as f32 * 2.0;
        let far = inverse * glam::Vec4::new(x, y, 1.0, 1.0);
        (far.xyz() / far.w - eye).normalize()
    })
}

fn half(bits: u16) -> f32 {
    let (exponent, fraction) = (i32::from(bits >> 10 & 31), f32::from(bits & 1023) / 1024.0);
    let value = match exponent {
        0 => fraction * 2f32.powi(-14),
        31 => f32::NAN,
        _ => (1.0 + fraction) * 2f32.powi(exponent - 15),
    };
    if bits >> 15 == 1 { -value } else { value }
}

/// The linear colors before the tone map.
fn linear(image: &Image) -> Vec<Vec3> {
    let texels = image.hdr.iter();
    texels
        .map(|t| Vec3::new(half(t[0]), half(t[1]), half(t[2])))
        .collect()
}

#[test]
fn each_pixel_has_the_object_and_the_color_of_the_cpu() {
    each_gpu(|gpu| {
        let mut renderer = renderer(gpu.clone(), Path::new(FOLDER));
        smooth_textures(&gpu, &mut renderer);
        let view = View::new(SIZE, 0.5);
        let reference = Reference::new(&gpu, &renderer, &view);
        for on in [true, false] {
            let view = View {
                lights: on,
                shadows: on,
                ..view
            };
            let frame = renderer.capture(&view).unwrap();
            // The pixels of each object, and the ones with a wrong id or a wrong color.
            let mut objects: BTreeMap<u32, [u32; 3]> = BTreeMap::new();
            for (i, color) in linear(&frame).into_iter().enumerate() {
                let (id, expected) = reference.pixel(i, &view).unwrap_or((0, color));
                let error = (color - expected).abs().max_element();
                let [pixels, ids, colors] = objects.entry(id.min(RING_ID)).or_default();
                *pixels += 1;
                *ids += u32::from(frame.ids[i] != id);
                *colors += u32::from(error.is_nan() || error > 0.05 * expected.max_element());
            }
            println!("[pixels, wrong ids, wrong colors] of each object: {objects:?}");
            assert_eq!(objects.len(), 6);
            for (id, [pixels, ids, colors]) in objects {
                // The normals of the ground hardly change, so only the shadows have edges.
                let one_of = if id == GROUND_ID { 500 } else { 20 };
                assert!(ids * 1000 < pixels && colors * one_of < pixels);
            }
        }
    });
}

#[test]
fn the_image_is_right_and_stable_and_the_same_on_all_back_ends() {
    let mut frames: Vec<Image> = Vec::new();
    each_gpu(|gpu| {
        let mut renderer = renderer(gpu, Path::new(FOLDER));
        let view = View {
            selected: SPHERE_ID,
            ..View::new(SIZE, 0.5)
        };
        let frame = renderer.capture(&view).unwrap();
        let again = renderer.capture(&view).unwrap();
        assert!(
            frame.color == again.color && frame.hdr == again.hdr,
            "two frames differ"
        );

        let hdr = linear(&frame);
        for (i, ray) in rays(&view).enumerate().filter(|(i, _)| frame.ids[*i] == 0) {
            // The horizon is too sharp for the texture.
            let error = (hdr[i] - sky_color(ray)).abs().max_element();
            assert!(error < 0.005 || ray.y.abs() < 0.02, "{ray} is {}", hdr[i]);
        }
        let expected = post(&hdr, &frame.ids, SIZE, SPHERE_ID);
        for (i, (found, expected)) in frame.color.iter().zip(expected).enumerate() {
            let found = Vec3::from([found[0], found[1], found[2]].map(f32::from));
            let error = (found - expected).abs().max_element();
            assert!(error < 1.0, "pixel {i} is {found}, not {expected}");
        }
        frames.push(frame);
    });
    if let [a, b] = &frames[..] {
        let channels = a.color.as_flattened().iter().zip(b.color.as_flattened());
        let differences: Vec<u8> = channels.map(|(a, b)| a.abs_diff(*b)).collect();
        let mean =
            differences.iter().map(|&d| f64::from(d)).sum::<f64>() / differences.len() as f64;
        let large = differences.iter().filter(|&&d| d > 8).count();
        println!("the back ends differ by {mean:.1e} of 255, {large} channels by more than 8");
        assert!(mean < 0.1 && large * 1000 < differences.len());
    }
}

/// A copy of the shaders of the scene that a test can change.
fn copy_shaders(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(root.join("scene")).unwrap();
    for file in fs::read_dir(Path::new(FOLDER).join("scene")).unwrap() {
        let path = file.unwrap().path();
        fs::copy(&path, root.join("scene").join(path.file_name().unwrap())).unwrap();
    }
    root
}

/// Edits of the scene shaders: the file, the old text, the new one, and the error.
const EDITS: [(&str, &str, &str, &str); 9] = [
    (
        "common.hlsli",
        "return dot(color,",
        "return dott(color,",
        "scene/common.hlsli:",
    ),
    ("post.hlsl", "white = 6", "white = 60", ""),
    // The shader no longer uses a constant buffer.
    ("post.hlsl", " - g_threshold", "", ""),
    ("post.hlsl", "float2 step =", "return 0; float2 step =", ""),
    (
        "mesh.hlsl",
        "float roughness =",
        "PixelOut early = { float4(normal, 1), 0 }; return early; float roughness =",
        "",
    ),
    // The host does not have what the shader needs.
    (
        "post.hlsl",
        "g_threshold",
        "g_limit",
        "the shader has no `g_threshold` in `Post`",
    ),
    (
        "post.hlsl",
        "float4 psToneMap(",
        "Texture2D g_lut; float4 psToneMap(float4 p : SV_Position) : SV_Target { return g_lut[p.xy]; } float4 old(",
        "no resource for `g_lut`",
    ),
    (
        "post.hlsl",
        "Texture2D<uint> ",
        "Texture2D<float> ",
        "Validation Error",
    ),
    (
        "sky.hlsl",
        "float4 psSky(",
        "Texture2D g_more[17]; float4 psSky(float4 p : SV_Position) : SV_Target {
            float4 sum = 0; for (int i = 0; i < 17; i++) sum += g_more[i][p.xy]; return sum; } float4 old(",
        "Validation Error",
    ),
];

#[test]
fn a_changed_shader_is_loaded_and_after_an_error_the_old_one_stays() {
    each_gpu(|gpu| {
        let root = copy_shaders("reload");
        let mut renderer = renderer(gpu, &root);
        let view = View::new(SIZE, 0.0);
        let first = renderer.capture(&view).unwrap();
        for (file, old, new, error) in EDITS {
            let path = root.join("scene").join(file);
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.contains(old), "{old}");
            fs::write(&path, text.replace(old, new)).unwrap();
            let result = renderer.reload();
            let same = renderer.capture(&view).unwrap().color == first.color;
            match result {
                Ok(()) => assert!(error.is_empty() && !same, "`{new}` has no effect"),
                Err(e) => assert!(
                    !error.is_empty() && e.contains(error) && same,
                    "`{new}`: {e}"
                ),
            }
            assert_eq!(renderer.reload(), Ok(()), "the same error comes twice");
            fs::write(&path, text).unwrap();
            assert_eq!(renderer.reload(), Ok(()));
        }

        // Without the culling every light is in every tile, which must not change the image.
        let cull = root.join("scene/cull.hlsl");
        let text = fs::read_to_string(&cull).unwrap();
        fs::write(&cull, text.replace("if (visible)", "if (true)")).unwrap();
        assert_eq!(renderer.reload(), Ok(()));
        assert!(
            renderer.capture(&view).unwrap().hdr == first.hdr,
            "the culling removes light"
        );
    });
}

#[test]
fn the_compute_shaders_give_the_results_of_the_cpu() {
    each_gpu(|gpu| {
        let shaders = Path::new(FOLDER);
        for job in &JOBS {
            let variants = job.variants(&gpu, shaders).unwrap();
            for &size in job.sizes {
                let result = (job.run)(&gpu, &variants, size, 1);
                result.unwrap_or_else(|e| panic!("{} {size:?}: {e}", job.name));
            }
        }
    });
}
