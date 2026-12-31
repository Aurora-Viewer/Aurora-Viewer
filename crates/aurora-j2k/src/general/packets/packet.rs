//! One packet after the other: its header, then the bytes that it brings to the blocks.

use super::bits::HeaderBits;
use super::contributions::{CutPiece, take_number};
use super::header::BandHeader;
use super::states::{BlockState, NONE, Pair};
use super::tag_tree::TagTree;
use super::told::{FAR_PRECINCT, OpenPrecinct, Position, Told};
use super::{Mode, Packets, Request};
use crate::codestream::markers::{EPH, SOP};
use crate::codestream::{BlockStyle, Packaging};
use crate::general::memory::{Full, grow, pay};
use crate::general::purse::Purse;

/// The bytes of a SOP segment: its marker, its length, and the number of the packet.
const SOP_SIZE: usize = 6;
/// What a step among the blocks of a precinct costs.
const BLOCK_STEP: u64 = 4;
/// Bytes that the header of a band has for these steps. Each one more is a step at least: a single number may be as long as the file.
const SHORT_HEADER: usize = 32;
/// What it costs to pass over a packet that was read before things were kept.
const PASSED_STEP: u64 = 1;
/// Bytes at which a noted packet header is cut when it makes no sense: the damage is not after them.
const NOTED: usize = 16;
/// Blocks of a precinct that take less memory all in a row than one by one, however few of them are ever told of.
const FEW_BLOCKS: u64 = 16;

/// Why a reading ends before the last packet.
pub enum Stop {
    /// All that was wanted is there.
    Enough,
    /// The bytes stop, or say what cannot be, or the purse is empty.
    Cut,
    /// There is not enough memory for what they say.
    Full,
}

impl From<Full> for Stop {
    fn from(_: Full) -> Stop {
        Stop::Full
    }
}

/// A precinct: its component, its resolution, and its number there.
#[derive(Clone, Copy)]
pub struct Place {
    pub component: u32,
    pub resolution: u32,
    pub precinct: u64,
}

/// What the packets are read from, and where the reading is.
pub struct Source<'a> {
    pub request: &'a Request<'a>,
    mode: Mode,
    pub packaging: Packaging,
    /// Where the tile starts on the reference grid.
    pub tile_start: (u64, u64),
    /// The packets of the tile, its parts together.
    body: &'a [u8],
    /// Added to a place in `body`, gives that in [`Packets::bytes`].
    base: usize,
    /// Their headers when these are packed.
    headers: Option<&'a [u8]>,
    purse: &'a mut Purse,
    /// Packets to pass over: those that were read before.
    pub passed: u32,
    pub now: Position,
    pub has_doubtful_sop: bool,
    /// See [`super::Outcome::first_wrong`].
    pub first_wrong: usize,
}

/// What a packet brings, as its header says.
#[derive(Default)]
struct Load {
    /// 1 + the place of its precinct among the opened ones; 0 for an empty packet.
    opened: u32,
    /// Bytes for all the blocks together.
    length: usize,
    /// Blocks that have their first contribution.
    filled: usize,
}

impl<'a> Source<'a> {
    pub(super) fn new(
        request: &'a Request,
        mode: Mode,
        packaging: Packaging,
        (body, base): (&'a [u8], usize),
        headers: Option<&'a [u8]>,
        now: Position,
        purse: &'a mut Purse,
    ) -> Self {
        let (columns, rows) = request.stream.grid.tile(request.number);
        Source {
            request,
            mode,
            packaging,
            tile_start: (columns.start, rows.start),
            body,
            base,
            headers,
            purse,
            passed: 0,
            now,
            has_doubtful_sop: false,
            first_wrong: 0,
        }
    }

    #[inline(always)]
    pub fn spend(&mut self, steps: u64) -> Result<(), Stop> {
        if self.purse.pay(steps) { Ok(()) } else { Err(Stop::Cut) }
    }

    /// Bytes of the packets and of their headers.
    pub fn byte_count(&self) -> usize {
        self.body.len() + self.headers.map_or(0, <[u8]>::len)
    }

    pub fn is_at_the_end(&self) -> bool {
        self.now.at == self.body.len() && self.headers.is_none_or(|headers| self.now.header_at == headers.len())
    }

    /// Whether the bytes of the tile stop where those of the file do: no marker comes after them.
    fn is_cut(&self) -> bool {
        let last = self.request.tile.parts.last();
        last.is_some_and(|part| part.body.end == self.request.file.len())
    }

    /// Passes over the SOP segment that may be before a packet.
    fn skip_sop(&mut self) {
        let left = &self.body[self.now.at..];
        // the file may stop behind the first byte of the marker: it is not what a later packet brings, whose header is packed elsewhere
        if left == [0xFF] && self.packaging.has_sop && self.headers.is_some() && self.is_cut() {
            self.now.at += 1;
            return;
        }
        let [high, low] = (self.now.count as u16).to_be_bytes();
        // no packet header starts like its marker, but one whose first byte is damaged may: where none is announced, the length tells
        let is_sop =
            left.starts_with(&SOP.to_be_bytes()) && (self.packaging.has_sop || left.get(2..4).is_none_or(|length| length == [0, 4]));
        // but one may well go on like the rest of it
        let looks_damaged = !is_sop && self.packaging.has_sop && left.get(2..SOP_SIZE) == Some(&[0, 4, high, low]);
        self.has_doubtful_sop |= looks_damaged;
        if is_sop || (looks_damaged && self.mode.takes_damaged_sop) {
            self.now.is_unsound |= !(self.packaging.has_sop && is_sop && left.get(2..SOP_SIZE) == Some(&[0, 4, high, low]));
            self.now.at += left.len().min(SOP_SIZE);
        }
    }

    /// Passes over the bytes of a packet, or over what is there of them.
    fn skip(&mut self, length: usize) {
        let left = self.body.len() - self.now.at;
        self.now.is_cut |= length > left;
        self.now.at += length.min(left);
    }
}

/// Whether there is a marker in the bytes of a block: 0xFF, then more than 0x8F.
fn has_marker(bytes: &[u8]) -> bool {
    let next = bytes.get(1..).unwrap_or_default();
    // no way out of the inner loop, for the compiler to take many at once
    let mut pairs = bytes[..next.len()].chunks(64).zip(next.chunks(64));
    pairs.any(|(bytes, next)| {
        let pairs = bytes.iter().zip(next);
        pairs.fold(false, |found, (&byte, &next)| found | ((byte == 0xFF) & (next > 0x8F)))
    })
}

impl Packets {
    /// Reads the packet of layer `layer` of a precinct, if it was not before.
    #[inline(always)]
    pub fn packet(&mut self, place: Place, layer: u32, source: &mut Source) -> Result<(), Stop> {
        if source.passed > 0 {
            source.passed -= 1;
            return source.spend(PASSED_STEP);
        }
        let levels = self.geometry.components[place.component as usize].levels;
        let is_needed = source.request.needs(place.component as usize, place.resolution, levels);
        if source.mode.keeps_before == Some(source.now.count) {
            self.told.position = source.now;
            let held = self.told.held();
            pay(&mut self.told.free, held)?;
            self.kept.copy_from(&self.told);
            self.kept_before = Some((place, layer));
            return Err(Stop::Cut);
        }
        self.next_packet(place, layer, is_needed, source)?;
        let now = &mut source.now;
        if is_needed {
            now.needed -= 1;
            if now.needed == 0 {
                // one odd thing is a damaged block, if all the rest makes sense down to the last packet
                let good = if now.oddities > 0 && now.is_cut { now.sane } else { now.end };
                now.verdict = Some((now.oddities == 0 && !now.is_cut, good));
            }
        } else if source.request.proves {
            now.others -= 1;
        }
        if now.is_waiting() { Ok(()) } else { Err(Stop::Enough) }
    }

    /// Reads the packet that comes next: it is that one.
    fn next_packet(&mut self, place: Place, layer: u32, is_needed: bool, source: &mut Source) -> Result<(), Stop> {
        source.skip_sop();
        let (bytes, start) = match source.headers {
            Some(headers) => (headers, source.now.header_at),
            None => (source.body, source.now.at),
        };
        if start >= bytes.len() {
            return Err(Stop::Cut);
        }
        if source.mode.notes_headers {
            grow(&mut self.headers, &mut self.told.free)?;
            self.headers.push(start..bytes.len().min(start + NOTED));
        }
        let first = self.told.contributions.end();
        if source.now.oddities == 0 {
            source.now.sane = first;
            if !source.now.is_unsound && source.now.dirty_headers == 0 {
                source.first_wrong = self.headers.len().saturating_sub(1);
            }
        }
        self.lengths.clear();
        let mut bits = HeaderBits::new(bytes, start);
        // an empty packet is a bit
        let load = if bits.bit() {
            self.header(place, layer, is_needed, &mut bits, source)?
        } else {
            Load::default()
        };
        if bits.are_over() || source.now.oddities > 1 {
            return Err(Stop::Cut);
        }
        let mut end = bits.end();
        if source.request.proves {
            // the bit that keeps a 0xFF from being the start of a marker
            let header = &bytes[start..end.min(bytes.len())];
            source.now.is_unsound |= header.windows(2).any(|pair| pair[0] == 0xFF && pair[1] > 0x7F);
            match bits.padding() {
                (count, true) => source.now.padding += count,
                (_, false) => source.now.dirty_headers += 1,
            }
            let is_wrong = source.now.oddities > 0 || source.now.is_unsound || source.now.dirty_headers > 0;
            if source.mode.is_guess && is_wrong {
                return Err(Stop::Cut);
            }
        }
        // a header that ends in 0xFF has one more byte
        if end > bytes.len() {
            return Err(Stop::Cut);
        }
        if source.mode.notes_headers
            && let Some(header) = self.headers.last_mut()
        {
            header.end = end;
        }
        source.now.count += 1;
        // only where they are announced: a piece of a block may be a lone 0xFF, and the next one start with 0x92
        if source.packaging.has_eph {
            let [high, low] = EPH.to_be_bytes();
            let mark = bytes.get(end..end + 2).unwrap_or_default();
            source.now.is_unsound |= mark != [high, low];
            // one of its two bytes may be damaged
            if mark.first() == Some(&high) || mark.get(1) == Some(&low) {
                end += 2;
            }
        }
        *(if source.headers.is_some() {
            &mut source.now.header_at
        } else {
            &mut source.now.at
        }) = end;
        self.take(place.component as usize, &load, first, source)
    }

    /// The place of a precinct among the opened ones, plus 1; it is opened if it was not yet.
    #[inline(always)]
    fn opened(&mut self, place: Place, source: &mut Source) -> Result<u32, Stop> {
        let resolution = self.geometry.resolution(place.component as usize, place.resolution);
        let before = self.geometry.components[place.component as usize].precincts_before + resolution.precincts_below;
        let slot = (before + place.precinct) as usize;
        if self.is_scattered {
            if let Some(&opened) = self.told.far_precincts.get(&slot) {
                return Ok(opened);
            }
            pay(&mut self.told.free, FAR_PRECINCT)?;
            let opened = self.open(place, slot, source)?;
            self.told.far_precincts.insert(slot, opened);
            return Ok(opened);
        }
        if self.told.precincts[slot] == 0 {
            self.told.precincts[slot] = self.open(place, slot, source)?;
        }
        Ok(self.told.precincts[slot])
    }

    /// Room for the blocks of a precinct, once one of its packets is not empty. Gives 1 + its place among the opened ones.
    fn open(&mut self, place: Place, slot: usize, source: &mut Source) -> Result<u32, Stop> {
        let resolution = self.geometry.resolution(place.component as usize, place.resolution);
        let mut precinct = OpenPrecinct {
            precinct: slot as u64,
            ..OpenPrecinct::default()
        };
        let (mut blocks, mut pairs) = (0, 0);
        for band in 0..resolution.bands().len() {
            let Some(grid) = resolution.blocks(band, place.precinct) else {
                continue;
            };
            precinct.blocks[band] = (grid.count.0 as u16, grid.count.1 as u16);
            precinct.first_pairs[band] = pairs;
            blocks += u64::from(precinct.block_count(band));
            pairs += TagTree::new(grid.count.0, grid.count.1).node_count() as u32;
        }
        let told = &mut self.told;
        if blocks > source.now.free_blocks && blocks > FEW_BLOCKS {
            precinct.chunk = NONE;
            for (number, (across, down)) in precinct.first_pairs.iter_mut().zip(precinct.blocks) {
                *number = told.sparse.add((across.into(), down.into()), &mut told.free)?;
            }
        } else {
            source.now.free_blocks = source.now.free_blocks.saturating_sub(blocks);
            source.spend(2 * blocks)?;
            let (chunk, first) = told.pairs.add(pairs as usize, &mut told.free)?;
            precinct.chunk = chunk;
            precinct.first_pairs.iter_mut().for_each(|own| *own += first);
        }
        grow(&mut told.opened, &mut told.free)?;
        told.opened.push(precinct);
        Ok(told.opened.len() as u32)
    }

    /// Reads the header of a packet that is not empty, from its second bit on. What it brings is kept when a pixel needs it.
    #[inline(always)]
    fn header(&mut self, place: Place, layer: u32, is_needed: bool, bits: &mut HeaderBits, source: &mut Source) -> Result<Load, Stop> {
        let opened = self.opened(place, source)?;
        let mut load = Load { opened, ..Load::default() };
        let precinct = self.told.opened[opened as usize - 1];
        let component = &self.geometry.components[place.component as usize];
        let resolution = self.geometry.resolution(place.component as usize, place.resolution);
        let oddities_before = source.now.oddities;
        let told = &mut self.told;
        for (index, band) in resolution.bands().iter().enumerate() {
            let blocks = (u32::from(precinct.blocks[index].0), u32::from(precinct.blocks[index].1));
            if blocks.0 == 0 {
                continue;
            }
            let loaded = bits.loaded();
            let mut header = BandHeader {
                bits,
                planes: band.planes + component.region_shift,
                style: component.style,
                layer,
                packet: told.bodies.len() as u32,
                length: &mut load.length,
                contributions: is_needed.then_some(&mut told.contributions),
                lengths: (source.request.proves && !is_needed).then_some(&mut self.lengths),
                free: &mut told.free,
                oddities: &mut source.now.oddities,
                is_guess: source.mode.is_guess,
                steps: 0,
                filled: 0,
            };
            let first = precinct.first_pairs[index];
            let read = if precinct.is_sparse() {
                told.sparse.read(first, &mut header)
            } else {
                let tree = TagTree::new(blocks.0, blocks.1);
                let pairs = told.pairs.at_mut((precinct.chunk, first), tree.node_count());
                header.read(blocks, &tree, pairs)
            };
            load.filled += header.filled;
            // Paid whatever it led to; and only now, for a step has a bit of its own, or is for one of the blocks that the bytes of the
            // tile pay for
            let steps = header.steps * BLOCK_STEP;
            let steps = steps.max((bits.loaded() - loaded).saturating_sub(SHORT_HEADER) as u64);
            source.spend(steps)?;
            if let Err(Stop::Full) = read {
                return Err(Stop::Full);
            }
            // a header that is cut says nothing odd
            if bits.are_over() {
                source.now.oddities = oddities_before;
                return Err(Stop::Cut);
            }
            if read.is_err() {
                source.now.oddities += 1;
                return Err(Stop::Cut);
            }
        }
        Ok(load)
    }

    /// Takes the bytes that a packet brings, after its header. `first`: the place of its first contribution, if it has some.
    fn take(&mut self, component: usize, load: &Load, first: u32, source: &mut Source) -> Result<(), Stop> {
        let is_kept = self.told.contributions.end() != first;
        if is_kept {
            grow(&mut self.told.bodies, &mut self.told.free)?;
            self.told.bodies.push(source.base + source.now.at);
            self.told.block_count += load.filled;
            self.told.filled_components |= 1 << component;
        }
        let left = &source.body[source.now.at..];
        if source.request.proves {
            source.spend(load.length.min(left.len()) as u64 / 16)?;
        }
        // a marker cannot be in the bytes of a block, but may seem to be where two of them meet
        if load.length > left.len() || source.request.proves && has_marker(&left[..load.length]) {
            if is_kept {
                let style = self.geometry.components[component].style;
                self.check(load.opened, style, first, source)?;
            } else {
                self.check_lengths(source)?;
            }
        }
        source.skip(load.length);
        source.now.end = self.told.contributions.end();
        Ok(())
    }

    /// Looks at the pieces of a packet one by one, whose contributions start at `first`: those that go past the end of the bytes do not
    /// count, and none of the others has a marker in it.
    #[cold]
    fn check(&mut self, opened: u32, style: BlockStyle, first: u32, source: &mut Source) -> Result<(), Stop> {
        let (body, base) = (&source.body[source.now.at..], source.base + source.now.at);
        let proves = source.request.proves;
        let (mut has_markers, mut cut_piece, mut is_cut) = (false, source.now.cut_piece, false);
        let Told {
            pairs,
            sparse,
            contributions,
            opened: precincts,
            ..
        } = &mut self.told;
        let mut check_block = |pair: &mut Pair| {
            let mut block = BlockState::of(*pair);
            if !BlockState::is_included(*pair) || block.last == NONE || block.last < first {
                return;
            }
            // Past the first piece that is cut, or in the next packets when their headers are packed, there are still those of no byte at
            // all: passes that the bytes before them were enough for
            let is_whole = |at: usize, length: usize, passes: u32| {
                if length > 0 && at + length > body.len() {
                    cut_piece = cut_piece.or(Some(CutPiece {
                        last: block.last,
                        at: base + at,
                        // (it may start after the end of the bytes)
                        length: body.len().saturating_sub(at),
                        passes,
                    }));
                    return false;
                }
                has_markers |= proves && has_marker(&body[at.min(body.len())..][..length]);
                true
            };
            if contributions.check(block.last, style, block.passes, is_whole) {
                (block.is_cut, is_cut) = (true, true);
                *pair = block.pair();
            }
        };
        let precinct = precincts[opened as usize - 1];
        for (band, &first) in precinct.first_pairs.iter().enumerate() {
            let count = precinct.block_count(band) as usize;
            if count == 0 {
                continue;
            }
            let steps = if precinct.is_sparse() {
                let (included, entries) = sparse.included_mut(first);
                included.for_each(&mut check_block);
                entries
            } else {
                let all = pairs.at_mut((precinct.chunk, first), count);
                all.iter_mut().for_each(&mut check_block);
                count
            };
            source.purse.pay(steps as u64);
        }
        source.now.cut_piece = cut_piece;
        source.now.is_unsound |= has_markers;
        if is_cut { self.stop_guess(source) } else { Ok(()) }
    }

    /// The same for a packet that no pixel needs, and of which only the lengths are there.
    #[cold]
    fn check_lengths(&mut self, source: &mut Source) -> Result<(), Stop> {
        let mut left = &source.body[source.now.at..];
        let mut lengths = &self.lengths[..];
        while !lengths.is_empty() {
            let Some((piece, after)) = left.split_at_checked(take_number(&mut lengths)) else {
                return self.stop_guess(source);
            };
            source.now.is_unsound |= has_marker(piece);
            left = after;
        }
        Ok(())
    }

    /// The bytes stop before a packet does: a guess goes no further.
    fn stop_guess(&self, source: &mut Source) -> Result<(), Stop> {
        if !source.mode.is_guess {
            return Ok(());
        }
        (source.now.at, source.now.is_cut) = (source.body.len(), true);
        Err(Stop::Cut)
    }
}
