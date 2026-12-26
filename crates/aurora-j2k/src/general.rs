//! Any file of Part 1 of the standard (ISO/IEC 15444-1) to RGBA8 pixels: what the fast path does not take, and what is damaged.
//!
//! Tiles and tile-parts, the five orders of the packets and their changes, precincts, packed packet headers, SOP and EPH markers, any
//! corner, subsampling, 1 to 16384 components, signed or not, of 1 to 38 bits, every size and style of block, 0 to 32 levels, any
//! quantiser, regions of interest, both wavelets, JP2 boxes around it.
//!
//! The blocks go to the machine of the caller ([`Blocks`]) as for any other texture. Only those that a [`crate::block::Job`] cannot say are
//! decoded here (`any_block`): another style than the common one where it changes something, a region of interest, more than 14 bit-planes,
//! a side above 64; and the narrowest ones, that it decodes faster.
//!
//! # The pixels
//! Those that a viewer of the world expects, whose textures say nothing of what their components are. One component is grey; two are grey
//! and alpha; three are colours; of four or more, the first four are colours and alpha, and nothing shows the others. JP2 boxes do not
//! count, for the same file may come with or without them. A sample is brought between 0 and `2^depth - 1` whether it has a sign or not,
//! then to 8 bits: a sign only says around what the encoder worked. The picture is as large as the largest of the components in use, so
//! that none loses a sample; the others are stretched by repetition. More halvings than the file has levels: as many as it has.
//!
//! # Damaged files
//! Every packet up to the first one that makes no sense counts, in each tile; what is missing is grey, as if its blocks were empty. A block
//! whose symbols are wrong keeps what came before them. An error is for a file that says nothing at all of its pixels.
//!
//! What a file says twice is used to put it right. Where a length and the marker after it disagree, the marker is believed
//! ([`crate::codestream`]). And a header may be put right by the packets that it announces (`repair`), but never on a mere suspicion:
//! - bytes too many or too few after the last packet prove nothing, and the file is read as it is;
//! - only what no encoder writes is a proof: a packet header that makes no sense, a block whose passes do not end where its bytes do. Then
//!   one byte of the packet headers, then of the main header, is given other values until every packet of the tile is there and ends well.
//!   The guess must explain the bytes better than they do as they are, by far more than luck would for the number of guesses;
//! - the picture stays as large as it says as long as every tile that it announces is there.
//!
//! # Bounds
//! A file comes from a stranger, and a hundred bytes of it may announce billions of blocks. Whatever it announces:
//! - time, on one thread of a quiet processor of 2021: 5 ms, 1 s for each million of bytes of the file, and 50 ms for each million of
//!   pixels asked. One purse pays for all that no pixel asks for (`purse`), and another one for the guesses. Past it a tile is read no
//!   further, and what was read is drawn. MEASURED in December 2026 on a busy machine, with [`Limits::bytes`] from 8 MB to 512 MB: of 49
//!   files made to take long, in 18 ways, the worst takes twice that, 98 ms for 2 KB whose 256 blocks have a hundred passes in five bytes;
//!   of 18 000 of them with a damaged byte or two, the worst takes four times that. One more kind goes past it, and has to: a block may
//!   have a byte for all its passes, and what these find after it is noise, in every plane, but the standard says which noise. It is 0.5 s
//!   for each million of pixels when four components have a hundred such passes: a caller in a hurry asks for a smaller picture;
//! - memory: [`Limits::bytes`] in all. The pixels are looked at before anything is allocated, and whatever grows with the file is paid
//!   before it is taken (`memory`): past the end, the answer is [`Error::TooLarge`]. A picture needs far less: the samples of some rows of
//!   blocks, 11 bytes for a block, some 10 for each packet that brings it something, and one for a pass that ends by itself.

mod any_block;
mod block_rows;
mod canvas;
mod frame;
mod geometry;
mod memory;
mod packets;
mod purse;
mod repair;
mod sample;
#[cfg(test)]
pub(crate) mod tests;
mod tile_rows;
mod to_bytes;
mod wavelet;
mod wide;

use crate::block::Blocks;
use crate::codestream::{Codestream, Tile};
use crate::picture::{self, Alpha, Error, Limits, Mip};
use block_rows::{BlockRows, Store};
use canvas::Canvas;
use frame::Frame;
use packets::{Outcome, Packets, Request, USED};
use purse::Purse;
use repair::Verdict;
use std::collections::btree_map;
use std::iter::Peekable;
use tile_rows::{TilePlan, TileRows};

/// What the caller needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Want {
    /// The mips under the picture, down to 1 x 1.
    pub mips: bool,
    /// A look at every byte of the file, for [`Made::is_complete`].
    pub proof: bool,
}

impl Default for Want {
    fn default() -> Self {
        Want { mips: true, proof: false }
    }
}

/// What came out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    /// The picture, and its mips if they were wanted, all in the same buffer.
    pub levels: Vec<Mip>,
    /// Halvings done: as many as were asked, or as the file allows.
    pub discard: u32,
    /// Components in use, 1 to 4: grey, grey and alpha, colours, colours and alpha. The pixels are RGBA8 whatever it is.
    pub components: usize,
    /// What the alpha of the picture holds; `None` when the file has no alpha channel.
    pub alpha: Option<Alpha>,
    pub is_lossless: bool,
    /// Every packet that this picture needs was there, whole, sensible, and read as it is: more of the file would not change a pixel. False
    /// also when a byte of a header had to be guessed. It says nothing of what the packets hold: with a block whose own symbols show it
    /// damaged it stays true, and only `is_complete` is false.
    pub has_enough: bool,
    /// The proof that the file is an encoder's whole work, asked by `Want::proof` and false without it: every tile, every part of a tile
    /// (as long as it says, in order, as many as announced), every packet of every layer, resolution and component, nothing left between
    /// them, no marker in the bytes of a block, the numbers that the encoder put there to be checked, and the end marker at the very end.
    /// The symbols that it may have put in the blocks, to be checked as well, are looked at in those that this picture is made of: a
    /// picture halved some times leaves the others alone.
    pub is_complete: bool,
}

/// Why no picture came out.
enum Failure {
    Of(Error),
    /// The file is whole, but its packets do not follow its main header: that one may be damaged. How much they prove all the same, in
    /// bits.
    DoubtfulHeader(u32),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Failure {
        Failure::Of(error)
    }
}

/// Tiles go through together until they have that many blocks, for the machine that decodes the most of them side by side; or until they
/// are that many; or hold that many bytes.
const BLOCKS: usize = 512;
const TILES: usize = 64;
/// It is also what is kept from one picture to the next.
const HELD: usize = 16 << 20;
/// Bytes that the rows of the wavelets take for each column of a component, at most: six rows a level, and half as many columns in each
/// level as in the one above it, in numbers of eight bytes.
const ROWS: usize = 16 * 8;

/// The general decoder, and the memory that it keeps from one picture to the next.
#[derive(Default)]
pub struct Decoder {
    tiles: Vec<Packets>,
    store: Store,
    rows: TileRows,
}

/// A picture to make.
#[derive(Clone, Copy)]
struct Order<'a> {
    file: &'a [u8],
    discard: u32,
    want: Want,
    limits: &'a Limits,
    /// All the memory is for it, and for one tile at a time: nothing is kept from one to the next.
    is_careful: bool,
}

impl Order<'_> {
    /// How much of `memory` its tiles and their blocks may take. As long as they keep what others leave, a third: it holds without them
    /// what it holds with them, for a list that grows by doubling takes three times what it needs at most.
    fn share(&self, memory: usize) -> usize {
        if self.is_careful { memory } else { memory / 3 }
    }
}

/// The tiles that are still to be read, and what was found in the others.
struct Progress<'a> {
    left: Peekable<btree_map::Iter<'a, u64, Tile>>,
    /// No tile was read yet, and the main header may still be damaged.
    is_doubtful: bool,
    /// What reading the packets may still cost, and what putting damaged headers right may.
    purse: Purse,
    repair_purse: Purse,
    /// Bytes that the tiles and their blocks may hold together.
    memory: usize,
    is_careful: bool,
    has_enough: bool,
    is_exact: bool,
    /// Some tile could be read; else the first reason why not. And one that has the settings of the main header.
    has_tile: bool,
    has_plain_tile: bool,
    error: Option<Error>,
}

impl Progress<'_> {
    /// Reads the packets of a tile, and puts one of their headers right when something in them is against it.
    fn read(&mut self, packets: &mut Packets, request: &Request) -> Result<Result<Outcome, Error>, Failure> {
        let before = self.purse.left();
        let outcome = packets.read(request, &mut self.purse);
        if picture::has_lacked_memory() && !self.is_careful {
            // the picture is made again
            return Err(Error::TooLarge.into());
        }
        let is_doubtful = std::mem::take(&mut self.is_doubtful);
        let fits = outcome.is_ok_and(|outcome| outcome.fits);
        if fits || !request.stream.is_whole || self.repair_purse.left() == 0 || self.purse.left() == 0 {
            return Ok(outcome);
        }
        // A packet header first: with a wrong main header, no change in a packet makes the others fit; while many a wrong main header hides
        // one damaged packet.
        match repair::packet_header(packets, request, &mut self.repair_purse) {
            Verdict::Mended(mut outcome) => {
                // a good guess is not what the file says
                outcome.is_enough = false;
                Ok(Ok(outcome))
            }
            Verdict::Wrong(worth) if is_doubtful => Err(Failure::DoubtfulHeader(worth)),
            // as it was at first, for no more than it cost then. What the search took goes back before that: the blocks may need it
            _ => {
                *packets = Packets::default();
                Ok(packets.read(request, &mut Purse::with(before - self.purse.left())))
            }
        }
    }
}

impl Decoder {
    /// The picture of `file`, `discard` times halved, in `out`: rows from top to bottom, RGBA8, then its mips if they are wanted. The
    /// blocks are decoded by `machine`.
    pub fn decode(
        &mut self,
        file: &[u8],
        discard: u32,
        want: Want,
        limits: &Limits,
        machine: &mut dyn Blocks,
        out: &mut Vec<u8>,
    ) -> Result<Made, Error> {
        let mut order = Order {
            file,
            discard,
            want,
            limits,
            is_careful: false,
        };
        let mut made = self.make(&order, machine, out);
        // Whether there is memory enough must depend on the file alone, and not on what was kept from others beside it
        if picture::has_lacked_memory() {
            *self = Decoder::default();
            order.is_careful = true;
            made = self.make(&order, machine, out);
        }
        // what only an unusual file needed goes back to the system
        self.trim(HELD);
        if limits.side > Limits::default().side {
            self.rows = TileRows::default();
        }
        made
    }

    /// Makes the picture, and puts its main header right if it must be.
    fn make(&mut self, order: &Order, machine: &mut dyn Blocks, out: &mut Vec<u8>) -> Result<Made, Error> {
        picture::begin();
        let made = match self.draw(order, machine, out, false) {
            Err(Failure::DoubtfulHeader(worth)) => {
                // (the search has all the memory: the pixels come back after it)
                *out = vec![];
                self.trim(0);
                let (memory, purse) = (order.share(order.limits.room(0)), &mut Purse::for_file(order.file.len()));
                let repaired = repair::main_header(order.file, self.any_packets(), worth, memory, purse);
                self.trim(0);
                let better = repaired.and_then(|file| {
                    // (the file is there twice until its picture is made)
                    let limits = Limits {
                        bytes: order.limits.bytes.saturating_sub(file.len() as u64),
                        ..*order.limits
                    };
                    let order = Order {
                        file: &file,
                        limits: &limits,
                        ..*order
                    };
                    self.draw(&order, machine, out, true).ok()
                });
                let made = match better {
                    // a good guess is not what the file says
                    Some(made) => Ok(Made { has_enough: false, ..made }),
                    // no guess, or one that leads nowhere
                    None => self.draw(order, machine, out, true),
                };
                made.map(|made| Made {
                    is_complete: false,
                    ..made
                })
            }
            made => made,
        };
        made.map_err(|failure| match failure {
            Failure::Of(error) => error,
            // not with the last word
            Failure::DoubtfulHeader(_) => Error::Damaged("the main header"),
        })
    }

    /// The proof of [`Made::is_complete`] alone, but for the symbols in the blocks: nothing is decoded. `stream`: the headers of `file`;
    /// `memory`: bytes that this may hold with these headers, for the caller has pixels ([`Limits::room`]).
    pub fn is_whole(&mut self, file: &[u8], stream: &Codestream, memory: usize) -> bool {
        let memory = memory.saturating_sub(stream.held);
        let is_whole = self.is_whole_within(file, stream, memory / 3);
        // (as in `decode`)
        if !picture::has_lacked_memory() {
            return is_whole;
        }
        picture::begin();
        *self = Decoder::default();
        self.is_whole_within(file, stream, memory)
    }

    fn is_whole_within(&mut self, file: &[u8], stream: &Codestream, memory: usize) -> bool {
        let (packets, mut purse) = (self.any_packets(), Purse::for_file(file.len()));
        stream.is_exact
            && stream.tiles.iter().all(|(&number, tile)| {
                let request = Request {
                    file,
                    stream,
                    number,
                    tile,
                    discard: 0,
                    proves: true,
                    memory,
                };
                packets.read(&request, &mut purse).is_ok_and(|outcome| outcome.is_exact)
            })
    }

    /// The memory of a tile, for what is no picture.
    fn any_packets(&mut self) -> &mut Packets {
        if self.tiles.is_empty() {
            self.tiles.push(Packets::default());
        }
        &mut self.tiles[0]
    }

    /// Keeps the memory of the blocks if that is `most` bytes at most, and that of the first tiles as long as they hold no more than that
    /// together. Gives what is held.
    fn trim(&mut self, most: usize) -> usize {
        if self.store.held() > most {
            self.store.release();
        }
        let mut held = 0;
        for packets in &mut self.tiles {
            let own = packets.held();
            if held + own > most {
                *packets = Packets::default();
            } else {
                held += own;
            }
        }
        held + self.store.held()
    }

    /// Makes the picture. `is_last_word`: whatever the packets say, the main header is right.
    fn draw(&mut self, order: &Order, machine: &mut dyn Blocks, out: &mut Vec<u8>, is_last_word: bool) -> Result<Made, Failure> {
        let Order { file, want, limits, .. } = *order;
        let stream = match Codestream::read_within(file, limits.room(0)) {
            Err(Error::Damaged(_)) if !is_last_word => return Err(Failure::DoubtfulHeader(0)),
            stream => stream?,
        };
        let stream = &stream;
        let is_doubtful = !is_last_word && stream.is_whole;
        let frame = Frame::new(stream, order.discard)?;
        // before anything is allocated
        let levels = match levels(&frame, order) {
            Ok(levels) => levels,
            Err(error) => {
                // is it that large, or damaged?
                let worth = if is_doubtful { self.doubt(order, stream) } else { None };
                return Err(worth.map_or(Failure::Of(error), Failure::DoubtfulHeader));
            }
        };
        let size = bytes(&levels);
        // (the headers are there beside the pixels)
        if stream.held > limits.room(size) {
            return Err(Error::from(picture::Full::now()).into());
        }
        // every byte gets written: only a growth is filled, by the system if it can
        if out.capacity() < size {
            // (never both at a time)
            *out = vec![];
            *out = vec![0; size];
        }
        out.resize(size, 0);
        let mut canvas = Canvas {
            width: levels[0].width,
            height: levels[0].height,
            used: frame.used,
            pixels: &mut out[..levels[0].bytes()],
        };
        if frame.misses_tiles || !frame.is_aligned {
            canvas.fill(0..canvas.width, 0..canvas.height, frame.grey());
        }

        let others = stream.held + ROWS * canvas.width * frame.used;
        let mut progress = Progress {
            left: stream.tiles.iter().peekable(),
            is_doubtful,
            purse: Purse::for_file(file.len()),
            repair_purse: if is_last_word {
                Purse::with(0)
            } else {
                Purse::for_file(file.len())
            },
            memory: order.share(limits.room(size).saturating_sub(others)),
            is_careful: order.is_careful,
            has_enough: !frame.misses_tiles,
            is_exact: want.proof && stream.is_exact,
            has_tile: false,
            has_plain_tile: false,
            error: None,
        };
        self.store.begin(Purse::for_late_planes(file.len(), canvas.width * canvas.height));
        while progress.left.peek().is_some() {
            let plans = self.read_tiles(order, &frame, &mut progress, &mut canvas)?;
            self.paint(file, &frame, &plans, machine, &mut canvas)?;
        }
        if let (false, Some(error)) = (progress.has_tile, progress.error) {
            return Err(error.into());
        }
        canvas::make_mips(&levels, out);
        Ok(Made {
            alpha: frame.has_alpha().then(|| canvas::alpha(&out[..levels[0].bytes()])),
            levels,
            discard: frame.discard,
            components: frame.used,
            is_lossless: frame.is_lossless,
            has_enough: progress.has_enough,
            is_complete: progress.is_exact && progress.has_enough && !self.store.has_damage,
        })
    }

    /// How much the packets of the first tile prove, when something in them is against the main header.
    fn doubt(&mut self, order: &Order, stream: &Codestream) -> Option<u32> {
        let (number, tile) = stream.first_tile()?;
        let request = Request {
            file: order.file,
            stream,
            number,
            tile,
            discard: 0,
            proves: true,
            memory: order.share(order.limits.room(0).saturating_sub(stream.held)),
        };
        let doubt = repair::doubt(self.any_packets(), &request, &mut Purse::for_file(order.file.len()));
        // settings that make no sense prove nothing
        doubt.map_or(Some(0), |doubt| doubt.map(|(worth, _)| worth))
    }

    /// Reads the packets of some tiles, enough of them for the machine, and says what is to be made of them.
    fn read_tiles(&mut self, order: &Order, frame: &Frame, progress: &mut Progress, canvas: &mut Canvas) -> Result<Vec<TilePlan>, Failure> {
        let (tiles, kept) = if order.is_careful {
            (1, 0)
        } else {
            (TILES, HELD.min(progress.memory / 4))
        };
        let kept = self.trim(kept);
        self.store.clear();
        let mut plans = vec![];
        let (mut blocks, mut held, mut free) = (0, 0, progress.memory.saturating_sub(kept));
        while plans.len() < tiles && blocks < BLOCKS && held < HELD {
            let Some(&(&number, tile)) = progress.left.peek() else { break };
            // Thousands of tiles without a byte cost nothing, once one of them has shown that the settings of the main header make sense;
            // and once there is no proof to give, for it has to know that nothing had to be there
            let is_known = progress.has_plain_tile && !progress.is_exact;
            if is_known && tile.is_plain() && tile.is_silent() {
                progress.has_enough &= (0..frame.used).all(|component| {
                    let (columns, rows) = frame.tile(number, component);
                    columns.is_empty() || rows.is_empty()
                });
                if !frame.misses_tiles {
                    blank(frame, number, canvas);
                }
                progress.left.next();
                continue;
            }
            if self.tiles.len() == plans.len() {
                self.tiles.push(Packets::default());
            }
            let packets = &mut self.tiles[plans.len()];
            let memory = free + packets.held();
            let request = Request {
                file: order.file,
                stream: frame.stream,
                number,
                tile,
                discard: frame.discard,
                proves: order.want.proof,
                memory,
            };
            let outcome = progress.read(packets, &request)?;
            progress.left.next();
            free = memory.saturating_sub(packets.held());
            match outcome {
                Ok(outcome) => {
                    // (what a refused tile holds serves the next one: it counts for nothing)
                    held += packets.held();
                    blocks += packets.block_count();
                    progress.has_tile = true;
                    progress.has_plain_tile |= tile.is_plain();
                    progress.has_enough &= outcome.is_enough;
                    progress.is_exact &= outcome.is_exact;
                    plans.push(TilePlan::new(frame, number, packets, plans.len(), &mut self.store));
                }
                // the others may be good
                Err(error) => {
                    (progress.has_enough, progress.is_exact) = (false, false);
                    progress.error = progress.error.or(Some(error));
                    blank(frame, number, canvas);
                }
            }
        }
        self.store.memory = free;
        Ok(plans)
    }

    /// Makes the pixels of the tiles that were read. An error: there is no memory for their blocks.
    fn paint(
        &mut self,
        file: &[u8],
        frame: &Frame,
        plans: &[TilePlan],
        machine: &mut dyn Blocks,
        canvas: &mut Canvas,
    ) -> Result<(), Error> {
        let Decoder { tiles, store, rows } = self;
        let mut blocks = BlockRows {
            file,
            tiles,
            machine,
            store,
        };
        for (plan, packets) in plans.iter().zip(tiles.iter()) {
            rows.start(plan, &packets.geometry, &frame.to_bytes);
            // the components that go down the picture together, or each group of them on a grid of its own
            let turns = if frame.is_aligned {
                vec![plan.groups().collect()]
            } else {
                plan.groups().map(|group| vec![group]).collect()
            };
            for turn in turns {
                let (tile_columns, tile_rows) = plan.place(turn[0].start);
                if tile_columns.is_empty() {
                    continue;
                }
                for row in tile_rows.clone() {
                    let own_row = row - tile_rows.start;
                    for group in &turn {
                        rows.make(plan, group.clone(), own_row, &mut blocks, &frame.to_bytes);
                    }
                    if blocks.store.is_full {
                        return Err(Error::TooLarge);
                    }
                    if frame.is_aligned {
                        let components: [&[u8]; USED] = std::array::from_fn(|component| rows.row(plan, component, own_row));
                        canvas.join(&tile_columns, row, components);
                        continue;
                    }
                    for component in turn[0].clone() {
                        let samples = rows.row(plan, component, own_row);
                        canvas.stretch(component, &tile_columns, row, frame.component_size(component), samples);
                    }
                }
            }
        }
        Ok(())
    }
}

/// The levels of the picture, if it is within the limits.
fn levels(frame: &Frame, order: &Order) -> Result<Vec<Mip>, Error> {
    let (width, height) = frame.size;
    order.limits.allow(width, height, width.saturating_mul(height).saturating_mul(4))?;
    let levels = Mip::chain(width as usize, height as usize, order.want.mips);
    order.limits.allow(width, height, bytes(&levels) as u64)?;
    Ok(levels)
}

fn bytes(levels: &[Mip]) -> usize {
    levels.last().map_or(0, |level| level.start + level.bytes())
}

/// Makes a tile grey, that nothing else will write; when each component has a grid of its own, the whole picture was made so at first.
fn blank(frame: &Frame, number: u64, canvas: &mut Canvas) {
    if frame.is_aligned {
        let (columns, rows) = frame.tile(number, 0);
        canvas.fill(columns, rows, frame.grey());
    }
}
