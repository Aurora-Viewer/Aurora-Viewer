//! Which blocks go to the machine of the caller: all those that it can take, but for the narrow ones that are decoded faster one by one.

use super::maker::by_hand::{Header, RowOfBlocks, blocks_of, part};
use super::maker::codestream::{EOC, segment};
use super::{PROOF, Untidy};
use crate::block::{Blocks, Job};
use crate::general::Decoder;
use crate::picture::Limits;

/// A machine that counts the blocks that it is given.
#[derive(Default)]
struct Counted {
    machine: Untidy,
    blocks: usize,
}

impl Blocks for Counted {
    unsafe fn run(&mut self, jobs: &[Job], done: &mut dyn FnMut(usize, u64)) {
        self.blocks += jobs.len();
        // SAFETY: as the caller vouches
        unsafe { self.machine.run(jobs, done) }
    }
}

/// Blocks of 13 planes, all alike.
struct Blocky {
    /// How many there are across and down, and log2 of their sides.
    count: (u32, u32),
    side: (u8, u8),
    /// Bytes and passes of each: 1 or 37 to 39.
    length: usize,
    passes: u32,
    style: u8,
    more_planes: u8,
}

const USUAL: Blocky = Blocky {
    count: (8, 8),
    side: (6, 6),
    length: 100,
    passes: 37,
    style: 0,
    more_planes: 0,
};

impl Blocky {
    /// How many of them go to the machine.
    #[track_caller]
    fn given(&self) -> u32 {
        let (count, side) = (self.count, self.side);
        let header = Header {
            components: 1,
            levels: 0,
            block: side,
            block_style: self.style,
            guard_bits: 5 + self.more_planes,
            ..Header::of_one_tile(count.0 << side.0, count.1 << side.1)
        };
        let bytes: Vec<u8> = (0..self.length).map(|index| (index * 37 % 101) as u8).collect();
        let file = header.file(&blocks_of(&bytes, count.0, count.1, 1, self.passes));
        let mut machine = Counted::default();
        let made = Decoder::default().decode(&file, 0, PROOF, &Limits::default(), &mut machine, &mut vec![]);
        assert!(made.is_ok_and(|made| made.has_enough));
        machine.blocks as u32
    }
}

#[test]
fn a_machine_gets_the_blocks_that_it_can_take() {
    let all = 64;
    for (what, blocks, expected) in [
        ("usual ones", USUAL, all),
        ("a few", Blocky { count: (2, 1), ..USUAL }, 2),
        ("14 planes", Blocky { more_planes: 1, ..USUAL }, all),
        ("15 planes", Blocky { more_planes: 2, ..USUAL }, 0),
        ("a side of 128", Blocky { side: (7, 5), ..USUAL }, 0),
        // passes that look at what comes below, but not below a block of one stripe
        ("causal passes", Blocky { style: 8, ..USUAL }, 0),
        (
            "causal passes of four rows",
            Blocky {
                style: 8,
                side: (6, 2),
                ..USUAL
            },
            all,
        ),
        // contexts that start again after each pass
        ("passes that forget", Blocky { style: 2, ..USUAL }, 0),
        (
            "a single one of them",
            Blocky {
                style: 2,
                passes: 1,
                ..USUAL
            },
            all,
        ),
    ] {
        assert_eq!(blocks.given(), expected, "{what}");
    }
}

/// A region of interest is told in planes above those of its band, and not always just above them. A machine knows nothing of that: it gets
/// the blocks that have no plane but those of the band.
#[test]
fn a_block_with_planes_above_those_of_its_band_stays_here() {
    // a band of 9 planes, and the region 3 planes higher than it needs to be
    let (band, shift) = (9, 12);
    let given = |planes: u32| {
        let header = Header {
            components: 1,
            levels: 0,
            guard_bits: 1,
            ..Header::of_one_tile(64, 64)
        };
        let mut file = header.start();
        segment(&mut file, 0xFF5E, &[0, 0, shift]);
        let (head, body) = RowOfBlocks::new(&[(0, band + u32::from(shift) - planes)]).packet(&[vec![(1, &[0x5A])]]);
        part(&mut file, 0, 0, &[], &[head, body].concat());
        file.extend(EOC);
        let mut machine = Counted::default();
        let made = Decoder::default().decode(&file, 0, PROOF, &Limits::default(), &mut machine, &mut vec![]);
        assert!(made.is_ok_and(|made| made.has_enough), "{planes} planes");
        machine.blocks
    };
    // of the band alone; then up to the region, as only a damaged file says; then of the region
    assert_eq!([1, 8, 9].map(given), [1; 3]);
    assert_eq!([10, 11, 12].map(given), [0; 3]);
    assert_eq!([13, 14].map(given), [0; 2]);
}

/// Narrow blocks: when they are short, or when there are too few of them for a machine that has many open at a time.
#[test]
fn the_narrow_blocks_stay_here_when_that_is_faster() {
    let narrow = |count: (u32, u32), side: (u8, u8), length: usize| {
        let blocks = Blocky {
            count,
            side,
            length,
            ..USUAL
        };
        (blocks.given(), count.0 * count.1)
    };
    for (count, side, length, stay) in [
        ((8, 8), (3, 3), 48, true),
        ((8, 8), (3, 3), 49, false),
        ((8, 8), (3, 6), 49, false),
        ((8, 8), (2, 2), 49, false),
        ((31, 1), (3, 3), 49, true),
        ((32, 1), (3, 3), 49, false),
        // (wider ones are for the machine, whatever they are)
        ((8, 8), (4, 2), 5, false),
        ((1, 1), (4, 4), 49, false),
    ] {
        let (given, all) = narrow(count, side, length);
        assert_eq!(
            given,
            if stay { 0 } else { all },
            "{count:?} blocks of 2^{side:?} samples, {length} bytes each"
        );
    }
}
