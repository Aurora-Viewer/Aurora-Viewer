//! Any size and any number of levels; what cannot be done is refused; nothing is read
//! or written outside of what is given.

use std::sync::LazyLock;

use super::pictures::{Dice, PICTURES, image};
use crate::*;

/// Memory between two pages that nobody may touch: a byte too far, before or after, stops the program.
#[cfg(windows)]
mod fence {
    const PAGE: usize = 4096;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(at: *mut u8, size: usize, kind: u32, protection: u32) -> *mut u8;
        fn VirtualProtect(at: *mut u8, size: usize, protection: u32, before: *mut u32) -> i32;
        fn VirtualFree(at: *mut u8, size: usize, kind: u32) -> i32;
    }
    const COMMIT_AND_RESERVE: u32 = 0x3000;
    const RELEASE: u32 = 0x8000;
    const READ_WRITE: u32 = 4;
    const NO_ACCESS: u32 = 1;

    pub(super) struct Fenced {
        start: *mut u8,
        pages: usize,
    }
    impl Fenced {
        pub(super) fn new(most: usize) -> Self {
            let pages = most.div_ceil(PAGE).max(1);
            // SAFETY: memory of our own, of which the first and the last page are given to nobody.
            unsafe {
                let start = VirtualAlloc(std::ptr::null_mut(), (pages + 2) * PAGE, COMMIT_AND_RESERVE, READ_WRITE);
                assert!(!start.is_null());
                let mut before = 0;
                for fence in [start, start.add((pages + 1) * PAGE)] {
                    assert!(VirtualProtect(fence, PAGE, NO_ACCESS, &mut before) != 0);
                }
                Fenced { start, pages }
            }
        }

        /// `length` bytes against the page after them, or against the one before.
        pub(super) fn bytes(&mut self, length: usize, at_end: bool) -> &mut [u8] {
            assert!(length <= self.pages * PAGE);
            let at = if at_end { (self.pages + 1) * PAGE - length } else { PAGE };
            // SAFETY: between the two pages, borrowed as long as `self` is.
            unsafe { std::slice::from_raw_parts_mut(self.start.add(at), length) }
        }
    }
    impl Drop for Fenced {
        fn drop(&mut self) {
            // SAFETY: what `new` has asked for.
            unsafe { VirtualFree(self.start, 0, RELEASE) };
        }
    }
}

#[cfg(windows)]
#[test]
fn not_a_byte_is_touched_beyond_the_texels_and_the_blocks() {
    use super::reference::{judge, read};
    use crate::{
        chain::{How, encode_on},
        processor::Processor,
    };
    use fence::Fenced;
    let mut dice = Dice(17);
    let mut keep = Keep::default();
    let (mut from, mut to) = (Fenced::new(4 * 80 * 80), Fenced::new(80 * 80));
    let mut sizes: Vec<(u32, u32)> = (1..38)
        .flat_map(|width| [1, 2, 3, 4, 5, 7, 8, 9].map(|height| (width, height)))
        .collect();
    sizes.extend([(64, 64), (65, 63), (67, 40), (79, 79), (33, 34), (32, 32), (72, 32)]);
    for (i, (width, height)) in sizes.into_iter().enumerate() {
        let keep_alpha = i % 2 == 0;
        let kind = dice.below(5);
        let texels = image(width, height, |x, y| match kind {
            0 => dice.texel(),
            1 => [x as u8, y as u8, 7, 255],
            2 => [x as u8, y as u8, 7, (x + y) as u8],
            3 => [1, 2, 3, dice.byte()],
            _ => [1, 2, 3, 4],
        });
        let size = level_size(width, height).unwrap();
        for processor in Processor::all() {
            let how = How {
                processor,
                keep_alpha,
                may_refuse: false,
            };
            for at_end in [false, true] {
                let source = from.bytes(texels.len(), at_end);
                source.copy_from_slice(&texels);
                let blocks = to.bytes(size, at_end);
                assert!(encode_on(how, &[(width, height, source)], blocks, &mut keep));
                assert_eq!(
                    judge(&texels, width, height, blocks, keep_alpha).wrong_alpha,
                    0,
                    "{width} x {height}"
                );
                // (what `processor.decode` reads and writes, which `decode_level` gives in memory of its own)
                let shown = from.bytes(texels.len(), at_end);
                // SAFETY: the blocks of the level are there, and room for its texels.
                unsafe { processor.decode(blocks.as_ptr(), width as usize, height as usize, shown.as_mut_ptr()) };
                assert_eq!(shown[..4], read(&blocks.as_chunks().0[0])[0], "{width} x {height}");
            }
        }
    }
}

#[test]
fn what_is_short_is_refused_and_what_is_long_is_left_alone() {
    let mut keep = Keep::default();
    for (width, height) in [(4, 4), (8, 12), (64, 32), (36, 20)] {
        let texels = image(width, height, |x, y| [x as u8, y as u8, 3, 255]);
        let size = level_size(width, height).unwrap();
        for keep_alpha in [false, true] {
            let mut blocks = vec![0xa5; size + 33];
            assert!(encode_into(&[(width, height, &texels)], keep_alpha, &mut blocks, &mut keep));
            assert!(blocks[size..].iter().all(|byte| *byte == 0xa5));
            let short = &texels[..texels.len() - 1];
            assert!(!encode_into(&[(width, height, short)], keep_alpha, &mut blocks, &mut keep));
            assert!(!encode_into(
                &[(width, height, &texels)],
                keep_alpha,
                &mut blocks[..size - 1],
                &mut keep
            ));
        }
    }
    let texels = [0; 64];
    for (width, height) in [
        (u32::MAX, u32::MAX),
        (1 << 31, 1 << 31),
        (u32::MAX - 3, 4),
        (4, u32::MAX - 3),
        (1 << 30, 1 << 30),
    ] {
        assert!(
            !encode_into(&[(width, height, &texels)], true, &mut [0; 64], &mut keep),
            "{width} x {height}"
        );
        assert!(encode_chain(&[(4, 4, texels.to_vec()), (width, height, texels.to_vec())], true).is_none());
    }
    // no level, or one without a texel
    assert!(!encode_into(&[], false, &mut [], &mut keep));
    assert!(!encode_into(&[(0, 4, &[])], false, &mut [], &mut keep));
    assert!(encode_into(
        &[(4, 4, &texels), (0, 4, &[]), (4, 0, &[])],
        false,
        &mut [0; 16],
        &mut keep
    ));
    assert!(Level::new(0, 4, false).is_none() && Level::new(4, 0, false).is_none());
    assert!(Level::new(u32::MAX, u32::MAX, false).is_none());
}

#[test]
fn a_chain_may_have_any_number_of_levels() {
    let mut dice = Dice(19);
    let mut keep = Keep::default();
    let smooth = image(40, 32, |x, y| [(4 * x) as u8, (4 * y) as u8, 9, 255]);
    let noise = image(40, 32, |_, _| dice.texel());
    let size = level_size(40, 32).unwrap();
    for count in [1, 31, 32, 33, 64, 100] {
        let levels = vec![(40, 32, &smooth[..]); count];
        let mut blocks = vec![0; count * size];
        assert!(encode_into(&levels, false, &mut blocks, &mut keep));
        assert!(blocks.chunks(size).all(|level| *level == blocks[..size]), "{count} levels");
        for bad in [0, count / 2, count - 1] {
            let mut levels = levels.clone();
            levels[bad].2 = &noise;
            assert!(!encode_into(&levels, false, &mut blocks, &mut keep), "level {bad} of {count}");
        }
    }
}

/// Texture threads may have little of it.
#[test]
fn a_small_stack_is_enough() {
    let work = || {
        let mut keep = Keep::default();
        for picture in PICTURES.iter() {
            let level = Level::new(picture.width, picture.height, picture.keep_alpha).unwrap().always();
            let mut blocks = vec![0; level_size(picture.width, picture.height).unwrap()];
            level.band(0, &picture.texels, &mut blocks, &mut keep);
        }
    };
    LazyLock::force(&PICTURES);
    // (without optimisation, as the tests may be, every operation has places of its own there: some 800 KB in all)
    let size = if cfg!(debug_assertions) { 2 << 20 } else { 256 << 10 };
    let thread = std::thread::Builder::new().stack_size(size).spawn(work).unwrap();
    thread.join().unwrap();
}

#[test]
#[should_panic(expected = "whole rows of blocks")]
fn a_band_is_made_of_whole_rows_of_blocks() {
    let level = Level::new(8, 16, false).unwrap();
    level.band(0, &[0; 8 * 4 * 3], &mut [0; 64], &mut Keep::default());
}
#[test]
#[should_panic(expected = "whole rows of blocks")]
fn a_band_ends_with_its_level() {
    let level = Level::new(8, 16, false).unwrap();
    level.band(3, &[0; 8 * 4 * 8], &mut [0; 64], &mut Keep::default());
}
#[test]
#[should_panic(expected = "room for the blocks")]
fn a_band_needs_room() {
    let level = Level::new(8, 16, false).unwrap();
    level.band(0, &[0; 8 * 4 * 8], &mut [0; 63], &mut Keep::default());
}
