//! The blocks of a few tiles as rows of samples, decoded when the rows of the picture ask for them.
//!
//! Nothing here is as large as a tile. The blocks are listed when the picture comes to them, a row of them after the other, and the samples
//! of such a row wait for their own rows in a strip (`strip`), side by side: a file may have millions of blocks of sixteen samples, and a
//! [`Cell`] takes 8 KB.
//!
//! What a [`Job`] can say goes to the block machine of the caller, many at a time. The rest goes to [`BlockDecoder`], and so do the narrow
//! blocks that it decodes faster.

mod strip;

use super::any_block::{BlockDecoder, BlockShape, most_bytes};
use super::memory::{Full, grow, held, pay};
use super::packets::{Block, Packets};
use super::purse::Purse;
use super::sample::Sample;
use crate::block::{Blocks, Cell, Job, PLANES, SIDE};
use std::cmp::Reverse;
use std::ops::Range;
use strip::{NO_STRIP, Run, Spare, Strip};

/// Blocks decoded together: several times what a machine keeps open at the same time, 32 at most.
const BATCH: usize = 256;
/// Columns, and bytes, up to which [`BlockDecoder`] is the faster one even when the machine has many blocks. MEASURED in December 2026: 1.4
/// times on blocks of 4 x 4, 1.15 on 8 x 8.
const NARROW: u16 = 8;
const SHORT: usize = 48;
/// The machines that decode many blocks side by side pay once the bytes of all of them are that many times those of the longest one, which
/// ends alone. MEASURED in December 2026 on the lists of 90 textures, against the one that takes a block after the other: 1.3 to 5 times
/// slower below 20, the same around 30, 1.2 to 1.8 times faster above 40.
const MANY: usize = 32;

/// Whether blocks of those lengths, in bytes, are enough for the lanes of a machine.
fn are_many(lengths: impl Iterator<Item = usize>) -> bool {
    let (all, longest) = lengths.fold((0, 0), |(all, longest), length| (all + length, longest.max(length)));
    all >= MANY * longest
}

/// A block that is listed and not decoded.
struct Listed {
    /// Its band and its strip among those of the store, and its first column in the strip.
    band: u32,
    strip: u32,
    column: u32,
    width: u16,
    height: u16,
    planes: u16,
    passes: u16,
    /// Whether [`BlockDecoder`] decodes it.
    is_alone: bool,
    /// Its bytes in all, and where they are: in those of its tile, or in those that were put together. `None`: they still are in several
    /// places.
    length: usize,
    start: Option<usize>,
    is_joined: bool,
    /// For [`Packets::pieces`].
    last: u32,
}

/// A band of a component of a tile, and what its samples are worth.
pub struct BandRows {
    /// Its tile among those that are read together, its component there, its resolution, and its number in it.
    pub tile: usize,
    pub component: usize,
    pub resolution: usize,
    pub band: usize,
    /// What its blocks have in common: their size and their planes do not matter.
    pub shape: BlockShape,
    pub is_lossless: bool,
    /// What half a quantiser step is worth.
    pub scale: f32,
    /// The components that go down the picture together have the same turn, and the turns of a tile come one after the other.
    pub turn: u32,
    /// Rows of the picture that one row of the band stands for, as a power of two.
    pub halvings: u32,
    /// Its rows of blocks: 0 when no block of the component holds anything.
    pub block_rows: u32,
}

/// How far the blocks of a band are read.
struct Reading {
    of: BandRows,
    /// Rows of blocks that are listed, and the first row of samples of the next one.
    listed: u32,
    next_row: u32,
    /// Its strips, from the one that is being read on: the first one and the last one.
    first_strip: u32,
    last_strip: u32,
}

impl Reading {
    /// Where the picture is when it comes to the next row of blocks.
    fn next_place(&self) -> Option<u64> {
        (self.listed < self.of.block_rows).then(|| u64::from(self.next_row) << self.of.halvings)
    }
}

impl BandRows {
    fn shape(&self, (width, height, planes): (u16, u16, u16)) -> BlockShape {
        BlockShape {
            width: width.into(),
            height: height.into(),
            planes: planes.into(),
            ..self.shape
        }
    }

    /// Whether a [`Job`] can say what a block is.
    fn is_common(&self, block: &Block) -> bool {
        let planes = u32::from(block.planes);
        // Below the shift, a block holds nothing of the region of interest. Planes between those of its band and that region, which only a
        // damaged file has, belong to neither: a machine would take them for the samples'
        let is_plain = self.shape.region_shift == 0 || planes <= self.shape.region_shift.min(self.shape.band_planes);
        usize::from(block.width.max(block.height)) <= SIDE
            && planes <= PLANES
            && is_plain
            && block.is_one_segment
            && self.shape.style.is_common(block.passes.into(), block.height.into())
    }
}

/// The blocks of a few tiles, and their memory.
#[derive(Default)]
pub struct Store {
    /// Those of the tiles, component after component.
    bands: Vec<Reading>,
    /// The bands of the turn under way, and where the picture is when it comes to their next blocks; `None` past the last ones.
    turn: Range<usize>,
    next_place: Option<u64>,
    /// In the order in which their rows are asked, and how many of them are decoded.
    listed: Vec<Listed>,
    decoded: usize,
    strips: Vec<Strip>,
    free_strips: Vec<u32>,
    spare: Spare,
    cells: Vec<Cell>,
    /// The bytes of the blocks to which several packets brought some, put together.
    joined: Vec<u8>,
    decoder: BlockDecoder,
    /// Bytes that were paid for each list of the decoder: what the block that takes the most of it does.
    decoder_memory: [usize; 3],
    /// Bytes that it may still take, said by the caller once the bands are there; and whether they were too few: then its rows are zeros.
    pub memory: usize,
    pub is_full: bool,
    /// Some block said what no encoder does.
    pub has_damage: bool,
}

impl Store {
    /// A picture begins. `late`: see [`BlockDecoder::late`].
    pub fn begin(&mut self, late: Purse) {
        (self.has_damage, self.decoder.late) = (false, late);
    }

    /// Forgets the blocks and the bands.
    pub fn clear(&mut self) {
        self.bands.clear();
        self.listed.clear();
        (self.turn, self.next_place, self.decoded, self.is_full) = (0..0, None, 0, false);
        // (there may be some of a picture that was given up)
        for strip in &mut self.strips {
            self.spare.put(std::mem::take(&mut strip.samples));
        }
        self.free_strips.clear();
        self.free_strips.extend(0..self.strips.len() as u32);
    }

    /// Gives the memory back to the system.
    pub fn release(&mut self) {
        let late = std::mem::replace(&mut self.decoder.late, Purse::with(0));
        *self = Store {
            has_damage: self.has_damage,
            ..Store::default()
        };
        self.decoder.late = late;
    }

    pub fn band_count(&self) -> usize {
        self.bands.len()
    }

    pub fn add_band(&mut self, band: BandRows) {
        self.bands.push(Reading {
            of: band,
            listed: 0,
            next_row: 0,
            first_strip: NO_STRIP,
            last_strip: NO_STRIP,
        });
    }

    /// Bytes that it holds on to.
    pub fn held(&self) -> usize {
        let strips = held(&self.strips) + held(&self.free_strips) + self.strips.iter().map(Strip::held).sum::<usize>();
        let blocks = held(&self.bands) + held(&self.listed) + held(&self.cells) + self.joined.capacity();
        strips + blocks + self.spare.held() + self.decoder_memory.iter().sum::<usize>()
    }

    /// The first strip of a band was read.
    fn drop_strip(&mut self, band: usize) {
        let number = self.bands[band].first_strip;
        let strip = &mut self.strips[number as usize];
        self.bands[band].first_strip = strip.next;
        self.spare.put(std::mem::take(&mut strip.samples));
        self.free_strips.push(number);
    }
}

/// The blocks of some tiles, and what decodes them.
pub struct BlockRows<'a> {
    pub file: &'a [u8],
    pub tiles: &'a [Packets],
    pub machine: &'a mut dyn Blocks,
    pub store: &'a mut Store,
}

impl BlockRows<'_> {
    /// Row `row` of a band; its rows are asked one after the other. What no block covers is 0.
    pub fn row<T: Sample>(&mut self, band: usize, row: usize, out: &mut [T]) {
        let row = row as u32;
        let is_there = self.decode_until(band, row);
        let own = &self.store.bands[band];
        let strip = self.store.strips.get(own.first_strip as usize);
        let Some(strip) = strip.filter(|strip| is_there && strip.rows.contains(&row)) else {
            return out.fill(T::default());
        };
        if strip.width < out.len() {
            out.fill(T::default());
        }
        strip.read(row - strip.rows.start, own.of.scale, out.len(), out);
        if row + 1 == strip.rows.end {
            self.store.drop_strip(band);
        }
    }

    /// All the rows of a band, `stride` apart. What no block covers stays as it is.
    pub fn all<T: Sample>(&mut self, band: usize, stride: usize, out: &mut [T]) {
        loop {
            // the next row of blocks that holds something, if there is one
            let own = &self.store.bands[band];
            let strip = self.store.strips.get(own.first_strip as usize);
            let row = strip.map_or(own.next_row, |strip| strip.rows.start);
            let is_over = strip.is_none() && own.listed == own.of.block_rows;
            if is_over || !self.decode_until(band, row) {
                return;
            }
            let own = &self.store.bands[band];
            if let Some(strip) = self.store.strips.get(own.first_strip as usize) {
                strip.read(0, own.of.scale, stride, &mut out[strip.rows.start as usize * stride..]);
                self.store.drop_strip(band);
            }
        }
    }

    /// Goes on until the blocks that hold a row of a band are decoded, if there are any. False when there is no memory for them.
    fn decode_until(&mut self, band: usize, row: u32) -> bool {
        while !self.store.is_full {
            let own = &self.store.bands[band];
            let is_listed = own.next_row > row || own.listed == own.of.block_rows;
            let strip = self.store.strips.get(own.first_strip as usize);
            if is_listed && strip.is_none_or(|strip| strip.left == 0 || strip.rows.start > row) {
                return true;
            }
            self.store.is_full = self.decode_some().is_err();
        }
        false
    }

    /// Lists the next rows of blocks, all those that the picture comes to at the same place. False when there are none.
    fn list(&mut self) -> Result<bool, Full> {
        let store = &mut *self.store;
        while store.next_place.is_none() {
            let start = store.turn.end;
            let Some(first) = store.bands.get(start) else { return Ok(false) };
            let is_of_turn = |band: &&Reading| (band.of.tile, band.of.turn) == (first.of.tile, first.of.turn);
            let end = start + store.bands[start..].iter().take_while(is_of_turn).count();
            store.turn = start..end;
            store.next_place = store.bands[start..end].iter().filter_map(Reading::next_place).min();
        }
        let mut next_place = None;
        for band in self.store.turn.clone() {
            if self.store.bands[band].next_place() == self.store.next_place {
                self.list_row(band)?;
            }
            // (the first of the two that there is)
            next_place = [next_place, self.store.bands[band].next_place()].into_iter().flatten().min();
        }
        self.store.next_place = next_place;
        Ok(true)
    }

    /// Lists the next row of blocks of a band.
    fn list_row(&mut self, band: usize) -> Result<(), Full> {
        let store = &mut *self.store;
        let reading = &mut store.bands[band];
        let own = &reading.of;
        let packets = &self.tiles[own.tile];
        let resolution = packets.geometry.resolution(own.component, own.resolution as u32);
        let row = reading.listed;
        let end = resolution.block_row_start(own.band, row + 1);
        let rows = std::mem::replace(&mut reading.next_row, end)..end;
        reading.listed += 1;

        if store.free_strips.is_empty() {
            // (and its number in the other list)
            pay(&mut store.memory, 2 * size_of::<u32>())?;
            grow(&mut store.strips, &mut store.memory)?;
            store.free_strips.push(store.strips.len() as u32);
            store.strips.push(Strip::default());
        }
        let number = store.free_strips[store.free_strips.len() - 1];
        let strip = &mut store.strips[number as usize];
        strip.runs.clear();
        let (mut count, mut width, mut bits, mut is_done) = (0, 0u32, 0, Ok(()));
        let mut add = |block: Block| {
            match strip.runs.last_mut() {
                Some(run) if run.column + run.width == block.column => run.width += u32::from(block.width),
                _ => {
                    grow(&mut strip.runs, &mut store.memory)?;
                    strip.runs.push(Run {
                        column: block.column,
                        width: block.width.into(),
                    });
                }
            }
            bits = bits.max(own.shape((block.width, block.height, block.planes)).bits());
            grow(&mut store.listed, &mut store.memory)?;
            store.listed.push(Listed {
                band: band as u32,
                strip: number,
                column: width,
                width: block.width,
                height: block.height,
                planes: block.planes,
                passes: block.passes,
                is_alone: !own.is_common(&block) || (block.width <= NARROW && block.length <= SHORT),
                length: block.length,
                start: block.start,
                is_joined: false,
                last: block.last,
            });
            width += u32::from(block.width);
            count += 1;
            Ok(())
        };
        packets.block_row(own.component, own.resolution, own.band, row, &mut |block| {
            if is_done.is_ok() {
                is_done = add(block);
            }
        });
        is_done?;
        // a row where no block holds anything takes nothing
        if count == 0 {
            return Ok(());
        }
        let size = width as usize * rows.len();
        let samples = store.spare.zeros(bits, size, &mut store.memory)?;
        store.free_strips.pop();
        let strip = &mut store.strips[number as usize];
        (strip.rows, strip.next, strip.left) = (rows, NO_STRIP, count);
        (strip.samples, strip.width) = (samples, width as usize);
        if reading.first_strip == NO_STRIP {
            reading.first_strip = number;
        } else {
            store.strips[reading.last_strip as usize].next = number;
        }
        reading.last_strip = number;
        Ok(())
    }

    /// Decodes the blocks that will be asked next.
    fn decode_some(&mut self) -> Result<(), Full> {
        let store = &mut *self.store;
        if 2 * store.decoded >= store.listed.len() {
            store.listed.drain(..store.decoded);
            store.decoded = 0;
        }
        while self.store.listed.len() < self.store.decoded + BATCH && self.list()? {}

        let mut listed = std::mem::take(&mut self.store.listed);
        let end = (self.store.decoded + BATCH).min(listed.len());
        let blocks = &mut listed[self.store.decoded..end];
        // a machine without enough blocks for its lanes takes the narrow ones slower than the other decoder, however long they are
        let is_for_lanes = are_many(blocks.iter().filter(|block| !block.is_alone).map(|block| block.length));
        for block in blocks.iter_mut() {
            block.is_alone |= !is_for_lanes && block.width <= NARROW;
        }
        // the longest first: many blocks decoded side by side then end together
        blocks.sort_unstable_by_key(|block| (block.is_alone, Reverse(block.length)));
        let (jobs, alone) = blocks.split_at_mut(blocks.partition_point(|block| !block.is_alone));
        let is_done = self.decode_alone(alone).and_then(|()| self.decode_by_machine(jobs));
        (self.store.listed, self.store.decoded) = (listed, end);
        is_done
    }

    fn decode_alone(&mut self, blocks: &[Listed]) -> Result<(), Full> {
        let store = &mut *self.store;
        for block in blocks {
            let band = &store.bands[block.band as usize].of;
            let shape = band.shape((block.width, block.height, block.planes));
            let needed = BlockDecoder::memory(&shape, block.passes.into(), block.length, block.start.is_none());
            for (paid, needed) in store.decoder_memory.iter_mut().zip(needed) {
                pay(&mut store.memory, needed.saturating_sub(*paid))?;
                *paid = needed.max(*paid);
            }
            let packets = &self.tiles[band.tile];
            let pieces = packets.pieces(shape.style, block.last);
            store.has_damage |= !store.decoder.decode(&shape, packets.bytes(self.file), pieces);
            let strip = &mut store.strips[block.strip as usize];
            strip.left -= 1;
            strip.write_decoded(&store.decoder, band.is_lossless, block.column as usize);
        }
        Ok(())
    }

    fn decode_by_machine(&mut self, blocks: &mut [Listed]) -> Result<(), Full> {
        if blocks.is_empty() {
            return Ok(());
        }
        self.join(blocks)?;
        let (store, tiles, file) = (&mut *self.store, self.tiles, self.file);
        if store.cells.len() < blocks.len() {
            let more = blocks.len() - store.cells.len();
            pay(&mut store.memory, more * size_of::<Cell>())?;
            store.cells.reserve_exact(more);
            store.cells.resize(blocks.len(), Cell::default());
        }
        let cells = store.cells.as_mut_ptr();
        let bands = &store.bands;
        let job = |(index, block): (usize, &Listed)| {
            let band = &bands[block.band as usize].of;
            let bytes = if block.is_joined {
                &store.joined[..]
            } else {
                tiles[band.tile].bytes(file)
            };
            // (a machine may take a copy of them)
            let most = most_bytes(usize::from(block.width) * usize::from(block.height), block.passes.into());
            Job {
                data: &bytes[block.start.unwrap_or(0)..][..block.length.min(most)],
                w: block.width as u8,
                h: block.height as u8,
                band: band.shape.band,
                planes: block.planes as u8,
                passes: block.passes as u8,
                lossless: band.is_lossless,
                // SAFETY: there are as many cells as jobs.
                out: unsafe { cells.add(index) },
            }
        };
        let jobs: Vec<Job> = blocks.iter().enumerate().map(job).collect();
        let strips = &mut store.strips;
        let mut done = |index: usize, map: u64| {
            let block = &blocks[index];
            // SAFETY: the job of that cell is over, and nothing else touches it until the end of the run.
            let cell = unsafe { &(*cells.add(index)).0 };
            let strip = &mut strips[block.strip as usize];
            strip.left -= 1;
            strip.write_cell(cell, map, (block.width.into(), block.height.into()), block.column as usize);
        };
        // SAFETY: each job has a cell of its own, that nothing else holds until the end of the run.
        unsafe { self.machine.run(&jobs, &mut done) };
        Ok(())
    }

    /// Puts together the bytes of the blocks that have them in several places.
    fn join(&mut self, blocks: &mut [Listed]) -> Result<(), Full> {
        let store = &mut *self.store;
        store.joined.clear();
        let length = blocks.iter().filter(|block| block.start.is_none()).map(|block| block.length).sum();
        if store.joined.capacity() < length {
            // (never both at a time)
            store.memory += std::mem::take(&mut store.joined).capacity();
            pay(&mut store.memory, length)?;
            store.joined.reserve_exact(length);
        }
        for block in blocks.iter_mut().filter(|block| block.start.is_none()) {
            let band = &store.bands[block.band as usize].of;
            let packets = &self.tiles[band.tile];
            (block.start, block.is_joined) = (Some(store.joined.len()), true);
            for (place, _) in packets.pieces(band.shape.style, block.last) {
                store.joined.extend_from_slice(&packets.bytes(self.file)[place]);
            }
        }
        Ok(())
    }
}
