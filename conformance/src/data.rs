//! Deterministic data: random numbers, special floats and texels.

use crate::case::{Content, Dim, Format, Scalar, Texture};

/// Floats at the edges of the format, and values that rounding treats specially.
pub const SPECIAL_F32: [f32; 24] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    0.5,
    -0.5,
    1.5,
    2.5,
    -2.5,
    0.499_999_97,
    1.000_000_1,
    3.0,
    1e-3,
    -7.25,
    16_777_216.0,
    -16_777_218.0,
    2_147_483_648.0,
    -2_147_483_648.0,
    4_294_967_296.0,
    f32::MAX,
    f32::MIN_POSITIVE,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::NAN,
];

/// Integers at the edges of the signed and unsigned ranges.
pub const SPECIAL_INT: [u32; 16] = [
    0,
    1,
    2,
    3,
    7,
    31,
    32,
    33,
    255,
    0x7fff,
    0x8000,
    0xffff,
    0x7fff_ffff,
    0x8000_0000,
    0x8000_0001,
    0xffff_ffff,
];

/// The number of special values of a type.
pub fn special_count(scalar: Scalar) -> usize {
    match scalar {
        Scalar::F32 => SPECIAL_F32.len(),
        Scalar::I32 | Scalar::U32 => SPECIAL_INT.len(),
        Scalar::Bool => 2,
    }
}

/// The special value `i` of a type, from the start again after the last.
pub fn special(scalar: Scalar, i: usize) -> u32 {
    let i = i % special_count(scalar);
    match scalar {
        Scalar::F32 => SPECIAL_F32[i].to_bits(),
        Scalar::I32 | Scalar::U32 => SPECIAL_INT[i],
        Scalar::Bool => i as u32,
    }
}

/// The splitmix64 generator.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5851_f42d_4c95_7f2d)
    }

    pub fn word(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 32) as u32
    }

    /// A float from 0 to 1, without 1.
    pub fn unit(&mut self) -> f32 {
        (self.word() >> 8) as f32 / 16_777_216.0
    }

    pub fn range(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }

    /// A random word of a type between two bounds.
    pub fn scalar(&mut self, scalar: Scalar, low: f64, high: f64) -> u32 {
        let t = f64::from(self.word()) / 4_294_967_296.0;
        match scalar {
            Scalar::F32 => ((low + (high - low) * t) as f32).to_bits(),
            Scalar::Bool => self.word() & 1,
            // Both bounds can occur.
            Scalar::I32 | Scalar::U32 => {
                ((low + ((high - low + 1.0) * t).floor()) as i64 & 0xffff_ffff) as u32
            }
        }
    }
}

/// One mip level of one layer, encoded for the GPU.
#[derive(Debug, Clone)]
pub struct Level {
    pub mip: u32,
    /// The array layer or cube face.
    pub layer: u32,
    pub size: [u32; 3],
    pub bytes: Vec<u8>,
}

impl Texture {
    /// The array layers, or the six faces of a cube.
    pub fn layers(&self) -> u32 {
        match self.dim {
            Dim::Cube => 6,
            Dim::D2Array => self.size[2],
            Dim::D1 | Dim::D2 | Dim::D3 => 1,
        }
    }

    /// The size of a mip level of one layer.
    pub fn level_size(&self, mip: u32) -> [u32; 3] {
        let depth = if self.dim == Dim::D3 { self.size[2] } else { 1 };
        [self.size[0], self.size[1], depth].map(|s| (s >> mip).max(1))
    }

    /// The content of all levels in words.
    pub fn words(&self) -> Vec<u32> {
        let levels = self.levels();
        let texels = levels.iter().flat_map(|l| l.bytes.as_chunks::<4>().0);
        texels.map(|b| u32::from_le_bytes(*b)).collect()
    }

    /// Every level, layer by layer, each from the largest mip to the smallest.
    pub fn levels(&self) -> Vec<Level> {
        let mut levels = Vec::new();
        for layer in 0..self.layers() {
            for mip in 0..self.mips {
                let size = self.level_size(mip);
                let mut rng = Rng::new(self.seed() ^ u64::from(layer * 64 + mip) << 32);
                let mut bytes = Vec::new();
                for z in 0..size[2] {
                    for y in 0..size[1] {
                        for x in 0..size[0] {
                            let at = [x, y, z.max(layer)];
                            let texel = self.content.texel(&mut rng, at, self.size, mip);
                            self.format.encode(texel, &mut bytes);
                        }
                    }
                }
                levels.push(Level {
                    mip,
                    layer,
                    size,
                    bytes,
                });
            }
        }
        levels
    }

    fn seed(&self) -> u64 {
        match self.content {
            Content::Noise(seed) | Content::Range(seed, ..) => seed,
            _ => 0,
        }
    }
}

impl Content {
    fn texel(self, rng: &mut Rng, at: [u32; 3], size: [u32; 3], mip: u32) -> [f32; 4] {
        match self {
            Content::Noise(_) => [0; 4].map(|_| rng.unit()),
            Content::Range(_, low, high) => [0; 4].map(|_| rng.range(low, high)),
            Content::Gradient => {
                let part = |i: usize| {
                    let side = (size[i] >> mip).max(1);
                    (at[i] as f32 + 0.5) / side as f32
                };
                [part(0), part(1), part(2), mip as f32 / 8.0]
            }
            Content::Checker => {
                let odd = (at[0] + at[1] + at[2] + mip) % 2 == 1;
                let value = if odd { 0.75 } else { 0.25 };
                [value, 1.0 - value, mip as f32 / 8.0, 1.0]
            }
            Content::Special => {
                let first = (at[0] + at[1] * size[0]) as usize * 4;
                [0, 1, 2, 3].map(|c| SPECIAL_F32[(first + c) % SPECIAL_F32.len()])
            }
            Content::Solid(value) => value,
        }
    }
}

impl Format {
    pub fn channels(self) -> usize {
        match self {
            Format::Rgba8 | Format::Rgba16f => 4,
            Format::Rgba32f | Format::Rgba32u | Format::Rgba32i => 4,
            Format::Rg32f => 2,
            Format::R32f | Format::R32u | Format::R32i | Format::Depth32f => 1,
        }
    }

    pub fn scalar(self) -> Scalar {
        match self {
            Format::Rgba32u | Format::R32u => Scalar::U32,
            Format::Rgba32i | Format::R32i => Scalar::I32,
            _ => Scalar::F32,
        }
    }

    /// Texels with one word for each component.
    pub fn decode(self, words: Vec<u32>) -> Vec<u32> {
        match self {
            Format::Rgba8 => {
                let bytes = words.iter().flat_map(|w| w.to_le_bytes());
                bytes.map(|b| (f32::from(b) / 255.0).to_bits()).collect()
            }
            Format::Rgba16f => {
                let halves = words.iter().flat_map(|w| [*w as u16, (*w >> 16) as u16]);
                halves.map(|h| f16_value(h).to_bits()).collect()
            }
            _ => words,
        }
    }

    pub fn texel_bytes(self) -> u32 {
        match self {
            Format::Rgba8 => 4,
            Format::Rgba16f => 8,
            _ => self.channels() as u32 * 4,
        }
    }

    fn encode(self, texel: [f32; 4], out: &mut Vec<u8>) {
        for value in &texel[..self.channels()] {
            match self {
                Format::Rgba8 => out.push((value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8),
                Format::Rgba16f => out.extend(f16_bits(*value).to_le_bytes()),
                Format::Rgba32f | Format::Rg32f | Format::R32f => out.extend(value.to_le_bytes()),
                Format::Depth32f => out.extend(value.clamp(0.0, 1.0).to_le_bytes()),
                // An integer texture gets 8 bits of the content.
                Format::Rgba32u | Format::R32u => {
                    out.extend(((value * 255.0) as u32).to_le_bytes());
                }
                Format::Rgba32i | Format::R32i => {
                    out.extend(((value * 255.0) as i32).to_le_bytes());
                }
            }
        }
    }
}

fn f16_value(bits: u16) -> f32 {
    let sign = if bits >> 15 == 1 { -1.0 } else { 1.0 };
    let fraction = f32::from(bits & 0x3ff);
    sign * match i32::from(bits >> 10 & 31) {
        0 => fraction * 2f32.powi(-24),
        31 if fraction == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        exponent => (1024.0 + fraction) * 2f32.powi(exponent - 25),
    }
}

/// The nearest half float, with a denormal flushed to zero.
fn f16_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = (bits >> 16) as u16 & 0x8000;
    if value.is_nan() {
        return sign | 0x7e00;
    }
    let magnitude = bits & 0x7fff_ffff;
    if magnitude < 0x3880_0000 {
        return sign;
    }
    // Round to 10 bits of mantissa, ties to even.
    let half = (magnitude - 0x3800_0000) >> 13;
    let rest = magnitude & 0x1fff;
    let up = rest > 0x1000 || (rest == 0x1000 && half & 1 == 1);
    sign | (half + u32::from(up)).min(0x7c00) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats_round_to_even_and_saturate() {
        assert_eq!(f16_bits(1.0), 0x3c00);
        assert_eq!(f16_bits(-2.0), 0xc000);
        assert_eq!(f16_bits(65504.0), 0x7bff);
        for bits in [0, 0x8000, 0x3c00, 0xc001, 0x0400, 0x7bff, 0x7c00, 0xfc00] {
            assert_eq!(f16_bits(f16_value(bits)), bits);
        }
        assert_eq!(f16_value(1), 2f32.powi(-24));
        assert_eq!(f16_bits(1e9), 0x7c00);
        assert_eq!(f16_bits(f32::INFINITY), 0x7c00);
        assert_eq!(f16_bits(1.0 + 1.0 / 2048.0), 0x3c00);
        assert_eq!(f16_bits(1.0 + 3.0 / 2048.0), 0x3c02);
        assert_eq!(f16_bits(1e-8), 0);
    }

    #[test]
    fn random_integers_reach_both_bounds() {
        let mut rng = Rng::new(3);
        let values: Vec<i32> = (0..200)
            .map(|_| rng.scalar(Scalar::I32, -2.0, 2.0).cast_signed())
            .collect();
        assert_eq!(values.iter().min(), Some(&-2));
        assert_eq!(values.iter().max(), Some(&2));
    }

    #[test]
    fn a_cube_has_six_faces_and_every_mip() {
        let texture = Texture {
            name: "t".to_string(),
            dim: Dim::Cube,
            size: [8, 8, 1],
            mips: 4,
            format: Format::Rgba8,
            content: Content::Noise(1),
            output: false,
        };
        let levels = texture.levels();
        assert_eq!(levels.len(), 24);
        assert_eq!(levels[3].size, [1, 1, 1]);
        assert_eq!(levels[0].bytes.len(), 8 * 8 * 4);
        assert_ne!(levels[0].bytes, levels[4].bytes);
    }
}
