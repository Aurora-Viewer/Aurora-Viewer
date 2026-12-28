//! What the fast ways look up instead of computing it.

use super::tables::{SHAPES, USUAL};

/// By how many bits of each number a group has with it: how the 8 numbers are taken out of its bytes, one in each 16 bits. Up to 8 bits
/// each they are one after the other; above, their low bytes come first, and this is for what is over 8 bits.
#[cfg(target_arch = "x86_64")]
#[repr(C, align(64))]
pub struct Take {
    /// The two bytes that hold each.
    pub bytes: [[u8; 16]; 16],
    /// Times this, its highest bit is bit 15, and bit 0 is clear.
    pub up: [[u16; 8]; 16],
    /// Moved down by one to let its top bit in, then times this, it is the high half of the product.
    pub down: [[u16; 8]; 16],
    /// Then times this to be over its low byte, and where that one is.
    pub over: [[u16; 8]; 16],
    pub low: [[u8; 16]; 16],
}

#[cfg(target_arch = "x86_64")]
pub static TAKE: Take = {
    let mut take = Take {
        bytes: [[0x80; 16]; 16],
        up: [[0; 8]; 16],
        down: [[0; 8]; 16],
        over: [[1; 8]; 16],
        low: [[0x80; 16]; 16],
    };
    let mut kept = 0;
    while kept < 16 {
        let (first, bits) = if kept > 8 { (8, kept - 8) } else { (0, kept) };
        let mut k = 0;
        while k < 8 {
            let bit = k * bits;
            if bits > 0 {
                take.bytes[kept][2 * k] = (first + bit / 8) as u8;
                if first + bit / 8 < 15 {
                    take.bytes[kept][2 * k + 1] = (first + bit / 8 + 1) as u8;
                }
                take.up[kept][k] = 1 << (16 - bits - bit % 8);
            }
            take.down[kept][k] = 2 << bits;
            if kept > 8 {
                take.over[kept][k] = 256;
                take.low[kept][2 * k] = k as u8;
            }
            k += 1;
        }
        kept += 1;
    }
    take
};

/// All ones for the samples that have the top bit, by the number of the usual plane; 16: there is none.
#[repr(C, align(16))]
pub struct Tops(pub [[[u16; 8]; 17]; SHAPES]);

pub static TOPS: Tops = {
    let mut tops = Tops([[[0; 8]; 17]; SHAPES]);
    let mut i = 0;
    while i < SHAPES * 16 * 8 {
        let (shape, plane, k) = (i / 128, i / 8 % 16, i % 8);
        if USUAL[shape][plane] >> k & 1 == 1 {
            tops.0[shape][plane][k] = 0xFFFF;
        }
        i += 1;
    }
    tops
};

/// For each set of 8, which one of the set each is, from 0 on; 8 for those that are not in it.
pub static RANKS: [[u8; 8]; 256] = {
    let mut ranks = [[8; 8]; 256];
    let mut set = 0;
    while set < 256 {
        let (mut k, mut rank) = (0, 0);
        while k < 8 {
            if set >> k & 1 == 1 {
                ranks[set][k] = rank;
                rank += 1;
            }
            k += 1;
        }
        set += 1;
    }
    ranks
};

/// For each set of samples of 8 that are not zero, what brings the sign of each to the top: its bit of the signs of the set, which are in
/// the high byte of 16 bits, is bit 15 of the product. 0 for a zero.
#[cfg(target_arch = "x86_64")]
pub static SIGNS: [[u8; 8]; 256] = {
    let mut signs = [[0; 8]; 256];
    let mut i = 0;
    while i < 256 * 8 {
        let rank = RANKS[i / 8][i % 8];
        if rank < 8 {
            signs[i / 8][i % 8] = 0x80 >> rank;
        }
        i += 1;
    }
    signs
};

/// For each set of 8, the bit of each among those of the set: the lowest one for the first of them. 0 for those that are not in it.
#[cfg(any(target_arch = "aarch64", test))]
pub static BITS: [[u16; 8]; 256] = {
    let mut bits = [[0; 8]; 256];
    let mut i = 0;
    while i < 256 * 8 {
        let rank = RANKS[i / 8][i % 8];
        if rank < 8 {
            bits[i / 8][i % 8] = 1 << rank;
        }
        i += 1;
    }
    bits
};

/// How many are in each set of 8. (ARM processors count in their vectors only: to go there and back takes longer than this.)
#[cfg(any(target_arch = "aarch64", test))]
pub static COUNTS: [u8; 256] = {
    let mut counts = [0; 256];
    let mut set = 0;
    while set < 256 {
        counts[set] = (set as u32).count_ones() as u8;
        set += 1;
    }
    counts
};

/// The other way than [`RANKS`]: for each set of 8, where the ones of the set are, then nothing.
pub static TO_FRONT: [[u8; 8]; 256] = {
    let mut places = [[0x80; 8]; 256];
    let mut i = 0;
    while i < 256 * 8 {
        let rank = RANKS[i / 8][i % 8];
        if rank < 8 {
            places[i / 8][rank as usize] = (i % 8) as u8;
        }
        i += 1;
    }
    places
};

/// By how many bits, 8 at most, each of 8 numbers has: what brings them side by side.
#[cfg(target_arch = "x86_64")]
#[repr(C, align(16))]
pub struct Pack {
    /// These bits, in 16.
    pub keep: [u16; 8],
    /// Two numbers: the second one times 2^bits.
    pub two: [u16; 8],
    /// The second two, from the 32 bits above the first ones: times 2^(2 * bits).
    pub four: [u64; 2],
    /// The second four, in the high half, go `4 * bits` further than the first ones: times 16 where that is not a number of bytes, then
    /// these bytes.
    pub half: [u64; 2],
    pub bytes: [u8; 16],
}

#[cfg(target_arch = "x86_64")]
pub static PACK: [Pack; 16] = {
    let mut pack = [const {
        Pack {
            keep: [0; 8],
            two: [0; 8],
            four: [0; 2],
            half: [0; 2],
            bytes: [0x80; 16],
        }
    }; 16];
    let mut bits = 0;
    while bits <= 8 {
        let mut k = 0;
        while k < 8 {
            pack[bits].keep[k] = (1 << bits) - 1;
            pack[bits].two[k] = if k % 2 == 0 { 1 } else { 1 << bits };
            if bits / 2 + k < 8 {
                pack[bits].bytes[bits / 2 + k] = (8 + k) as u8;
            }
            k += 1;
        }
        pack[bits].four = [1 << (2 * bits); 2];
        pack[bits].half = [1, if bits % 2 == 1 { 16 } else { 1 }];
        bits += 1;
    }
    pack
};

/// Which one of the usual planes of its shape a plane is: `BY_LOW` of its low 4 bits `^ BY_HIGH` of its high ones, for shapes 0 and 1, then
/// for shapes 2 and 3. (32 of them at once for one instruction each, where a table of 256 would be read plane by plane.) Of a plane that is
/// not usual it says anything: the usual one of that number is another one.
pub static BY_LOW: [[u8; 16]; 2] = [
    [0, 4, 11, 5, 2, 9, 0, 0, 15, 0, 8, 0, 0, 0, 0, 0],
    [0, 1, 5, 9, 8, 0, 13, 0, 14, 0, 6, 0, 6, 0, 0, 0],
];
pub static BY_HIGH: [[u8; 16]; 2] = [
    [0, 13, 1, 3, 12, 10, 0, 0, 7, 0, 14, 0, 6, 0, 0, 0],
    [0, 4, 7, 2, 15, 13, 12, 0, 11, 0, 2, 0, 0, 0, 0, 3],
];
const _: () = {
    let mut i = 0;
    while i < 16 * SHAPES {
        let (plane, pair) = (USUAL[i / 16][i % 16] as usize, i / 32);
        assert!((BY_LOW[pair][plane % 16] ^ BY_HIGH[pair][plane / 16]) as usize == i % 16);
        i += 1;
    }
};
