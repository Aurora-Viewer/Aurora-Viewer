//! The passes that skip the arithmetic coder (D.6): the decisions are the bits of the segment, as they are.
//!
//! Everything is known in advance, then: how many of the samples of a tile stay as they are is how many zeros there are in front, and a
//! whole tile is refined at once.

use super::level::Level;
use super::samples::Samples;
use super::tile::{LAST_COLUMN, around};
use crate::general::memory;

/// Bytes behind the last bit: a window of 8 is read from anywhere up to it.
const TAIL: usize = 8;

/// A raw segment as one plain binary number, the first bit lowest.
#[derive(Default)]
pub struct Raw {
    /// Its bits, then ones, as past the end of any segment.
    bits: Vec<u8>,
    /// How many of them there are, and how many are used, which may be more.
    count: u64,
    used: u64,
}

impl Raw {
    /// Before the first pass of a segment. The bit after eight ones in a byte is left out: the encoder puts a zero there.
    pub fn open(&mut self, segment: &[u8]) {
        memory::empty(&mut self.bits, segment.len() + 8 + TAIL);
        // fewer than 8 bits between two bytes
        let (mut pending, mut count) = (0u64, 0u32);
        let (mut last, mut left) = (0u8, segment);
        while let Some((&byte, rest)) = left.split_first() {
            // 8 bytes at a time while none of them, nor the one before, is an FF: most of a segment
            if last != 0xFF
                && let Some((eight, rest)) = left.split_first_chunk::<8>()
            {
                let word = u64::from_le_bytes(*eight);
                // (the top bit of a byte that is FF, and maybe of others behind it: enough to know that there is none)
                let any = word & (word & 0x7F7F_7F7F_7F7F_7F7F).wrapping_add(0x0101_0101_0101_0101) & 0x8080_8080_8080_8080;
                if any == 0 {
                    let word = word.swap_bytes().reverse_bits();
                    self.bits.extend_from_slice(&(word << count | pending).to_le_bytes());
                    pending = if count == 0 { 0 } else { word >> (64 - count) };
                    (last, left) = (eight[7], rest);
                    continue;
                }
            }
            left = rest;
            pending |= u64::from(byte.reverse_bits() >> u32::from(last == 0xFF)) << count;
            count += 8 - u32::from(last == 0xFF);
            if count >= 8 {
                self.bits.push(pending as u8);
                pending >>= 8;
                count -= 8;
            }
            last = byte;
        }
        self.count = self.bits.len() as u64 * 8 + u64::from(count);
        self.used = 0;
        if count > 0 {
            self.bits.push((pending | !0 << count) as u8);
        }
        self.bits.extend_from_slice(&[0xFF; TAIL]);
    }

    /// Bits that the passes have used so far, those past the end included.
    pub fn used(&self) -> u64 {
        self.used
    }

    /// The next 57 bits, or a few more, which count as `count` used.
    #[inline(always)]
    fn next(&self) -> u64 {
        let at = self.used.min(self.count);
        let window = self.bits[(at / 8) as usize..].first_chunk().expect("the ones behind a segment");
        u64::from_le_bytes(*window) >> (at % 8) | !(!0 >> (at % 8))
    }
}

/// Significance propagation.
#[inline(always)]
pub fn significance<L: Level>(raw: &mut Raw, samples: &mut Samples) {
    let groups = samples.groups();
    let mut words = samples.words();
    for group in groups {
        let mut tiles = words.near(group);
        while tiles != 0 {
            let tile = tiles.trailing_zeros() as usize;
            tiles &= tiles - 1;
            let i = group.first + tile;
            let before = words.significant[i];
            let free = words.valid[i] & !before;
            let near = around(before) & free;
            let (mut left, mut new, mut below_zero) = (near, 0, 0);
            while left != 0 {
                let bits = raw.next();
                let zeros = bits.trailing_zeros();
                let count = left.count_ones();
                if zeros >= count {
                    raw.used += u64::from(count);
                    break;
                }
                // after so many that do not, one becomes significant, and its sign comes next (that is 33 bits at most)
                raw.used += u64::from(zeros) + 2;
                // SAFETY: asked of the caller, see `Level`.
                let sample = unsafe { L::nth(left, zeros) };
                new |= sample;
                below_zero |= if bits >> (zeros + 1) & 1 != 0 { sample } else { 0 };
                let ahead = sample << 1 | sample << 5 | sample << 6 | sample << 7;
                left = left & !(sample | (sample - 1)) | ahead & free;
            }
            words.visited[i] = near | (new << 1 | new << 5 | new << 6 | new << 7) & free;
            if new != 0 {
                words.plane[i] = new;
                let negative = words.negative[i] | below_zero;
                words.put_back(i, before | new, negative);
                tiles |= u32::from(new & LAST_COLUMN != 0) << (tile + 1) & ((1 << group.tiles) - 1);
            }
        }
    }
}

/// Magnitude refinement.
#[inline(always)]
pub fn refinement<L: Level>(raw: &mut Raw, samples: &mut Samples) {
    let groups = samples.groups();
    let words = samples.words();
    for i in groups.flat_map(|group| group.first..group.first + group.tiles) {
        // (which of them were refined before matters to nobody any more: no pass after this one is arithmetic-coded that would ask)
        let set = words.significant[i] & words.valid[i] & !words.visited[i];
        if set != 0 {
            // SAFETY: asked of the caller, see `Level`.
            words.plane[i] |= unsafe { L::deposit(raw.next(), set) };
            raw.used += u64::from(set.count_ones());
        }
    }
}
