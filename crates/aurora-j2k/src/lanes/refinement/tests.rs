//! The refinement lanes by themselves, on blocks that have nothing else left: lists that are longer than their windows, several passes in
//! one go, blocks that come at any moment. What they find is held against the same blocks decoded alone, one decision after the other.

use super::*;
use crate::block::Job;
use crate::lanes::registers::plain::Plain;
use crate::single::passes::REFINEMENT;
use crate::witness::blocks::Dice;

const COUNT: u16 = 70;

/// Blocks as they would be if the first plane had found all their samples. This processor is a `K`.
fn blocks<K: Kind>(dice: &mut Dice) -> Slots {
    let blocks = (0..COUNT).map(|_| {
        let (w, h) = dice.of(&[(64, 64), (64, 64), (32, 32), (17, 40), (5, 3)]);
        let mut data: Vec<u8> = (0..dice.of(&[9000, 4000, 20])).map(|_| dice.bits() as u8).collect();
        for i in 1..data.len() {
            if data[i - 1] == 0xFF {
                // (nothing ends the stream, and one in nine is a late carry)
                data[i] %= 0x90;
            }
        }
        let mut block = InFlight::new();
        let job = Job {
            data: &data,
            w,
            h,
            band: 0,
            planes: 14,
            passes: dice.below(37) as u8 + 3,
            lossless: false,
            out: std::ptr::null_mut(),
        };
        // SAFETY: asked of the caller.
        unsafe { block.open::<K>(&job) }
        for (word, missing) in block.words.iter_mut().zip(block.missing).take(8 * block.stripes) {
            *word = !missing;
        }
        block.next = 3 + REFINEMENT;
        Some(block)
    });
    Slots::of(blocks.collect())
}

/// All their passes, the blocks coming some at a time. This processor is a `K`.
fn refine<K: Kind>(dice: &mut Dice, at_once: &[usize]) -> Slots {
    let mut blocks = blocks::<K>(&mut Dice::new(9));
    // SAFETY: asked of the caller.
    let mut refiner = unsafe { Refiner::<K>::new() };
    let mut to_come: VecDeque<u16> = (0..COUNT).collect();
    while !to_come.is_empty() || refiner.len() > 0 {
        let some = dice.of(at_once).min(to_come.len());
        for number in to_come.drain(..some) {
            refiner.push(number);
        }
        let last = at_once == [1] || to_come.is_empty() && dice.one_in(3);
        for number in refiner.run(&mut blocks, last) {
            if blocks[number].kind().is_some() {
                to_come.push_back(number);
            }
        }
    }
    blocks
}

#[test]
fn blocks_are_refined_together_as_they_are_alone() {
    // (one at a time, a block is refined one decision after the other)
    let alone = refine::<Plain<16>>(&mut Dice::new(8), &[1]);
    let check = |name: &str, run: usize, together: Slots| {
        for number in 0..COUNT {
            let (a, b) = (&alone[number], &together[number]);
            let who = format!("{name}, run {run}, block {number}");
            assert_eq!(a.source.broken, b.source.broken, "{who}");
            if a.source.broken {
                // (it will be decoded again by `single`)
                continue;
            }
            assert!(a.magnitude == b.magnitude && a.refined == b.refined, "the samples of {who}");
            assert_eq!(
                (a.next, a.refining, a.source.carries),
                (b.next, b.refining, b.source.carries),
                "{who}"
            );
            let end = a.source.stream.len() as u32;
            let coder = |block: &InFlight| (block.coder.interval, block.coder.distance, block.coder.taken.min(end));
            assert_eq!(coder(a), coder(b), "the decoder of {who}");
        }
    };
    let mut dice = Dice::new(10);
    macro_rules! together {
        ($kind:ty, $runs:expr) => {
            if <$kind>::is_here() {
                for run in 0..$runs {
                    check(stringify!($kind), run, refine::<$kind>(&mut dice, &[0, 3, 33, 40, 60]));
                }
            }
        };
    }
    together!(Plain<16>, 1);
    #[cfg(target_arch = "x86_64")]
    {
        use crate::lanes::registers::x86::{Avx, Avx2, Sse41};
        together!(Sse41, 3);
        together!(Avx, 3);
        together!(Avx2<false>, 3);
        together!(Avx2<true>, 3);
    }
}
