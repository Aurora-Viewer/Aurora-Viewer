//! The bits of eight blocks, or eight lines, at a time.

use std::mem::MaybeUninit;

use crate::{
    texels::{EachTexel, LANES},
    wide::{INTERLEAVE16, Wide},
};

/// The four words of eight blocks, a register for each word, to where the blocks go.
///
/// # Safety
///
/// The instructions of `W`; room for 16 bytes at each of `out`.
#[inline(always)]
pub(crate) unsafe fn store<W: Wide>(words: [W; 4], out: &[*mut u8; LANES]) {
    // SAFETY: by contract.
    unsafe {
        let (a, b) = (words[0].zip_low32(words[1]), words[0].zip_high32(words[1]));
        let (c, d) = (words[2].zip_low32(words[3]), words[2].zip_high32(words[3]));
        a.zip_low64(c).store_halves(out[0], out[4]);
        a.zip_high64(c).store_halves(out[1], out[5]);
        b.zip_low64(d).store_halves(out[2], out[6]);
        b.zip_high64(d).store_halves(out[3], out[7]);
    }
}

/// The same for blocks that go side by side at `out`: of the lanes, 0 has the first one, 4 the second, 1 the third, 5 the fourth...
///
/// # Safety
///
/// The instructions of `W`; room for 128 bytes at `out`.
#[inline(always)]
pub(crate) unsafe fn store_in_a_row<W: Wide>(words: [W; 4], out: *mut u8) {
    // SAFETY: by contract.
    unsafe {
        let (a, b) = (words[0].zip_low32(words[1]), words[0].zip_high32(words[1]));
        let (c, d) = (words[2].zip_low32(words[3]), words[2].zip_high32(words[3]));
        a.zip_low64(c).store(out);
        a.zip_high64(c).store(out.add(32));
        b.zip_low64(d).store(out.add(64));
        b.zip_high64(d).store(out.add(96));
    }
}

/// Eight blocks of mode 6 whose two endpoints have the same low bit. Of each channel, the seven bits stored of both endpoints in each i32;
/// the indices as `side_by_side` gives them. The four words of each block.
///
/// # Safety
///
/// The instructions of `W`.
#[inline(always)]
pub(crate) unsafe fn line_of_one_low_bit<W: Wide>(endpoints: [W; 4], low_bit: W, [low_half, high_half]: [W; 2]) -> [W; 4] {
    // SAFETY: by contract.
    unsafe {
        // the top bit of the first index is not stored: the endpoints change places when it is set
        let swap = low_half.shl32::<28>().shr32_signed::<31>();
        let (low_half, high_half) = (low_half.xor(swap), high_half.xor(swap));
        let by_place = W::pairs16(1, 128).xor(swap.and(W::pairs16(1 ^ 128, 128 ^ 1)));
        let [red, green, blue, alpha] = [
            endpoints[0].dot16(by_place),
            endpoints[1].dot16(by_place),
            endpoints[2].dot16(by_place),
            endpoints[3].dot16(by_place),
        ];
        let after_blue = alpha.shl32::<17>().or(low_bit.shl32::<31>());
        [
            red.shl32::<7>().or(green.shl32::<21>()).or(W::all32(64)),
            green.shr32::<11>().or(blue.shl32::<3>()).or(after_blue),
            // 63 bits of indices after the low bit of the last endpoint: all but the first index one place higher
            low_half.add32(low_half.and(W::all32(15))).add32(low_bit),
            high_half,
        ]
    }
}

/// The indices of eight lanes, four bits for each texel: rows 0 and 1, rows 2 and 3.
///
/// # Safety
///
/// The instructions of `W`.
#[inline(always)]
unsafe fn side_by_side<W: Wide>(indices: &EachTexel<W>) -> [W; 2] {
    // SAFETY: by contract.
    unsafe {
        let interleave = W::in_both_halves(&INTERLEAVE16);
        macro_rules! two_rows {
            ($i:expr) => {
                indices[$i]
                    .pack_u8(indices[$i + 2])
                    .or(indices[$i + 1].pack_u8(indices[$i + 3]).shl16::<4>())
                    .pick(interleave)
            };
        }
        [two_rows!(0), two_rows!(4)]
    }
}

/// Eight blocks of mode 6. Of each channel, both endpoints in each i32, eight bits with their low bit.
///
/// # Safety
///
/// The instructions of `W`; room for 16 bytes at each of `out`.
#[inline(always)]
pub(crate) unsafe fn mode_6<W: Wide>(endpoints: &[W; 4], indices: &EachTexel<W>, out: &[*mut u8; LANES]) {
    // SAFETY: by contract.
    unsafe {
        let [low_half, high_half] = side_by_side(indices);
        // the top bit of the first index is not stored: the endpoints change places when it is set
        let swap = low_half.shl32::<28>().shr32_signed::<31>();
        let (low_half, high_half) = (low_half.xor(swap), high_half.xor(swap));
        macro_rules! by_place {
            ($first:expr, $last:expr) => {
                W::pairs16($first, $last).xor(swap.and(W::pairs16($first ^ $last, $first ^ $last)))
            };
        }
        let seven_bits = by_place!(1, 128);
        let [red, green, blue, alpha] = [
            endpoints[0].shr16::<1>().dot16(seven_bits),
            endpoints[1].shr16::<1>().dot16(seven_bits),
            endpoints[2].shr16::<1>().dot16(seven_bits),
            endpoints[3].shr16::<1>().dot16(seven_bits),
        ];
        let low_bits = endpoints[0].and(W::all16(1)).dot16(by_place!(1, 2));
        let words = [
            W::all32(64).or(red.shl32::<7>()).or(green.shl32::<21>()),
            green
                .shr32::<11>()
                .or(blue.shl32::<3>())
                .or(alpha.shl32::<17>())
                .or(low_bits.shl32::<31>()),
            // all but the first index one place higher
            low_bits.shr32::<1>().or(low_half.add32(low_half.and(W::all32(15)))),
            high_half,
        ];
        store(words, out);
    }
}

/// Lines as `bits` takes them, a word for each: their endpoints, a byte a channel; their indices, four bits a texel, eight
/// texels in each word; their squared error, with the top bit set when the line leaves something off.
pub(crate) struct Stored<const N: usize> {
    endpoints: [[MaybeUninit<u32>; N]; 2],
    indices: [[MaybeUninit<u32>; N]; 2],
    /// 0 where no line was put.
    loss: [u32; N],
}

impl<const N: usize> Stored<N> {
    #[inline(always)]
    pub(crate) fn new() -> Self {
        Stored {
            endpoints: [[MaybeUninit::uninit(); N]; 2],
            indices: [[MaybeUninit::uninit(); N]; 2],
            loss: [0; N],
        }
    }

    /// Lines `at` to `at + 7`, of `CHANNELS` channels, 1, 3 or 4: both endpoints of each in each i32; `off`: a mask.
    ///
    /// # Safety
    ///
    /// The instructions of `W`.
    #[inline(always)]
    pub(crate) unsafe fn put<W: Wide, const CHANNELS: usize>(
        &mut self,
        at: usize,
        endpoints: &[W; CHANNELS],
        indices: &EachTexel<W>,
        error: W,
        off: W,
    ) {
        assert!(at + LANES <= N, "room for eight lines");
        // SAFETY: by contract; there are eight words from `at` on in each array.
        unsafe {
            let low = W::all32(0xffff);
            let (mut first, mut last) = (endpoints[0].and(low), endpoints[0].shr32::<16>());
            if CHANNELS > 1 {
                first = first.or(endpoints[1].and(low).shl32::<8>()).or(endpoints[2].shl32::<16>());
                last = last.or(endpoints[1].shr32::<16>().shl32::<8>()).or(endpoints[2].and_not(low));
            }
            if CHANNELS > 3 {
                first = first.or(endpoints[3].shl32::<24>());
                last = last.or(endpoints[3].and_not(low).shl32::<8>());
            }
            let [low_half, high_half] = side_by_side(indices);
            first.store(self.endpoints[0].as_mut_ptr().add(at).cast());
            last.store(self.endpoints[1].as_mut_ptr().add(at).cast());
            low_half.store(self.indices[0].as_mut_ptr().add(at).cast());
            high_half.store(self.indices[1].as_mut_ptr().add(at).cast());
            error.or(off.shl32::<31>()).store(self.loss.as_mut_ptr().add(at).cast());
        }
    }

    /// The endpoints and the indices of a line.
    ///
    /// # Safety
    ///
    /// Line `n` has been put.
    #[inline(always)]
    pub(crate) unsafe fn line(&self, n: usize) -> ([u32; 2], u64) {
        // SAFETY: by contract.
        unsafe {
            let [low_half, high_half] = [self.indices[0][n].assume_init(), self.indices[1][n].assume_init()];
            (
                [self.endpoints[0][n].assume_init(), self.endpoints[1][n].assume_init()],
                u64::from(low_half) | u64::from(high_half) << 32,
            )
        }
    }

    #[inline(always)]
    pub(crate) fn loss(&self, n: usize) -> u32 {
        self.loss[n]
    }
}
