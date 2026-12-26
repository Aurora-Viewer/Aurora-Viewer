//! How much of the squared error each pass takes off, from the bits of the samples that it makes known.
//!
//! A decoder puts a sample in the middle of what it knows of it. So a pass that says that a sample is above `2^p` takes it from 0 to
//! `1.5 * 2^p`, and one more bit moves it by a quarter of that; what that takes off the squared error follows from the bits under plane
//! `p`. A sum over many samples only needs how many of them have each bit.

use super::super::bit_planes::{PLANES, SIDE};
use super::sets::{Machine, Set};

/// In 65,536ths of the square of `2^p`, for a pass of plane `p`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gain {
    /// What it takes off, by all the planes under its own: where a pattern comes back every few pixels, samples are alike, and what lies
    /// deep in them does not average out. Below zero for a pass that takes samples further from their values: a refinement that tells what
    /// was right already.
    pub exact: i32,
    /// What a pass of as many samples takes off on average. This is the better sign of what the next ones will: how far the samples of this
    /// one are above their bits says nothing of that.
    pub typical: i32,
}

/// The samples that a pass makes known, counted in four parts: how many, then how many have a bit in each of the planes under its own, the
/// nearest first.
#[repr(C, align(32))]
pub struct Known([[u64; 4]; 1 + PLANES]);

impl Known {
    pub const NONE: Known = Known([[0; 4]; 1 + PLANES]);

    /// None again, for a plane that has so many under it.
    #[inline(always)]
    pub fn forget<M: Machine>(&mut self, machine: M, planes: usize) {
        for count in &mut self.0[..=planes] {
            machine.none().store(count, 0);
        }
    }

    /// Those of a stripe that starts with row `y`, and what the planes `under` hold for them, the nearest one being the last. A bit counts
    /// where it is not in `flip`.
    #[inline(always)]
    pub fn add<M: Machine>(&mut self, machine: M, samples: M::Set, under: &[[u64; SIDE]], y: usize, flip: M::Set) {
        let [count, counts @ ..] = &mut self.0;
        machine.count(machine.load(count, 0), samples).store(count, 0);
        for (count, plane) in counts.iter_mut().zip(under.iter().rev()) {
            let set = samples & (machine.load(plane, y) ^ flip);
            machine.count(machine.load(count, 0), set).store(count, 0);
        }
    }

    /// How far they are, together, above their bits in the pass's plane: in 65,536ths of these, with half of the last plane looked at for
    /// what lies under it.
    #[inline(always)]
    fn above<M: Machine>(&self, machine: M, planes: usize) -> i32 {
        let mut sum = machine.no_sum();
        for count in &self.0[1..=planes] {
            sum = machine.twice_and(sum, machine.load(count, 0));
        }
        machine.total(machine.twice_and(sum, machine.load(&self.0[0], 0))) << (15 - planes)
    }

    #[inline(always)]
    fn count<M: Machine>(&self, machine: M) -> i32 {
        machine.total(machine.twice_and(machine.no_sum(), machine.load(&self.0[0], 0)))
    }

    /// For samples `1 + a` that become significant: `(1 + a)^2 - (1 + a - 1.5)^2` is `0.75 + 3 a`.
    #[inline(always)]
    pub fn gain_of_new<M: Machine>(&self, machine: M, planes: usize) -> Gain {
        self.gain(machine, planes, |count, above| 3 * (count << 14) + 3 * above)
    }

    /// For samples that get one more bit. A decoder had them in the middle of what it knew, some `d` away from it; now it has them in the
    /// middle of one of the halves, `|d| - 1/2` away. That takes `|d| - 1/4` off the square. `flip` makes `|d|` out of the bits under plane
    /// `p`: they count from the middle up in the upper half, and from the middle down in the lower one.
    #[inline(always)]
    pub fn gain_of_refined<M: Machine>(&self, machine: M, planes: usize) -> Gain {
        self.gain(machine, planes, |count, above| above - (count << 14))
    }

    /// What a pass takes off, out of how many samples it has and how far these are above their bits.
    #[inline(always)]
    fn gain<M: Machine>(&self, machine: M, planes: usize, of: impl Fn(i32, i32) -> i32) -> Gain {
        let count = self.count(machine);
        Gain {
            exact: of(count, self.above(machine, planes)),
            // (half a unit above their bits)
            typical: of(count, count << 15),
        }
    }
}
