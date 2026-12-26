//! From the samples of a component to bytes.

use super::sample::{Depth, Sample};
use super::wide::wide;

/// How a sample of a component becomes a byte: its eight highest bits, or `value * 255 / (2^bits - 1)`, rounded, when it has fewer.
pub struct ToBytes {
    depth: Depth,
    /// The byte of each value, below 8 bits.
    table: Option<Vec<u8>>,
}

impl ToBytes {
    /// For samples of `bits` bits, 1 to 38.
    pub fn new(bits: u32) -> ToBytes {
        let table = (bits < 8).then(|| {
            let most = (1u32 << bits) - 1;
            (0..=most).map(|value| ((2 * 255 * value + most) / (2 * most)) as u8).collect()
        });
        ToBytes {
            depth: Depth::new(bits),
            table,
        }
    }

    /// The byte of a sample that is missing.
    pub fn grey(&self) -> u8 {
        self.byte(0i64)
    }

    fn byte<T: Sample>(&self, sample: T) -> u8 {
        let byte = sample.to_byte(self.depth);
        // below 8 bits, that is the value itself
        self.table.as_ref().map_or(byte, |table| table[usize::from(byte)])
    }

    pub fn row<T: Sample>(&self, samples: &[T], out: &mut [u8]) {
        if self.table.is_none() {
            return high_bits(samples, self.depth, out);
        }
        for (out, &sample) in out.iter_mut().zip(samples) {
            *out = self.byte(sample);
        }
    }
}

wide! {
    fn high_bits<T: Sample>(samples: &[T], depth: Depth, out: &mut [u8]) {
        for (out, sample) in out.iter_mut().zip(samples) {
            *out = sample.to_byte(depth);
        }
    }
}
