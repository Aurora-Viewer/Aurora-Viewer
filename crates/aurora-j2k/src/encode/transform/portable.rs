//! Plain loops, for any processor.

use super::super::bit_planes::EightRows;
use super::super::instructions::{Instructions, Portable};
use super::rows::{Ring, Row};
use super::{Low, Machine, Sample, Steps};

impl Machine for Portable {
    #[inline(always)]
    fn instructions(self) -> Instructions {
        Instructions::Portable
    }

    #[inline(always)]
    fn deal(self, pixels: &[u8], half: usize, to: &mut [Vec<u8>]) {
        let size = to.len();
        for (component, bytes) in to.iter_mut().enumerate() {
            let (even, odd) = bytes.split_at_mut(half);
            for (two, (even, odd)) in pixels.chunks(2 * size).zip(even.iter_mut().zip(odd)) {
                *even = two[component];
                *odd = two.get(size + component).copied().unwrap_or(0);
            }
        }
    }

    #[inline(always)]
    fn lift_down<T: Sample>(self, ring: &mut Ring<T>, pair: usize, height: usize) {
        ring.lift(pair, height);
    }

    #[inline(always)]
    fn lift_along<T: Sample>(self, mut row: Row<T>, low: Low<T>, high: Steps) {
        row.lift();
        let halves = row.halves();
        match low {
            Low::Further(mut next) => next.deal(halves[0]),
            Low::Steps(low) => low.fill(halves[0]),
        }
        high.fill(halves[1]);
    }

    #[inline(always)]
    fn cut<const WIDTH: usize>(self, rows: [&[i16; WIDTH]; 8], to: &mut Vec<EightRows>) {
        let bits = rows.into_iter().flatten().fold(0, |bits, sample| bits | sample.unsigned_abs());
        let planes = (u16::BITS - bits.leading_zeros()) as usize;
        if planes == 0 {
            return;
        }
        let first = to.len();
        to.resize(first + 1 + planes, [0; 8]);
        let (negative, magnitudes) = to[first..].split_first_mut().expect("one set and more");
        for (y, row) in rows.into_iter().enumerate() {
            for (group, eight) in row.as_chunks::<8>().0.iter().enumerate() {
                let signs = eight.iter().rev().fold(0, |signs, &sample| signs << 1 | u64::from(sample < 0));
                negative[y] |= signs << (8 * group);
                for (half, planes) in magnitudes.chunks_mut(8).enumerate() {
                    let bytes = eight.map(|sample| (sample.unsigned_abs() >> (8 * half)) as u8);
                    let by_plane = turned(u64::from_le_bytes(bytes)).to_le_bytes();
                    for (plane, bits) in planes.iter_mut().zip(by_plane) {
                        plane[y] |= u64::from(bits) << (8 * group);
                    }
                }
            }
        }
    }
}

/// Eight bytes as a square of bits, whose rows become its columns.
#[inline(always)]
fn turned(mut square: u64) -> u64 {
    // squares of 2 x 2, then of 4 x 4, then the whole exchange two of their corners
    for (apart, corners) in [(7, 0x00AA_00AA_00AA_00AA), (14, 0x0000_CCCC_0000_CCCC), (28, 0x0000_0000_F0F0_F0F0)] {
        let differ = (square ^ square >> apart) & corners;
        square ^= differ ^ differ << apart;
    }
    square
}
