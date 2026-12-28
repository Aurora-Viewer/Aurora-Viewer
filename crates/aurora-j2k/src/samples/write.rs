//! What the ways of writing share: what is known of the tiles of a block before anything is written, their heads, and the bits that go
//! from an end down.

#[cfg(target_arch = "x86_64")]
pub mod avx2;
#[cfg(any(target_arch = "aarch64", test))]
pub mod neon;
pub mod plain;
#[cfg(target_arch = "x86_64")]
pub mod sse41;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64", test))]
mod vectors;

use super::lanes::ONES;
use super::layout::Layout;
use super::tables::{CODES, FIRST_FOLLOWS, SHAPES};
use super::{START, TILES};
use crate::block::SIDE;

/// What is known of a tile.
#[derive(Default)]
struct Tile<Numbers> {
    numbers: Numbers,
    /// The signs of those that are not zero, those of rows 0, 1, 4 and 5 above the others, and how many they are.
    signs: u64,
    signed: u32,
    /// Its largest width, and its span.
    widest: u8,
    span: u8,
    /// A byte for each group of its shape: its width, and which one of the usual top planes it has, or bit 7.
    widths: u64,
    planes: u64,
    /// The bits of each number that are with the group, and where the group ends, from the start of the first one: from [`Heads::put`] on.
    kept: [u8; 8],
    ends: [u8; 8],
}

impl<Numbers> Tile<Numbers> {
    /// By how much each group is less wide than the widest one.
    #[inline(always)]
    fn less(&self) -> u64 {
        (u64::from(self.widest) * ONES).wrapping_sub(self.widths)
    }

    /// How many bits of each number go to the bytes of a group, and where these start.
    #[inline(always)]
    fn group(&self, group: usize) -> (u8, usize) {
        let start = if group == 0 { 0 } else { self.ends[group - 1] };
        (self.kept[group], start.into())
    }
}

/// What the head of a tile says of its groups, the first one in the lowest bits of each.
struct Head {
    /// By how much each is less wide than the widest one, `span` bits each.
    less: u64,
    /// For each that holds something, 1 if its top plane is a usual one; for each of these, which one, 4 bits.
    flags: u64,
    flagged: u32,
    planes: u64,
    usual: u32,
    /// The same flags, a byte each, for all of them.
    is_usual: u64,
}

/// Room for the bits that go down, the flags of the heads and then the signs: 4096 of these at most, and 8 bytes are written at once.
type DownRoom = [u8; SIDE * SIDE / 8 + 8];

/// Room for the heads of the tiles: 44 bits at most go up for each and 40 go down, and 8 bytes are written at once.
const HEADS: usize = 11 * TILES + 8;

/// The block at the end of `out`, up to the heads of its tiles, which it has room for: where they start. Its first two bytes come last.
fn start_block(map: u64, lists: &[u64; SHAPES], out: &mut Vec<u8>) -> usize {
    let start = out.len();
    let count = map.count_ones();
    let heads = start + START + count.div_ceil(4) as usize;
    out.resize(heads + HEADS, 0);
    let (of_map, others) = out[start + 2..].split_at_mut(START - 2);
    of_map.copy_from_slice(&map.to_le_bytes());
    // (more than there are, and zeros: the heads go over them)
    others[..TILES / 4].copy_from_slice(&Layout::shapes(lists, count));
    heads
}

/// The heads of the tiles of a block: what goes up from their start, and what goes down from their end.
struct Heads<'o, 'r> {
    up: &'o mut [u8; HEADS],
    /// The bytes that are whole there, and the bits after them, below 8.
    whole: usize,
    hold: u64,
    held: u32,
    down: Down<'r>,
    /// The largest width of the last tile.
    before: u8,
    /// The bytes of the groups of all tiles.
    groups: usize,
}

impl<'o, 'r> Heads<'o, 'r> {
    fn new(up: &'o mut [u8], room: &'r mut DownRoom) -> Self {
        Heads {
            up: up.first_chunk_mut().expect("their room was made with the block"),
            whole: 0,
            hold: 0,
            held: 0,
            down: Down::new(room),
            before: FIRST_FOLLOWS as u8,
            groups: 0,
        }
    }

    /// The next tile.
    #[inline(always)]
    fn put<Numbers>(&mut self, tile: &mut Tile<Numbers>, head: Head) {
        let symbol = 4 * usize::from(tile.widest) + usize::from(tile.span) - 1;
        let code = u32::from(CODES[usize::from(self.before % 16)][symbol % 64]);
        self.before = tile.widest;
        // 12 bits for the code at most, and 32
        self.hold |= (u64::from(code & 0xFFF) | head.less << (code >> 12)) << self.held;
        self.held += (code >> 12) + 8 * u32::from(tile.span);
        self.up[self.whole..self.whole + 8].copy_from_slice(&self.hold.to_le_bytes());
        self.whole += self.held as usize / 8;
        self.hold >>= self.held & !7;
        self.held %= 8;
        self.down
            .put(head.flagged + 4 * head.usual, head.flags << (4 * head.usual) | head.planes);
        let kept = tile.widths - head.is_usual;
        tile.kept = kept.to_le_bytes();
        tile.ends = kept.wrapping_mul(ONES).to_le_bytes();
        self.groups += usize::from(tile.ends[7]);
    }

    /// After the last tile, brings both ends together: the bytes of the heads, and those of the groups.
    ///
    /// (By value: a reference would have kept all of `self` in memory from the first tile on, for a third more time.)
    fn end(self) -> (usize, usize) {
        let count = (8 * self.whole + self.held as usize + self.down.bits()).div_ceil(8);
        let down = self.down.bytes();
        // (the last bits of both may be in one byte)
        for (to, from) in self.up[count - down.len()..count].iter_mut().zip(down) {
            *to |= from;
        }
        (count, self.groups)
    }
}

/// Where the numbers of the tiles go, and their signs.
struct Groups<'o, 'r> {
    /// From the start of the first tile on; where the next one starts.
    bytes: &'o mut [u8],
    at: usize,
    signs: Down<'r>,
}

impl<'o, 'r> Groups<'o, 'r> {
    /// What a tile is written in. It takes 120 bytes at most, but its groups start where a byte says, and up to 16 bytes are written from
    /// there on: with room for any such byte, no place has to be checked.
    const WINDOW: usize = 256 + 16;

    /// After the heads, which start at `heads` in `out` and which [`Heads::end`] says the bytes of. Makes the room of the groups.
    fn new(heads: usize, (count, groups): (usize, usize), out: &'o mut Vec<u8>, room: &'r mut DownRoom) -> Self {
        out.resize(heads + count + groups + Groups::WINDOW, 0);
        Groups {
            bytes: &mut out[heads + count..],
            at: 0,
            signs: Down::new(room),
        }
    }

    /// Where the next tile goes, after its signs. More than its own bytes: those after it are written later.
    #[inline(always)]
    fn next<Numbers>(&mut self, tile: &Tile<Numbers>) -> &mut [u8; Groups::WINDOW] {
        self.signs.put_signs(tile.signed, tile.signs);
        let at = self.at;
        self.at += usize::from(tile.ends[7]);
        self.bytes[at..].first_chunk_mut().expect("its place was made with the heads")
    }
}

/// Bits that go from the end of a room down.
struct Down<'r> {
    room: &'r mut DownRoom,
    /// Where the bytes that are whole start, and the bits before them, below 8.
    whole: usize,
    hold: u64,
    held: u32,
}

impl<'r> Down<'r> {
    fn new(room: &'r mut DownRoom) -> Self {
        let whole = room.len();
        Down {
            room,
            whole,
            hold: 0,
            held: 0,
        }
    }

    /// The next bits, 56 at most, below those that are there.
    #[inline(always)]
    fn put(&mut self, count: u32, bits: u64) {
        self.hold = self.hold << count | bits;
        self.held += count;
        let eight = self.hold << 1 << (63 - self.held);
        self.room[self.whole - 8..self.whole].copy_from_slice(&eight.to_le_bytes());
        self.whole -= self.held as usize / 8;
        self.held %= 8;
    }

    /// The signs of a tile, 64 at most.
    #[inline(always)]
    fn put_signs(&mut self, count: u32, signs: u64) {
        if count <= 56 {
            self.put(count, signs);
        } else {
            self.put(count - 32, signs >> 32);
            self.put(32, signs & 0xFFFF_FFFF);
        }
    }

    fn bits(&self) -> usize {
        8 * (self.room.len() - self.whole) + self.held as usize
    }

    fn bytes(&self) -> &[u8] {
        &self.room[self.whole - usize::from(self.held > 0)..]
    }
}
