//! The numbers of the bands, made again from the wavelets that they come from.

use super::super::bit_planes::PLANES;
use super::super::tests::definitions::{IRREVERSIBLE, REVERSIBLE, Wavelet};
use super::*;
use crate::witness::blocks::Dice;

/// A row that is long enough for a sample of the coarsest level not to reach its ends.
const LONG: usize = 1024;

/// What a unit in the middle of the low or of the high half of a level becomes in a row of the picture.
fn unit(wavelet: &Wavelet, level: usize, high: bool) -> Vec<f64> {
    let half = LONG >> level;
    let mut row = vec![0.0; LONG];
    row[half / 2 + if high { half } else { 0 }] = 1.0;
    (0..level).rev().for_each(|above| wavelet.join(&mut row[..LONG >> above]));
    row
}

/// The part that each pixel of a row has in the middle sample of the low or of the high half of a level.
fn parts(wavelet: &Wavelet, level: usize, high: bool) -> Vec<f64> {
    let half = LONG >> level;
    let place = half / 2 + if high { half } else { 0 };
    let part = |x: usize| {
        let mut row = vec![0.0; LONG];
        row[x] = 1.0;
        (0..level).for_each(|above| wavelet.split(&mut row[..LONG >> above]));
        row[place]
    };
    // (samples further from the middle have none)
    let reach = 5 << level;
    (LONG / 2 - reach..LONG / 2 + reach).map(part).collect()
}

fn layout(lossless: bool) -> Layout {
    Layout::of(2048, 2048, 4, lossless, true)
}

#[test]
fn the_norms_are_those_of_the_inverse_wavelets() {
    for (wavelet, norms) in [(REVERSIBLE.linear(), NORMS_53), (IRREVERSIBLE, NORMS_97)] {
        for (level, norms) in norms.iter().enumerate().skip(1) {
            let [low, high] = [false, true].map(|high| unit(&wavelet, level, high).iter().map(|part| part * part).sum::<f64>().sqrt());
            for (norm, wanted) in norms.iter().zip([low * low, low * high, high * high]) {
                assert!((norm / wanted - 1.0).abs() < 2e-6, "level {level}: {norm} for {wanted}");
            }
        }
    }
}

/// The largest sample that a band may have is the sum of the parts of the pixels, all at the end of their range that makes it larger. (Near
/// an edge the parts may add up to 2 % more in each direction: the 5 % that are kept cover it.)
#[test]
fn no_sample_of_any_picture_has_more_planes_than_there_is_room_for() {
    for lossless in [false, true] {
        let wavelet = if lossless { REVERSIBLE.linear() } else { IRREVERSIBLE };
        let sums: Vec<[f64; 2]> = (1..=LEVELS)
            .map(|level| [false, true].map(|high| parts(&wavelet, level, high).iter().map(|part| part.abs()).sum()))
            .collect();
        for band in &layout(lossless).bands {
            let across = sums[band.level - 1][usize::from(band.orientation & 1)];
            let down = sums[band.level - 1][usize::from(band.orientation >> 1)];
            // the reversible colour transform has differences of two colours; and each step may round by one half
            let range = if lossless && matches!(band.component, 1 | 2) {
                255.0
            } else {
                128.0
            };
            let most = if lossless {
                (range + 2.0 * band.level as f64) * across * down
            } else {
                range * across * down / band.step_size()
            };
            assert!(most < 0.95 * (1 << PLANES) as f64, "{band:?}: {most}");
        }
    }
}

/// The weights are a choice, but not any numbers: the eye sees less of what is finer, of diagonals, and of colours than of luma.
#[test]
fn what_the_eye_sees_less_of_weighs_less() {
    let no_more = |[side, diagonal]: [f64; 2], than: [f64; 2]| side <= 1.05 * than[0] && diagonal <= 1.05 * than[1];
    for (component, levels) in WEIGHTS.iter().enumerate() {
        assert!(levels.windows(2).all(|two| no_more(two[0], two[1])), "component {component}");
        assert!(
            levels.iter().all(|&[side, diagonal]| diagonal <= 1.05 * side),
            "component {component}"
        );
        assert!(
            levels.iter().zip(WEIGHTS[0]).all(|(&own, luma)| no_more(own, luma)),
            "component {component}"
        );
    }
}

#[test]
fn a_step_is_told_within_a_part_in_2048_of_what_was_wanted() {
    let mut dice = Dice::new(10);
    for _ in 0..2000 {
        let (bits, wanted) = (8 + dice.below(3) as u16, (dice.below(1 << 20) + 1) as f64 / 65_536.0);
        let told = size_of(step_under(wanted, bits), bits);
        assert!(told <= wanted && wanted < told * (1.0 + 1.0 / 2048.0), "{told} for {wanted}");
    }
}

#[test]
fn bands_share_the_samples_and_the_blocks_out() {
    let mut dice = Dice::new(11);
    for _ in 0..200 {
        let side = |dice: &mut Dice| if dice.one_in(2) { dice.below(2048) + 1 } else { dice.below(12) + 1 };
        let (width, height, components) = (side(&mut dice), side(&mut dice), dice.below(5) + 1);
        let layout = Layout::of(width, height, components, dice.one_in(2), components >= 3);
        assert_eq!(layout.levels, LEVELS.min(width.min(height).ilog2() as usize));
        let mut next = 0;
        let mut samples = vec![0; components];
        for band in &layout.bands {
            assert_eq!(band.blocks().start, next);
            next = band.blocks().end;
            let of_blocks: usize = band
                .blocks()
                .map(|block| band.size_of(block))
                .map(|(width, height)| width * height)
                .sum();
            assert_eq!(of_blocks, band.width * band.height);
            samples[band.component] += of_blocks;
        }
        assert_eq!(layout.blocks, next);
        assert_eq!(samples, vec![width * height; components]);
        assert_eq!(layout.bands.len(), components * (3 * layout.levels + 1));
        assert_eq!(layout.bands.iter().filter(|band| band.orientation < 2).count(), layout.packets());
    }
}

/// A picture of one colour has bands without a single bit.
#[test]
fn every_band_is_told_to_have_a_plane() {
    for lossless in [false, true] {
        let mut layout = Layout::of(64, 64, 3, lossless, true);
        layout.settle(|_| 0);
        assert!(layout.bands.iter().all(|band| band.planes > 0 && band.step >> 11 > 0));
    }
}

/// E.1: a decoder expects as many planes as the guard bits and the exponent of the step say, less one. All those of a block must be among
/// them.
#[test]
fn a_file_tells_as_many_planes_as_its_blocks_have() {
    let mut dice = Dice::new(12);
    for _ in 0..60 {
        let lossless = dice.one_in(2);
        let mut layout = Layout::of(dice.below(300) + 1, dice.below(300) + 1, dice.below(5) + 1, lossless, false);
        // (so that some bands have more than their steps say without another guard bit)
        let planes: Vec<usize> = (0..layout.blocks).map(|_| dice.below(PLANES + 1)).collect();
        layout.settle(|block| planes[block]);
        for band in &layout.bands {
            assert_eq!(band.planes, usize::from(layout.guard) + usize::from(band.step >> 11) - 1);
            assert!(planes[band.blocks()].iter().all(|&planes| planes <= band.planes));
            let same = layout
                .bands
                .iter()
                .find(|other| (other.level, other.orientation) == (band.level, band.orientation))
                .expect("a band is there");
            assert_eq!(same.step, band.step, "only one quantiser is told");
        }
        assert!(layout.guard < 8, "guard bits have three bits");
    }
}
