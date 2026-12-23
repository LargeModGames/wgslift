//! Compares two outputs element by element.

use serde::{Deserialize, Serialize};

use crate::case::{Buffer, NanRule, Scalar, Texture, Tolerance};

/// One output of a run: a buffer or a render target.
#[derive(Debug, Clone, PartialEq)]
pub struct Tensor {
    pub name: String,
    /// The type of each word of one element.
    pub element: Vec<Scalar>,
    pub words: Vec<u32>,
    /// Width and height, for a render target.
    pub image: Option<(u32, u32)>,
    /// The components of an element that the shader writes, one bit each.
    pub mask: u32,
}

impl Tensor {
    /// The content of a case buffer after the run.
    pub fn buffer(data: &Buffer, words: Vec<u32>) -> Tensor {
        Tensor {
            name: data.name.clone(),
            element: data.element.clone(),
            words,
            image: None,
            mask: u32::MAX,
        }
    }

    /// The content of a case texture after the run, without padding between its rows.
    pub fn texture(data: &Texture, words: Vec<u32>) -> Tensor {
        Tensor {
            name: data.name.clone(),
            element: vec![data.format.scalar(); data.format.channels()],
            words: data.format.decode(words),
            image: None,
            mask: u32::MAX,
        }
    }

    /// Render target `index`, four words for each pixel.
    pub fn image(
        index: u32,
        width: u32,
        height: u32,
        scalar: Scalar,
        mask: u32,
        words: Vec<u32>,
    ) -> Tensor {
        Tensor {
            name: format!("target{index}"),
            element: vec![scalar; 4],
            words,
            image: Some((width, height)),
            mask,
        }
    }

    /// Where word `i` is, such as `out[3].1` or `target0(4, 7).x`.
    pub fn place(&self, i: usize) -> String {
        let (element, part) = (i / self.element.len(), i % self.element.len());
        match self.image {
            Some((width, _)) => {
                let (x, y) = (element as u32 % width, element as u32 / width);
                format!(
                    "{}({x}, {y}).{}",
                    self.name,
                    ["x", "y", "z", "w"][part.min(3)]
                )
            }
            None if self.element.len() == 1 => format!("{}[{element}]", self.name),
            None => format!("{}[{element}].{part}", self.name),
        }
    }
}

/// One word that is outside its tolerance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Difference {
    pub place: String,
    pub left: String,
    pub right: String,
    pub left_bits: u32,
    pub right_bits: u32,
    /// The distance of two floats in representable values.
    pub ulp: Option<u32>,
}

/// The comparison of every output of two runs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Comparison {
    /// The words that were compared.
    pub compared: usize,
    /// The words outside their tolerance.
    pub failed: usize,
    /// The words with different bits.
    pub different: usize,
    /// The largest finite distance of two floats.
    pub max_ulp: u32,
    pub max_abs: f64,
    pub mean_abs: f64,
    /// Words where only one side is NaN or infinite.
    pub non_finite: usize,
    /// The first words outside their tolerance.
    pub first: Vec<Difference>,
}

/// The number of representable floats between two floats. Both zeros and all
/// denormals count as one value. `None` when a side is NaN.
pub fn ulp_distance(a: f32, b: f32) -> Option<u32> {
    if a.is_nan() || b.is_nan() {
        return None;
    }
    let line = |v: f32| {
        let magnitude = i64::from(v.abs().to_bits());
        let magnitude = (magnitude - 0x007f_ffff).max(0);
        if v.is_sign_negative() {
            -magnitude
        } else {
            magnitude
        }
    };
    Some((line(a) - line(b)).unsigned_abs() as u32)
}

/// True when `right` is close enough to `left`; `None` when they are not compared.
fn accept(scalar: Scalar, left: u32, right: u32, tolerance: &Tolerance) -> Option<bool> {
    if left == right {
        return Some(true);
    }
    if scalar != Scalar::F32 {
        return Some(false);
    }
    let (a, b) = (f32::from_bits(left), f32::from_bits(right));
    if a.is_nan() || b.is_nan() {
        return match tolerance.nan {
            NanRule::Ignore => None,
            NanRule::Bits => Some(false),
            NanRule::Equal => Some(a.is_nan() && b.is_nan()),
        };
    }
    let distance = (f64::from(a) - f64::from(b)).abs();
    let largest = f64::from(a.abs().max(b.abs()));
    Some(
        tolerance
            .ulp
            .is_some_and(|n| ulp_distance(a, b).is_some_and(|d| d <= n))
            || tolerance.abs.is_some_and(|n| distance <= f64::from(n))
            || (largest.is_finite()
                && tolerance
                    .rel
                    .is_some_and(|n| distance <= f64::from(n) * largest)),
    )
}

/// True when word `i` of two outputs is outside the tolerance.
pub fn fails(left: &Tensor, right: &Tensor, i: usize, tolerance: &Tolerance) -> bool {
    let part = i % left.element.len();
    let (a, b) = (left.words[i], right.words[i]);
    left.mask & (1 << part.min(31)) != 0
        && accept(left.element[part], a, b, tolerance) == Some(false)
}

/// Compares the outputs of two runs. `keep` is the number of differences to list.
pub fn compare(
    left: &[Tensor],
    right: &[Tensor],
    tolerance_of: impl Fn(&str) -> Tolerance,
    keep: usize,
) -> Result<Comparison, String> {
    let mut result = Comparison::default();
    let mut sum = 0.0;
    if left.len() != right.len() {
        return Err(format!("{} outputs and {}", left.len(), right.len()));
    }
    for (l, r) in left.iter().zip(right) {
        if l.name != r.name || l.words.len() != r.words.len() || l.element.len() != r.element.len()
        {
            return Err(format!("the outputs `{}` have different sizes", l.name));
        }
        let tolerance = tolerance_of(&l.name);
        for (i, (&a, &b)) in l.words.iter().zip(&r.words).enumerate() {
            let part = i % l.element.len();
            if l.mask & (1 << part.min(31)) == 0 {
                continue;
            }
            let scalar = l.element[part];
            let Some(pass) = accept(scalar, a, b, &tolerance) else {
                continue;
            };
            result.compared += 1;
            if a == b {
                continue;
            }
            result.different += 1;
            let mut ulp = None;
            if scalar == Scalar::F32 {
                let (x, y) = (f32::from_bits(a), f32::from_bits(b));
                if x.is_finite() && y.is_finite() {
                    ulp = ulp_distance(x, y);
                    result.max_ulp = result.max_ulp.max(ulp.unwrap_or(0));
                    let distance = (f64::from(x) - f64::from(y)).abs();
                    result.max_abs = result.max_abs.max(distance);
                    sum += distance;
                } else if !(x.is_nan() && y.is_nan()) {
                    result.non_finite += 1;
                }
            }
            if !pass {
                result.failed += 1;
                if result.first.len() < keep {
                    result.first.push(Difference {
                        place: l.place(i),
                        left: scalar.show(a),
                        right: scalar.show(b),
                        left_bits: a,
                        right_bits: b,
                        ulp,
                    });
                }
            }
        }
    }
    result.mean_abs = sum / result.compared.max(1) as f64;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tensor(values: &[f32]) -> Tensor {
        Tensor {
            name: "o".to_string(),
            element: vec![Scalar::F32],
            words: values.iter().map(|v| v.to_bits()).collect(),
            image: None,
            mask: 1,
        }
    }

    fn check(a: &[f32], b: &[f32], tolerance: Tolerance) -> Comparison {
        compare(&[tensor(a)], &[tensor(b)], |_| tolerance, 8).expect("equal sizes")
    }

    #[test]
    fn ulp_distance_crosses_zero_and_ignores_denormals() {
        assert_eq!(ulp_distance(1.0, 1.0f32.next_up()), Some(1));
        assert_eq!(ulp_distance(2.0, 2.0f32.next_down()), Some(1));
        assert_eq!(ulp_distance(0.0, -0.0), Some(0));
        assert_eq!(ulp_distance(1e-40, 0.0), Some(0));
        let small = f32::MIN_POSITIVE;
        assert_eq!(ulp_distance(small, -small), Some(2));
        assert_eq!(ulp_distance(f32::MAX, f32::INFINITY), Some(1));
        assert_eq!(ulp_distance(f32::NAN, 1.0), None);
    }

    #[test]
    fn exact_sees_the_sign_of_zero_and_ulp_does_not() {
        assert_eq!(check(&[0.0], &[-0.0], Tolerance::EXACT).failed, 1);
        assert_eq!(check(&[0.0], &[-0.0], Tolerance::ulp(0)).failed, 0);
        assert_eq!(check(&[0.0], &[-0.0], Tolerance::ulp(0)).different, 1);
    }

    #[test]
    fn nan_rules() {
        let quiet = f32::NAN;
        let other = f32::from_bits(0x7fc0_0001);
        assert_eq!(check(&[quiet], &[other], Tolerance::EXACT).failed, 0);
        assert_eq!(check(&[quiet], &[1.0], Tolerance::EXACT).failed, 1);
        let bits = Tolerance {
            nan: NanRule::Bits,
            ..Tolerance::EXACT
        };
        assert_eq!(check(&[quiet], &[other], bits).failed, 1);
        let ignore = Tolerance {
            nan: NanRule::Ignore,
            ..Tolerance::EXACT
        };
        let result = check(&[quiet, 1.0], &[1.0, 1.0], ignore);
        assert_eq!((result.failed, result.compared), (0, 1));
    }

    #[test]
    fn any_limit_accepts() {
        let tolerance = Tolerance {
            abs: Some(0.01),
            rel: Some(0.001),
            ..Tolerance::EXACT
        };
        assert_eq!(check(&[0.0, 1000.0], &[0.005, 1000.9], tolerance).failed, 0);
        assert_eq!(check(&[1.0], &[1.02], tolerance).failed, 1);
        assert_eq!(check(&[f32::MAX], &[f32::INFINITY], tolerance).failed, 1);
    }

    #[test]
    fn integers_are_always_exact_and_places_are_readable() {
        let make = |word: u32| Tensor {
            name: "target0".to_string(),
            element: vec![Scalar::I32; 4],
            words: vec![0, 0, 0, 0, 0, word, 0, word],
            image: Some((1, 2)),
            mask: 0b0111,
        };
        let result = compare(&[make(1)], &[make(2)], |_| Tolerance::ulp(9), 8);
        let result = result.expect("equal sizes");
        assert_eq!((result.failed, result.compared), (1, 6));
        assert_eq!(result.first[0].place, "target0(0, 1).y");
        assert_eq!(result.first[0].left, "1");
    }
}
