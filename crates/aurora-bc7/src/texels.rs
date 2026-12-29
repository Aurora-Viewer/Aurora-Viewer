//! Eight blocks in registers, a lane for each, and the sums that every choice
//! is made from.

use crate::wide::{BY_CHANNEL, Wide};

/// Blocks, or lines, that go side by side in a register.
pub(crate) const LANES: usize = 8;
/// Registers that a kernel takes through each of its steps before the next step.
pub(crate) const GROUPS: usize = 8;
/// Blocks of a call of a kernel.
pub(crate) const BATCH: usize = LANES * GROUPS;

/// The texels of eight blocks, an i16 for each channel: `[2 * y + x][channel]` has texels `x` and `x + 2` of row `y`, in the
/// two halves of the i32 of each block.
pub(crate) type Texels<W> = [[W; 4]; 8];
/// One thing for each texel of eight blocks, laid out as a channel of [`Texels`]: the values of a channel, indices, masks.
pub(crate) type EachTexel<W> = [W; 8];

/// Eight blocks, their rows `stride` bytes apart.
///
/// # Safety
///
/// The instructions of `W`; 4 rows of 16 bytes at each block.
#[inline(always)]
pub(crate) unsafe fn load<W: Wide>(blocks: &[*const u8; LANES], stride: usize) -> Texels<W> {
    // SAFETY: by contract.
    unsafe {
        let mut texels = [[W::all32(0); 4]; 8];
        let by_channel = W::in_both_halves(&BY_CHANNEL);
        let low = W::all16(255);
        for y in 0..4 {
            macro_rules! row {
                ($lane:expr) => {
                    W::load_halves(blocks[$lane].add(y * stride), blocks[$lane + 4].add(y * stride)).pick(by_channel)
                };
            }
            let (a, b, c, d) = (row!(0), row!(1), row!(2), row!(3));
            let (rg, ba) = ([a.zip_low32(b), c.zip_low32(d)], [a.zip_high32(b), c.zip_high32(d)]);
            let channels = [
                rg[0].zip_low64(rg[1]),
                rg[0].zip_high64(rg[1]),
                ba[0].zip_low64(ba[1]),
                ba[0].zip_high64(ba[1]),
            ];
            for (channel, four) in channels.into_iter().enumerate() {
                texels[2 * y][channel] = four.and(low);
                texels[2 * y + 1][channel] = four.shr16::<8>();
            }
        }
        texels
    }
}

/// A mask of the texels of eight sets: a bit for each texel, all sixteen of them twice over in the i32 of the lane.
///
/// # Safety
///
/// The instructions of `W`.
#[inline(always)]
pub(crate) unsafe fn masks<W: Wide>(sets: W) -> EachTexel<W> {
    // SAFETY: by contract.
    unsafe {
        let mut masks = [sets; 8];
        for (i, mask) in masks.iter_mut().enumerate() {
            let first = i / 2 * 4 + i % 2;
            let bits = W::all32((1u32 << first | 1u32 << (first + 2 + 16)) as i32);
            *mask = sets.and(bits).eq16(bits);
        }
        masks
    }
}

/// How much the colours of a texel count, over 2^15: as its alpha shows them, but a quarter at least, for what filters mix
/// at an edge.
///
/// # Safety
///
/// The instructions of `W`.
#[inline(always)]
pub(crate) unsafe fn shown<W: Wide>(alpha: W) -> W {
    // SAFETY: by contract.
    unsafe { alpha.max16(W::all16(64)).shl16::<7>() }
}

/// Sums over the texels of eight sets.
#[derive(Clone, Copy)]
pub(crate) struct Sums<W> {
    pub(crate) count: W,
    /// 1 / count
    pub(crate) inverse: W,
    pub(crate) mean: [W; 4],
    /// The covariance of each two channels, times the count.
    pub(crate) covariance: [[W; 4]; 4],
}

/// The sums of the first `CHANNELS` channels over the texels of `set`, a mask.
///
/// # Safety
///
/// The instructions of `W`.
#[inline(always)]
pub(crate) unsafe fn sums<W: Wide, const CHANNELS: usize>(texels: &Texels<W>, set: &EachTexel<W>) -> Sums<W> {
    // SAFETY: by contract.
    unsafe {
        let zero = W::all32(0);
        let ones = W::all16(1);
        let mut products = [[zero; 4]; 4];
        let mut sum = [zero; 4];
        let mut count = zero;
        for i in 0..8 {
            let mut x = [zero; 4];
            for a in 0..CHANNELS {
                x[a] = texels[i][a].and(set[i]);
                sum[a] = sum[a].add16(x[a]);
            }
            for a in 0..CHANNELS {
                for b in a..CHANNELS {
                    products[a][b] = products[a][b].add32(x[a].dot16(x[b]));
                }
            }
            count = count.sub16(set[i]);
        }
        let count = count.dot16(ones).to_float();
        let inverse = W::allf(1.).divf(count);
        let mut mean = [zero; 4];
        for a in 0..CHANNELS {
            sum[a] = sum[a].dot16(ones).to_float();
            mean[a] = sum[a].mulf(inverse);
        }
        let mut covariance = [[zero; 4]; 4];
        for a in 0..CHANNELS {
            for b in a..CHANNELS {
                covariance[a][b] = products[a][b].to_float().subf(mean[a].mulf(sum[b]));
                covariance[b][a] = covariance[a][b];
            }
        }
        Sums {
            count,
            inverse,
            mean,
            covariance,
        }
    }
}

/// The least and the most i16 of each i32, sign extended.
///
/// # Safety
///
/// The instructions of `W`.
#[inline(always)]
pub(crate) unsafe fn extremes<W: Wide>(least: W, most: W) -> (W, W) {
    // SAFETY: by contract.
    unsafe {
        (
            least.min16(least.shl32::<16>()).shr32_signed::<16>(),
            most.max16(most.shl32::<16>()).shr32_signed::<16>(),
        )
    }
}
