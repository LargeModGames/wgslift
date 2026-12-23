//! Medians, percentiles and bootstrap intervals.

/// The seed of every random order and of every bootstrap.
pub const SEED: u64 = 20_261_222;
const RESAMPLES: usize = 2000;

/// SplitMix64.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i + 1));
        }
    }
}

/// The value below which the part `q` of the sorted values lies, with interpolation.
pub fn quantile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let at = q * (sorted.len() - 1) as f64;
    let (low, high) = (at.floor() as usize, at.ceil() as usize);
    sorted[low] + (sorted[high] - sorted[low]) * (at - low as f64)
}

pub fn sorted(mut values: Vec<f64>) -> Vec<f64> {
    values.sort_by(f64::total_cmp);
    values
}

pub fn median(values: Vec<f64>) -> f64 {
    quantile(&sorted(values), 0.5)
}

/// The 95 % interval of `statistic` when whole groups are drawn again with replacement.
pub fn interval<T>(groups: &[T], statistic: impl Fn(&[&T]) -> f64) -> (f64, f64) {
    if groups.is_empty() {
        return (f64::NAN, f64::NAN);
    }
    let mut random = Random(SEED);
    let values = (0..RESAMPLES).map(|_| {
        let drawn: Vec<&T> = groups
            .iter()
            .map(|_| &groups[random.below(groups.len())])
            .collect();
        statistic(&drawn)
    });
    let values = sorted(values.collect());
    (quantile(&values, 0.025), quantile(&values, 0.975))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantiles_interpolate() {
        let values = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(quantile(&values, 0.5), 2.5);
        assert_eq!(quantile(&values, 1.0), 4.0);
        assert_eq!(median(vec![3.0, 1.0, 2.0]), 2.0);
    }

    #[test]
    fn the_interval_of_equal_groups_is_a_point() {
        let mean = |g: &[&f64]| g.iter().copied().sum::<f64>() / g.len() as f64;
        assert_eq!(interval(&[2.0, 2.0, 2.0], mean), (2.0, 2.0));
        let (low, high) = interval(&[0.0, 1.0, 0.0, 1.0], mean);
        assert!(low < 0.5 && high > 0.5);
    }
}
