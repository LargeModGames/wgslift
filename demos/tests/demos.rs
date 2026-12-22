//! Runs both demos without a window. The checks compare with the geometry on the CPU, not
//! with a stored image.

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard};

use demos::compute::JOBS;
use demos::gpu::{BACKENDS, Gpu};
use demos::scene::{self, GROUND_ID, Image, Renderer, SPHERE, SPHERE_ID, SUN, View};
use demos::shaders::FOLDER;
use glam::{Vec3, Vec4Swizzles};

const SIZE: [u32; 2] = [640, 360];

/// One test at a time uses the GPU.
fn turn() -> MutexGuard<'static, ()> {
    static GPU: Mutex<()> = Mutex::new(());
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

/// Runs `test` on each back end that has an adapter.
fn each_gpu(mut test: impl FnMut(Gpu)) {
    let _turn = turn();
    for &backend in BACKENDS {
        match Gpu::new(backend, &scene::needs(Path::new(FOLDER)).unwrap()).unwrap() {
            Some(gpu) => test(gpu),
            None => eprintln!("skipped: {backend:?} has no adapter"),
        }
    }
}

fn renderer(gpu: Gpu, shaders: &Path) -> Renderer {
    let format = wgpu::TextureFormat::Rgba8Unorm;
    Renderer::new(Rc::new(gpu), shaders, format).unwrap()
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

/// The ray meets a sphere in the place of the large one.
fn meets(origin: Vec3, direction: Vec3, radius: f32) -> bool {
    let to_center = SPHERE.0 - origin;
    let along = to_center.dot(direction);
    along > 0.0 && (to_center - direction * along).length() < radius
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

fn brightness(image: &Image) -> Vec<f32> {
    let texels = image.hdr.iter();
    texels
        .map(|t| t[..3].iter().map(|&c| half(c)).sum())
        .collect()
}

fn check(frame: &Image, view: &View) {
    let hdr = brightness(frame);
    assert!(
        hdr.iter().all(|v| v.is_finite() && *v >= 0.0),
        "NaN or below 0"
    );
    assert!(
        hdr.iter().any(|&v| v > 3.0),
        "nothing for the tone map to compress"
    );
    let white = frame.color.iter().filter(|c| c[..3] == [255; 3]).count();
    assert!(white * 200 < frame.color.len(), "{white} white pixels");
    let mean = frame.color.iter().map(|c| u64::from(c[1])).sum::<u64>() / frame.color.len() as u64;
    assert!((60..200).contains(&mean), "the mean is {mean}");

    // The silhouette of the sphere, where nothing else is in front.
    let (mut covered, mut wrong) = (0, 0);
    for (ray, &id) in rays(view).zip(&frame.ids) {
        let expected = meets(view.eye(), ray, SPHERE.1);
        covered += u32::from(id == SPHERE_ID);
        wrong += u32::from(if expected {
            id <= GROUND_ID
        } else {
            id == SPHERE_ID
        });
    }
    assert!(
        covered > 5000 && wrong * 100 < covered,
        "{wrong} of {covered} are wrong"
    );
}

#[test]
fn the_scene_is_right_and_stable_and_the_same_on_all_back_ends() {
    let mut frames: Vec<Image> = Vec::new();
    each_gpu(|gpu| {
        let mut renderer = renderer(gpu, Path::new(FOLDER));
        let view = View::new(SIZE, 0.5);
        let frame = renderer.capture(&view).unwrap();
        check(&frame, &view);
        let again = renderer.capture(&view).unwrap();
        assert!(
            frame.color == again.color && frame.hdr == again.hdr,
            "two frames differ"
        );

        // The sphere throws a shadow where the ray to the sun meets it.
        let dark = View {
            lights: false,
            ..view
        };
        let shadow = brightness(&renderer.capture(&dark).unwrap());
        let lit = View {
            shadows: false,
            ..dark
        };
        let lit = brightness(&renderer.capture(&lit).unwrap());
        let (mut inside, mut same, mut ground) = (Vec::new(), 0, 0);
        for (i, ray) in rays(&view)
            .enumerate()
            .filter(|(i, _)| frame.ids[*i] == GROUND_ID)
        {
            let point = view.eye() - ray * (view.eye().y / ray.y);
            ground += 1;
            same += u32::from(shadow[i] == lit[i]);
            if meets(point, SUN.normalize(), SPHERE.1 * 0.9) {
                inside.push(shadow[i] / lit[i]);
            }
        }
        assert!(inside.len() > 500, "{} pixels in the shadow", inside.len());
        assert!(
            inside.iter().all(|&r| r < 0.6),
            "{:?}",
            inside.iter().cloned().fold(0.0, f32::max)
        );
        assert!(same * 2 > ground, "only {same} of {ground} pixels are lit");

        let selected = View {
            selected: SPHERE_ID,
            ..view
        };
        let outlined = renderer.capture(&selected).unwrap();
        let changed = outlined
            .color
            .iter()
            .zip(&frame.color)
            .filter(|(a, b)| a != b);
        let changed: Vec<_> = changed.map(|(a, _)| *a).collect();
        assert!(
            (200..4000).contains(&changed.len()),
            "{} pixels",
            changed.len()
        );
        assert!(
            changed
                .iter()
                .all(|c| *c == [255, 153, 26, 255] || *c == [255, 153, 25, 255])
        );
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

#[test]
fn a_changed_shader_is_loaded_and_a_broken_one_keeps_the_old_pipeline() {
    each_gpu(|gpu| {
        let root = copy_shaders("reload");
        let mut renderer = renderer(gpu, &root);
        let view = View::new(SIZE, 0.0);
        let first = renderer.capture(&view).unwrap();
        assert!(renderer.reload().is_empty());

        let include = root.join("scene/common.hlsli");
        let text = fs::read_to_string(&include).unwrap();
        fs::write(
            &include,
            text.replace("return dot(color,", "return dott(color,"),
        )
        .unwrap();
        let errors = renderer.reload();
        assert_eq!(errors.len(), 11, "one for each program: {errors:?}");
        assert!(
            errors[0].starts_with("scene/common.hlsli:"),
            "{}",
            errors[0]
        );
        assert!(renderer.reload().is_empty(), "the same error comes twice");
        assert!(renderer.capture(&view).unwrap().color == first.color);

        // Without the culling every light is in every tile, which must not change the image.
        fs::write(&include, text).unwrap();
        let cull = root.join("scene/cull.hlsl");
        let text = fs::read_to_string(&cull).unwrap();
        fs::write(&cull, text.replace("if (visible)", "if (true)")).unwrap();
        assert_eq!(renderer.reload(), [""; 0]);
        assert!(
            renderer.capture(&view).unwrap().hdr == first.hdr,
            "the culling removes light"
        );

        let post = root.join("scene/post.hlsl");
        let text = fs::read_to_string(&post).unwrap();
        fs::write(&post, text.replace("white = 6", "white = 60")).unwrap();
        assert_eq!(renderer.reload(), [""; 0]);
        assert!(
            renderer.capture(&view).unwrap().color != first.color,
            "the change has no effect"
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
