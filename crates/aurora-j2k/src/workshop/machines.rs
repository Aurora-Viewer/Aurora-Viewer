//! The ways to decode blocks, which all give the same samples: many side by side (`lanes`), sixteen open at a time on one thread, or one
//! after the other (both `single`). The more there are at once, the more is done in the same time, if only there are enough of them; and
//! the longer each of them takes.

use super::core_kind::CoreKind;
use crate::block::Feed;
use crate::lanes::Lanes;
use crate::processor::Processor;
use crate::single::Decoder;
use std::ops::{AddAssign, SubAssign};

/// From how many bytes of blocks on the lanes are the fastest way: they lose on their last blocks, when most lanes are empty, what they
/// have won before.
///
/// Measured in December 2026 on large cores, both threads busy: a run costs 4.5 to 7 million cycles at its end, then 116 to 130 cycles a
/// byte at full size and at 1/2, 157 to 167 at 1/8 and 1/32, where the way with several open takes 190 to 210 and 208 to 219. So the two
/// are equal at 75 to 110 thousand bytes: 150 blocks at full size, 130 at 1/2, 450 at 1/8 and 1/32. Since the last blocks of a run end in
/// `single` on the same thread, 30,000 to 120,000 do as well, on both kinds of cores (x0.97 to x1.02).
const LANES_FROM: usize = 90_000;
/// On a small core, how many bytes a block must have on average for the lanes to be the fastest way there: the refinement and the opening
/// of short blocks take as long in both.
///
/// Measured in December 2026 on 8 small cores, whole arrivals, against 16 blocks open: x1.15 at full size (484 bytes a block), x1.24 at 1/2
/// (681), x1.10 for the mix of a real arrival, x1.04 at 1/8 (241), x0.96 at 1/32 (188); 200 to 450 do as well.
const LONG: usize = 320;
/// The same on a processor without AVX2, whose lanes are fewer: so many bytes fill them, in so many blocks at least. Nothing stands against
/// them there but one block after the other, on whatever core, and they win on short ones too.
///
/// Measured in December 2026 on an i3 of 2012, against one after the other, by lists of 32, 64, 128 and 256 blocks. At full size (1,287
/// bytes a block) x1.03, x1.40, x1.49 and x1.57 on one thread, x0.99, x1.16, x1.22 and x1.27 on all four; at 1/32 (154 bytes) x0.99, x1.02,
/// x1.08 and x1.14, x0.98, x0.97, x0.99 and x1.08.
const FEW_LANES_FROM: usize = 20_000;
const FEW_LANES_BLOCKS: usize = 48;
/// The same on a Mac.
///
/// Measured in December 2026 on a virtual M1, one thread, against one block after the other, by lists of 20, 24, 32 and 48 blocks: x1.06,
/// x1.17, x1.29 and x1.57 at full size (930 to 1,050 bytes a block), x1.07, x1.13, x1.31 and x1.42 at 1/2, x1.00, x1.04, x1.14 and x1.25
/// at 1/8, x1.06, x1.09, x1.18 and x1.25 at 1/32 (290 bytes).
#[cfg(any(target_arch = "aarch64", test))]
const NEON_LANES_FROM: usize = 7_000;
#[cfg(any(target_arch = "aarch64", test))]
const NEON_LANES_BLOCKS: usize = 24;
/// From how many blocks on for each worker it pays to have several open at a time, on any core. (From 12 on the blocks alone are made
/// faster that way; but they end together, late, and the strips of a texture that many share wait for them.)
///
/// Measured in December 2026, 20 workers, 2,000 textures that come one by one from a line of 300 Mbit/s: a texture is there after 0.31 ms
/// if it is 12, 0.26 if 24, 0.22 if 60 or never; and 6 % less work with 60. When all textures wait at once, 12 or 60 is the same.
pub const SEVERAL_FROM: usize = 60;

/// Blocks that wait: how many, and their bytes, which tell how long they will take.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Load {
    pub blocks: usize,
    pub bytes: usize,
}

impl Load {
    /// What comes to each of so many workers.
    pub fn each(self, workers: usize) -> Load {
        Load {
            blocks: self.blocks.div_ceil(workers),
            bytes: self.bytes.div_ceil(workers),
        }
    }
}

impl AddAssign for Load {
    fn add_assign(&mut self, other: Load) {
        self.blocks += other.blocks;
        self.bytes += other.bytes;
    }
}

impl SubAssign for Load {
    fn sub_assign(&mut self, other: Load) {
        self.blocks -= other.blocks;
        self.bytes -= other.bytes;
    }
}

/// When the lanes are the fastest way, for a worker on some kind of core.
#[derive(Clone, Copy, Debug)]
pub struct LanesRule {
    /// What it takes at least.
    from: Load,
    /// Bytes that a block must have on average.
    long: usize,
}

impl LanesRule {
    fn of(processor: Processor, core: CoreKind) -> LanesRule {
        if processor < Processor::Avx2 {
            let (blocks, bytes) = match processor {
                #[cfg(any(target_arch = "aarch64", test))]
                Processor::Neon => (NEON_LANES_BLOCKS, NEON_LANES_FROM),
                _ => (FEW_LANES_BLOCKS, FEW_LANES_FROM),
            };
            let from = Load { blocks, bytes };
            return LanesRule { from, long: 0 };
        }
        LanesRule {
            from: Load {
                blocks: 0,
                bytes: LANES_FROM,
            },
            long: if core == CoreKind::Small { LONG } else { 0 },
        }
    }

    /// The blocks in sight are for the lanes.
    pub fn suits(&self, load: Load) -> bool {
        self.are_enough(load) && !self.are_too_short(load)
    }

    /// There is no need to see more of them to tell whether they are.
    pub fn is_settled(&self, load: Load) -> bool {
        self.are_enough(load) || self.are_too_short(load)
    }

    fn are_enough(&self, load: Load) -> bool {
        load.bytes >= self.from.bytes && load.blocks >= self.from.blocks
    }

    fn are_too_short(&self, load: Load) -> bool {
        load.blocks >= SEVERAL_FROM && load.bytes < self.long * load.blocks
    }

    /// There is so much to start that nobody has to look for more.
    pub fn is_plenty(load: Load) -> bool {
        load.bytes >= LANES_FROM
    }
}

/// Those of a worker, which another one takes over once it has left.
pub struct Machines {
    lanes: Option<Lanes>,
    several: Decoder,
}

impl Machines {
    pub fn new() -> Machines {
        Machines {
            lanes: Lanes::new(),
            several: Decoder::new(),
        }
    }

    /// When to use the lanes on such a core. `None`: there are none on this processor.
    pub fn lanes_rule(&self, core: CoreKind) -> Option<LanesRule> {
        self.lanes.is_some().then(|| LanesRule::of(Processor::best(), core))
    }

    /// Several blocks open at a time are worth it on this processor: its refinements go side by side.
    pub fn have_several(&self) -> bool {
        Processor::best() >= Processor::Avx2
    }

    /// Decodes what the feed gives, until it gives nothing more: in the lanes, or with several open at a time.
    ///
    /// # Safety
    /// Every `Job::out`, or what `Feed::cell` gives for it, points to a cell that is valid for writes and that nothing else touches until
    /// its `done`.
    pub unsafe fn feed<'a>(&mut self, in_lanes: bool, feed: &mut dyn Feed<'a>) {
        match &mut self.lanes {
            // SAFETY: asked of the caller.
            Some(lanes) if in_lanes => unsafe { lanes.feed(feed) },
            // SAFETY: asked of the caller.
            _ => unsafe { self.several.feed(feed) },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CoreKind::{Large, Small};
    use Processor::{Avx, Avx2, Neon, Sse41};

    fn sight(bytes: usize, each: usize) -> Load {
        Load {
            blocks: bytes.div_ceil(each),
            bytes,
        }
    }

    #[test]
    fn the_lanes_are_for_many_bytes_in_blocks_that_are_long_enough() {
        let suits = |processor, core, load| LanesRule::of(processor, core).suits(load);
        for each in [200, 400] {
            for (processor, core, from) in [
                (Avx2, Large, LANES_FROM),
                (Avx, Large, FEW_LANES_FROM),
                (Sse41, Small, FEW_LANES_FROM),
            ] {
                assert!(suits(processor, core, sight(from, each)));
                assert!(!suits(processor, core, sight(from - 1, each)));
            }
            assert_eq!(suits(Avx2, Small, sight(LANES_FROM, each)), each > LONG);
        }
        // a few long ones do not fill them
        assert!(suits(Avx, Large, sight(48 * 1300, 1300)) && !suits(Avx, Large, sight(47 * 1300, 1300)));
        assert!(suits(Neon, Large, sight(24 * 1300, 1300)) && !suits(Neon, Large, sight(23 * 1300, 1300)));
        assert!(suits(Neon, Small, sight(NEON_LANES_FROM, 200)) && !suits(Neon, Small, sight(NEON_LANES_FROM - 1, 200)));
    }

    #[test]
    fn enough_short_blocks_tell_that_they_are_short() {
        let rule = LanesRule::of(Avx2, Small);
        assert!(rule.is_settled(sight(200 * SEVERAL_FROM, 200)) && !rule.is_settled(sight(200 * SEVERAL_FROM - 200, 200)));
        assert!(rule.is_settled(sight(LANES_FROM, 500)) && !rule.is_settled(sight(LANES_FROM - 500, 500)));
    }

    #[test]
    fn a_share_is_something_as_long_as_something_is_left() {
        let load = Load { blocks: 7, bytes: 100 };
        assert_eq!(load.each(3), Load { blocks: 3, bytes: 34 });
        assert_eq!(load.each(200), Load { blocks: 1, bytes: 1 });
        assert_eq!(Load::default().each(5), Load::default());
    }
}
