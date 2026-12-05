//! Seeded randomness, percentiles and the details file.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Duration;

/// splitmix64: enough for sampling, no dependency.
pub struct SeededRandom(u64);

impl SeededRandom {
    pub fn new(seed: u64) -> SeededRandom {
        SeededRandom(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// In `0..bound`; `bound` must not be 0.
    pub fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for last in (1..items.len()).rev() {
            let other = self.below(last + 1);
            items.swap(last, other);
        }
    }
}

/// Nearest rank; 0 for no values.
pub fn find_percentile<T: Copy + Ord + Default>(values: &[T], percent: usize) -> T {
    if values.is_empty() {
        return T::default();
    }
    let mut sorted = values.to_vec();
    sorted.sort();
    let rank = (percent * sorted.len()).div_ceil(100).max(1);
    sorted[rank - 1]
}

pub fn describe_times(times: &[Duration]) -> String {
    let ms = |duration: Duration| duration.as_secs_f64() * 1000.0;
    format!(
        "p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms",
        ms(find_percentile(times, 50)),
        ms(find_percentile(times, 95)),
        ms(times.iter().copied().max().unwrap_or_default()),
    )
}

/// Split counts per slot: how many of `total` go to each, none above its `available`.
pub fn split_fair_shares(available: &[usize], total: usize) -> Vec<usize> {
    let mut shares = vec![0; available.len()];
    let mut left = total;
    loop {
        let open: Vec<usize> = (0..available.len())
            .filter(|&slot| shares[slot] < available[slot])
            .collect();
        if left == 0 || open.is_empty() {
            return shares;
        }
        let each = (left / open.len()).max(1);
        for slot in open {
            let take = each.min(available[slot] - shares[slot]).min(left);
            shares[slot] += take;
            left -= take;
        }
    }
}

/// Named details for the human only; never on stdout.
pub struct DetailsFile(Option<BufWriter<File>>);

impl DetailsFile {
    pub fn open(path: Option<&Path>) -> std::io::Result<DetailsFile> {
        let writer = match path {
            Some(path) => Some(BufWriter::new(File::create(path)?)),
            None => None,
        };
        Ok(DetailsFile(writer))
    }

    pub fn is_open(&self) -> bool {
        self.0.is_some()
    }

    pub fn write_line(&mut self, line: &str) {
        if let Some(writer) = &mut self.0 {
            let _ = writeln!(writer, "{line}");
        }
    }
}

/// `width` bytes either side of `span`, on one line, the span in `[[ ]]`.
pub fn prepare_context(text: &str, start: usize, end: usize, width: usize) -> String {
    let floor = |mut at: usize| {
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        at
    };
    let from = floor(start.saturating_sub(width));
    let to = floor((end + width).min(text.len()));
    let one_line = |part: &str| part.replace(['\n', '\r', '\t'], " ");
    format!(
        "{}[[{}]]{}",
        one_line(&text[from..start]),
        one_line(&text[start..end]),
        one_line(&text[end..to])
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fair_shares_give_the_rest_to_larger_slots() {
        assert_eq!(split_fair_shares(&[1, 10, 10], 9), vec![1, 4, 4]);
        assert_eq!(split_fair_shares(&[2, 2], 10), vec![2, 2]);
    }

    #[test]
    fn percentile_is_the_nearest_rank() {
        assert_eq!(find_percentile(&[5, 1, 3, 2, 4], 50), 3);
        assert_eq!(find_percentile(&[5, 1, 3, 2, 4], 95), 5);
        assert_eq!(find_percentile::<u32>(&[], 50), 0);
    }

    #[test]
    fn the_same_seed_gives_the_same_shuffle() {
        let mut first: Vec<u32> = (0..20).collect();
        let mut second = first.clone();
        SeededRandom::new(7).shuffle(&mut first);
        SeededRandom::new(7).shuffle(&mut second);
        assert_eq!(first, second);
        assert_ne!(first, (0..20).collect::<Vec<u32>>());
    }
}
