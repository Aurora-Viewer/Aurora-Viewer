//! The same bytes whatever the instructions, the bands, their order, the thread,
//! and what the memory was used for before.

use super::{
    pictures::{Dice, PICTURES, Picture, blocks_of_all_kinds, halves, image},
    size_of, views,
};
use crate::{
    chain::{How, encode_on},
    processor::Processor,
    tables::subset,
    *,
};

/// Rows of 63 blocks, too few to be refused: every block of the picture can be compared.
fn strips(picture: &Picture) -> Chain {
    let (width, height) = (picture.width, picture.height);
    let texels = picture.texels.as_chunks::<4>().0;
    let mut strips = vec![];
    for top in (0..height).step_by(4) {
        for left in (0..width).step_by(252) {
            let (strip_width, strip_height) = ((width - left).min(252), (height - top).min(4));
            let strip = image(strip_width, strip_height, |x, y| texels[((top + y) * width + left + x) as usize]);
            strips.push((strip_width, strip_height, strip));
        }
    }
    strips
}

/// FNV-1a.
fn hash(bytes: &[u8], from: u64) -> u64 {
    bytes
        .iter()
        .fold(from, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3))
}

#[test]
fn every_processor_makes_the_same_blocks() {
    let mut keep = Keep::default();
    for picture in PICTURES.iter() {
        for levels in [strips(picture), picture.levels()] {
            let mut first: Option<Option<Vec<u8>>> = None;
            for processor in Processor::all() {
                let mut blocks = vec![0; size_of(&levels)];
                let levels = views(&levels);
                let how = How {
                    processor,
                    keep_alpha: picture.keep_alpha,
                    may_refuse: true,
                };
                let kept = encode_on(how, &levels, &mut blocks, &mut keep);
                let blocks = kept.then_some(blocks);
                let first = first.get_or_insert_with(|| blocks.clone());
                assert!(*first == blocks, "{}: {processor:?} differs", picture.name);
            }
        }
    }
}

/// The test above compares the sets of instructions of one computer. This one holds each computer to all the others. The number
/// changes with any block: whoever changes the encoder writes the new one here, and has the quality to measure again.
#[test]
fn the_blocks_are_those_of_every_other_pc() {
    let mut keep = Keep::default();
    let mut all = 0xcbf2_9ce4_8422_2325;
    let mut add = |width, height, texels: &[u8], keep_alpha| {
        let level = Level::new(width, height, keep_alpha).unwrap().always();
        let mut blocks = vec![0; level_size(width, height).unwrap()];
        level.band(0, texels, &mut blocks, &mut keep);
        all = hash(&blocks, all);
    };
    for picture in PICTURES.iter() {
        for (width, height, texels) in picture.levels() {
            add(width, height, &texels, picture.keep_alpha);
        }
    }
    // (of blocks with an alpha, one in some thousands goes through all that there is to try)
    for most in [12, 24, 48] {
        add(128, 128, &blocks_of_all_kinds(&mut Dice(1001), 128, 128, most), true);
    }
    assert_eq!(all, 0xf7c7_9445_1634_b25f, "{all:#x}");
}

#[test]
fn bands_of_any_height_in_any_order_make_the_level_of_one_go() {
    let mut dice = Dice(5);
    let mut keep = Keep::default();
    for picture in PICTURES.iter() {
        let level = Level::new(picture.width, picture.height, picture.keep_alpha).unwrap().always();
        let (rows, stride) = (picture.height.div_ceil(4), 4 * picture.width as usize);
        let mut whole = vec![0; rows as usize * level.row_size()];
        let off = level.band(0, &picture.texels, &mut whole, &mut keep);
        for processor in Processor::all() {
            let mut cuts = vec![];
            let mut first = 0;
            while first < rows {
                let count = (1 + dice.below(9)).min(rows - first);
                cuts.push((dice.roll(), first, count));
                first += count;
            }
            cuts.sort_unstable();
            let mut blocks = vec![0; whole.len()];
            let mut sum = 0;
            for (_, first, count) in cuts {
                let (from, to) = (4 * first as usize * stride, 4 * (first + count) as usize * stride);
                let texels = &picture.texels[from..to.min(picture.texels.len())];
                let out = &mut blocks[first as usize * level.row_size()..][..count as usize * level.row_size()];
                sum += level.band_on(processor, first, texels, out, &mut keep);
            }
            assert_eq!(sum, off, "{}, {processor:?}", picture.name);
            assert!(blocks == whole, "{}, {processor:?}", picture.name);
        }
    }
}

#[test]
fn threads_share_a_level_without_a_word() {
    for picture in PICTURES.iter().filter(|picture| picture.height >= 64) {
        let level = Level::new(picture.width, picture.height, picture.keep_alpha).unwrap().always();
        let mut whole = vec![0; picture.height.div_ceil(4) as usize * level.row_size()];
        let off = level.band(0, &picture.texels, &mut whole, &mut Keep::default());
        let mut blocks = vec![0; whole.len()];
        let sum: u32 = std::thread::scope(|scope| {
            let texels = picture.texels.chunks(12 * 4 * picture.width as usize);
            let threads: Vec<_> = blocks
                .chunks_mut(3 * level.row_size())
                .zip(texels)
                .enumerate()
                .map(|(i, (out, texels))| scope.spawn(move || level.band(3 * i as u32, texels, out, &mut Keep::default())))
                .collect();
            threads.into_iter().map(|thread| thread.join().unwrap()).sum()
        });
        assert_eq!(sum, off, "{}", picture.name);
        assert!(blocks == whole, "{}", picture.name);
    }
}

/// Slow colours, and blocks that two lines suit but that one leaves off, where `is_one` says so by the number of the block.
fn two_lines_here_and_there(dice: &mut Dice, (columns, rows): (u32, u32), is_one: impl Fn(&mut Dice, u32) -> bool) -> (u32, u32, Vec<u8>) {
    let blocks: Vec<Option<(u16, [[i32; 4]; 3])>> = (0..columns * rows)
        .map(|i| {
            // three corners of a cube, near enough: never on one line
            let (corner, turn, more) = (dice.below(8), dice.below(7), dice.below(6));
            let colours = [corner, corner ^ (turn + 1), corner ^ ((turn + more + 1) % 7 + 1)].map(|corner| {
                let [red, green, blue] = [0, 1, 2].map(|bit| [30, 220][(corner >> bit & 1) as usize] + dice.around(12));
                [red, green, blue, 20 + dice.below(211) as i32]
            });
            is_one(dice, i).then(|| (subset(2, dice.below(64) as usize, 0), colours))
        })
        .collect();
    let texels = image(4 * columns, 4 * rows, |x, y| {
        let Some((first, [one, from, to])) = blocks[(y / 4 * columns + x / 4) as usize] else {
            return [x as u8, (2 * y) as u8, 90, 255];
        };
        if first >> (y % 4 * 4 + x % 4) & 1 == 1 {
            return one.map(|value| value as u8);
        }
        let step = dice.below(4) as i32;
        std::array::from_fn(|channel| (from[channel] + (to[channel] - from[channel]) * step / 6) as u8)
    });
    (4 * columns, 4 * rows, texels)
}
/// Whether the level is kept, once that has been compared with the count of its blocks that are off, and its blocks with those that it
/// has when nothing can refuse it.
fn is_kept_with_the_same_blocks((width, height, texels): &(u32, u32, Vec<u8>), keep_alpha: bool, keep: &mut Keep) -> bool {
    let level = Level::new(*width, *height, keep_alpha).unwrap();
    let [mut judged, mut always] = [(); 2].map(|_| vec![0; level_size(*width, *height).unwrap()]);
    let is_kept = encode_into(&[(*width, *height, texels)], keep_alpha, &mut judged, keep);
    let off = level.always().band(0, texels, &mut always, keep);
    assert_eq!(is_kept, off <= level.may(), "{off} blocks off");
    assert!(!is_kept || judged == always);
    is_kept
}
/// The blocks that may have a level refused wait, and go in another order, a few at a time: none may be lost on the way.
#[test]
fn a_level_that_was_nearly_refused_has_the_blocks_of_any_other() {
    let mut dice = Dice(59);
    let mut keep = Keep::default();
    let mut kept = 0;
    for round in 0..16 {
        // the first 32 columns are read where they are, the last three gathered first
        let one_in = [90, 60, 40, 3][round % 4];
        let is_one = |dice: &mut Dice, i: u32| {
            if i % 35 < 32 {
                dice.below(one_in) == 0
            } else {
                !i.is_multiple_of(8)
            }
        };
        let level = two_lines_here_and_there(&mut dice, (35, 29), is_one);
        kept += u32::from(is_kept_with_the_same_blocks(&level, round % 8 > 3, &mut keep));
    }
    assert!(kept > 11, "{kept}");
}
/// The same where more than a few blocks may be off: they are judged several times sixteen at once.
#[test]
fn a_large_level_that_was_nearly_refused_has_the_blocks_of_any_other() {
    let mut dice = Dice(71);
    let mut keep = Keep::default();
    for keep_alpha in [false, true] {
        // one block is looked at in four, and forty of these 4096 may be off
        let (width, height, mut texels) = two_lines_here_and_there(&mut dice, (128, 128), |dice, _| dice.below(50) == 0);
        // a row of blocks near the end that are off whatever their form, 32 of those: noise, or greys that are not quite grey (some of
        // these have their best form before they are judged)
        for (i, texel) in texels.as_chunks_mut::<4>().0[496 * 512..][..4 * 512].iter_mut().enumerate() {
            let (grey, is_noise) = (i32::from(dice.byte()), i / 4 % 8 == 0);
            let most = if is_noise { 255 } else { 30 };
            let [red, green, blue] = [(); 3].map(|_| (grey + dice.around(most)).clamp(0, 255) as u8);
            *texel = [red, green, blue, (254 - grey / 16) as u8];
        }
        assert!(is_kept_with_the_same_blocks(&(width, height, texels), keep_alpha, &mut keep));
    }
}
/// The same when nothing has to be judged in the end: a few blocks wait, then all the others turn out to be good.
#[test]
fn blocks_that_waited_in_vain_are_not_forgotten() {
    let mut dice = Dice(67);
    let mut keep = Keep::default();
    for round in 0..16 {
        // Of these 390 blocks 3 may be off: the fourth that one line does not suit waits, and the fifth. The seven columns that are
        // gathered bring 62 more, enough to have the first ones made: there are three in doubt left, and they are not too many.
        let first = [(); 5].map(|_| 32 * dice.below(8) + dice.below(32));
        let is_one = |_: &mut Dice, i: u32| {
            let (row, column) = (i / 39, i % 39);
            if column < 32 {
                first.contains(&(32 * row + column))
            } else {
                (2..64).contains(&(7 * row + column - 32))
            }
        };
        let level = two_lines_here_and_there(&mut dice, (39, 10), is_one);
        assert!(is_kept_with_the_same_blocks(&level, round % 4 == 3, &mut keep), "round {round}");
    }
}

/// A texture that is refused leaves blocks in the queues, with the places where they were to go. The caller may have given that
/// memory back since: the next texture must not write there.
#[test]
fn a_refused_texture_is_forgotten() {
    let mut dice = Dice(61);
    let mut keep = Keep::default();
    // Where the blocks are when the verdict falls depends on the size: those of a wide level wait where they are, those of narrow and
    // small levels are copied, and go from queue to queue. Between them, these sizes leave some in every queue.
    for (width, height, many) in [(128, 64, 1), (124, 124, 8), (28, 128, 8)] {
        let mut refused = 0;
        for round in 0..60 {
            let keep_alpha = round % 2 == 1;
            let mut levels = halves(width, height, blocks_of_all_kinds(&mut dice, width, height, round));
            levels.truncate(many);
            let mut given = vec![0; size_of(&levels)];
            if !encode_into(&views(&levels), keep_alpha, &mut given, &mut keep) {
                refused += 1;
                given.fill(0xA5);
                assert!(encode_into(&[(4, 4, &[7; 64])], keep_alpha, &mut [0; 16], &mut keep));
                assert!(given.iter().all(|byte| *byte == 0xA5), "{width} x {height}, round {round}");
            }
        }
        assert!(refused > 40, "{width} x {height}: {refused}");
    }
}

#[test]
fn what_came_before_does_not_count() {
    let mut used = Keep::default();
    // (each of them after the picture before it, then after the one that follows; `encode_chain` has a new `Keep` each time)
    for picture in PICTURES.iter().chain(PICTURES.iter().rev()) {
        let levels = picture.levels();
        for keep_alpha in [false, true] {
            let mut after = vec![0; size_of(&levels)];
            let kept = encode_into(&views(&levels), keep_alpha, &mut after, &mut used);
            let alone = encode_chain(&levels, keep_alpha);
            assert_eq!(kept, alone.is_some(), "{}", picture.name);
            let alone = alone.map(|chain| chain.into_iter().flat_map(|(.., blocks)| blocks).collect::<Vec<u8>>());
            assert!(alone.is_none_or(|alone| alone == after), "{}", picture.name);
        }
    }
    // The last block of one texel is remembered, and a new `Keep` has one from the start, all of 0: it is the one that any other makes.
    let [mut after, mut alone] = [[0; 16]; 2];
    assert!(encode_into(&[(4, 4, &[0; 64])], true, &mut after, &mut used));
    assert!(encode_into(&[(4, 4, &[0; 64])], true, &mut alone, &mut Keep::default()));
    assert_eq!(after, alone);
}
