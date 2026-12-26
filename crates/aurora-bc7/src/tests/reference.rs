//! What the crate is held against, written apart from it: a reader that follows the
//! format field after field, and the rule that refuses a texture.

use crate::tables::{anchor, subset};

pub(crate) type Texel = [u8; 4];

/// How a mode is stored.
struct Mode {
    subsets: usize,
    /// Bits of the partition, of the rotation, of the index mode.
    choices: [u32; 3],
    /// Bits of an endpoint of colour, of alpha.
    endpoints: [u32; 2],
    /// One low bit for each endpoint, or for each subset.
    low_bits: LowBits,
    /// Bits of an index, of an index of the second set.
    indices: [u32; 2],
}
#[derive(PartialEq, Eq)]
enum LowBits {
    None,
    EachEndpoint,
    EachSubset,
}
const fn mode(subsets: usize, choices: [u32; 3], endpoints: [u32; 2], low_bits: LowBits, indices: [u32; 2]) -> Mode {
    Mode {
        subsets,
        choices,
        endpoints,
        low_bits,
        indices,
    }
}
const MODES: [Mode; 8] = [
    mode(3, [4, 0, 0], [4, 0], LowBits::EachEndpoint, [3, 0]),
    mode(2, [6, 0, 0], [6, 0], LowBits::EachSubset, [3, 0]),
    mode(3, [6, 0, 0], [5, 0], LowBits::None, [2, 0]),
    mode(2, [6, 0, 0], [7, 0], LowBits::EachEndpoint, [2, 0]),
    mode(1, [0, 2, 1], [5, 6], LowBits::None, [2, 3]),
    mode(1, [0, 2, 0], [7, 8], LowBits::None, [2, 2]),
    mode(1, [0, 0, 0], [7, 7], LowBits::EachEndpoint, [4, 0]),
    mode(2, [6, 0, 0], [5, 5], LowBits::EachEndpoint, [2, 0]),
];
/// What an index of 2, 3 and 4 bits weighs, of 64.
const WEIGHTS: [&[u32]; 3] = [
    &[0, 21, 43, 64],
    &[0, 9, 18, 27, 37, 46, 55, 64],
    &[0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64],
];

/// What a card shows of a block.
pub(crate) fn read(block: &[u8; 16]) -> [Texel; 16] {
    let bits = u128::from_le_bytes(*block);
    let number = block[0].trailing_zeros();
    let Some(mode) = MODES.get(number as usize) else {
        return [[0; 4]; 16];
    };
    let mut at = number + 1;
    let mut take = |length: u32| {
        let field = if length == 0 {
            0
        } else {
            (bits >> at) as u32 & ((1 << length) - 1)
        };
        at += length;
        field
    };
    let [partition, rotation, index_mode] = mode.choices.map(&mut take);
    let partition = partition as usize;
    let bits_of = |channel: usize| mode.endpoints[usize::from(channel == 3)];
    let mut endpoints = [[[0u32; 4]; 2]; 3];
    let endpoints = &mut endpoints[..mode.subsets];
    for channel in 0..4 {
        for ends in &mut *endpoints {
            ends[0][channel] = take(bits_of(channel));
            ends[1][channel] = take(bits_of(channel));
        }
    }
    for ends in &mut *endpoints {
        let low = u32::from(mode.low_bits != LowBits::None);
        let first = take(low);
        let last = if mode.low_bits == LowBits::EachEndpoint { take(1) } else { first };
        for (end, low_bit) in ends.iter_mut().zip([first, last]) {
            for (channel, value) in end.iter_mut().enumerate() {
                let (length, x) = (low + bits_of(channel), *value << low | low_bit);
                // to eight bits: the top ones come again at the bottom; without an alpha, opaque
                *value = if bits_of(channel) == 0 {
                    255
                } else {
                    x << (8 - length) | x >> (2 * length - 8)
                };
            }
        }
    }
    let subset_of = |texel: usize| {
        (0..mode.subsets)
            .find(|which| subset(mode.subsets, partition, *which) >> texel & 1 == 1)
            .unwrap()
    };
    // the index of the anchor of each subset is stored without its top bit
    let is_anchor = |texel: usize| (0..mode.subsets).any(|which| usize::from(anchor(mode.subsets, partition, which)) == texel);
    let mut weights = |length: u32| -> [u32; 16] {
        std::array::from_fn(|texel| WEIGHTS[length as usize - 2][take(length - u32::from(is_anchor(texel))) as usize])
    };
    let first = weights(mode.indices[0]);
    let second = if mode.indices[1] > 0 { weights(mode.indices[1]) } else { first };
    let (colours, alpha) = if index_mode == 1 { (second, first) } else { (first, second) };
    std::array::from_fn(|texel| {
        let [a, b] = endpoints[subset_of(texel)];
        let mut shown: Texel = std::array::from_fn(|channel| {
            let weight = if channel < 3 { colours[texel] } else { alpha[texel] };
            (((64 - weight) * a[channel] + weight * b[channel] + 32) >> 6) as u8
        });
        if rotation > 0 {
            shown.swap(rotation as usize - 1, 3);
        }
        shown
    })
}

/// The texels of a block of a picture, those of its edge again beyond it.
pub(super) fn block(texels: &[u8], width: u32, height: u32, column: u32, row: u32) -> [Texel; 16] {
    std::array::from_fn(|i| {
        let x = (4 * column + i as u32 % 4).min(width - 1);
        let y = (4 * row + i as u32 / 4).min(height - 1);
        texels.as_chunks().0[(y * width + x) as usize]
    })
}

/// Whether a texel is more than 16 levels off, its colours as its alpha shows them.
pub(crate) fn is_off(source: &[Texel; 16], shown: &[Texel; 16], keep_alpha: bool) -> bool {
    source.iter().zip(shown).any(|(source, shown)| {
        let alpha = if keep_alpha { u32::from(source[3]) } else { 255 };
        let off = |channel: usize| u32::from(source[channel].abs_diff(shown[channel]));
        (0..3).any(|channel| off(channel) * alpha > 16 * 255) || keep_alpha && off(3) > 16
    })
}

/// Whether the alpha is what it has to be. When it does not count, 255 everywhere. When it does, 0 stays 0, 255 stays 255, and
/// nothing comes out at 255 in a block that is from 250 to 254 all over.
fn is_alpha_right(source: &[Texel; 16], shown: &[Texel; 16], keep_alpha: bool) -> bool {
    let under_full = source.iter().all(|texel| (250..255).contains(&texel[3]));
    source.iter().zip(shown).all(|(source, shown)| match source[3] {
        _ if !keep_alpha => shown[3] == 255,
        0 | 255 => shown[3] == source[3],
        _ => !(under_full && shown[3] == 255),
    })
}

/// What a reader finds in the blocks of a level.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Judged {
    /// How many blocks the rule looks at, and how many of these are off.
    pub(super) looked: u32,
    pub(super) off: u32,
    /// Blocks whose alpha is not what it has to be, wherever they are.
    pub(super) wrong_alpha: u32,
}
impl Judged {
    pub(super) fn is_harmed(&self) -> bool {
        self.off * 100 > self.looked
    }
}
pub(super) fn judge(texels: &[u8], width: u32, height: u32, blocks: &[u8], keep_alpha: bool) -> Judged {
    let mut judged = Judged {
        looked: 0,
        off: 0,
        wrong_alpha: 0,
    };
    let (whole_columns, whole_rows) = (width / 4, height / 4);
    let count = whole_columns * whole_rows;
    let columns = width.div_ceil(4);
    for (i, blocks) in blocks.as_chunks().0.iter().enumerate() {
        let (column, row) = (i as u32 % columns, i as u32 / columns);
        let source = block(texels, width, height, column, row);
        let shown = read(blocks);
        judged.wrong_alpha += u32::from(!is_alpha_right(&source, &shown, keep_alpha));
        let is_whole = column < whole_columns && row < whole_rows;
        if is_whole && count >= 64 && (count <= 1024 || (column + 2 * row).is_multiple_of(4)) {
            judged.looked += 1;
            judged.off += u32::from(is_off(&source, &shown, keep_alpha));
        }
    }
    judged
}
