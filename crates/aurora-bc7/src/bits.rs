//! The bits of a block, from words that hold what the modes have in common: the
//! endpoints of a line with a byte for each channel, their low bit included, and
//! the indices with four bits for each texel, whatever the mode keeps of them.
//!
//! Blocks of mode 6 are made eight at a time (`lanes`), the others one by one:
//! they are few, and their modes differ from one to the next.

mod lanes;

pub(crate) use lanes::{Stored, line_of_one_low_bit, mode_6, store, store_in_a_row};

use crate::tables::{LAYOUTS, anchor, exact_endpoints, subset};

/// Of each subset of the partitions in two, then of those in three: the four bits of each of its texels, and its anchor.
static SUBSETS: [[(u64, u32); 3]; 128] = {
    let mut table = [[(0, 0); 3]; 128];
    let mut i = 0;
    while i < 128 {
        let (subsets, partition) = (2 + i / 64, i % 64);
        let mut which = 0;
        while which < subsets {
            let texels = subset(subsets, partition, which);
            let mut texel = 0;
            while texel < 16 {
                if texels >> texel & 1 == 1 {
                    table[i][which].0 |= 15 << (4 * texel);
                }
                texel += 1;
            }
            table[i][which].1 = anchor(subsets, partition, which) as u32;
            which += 1;
        }
        i += 1;
    }
    table
};

/// All the bits that indices of `bits` can have, four bits apart.
const fn index_mask(bits: u32) -> u64 {
    if bits == 2 { 0x3333_3333_3333_3333 } else { 0x7777_7777_7777_7777 }
}
/// Indices of `bits`, 2 or 3, from four bits apart to side by side.
#[inline(always)]
const fn squeezed(x: u64, bits: u32) -> u64 {
    if bits == 2 {
        let x = (x | x >> 2) & 0x0f0f_0f0f_0f0f_0f0f;
        let x = (x | x >> 4) & 0x00ff_00ff_00ff_00ff;
        let x = (x | x >> 8) & 0x0000_ffff_0000_ffff;
        (x | x >> 16) & 0xffff_ffff
    } else {
        let x = x & 0x0707_0707_0707_0707 | x >> 1 & 0x3838_3838_3838_3838;
        let x = x & 0x003f_003f_003f_003f | x >> 2 & 0x0fc0_0fc0_0fc0_0fc0;
        let x = x & 0x0000_0fff_0000_0fff | x >> 4 & 0x00ff_f000_00ff_f000;
        x & 0x00ff_ffff | x >> 8 & 0xffff_ff00_0000
    }
}
/// `x` without its bit `at`, those above it one place lower.
#[inline(always)]
const fn without(x: u64, at: u32) -> u64 {
    let below = (1 << at) - 1;
    x & below | x >> 1 & !below
}
/// All ones when bit `at` of `x` is set, 0 otherwise.
#[inline(always)]
const fn spread(x: u64, at: u32) -> u64 {
    (x >> at & 1).wrapping_neg()
}
/// The two endpoints, in the other order where `swap` is all ones.
#[inline(always)]
const fn swapped([first, last]: [u32; 2], swap: u64) -> [u32; 2] {
    let change = (first ^ last) & swap as u32;
    [first ^ change, last ^ change]
}

/// A block of mode `MODE`, 0, 1, 2 or 7 (mode 3 never did better than these): its partition, the endpoints of each subset, the
/// indices.
#[inline(always)]
pub(crate) fn with_subsets<const MODE: usize>(partition: usize, mut endpoints: [[u32; 2]; 3], mut indices: u64) -> u128 {
    let layout = const { &LAYOUTS[MODE] };
    let bits = layout.index_bits;
    let subsets = &SUBSETS[(partition & 63) + 64 * (layout.subsets - 2)];
    for (endpoints, (texels, anchor)) in endpoints[..layout.subsets].iter_mut().zip(subsets) {
        // the top bit of the anchor's index is not stored: the endpoints change places when it is set
        let swap = spread(indices, 4 * anchor + bits - 1);
        indices ^= swap & texels & index_mask(bits);
        *endpoints = swapped(*endpoints, swap);
    }
    // from the last anchor to the first, so that the places of the others hold
    let mut indices = squeezed(indices, bits);
    let (second, third) = (subsets[1].1, subsets[2].1);
    if layout.subsets == 3 {
        indices = without(indices, bits * second.max(third) + bits - 1);
        indices = without(indices, bits * second.min(third) + bits - 1);
    } else {
        indices = without(indices, bits * second + bits - 1);
    }
    let indices = without(indices, bits - 1);

    let endpoints = &endpoints[..layout.subsets];
    let mut block = 1 << MODE | (partition as u128) << (MODE + 1);
    let mut at = MODE as u32 + 1 + layout.partition_bits;
    let bits = layout.colour_bits;
    let low_bit = u32::from(layout.low_bits > 0);
    for channel in 0..if layout.alpha_bits > 0 { 4 } else { 3 } {
        let (mut word, mut length) = (0, 0);
        for endpoint in endpoints.iter().flatten() {
            word |= u64::from(endpoint >> (8 * channel + low_bit) & ((1 << bits) - 1)) << length;
            length += bits;
        }
        block |= u128::from(word) << at;
        at += length;
    }
    for endpoints in endpoints {
        for endpoint in &endpoints[..layout.low_bits as usize] {
            block |= u128::from(endpoint & 1) << at;
            at += 1;
        }
    }
    block | u128::from(indices) << at
}

/// A block of mode 6.
#[inline(always)]
pub(crate) fn one_line(endpoints: [u32; 2], indices: u64) -> u128 {
    // the top bit of the first index is not stored: see `with_subsets`
    let swap = spread(indices, 3);
    let (indices, [first, last]) = (indices ^ swap, swapped(endpoints, swap));
    let (mut block, mut at) = (1 << 6, 7);
    for channel in 0..4 {
        for endpoint in [first, last] {
            block |= u128::from(endpoint >> (8 * channel + 1) & 127) << at;
            at += 7;
        }
    }
    block | u128::from(first & 1) << 63 | u128::from(last & 1) << 64 | u128::from(without(indices, 3)) << 65
}

/// The forms with a channel apart: mode 5; mode 4 with its indices of three bits given to the channel apart, to the others.
pub(crate) const FIVE: usize = 0;
pub(crate) const NARROW: usize = 1;
pub(crate) const WIDE: usize = 2;

/// A block of the form `FORM`, one channel being apart: `rotation` says which, 0 for the alpha, else 1 + the colour. The others are
/// in the places of R, G and B.
#[inline(always)]
pub(crate) fn channel_apart<const FORM: usize>(
    rotation: u32,
    (endpoints, indices): ([u32; 2], u64),
    (own_endpoints, own_indices): ([u32; 2], u64),
) -> u128 {
    // bits of an endpoint and of an index, of the others and of the channel apart
    let (bits, own_bits, index_bits, own_index_bits) = match FORM {
        FIVE => (7, 8, 2, 2),
        NARROW => (5, 6, 2, 3),
        _ => (5, 6, 3, 2),
    };
    // the top bit of the first index of each set is not stored: see `with_subsets`
    let anchored = |indices: u64, bits: u32| {
        let swap = spread(indices, bits - 1);
        (without(squeezed(indices ^ swap & index_mask(bits), bits), bits - 1), swap)
    };
    let (indices, swap) = anchored(indices, index_bits);
    let (own_indices, own_swap) = anchored(own_indices, own_index_bits);
    let ([first, last], [own_first, own_last]) = (swapped(endpoints, swap), swapped(own_endpoints, own_swap));

    let mut low = if FORM == FIVE {
        1 << 5 | u64::from(rotation) << 6
    } else {
        1 << 4 | u64::from(rotation) << 5 | u64::from(FORM == WIDE) << 7
    };
    let mut at = 8;
    let mask = (1 << bits) - 1;
    for channel in 0..3 {
        low |= u64::from(first >> (8 * channel) & mask) << at | u64::from(last >> (8 * channel) & mask) << (at + bits);
        at += 2 * bits;
    }
    let own_mask = (1 << own_bits) - 1;
    let block = u128::from(low) | u128::from(own_first & own_mask | (own_last & own_mask) << own_bits) << at;
    at += 2 * own_bits;
    // the indices of two bits come first
    let (two_bits, others, bits) = if FORM == WIDE {
        (own_indices, indices, own_index_bits)
    } else {
        (indices, own_indices, index_bits)
    };
    block | (u128::from(two_bits) | u128::from(others) << (16 * bits - 1)) << at
}

/// A block of one texel everywhere, exact: mode 5, index 1 for all.
#[inline(always)]
pub(crate) const fn one_texel([red, green, blue, alpha]: [u8; 4]) -> u128 {
    /// Sixteen indices of 1, without the top bit of the first.
    const INDICES: u64 = 0x2aaa_aaab;
    const fn channel(value: u8) -> u64 {
        EXACT[value as usize] as u64
    }
    let alpha = alpha as u64;
    let low = 1 << 5 | channel(red) << 8 | channel(green) << 22 | channel(blue) << 36 | alpha << 50 | alpha << 58;
    low as u128 | ((alpha >> 6 | INDICES << 2) as u128) << 64
}
/// Of each value, the two endpoints that show it at index 1, side by side.
static EXACT: [u16; 256] = {
    let mut table = [0; 256];
    let mut value = 0;
    while value < 256 {
        let [first, last] = exact_endpoints(value as u8);
        table[value] = first as u16 | (last as u16) << 7;
        value += 1;
    }
    table
};
