//! What a file says about itself: its boxes, its main header and those of its tile-parts. Any file of Part 1.
//!
//! Nothing else reads headers: the fast path (`file`), the general one and the pictures that are still arriving (`early`) start from what
//! it says. For a texture that takes 0.6 us (December 2026).
//!
//! What cannot be understood is left out, and what is damaged is put right where the file says it twice (`markers`). A file of which that
//! was needed is no longer [`Codestream::is_sound`].

mod block_style;
mod boxes;
mod fields;
mod grid;
pub mod markers;
mod quantiser;
mod settings;
mod suspects;
#[cfg(test)]
mod tests;
mod tile_parts;

use crate::picture::Error::{self, Damaged, NotPart1};
use crate::picture::Full;
use fields::Fields;
use markers::{CAP, EOC, MainHeaderEnd, PPM, PPT, SIZ, SOC, SOD, Segment, is_marker, segment, word};
use std::collections::BTreeMap;
use std::ops::Range;

pub use block_style::BlockStyle;
pub use grid::{Grid, halved};
pub use quantiser::{Quantiser, Step};
pub use settings::{NO_SETTINGS, Packaging, Progression, SETTINGS, Settings, Stretch, TileSettings};
pub use suspects::{Suspect, Suspects};

/// Where SIZ is, right after SOC, and what it says of itself.
const SIZ_LENGTH: usize = 4;
pub(crate) const SIZ_BODY: usize = 6;
const SIZ_COUNT: usize = 40;
const SIZ_COMPONENTS: usize = 42;
/// Its length without the components, which take three bytes each.
const SIZ_FIXED: usize = 38;
/// From that many components on, their numbers take two bytes.
const WIDE_COMPONENTS: usize = 257;
/// Bytes of memory that the headers of a file may take when the caller says nothing: those of 695 textures took 2 KB at most (December
/// 2026).
const MEMORY: usize = 64 << 20;

/// The headers of a codestream, and where the packets of its tiles are.
#[derive(Default)]
pub struct Codestream {
    pub grid: Grid,
    pub main: Settings,
    /// Those that have a tile-part, by their numbers.
    pub tiles: BTreeMap<u64, Tile>,
    /// The headers agree with themselves, and nothing in them had to be put right, as far as the bytes go: these may stop too early. The
    /// fast path takes the headers at their word, and may have only a file of which that is true.
    pub is_sound: bool,
    /// Every tile-part ends where it says, and the end marker comes after the last one: nothing was cut.
    pub is_whole: bool,
    /// All that, and every tile is there, with all the tile-parts that it announces, in their order; and the end marker is the end of the
    /// file.
    pub is_exact: bool,
    /// Where the main header starts in the file.
    pub(crate) start: usize,
    /// Bytes of its segments of packed packet headers: the tile-parts have shared them out.
    packed_bytes: usize,
    /// The first tile that has packets.
    first_tile: Option<u64>,
    /// Bytes of the tile-parts that were gone through to find out where a damaged header goes on.
    pub searched_bytes: usize,
    /// Segments in the headers of the tile-parts, and the bytes of memory that they take.
    pub own_segments: (usize, usize),
    /// Bytes of memory that all this takes, at most.
    pub held: usize,
    /// Those of the main header, among them.
    main_held: usize,
}

/// A tile, all its parts together.
#[derive(Default, Clone)]
pub struct Tile {
    /// The settings of its own headers: most tiles have none, and there may be 65535 of them.
    settings: Option<Box<Settings>>,
    pub parts: Vec<TilePart>,
    /// How many parts it says it has: 0 as long as it says nothing.
    announced: u8,
    /// One of its parts did not go on with the others: what is found after that is of no use.
    is_closed: bool,
    /// The headers of its packets are in those of the file (PPM, PPT), not before the packets.
    pub has_packed_headers: bool,
}

impl Tile {
    /// Whether the settings of the main header are all that it has.
    pub fn is_plain(&self) -> bool {
        self.settings.is_none()
    }

    /// Whether no byte of the file is about its packets.
    pub fn is_silent(&self) -> bool {
        self.parts.iter().all(|part| part.body.is_empty() && part.headers.is_empty())
    }

    /// Where the packets of its first part are in the file.
    pub fn first_body(&self) -> Range<usize> {
        self.parts.first().map_or(0..0, |part| part.body.clone())
    }
}

#[derive(Clone)]
pub struct TilePart {
    number: u8,
    /// Where its packets are in the file.
    pub body: Range<usize>,
    /// Their headers, when these are packed.
    pub headers: Vec<u8>,
}

impl Codestream {
    /// Reads every header of a file.
    pub fn read(file: &[u8]) -> Result<Codestream, Error> {
        Codestream::read_within(file, MEMORY)
    }

    /// The same with `memory` bytes at most: [`Error::TooLarge`] past them. A byte of a header may take sixteen, and the settings of a
    /// tile-part 640 more.
    pub fn read_within(file: &[u8], memory: usize) -> Result<Codestream, Error> {
        let (place, box_is_right) = boxes::codestream(file)?;
        let start = place.start;
        let bytes = &file[place];
        let MainHeader {
            mut stream,
            end,
            packed_headers,
        } = Codestream::main_header(bytes, start, memory)?;
        stream.is_sound &= box_is_right;
        let ends_well = tile_parts::read(bytes, end, packed_headers.as_deref().map(Fields), &mut stream, memory)?;
        let mut tiles = stream.tiles.iter();
        stream.first_tile = tiles.find(|(_, tile)| !tile.is_silent()).map(|(&number, _)| number);
        stream.is_exact = stream.is_sound && ends_well && stream.tiles.len() as u64 == stream.grid.tile_count();
        // the parts of a tile come in their order: a number that says otherwise is damaged
        stream.is_exact &= stream.tiles.values().all(|tile| {
            let in_order = tile.parts.iter().enumerate().all(|(index, part)| usize::from(part.number) == index);
            in_order && (tile.announced == 0 || usize::from(tile.announced) == tile.parts.len())
        });
        Ok(stream)
    }

    /// Reads a main header alone, which ends where a first tile-part would start: that is all that a record keeps of its file. It passes
    /// for one of a file of one tile without a packet.
    pub fn read_main_header(bytes: &[u8]) -> Result<Codestream, Error> {
        if word(bytes, 0) != Some(SOC) || word(bytes, 2) != Some(SIZ) {
            return Err(Damaged("no main header"));
        }
        let mut stream = Codestream::main_header(bytes, 0, MEMORY)?.stream;
        stream.tiles.insert(0, Tile::default());
        Ok(stream)
    }

    /// Takes the main header of `file`, which has the same tile-parts as the file that was read, if it holds no more than `memory` bytes.
    /// False, and nothing changes, when they are to be read again, for they do not mean the same with these headers. A file that was not
    /// sound stays so: what was wrong may have been in its tile-parts.
    pub fn change_main_header(&mut self, file: &[u8], memory: usize) -> Result<bool, Error> {
        let (place, box_is_right) = boxes::codestream(file)?;
        let start = place.start;
        let other = Codestream::main_header(&file[place], start, memory)?.stream;
        let has_wide_numbers = |stream: &Codestream| stream.grid.components.len() >= WIDE_COMPONENTS;
        let is_alike = other.start == self.start
            && other.grid.tile_count() == self.grid.tile_count()
            && other.packed_bytes == self.packed_bytes
            && has_wide_numbers(&other) == has_wide_numbers(self);
        if is_alike {
            (self.grid, self.main) = (other.grid, other.main);
            self.is_sound &= box_is_right && other.is_sound;
            self.is_exact &= self.is_sound;
            self.held = self.held - self.main_held + other.held;
            self.main_held = other.held;
        }
        Ok(is_alike)
    }

    /// The main header of a codestream that starts at byte `start` of its file.
    fn main_header(bytes: &[u8], start: usize, memory: usize) -> Result<MainHeader, Error> {
        const CUT: Error = Damaged("the main header is cut");

        // SIZ says three times how many components there are: with its length, with their number, and with the marker after them
        let length = usize::from(word(bytes, SIZ_LENGTH).ok_or(CUT)?);
        let stated = usize::from(word(bytes, SIZ_COUNT).ok_or(CUT)?);
        let by_length = length.saturating_sub(SIZ_FIXED) / 3;
        let after = |count: usize| SIZ_COMPONENTS + 3 * count;
        let length_is_right = is_marker(bytes, SIZ_LENGTH + length) && length == SIZ_FIXED + 3 * by_length;
        let count = if length_is_right || !is_marker(bytes, after(stated)) {
            by_length
        } else {
            stated
        };
        let picture = bytes.get(SIZ_BODY..after(count)).ok_or(CUT)?;
        let mut held = 0;
        hold(&mut held, Grid::memory(count), memory)?;
        let grid = Grid::read(picture, count)?;
        let mut is_sound = length == SIZ_FIXED + 3 * stated;

        // A file of another part says so in its profile, or with the marker of its capabilities. Only then is it no damage when something
        // cannot be understood.
        let mut is_other_part = word(bytes, SIZ_BODY).is_some_and(|profile| profile & 0xC000 != 0);
        let mut main = Settings::default();
        // the packet headers of all the tile-parts, in numbered pieces
        let mut packed: Vec<(u8, &[u8])> = vec![];
        let (mut at, mut end) = (after(count), MainHeaderEnd::default());
        // the first tile-part ends the header, even when its own is cut
        while !end.is_at(bytes, at) {
            let segment = segment(bytes, at).ok_or(CUT)?;
            is_sound &= segment.is_sound;
            hold(&mut held, segment_memory(&segment), memory)?;
            match segment.marker {
                PPM => packed.push(numbered(segment.body).ok_or(Damaged("the packed packet headers"))?),
                CAP => is_other_part = true,
                0xFF70..=0xFF7F if is_other_part => return Err(NotPart1("an extended marker")),
                // no tile-part came yet: a damaged marker looks like that
                SOD | EOC => is_sound = false,
                marker => {
                    let taken = main.take(marker, segment.body, count);
                    is_sound &= taken.map_err(|error| if is_other_part { NotPart1("a setting") } else { error })?;
                }
            }
            at = segment.next;
        }
        if main.packaging.is_none() {
            return Err(Damaged("no coding style"));
        }

        Ok(MainHeader {
            stream: Codestream {
                grid,
                main,
                is_sound,
                start,
                // (each piece has its number in a byte of its own)
                packed_bytes: packed.iter().map(|piece| 1 + piece.1.len()).sum(),
                held,
                main_held: held,
                ..Codestream::default()
            },
            end: at,
            packed_headers: (!packed.is_empty()).then(|| join(packed)),
        })
    }

    pub fn settings<'a>(&'a self, tile: &'a Tile) -> TileSettings<'a> {
        TileSettings {
            main: &self.main,
            own: tile.settings.as_deref().unwrap_or(&NO_SETTINGS),
        }
    }

    /// The first tile that has packets, known without a look at the others: each guess about a damaged header asks for it, and there may
    /// be thousands of empty ones before it.
    pub fn first_tile(&self) -> Option<(u64, &Tile)> {
        let number = self.first_tile?;
        Some((number, self.tiles.get(&number)?))
    }
}

/// What a main header says, and where it ends.
struct MainHeader {
    /// Without any tile.
    stream: Codestream,
    end: usize,
    /// The packet headers of all the tile-parts, when they are there.
    packed_headers: Option<Vec<u8>>,
}

/// Counts `more` bytes of memory among those that are `held`, before they are taken.
fn hold(held: &mut usize, more: usize, memory: usize) -> Result<(), Error> {
    *held = held.saturating_add(more);
    if *held > memory { Err(Full::now().into()) } else { Ok(()) }
}

/// Bytes of memory that a segment takes, at most: the shortest one of a component takes a place in a table, and a byte of a quantiser
/// becomes two numbers.
fn segment_memory(segment: &Segment) -> usize {
    let is_kept = Settings::have(segment.marker) || matches!(segment.marker, PPM | PPT);
    if is_kept { 128 + 16 * segment.body.len() } else { 0 }
}

/// A piece of packed packet headers, and its number.
fn numbered(segment: &[u8]) -> Option<(u8, &[u8])> {
    segment.split_first().map(|(&number, headers)| (number, headers))
}

/// The pieces in the order of their numbers, together.
fn join(mut pieces: Vec<(u8, &[u8])>) -> Vec<u8> {
    pieces.sort_by_key(|piece| piece.0);
    pieces.iter().flat_map(|piece| piece.1).copied().collect()
}
