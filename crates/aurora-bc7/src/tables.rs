//! What the format fixes: how the bits of each mode are laid out, the partitions,
//! what an index weighs. A set of texels is a bit each: bit `4 * y + x`.

/// The fields of a mode, in the order they are stored after its number: the partition, the rotation, the index mode; the endpoints,
/// all those of R, then of G, of B and of A; the low bits; the indices, then those of the channel apart.
pub(crate) struct Layout {
    pub(crate) subsets: usize,
    pub(crate) partition_bits: u32,
    /// Which channel is apart: 0 for the alpha, else 1 + the colour, whose place the alpha takes.
    pub(crate) rotation_bits: u32,
    /// Whether the two sets of indices change places.
    pub(crate) index_mode_bits: u32,
    /// Bits of an endpoint, its low bit aside; no alpha is stored when that has none.
    pub(crate) colour_bits: u32,
    pub(crate) alpha_bits: u32,
    /// Low bits of each subset, for all the channels: one for both endpoints, or one for each.
    pub(crate) low_bits: u32,
    pub(crate) index_bits: u32,
    /// Those of the channel apart.
    pub(crate) own_index_bits: u32,
}
pub(crate) const LAYOUTS: [Layout; 8] = {
    const fn with_subsets(
        subsets: usize,
        partition_bits: u32,
        colour_bits: u32,
        alpha_bits: u32,
        low_bits: u32,
        index_bits: u32,
    ) -> Layout {
        Layout {
            subsets,
            partition_bits,
            rotation_bits: 0,
            index_mode_bits: 0,
            colour_bits,
            alpha_bits,
            low_bits,
            index_bits,
            own_index_bits: 0,
        }
    }
    const fn channel_apart(index_mode_bits: u32, colour_bits: u32, alpha_bits: u32, own_index_bits: u32) -> Layout {
        Layout {
            rotation_bits: 2,
            index_mode_bits,
            own_index_bits,
            ..with_subsets(1, 0, colour_bits, alpha_bits, 0, 2)
        }
    }
    [
        with_subsets(3, 4, 4, 0, 2, 3),
        with_subsets(2, 6, 6, 0, 1, 3),
        with_subsets(3, 6, 5, 0, 0, 2),
        with_subsets(2, 6, 7, 0, 2, 2),
        channel_apart(1, 5, 6, 3),
        channel_apart(0, 7, 8, 2),
        with_subsets(1, 0, 7, 7, 2, 4),
        with_subsets(2, 6, 5, 5, 2, 2),
    ]
};

/// Of each partition in two subsets, the texels of the second.
#[rustfmt::skip]
const IN_TWO: [u16; 64] = [
    0xcccc, 0x8888, 0xeeee, 0xecc8, 0xc880, 0xfeec, 0xfec8, 0xec80,
    0xc800, 0xffec, 0xfe80, 0xe800, 0xffe8, 0xff00, 0xfff0, 0xf000,
    0xf710, 0x008e, 0x7100, 0x08ce, 0x008c, 0x7310, 0x3100, 0x8cce,
    0x088c, 0x3110, 0x6666, 0x366c, 0x17e8, 0x0ff0, 0x718e, 0x399c,
    0xaaaa, 0xf0f0, 0x5a5a, 0x33cc, 0x3c3c, 0x55aa, 0x9696, 0xa55a,
    0x73ce, 0x13c8, 0x324c, 0x3bdc, 0x6996, 0xc33c, 0x9966, 0x0660,
    0x0272, 0x04e4, 0x4e40, 0x2720, 0xc936, 0x936c, 0x39c6, 0x639c,
    0x9336, 0x9cc6, 0x817e, 0xe718, 0xccf0, 0x0fcc, 0x7744, 0xee22,
];
/// The anchor of the second subset: the texel whose index is stored without its top bit, which is always 0. That of a first
/// subset is texel 0.
#[rustfmt::skip]
const IN_TWO_ANCHORS: [u8; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15,
    15, 2, 8, 2, 2, 8, 8, 15, 2, 8, 2, 2, 8, 8, 2, 2,
    15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6,
    6, 2, 6, 8, 15, 15, 2, 2, 15, 15, 15, 15, 15, 2, 2, 15,
];
/// Of each partition in three subsets, the texels of the second and of the third.
#[rustfmt::skip]
const IN_THREE: [[u16; 2]; 64] = [
    [0x08cc, 0xf600], [0x8cc8, 0x7300], [0xcc80, 0x3310], [0xec00, 0x00ce],
    [0x3300, 0xcc00], [0x00cc, 0xcc00], [0xff00, 0x00cc], [0xcccc, 0x3300],
    [0x0f00, 0xf000], [0x0ff0, 0xf000], [0x00f0, 0xff00], [0x4444, 0x8888],
    [0x6666, 0x8888], [0x2222, 0xcccc], [0x136c, 0xec80], [0x008c, 0x7310],
    [0x36c8, 0xc800], [0x08ce, 0x3100], [0x3330, 0xccc0], [0xf000, 0x0ccc],
    [0x00ee, 0xee00], [0x8888, 0x7700], [0x22c0, 0xcc00], [0x4430, 0x3300],
    [0x0c22, 0x00cc], [0x0344, 0xfc88], [0x6996, 0x0660], [0x9960, 0x6600],
    [0x0330, 0xc88c], [0x0066, 0xf900], [0xc22c, 0x0cc0], [0x8c00, 0x7310],
    [0x1300, 0xec80], [0xc400, 0x08ce], [0x004c, 0xec80], [0x2222, 0x4444],
    [0x00f0, 0x0f00], [0x2492, 0x4924], [0x2942, 0x4294], [0xc30c, 0x0c30],
    [0xc03c, 0x03c0], [0x00aa, 0xff00], [0xaa00, 0x5500], [0x3030, 0xcccc],
    [0xc0c0, 0x0c0c], [0x9090, 0x6666], [0xa00a, 0x0ff0], [0xaaa0, 0x5550],
    [0x0aaa, 0xf000], [0xe0e0, 0x0e0e], [0x7070, 0x8888], [0x6660, 0x9990],
    [0x0ee0, 0xe00e], [0x0770, 0x8888], [0x0666, 0xf000], [0x6600, 0x9900],
    [0x0066, 0xff00], [0x0cc0, 0xc00c], [0x0330, 0xcccc], [0x6000, 0x9000],
    [0x8080, 0x0808], [0x1010, 0xeeee], [0x000a, 0xfff0], [0x08ce, 0x7310],
];
/// The anchors of these.
#[rustfmt::skip]
const IN_THREE_ANCHORS: [[u8; 2]; 64] = [
    [3, 15], [3, 8], [15, 8], [15, 3], [8, 15], [3, 15], [15, 3], [15, 8],
    [8, 15], [8, 15], [6, 15], [6, 15], [6, 15], [5, 15], [3, 15], [3, 8],
    [3, 15], [3, 8], [8, 15], [15, 3], [3, 15], [3, 8], [6, 15], [10, 8],
    [5, 3], [8, 15], [8, 6], [6, 10], [8, 15], [5, 15], [15, 10], [15, 8],
    [8, 15], [15, 3], [3, 15], [5, 10], [6, 10], [10, 8], [8, 9], [15, 10],
    [15, 6], [3, 15], [15, 8], [5, 15], [15, 3], [15, 6], [15, 6], [15, 8],
    [3, 15], [15, 3], [5, 15], [5, 15], [5, 15], [8, 15], [5, 15], [10, 15],
    [5, 15], [10, 15], [8, 15], [13, 15], [15, 3], [12, 15], [3, 15], [3, 8],
];

/// The texels of a subset of a partition of `subsets`, 1 to 3.
pub(crate) const fn subset(subsets: usize, partition: usize, which: usize) -> u16 {
    match (subsets, which) {
        (1, _) => !0,
        (2, 0) => !IN_TWO[partition],
        (2, _) => IN_TWO[partition],
        (_, 0) => !(IN_THREE[partition][0] | IN_THREE[partition][1]),
        _ => IN_THREE[partition][which - 1],
    }
}
/// The anchor of a subset.
pub(crate) const fn anchor(subsets: usize, partition: usize, which: usize) -> u8 {
    match (subsets, which) {
        (_, 0) => 0,
        (2, _) => IN_TWO_ANCHORS[partition],
        _ => IN_THREE_ANCHORS[partition][which - 1],
    }
}

/// What an index of 2, 3 or 4 bits is worth, of 64: a texel is `((64 - weight) * first + weight * last + 32) >> 6`.
pub(crate) static WEIGHTS: [[u8; 16]; 3] = [
    [0, 21, 43, 64, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [0, 9, 18, 27, 37, 46, 55, 64, 0, 0, 0, 0, 0, 0, 0, 0],
    [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64],
];

/// Two endpoints of seven bits between which index 1 of two bits shows `value` exactly: every value has such a pair, no
/// more than one step apart.
pub(crate) const fn exact_endpoints(value: u8) -> [u8; 2] {
    match value {
        0..128 => [value / 2, value.div_ceil(2)],
        // (seven bits take their top bit again at the bottom: 64 is 129, and only here the first one is the larger)
        128 => [64, 63],
        _ => [(value - 1) / 2, value / 2],
    }
}
