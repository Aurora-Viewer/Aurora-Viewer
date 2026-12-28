//! What is kept of a texture between two visits: the headers of its file and the samples of its blocks in their dense form
//! (`samples`), the smallest picture first, so that the start of a record is all that a small picture needs.
//!
//! ```text
//! 4 bytes        "DSE" and the version. Neither a codestream (FF 4F) nor a JP2 file (00 00) starts so.
//! 1 byte         the resolutions that it holds, 1 to 17
//! 1 byte         the finer ones that the file had, and that it does not hold: how often its finest picture is halved
//! 1 byte         the resolutions that are complete, from the coarsest one on: a file may have stopped before its last packet
//! 1 byte         the length of the headers
//! 4 bytes each   for every resolution, the coarsest one first: where it ends, from the start of the record, the lowest byte first
//! headers        FF 4F, the SIZ, COD and QCD of the file up to the last byte that counts, FF 90: read by the code that reads a file
//! then, for every resolution:
//!   3 bytes      for each place of the grid of blocks, by component (4 at most), band, row and column: the length of the dense form of
//!                the block (2 bytes, 0 for none) and its bit-planes
//!   blocks       their dense forms, in the same order
//! ```
//! A file whose blocks hold next to nothing, a picture of one colour for one, is its own record when it is whole: it starts with FF 4F, it
//! gives every size, and it is decoded as fast as its samples would be read.
//!
//! Here is how a record starts. Its headers and its grid are those of a file: `file` writes the rest and reads it.

#[cfg(test)]
mod tests;

pub(crate) use crate::bands::RESOLUTIONS;
use crate::codestream::markers::{EOC, SIZ, SOC, SOT, word};
use std::ops::Range;

/// The version. The records of another one count as no record at all. A new one is due when the bytes of a record change, and also when a
/// fault of the block decoders is corrected: the samples of a record are what they gave.
const VERSION: u8 = 2;
const MARK: [u8; 4] = [b'D', b'S', b'E', VERSION];

/// Bytes before the ends of the resolutions.
const FIXED: usize = 8;

/// So many bytes, or the whole record if it is shorter, are enough for [`useful`] and [`head`].
pub const START: usize = FIXED + 4 * RESOLUTIONS + 255;

/// The start of a record.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Start {
    /// The resolutions that it holds, and the finer ones that it does not.
    pub held: usize,
    pub discard: usize,
    /// How many of the first ones are complete.
    pub complete: usize,
    /// The length of the headers.
    pub headers: usize,
    /// Where each resolution ends. A damaged record may say more than its length.
    pub ends: [u32; RESOLUTIONS],
}

impl Start {
    /// Whether these bytes start as a record of this version does.
    pub fn marks(bytes: &[u8]) -> bool {
        bytes.starts_with(&MARK)
    }

    /// Whether they start as a record of any version does, and so as no file. Whoever reads files has to refuse them: the headers of one
    /// are in them, further on, where the general decoder would find them behind what it takes for damaged bytes, and make another picture.
    pub fn marks_any(bytes: &[u8]) -> bool {
        bytes.starts_with(&MARK[..3])
    }

    /// None: these bytes are not the start of a record. The resolutions end one after the other, the first one after the headers.
    pub fn read(bytes: &[u8]) -> Option<Start> {
        let rest = bytes.strip_prefix(&MARK)?;
        let (&[held, discard, complete, headers], rest) = rest.split_first_chunk()?;
        let mut start = Start {
            held: held.into(),
            discard: discard.into(),
            complete: complete.into(),
            headers: headers.into(),
            ends: [0; RESOLUTIONS],
        };
        let is_possible = start.held > 0 && start.held + start.discard <= RESOLUTIONS && start.complete <= start.held;
        let ends = rest.get(..4 * start.held).filter(|_| is_possible)?;
        for (to, from) in start.ends.iter_mut().zip(ends.as_chunks().0) {
            *to = u32::from_le_bytes(*from);
        }
        let ends = &start.ends[..start.held];
        (ends[0] as usize >= start.head().end && ends.is_sorted()).then_some(start)
    }

    /// Writes it at the start of `out`, up to where the headers go.
    pub fn write(&self, out: &mut [u8]) {
        out[..4].copy_from_slice(&MARK);
        out[4..FIXED].copy_from_slice(&[self.held, self.discard, self.complete, self.headers].map(|number| number as u8));
        let ends = out[FIXED..].as_chunks_mut().0;
        for (to, from) in ends.iter_mut().zip(&self.ends[..self.held]) {
            *to = from.to_le_bytes();
        }
    }

    /// Where the headers are.
    pub fn head(&self) -> Range<usize> {
        let start = FIXED + 4 * self.held;
        start..start + self.headers
    }

    /// Where a resolution is, one of those that it holds.
    pub fn resolution(&self, resolution: usize) -> Range<usize> {
        let start = if resolution == 0 {
            self.head().end
        } else {
            self.ends[resolution - 1] as usize
        };
        start..self.ends[resolution] as usize
    }
}

/// How many of its first bytes a picture halved `discard` times needs of a record; all of them for the finest one that it has. These bytes
/// are a record too, for that picture and the smaller ones. `start`: its first [`START`] bytes, or more.
///
/// None: this is not a record, or it has no picture so fine. A damaged record may say up to 4 GB: whoever cuts one there takes no more than
/// it has.
pub fn useful(start: &[u8], discard: usize) -> Option<usize> {
    if is_file(start) {
        return end_of_file(start);
    }
    let start = Start::read(start)?;
    let finer = discard.checked_sub(start.discard)?;
    Some(start.ends[(start.held - 1).saturating_sub(finer)] as usize)
}

/// What a record is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Head {
    /// Those of the whole picture, not halved: the files that have a record start at the origin.
    pub width: usize,
    pub height: usize,
    /// 1 to 5.
    pub components: usize,
    /// How many times the finest picture that it has is halved.
    pub discard: usize,
    /// Whether the file had all the bytes of that picture.
    pub complete: bool,
}

/// `start` as for [`useful`]. None: this is not a record.
pub fn head(start: &[u8]) -> Option<Head> {
    let (headers, discard, complete) = if is_file(start) {
        end_of_file(start)?;
        (start, 0, true)
    } else {
        let read = Start::read(start)?;
        (start.get(read.head())?, read.discard, read.complete == read.held)
    };
    // after its marker the segment has its length, its capabilities, 8 sizes and places, and the number of components
    let sizes = headers.get(4..).filter(|_| is_file(headers))?;
    let long = |at: usize| Some(u32::from_be_bytes(*sizes.get(at..)?.first_chunk()?) as usize);
    Some(Head {
        width: long(4)?,
        height: long(8)?,
        components: word(sizes, 36)?.into(),
        discard,
        complete,
    })
}

/// Whether `bytes`, a file, is its own record: whole, and as long as its start says.
pub(crate) fn whole(bytes: &[u8]) -> bool {
    let start = &bytes[..bytes.len().min(START)];
    is_file(start) && bytes.ends_with(&EOC.to_be_bytes()) && end_of_file(start) == Some(bytes.len())
}

/// Whether these bytes start as a codestream does, with its sizes.
fn is_file(start: &[u8]) -> bool {
    word(start, 0) == Some(SOC) && word(start, 2) == Some(SIZ)
}

/// The length of a codestream that ends with its first tile-part, by its start. None: the part does not say its length, or it starts
/// further on.
fn end_of_file(start: &[u8]) -> Option<usize> {
    let mut at = 2;
    loop {
        if word(start, at)? == SOT {
            // its length and the number of the tile, then the length of the part from here; the end of the codestream is two bytes more
            let part = u32::from_be_bytes(*start.get(at + 6..)?.first_chunk()?) as usize;
            return Some(at + part + 2).filter(|end| *end > at + 14);
        }
        at += 2 + usize::from(word(start, at + 2)?);
    }
}
