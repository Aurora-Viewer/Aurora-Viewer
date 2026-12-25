//! Planes in which nothing happens.
//!
//! A block may have 290 planes in a few bytes. Behind the end of a segment, or when its encoder had nothing to say, every context soon
//! expects what comes: a decision then changes nothing but the interval, by a few units out of 32768. What a pass does is known beforehand,
//! if one knows how many decisions of each context it has: as long as the interval has room for them all, one subtraction does the pass.
//!
//! So the passes of the late planes count their decisions by context, a tile at a time, and take those of a tile together when they can.
//! And as long as nothing becomes significant, a pass has the very same decisions as the last one of its kind: it is passed over as a
//! whole.

use super::coder::{Arithmetic, Desk};
use super::samples::Samples;
use super::tables::{AGAIN, RUN, States};

/// The first plane to be looked at that way. Blocks of a usual depth never get there: they would pay for it, and gain nothing.
pub const DEEP: u32 = 16;

/// Decisions that tell whether samples become significant, by context.
#[derive(Clone, Copy, Default)]
pub struct Census {
    /// Samples told one by one.
    zeros: [u32; 9],
    /// Columns told as a whole.
    runs: u32,
}

impl Census {
    /// Those of a tile for the `samples` told one by one and the columns told as a `whole`.
    #[inline(always)]
    pub fn of<const BAND: usize>(significant: u64, samples: u64, whole: u64) -> Census {
        Census {
            zeros: by_context::<BAND>(significant).map(|context| (context & samples).count_ones()),
            runs: whole.count_ones(),
        }
    }

    #[inline(always)]
    pub fn add(&mut self, other: &Census) {
        for (count, more) in self.zeros.iter_mut().zip(other.zeros) {
            *count += more;
        }
        self.runs += other.runs;
    }

    /// Takes them all at once, if they are all likely to be zeros and the interval has room for them.
    #[inline(always)]
    pub fn take<A: Arithmetic>(&self, coder: &mut A, states: &States) -> bool {
        let (mut units, mut expected) = (0, 0);
        let mut count = |count: u32, state: u64| {
            units += u64::from(count) * (state >> 48);
            expected |= if count == 0 { 0 } else { state & 1 };
        };
        for (&some, &state) in self.zeros.iter().zip(states.zeros()) {
            count(some, state);
        }
        count(self.runs, states[RUN]);
        let is_likely = expected == 0 && units <= coder.room();
        if is_likely {
            coder.shrink(units);
        }
        is_likely
    }
}

/// The samples of a tile by their context: table D.1, for all of them at once. (Those that are significant are somewhere as well.)
#[inline(always)]
fn by_context<const BAND: usize>(significant: u64) -> [u64; 9] {
    // for each sample, whether one or two of its neighbours across are significant, and of those up and down
    let (left, right, up, down) = (significant << 6, significant >> 6, significant << 1, significant >> 1);
    let (one_across, two_across) = (left ^ right, left & right);
    let (one_down, two_down) = (up ^ down, up & down);
    // the corners: how many on the left, how many on the right
    let [a, b, c, d] = [up << 6, down << 6, up >> 6, down >> 6];
    let (one_left, two_left, one_right, two_right) = (a ^ b, a & b, c ^ d, c & d);
    let odd = one_left ^ one_right;
    let two_or_more = two_left | two_right | one_left & one_right;
    if BAND == 3 {
        let three_or_more = two_left & (one_right | two_right) | two_right & one_left;
        let two = two_or_more & !three_or_more;
        let one = odd & !two_or_more;
        let none = !(odd | two_or_more);
        // the sides: how many in all, two or more being the same
        let sides_one = (one_across ^ one_down) & !(two_across | two_down);
        let sides_two = two_across | two_down | one_across & one_down;
        let sides_none = !(sides_one | sides_two);
        return [
            none & sides_none,
            none & sides_one,
            none & sides_two,
            one & sides_none,
            one & sides_one,
            one & sides_two,
            two & sides_none,
            two & !sides_none,
            three_or_more,
        ];
    }
    let ((one_across, two_across), (one_down, two_down)) = if BAND == 1 {
        ((one_down, two_down), (one_across, two_across))
    } else {
        ((one_across, two_across), (one_down, two_down))
    };
    let corners = odd | two_or_more;
    let no_down = !(one_down | two_down);
    let no_across = !(one_across | two_across);
    let no_side = no_across & no_down;
    [
        no_side & !corners,
        no_side & odd & !two_or_more,
        no_side & two_or_more,
        no_across & one_down,
        no_across & two_down,
        one_across & no_down & !corners,
        one_across & no_down & corners,
        one_across & !no_down,
        two_across,
    ]
}

/// What the late planes of a block have shown so far.
#[derive(Default)]
pub struct Calm {
    /// The decisions of the last significance pass, and of the last clean-up.
    pub significance: Census,
    pub cleanup: Census,
    /// How many of these passes in a row have made nothing significant, up to now.
    quiet: u32,
    /// The pass under way has.
    pub has_new: bool,
    /// The last significance pass was passed over: which samples it has visited is written nowhere.
    is_unsaid: bool,
    /// Significant samples, once they have been counted.
    significant: Option<u32>,
}

impl Calm {
    /// Does pass `number` of a block without looking at its samples, if that can be; else it is to be made, and [`Calm::made`] to be told.
    pub fn pass_over<A: Arithmetic>(&mut self, coder: &mut A, states: &States, samples: &mut Samples, number: u32) -> bool {
        // The samples of the last pass of that kind, and their contexts, are those of this one when nothing has become significant since
        // that one began. A clean-up wants one pass more, the significance pass before that one: a sample that appears in it has neighbours
        // behind it, too late for that pass, which are left to that clean-up, and to no other.
        let is_done = match number % 3 {
            0 => self.quiet >= 3 && self.cleanup.take(coder, states),
            1 => self.quiet >= 2 && self.significance.take(coder, states),
            // (all that is significant was refined in the plane before, and has the same context now)
            _ => return self.quiet >= 3 && self.refine(coder, states, samples),
        };
        if is_done {
            if number.is_multiple_of(3) && !self.is_unsaid {
                samples.forget_visited();
            }
            self.quiet += 1;
            self.is_unsaid = number % 3 == 1;
        } else {
            self.say(samples);
            *self.census(number) = Census::default();
            self.has_new = false;
        }
        is_done
    }

    /// Pass `number` has been made, by the functions that count.
    pub fn made(&mut self, number: u32) {
        if number % 3 == 2 {
            return;
        }
        if self.has_new {
            (self.quiet, self.significant) = (0, None);
        } else {
            self.quiet += 1;
        }
    }

    /// Something else has made samples significant.
    pub fn forget(&mut self) {
        *self = Calm::default();
    }

    /// Writes which samples the last significance pass has visited, if it was passed over.
    pub fn say(&mut self, samples: &mut Samples) {
        if self.is_unsaid {
            samples.visit_neighbours();
            self.is_unsaid = false;
        }
    }

    fn census(&mut self, number: u32) -> &mut Census {
        if number.is_multiple_of(3) {
            &mut self.cleanup
        } else {
            &mut self.significance
        }
    }

    /// All the decisions of a refinement pass at once.
    fn refine<A: Arithmetic>(&mut self, coder: &mut A, states: &States, samples: &mut Samples) -> bool {
        let count = *self.significant.get_or_insert_with(|| samples.count_significant());
        let state = states[AGAIN];
        let units = u64::from(count) * (state >> 48);
        let is_likely = units <= coder.room();
        if is_likely {
            coder.shrink(units);
            if state & 1 != 0 {
                samples.refine_with_ones();
            }
        }
        is_likely
    }
}

/// The decisions of a tile, or of some, in a clean-up or a significance pass: they are counted, and taken at once if they can be.
#[inline(always)]
pub fn take<A: Arithmetic, const IS_CLEANUP: bool>(coder: &mut A, desk: &mut Desk, some: &Census) -> bool {
    let all = if IS_CLEANUP {
        &mut desk.calm.cleanup
    } else {
        &mut desk.calm.significance
    };
    all.add(some);
    some.take(coder, &desk.states)
}
