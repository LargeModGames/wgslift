//! PNG images of render targets and of the error between two of them.

use std::path::{Path, PathBuf};

use crate::case::{Scalar, Tolerance};
use crate::compare::{Tensor, fails};

/// The file for one image of a case.
pub fn file(folder: &Path, case: &str, part: &str) -> PathBuf {
    let name: String = case
        .trim_end_matches(".hlsl")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    folder.join(format!("{name}.{part}.png"))
}

/// The value of a word as a float.
fn value(scalar: Scalar, bits: u32) -> f32 {
    f32::from_bits(scalar.convert(bits, Scalar::F32))
}

/// The color of a pixel, with NaN in magenta. Alpha is not shown.
pub fn color(tensor: &Tensor, first: usize) -> [u8; 3] {
    let rgb = [0, 1, 2].map(|i| value(tensor.element[i], tensor.words[first + i]));
    if rgb.iter().any(|v| v.is_nan()) {
        return [255, 0, 255];
    }
    rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}

/// Writes one color for each pixel. A buffer output has no image.
pub fn write(
    file: &Path,
    tensor: &Tensor,
    color: impl Fn(&Tensor, usize) -> [u8; 3],
) -> Result<(), String> {
    let Some((width, height)) = tensor.image else {
        return Ok(());
    };
    let pixels: Vec<u8> = (0..tensor.words.len())
        .step_by(4)
        .flat_map(|first| color(tensor, first))
        .collect();
    let error = |e: &dyn std::fmt::Display| format!("cannot write {}: {e}", file.display());
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(|e| error(&e))?;
    }
    let out = std::fs::File::create(file).map_err(|e| error(&e))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(out), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| error(&e))?;
    writer.write_image_data(&pixels).map_err(|e| error(&e))
}

/// Writes the error between two targets: black for equal bits, blue for an error
/// inside the tolerance, and red to yellow for an error outside, by its size.
pub fn write_heatmap(
    file: &Path,
    left: &Tensor,
    right: &Tensor,
    tolerance: &Tolerance,
) -> Result<(), String> {
    if left.words.len() != right.words.len() {
        return Err("the images have different sizes".to_string());
    }
    write(file, left, |left, first| {
        let mut largest = 0f32;
        let mut outside = false;
        let mut equal = true;
        for i in first..first + 4 {
            let scalar = left.element[i % 4];
            equal &= left.words[i] == right.words[i];
            if fails(left, right, i, tolerance) {
                outside = true;
                let error = value(scalar, left.words[i]) - value(scalar, right.words[i]);
                // A NaN or an infinity on one side is the largest error.
                largest = largest.max(if error.is_nan() { 1.0 } else { error.abs() });
            }
        }
        if outside {
            // From 1e-7 to 1.
            let heat = (largest.log10() + 7.0) / 7.0;
            [255, (heat.clamp(0.0, 1.0) * 255.0) as u8, 0]
        } else if equal {
            [0, 0, 0]
        } else {
            [0, 0, 160]
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_heatmap_shows_the_size_of_the_error() {
        let make = |x: f32, y: f32| {
            let words = [x, 0.0, 0.0, 1.0, y, 0.0, 0.0, 1.0].map(f32::to_bits);
            Tensor::image(0, 2, 1, Scalar::F32, 0b1111, words.to_vec())
        };
        let folder = std::env::temp_dir().join("wgslift-conformance-test");
        let path = file(&folder, "a/b.hlsl", "heat");
        assert!(path.ends_with("a_b.heat.png"));
        let tolerance = Tolerance::ulp(4);
        write_heatmap(&path, &make(1.0, 0.5), &make(0.0, 0.500_000_06), &tolerance)
            .expect("the folder is writable");
        let decoder = png::Decoder::new(std::io::BufReader::new(
            std::fs::File::open(&path).expect("the file exists"),
        ));
        let mut reader = decoder.read_info().expect("a PNG file");
        let mut pixels = vec![0; 6];
        reader.next_frame(&mut pixels).expect("one frame");
        assert_eq!(pixels, [255, 255, 0, 0, 0, 160]);
        std::fs::remove_dir_all(folder).expect("the folder exists");
    }
}
