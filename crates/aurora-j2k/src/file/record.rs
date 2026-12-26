//! A texture between two visits: its record, written from the samples of its blocks and read in place of its file.
//!
//! A record holds the headers of the file, as far as they count, and for each resolution the samples of its blocks in their dense form
//! ([`samples`]). [`crate::record`] knows how it starts; what needs the grid of the blocks is here: the tables that say what lies at each
//! place of it. A file whose blocks hold next to nothing, a picture of one colour for one, is its own record.

#[cfg(test)]
mod tests;

use super::profile::Header;
use super::{Refusal, Texture};
use crate::bands::Content;
use crate::codestream::markers::{COD, QCD, SIZ, SOC, SOT};
use crate::codestream::{Codestream, SIZ_BODY};
use crate::record::{self, RESOLUTIONS, Start};
use crate::samples;

/// Bytes of a table for each place of the grid: the length of the dense form of its block, 0 for none, and its bit-planes.
const ENTRY: usize = 3;

const DAMAGED: Refusal = Refusal("a damaged record");

/// Where the dense form of a block is in a record: nowhere, if it has no byte.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InRecord {
    at: u32,
    length: u32,
}

impl InRecord {
    pub fn is_there(self) -> bool {
        self.length > 0
    }

    /// Its bytes, if `record` has them.
    pub fn of(self, record: &[u8]) -> Option<&[u8]> {
        let form = record.get(self.at as usize..)?.get(..self.length as usize)?;
        self.is_there().then_some(form)
    }
}

impl Texture {
    /// Reads a record, or its beginning up to what [`record::useful`] says, as [`Texture::read`] reads a file. It gives the picture that
    /// the bytes of the file gave when it was written, `is_complete` included, and the smaller ones. Its blocks are then not to be decoded:
    /// they are in the record ([`Texture::kept`]).
    pub fn read_record(&mut self, bytes: &[u8], discard: usize) -> Result<(), Refusal> {
        let read = self.read_tables(bytes, discard);
        if read.is_err() {
            self.clear();
        }
        read
    }

    fn read_tables(&mut self, bytes: &[u8], discard: usize) -> Result<(), Refusal> {
        self.clear();
        if u32::try_from(bytes.len()).is_err() {
            return Err(DAMAGED);
        }
        let start = Start::read(bytes).ok_or(DAMAGED)?;
        let headers = bytes.get(start.head()).ok_or(DAMAGED)?;
        let stream = Codestream::read_main_header(headers).map_err(|_| DAMAGED)?;
        let header = Header::of(&stream)?;
        if start.held + start.discard != header.levels + 1 {
            return Err(DAMAGED);
        }
        let discard = discard.min(header.levels);
        if discard < start.discard {
            return Err(Refusal("a finer picture than the record has"));
        }
        self.lay_out(&header, discard, bytes.len())?;
        self.is_record = true;

        self.packets.begin(&self.grid);
        let depth = self.layout.shape.levels;
        for resolution in 0..=depth {
            self.read_table(bytes, &start, resolution)?;
        }
        self.packets.whole_resolutions = start.complete.min(depth + 1);
        self.is_complete = self.packets.whole_resolutions > depth;
        self.is_full = self.is_complete;
        self.list(bytes, Some(0))
    }

    /// What the table of a resolution says of its blocks, in place of the packets.
    fn read_table(&mut self, bytes: &[u8], start: &Start, resolution: usize) -> Result<(), Refusal> {
        let components = self.layout.shape.components;
        let bands = self.grid.of_resolution(resolution);
        let places = components * bands.iter().map(|band| band.across * band.down).sum::<usize>();
        let part = start.resolution(resolution);
        let table = bytes.get(part.clone()).and_then(|part| part.get(..ENTRY * places)).ok_or(DAMAGED)?;
        let mut entries = table.as_chunks::<ENTRY>().0.iter();
        let mut at = part.start + ENTRY * places;
        for component in 0..components {
            self.packets.has_come[component][resolution] = true;
            for band in bands {
                let first = component * self.grid.blocks + band.first;
                for block in first..first + band.across * band.down {
                    let (length, planes) = entries.next().map(read_entry).ok_or(DAMAGED)?;
                    if length > samples::MOST || planes > band.most_planes || (length == 0) != (planes == 0) {
                        return Err(DAMAGED);
                    }
                    self.packets.take_kept_block(block, planes, at, length);
                    at += length;
                }
            }
        }
        if at == part.end { Ok(()) } else { Err(DAMAGED) }
    }

    /// The dense form of a block of a record. `bytes`: as given to [`Texture::read_record`].
    pub fn kept<'a>(&self, bytes: &'a [u8], block: usize) -> Option<&'a [u8]> {
        let block = self.blocks.get(block).filter(|_| self.is_record)?;
        bytes.get(block.at as usize..)?.get(..block.length as usize)
    }

    /// The record of what was read from `file`, whole or cut: it gives this picture again, and the smaller ones. `form` gives the dense
    /// form of a block ([`samples::write`]). It is the file itself, for every size, where that one is as good.
    ///
    /// Only the fast path reads a record. So there is none, `None`, of a block without a dense form, nor of a picture that is so large, for
    /// what it holds, that its record would be refused; and there should be none of one whose smaller sizes are not for the fast path
    /// ([`StripMaker::is_beyond_when_halved`](crate::bands::StripMaker::is_beyond_when_halved)).
    pub fn record<'a>(&self, file: &[u8], form: impl Fn(usize) -> &'a [u8]) -> Option<Vec<u8>> {
        let has_form = |block: usize| (1..=samples::MOST).contains(&form(block).len());
        if self.is_record || self.strips().is_empty() || !(0..self.blocks.len()).all(has_form) {
            return None;
        }
        let stream = Codestream::read(file).ok()?;
        let header = Header::of(&stream).ok()?;
        let headers = kept_headers(file, &stream, &header)?;
        let mut start = Start {
            held: self.layout.shape.levels + 1,
            discard: self.discard,
            complete: self.packets.whole_resolutions,
            headers: headers.len(),
            ends: [0; RESOLUTIONS],
        };
        let mut size = start.head().end;
        for resolution in 0..start.held {
            let length = |content: Content| content.get().map_or(0, |(block, _)| form(block).len());
            size += self.places(resolution).map(|content| ENTRY + length(content)).sum::<usize>();
            start.ends[resolution] = u32::try_from(size).ok()?;
            if header.announces_too_much(header.levels - resolution, size) {
                return None;
            }
        }
        if self.is_as_good(file, size) {
            return Some(file.to_vec());
        }

        let mut record = Vec::with_capacity(size);
        record.resize(start.head().start, 0);
        start.write(&mut record);
        record.extend(headers);
        for resolution in 0..start.held {
            for content in self.places(resolution) {
                let (length, planes) = content.get().map_or((0, 0), |(block, planes)| (form(block).len(), planes));
                record.extend((length as u16).to_le_bytes());
                record.push(planes as u8);
            }
            for (block, _) in self.places(resolution).filter_map(Content::get) {
                record.extend_from_slice(form(block));
            }
        }
        debug_assert_eq!(record.len(), size, "it is as long as was said");
        Some(record)
    }

    /// What stands at every place of a resolution, in the order of a record.
    fn places(&self, resolution: usize) -> impl Iterator<Item = Content> {
        (0..self.layout.shape.components).flat_map(move |component| self.layout.contents_of(component, resolution).iter().copied())
    }

    /// Whether the file is as good as a record of `size` bytes: it is whole, shorter, and decoding it takes no longer than reading the
    /// samples would. Measured in December 2026: some 120 cycles a coded byte, one a pixel. Most of these files hold a single colour.
    fn is_as_good(&self, file: &[u8], size: usize) -> bool {
        let is_quick = 128 * file.len() <= (self.width() * self.height()).max(1 << 17);
        is_quick && file.len() < size && self.is_complete && record::whole(file)
    }

    /// Which blocks of what was read from `file` are in `record`, that an earlier picture of the same file has left: they need not be
    /// decoded again. `known` gets an entry for each block of [`Texture::blocks`]. `then`: the beginning of the file that the record was
    /// made from, read again for the size that the record is of. A block is the same if it had the passes then that it has now.
    ///
    /// That the record is of this file, and of that beginning, is the caller's word. If the headers are others, or other resolutions were
    /// whole, or a block has other bit-planes, it is not: false, and `known` is empty.
    pub fn known(&self, file: &[u8], record: &[u8], then: &Texture, known: &mut Vec<InRecord>) -> bool {
        known.clear();
        known.resize(self.blocks.len(), InRecord::default());
        let is_same = self.find_known(file, record, then, known).is_some();
        if !is_same {
            known.clear();
        }
        is_same
    }

    fn find_known(&self, file: &[u8], record: &[u8], then: &Texture, known: &mut [InRecord]) -> Option<()> {
        let start = Start::read(record).filter(|_| !self.is_record)?;
        if (start.discard, start.complete) != (then.discard, then.packets.whole_resolutions) {
            return None;
        }
        let stream = Codestream::read(file).ok()?;
        let header = Header::of(&stream).ok()?;
        if record.get(start.head())? != kept_headers(file, &stream, &header)? || start.held + start.discard != header.levels + 1 {
            return None;
        }
        for resolution in 0..start.held.min(self.layout.shape.levels + 1) {
            let part = start.resolution(resolution);
            let places = self.places(resolution).count();
            let table = record.get(part.clone())?.get(..ENTRY * places)?;
            let mut at = part.start + ENTRY * places;
            let contents = self.places(resolution).zip(then.places(resolution));
            for (entry, (here, there)) in table.as_chunks::<ENTRY>().0.iter().zip(contents) {
                let (length, planes) = read_entry(entry);
                let (block_then, planes_then) = there.get().unzip();
                if u32::from(planes) != planes_then.unwrap_or(0) {
                    return None;
                }
                // (a packet gives a block all its passes and all its bytes, or nothing: with as many passes, it had the same bytes)
                if let (Some((block, _)), Some(block_then)) = (here.get(), block_then)
                    && then.blocks[block_then].passes == self.blocks[block].passes
                {
                    known[block] = InRecord {
                        at: at as u32,
                        length: length as u32,
                    };
                }
                at += length;
            }
            if at != part.end {
                return None;
            }
        }
        Some(())
    }
}

/// The length and the bit-planes of an entry of a table.
fn read_entry(&[low, high, planes]: &[u8; ENTRY]) -> (usize, u8) {
    (usize::from(u16::from_le_bytes([low, high])), planes)
}

/// The headers of a file as its record has them: its sizes as they are, then the settings in force, wherever the file says them.
fn kept_headers(file: &[u8], stream: &Codestream, header: &Header) -> Option<Vec<u8>> {
    let sizes = file.get(stream.start + SIZ_BODY..)?.get(..36 + 3 * header.components)?;
    let [layers_high, layers_low] = (header.layers as u16).to_be_bytes();
    let coding = [
        // (what this path takes: no marker between the packets, one precinct a resolution, and further down blocks of 64 x 64)
        0,
        header.is_by_resolution.into(),
        layers_high,
        layers_low,
        header.has_colour_transform.into(),
        header.levels as u8,
        4,
        4,
        0,
        header.lossless.into(),
    ];
    let steps = header.quantiser.to_segment(3 * header.levels + 1);
    let mut headers = SOC.to_be_bytes().to_vec();
    for (marker, segment) in [(SIZ, sizes), (COD, &coding[..]), (QCD, &steps[..])] {
        headers.extend(marker.to_be_bytes());
        headers.extend((segment.len() as u16 + 2).to_be_bytes());
        headers.extend(segment);
    }
    headers.extend(SOT.to_be_bytes());
    Some(headers)
}
