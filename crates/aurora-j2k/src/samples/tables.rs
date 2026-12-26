//! What the dense form fixes once and for all: where the samples of a group are in their tile, the usual top planes, the codes of the
//! tiles. Another table is another format: the records on the disks were made with this one ([`crate::record`] has its version).

/// The four shapes of the groups of a tile: 4 x 2 samples, 2 x 4, 8 x 1, 1 x 8.
pub const SHAPES: usize = 4;

/// Where sample `k` of group `g` of a tile is, `8 * row + column`, at `8 * g + k`, for each shape. The orders are those that give the rows
/// of the tile for the fewest instructions, with one group a register, or groups `g` and `g + 4`. Each way has them in its moves: this is
/// what the tests hold them to.
#[cfg(test)]
pub static PLACE: [[u8; 64]; SHAPES] = {
    let mut table = [[0; 64]; SHAPES];
    let mut i = 0;
    while i < 64 {
        let (g2, g1, g0) = (i >> 5 & 1, i >> 4 & 1, i >> 3 & 1);
        let (k2, k1, k0) = (i >> 2 & 1, i >> 1 & 1, i & 1);
        // the bits of the row, then those of the column, the highest ones first
        let bits = [
            [g2, g1, k2, g0, k1, k0],
            [g2, k2, k1, g1, g0, k0],
            [g2, g1, g0, k2, k1, k0],
            [k0, k2, k1, g2, g1, g0],
        ];
        let mut shape = 0;
        while shape < SHAPES {
            let mut bit = 0;
            while bit < 6 {
                table[shape][i] = table[shape][i] << 1 | bits[shape][bit] as u8;
                bit += 1;
            }
            shape += 1;
        }
        i += 1;
    }
    table
};

/// The top planes that a group of each shape has most often: bit `k` for sample `k`. One sample alone, then two neighbours for most of
/// them. Counted in December 2026 over 530 textures: 59 % of the groups that hold something. Their order is the one that two lookups
/// of 4 bits find them by.
pub static USUAL: [[u8; 16]; SHAPES] = [
    [12, 32, 4, 48, 1, 3, 192, 128, 136, 17, 34, 2, 64, 16, 68, 8],
    [12, 32, 4, 48, 1, 3, 192, 128, 10, 5, 80, 2, 64, 16, 160, 8],
    [192, 1, 48, 255, 16, 2, 12, 32, 4, 3, 24, 128, 96, 6, 8, 64],
    [5, 1, 160, 255, 16, 2, 10, 32, 4, 40, 66, 128, 20, 80, 8, 64],
];

/// For each largest width of the tile before, 0 to 15: the bits of the escape, then those of the code of each (largest width, span) at
/// `4 * width + span - 1`, 0 for those that take the escape. Learnt from the same textures: 2.8 bits a tile, 0.1 more than their entropy.
const LENGTHS: [(u8, [u8; 64]); 16] = [
    (6, *b"1250636006600060000000000000000000000000000000000000000000000000"),
    (6, *b"0000100042006400065000600060006000000000000000000000000000000000"),
    (6, *b"0000300031004300066000600000000000000000000000000000000000000000"),
    (6, *b"0000400033002200545006600060000000000000000000000000000000000000"),
    (6, *b"0000600065003300234053500660006000000000000000000000000000000000"),
    (6, *b"0000600065006500345032305450066000000000000000000000000000000000"),
    (6, *b"0000600006006600666034503230645006660000000000000000000000000000"),
    (6, *b"0000600006006600666066504440323064560000000000000000000000000000"),
    (6, *b"0000600006000600066066606650343043330666000000000000000000000000"),
    (5, *b"0000600006000600006006600650664054444333065500000000000000000000"),
    (6, *b"0000600006000600006000600660065006656444333366660000000000000000"),
    (5, *b"0000000000000000000000600060006006660665554423436666000000000000"),
    (6, *b"0000000000000000000000000060000000000006606656651344566000000000"),
    (6, *b"0000000000000000000000000000000000000000600060004566124600000000"),
    (6, *b"0000000000000000000000000000000000000000000066006660346022505360"),
    (6, *b"0000000000000000000000000000000000000000000000006600660044601250"),
];

/// The largest width that the first tile of a block follows.
pub const FIRST_FOLLOWS: usize = 1;

/// The longest code, without the 6 bits that follow an escape.
pub const LONGEST: usize = 6;

/// In [`SYMBOLS`]: the code is the escape, and the symbol is the 6 bits after it.
pub const ESCAPE: u16 = 1 << 15;

/// By the largest width of the tile before, then by the next [`LONGEST`] bits: the length of their code in the lowest 3 bits, and its
/// [`meaning`], which an escape has not. What a reader needs is ready in it: the lowest 6 bits together are how far the next code is,
/// behind this one and its 8 differences, and the bits above say where the codes that may follow start in this table.
pub static SYMBOLS: [[u16; 1 << LONGEST]; 16] = BOTH_WAYS.symbols;

/// The other way, by the largest width before and by symbol: the bits, and from bit 12 on how many.
pub static CODES: [[u16; 64]; 16] = BOTH_WAYS.codes;

/// What [`SYMBOLS`] says of a symbol: its span from bit 3 on, and its largest width from bit 6 on.
pub const fn meaning(symbol: usize) -> u16 {
    ((symbol % 4 + 1) << 3 | (symbol / 4) << LONGEST) as u16
}

struct BothWays {
    symbols: [[u16; 1 << LONGEST]; 16],
    codes: [[u16; 64]; 16],
}

const BOTH_WAYS: BothWays = {
    let mut tables = BothWays {
        symbols: [[0; 1 << LONGEST]; 16],
        codes: [[0; 64]; 16],
    };
    let mut before = 0;
    while before < 16 {
        let (escape, lengths) = LENGTHS[before];
        // The codes by length, then by symbol, the escape (64) last. The first bit of a code is the lowest one of the stream.
        let (mut code, mut length, mut full) = (0u32, 1, 0);
        while length <= LONGEST {
            let mut symbol = 0;
            while symbol <= 64 {
                let its_length = if symbol < 64 { lengths[symbol] - b'0' } else { escape };
                if its_length as usize == length {
                    let bits = (code.reverse_bits() >> (32 - length)) as usize;
                    let mut at = bits;
                    while at < 1 << LONGEST {
                        tables.symbols[before][at] = if symbol < 64 {
                            length as u16 | meaning(symbol)
                        } else {
                            ESCAPE | length as u16
                        };
                        full += 1;
                        at += 1 << length;
                    }
                    if symbol < 64 {
                        tables.codes[before][symbol] = (bits | length << 12) as u16;
                    }
                    code += 1;
                }
                symbol += 1;
            }
            code <<= 1;
            length += 1;
        }
        assert!(full == 1 << LONGEST, "every pattern of bits is the start of one code");
        let mut symbol = 0;
        while symbol < 64 {
            if lengths[symbol] == b'0' {
                let mut bits = 0;
                while tables.symbols[before][bits] & ESCAPE == 0 {
                    bits += 1;
                }
                tables.codes[before][symbol] = (bits | symbol << escape | (escape as usize + 6) << 12) as u16;
            }
            symbol += 1;
        }
        before += 1;
    }
    tables
};
