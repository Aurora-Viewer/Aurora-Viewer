//! The words of a block under way (`tile`): one array for each notion of the standard, one more for each bit-plane, all in one memory.

use super::tile::{ACROSS, BOTTOM_LINE, FIRST_COLUMN, LAST_COLUMN, TOP_LINE, around, columns, whole_columns};
use std::ops::Range;

/// Arrays beside those of the planes.
const NOTIONS: usize = 5;
/// Tiles of a stripe that a pass looks at together.
pub const GROUP: usize = 8;

/// The samples of a block of any shape, 4096 at most.
#[derive(Default)]
pub struct Samples {
    /// The arrays, one after the other. In each, a line for the stripe above the first one, one for each stripe, and one for the stripe
    /// below the last one. A line begins with a word that is no tile: what goes past the sides of the block is written there, and nobody
    /// reads it.
    words: Vec<u64>,
    /// Words in an array, and in a line.
    size: usize,
    line: usize,
    width: usize,
    height: usize,
    /// What a stripe sees of the one below: nothing when it is causal, else everything.
    below: u64,
}

/// The arrays, for the length of a pass. They have the same length, which the compiler sees: one check of an index is one for all.
pub struct Words<'a> {
    /// The samples that are significant, and those that are negative.
    pub significant: &'a mut [u64],
    pub negative: &'a mut [u64],
    /// Those that the significance pass of the plane has visited: the clean-up forgets them.
    pub visited: &'a mut [u64],
    /// Those that were refined at least once.
    pub refined: &'a mut [u64],
    /// Those that the block has.
    pub valid: &'a [u64],
    /// Their bits in the plane.
    pub plane: &'a mut [u64],
    line: usize,
    below: u64,
}

/// A tile: its place in an array, its first row and its first column, and how many it has of each.
#[derive(Clone, Copy)]
pub struct Tile {
    pub place: usize,
    pub row: usize,
    pub column: usize,
    pub rows: usize,
    pub columns: usize,
}

/// Up to [`GROUP`] tiles of a stripe, side by side.
#[derive(Clone, Copy)]
pub struct Group {
    /// The place of the first one in an array.
    pub first: usize,
    pub tiles: usize,
}

/// What a group has left for its clean-up, tile by tile, and an empty tile past the last one.
#[derive(Default)]
pub struct Left {
    /// A bit for each sample to code; but a single one, that of its first row, for a column that is told as a whole (D.3.4): four samples
    /// that are not significant, nor any of their neighbours.
    pub items: [u64; GROUP + 1],
    /// The bits of these columns alone.
    pub whole: [u64; GROUP + 1],
}

/// Words in an array for a block of that shape, and in a line of it.
fn size_of_array(width: usize, height: usize) -> (usize, usize) {
    let line = width.div_ceil(8) + 1;
    (line * (height.div_ceil(4) + 2), line)
}

impl Samples {
    /// Bytes that a block of that shape takes with so many planes, at most: the list doubles, and what was in it is copied.
    pub fn memory(width: usize, height: usize, planes: usize) -> usize {
        3 * (NOTIONS + planes) * size_of_array(width, height).0 * size_of::<u64>()
    }

    /// Ready for the first plane of a block. Only what a block of that shape uses is cleared: a small one has little else to do.
    pub fn open(&mut self, width: usize, height: usize, is_causal: bool) {
        self.below = if is_causal { 0 } else { !0 };
        if (self.width, self.height) != (width, height) {
            (self.width, self.height) = (width, height);
            (self.size, self.line) = size_of_array(width, height);
            self.words.clear();
            self.words.resize(NOTIONS * self.size, 0);
            for stripe in 0..height.div_ceil(4) {
                let rows = (1 << (height - 4 * stripe).min(4)) - 1;
                for tile in 0..width.div_ceil(8) {
                    // (the array of `valid` is the first one)
                    self.words[(stripe + 1) * self.line + 1 + tile] = columns(rows << 1, (width - 8 * tile).min(8) as u32);
                }
            }
        } else {
            self.words.truncate(NOTIONS * self.size);
            self.words[self.size..].fill(0);
        }
    }

    /// Room for `count` more planes, where nothing is known yet.
    #[inline]
    pub fn add_planes(&mut self, count: usize) {
        self.words.resize(self.words.len() + count * self.size, 0);
    }

    /// Whether it has a single tile in each stripe.
    pub fn is_narrow(&self) -> bool {
        self.width <= 8
    }

    pub fn stripes(&self) -> usize {
        self.height.div_ceil(4)
    }

    /// The arrays, and that of the last plane.
    #[inline(always)]
    pub fn words(&mut self) -> Words<'_> {
        self.words_of(self.words.len() / self.size - NOTIONS - 1)
    }

    /// The arrays, and that of the plane of number `plane`.
    #[inline(always)]
    pub fn words_of(&mut self, plane: usize) -> Words<'_> {
        let size = self.size;
        let (valid, rest) = self.words.split_at_mut(size);
        let (significant, rest) = rest.split_at_mut(size);
        let (negative, rest) = rest.split_at_mut(size);
        let (visited, rest) = rest.split_at_mut(size);
        let (refined, rest) = rest.split_at_mut(size);
        Words {
            significant,
            negative,
            visited,
            refined,
            valid,
            plane: &mut rest[plane * size..][..size],
            line: self.line,
            below: self.below,
        }
    }

    /// The places of its tiles in an array.
    fn places(&self) -> impl Iterator<Item = usize> + use<> {
        self.groups().flat_map(|group| group.first..group.first + group.tiles)
    }

    /// How many samples are significant.
    pub fn count_significant(&mut self) -> u32 {
        let places = self.places();
        let words = self.words();
        places.map(|i| (words.significant[i] & words.valid[i]).count_ones()).sum()
    }

    /// A significance pass on the last plane that has made nothing significant.
    pub fn visit_neighbours(&mut self) {
        let places = self.places();
        let mut words = self.words();
        for i in places {
            let significant = words.bring_borders(i);
            words.visited[i] = around(significant) & !significant & words.valid[i];
        }
    }

    /// What a clean-up does after it, whatever it decides.
    pub fn forget_visited(&mut self) {
        self.words().visited.fill(0);
    }

    /// A refinement pass on the last plane whose decisions are all ones.
    pub fn refine_with_ones(&mut self) {
        let places = self.places();
        let words = self.words();
        for i in places {
            words.plane[i] |= words.significant[i] & words.valid[i];
        }
    }

    /// Each tile of the block, with the samples that it has.
    #[inline(always)]
    pub fn tiles(&self) -> impl Iterator<Item = Tile> + use<> {
        let (width, height, line) = (self.width, self.height, self.line);
        (0..height).step_by(4).flat_map(move |row| {
            (0..width).step_by(8).map(move |column| Tile {
                place: (row / 4 + 1) * line + 1 + column / 8,
                row,
                column,
                rows: (height - row).min(4),
                columns: (width - column).min(8),
            })
        })
    }

    /// Its word in each of some planes, the first one decoded being number 0.
    #[inline(always)]
    pub fn in_planes(&self, place: usize, planes: Range<usize>) -> impl Iterator<Item = u64> {
        let words = &self.words[(NOTIONS + planes.start) * self.size..][..planes.len() * self.size];
        words.chunks_exact(self.size).map(move |plane| plane[place])
    }

    /// Its samples that have a bit in one of these planes.
    #[inline(always)]
    pub fn any(&self, place: usize, planes: Range<usize>) -> u64 {
        let mut any = 0;
        for word in self.in_planes(place, planes) {
            any |= word;
        }
        any
    }

    /// Its samples that are negative, and those that the last significance pass has visited, if no clean-up came after it.
    #[inline(always)]
    pub fn negative_and_visited(&self, place: usize) -> (u64, u64) {
        (self.words[2 * self.size + place], self.words[3 * self.size + place])
    }

    /// The groups of the block, in the order of the scan.
    #[inline(always)]
    pub fn groups(&self) -> Groups {
        Groups {
            next: self.line + 1,
            line_end: 2 * self.line,
            end: self.size - self.line,
            line: self.line,
        }
    }
}

/// See [`Samples::groups`].
pub struct Groups {
    /// The first tile of the next one.
    next: usize,
    /// Where the line that it is in ends, and where the last one does.
    line_end: usize,
    end: usize,
    line: usize,
}

impl Iterator for Groups {
    type Item = Group;
    #[inline(always)]
    fn next(&mut self) -> Option<Group> {
        if self.line_end > self.end {
            return None;
        }
        let group = Group {
            first: self.next,
            tiles: (self.line_end - self.next).min(GROUP),
        };
        self.next += GROUP;
        if self.next >= self.line_end {
            self.next = self.line_end + 1;
            self.line_end += self.line;
        }
        Some(group)
    }
}

impl Words<'_> {
    /// The word of a tile in `array` with the rows above and below it.
    #[inline(always)]
    fn with_borders(&self, array: &[u64], i: usize) -> u64 {
        array[i] | (array[i - self.line] & BOTTOM_LINE) >> 4 | (array[i + self.line] & TOP_LINE & self.below) << 4
    }

    /// Brings the borders of a tile up to date with the stripes above and below. (Those beside it are kept as samples appear.)
    #[inline(always)]
    pub fn bring_borders(&mut self, i: usize) -> u64 {
        self.negative[i] = self.with_borders(self.negative, i);
        let significant = self.with_borders(self.significant, i);
        self.significant[i] = significant;
        significant
    }

    /// The tiles of a group where a sample that is not significant has a significant neighbour, a bit each. Their borders are brought up to
    /// date.
    #[inline(always)]
    pub fn near(&mut self, group: Group) -> u32 {
        let mut tiles = 0;
        for tile in 0..group.tiles {
            let i = group.first + tile;
            let significant = self.bring_borders(i);
            let near = around(significant) & !significant & self.valid[i];
            tiles |= u32::from(near != 0) << tile;
        }
        tiles
    }

    /// The tiles of a group that have something left for the clean-up, and what. Their borders are brought up to date, and the samples
    /// visited are forgotten.
    #[inline(always)]
    pub fn left(&mut self, group: Group, left: &mut Left) -> u32 {
        let mut tiles = 0;
        for tile in 0..group.tiles {
            let i = group.first + tile;
            let significant = self.bring_borders(i);
            let samples = self.valid[i] & !significant & !self.visited[i];
            self.visited[i] = 0;
            let whole = whole_columns(significant, self.valid[i]);
            let items = samples & !(whole * 15) | whole;
            (left.items[tile], left.whole[tile]) = (items, whole);
            tiles |= u32::from(items != 0) << tile;
        }
        (left.items[group.tiles], left.whole[group.tiles]) = (0, 0);
        tiles
    }

    /// The significant samples of a tile with the rows above and below it, and those that a refinement pass has to refine: significant
    /// before the plane began.
    #[inline(always)]
    pub fn to_refine(&self, i: usize) -> (u64, u64) {
        let significant = self.with_borders(self.significant, i);
        (significant, significant & self.valid[i] & !self.visited[i])
    }

    /// The samples of a tile that are significant, and those that are negative.
    #[inline(always)]
    pub fn tile(&self, i: usize) -> (u64, u64) {
        (self.significant[i], self.negative[i])
    }

    /// A clean-up makes `sample` significant in a tile, whose words become these.
    #[inline(always)]
    pub fn appear(&mut self, i: usize, sample: u64, significant: u64, negative: u64) {
        self.plane[i] |= sample;
        self.put_back(i, significant, negative);
    }

    /// Samples have appeared in a tile: its words, and its outer columns in the borders of the tiles beside it.
    #[inline(always)]
    pub fn put_back(&mut self, i: usize, significant: u64, negative: u64) {
        for (array, word) in [(&mut *self.significant, significant), (&mut *self.negative, negative)] {
            array[i] = word;
            array[i + 1] |= (word & LAST_COLUMN) >> ACROSS;
            array[i - 1] |= (word & FIRST_COLUMN) << ACROSS;
        }
    }
}
