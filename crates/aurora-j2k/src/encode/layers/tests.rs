//! Corners against the plainest way to find them, and the order in which layers take them.

use super::super::bands::Layout;
use super::*;
use crate::witness::blocks::Dice;

/// Passes of a block: bytes that never go down, and gains that may.
fn passes(dice: &mut Dice) -> (Vec<u32>, Vec<f64>) {
    let mut bytes = 0;
    let count = dice.below(MOST_PASSES) + 1;
    let lengths = (0..count).map(|_| {
        bytes += if dice.one_in(6) { 0 } else { dice.below(300) as u32 };
        bytes
    });
    let lengths = lengths.collect();
    let gains = (0..count)
        .map(|pass| (dice.below(1000) as f64 - 150.5) / (pass + 1) as f64)
        .collect();
    (lengths, gains)
}

/// From each corner on, the next one is where the slope is the steepest.
#[test]
fn corners_are_where_the_best_slope_from_the_one_before_ends() {
    let mut dice = Dice::new(13);
    for _ in 0..500 {
        let ((lengths, gains), layers) = (passes(&mut dice), dice.below(6) + 1);
        // the cost and the gain of so many passes
        let point = |passes: usize| {
            let own = (0..passes).filter(|&pass| lengths[pass] > if pass == 0 { 0 } else { lengths[pass - 1] });
            let headers = A_BLOCK + own.count() as f64 * A_PASS_IN_A_LAYER * layers as f64;
            let cost = if passes == 0 {
                0.0
            } else {
                f64::from(lengths[passes - 1]) + headers
            };
            (cost, gains[..passes].iter().sum::<f64>())
        };
        let mut wanted = vec![];
        let mut last = 0;
        loop {
            let slope = |passes: usize| {
                let (from, to) = (point(last), point(passes));
                (to.1 - from.1) / (to.0 - from.0)
            };
            let after = (last + 1..=lengths.len()).max_by(|&one, &other| slope(one).total_cmp(&slope(other)));
            let Some(best) = after.filter(|&best| slope(best) > 0.0) else {
                break;
            };
            wanted.push((best, slope(best)));
            last = best;
        }
        let mut found = vec![];
        corners(&lengths, gains.iter().copied(), layers, None, &mut found);
        assert_eq!(found.len(), wanted.len());
        for (corner, (passes, slope)) in found.iter().zip(wanted) {
            assert_eq!(
                (usize::from(corner.passes), corner.bytes, corner.late),
                (passes, lengths[passes - 1], false)
            );
            assert!((f64::from(corner.slope) / slope - 1.0).abs() < 1e-5);
        }
    }
}

/// The corners of the blocks of a picture, and its packets.
fn picture(dice: &mut Dice) -> (Layout, Vec<Vec<Corner>>, Packets) {
    let layout = Layout::of(dice.below(400) + 1, dice.below(400) + 1, dice.below(4) + 1, false, false);
    let blocks = (0..layout.blocks).map(|_| {
        let (lengths, gains) = passes(dice);
        let mut found = vec![];
        corners(&lengths, gains.into_iter(), 3, None, &mut found);
        found
    });
    let blocks = blocks.collect();
    let packets = Packets::new(&layout.bands, (0..layout.blocks).map(|block| (block % 7) as u8));
    (layout, blocks, packets)
}

#[test]
fn a_layer_leaves_out_what_has_no_room_and_nothing_steeper() {
    let mut dice = Dice::new(14);
    for _ in 0..60 {
        let (layout, blocks, mut packets) = picture(&mut dice);
        let mut layers = Layers::new(blocks.iter().map(Vec::as_slice));
        // the next corner of each block
        let next = |packets: &Packets, block: usize| {
            let passes = packets.passes(block);
            let had = blocks[block].iter().take_while(|corner| corner.passes <= passes).count();
            assert!(
                passes == 0 || blocks[block][had - 1].passes == passes,
                "blocks stop at their corners"
            );
            blocks[block].get(had).copied()
        };
        let all: usize = blocks
            .iter()
            .filter_map(|corners| corners.last())
            .map(|last| last.bytes as usize)
            .sum();
        for _ in 0..3 {
            let room = all / 4 + layout.packets();
            layers.fill(&mut packets, room, false);
            let left = (0..layout.blocks).filter_map(|block| next(&packets, block).map(|corner| (block, corner)));
            if let Some((block, corner)) = left.max_by(|(_, one), (_, other)| one.slope.total_cmp(&other.slope)) {
                assert!(
                    !packets.add(block, corner.passes, corner.bytes, room),
                    "the steepest one that is left had room"
                );
            }
            // what goes back comes again
            let passes: Vec<u8> = (0..layout.blocks).map(|block| packets.passes(block)).collect();
            packets.undo();
            layers.undo();
            layers.fill(&mut packets, room, false);
            assert!((0..layout.blocks).all(|block| packets.passes(block) == passes[block]));
            packets.keep();
        }
        layers.fill(&mut packets, usize::MAX, false);
        assert!(
            (0..layout.blocks).all(|block| next(&packets, block).is_none()),
            "there was room for everything"
        );
        packets.keep();
        assert!(!layers.fill(&mut packets, usize::MAX, true), "nothing is left");
        assert_eq!(layers.start, layers.pieces.len(), "what is taken is not looked at again");
    }
}

/// The next pieces of a block that has no room for one need more, and must not use up the tries of the others.
#[test]
fn a_small_piece_finds_its_room_behind_many_that_are_too_large() {
    let layout = Layout::of(256, 256, 1, false, false);
    let large = (1..=MOST_PASSES as u8).map(|passes| Corner {
        slope: 100.0 - f32::from(passes),
        bytes: 1000 * u32::from(passes),
        passes,
        late: false,
    });
    let large: Vec<Corner> = large.collect();
    let small = [Corner {
        slope: 50.0,
        bytes: 10,
        passes: 1,
        late: false,
    }];
    let last = layout.blocks - 1;
    let mut packets = Packets::new(&layout.bands, (0..layout.blocks).map(|_| 0));
    let mut layers = Layers::new((0..layout.blocks).map(|block| if block == last { &small[..] } else { &large }));
    layers.fill(&mut packets, 500, false);
    assert_eq!(packets.passes(last), 1);
}

/// Of a block that goes on for the end of the file, the corners that it had stay, and those after them are what the rest has alone.
#[test]
fn what_is_coded_for_the_end_leaves_the_other_corners_as_they_are() {
    let mut dice = Dice::new(25);
    for _ in 0..500 {
        let ((lengths, gains), layers) = (passes(&mut dice), dice.below(6) + 1);
        let settled = dice.below(lengths.len());
        let of = |passes: usize, settled| {
            let mut found = vec![];
            corners(&lengths[..passes], gains[..passes].iter().copied(), layers, settled, &mut found);
            let found = found
                .iter()
                .map(|corner| (corner.passes, corner.bytes, corner.slope.to_bits(), corner.late));
            found.collect::<Vec<_>>()
        };
        let (before, after) = (of(settled, None), of(lengths.len(), Some(settled)));
        let (same, late) = after.split_at(before.len());
        assert_eq!(same, before);
        assert!(late.iter().all(|corner| corner.3 && usize::from(corner.0) > settled));
        // (slopes go down among them, too, but the first one may be steeper than those before)
        assert!(late.windows(2).all(|two| f32::from_bits(two[0].2) >= f32::from_bits(two[1].2)));
        let gain = |passes: usize| gains[..passes].iter().sum::<f64>();
        let last = before.last().map_or(0, |corner| corner.0.into());
        let best = (settled + 1..=lengths.len()).map(gain).fold(gain(last), f64::max);
        let end = after.last().map_or(0, |corner| corner.0.into());
        assert_eq!(gain(end), best, "the last corner is where the most is gained");
    }
}

/// What a file has from the corners of before is the same with those for its end and without them, in each layer: these only fill what is
/// left at the end.
#[test]
fn what_is_coded_for_the_end_is_in_the_last_layer_after_all_else() {
    let mut dice = Dice::new(26);
    let mut late = 0;
    for _ in 0..60 {
        let (layout, before, mut packets) = picture(&mut dice);
        // some blocks go on, with pieces that are smaller than most, and as steep as any
        let after = before.iter().map(|corners| {
            let mut all = corners.clone();
            let mut end = corners.last().map_or((0, 0), |last| (last.passes, last.bytes));
            let mut slope = dice.below(1000) as f32 + 1.0;
            for _ in 0..dice.below(4).min(MOST_PASSES - usize::from(end.0)) {
                end = (end.0 + 1, end.1 + dice.below(40) as u32);
                all.push(Corner {
                    slope,
                    bytes: end.1,
                    passes: end.0,
                    late: true,
                });
                slope *= 0.8;
            }
            all
        });
        let after: Vec<Vec<Corner>> = after.collect();
        let mut with = Packets::new(&layout.bands, (0..layout.blocks).map(|block| (block % 7) as u8));
        let mut layers = Layers::new(before.iter().map(Vec::as_slice));
        let mut layers_with = Layers::new(after.iter().map(Vec::as_slice));
        let all: usize = before
            .iter()
            .filter_map(|corners| corners.last())
            .map(|last| last.bytes as usize)
            .sum();
        for layer in 0..4 {
            let is_last = layer == 3;
            let room = all / 5 + layout.packets();
            layers.fill(&mut packets, room, is_last);
            layers_with.fill(&mut with, room, is_last);
            for (block, corners) in after.iter().enumerate() {
                let (own, more) = (packets.passes(block), with.passes(block));
                let of_before = corners.iter().rfind(|corner| !corner.late && corner.passes <= more);
                assert_eq!(of_before.map_or(0, |corner| corner.passes), own);
                assert!(is_last || more == own, "a late piece is in layer {layer}");
                late += usize::from(more > own);
            }
            packets.keep();
            if !is_last {
                with.keep();
            }
        }
        with.undo();
        layers_with.undo();
        layers_with.fill(&mut with, usize::MAX, true);
        let has_all = |(block, corners): (usize, &Vec<Corner>)| corners.last().is_none_or(|last| last.passes == with.passes(block));
        assert!(after.iter().enumerate().all(has_all), "there was room for everything");
    }
    assert!(late > 200, "{late}");
}
