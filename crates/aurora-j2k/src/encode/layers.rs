//! Which passes go into which layer.
//!
//! A pass is worth the error that it takes off for each of its bytes: its slope. The best file of a size has the passes above one slope,
//! block by block up to a corner of the convex hull of error against bytes. So the corners of all blocks are sorted by slope, and the
//! layers are filled with them, the steepest first.
//!
//! In a small file, all that is left may be too large for the end of the last layer. Some blocks are then coded a little further, and what
//! that gives is only used there: all else has its place before.

use super::packets::Packets;
use super::passes::MOST_PASSES;
use std::ops::Range;

#[cfg(test)]
mod tests;

/// What the headers of a file take, more or less: some bytes for each block that is in it, some for each of its passes and each layer of
/// the file, and a byte for each packet. Fitted on 356 files from 16 x 16 pixels up, whose sizes it gives within a hundredth (2026-12-23).
pub const A_BLOCK: f64 = 2.1;
pub const A_PASS_IN_A_LAYER: f64 = 0.043;
pub const A_PACKET: f64 = 1.05;

/// Where a layer may stop in a block: a corner of the convex hull of its error against its bytes.
#[derive(Clone, Copy, Debug)]
pub struct Corner {
    /// How much each byte since the corner before takes off the error.
    pub slope: f32,
    pub bytes: u32,
    pub passes: u8,
    /// Whether it is only there to fill the end of a file.
    pub late: bool,
}

/// Appends the corners of a block, whose first passes need `lengths` bytes, and each take one of `gains` off the error. `layers`: those of
/// the file, whose headers a pass has its part of. `settled`: if the passes after the first so many are only there to fill the end of a
/// file, that number. The corners of the others are then the same as without them.
pub fn corners(lengths: &[u32], gains: impl Iterator<Item = f64>, layers: usize, settled: Option<usize>, to: &mut Vec<Corner>) {
    #[derive(Clone, Copy, Default)]
    struct Point {
        /// Bytes, with those of the headers.
        cost: f64,
        gain: f64,
        passes: u8,
    }
    // (no pass at all, then each of those that a block may have)
    let mut hull = [Point::default(); 1 + MOST_PASSES];
    let mut corners = 1;
    // how many of them stay, whatever comes
    let mut early = 1;
    let (mut gain, mut headers, mut before) = (0.0, A_BLOCK, 0);
    for (pass, (&bytes, more)) in lengths.iter().zip(gains).enumerate() {
        if settled == Some(pass) {
            early = corners;
        }
        gain += more;
        // (a pass without a byte of its own comes for nothing with the one before)
        if bytes > before {
            headers += A_PASS_IN_A_LAYER * layers as f64;
        }
        before = bytes;
        if gain <= hull[corners - 1].gain {
            continue;
        }
        let point = Point {
            cost: f64::from(bytes) + headers,
            gain,
            passes: pass as u8 + 1,
        };
        // the last corner stays if it is above the line from the one before it to this point
        while corners > early {
            let (first, last) = (hull[corners - 2], hull[corners - 1]);
            if (last.gain - first.gain) * (point.cost - first.cost) > (point.gain - first.gain) * (last.cost - first.cost) {
                break;
            }
            corners -= 1;
        }
        hull[corners] = point;
        corners += 1;
    }
    to.extend(hull[..corners].windows(2).enumerate().map(|(i, two)| Corner {
        slope: ((two[1].gain - two[0].gain) / (two[1].cost - two[0].cost)) as f32,
        bytes: lengths[usize::from(two[1].passes) - 1],
        passes: two[1].passes,
        late: settled.is_some() && i + 1 >= early,
    }));
}

/// What a block has from one corner to the next.
#[derive(Clone, Copy)]
struct Piece {
    slope: f32,
    block: u32,
    /// Where it ends.
    bytes: u32,
    passes: u8,
    /// Passes before it.
    after: u8,
    taken: bool,
}

/// Once a piece does not fit, smaller ones that are not much worse still may: this many tries, down to this part of its slope.
const TRIES: usize = 200;
pub const MUCH_WORSE: f32 = 0.25;

/// Fills the layers of a file.
pub struct Layers {
    /// The steepest first, then in the same order those that are only there to fill the end of the file, from `late` on.
    pieces: Vec<Piece>,
    late: usize,
    /// The layers before have taken all those before this one.
    start: usize,
    /// Those that the layer under way has taken.
    taken: Vec<u32>,
}

impl Layers {
    /// Those of a file whose blocks have these corners.
    pub fn new<'a>(blocks: impl Iterator<Item = &'a [Corner]>) -> Self {
        let (mut unsorted, mut keys, mut early) = (vec![], vec![], 0);
        for (block, corners) in blocks.enumerate() {
            let mut after = 0;
            for corner in corners {
                // (slopes are above zero: their bits are in the same order as they are; those that are the same stay in the order of the
                // blocks)
                let order = u32::from(corner.late) << 31 | (i32::MAX as u32 - corner.slope.to_bits());
                keys.push(u64::from(order) << 32 | unsorted.len() as u64);
                early += usize::from(!corner.late);
                unsorted.push(Piece {
                    slope: corner.slope,
                    block: block as u32,
                    bytes: corner.bytes,
                    passes: corner.passes,
                    after,
                    taken: false,
                });
                after = corner.passes;
            }
        }
        keys.sort_unstable();
        Layers {
            pieces: keys.into_iter().map(|key| unsorted[key as u32 as usize]).collect(),
            late: early,
            start: 0,
            taken: vec![],
        }
    }

    /// Adds the best pieces to the layer under way, as long as it takes `room` bytes at most. Tells whether there was any. `is_last`: this
    /// is where the file ends.
    pub fn fill(&mut self, packets: &mut Packets, room: usize, is_last: bool) -> bool {
        // what the layers before have taken is over
        self.start += self.pieces[self.start..].iter().take_while(|piece| piece.taken).count();
        self.taken.clear();
        self.take(self.start..self.late, packets, room);
        if is_last {
            self.take(self.late..self.pieces.len(), packets, room);
        }
        !self.taken.is_empty()
    }

    /// Adds the best ones of these.
    fn take(&mut self, pieces: Range<usize>, packets: &mut Packets, room: usize) {
        let (mut tries, mut least) = (TRIES, 0.0);
        for i in pieces {
            let piece = &mut self.pieces[i];
            // (a piece whose block has stopped before it did not fit: those after it wait)
            if piece.taken || packets.passes(piece.block as usize) != piece.after {
                continue;
            }
            if piece.slope < least || tries == 0 {
                break;
            }
            if packets.add(piece.block as usize, piece.passes, piece.bytes, room) {
                piece.taken = true;
                self.taken.push(i as u32);
            } else {
                if tries == TRIES {
                    least = piece.slope * MUCH_WORSE;
                }
                tries -= 1;
            }
        }
    }

    /// What `fill` has taken goes back.
    pub fn undo(&mut self) {
        self.taken.iter().for_each(|&i| self.pieces[i as usize].taken = false);
    }
}
