//! The packets of a tile: which blocks they tell of, and where the bytes of each block are.
//!
//! Nothing is made before a packet asks for it, and what is made is in proportion to the bytes that ask, never to what the headers
//! announce: a hundred bytes may say that they hold billions of blocks. What the packets say is kept as they say it, in a few bytes a block
//! (`states`, `contributions`), and the blocks are only listed when the picture comes to them, a row at a time. The order of the packets is
//! followed by the loops of the standard, that go from a position on the reference grid to the next one that holds something (`order`).
//!
//! The packets are also the judges of the headers (`repair`): those of a tile may be read again and again with another byte somewhere. For
//! that a reading can be kept as it was before some packet (`told`), and be taken up again from there.

mod bits;
mod contributions;
mod header;
mod order;
mod packet;
mod sparse;
mod states;
mod tag_tree;
#[cfg(test)]
mod tests;
mod told;

use super::geometry::{Band, BlockGrid, Geometry, TileComponent};
use super::memory::{self, Full};
use super::purse::Purse;
use crate::codestream::{BlockStyle, Codestream, Stretch, Tile};
use crate::picture::Error;
use contributions::{Bodies, CutPiece, Pieces};
use packet::{Place, Source, Stop};
use states::{BlockState, NONE, Pair};
use std::ops::Range;
use told::{Position, Told};

/// Components that a picture may use: those after them are read over.
pub const USED: usize = 4;

/// Which packets to read.
#[derive(Clone, Copy)]
pub struct Request<'a> {
    pub file: &'a [u8],
    pub stream: &'a Codestream,
    pub number: u64,
    pub tile: &'a Tile,
    /// How many times the picture is halved: the resolutions above it are not needed.
    pub discard: u32,
    /// Reads all the packets, for [`Outcome::is_exact`].
    pub proves: bool,
    /// Bytes that [`Packets`] may hold.
    pub memory: usize,
}

/// How a reading goes.
#[derive(Clone, Copy, Default)]
struct Mode {
    /// Takes what may be a SOP segment with a damaged marker for one.
    takes_damaged_sop: bool,
    /// Notes where the packet headers are, in [`Packets::headers`].
    notes_headers: bool,
    /// Stops at the first thing that no encoder writes.
    is_guess: bool,
    /// Keeps how things are before the packet of that number, and stops there.
    keeps_before: Option<u32>,
    /// Goes on from there.
    resumes: bool,
}

/// How a reading went.
#[derive(Clone, Copy, Default)]
pub struct Outcome {
    /// Every packet that the picture needs was read, and none says what no encoder does.
    pub is_enough: bool,
    /// And they fill the tile if they are all that it has. When they do not, some header is damaged, or the bytes were cut.
    pub fits: bool,
    /// Every packet of the tile was read, they fill it to its last byte, and nothing in them is not as an encoder makes it.
    pub is_exact: bool,
    /// They say more than the memory can hold: the reading stopped there.
    pub lacks_memory: bool,
    /// Things in the packets that no encoder writes, whether they are against the bytes or against each other.
    pub faults: u32,
    /// The bits that fill the last bytes of the packet headers: how many there are in headers where they are all zeros, as every encoder
    /// has them, and whether some header has others.
    pub padding: u32,
    pub has_dirty_padding: bool,
    /// The number of the first packet with something that no encoder writes, in it or in its pieces; else that of the last one.
    pub first_wrong: usize,
    /// Packets that the picture needs and that were not read.
    missing: u64,
    /// Some packet may start with a SOP segment whose marker is damaged.
    has_doubtful_sop: bool,
}

/// A block that has something to decode.
pub struct Block {
    /// Its first column in the band.
    pub column: u32,
    pub width: u16,
    pub height: u16,
    pub planes: u16,
    pub passes: u16,
    /// It is one codeword segment, whatever its style.
    pub is_one_segment: bool,
    /// Its bytes in all, and where they are in [`Packets::bytes`] when they are in one piece.
    pub length: usize,
    pub start: Option<usize>,
    /// For [`Packets::pieces`].
    pub last: u32,
}

/// The packets of a tile. The memory serves for the next one.
#[derive(Default)]
pub struct Packets {
    pub geometry: Geometry,
    /// Precincts of the tile. When they are far more than the bytes can fill, only those that some packet asked for are known.
    precinct_count: u64,
    is_scattered: bool,
    told: Told,
    /// What was told before a packet, and which one: its precinct and its layer.
    kept: Told,
    kept_before: Option<(Place, u32)>,
    /// The contributions before that place count; and the end of the bytes that they are in.
    good: u32,
    end: usize,
    /// The piece that [`Packets::take_cut_piece`] gave back to its block.
    given: Option<CutPiece>,
    /// The lengths of the pieces of a packet that no pixel needs.
    lengths: Vec<u8>,
    /// The bodies of the tile-parts one after the other, when there are several or when they are to be changed; else the body is in the
    /// file.
    joined: Vec<u8>,
    is_joined: bool,
    /// The packet headers of the tile, when they are packed.
    packed_headers: Vec<u8>,
    /// Where the packet headers were, the one that stopped the reading included, when they are noted: in the bodies of the tile-parts one
    /// after the other, or in their headers when these are packed.
    pub headers: Vec<Range<usize>>,
}

impl Packets {
    /// Reads those that a picture needs, or all of them. An error: the settings of the tile make no sense, the purse is empty before the
    /// first one, or there is no memory for what they say. Bytes that are cut or damaged are none, nor is a purse that ends on the way:
    /// what they said until then counts.
    pub fn read(&mut self, request: &Request, purse: &mut Purse) -> Result<Outcome, Error> {
        self.prepare(request, purse)?;
        let mut outcome = self.follow(request, Mode::default(), purse);
        if !outcome.fits && outcome.has_doubtful_sop && !outcome.lacks_memory {
            // They make no sense as they are, and a SOP segment may be damaged. Never the other way round: a sound packet without SOP may
            // look like the end of one (found in December 2026 on a made-up file, where a whole tile was lost that way).
            let lenient = Mode {
                takes_damaged_sop: true,
                ..Mode::default()
            };
            let before = std::mem::replace(&mut outcome, self.follow(request, lenient, purse));
            if !outcome.fits && outcome.missing >= before.missing {
                outcome = self.follow(request, Mode::default(), purse);
            }
        }
        if outcome.lacks_memory { Err(Error::TooLarge) } else { Ok(outcome) }
    }

    /// What the headers say of the tile, and its bytes put together: all that the other readings need, however often they are asked.
    pub fn prepare(&mut self, request: &Request, purse: &mut Purse) -> Result<(), Error> {
        let Request { file, tile, memory, .. } = *request;
        let settings = request.stream.settings(tile);
        settings.packaging()?;
        self.is_joined = tile.parts.len() > 1;
        self.joined.clear();
        self.packed_headers.clear();
        let body: usize = if self.is_joined {
            tile.parts.iter().map(|part| part.body.len()).sum()
        } else {
            0
        };
        let headers: usize = tile.parts.iter().map(|part| part.headers.len()).sum();
        if body + headers > memory {
            return Err(Full::now().into());
        }
        self.joined.reserve_exact(body);
        self.packed_headers.reserve_exact(headers);
        for part in &tile.parts {
            if self.is_joined {
                self.joined.extend_from_slice(&file[part.body.clone()]);
            }
            self.packed_headers.extend_from_slice(&part.headers);
        }
        purse.pay(32 + (body + headers) as u64 / 32 + 8 * tile.parts.len() as u64);
        self.told.precincts.clear();
        let others = self.held() - self.geometry.held();
        let own = memory.saturating_sub(others);
        self.precinct_count = self.geometry.cut(request.stream, request.number, settings, purse, own)?;
        // a packet is a byte at least: a whole tile has no more precincts than bytes
        self.is_scattered = self.precinct_count > 1024 + self.byte_count(tile) as u64;
        if !self.is_scattered {
            let count = self.precinct_count as usize;
            let more = count.saturating_sub(self.told.precincts.capacity());
            if self.held() + more * size_of::<u32>() > memory {
                return Err(Full::now().into());
            }
            self.told.precincts.reserve_exact(count);
            self.told.precincts.resize(count, 0);
        }
        Ok(())
    }

    /// Reads all the packets of the tile that was prepared, and notes where their headers are.
    pub fn trace(&mut self, request: &Request, purse: &mut Purse) -> Outcome {
        let noting = Mode {
            notes_headers: true,
            ..Mode::default()
        };
        self.follow(request, noting, purse)
    }

    /// Keeps how things are before packet `number` of the tile that was prepared: false when there is no such packet, or no memory for
    /// that. Then [`Packets::guess_on`] goes on from there.
    pub fn keep(&mut self, number: u32, request: &Request, purse: &mut Purse) -> bool {
        self.kept_before = None;
        let keeping = Mode {
            keeps_before: Some(number),
            ..Mode::default()
        };
        self.follow(request, keeping, purse);
        self.kept_before.is_some()
    }

    /// Reads all the packets of the tile that was prepared, up to the first thing that no encoder writes.
    pub fn guess(&mut self, request: &Request, purse: &mut Purse) -> Outcome {
        let guessing = Mode {
            is_guess: true,
            ..Mode::default()
        };
        self.follow(request, guessing, purse)
    }

    /// The same from the packet on before which things were kept.
    pub fn guess_on(&mut self, request: &Request, purse: &mut Purse) -> Outcome {
        let guessing = Mode {
            is_guess: true,
            resumes: true,
            ..Mode::default()
        };
        self.follow(request, guessing, purse)
    }

    /// Reads the packets of the tile that was prepared, as they are.
    pub fn read_again(&mut self, request: &Request) -> Outcome {
        self.follow(request, Mode::default(), &mut Purse::with(u64::MAX))
    }

    /// Lets [`Packets::header_bytes`] be changed: unless they are packed or in several parts, it takes a copy of the whole body. The
    /// readings that come after take them from there.
    pub fn open_headers(&mut self, request: &Request) -> Result<(), Full> {
        if request.tile.has_packed_headers || self.is_joined {
            return Ok(());
        }
        let body = &request.file[request.tile.first_body()];
        let more = body.len().saturating_sub(self.joined.capacity());
        if self.held() + more > request.memory {
            return Err(Full::now());
        }
        self.joined.reserve_exact(body.len());
        self.joined.extend_from_slice(body);
        self.is_joined = true;
        Ok(())
    }

    /// Those of its bytes that hold the packet headers, once they are open: the packed headers, or the whole body.
    pub fn header_bytes(&mut self, request: &Request) -> &mut [u8] {
        if request.tile.has_packed_headers {
            &mut self.packed_headers
        } else {
            &mut self.joined
        }
    }

    /// Bytes of the packets and of their headers.
    fn byte_count(&self, tile: &Tile) -> usize {
        let body = if self.is_joined {
            self.joined.len()
        } else {
            tile.first_body().len()
        };
        body + self.packed_headers.len()
    }

    fn follow(&mut self, request: &Request, mode: Mode, purse: &mut Purse) -> Outcome {
        self.headers.clear();
        self.given = None;
        let Request { file, tile, .. } = *request;
        let settings = request.stream.settings(tile);
        // it was looked at when the tile was prepared
        let Ok(packaging) = settings.packaging() else {
            return Outcome::default();
        };
        let (needed, all) = self.count(request, packaging.layers);
        if mode.resumes {
            self.told.copy_from(&self.kept);
            purse.pay(32 + self.told.steps());
        } else {
            self.told.clear();
            self.told.position = Position {
                needed,
                others: if request.proves { all - needed } else { 0 },
                verdict: (needed == 0).then_some((true, 0)),
                free_blocks: 4096 + 4 * self.byte_count(tile) as u64,
                ..Position::default()
            };
            purse.pay(32 + self.told.precincts.len() as u64 / 4);
        }
        self.told.free = request.memory.saturating_sub(self.held());
        let before = self.told.position;

        // out of `self` meanwhile, for the reading borrows it
        let (joined, packed_headers) = (std::mem::take(&mut self.joined), std::mem::take(&mut self.packed_headers));
        let place = if self.is_joined { 0..joined.len() } else { tile.first_body() };
        self.end = place.end;
        let base = place.start;
        let body = if self.is_joined { &joined[..] } else { &file[place] };
        let headers = tile.has_packed_headers.then_some(&packed_headers[..]);
        let mut source = Source::new(request, mode, packaging, (body, base), headers, before, purse);

        let whole = [Stretch {
            resolutions: 0..u32::MAX,
            components: 0..u32::MAX,
            layers: packaging.layers,
            progression: packaging.progression,
        }];
        let stretches = match settings.stretches() {
            [] => &whole,
            stretches => stretches,
        };
        // most guesses fail at once: no need to find the way back to that packet for them
        let mut read = match self.kept_before.filter(|_| mode.resumes) {
            Some((place, layer)) => {
                let read = self.packet(place, layer, &mut source);
                source.passed = source.now.count;
                read
            }
            None => Ok(()),
        };
        if read.is_ok() && before.is_waiting() {
            read = self.in_order(stretches, &mut source);
        }

        let now = source.now;
        let is_full = source.is_at_the_end();
        let (has_doubtful_sop, first_wrong) = (source.has_doubtful_sop, source.first_wrong);
        // what the bytes pay for counts too, for they may be read many times
        purse.pay(32 * u64::from(now.count - before.count) + u64::from(now.end.saturating_sub(before.end)));
        self.told.position = now;
        (self.joined, self.packed_headers) = (joined, packed_headers);
        // no last packet: what came after the first odd thing is noise
        let (is_enough, good) = now.verdict.unwrap_or((false, if now.oddities > 0 { now.sane } else { now.end }));
        self.good = good;
        let is_as_made = now.oddities == 0 && !now.is_unsound && !now.is_cut;
        Outcome {
            is_enough,
            fits: is_enough && (is_full || all > needed),
            is_exact: request.proves && is_enough && now.others == 0 && is_as_made && is_full,
            lacks_memory: matches!(read, Err(Stop::Full)),
            // the end of a cut file leaves dirt in the padding of its last header
            faults: now.oddities + u32::from(now.is_unsound) + if is_enough { 0 } else { now.dirty_headers },
            padding: now.padding,
            has_dirty_padding: now.dirty_headers > 0,
            first_wrong,
            missing: now.needed,
            has_doubtful_sop,
        }
    }

    /// How many packets the picture needs, and how many the tile has. Far more than any file holds is as good as too many to count.
    fn count(&self, request: &Request, layers: u32) -> (u64, u64) {
        let layers = u64::from(layers);
        let used = self.geometry.components.iter().enumerate().take(USED);
        let needed = used.fold(0u64, |sum, (index, component)| {
            let resolutions = (component.levels + 1).saturating_sub(request.discard);
            let precincts = self.geometry.precincts_below(index, resolutions);
            sum.saturating_add(precincts.saturating_mul(layers))
        });
        (needed, self.precinct_count.saturating_mul(layers))
    }

    /// Blocks that have something to decode, or little more.
    pub fn block_count(&self) -> usize {
        self.told.block_count
    }

    /// Whether some block of a component that the picture uses has something to decode.
    pub fn fills(&self, component: usize) -> bool {
        self.told.filled_components >> component & 1 == 1
    }

    /// The blocks that hold something in row `row` of the blocks of a band, whose resolution the picture needs.
    pub fn block_row(&self, component: usize, resolution: usize, band: usize, row: u32, each: &mut impl FnMut(Block)) {
        let own = &self.geometry.components[component];
        let resolution = self.geometry.resolution(component, resolution as u32);
        let (row, precincts) = resolution.block_row_place(band, row);
        let before = own.precincts_before + resolution.precincts_below;
        let mut of_precinct = |precinct: u64, opened: u32| {
            if opened == 0 {
                return;
            }
            let Some(grid) = resolution.blocks(band, precinct) else { return };
            let opened = &self.told.opened[opened as usize - 1];
            let row = grid.row(row);
            let first = opened.first_pairs[band];
            let mut one = |index: u32, pair: Pair| self.block(own.style, &grid, index, pair).into_iter().for_each(&mut *each);
            if opened.is_sparse() {
                let included = self.told.sparse.included(first, row..row + 1);
                included.for_each(|(index, pair)| one(index, pair));
            } else {
                let blocks = row * grid.count.0..(row + 1) * grid.count.0;
                let pairs = self.told.pairs.at((opened.chunk, first + blocks.start), blocks.len());
                blocks.zip(pairs).for_each(|(index, &pair)| one(index, pair));
            }
        };
        let slots = (before + precincts.start) as usize..(before + precincts.end) as usize;
        if self.is_scattered {
            let known = self.told.far_precincts.range(slots);
            known.for_each(|(&slot, &opened)| of_precinct(slot as u64 - before, opened));
        } else {
            precincts
                .zip(&self.told.precincts[slots])
                .for_each(|(precinct, &opened)| of_precinct(precinct, opened));
        }
    }

    /// All the blocks that hold something, with their component and their band, from the last precinct that a packet opened to the first
    /// one, until `each` says that it has seen enough.
    pub fn blocks_backwards(&self, mut each: impl FnMut(&TileComponent, &Band, Block) -> bool) {
        for opened in self.told.opened.iter().rev() {
            let (component, resolution, precinct) = self.geometry.precinct(opened.precinct);
            for (index, band) in resolution.bands().iter().enumerate().rev() {
                let Some(grid) = resolution.blocks(index, precinct) else { continue };
                let (count, first) = (grid.count.0 * grid.count.1, opened.first_pairs[index]);
                let mut goes_on = |index: u32, pair: Pair| {
                    let block = self.block(component.style, &grid, index, pair);
                    block.is_none_or(|block| each(component, band, block))
                };
                let has_seen_all = if opened.is_sparse() {
                    let mut included = self.told.sparse.included(first, 0..grid.count.1);
                    included.by_ref().rev().all(|(index, pair)| goes_on(index, pair))
                } else {
                    let pairs = self.told.pairs.at((opened.chunk, first), count as usize);
                    (0..count).zip(pairs).rev().all(|(index, &pair)| goes_on(index, pair))
                };
                if !has_seen_all {
                    return;
                }
            }
        }
    }

    /// Steps that a look at all the blocks takes, about, whether they hold something or not.
    pub fn look_steps(&self) -> u64 {
        self.told.steps()
    }

    /// Block `index` of those that a band has in a precinct, which its `pair` tells of, if it has something to decode.
    #[inline(always)]
    fn block(&self, style: BlockStyle, grid: &BlockGrid, index: u32, pair: Pair) -> Option<Block> {
        let state = BlockState::of(pair);
        if !BlockState::is_included(pair) || state.last == NONE || state.planes == 0 {
            return None;
        }
        let mut pieces = self.pieces(style, state.last);
        let (first, mut passes) = pieces.next()?;
        let (mut length, mut is_one_segment, mut is_in_pieces) = (first.len(), true, false);
        for (place, more) in pieces {
            length += place.len();
            is_one_segment &= !style.starts_segment(passes);
            is_in_pieces |= !place.is_empty();
            passes += more;
        }
        let (columns, rows) = grid.block(index);
        Some(Block {
            column: columns.start,
            width: columns.len() as u16,
            height: rows.len() as u16,
            planes: state.planes as u16,
            // passes below the last plane say nothing
            passes: passes.min(3 * state.planes - 2) as u16,
            is_one_segment,
            length,
            start: (!is_in_pieces).then_some(first.start),
            last: state.last,
        })
    }

    /// The pieces of the bytes of a block of that style, in their order: where they are in [`Packets::bytes`], and how many passes they are
    /// for. `last`: that of the [`Block`].
    pub fn pieces(&self, style: BlockStyle, last: u32) -> Pieces<'_> {
        let bodies = Bodies {
            starts: &self.told.bodies,
            end: self.end,
            good: self.good,
        };
        Pieces::new(&self.told.contributions, bodies, style, last, self.given.as_ref())
    }

    /// Gives back to its block what is there of the first piece that goes past the end of the bytes: only a judge of the headers wants it.
    /// Says which block it is, by its `last`.
    pub fn take_cut_piece(&mut self) -> Option<u32> {
        let is_last = self.good == self.told.position.end;
        self.given = self.told.position.cut_piece.take().filter(|_| is_last);
        self.given.map(|piece| piece.last)
    }

    /// What the pieces are pieces of: the file, or the tile-parts put together.
    pub fn bytes<'a>(&'a self, file: &'a [u8]) -> &'a [u8] {
        if self.is_joined { &self.joined } else { file }
    }

    /// Bytes that it holds on to.
    pub fn held(&self) -> usize {
        let lists = self.lengths.capacity() + self.joined.capacity() + self.packed_headers.capacity() + memory::held(&self.headers);
        self.geometry.held() + self.told.held() + self.kept.held() + lists
    }
}

impl Request<'_> {
    /// Whether the picture needs that resolution of that component, which has `levels` of them above the lowest one.
    fn needs(&self, component: usize, resolution: u32, levels: u32) -> bool {
        component < USED && resolution + self.discard <= levels
    }
}
