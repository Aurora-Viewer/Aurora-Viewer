//! The tile-parts: their headers, and where their packets are.

use super::fields::Fields;
use super::markers::{EOC, PPT, SOD, SOT, SOT_LENGTH, SOT_SIZE, Search};
use super::markers::{is_bare, is_known, is_tile_part, leads_to_marker, segment, without_eoc, word};
use super::settings::Settings;
use super::{Codestream, Tile, TilePart, hold, join, numbered, segment_memory};
use crate::picture::Error;

/// Bytes that the settings of a tile-part take beyond those of their segments: a table has room for eleven components from the first on.
const OWN_SETTINGS: usize = 640;

/// A SOT segment.
pub struct Start {
    tile: u64,
    /// Bytes from its marker to the end of the packets; 0: they go on to the end of the codestream.
    pub length: usize,
    number: u8,
    announced: u8,
}

impl Start {
    pub fn read(bytes: &[u8], at: usize) -> Option<Start> {
        let mut fields = Fields(bytes.get(at + 4..at + SOT_SIZE)?);
        Some(Start {
            tile: fields.u16().ok()?.into(),
            length: fields.u32().ok()? as usize,
            number: fields.u8().ok()?,
            announced: fields.u8().ok()?,
        })
    }
}

/// The rest of the header of a tile-part.
struct Header {
    /// `None` when it says nothing.
    settings: Option<Settings>,
    /// Packet headers that it has, if any.
    packed: Option<Vec<u8>>,
    /// Where the packets start; where the next marker is, or the end of the bytes, if they never do.
    end: usize,
    has_packets: bool,
}

/// Which tile a part is of.
struct Numbering {
    tiles: u64,
    last: u64,
    /// The first tile that had no part yet, the last time that this was asked.
    vacant: u64,
}

impl Numbering {
    /// Whether a part that is not where one should be goes on with those that were read: it is the first one of a tile, or the next one.
    /// Once a tile has got another one, it has none any more: either one is lost, and its packets are out of step, or these parts are what
    /// is left there of another file.
    fn goes_on(&self, start: &Start, stream: &mut Codestream) -> bool {
        let Some(tile) = stream.tiles.get_mut(&start.tile) else {
            return start.tile < self.tiles && start.number == 0;
        };
        // (0: it does not say how many there are)
        let agrees = start.announced == 0 || tile.announced == 0 || start.announced == tile.announced;
        let has_room = tile.announced == 0 || start.number < tile.announced;
        tile.is_closed |= !(agrees && has_room && usize::from(start.number) == tile.parts.len());
        !tile.is_closed
    }

    /// The first part from `at` on that does.
    fn next(&self, bytes: &[u8], mut at: usize, search: &mut Search, stream: &mut Codestream) -> Option<usize> {
        loop {
            at = search.tile_part(bytes, at);
            if self.goes_on(&Start::read(bytes, at)?, stream) {
                return Some(at);
            }
            at += SOT_SIZE;
        }
    }

    /// The number that a part gives, unless there is no such tile: then a first part starts the first tile that has none, and another one
    /// goes on with the tile before it.
    fn tile(&mut self, start: &Start, stream: &Codestream) -> u64 {
        if start.tile < self.tiles {
            self.last = start.tile;
        } else if start.number == 0 {
            while stream.tiles.contains_key(&self.vacant) {
                self.vacant += 1;
            }
            if self.vacant < self.tiles {
                self.last = self.vacant;
            }
        }
        self.last
    }
}

/// Reads the tile-parts of `bytes`, from `at` on, into `stream`, which gets to know whether they are sound and whole. `packed`: the packet
/// headers of all the tile-parts, when the main header has them. True when each part ends where it says, up to an end marker that is the
/// end of the bytes. [`Error::TooLarge`] when the headers take more than `memory` bytes.
pub fn read(bytes: &[u8], mut at: usize, mut packed: Option<Fields>, stream: &mut Codestream, memory: usize) -> Result<bool, Error> {
    let components = stream.grid.components.len();
    let mut search = Search::default();
    let mut numbering = Numbering {
        tiles: stream.grid.tile_count(),
        last: 0,
        vacant: 0,
    };
    // each part until now starts where the one before it ends
    let mut is_whole = true;
    loop {
        stream.searched_bytes = search.bytes;
        if !is_tile_part(bytes, at) {
            let is_end = word(bytes, at) == Some(EOC);
            stream.is_whole = is_whole && is_end;
            let is_exact = stream.is_whole && at + 2 == bytes.len();
            // What follows the end marker is not of this codestream, even where it looks like it: a memory that served before may hold the
            // end of another file. Unless a tile is missing: then a damaged byte may have made that marker out of the start of one.
            if is_end && stream.tiles.len() as u64 == numbering.tiles {
                return Ok(is_exact);
            }
            let next = numbering.next(bytes, at, &mut search, stream);
            stream.searched_bytes = search.bytes;
            let Some(next) = next else { return Ok(is_exact) };
            (at, is_whole, stream.is_sound) = (next, false, false);
        }
        let Some(start) = Start::read(bytes, at) else { return Ok(false) };
        if !is_whole && !numbering.goes_on(&start, stream) {
            at = numbering.next(bytes, at + SOT_SIZE, &mut search, stream).unwrap_or(bytes.len());
            continue;
        }
        let number = numbering.tile(&start, stream);
        stream.is_sound &= number == start.tile;
        let mut header = header(bytes, at + SOT_SIZE, components, &mut search, stream, memory)?;
        let has_packed_headers = packed.is_some() || header.packed.is_some();
        let mut headers = header.packed.take().unwrap_or_default();
        if let Some(packed) = &mut packed {
            // those of each part come after their length
            let length = packed.u32().unwrap_or(0);
            headers.extend(packed.up_to(length as usize));
        }
        let is_new = !stream.tiles.contains_key(&number);
        // (a node of the table may be half empty; and a list that has just doubled is there once more, until its half is copied)
        let own = if is_new { 2 * size_of::<(u64, Tile)>() } else { 0 };
        hold(&mut stream.held, own + 3 * size_of::<TilePart>() + headers.len(), memory)?;
        // a header that is cut says nothing of a tile that has no packet yet
        if !header.has_packets && is_new {
            is_whole = false;
            at = header.end;
            continue;
        }
        let tile = stream.tiles.entry(number).or_default();
        if let Some(later) = header.settings {
            match &mut tile.settings {
                Some(settings) => settings.add(later),
                none => *none = Some(Box::new(later)),
            }
        }
        tile.has_packed_headers |= has_packed_headers;
        // each part may say how many there are or not, but never two things
        stream.is_sound &= start.announced == 0 || tile.announced == 0 || start.announced == tile.announced;
        stream.is_sound &= word(bytes, at) == Some(SOT) && word(bytes, at + 2) == Some(SOT_LENGTH);
        // (a part that has not even its own number right is not believed)
        let is_next = usize::from(start.number) == tile.parts.len() && number == start.tile;
        if is_next && start.number < start.announced {
            tile.announced = tile.announced.max(start.announced);
        }

        let stated = if start.length == 0 {
            without_eoc(bytes)
        } else {
            at.saturating_add(start.length)
        };
        let ends_there = match bytes.get(stated..) {
            // nothing more, or half of the end marker
            Some([] | [0xFF]) => true,
            _ => word(bytes, stated) == Some(EOC) || is_tile_part(bytes, stated),
        };
        let end = if header.has_packets && stated >= header.end && ends_there {
            stated
        } else {
            // the bytes stop before the part does; or its length is damaged, for sure if that hides another part
            is_whole = false;
            if header.has_packets {
                let end = search.tile_part(bytes, header.end).max(header.end);
                stream.is_sound &= stated > bytes.len() && !is_tile_part(bytes, end);
                end
            } else {
                header.end
            }
        };
        // most tiles have one: a list grows by four otherwise, 65535 times
        if tile.parts.is_empty() {
            tile.parts.reserve_exact(1);
        }
        tile.parts.push(TilePart {
            number: start.number,
            body: stream.start + header.end..stream.start + end,
            headers,
        });
        at = end;
    }
}

/// The header of a tile-part of `stream` from after its SOT on. The stream is no longer sound when something of it is damaged.
fn header(
    bytes: &[u8],
    mut at: usize,
    components: usize,
    search: &mut Search,
    stream: &mut Codestream,
    memory: usize,
) -> Result<Header, Error> {
    let (mut settings, mut packed) = (None, vec![]);
    let (end, has_packets) = loop {
        let Some(marker) = word(bytes, at) else {
            break (bytes.len(), false);
        };
        // a segment that makes no sense, or the start of the packets themselves if no SOD comes any more: it is the damaged one
        let makes_sense = is_known(marker) || is_bare(marker) || leads_to_marker(bytes, at);
        if !makes_sense && !search.packets_to_come(bytes, at) {
            stream.is_sound = false;
            break (at + 2, true);
        }
        let Some(segment) = segment(bytes, at) else {
            break (bytes.len(), false);
        };
        stream.is_sound &= segment.is_sound;
        if !segment.has_right_length {
            search.bytes += segment.next - at;
        }
        hold(&mut stream.held, segment_memory(&segment), memory)?;
        match segment.marker {
            SOD => break (segment.next, true),
            SOT | EOC => {
                stream.is_sound = false;
                break (at, false);
            }
            PPT => match numbered(segment.body) {
                Some(piece) => packed.push(piece),
                None => stream.is_sound = false,
            },
            marker if Settings::have(marker) => {
                if settings.is_none() {
                    hold(&mut stream.held, OWN_SETTINGS, memory)?;
                }
                let settings = settings.get_or_insert(Settings::NONE);
                stream.is_sound &= settings.take(marker, segment.body, components) == Ok(true);
            }
            // nothing that a pixel depends on
            _ => {}
        }
        stream.own_segments.0 += 1;
        stream.own_segments.1 += segment_memory(&segment);
        at = segment.next;
    };
    // They come in any order: where the header is cut, those after one that is missing would be read in its place
    if !has_packets {
        packed.sort_by_key(|piece| piece.0);
        let in_order = |(number, piece): &(usize, &(u8, &[u8]))| usize::from(piece.0) == *number;
        packed.truncate(packed.iter().enumerate().take_while(in_order).count());
    }
    Ok(Header {
        settings,
        packed: (!packed.is_empty()).then(|| join(packed)),
        end,
        has_packets,
    })
}
