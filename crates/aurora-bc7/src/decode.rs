//! BC7 blocks back to texels: the eight modes, of any encoder, and any sixteen
//! bytes there can be. Those without a mode give transparent black, as cards do.
//!
//! The fields of a block are taken out by plain shifts, its mode being known when
//! the code is compiled. Then all the modes meet: two endpoints for each channel of
//! each texel, and a weight. What a card computes, `(a * (64 - w) + b * w + 32) >> 6`,
//! is `a + mul_q15((b - a) << 1, w << 8)`, for sixteen channels at once: 1.7 cycles a
//! texel (i9-12900K, December 2026).

use crate::{
    chain::{LONGEST_SIDE, level_size},
    processor::Processor,
    tables::{LAYOUTS, WEIGHTS, anchor, subset},
    wide::Wide,
};

/// The texels of a level, RGBA8. None when a side is 0 or above 16384, the longest that a card takes, or when `blocks` is not as
/// long as the level asks.
pub fn decode_level(blocks: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    decode_on(Processor::best(), blocks, width, height)
}

/// The same with the instructions of `processor`.
pub(crate) fn decode_on(processor: Processor, blocks: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let fits = |side: u32| (1..=LONGEST_SIDE).contains(&side);
    if !fits(width) || !fits(height) || level_size(width, height) != Some(blocks.len()) {
        return None;
    }
    let (width, height) = (width as usize, height as usize);
    let mut texels = vec![0; width * height * 4];
    // SAFETY: the blocks of the level are there, as has just been checked, and so is room for its texels.
    unsafe { processor.decode(blocks.as_ptr(), width, height, texels.as_mut_ptr()) };
    Some(texels)
}

/// The subset of each texel, times four: of the partitions in two, then of those in three.
static SUBSETS: [[u8; 16]; 128] = {
    let mut table = [[0; 16]; 128];
    let mut i = 0;
    while i < 128 {
        let mut which = 1;
        while which < 2 + i / 64 {
            let texels = subset(2 + i / 64, i % 64, which);
            let mut texel = 0;
            while texel < 16 {
                if texels >> texel & 1 == 1 {
                    table[i][texel] = 4 * which as u8;
                }
                texel += 1;
            }
            which += 1;
        }
        i += 1;
    }
    table
};

/// A block taken apart, of any mode but 6.
struct Fields {
    /// The first and the last ones: R, G, B, A of each subset, eight bits each.
    endpoints: [[u8; 16]; 2],
    /// Of the colours and of the alpha, a byte each; and which of `WEIGHTS` they take.
    indices: [[u64; 2]; 2],
    weights: [usize; 2],
    /// Which of `SUBSETS`; for modes 4 and 5, the channel apart: 0 for the alpha, else 1 + the colour.
    which: usize,
}

/// Sixteen indices of `BITS` bits side by side, to a byte each.
#[inline(always)]
fn bytes<const BITS: u32>(indices: u64) -> [u64; 2] {
    let eight = |x: u64| match BITS {
        2 => {
            let x = (x | x << 24) & 0x0000_00ff_0000_00ff;
            let x = (x | x << 12) & 0x000f_000f_000f_000f;
            (x | x << 6) & 0x0303_0303_0303_0303
        }
        3 => {
            let x = (x | x << 20) & 0x0000_0fff_0000_0fff;
            let x = (x | x << 10) & 0x003f_003f_003f_003f;
            (x | x << 5) & 0x0707_0707_0707_0707
        }
        _ => {
            let x = (x | x << 16) & 0x0000_ffff_0000_ffff;
            let x = (x | x << 8) & 0x00ff_00ff_00ff_00ff;
            (x | x << 4) & 0x0f0f_0f0f_0f0f_0f0f
        }
    };
    let half = (1u64 << (8 * BITS)) - 1;
    [eight(indices & half), eight(indices >> (8 * BITS) & half)]
}
/// The same indices with the top bit of the one of `anchor`, which is not stored: it is always 0.
#[inline(always)]
fn anchored(indices: u64, anchor: u8, bits: u32) -> u64 {
    let below = (1u64 << (u32::from(anchor) * bits + bits - 1)) - 1;
    (indices & below) | (indices & !below) << 1
}

/// The fields of a block of mode `MODE`.
#[inline(always)]
fn fields<const MODE: usize>(block: u128) -> Fields {
    let layout = const { &LAYOUTS[MODE] };
    let mut at = MODE as u32 + 1;
    let mut take = |bits: u32| {
        let field = (block >> at) as u32 & ((1 << bits) - 1);
        at += bits;
        field
    };
    let partition = take(layout.partition_bits) as usize;
    let rotation = take(layout.rotation_bits) as usize;
    let index_mode = take(layout.index_mode_bits);
    let mut stored = [[[0u32; 4]; 2]; 3];
    for channel in 0..4 {
        for endpoints in &mut stored[..layout.subsets] {
            endpoints[0][channel] = take(if channel < 3 { layout.colour_bits } else { layout.alpha_bits });
            endpoints[1][channel] = take(if channel < 3 { layout.colour_bits } else { layout.alpha_bits });
        }
    }
    let mut endpoints = [[0; 16]; 2];
    for (which, stored) in stored[..layout.subsets].iter().enumerate() {
        let first = if layout.low_bits > 0 { take(1) } else { 0 };
        let low = [first, if layout.low_bits == 2 { take(1) } else { first }];
        for (end, stored) in stored.iter().enumerate() {
            for (channel, stored) in stored.iter().enumerate() {
                let low_bit = u32::from(layout.low_bits > 0);
                let bits = low_bit + if channel < 3 { layout.colour_bits } else { layout.alpha_bits };
                let value = stored << low_bit | low[end];
                // to eight bits: the top ones come again at the bottom
                endpoints[end][4 * which + channel] = if channel == 3 && layout.alpha_bits == 0 {
                    255
                } else {
                    (value << (8 - bits) | value >> (2 * bits - 8)) as u8
                };
            }
        }
    }
    let index_bits = layout.index_bits;
    let length = 16 * index_bits - layout.subsets as u32;
    let mut indices = anchored((block >> at) as u64 & ((1 << length) - 1), 0, index_bits);
    match layout.subsets {
        2 => indices = anchored(indices, anchor(2, partition, 1), index_bits),
        3 => {
            // the first one first, so that the place of the other holds
            let (second, third) = (anchor(3, partition, 1), anchor(3, partition, 2));
            indices = anchored(indices, second.min(third), index_bits);
            indices = anchored(indices, second.max(third), index_bits);
        }
        _ => {}
    }
    let to_bytes = |indices: u64, bits: u32| {
        let bytes = if bits == 2 { bytes::<2>(indices) } else { bytes::<3>(indices) };
        (bytes, bits as usize - 2)
    };
    let first = to_bytes(indices, index_bits);
    let second = match layout.own_index_bits {
        0 => first,
        bits => to_bytes(anchored((block >> (at + length)) as u64, 0, bits), bits),
    };
    let (colours, alpha) = if index_mode == 0 { (first, second) } else { (second, first) };
    Fields {
        endpoints,
        indices: [colours.0, alpha.0],
        weights: [colours.1, alpha.1],
        which: if layout.subsets == 1 {
            rotation
        } else {
            partition + 64 * (layout.subsets - 2)
        },
    }
}

/// Places for `Wide::pick`: from a byte for each texel to a register for each four, two texels in each half. The byte of a texel
/// goes to the i16 of each of its channels that `channels` names, a bit each, in the high half or in the low one; the others get 0.
const fn for_each_channel(high: bool, channels: u8) -> [[u8; 32]; 4] {
    // the texels of each register: those of a row in the first or the last half of both, since `pack_u8` puts them together
    const FIRST: [[u8; 2]; 4] = [[0, 4], [2, 6], [8, 12], [10, 14]];
    let mut places = [[0x80; 32]; 4];
    let mut i = 0;
    while i < 64 {
        let (register, at) = (i / 16, i % 16);
        if channels >> (at % 4) & 1 == 1 {
            places[register][2 * at + high as usize] = FIRST[register][at / 8] + (at % 8 / 4) as u8;
        }
        i += 1;
    }
    places
}
static WEIGHT_PLACES: [[u8; 32]; 4] = for_each_channel(true, 0b1111);
static SUBSET_PLACES: [[u8; 32]; 4] = for_each_channel(false, 0b1111);
/// By the channel that is apart, the alpha, R, G or B: the weights of the others, and its own.
static OTHERS_PLACES: [[[u8; 32]; 4]; 4] = [
    for_each_channel(true, 0b0111),
    for_each_channel(true, 0b1110),
    for_each_channel(true, 0b1101),
    for_each_channel(true, 0b1011),
];
static OWN_PLACES: [[[u8; 32]; 4]; 4] = [
    for_each_channel(true, 0b1000),
    for_each_channel(true, 0b0001),
    for_each_channel(true, 0b0010),
    for_each_channel(true, 0b0100),
];
/// R, G, B, A to an i16 each, twice; the same with the alpha and the channel apart in each other's place.
static CHANNELS: [u8; 16] = [0, 0x80, 1, 0x80, 2, 0x80, 3, 0x80, 0, 0x80, 1, 0x80, 2, 0x80, 3, 0x80];
static ROTATED: [[u8; 16]; 4] = {
    const fn rotated(channel: usize) -> [u8; 16] {
        let mut places = CHANNELS;
        (places[2 * channel], places[2 * channel + 8]) = (3, 3);
        (places[6], places[14]) = (channel as u8, channel as u8);
        places
    }
    [CHANNELS, rotated(0), rotated(1), rotated(2)]
};

/// The block at `from`, to four rows of four texels at `to`, `stride` bytes apart.
///
/// # Safety
///
/// The instructions of `W`; 16 bytes at `from`, room for 16 at each row.
#[inline(always)]
unsafe fn block<W: Wide>(from: *const u8, to: *mut u8, stride: usize) {
    // SAFETY: by contract; what is read besides are tables, of the length that is read.
    unsafe {
        let block = u128::from_le_bytes(from.cast::<[u8; 16]>().read_unaligned());
        macro_rules! in_both_halves {
            ($bytes:expr) => {{
                let bytes = (&raw const $bytes).cast::<u8>();
                W::load_halves(bytes, bytes)
            }};
        }
        macro_rules! write {
            ($texels:ident) => {
                $texels!(0).pack_u8($texels!(1)).store_halves(to, to.add(stride));
                $texels!(2)
                    .pack_u8($texels!(3))
                    .store_halves(to.add(2 * stride), to.add(3 * stride));
            };
        }
        let mode = (block as u8).trailing_zeros();
        let fields = match mode {
            0 => fields::<0>(block),
            1 => fields::<1>(block),
            2 => fields::<2>(block),
            3 => fields::<3>(block),
            4 => fields::<4>(block),
            5 => fields::<5>(block),
            6 => {
                let (low, high) = (block as u64, (block >> 64) as u64);
                // eight endpoints of seven bits, to a byte each; then their low bits
                let x = low >> 7;
                let x = (x & 0x0fff_ffff) | (x & 0x00ff_ffff_f000_0000) << 4;
                let x = (x & 0x0000_3fff_0000_3fff) | (x & 0x0fff_c000_0fff_c000) << 2;
                let x = (x & 0x007f_007f_007f_007f) | (x & 0x3f80_3f80_3f80_3f80) << 1;
                let low_bits = ((low >> 63) * 0x0001_0001_0001_0001) | ((high & 1) * 0x0100_0100_0100_0100);
                let endpoints = [x << 1 | low_bits; 2];
                let endpoints = in_both_halves!(endpoints);
                let first = endpoints.and(W::all16(255));
                let difference = endpoints.shr16::<8>().sub16(first).shl16::<1>();
                let indices = bytes::<4>(high & !15 | high >> 1 & 7);
                let weights = in_both_halves!(WEIGHTS[2]).pick(in_both_halves!(indices));
                macro_rules! texels {
                    ($register:expr) => {
                        first.add16(difference.mul_q15(weights.pick(W::load(WEIGHT_PLACES[$register].as_ptr()))))
                    };
                }
                write!(texels);
                return;
            }
            7 => fields::<7>(block),
            _ => {
                for y in 0..4 {
                    to.add(y * stride).cast::<[u8; 16]>().write_unaligned([0; 16]);
                }
                return;
            }
        };
        let (first, last) = (in_both_halves!(fields.endpoints[0]), in_both_halves!(fields.endpoints[1]));
        let weights = in_both_halves!(WEIGHTS[fields.weights[0]]).pick(in_both_halves!(fields.indices[0]));
        if matches!(mode, 4 | 5) {
            let rotated = in_both_halves!(ROTATED[fields.which]);
            let first = first.pick(rotated);
            let difference = last.pick(rotated).sub16(first).shl16::<1>();
            let own_weights = in_both_halves!(WEIGHTS[fields.weights[1]]).pick(in_both_halves!(fields.indices[1]));
            let (others_places, own_places) = (&OTHERS_PLACES[fields.which], &OWN_PLACES[fields.which]);
            macro_rules! texels {
                ($register:expr) => {{
                    let weights = weights.pick(W::load(others_places[$register].as_ptr()));
                    let own_weights = own_weights.pick(W::load(own_places[$register].as_ptr()));
                    first.add16(difference.mul_q15(weights.or(own_weights)))
                }};
            }
            write!(texels);
        } else {
            let (subsets, channels) = (in_both_halves!(SUBSETS[fields.which]), in_both_halves!(CHANNELS));
            macro_rules! texels {
                ($register:expr) => {{
                    let places = subsets.pick(W::load(SUBSET_PLACES[$register].as_ptr())).or(channels);
                    let first = first.pick(places);
                    let difference = last.pick(places).sub16(first).shl16::<1>();
                    let weights = weights.pick(W::load(WEIGHT_PLACES[$register].as_ptr()));
                    first.add16(difference.mul_q15(weights))
                }};
            }
            write!(texels);
        }
    }
}

/// A level of `width` by `height` texels, to `texels` row after row; what pads the blocks of its edge is left out.
///
/// # Safety
///
/// The instructions of `W`; the blocks of the level at `blocks`, `width.div_ceil(4)` in a row; room for its texels at `texels`.
#[inline(always)]
pub(crate) unsafe fn level<W: Wide>(blocks: *const u8, width: usize, height: usize, texels: *mut u8) {
    let (columns, stride) = (width.div_ceil(4), 4 * width);
    for y in 0..height.div_ceil(4) {
        for x in 0..columns {
            // SAFETY: by contract: the block is one of the level, and only those of its texels that are inside are written.
            unsafe {
                let from = blocks.add((y * columns + x) * 16);
                let to = texels.add(4 * y * stride + 16 * x);
                if 4 * x + 4 <= width && 4 * y + 4 <= height {
                    block::<W>(from, to, stride);
                } else {
                    let mut whole = [0u8; 64];
                    block::<W>(from, whole.as_mut_ptr(), 16);
                    let length = 4 * (width - 4 * x).min(4);
                    for (row, whole) in whole.chunks(16).take(height - 4 * y).enumerate() {
                        std::ptr::copy_nonoverlapping(whole.as_ptr(), to.add(row * stride), length);
                    }
                }
            }
        }
    }
}
