//! Compute shaders in HLSL that are checked against the same algorithm on the CPU.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use bytemuck::{cast_slice, pod_collect_to_vec};
use wgpu::{BindingResource, BufferUsages, ComputePass, TextureFormat, TextureUsages};

use crate::gpu::Gpu;
use crate::kernel::Kernel;
use crate::shaders::Sources;

/// The shaders of one job, from one translation.
pub type Variant = Vec<Kernel>;
/// The 5th percentile, the median and the 95th percentile of the times of each variant.
type Times = Result<Vec<[Duration; 3]>, String>;

pub struct Job {
    pub name: &'static str,
    file: &'static str,
    entries: &'static [&'static str],
    /// The same algorithm in WGSL that was written by hand.
    by_hand: Option<&'static str>,
    pub sizes: &'static [[u32; 3]],
    /// Runs all variants in turn and checks the output of each one.
    pub run: fn(&Gpu, &[Variant], [u32; 3], rounds: usize) -> Times,
}

pub const JOBS: [Job; 4] = [
    Job {
        name: "radix sort",
        file: "compute/sort.hlsl",
        entries: &["csCount", "csReduce", "csScan", "csScatter"],
        by_hand: None,
        sizes: &[
            [1, 1, 1],
            [255, 1, 1],
            [257, 1, 1],
            [65_537, 1, 1],
            [1_048_579, 1, 1],
        ],
        run: sort,
    },
    Job {
        name: "separable filter",
        file: "compute/filter.hlsl",
        entries: &["csFilter"],
        by_hand: Some("compute/filter.wgsl"),
        sizes: &[
            [1, 1, 1],
            [7, 3, 1],
            [8, 16, 1],
            [251, 131, 1],
            [1920, 1080, 1],
        ],
        run: filter,
    },
    Job {
        name: "matrix product",
        file: "compute/multiply.hlsl",
        entries: &["csMultiply"],
        by_hand: Some("compute/multiply.wgsl"),
        sizes: &[[1, 1, 1], [3, 5, 7], [64, 64, 64], [511, 512, 513]],
        run: multiply,
    },
    Job {
        name: "histogram",
        file: "compute/histogram.hlsl",
        entries: &["csHistogram"],
        by_hand: None,
        sizes: &[
            [1, 1, 1],
            [16_383, 1, 1],
            [16_385, 1, 1],
            [67_108_869, 1, 1],
        ],
        run: histogram,
    },
];

pub const VARIANTS: [&str; 3] = ["bounds checks", "no bounds checks", "WGSL by hand"];

impl Job {
    /// The `VARIANTS`, without the last one when there is no WGSL.
    pub fn variants(&self, gpu: &Gpu, shaders: &Path) -> Result<Vec<Variant>, String> {
        let mut variants: Vec<Variant> = Vec::new();
        for bounds_checks in [true, false] {
            let sources = &mut Sources::new(shaders);
            let kernels = self.entries.iter();
            let kernels =
                kernels.map(|entry| Kernel::new(gpu, sources, self.file, entry, bounds_checks));
            variants.push(kernels.collect::<Result<_, _>>()?);
        }
        if let Some(file) = self.by_hand {
            let wgsl = fs::read_to_string(shaders.join(file)).map_err(|e| e.to_string())?;
            variants.push(vec![variants[0][0].by_hand(gpu, &wgsl)?]);
        }
        Ok(variants)
    }
}

/// Runs one compute pass. The time comes from timestamp queries, or from the clock of
/// the CPU on a device without them.
fn timed(
    gpu: &Gpu,
    record: impl FnOnce(&mut ComputePass<'_>) -> Result<(), String>,
) -> Result<Duration, String> {
    let features = gpu.device.features();
    let queries = features.contains(wgpu::Features::TIMESTAMP_QUERY).then(|| {
        gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
            label: None,
            ty: wgpu::QueryType::Timestamp,
            count: 2,
        })
    });
    let times = gpu.buffer(&[0; 16], BufferUsages::QUERY_RESOLVE);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: None,
            timestamp_writes: queries
                .as_ref()
                .map(|query_set| wgpu::ComputePassTimestampWrites {
                    query_set,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: Some(1),
                }),
        });
        record(&mut pass)?;
    }
    if let Some(queries) = &queries {
        encoder.resolve_query_set(queries, 0..2, &times, 0);
    }
    let start = Instant::now();
    gpu.checked(|| gpu.queue.submit([encoder.finish()]))?;
    let ticks: Vec<u64> = pod_collect_to_vec(&gpu.read(&times)?);
    Ok(match queries {
        Some(_) => {
            let ticks = ticks[1].saturating_sub(ticks[0]) as f64;
            Duration::from_secs_f64(ticks * f64::from(gpu.queue.get_timestamp_period()) * 1e-9)
        }
        None => start.elapsed(),
    })
}

/// The variants take turns, so that a change of the GPU clock meets all of them.
fn measure(
    gpu: &Gpu,
    variants: &[Variant],
    rounds: usize,
    record: impl Fn(&Variant, &mut ComputePass<'_>) -> Result<(), String>,
    check: impl Fn() -> Result<(), String>,
) -> Times {
    let mut times = vec![Vec::new(); variants.len()];
    for round in 0..rounds {
        for (variant, times) in variants.iter().zip(&mut times) {
            times.push(timed(gpu, |pass| record(variant, pass))?);
            if round == 0 {
                check()?;
            }
        }
    }
    let percentiles = |mut times: Vec<Duration>| {
        times.sort();
        [5, 50, 95].map(|percent| times[times.len() * percent / 100])
    };
    Ok(times.into_iter().map(percentiles).collect())
}

/// Numbers from 0 to 2^32: a counter whose bits are mixed with the golden ratio.
fn random(count: u32) -> impl Iterator<Item = u32> {
    let mix = |x: u32| (x ^ (x >> 16)).wrapping_mul(0x9e37_79b9);
    (1..=count).map(move |i| mix(mix(mix(i))))
}

/// Floats from -1 to 1.
fn random_floats(count: u32) -> Vec<f32> {
    let floats = random(count).map(|x| (x >> 8) as f32 / (1 << 23) as f32 - 1.0);
    floats.collect()
}

/// The error of one operation: WGSL rounds sums and products to one of the two nearest
/// floats, so it is below 2^-23 of the result.
const ROUNDING: f64 = f32::EPSILON as f64;

fn compare(found: &[f32], expected: impl Iterator<Item = (f64, f64)>) -> Result<(), String> {
    for (i, (found, (expected, bound))) in found.iter().zip(expected).enumerate() {
        let error = (f64::from(*found) - expected).abs();
        if error.is_nan() || error > bound {
            return Err(format!(
                "element {i} is {found}, not {expected} +- {bound:e}"
            ));
        }
    }
    Ok(())
}

fn sort(gpu: &Gpu, variants: &[Variant], [count, ..]: [u32; 3], rounds: usize) -> Times {
    // With 20 random bits many keys are equal, and the value shows if the sort is stable.
    let keys = random(count).map(|key| key & 0xff0f_00ff);
    let pairs: Vec<[u32; 2]> = keys.zip(0..).map(|(key, value)| [key, value]).collect();
    let mut expected = pairs.clone();
    expected.sort_by_key(|[key, _]| *key);

    let usage = BufferUsages::STORAGE | BufferUsages::COPY_DST;
    let buffers = [0, 1].map(|_| gpu.buffer(cast_slice(&pairs), usage));
    let blocks = count.div_ceil(256);
    // The counts of all digits, the sums of each 256 of them, and so on.
    let mut levels = vec![blocks * 16];
    while levels[levels.len() - 1] > 1 {
        levels.push(levels[levels.len() - 1].div_ceil(256));
    }
    let sums: Vec<_> = levels
        .iter()
        .map(|&count| gpu.buffer(&vec![0; count as usize * 4], usage))
        .collect();
    let record = |kernels: &Variant, pass: &mut ComputePass<'_>| {
        let [count_digits, reduce, scan, scatter] = &kernels[..] else {
            return Err("the sort has 4 shaders".to_string());
        };
        let last = levels.len() - 1;
        let mut steps = vec![(count_digits, count, 0)];
        // Nothing is before the last level, so its sum stays 0.
        steps.extend((0..last - 1).map(|i| (reduce, levels[i], i)));
        steps.extend((0..last).rev().map(|i| (scan, levels[i], i)));
        steps.push((scatter, count, 0));
        gpu.queue.write_buffer(&buffers[0], 0, cast_slice(&pairs));
        for digit in 0..8 {
            for &(kernel, count, level) in &steps {
                let mut values = kernel.uniforms("Params")?;
                values.set("g_count", &[count])?;
                values.set("g_shift", &[digit as u32 * 4])?;
                values.set("g_blocks", &[blocks])?;
                let values = gpu.buffer(&values.bytes, BufferUsages::UNIFORM);
                let resources = [
                    ("Params", values.as_entire_binding()),
                    ("g_in", buffers[digit % 2].as_entire_binding()),
                    ("g_out", buffers[1 - digit % 2].as_entire_binding()),
                    ("g_counts", sums[level].as_entire_binding()),
                    ("g_sums", sums[level + 1].as_entire_binding()),
                ];
                kernel.dispatch(gpu, pass, &resources, [count, 1, 1])?;
            }
        }
        Ok(())
    };
    measure(gpu, variants, rounds, record, || {
        let found: Vec<[u32; 2]> = pod_collect_to_vec(&gpu.read(&buffers[0])?);
        match found.iter().zip(&expected).position(|(a, b)| a != b) {
            Some(i) => Err(format!("pair {i} is {:?}, not {:?}", found[i], expected[i])),
            None => Ok(()),
        }
    })
}

fn filter(gpu: &Gpu, variants: &[Variant], [width, height, _]: [u32; 3], rounds: usize) -> Times {
    const RADIUS: usize = 8;
    let weights: [f32; RADIUS + 1] =
        std::array::from_fn(|i| 0.14 * (-((i * i) as f32) / 16.0).exp());
    let image = random_floats(width * height * 4);
    let pass = |source: &[f64], step: [usize; 2]| -> Vec<f64> {
        let (w, h) = (width as usize, height as usize);
        let at = |x: usize, y: usize, i: usize| source[(y.min(h - 1) * w + x.min(w - 1)) * 4 + i];
        let texels = (0..h).flat_map(|y| (0..w).flat_map(move |x| (0..4).map(move |i| (x, y, i))));
        texels
            .map(|(x, y, i)| {
                let sides = (1..=RADIUS).map(|r| {
                    let (dx, dy) = (step[0] * r, step[1] * r);
                    let low = at(x.saturating_sub(dx), y.saturating_sub(dy), i);
                    (low + at(x + dx, y + dy, i)) * f64::from(weights[r])
                });
                at(x, y, i) * f64::from(weights[0]) + sides.sum::<f64>()
            })
            .collect()
    };
    let exact: Vec<f64> = image.iter().map(|&v| v.into()).collect();
    let expected = pass(&pass(&exact, [1, 0]), [0, 1]);

    let size = [width, height];
    let usage = TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING;
    let textures = [0, 1, 2].map(|_| gpu.texture(size, TextureFormat::Rgba32Float, usage));
    gpu.write_texture(&textures[0], cast_slice(&image));
    let views = textures
        .each_ref()
        .map(|t| t.create_view(&Default::default()));
    let record = |kernels: &Variant, pass: &mut ComputePass<'_>| {
        for (i, axis) in [[1, 0], [0, 1]].into_iter().enumerate() {
            let mut values = kernels[0].uniforms("Params")?;
            values.set("g_axis", &axis)?;
            values.set("g_radius", &[RADIUS as i32])?;
            values.set("g_weights", &weights)?;
            let values = gpu.buffer(&values.bytes, BufferUsages::UNIFORM);
            let resources = [
                ("Params", values.as_entire_binding()),
                ("g_in", BindingResource::TextureView(&views[i])),
                ("g_out", BindingResource::TextureView(&views[i + 1])),
            ];
            kernels[0].dispatch(gpu, pass, &resources, [width, height, 1])?;
        }
        Ok(())
    };
    // Each axis has a sum of two texels, a product and `RADIUS` more sums. The image is
    // below 1 and the weights add up to less than 1.01.
    let bound = 2.0 * (RADIUS + 2) as f64 * ROUNDING * 1.03;
    measure(gpu, variants, rounds, record, || {
        let found: Vec<f32> = pod_collect_to_vec(&gpu.read_texture(&textures[2])?);
        // The next variant must write its own output.
        gpu.write_texture(&textures[2], &vec![0; found.len() * 4]);
        compare(&found, expected.iter().map(|&v| (v, bound)))
    })
}

fn multiply(gpu: &Gpu, variants: &[Variant], size: [u32; 3], rounds: usize) -> Times {
    let [rows, inner, columns] = size;
    let left = random_floats(rows * inner);
    let mut right = random_floats(inner * columns);
    right.reverse();
    // The sum of the products, and of their absolute values for the bound.
    let mut expected = vec![(0.0, 0.0); (rows * columns) as usize];
    for (row, left) in expected
        .chunks_mut(columns as usize)
        .zip(left.chunks(inner as usize))
    {
        for (l, right) in left.iter().zip(right.chunks(columns as usize)) {
            for ((sum, magnitude), r) in row.iter_mut().zip(right) {
                let product = f64::from(*l) * f64::from(*r);
                *sum += product;
                *magnitude += product.abs();
            }
        }
    }
    let [left, right] = [&left, &right].map(|m| gpu.buffer(cast_slice(m), BufferUsages::STORAGE));
    let usage = BufferUsages::STORAGE | BufferUsages::COPY_DST;
    let result = gpu.buffer(&vec![0; expected.len() * 4], usage);
    let record = |kernels: &Variant, pass: &mut ComputePass<'_>| {
        let mut values = kernels[0].uniforms("Params")?;
        values.set("g_rows", &[rows])?;
        values.set("g_inner", &[inner])?;
        values.set("g_columns", &[columns])?;
        let values = gpu.buffer(&values.bytes, BufferUsages::UNIFORM);
        let resources = [
            ("Params", values.as_entire_binding()),
            ("g_left", left.as_entire_binding()),
            ("g_right", right.as_entire_binding()),
            ("g_result", result.as_entire_binding()),
        ];
        kernels[0].dispatch(gpu, pass, &resources, [columns, rows, 1])
    };
    // A product and up to `inner` sums, with a little for the terms of higher order.
    let factor = f64::from(inner + 1) * ROUNDING * 1.01;
    measure(gpu, variants, rounds, record, || {
        let found: Vec<f32> = pod_collect_to_vec(&gpu.read(&result)?);
        gpu.queue
            .write_buffer(&result, 0, &vec![0; found.len() * 4]);
        let expected = expected.iter();
        compare(
            &found,
            expected.map(|(sum, magnitude)| (*sum, magnitude * factor)),
        )
    })
}

fn histogram(gpu: &Gpu, variants: &[Variant], [size, ..]: [u32; 3], rounds: usize) -> Times {
    let words: Vec<u32> = random(size.div_ceil(4)).map(|x| x & (x >> 3)).collect();
    let mut expected = vec![0u32; 256];
    for byte in &cast_slice::<u32, u8>(&words)[..size as usize] {
        expected[usize::from(*byte)] += 1;
    }
    let bytes = gpu.buffer(cast_slice(&words), BufferUsages::STORAGE);
    let bins = gpu.buffer(&[0; 1024], BufferUsages::STORAGE | BufferUsages::COPY_DST);
    let record = |kernels: &Variant, pass: &mut ComputePass<'_>| {
        gpu.queue.write_buffer(&bins, 0, &[0; 1024]);
        let mut values = kernels[0].uniforms("Params")?;
        values.set("g_size", &[size])?;
        let values = gpu.buffer(&values.bytes, BufferUsages::UNIFORM);
        let resources = [
            ("Params", values.as_entire_binding()),
            ("g_bytes", bytes.as_entire_binding()),
            ("g_bins", bins.as_entire_binding()),
        ];
        kernels[0].dispatch(gpu, pass, &resources, [size.div_ceil(64), 1, 1])
    };
    measure(gpu, variants, rounds, record, || {
        let found: Vec<u32> = pod_collect_to_vec(&gpu.read(&bins)?);
        if found != expected {
            return Err(format!("the bins are {found:?}, not {expected:?}"));
        }
        Ok(())
    })
}

/// Runs every job at every size, and compares the variants at the largest one.
pub fn report(gpu: &Gpu, shaders: &Path, rounds: usize) -> Result<(), String> {
    let ms = |time: Duration| time.as_secs_f64() * 1e3;
    let info = gpu.adapter.get_info();
    println!("{} ({})", info.name, info.backend);
    for job in &JOBS {
        let variants = job.variants(gpu, shaders)?;
        let sum = |time: fn(&Kernel) -> Duration| ms(variants[0].iter().map(time).sum());
        let (translation, creation) = (sum(|k| k.translation), sum(|k| k.creation));
        println!(
            "{}: translation {translation:.2} ms, pipelines {creation:.1} ms",
            job.name
        );
        for &size in job.sizes {
            let times = (job.run)(gpu, &variants[..1], size, 1);
            let times = times.map_err(|e| format!("{} {size:?}: {e}", job.name))?;
            println!("  {size:?}: {:.3} ms, output correct", ms(times[0][1]));
        }
        let size = job.sizes[job.sizes.len() - 1];
        let times = (job.run)(gpu, &variants, size, rounds)?;
        println!("  median of {rounds} runs (5th to 95th percentile):");
        for (name, times) in VARIANTS.iter().zip(times) {
            let [low, median, high] = times.map(ms);
            println!("    {name}: {median:.3} ms ({low:.3} to {high:.3})");
        }
    }
    Ok(())
}
