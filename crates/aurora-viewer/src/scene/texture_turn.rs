//! The turn of a texture, among those that wait for a worker to decode them
//! and among the pictures that wait for the GPU.
//!
//! Firestorm ranks them by the area that they cover on screen, and so did
//! we. At a return to a known place, where the disk cache gives everything at
//! once, the largest pictures then filled the staging memory while three
//! textures in four, which weigh a thirtieth of the whole, stayed grey behind
//! them for two seconds. What goes first now is what shows the most for what
//! it costs: its side on screen, for each byte. (Not its area: a sign that
//! one reads counts for as much as a stretch of the ground.) And while more
//! waits than the workers do in a frame or two, a large texture that shows
//! nothing is made small first, for a sixteenth of the cost
//! ([`first_level`]).

use std::cmp::Ordering;

/// Its turn: the greatest goes first.
#[derive(Clone, Copy, Debug, Default)]
pub struct Turn {
    /// The images of the interface, our own avatar and what a window shows:
    /// before the world.
    pub ahead: bool,
    /// It still shows its placeholder.
    pub first: bool,
    /// Its side on screen, in pixels; 0 while it is not known.
    pub pixels: f32,
    /// What it costs, in bytes of staging memory ([`decode_cost`],
    /// [`upload_cost`]).
    pub cost: u64,
    /// Among equals, the smallest goes first.
    pub seq: u64,
}

/// Sides on screen that make a difference, in pixels. What is not seen, or
/// not known yet, still has a turn; what covers the screen has one like the
/// others.
const SIDES: (f32, f32) = (8.0, 4096.0);

/// What a worker does for the smallest decode takes as long as so many bytes
/// more.
const DECODE: u64 = 4 << 10;

/// The frame copies 24 MB, or gives one to three milliseconds, and each copy
/// takes three microseconds of that, whatever its size: as long as so many
/// bytes.
const UPLOAD: u64 = 64 << 10;

/// From so many bytes on for each worker, what waits is long to see to: a
/// fiftieth of a second on a recent processor.
const LONG: u64 = 3 << 19;

/// A picture of more bytes than this is worth making small first: BC7 blocks
/// of 512 pixels a side.
const LARGE: u64 = 100 << 10;

/// The cost of a decode that takes `staged` bytes of staging memory and is
/// made from `read` bytes of a JPEG 2000 file, or from the record of the disk
/// cache (0). A byte of the file takes a worker as long as eight of the
/// others: made from its file, a picture takes three times as long.
pub fn decode_cost(staged: u64, read: usize) -> u64 {
    staged + 8 * read as u64 + DECODE
}

/// The cost of an upload of `bytes`, for the frame.
pub fn upload_cost(bytes: u64) -> u64 {
    bytes + UPLOAD
}

/// The level to make now of a texture that shows nothing, for its level
/// `level` of `staged` bytes: two coarser, down to `coarsest`, when it is a
/// large one and `waiting` bytes wait for that many `workers`. Its own level
/// comes after everything shows something.
pub fn first_level(level: u8, coarsest: u8, staged: u64, (waiting, workers): (u64, usize)) -> u8 {
    if staged > LARGE && waiting > LONG * workers.max(1) as u64 {
        (level + 2).min(coarsest).max(level)
    } else {
        level
    }
}

impl Turn {
    /// What goes before the rest: the interface, then what is seen and still
    /// shows its placeholder.
    fn rank(&self) -> (bool, bool) {
        (self.ahead, self.first && self.pixels > 0.0)
    }

    /// What it shows for what it costs.
    fn worth(&self) -> f32 {
        // (what is not on screen after all that is; a NaN is not)
        if self.pixels > 0.0 {
            self.pixels.clamp(SIDES.0, SIDES.1) / self.cost.max(1) as f32
        } else {
            0.0
        }
    }

    /// The same decode, one level coarser.
    pub fn coarser(&mut self) {
        self.cost = self.cost.saturating_sub(DECODE) / 4 + DECODE;
    }
}

impl Ord for Turn {
    fn cmp(&self, o: &Self) -> Ordering {
        self.rank()
            .cmp(&o.rank())
            .then_with(|| self.worth().total_cmp(&o.worth()))
            .then_with(|| o.seq.cmp(&self.seq))
    }
}

impl PartialOrd for Turn {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl PartialEq for Turn {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o).is_eq()
    }
}

impl Eq for Turn {}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(first: bool, pixels: f32, cost: u64) -> Turn {
        Turn {
            first,
            pixels,
            cost,
            ..Default::default()
        }
    }

    #[test]
    fn what_shows_the_most_for_its_cost_goes_first() {
        let sign = turn(true, 90.0, decode_cost(5_600, 0));
        let wall = turn(true, 900.0, decode_cost(1_398_000, 0));
        assert!(sign > wall, "a sign before the wall behind it");
        // made small first, the wall goes before the sign
        let small = turn(true, 900.0, decode_cost(1_398_000 / 16, 0));
        assert!(small > sign);
        // the same picture costs more from its file, and shows as much
        assert!(turn(true, 90.0, decode_cost(5_600, 3_000)) < sign);
        // among equal ones, the largest on screen
        assert!(turn(true, 91.0, sign.cost) > sign);
    }

    #[test]
    fn a_placeholder_comes_before_a_blurred_picture_and_the_interface_before_the_world() {
        let blurred = turn(false, 4000.0, 1);
        let grey = turn(true, 1.0, 1 << 30);
        assert!(grey > blurred);
        // (six in ten of those that nothing shows at an arrival never are)
        let unseen = turn(true, 0.0, 1);
        assert!(blurred > unseen && turn(false, 1.0, 1 << 30) > unseen);
        let ours = Turn {
            ahead: true,
            ..turn(false, 0.0, 1 << 30)
        };
        assert!(ours > grey);
        assert!(Turn { ahead: true, ..grey } > ours);
    }

    #[test]
    fn equal_ones_go_in_the_order_they_came() {
        let nth = |seq| Turn {
            seq,
            ..turn(true, 100.0, 1000)
        };
        assert!(nth(1) > nth(2) && nth(3) == nth(3));
        assert_eq!(turn(true, 1.0, 1000), turn(true, 7.0, 1000));
        assert_eq!(turn(true, 5000.0, 1000), turn(true, f32::INFINITY, 1000));
    }

    #[test]
    fn every_figure_has_its_place() {
        // (a heap whose order contradicts itself loses its way)
        let sides = [f32::NAN, f32::NEG_INFINITY, -1.0, 0.0, 8.0, 64.0, 1e9, f32::INFINITY];
        let costs = [0, 1, DECODE, 1 << 20, u64::MAX];
        let mut all = Vec::new();
        for first in [false, true] {
            for pixels in sides {
                all.extend(costs.map(|cost| turn(first, pixels, cost)));
            }
        }
        for a in &all {
            for b in &all {
                assert_eq!(a.cmp(b), b.cmp(a).reverse());
                for c in &all {
                    assert!(!(a <= b && b <= c) || a <= c, "{a:?} {b:?} {c:?}");
                }
            }
        }
        // what is not on screen comes last, however little it costs
        for nowhere in [f32::NAN, -1.0, 0.0] {
            assert!(turn(true, nowhere, 1) < turn(true, 1.0, 1 << 30));
        }
    }

    #[test]
    fn a_large_one_is_made_small_first_while_much_waits() {
        let full = 1_398_000;
        assert_eq!(first_level(0, 5, full, (LONG * 22 + 1, 22)), 2);
        assert_eq!(first_level(0, 5, full, (LONG * 22, 22)), 0, "a frame or two of work");
        assert_eq!(first_level(0, 5, LARGE, (u64::MAX, 22)), 0, "nothing to gain");
        // two workers are soon late; none is counted as one
        assert_eq!(first_level(1, 5, full, (LONG * 3, 2)), 3);
        assert_eq!(first_level(1, 5, full, (LONG * 2, 0)), 3);
        // no coarser than the file has
        assert_eq!(first_level(0, 1, full, (u64::MAX, 1)), 1);
        assert_eq!(first_level(3, 1, full, (u64::MAX, 1)), 3);
    }

    #[test]
    fn a_coarser_level_costs_a_quarter() {
        let mut turn = turn(true, 1.0, decode_cost(64_000, 2_000));
        turn.coarser();
        assert_eq!(turn.cost, decode_cost(16_000, 500));
        turn.cost = 0;
        turn.coarser();
        assert_eq!(turn.cost, DECODE);
    }
}
