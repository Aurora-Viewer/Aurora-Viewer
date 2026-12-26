//! How a texture is opened: its headers are read, and its work is cut.

use super::super::asked::Asked;
use super::super::hand::Tools;
use super::super::one_value;
use super::super::stock::Stock;
use super::alphas::Alphas;
use super::pieces::has_whole_blocks;
use super::{Site, Way};
use crate::bands::Decoded;
use crate::block::Job;
use crate::general;
use crate::one_picture::on_fast_path;
use crate::picture::{Alpha, Error, Limits, was_short};
use crate::record::{self, Start};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// What a texture may take that is made beside others. One that needs more has to wait for its turn, after all the others.
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    /// Bytes that the general decoder may hold, the pixels included.
    pub memory: u64,
    pub texels: usize,
}

impl Bounds {
    /// The largest texture of the grid, 2048 x 2048, never takes as many bytes, whatever its file is like (measured in December 2026: 96 MB
    /// for the worst). A file that does waits until no other such one is being made: a few hundred of them, made up for that, would else
    /// take 512 MB in the hands of each worker. A picture that has more texels, and that nobody looks at, waits too: a valid file of a few
    /// hundred kilobytes may have 16384 x 4096 of them, in blocks that take 3 million cycles each; all the workers would be at it for a
    /// second, with everybody behind it.
    pub const USUAL: Bounds = Bounds {
        memory: 128 << 20,
        texels: 2048 * 2048,
    };
    /// As much as a picture ever may.
    pub const MOST: Bounds = Bounds {
        memory: u64::MAX,
        texels: usize::MAX,
    };
}

/// Why a texture is not open.
#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    /// It takes more than its bounds: it is made after all the others.
    Later,
    Never(Error),
}

impl From<Error> for Stop {
    fn from(error: Error) -> Stop {
        Stop::Never(error)
    }
}

/// Coded bytes that take as long to decode as a block of 64 x 64 takes to be read.
const KNOWN: u32 = 100;
/// A picture of one colour has this many blocks at most: else it is not worth a look.
const FEW: usize = 64;

/// The number of the next texture.
static OPENED: AtomicU64 = AtomicU64::new(1);

impl Site {
    /// Reads the headers and cuts the work: from then on there are blocks to take or pieces to claim, or the texture is made already.
    /// Nobody else knows it yet, and it is empty.
    pub fn open(&mut self, asked: &Asked, bounds: Bounds, tools: &mut Tools) -> Result<(), Stop> {
        self.id = OPENED.fetch_add(1, Relaxed);
        // (its bytes stay from here on)
        self.asked = Some(asked.clone());
        self.way = self.choose(asked)?;
        let bytes = asked.from.bytes();
        if self.way == Way::General {
            self.make_by_general(asked, bounds, tools.stock)?;
            self.cut(asked);
            return Ok(());
        }
        let texture = &self.texture;
        let (width, height) = (texture.width(), texture.height());
        Limits::default().allow(width as u64, height as u64, texture.size() as u64)?;
        if width * height > bounds.texels {
            return Err(Stop::Later);
        }
        self.has_alpha_channel = texture.has_alpha();
        self.discard = texture.discard() as u32;
        self.is_complete = texture.is_complete();
        // (a record says nothing new)
        self.keeping.set(asked.want.record && self.way == Way::File, texture.blocks().len());
        if let Some(colour) = self.find_one_colour(bytes, tools) {
            self.make_of_one_colour(colour, asked, tools);
            return Ok(());
        }
        if let (Way::File, Some((record, part))) = (self.way, &asked.earlier) {
            self.find_known(bytes, record.bytes(), *part, tools.stock);
        }
        self.pixels.set(self.texture.levels());
        self.alphas.set(self.texture.strips().len());
        self.cut(asked);
        Ok(())
    }

    /// Reads the headers, as far as the fast path takes them.
    fn choose(&mut self, asked: &Asked) -> Result<Way, Error> {
        let bytes = asked.from.bytes();
        if Start::marks(bytes) {
            // (nobody else can make anything of it)
            let is_read = !asked.by_general && self.texture.read_record(bytes, asked.discard as usize).is_ok();
            return if is_read {
                Ok(Way::Record)
            } else {
                Err(Error::Damaged("a record that is not whole"))
            };
        }
        if Start::marks_any(bytes) {
            return Err(Error::Damaged("a record of another version"));
        }
        // Headers that do not agree with themselves hold a damaged byte: the general decoder knows best what can be saved.
        let is_fast = !asked.by_general && on_fast_path(bytes, asked.discard, &mut self.texture).is_some();
        Ok(if is_fast { Way::File } else { Way::General })
    }

    /// Which blocks an earlier picture of the same file has left, that was made from its first `part` bytes: those that were whole then.
    fn find_known(&mut self, file: &[u8], record: &[u8], part: usize, stock: &Stock) {
        let Some((head, beginning)) = record::head(record).zip(file.get(..part)) else {
            return;
        };
        stock.with_beginning(|then| {
            if on_fast_path(beginning, head.discard as u32, then).is_some() {
                self.texture.known(file, record, then, &mut self.known);
            }
        });
    }

    /// The pixels, all at once.
    fn make_by_general(&mut self, asked: &Asked, bounds: Bounds, stock: &Stock) -> Result<(), Stop> {
        let usual = Limits::default();
        let limits = Limits {
            bytes: usual.bytes.min(bounds.memory),
            pixels: usual.pixels.min(bounds.texels as u64),
            ..usual
        };
        let mut pixels = Vec::new();
        let made = stock.with_rare(|rare| {
            let want = general::Want::default();
            rare.decoder
                .decode(asked.from.bytes(), asked.discard, want, &limits, &mut *rare.machine, &mut pixels)
        });
        // (what came out may be a picture, but another one than without these bounds)
        if !asked.is_late && was_short() {
            return Err(Stop::Later);
        }
        let made = made?;
        self.has_alpha_channel = made.alpha.is_some();
        self.discard = made.discard;
        self.is_complete = made.has_enough;
        self.pixels.set_made(made.levels, pixels);
        self.alphas.set(0);
        self.alphas.add(made.alpha);
        Ok(())
    }

    /// The pieces, and all that counts what they wait for.
    fn cut(&mut self, asked: &Asked) {
        let strips = self.strip_count();
        let blocks = if self.way == Way::File { self.texture.blocks() } else { &[] };
        let is_known = |block: usize| self.known.get(block).is_some_and(|known| known.is_there());
        let costs = blocks
            .iter()
            .enumerate()
            .map(|(number, block)| if is_known(number) { KNOWN } else { block.length });
        self.plan.set(costs);
        self.places.set(blocks, strips);

        let levels = self.pixels.levels();
        let has_packs = asked.want.bc7 && has_whole_blocks(&levels[0]);
        self.pieces.cut(
            &self.texture,
            (strips > 0).then_some(strips),
            levels,
            has_packs,
            self.keeping.is_on(),
        );
        if has_packs {
            self.packs.set(levels, strips);
        }
        *self.strips_left.get_mut() = strips;
        // what waits for nothing
        for strip in (0..strips).filter(|&strip| self.places.awaits_nothing(strip)) {
            self.pieces.free(strip);
        }
        if strips == 0 {
            self.pieces.free_end(strips);
        }
        if blocks.is_empty() && self.keeping.is_on() {
            self.pieces.free_record();
        }
    }

    /// The colour of a picture that has only one, as far as its few blocks tell at once: they are decoded here. If the texture leaves a
    /// record, it is made too.
    ///
    /// Only a picture whose blocks are all in the coarsest band is worth a look, with wavelets to go through after them: else there is as
    /// much to look at once it is made. The length of the blocks does not count: a file and its record take the same way, for the two may
    /// round a colour that falls between two others differently.
    fn find_one_colour(&self, bytes: &[u8], tools: &mut Tools) -> Option<[u8; 4]> {
        let texture = &self.texture;
        let blocks = texture.blocks();
        let is_worth_it =
            blocks.len() <= FEW && texture.is_complete() && texture.shape.levels > 0 && blocks.iter().all(|block| block.resolution == 0);
        if !is_worth_it {
            return None;
        }
        let mut decoded = std::mem::take(&mut tools.decoded);
        decoded.clear();
        let mut are_whole = true;
        for (number, block) in blocks.iter().enumerate() {
            let cell = tools.cells.take();
            let job = texture.job(bytes, number, cell);
            // SAFETY: nobody else has this cell.
            let map = unsafe {
                if self.way == Way::Record {
                    texture
                        .kept(bytes, number)
                        .and_then(|form| tools.reader.read(form, block.planes, &mut *cell))
                } else {
                    decode_alone(&job, tools)
                }
            };
            are_whole &= map.is_some();
            decoded.push(Decoded {
                cell,
                map: map.unwrap_or(0),
            });
        }
        // SAFETY: each block has its cell, which is written where the map says so.
        let colour = if are_whole { unsafe { texture.one_colour(&decoded) } } else { None };
        if colour.is_some() && self.keeping.is_on() {
            for (number, decoded) in decoded.iter().enumerate() {
                // SAFETY: as above, and nobody writes there any more.
                unsafe { self.keeping.add(blocks, number, decoded.cell, decoded.map, &mut tools.form) };
            }
            self.keeping.put_together(texture, bytes);
            tools.strips.start(texture);
            tools.strips_of = self.id;
            if tools.strips.is_beyond_when_halved() {
                self.keeping.refuse();
            }
        }
        for decoded in decoded.drain(..) {
            // SAFETY: it comes from `take`, and nobody needs it any more.
            unsafe { tools.cells.give(decoded.cell) };
        }
        tools.decoded = decoded;
        colour
    }

    /// The whole picture, and its BC7 blocks: nothing is left to do.
    fn make_of_one_colour(&mut self, colour: [u8; 4], asked: &Asked, tools: &mut Tools) {
        let levels = self.texture.levels();
        let texels = levels[0].width * levels[0].height;
        let is_small = asked.want.small_flat && has_whole_blocks(&levels[0]);
        self.pixels.fill(colour, levels, is_small);
        self.alphas = Alphas::default();
        self.alphas.add(self.has_alpha_channel.then(|| Alpha::of_one(colour[3], texels)));
        self.class = self.alphas.class(texels).into();
        self.one_colour = colour.into();
        if asked.want.bc7 {
            let has_alpha = self.alphas.is_seen_through(None);
            self.packs.fill(colour, has_alpha, self.pixels.levels(), &mut tools.keep);
        }
    }
}

/// The samples of one block. `None`: it is out of its bounds.
///
/// # Safety
/// Nobody else has the cell of the job.
unsafe fn decode_alone(job: &Job, tools: &mut Tools) -> Option<u64> {
    match one_value::value(job) {
        // SAFETY: the caller's word.
        Some(value) => Some(unsafe { one_value::fill(job, value) }),
        // SAFETY: the caller's word.
        None => unsafe { tools.one.block(job) },
    }
}
