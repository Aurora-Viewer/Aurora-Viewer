//! The witness held against itself: what its encoder writes, its decoder reads.

use super::blocks::{Dice, Kind, block, picture};
use super::{Samples, encode, samples};

#[test]
fn a_true_segment_gives_back_the_samples_that_it_was_made_of() {
    let mut dice = Dice::new(7);
    for _ in 0..150 {
        let mut block = block(Kind::True, &mut dice);
        let truth = picture(block.shape(), &mut dice);
        block.data = encode(block.shape(), &truth);
        let Samples {
            magnitude,
            known,
            negative,
            significant,
            ..
        } = samples(&block);
        let last = u32::from(block.planes) - 1 - (u32::from(block.passes) + 1) / 3;
        for i in 0..magnitude.len() {
            if significant[i] == 1 {
                assert_eq!(
                    (magnitude[i], negative[i]),
                    (truth.magnitude[i] >> known[i] << known[i], truth.negative[i]),
                    "{block:?}"
                );
                assert!(known[i] <= last + 1, "{block:?}");
            } else {
                assert_eq!(truth.magnitude[i] >> last >> 1, 0, "{block:?}");
            }
        }
    }
}

#[test]
fn the_trials_have_what_is_rare() {
    let trials = super::trials::trials();
    let late = |data: &[u8]| data.windows(2).any(|pair| pair[0] == 0xFF && (0x80..=0x8F).contains(&pair[1]));
    for kind in Kind::ALL {
        let all: Vec<_> = trials.iter().filter(|trial| trial.kind == kind).collect();
        assert!(all.len() >= 100, "{kind:?}");
        assert!(all.iter().any(|trial| late(&trial.block.data)), "{kind:?}: no late carry");
        assert!(
            all.iter().any(|trial| trial.map.count_ones() == 64),
            "{kind:?}: no block full of samples"
        );
        assert!(
            all.iter().any(|trial| trial.block.planes == 14 && trial.block.passes > 36),
            "{kind:?}: no block with all its planes"
        );
    }
    assert!(trials.iter().any(|trial| trial.block.data.is_empty()));
}
