//! What the start of a block says: where its parts are, and what its numbers may be. And where the tiles of a map are.

use super::tables::SHAPES;
use super::{AS_IS, FIRST_PASS, HALF_BITS, MOST, START, TILES};
use crate::block::{Cell, PLANES, SIDE};

/// The start of a block, once it makes sense.
pub struct Layout {
    pub form: u8,
    pub low: u32,
    pub map: u64,
    /// For each shape its tiles: bit `i` for the `i`-th one of the map.
    pub lists: [u64; SHAPES],
    /// Where the heads of the tiles start, then the groups; and the end of the block, from which the signs go down.
    pub heads: usize,
    pub groups: usize,
    pub end: usize,
    /// No group may be wider, and no number of a [`FIRST_PASS`] larger.
    pub widest: u32,
    pub largest: u16,
}

impl Layout {
    /// None: `bytes` do not start as a block of `planes` bit-planes does, or are longer than any.
    pub fn of(bytes: &[u8], planes: u8) -> Option<Layout> {
        let first = u32::from(u16::from_le_bytes(*bytes.first_chunk()?));
        let map = u64::from_le_bytes(*bytes.get(2..)?.first_chunk()?);
        let (form, low) = ((first & 3) as u8, first >> 2 & 15);
        // a sample of the block has `planes` bits and a half one: so many are left above `low`
        let planes = u32::from(planes);
        let bits = (planes + 1).checked_sub(low).filter(|_| planes <= PLANES)?;
        let (widest, largest) = match form {
            HALF_BITS => (bits.checked_sub(1)?, u16::MAX),
            // (the largest number of its width says 2^bits - 2, those above would say more)
            FIRST_PASS => (bits.checked_sub(1).filter(|widest| *widest > 0)?, 1 << (bits - 2)),
            AS_IS => (bits, u16::MAX),
            _ => return None,
        };
        let count = map.count_ones();
        let heads = START + count.div_ceil(4) as usize;
        let groups = heads + (first >> 6) as usize;
        let mut shapes = [0; TILES / 4];
        shapes[..heads - START].copy_from_slice(bytes.get(START..heads)?);
        let shapes = u128::from_le_bytes(shapes);
        let all = u64::MAX.checked_shr(64 - count).unwrap_or(0);
        let (low_bits, high_bits) = (shapes as u64 & all, (shapes >> count) as u64 & all);
        (groups <= bytes.len() && bytes.len() <= MOST).then_some(Layout {
            form,
            low,
            map,
            lists: [
                all & !low_bits & !high_bits,
                low_bits & !high_bits,
                high_bits & !low_bits,
                low_bits & high_bits,
            ],
            heads,
            groups,
            end: bytes.len(),
            widest,
            largest,
        })
    }

    /// The shapes of the tiles of `lists`, as [`Layout::of`] reads them.
    pub fn shapes(lists: &[u64; SHAPES], count: u32) -> [u8; TILES / 4] {
        let (low_bits, high_bits) = (lists[1] | lists[3], lists[2] | lists[3]);
        (u128::from(low_bits) | u128::from(high_bits) << count).to_le_bytes()
    }
}

/// The first two bytes of a block, whose heads take `heads` bytes.
pub fn first_bytes(form: u8, low: u32, heads: usize) -> [u8; 2] {
    (u16::from(form) | (low as u16) << 2 | (heads as u16) << 6).to_le_bytes()
}

/// The members of a set of 64: the tiles of a map, or those of a shape.
pub struct Members(pub u64);

impl Iterator for Members {
    type Item = usize;

    #[inline(always)]
    fn next(&mut self) -> Option<usize> {
        let first = (self.0 != 0).then(|| self.0.trailing_zeros() as usize);
        self.0 &= self.0.wrapping_sub(1);
        first
    }
}

/// The samples of a cell from the first one of a tile to the last one of the tile: its rows are [`SIDE`] apart.
pub type Rows = [i16; 7 * SIDE + 8];

/// Where the first sample of a tile is in a cell.
pub fn start_of(tile: usize) -> usize {
    tile / 8 * 8 * SIDE + tile % 8 * 8
}

/// All the bits that [`start_of`] a tile may have: with this mask the compiler sees that the tile is inside the cell, and does not look.
const STARTS: usize = (7 * 8 * SIDE) | (7 * 8);

/// The rows of the tile that starts at `start`: [`start_of`] one.
#[inline(always)]
pub fn rows(cell: &Cell, start: usize) -> &Rows {
    cell.0[start & STARTS..].first_chunk().expect("a cell has 8 x 8 tiles")
}

#[inline(always)]
pub fn rows_mut(cell: &mut Cell, start: usize) -> &mut Rows {
    cell.0[start & STARTS..].first_chunk_mut().expect("a cell has 8 x 8 tiles")
}

/// Row `row` of a tile.
#[inline(always)]
pub fn row(rows: &Rows, row: usize) -> &[i16; 8] {
    rows[row * SIDE..].first_chunk().expect("a tile has 8 rows")
}

#[inline(always)]
pub fn row_mut(rows: &mut Rows, row: usize) -> &mut [i16; 8] {
    rows[row * SIDE..].first_chunk_mut().expect("a tile has 8 rows")
}
