//! Files of the encoder of this crate, whole, cut, in a box or past the limits, by the one decoder that callers have for a single picture.

use super::*;
use crate::encode::{Picture, TextureContent, encode};
use crate::picture::Mip;
use crate::witness::blocks::Dice;

/// A picture of soft shades with a little grain, in RGBA8 as a decoder shows it, and its file.
fn made_up([width, height, components]: [usize; 3], lossless: bool, dice: &mut Dice) -> (Vec<u8>, Vec<u8>) {
    let mut pixels = Vec::new();
    for (y, x) in (0..height).flat_map(|y| (0..width).map(move |x| (y, x))) {
        for component in 0..components {
            let shade = (3 * x + 2 * y + 90 * component) % 500;
            pixels.push((shade.min(500 - shade) + dice.below(5)) as u8);
        }
    }
    let shown = pixels.chunks_exact(components).flat_map(|pixel| match *pixel {
        [grey] => [grey, grey, grey, 255],
        [grey, alpha] => [grey, grey, grey, alpha],
        [red, green, blue] => [red, green, blue, 255],
        [red, green, blue, alpha, ..] => [red, green, blue, alpha],
        [] => unreachable!("a component at least"),
    });
    let picture = Picture {
        width,
        height,
        components,
        pixels: &pixels,
    };
    let file = encode(&picture, lossless, TextureContent::Colour).expect("a picture that the encoder takes");
    (shown.collect(), file)
}

fn is_for_fast_path(file: &[u8], discard: u32) -> bool {
    on_fast_path(file, discard, &mut Texture::default()).is_some()
}

#[test]
fn a_lossless_file_gives_its_pixels_back_with_the_proof_that_it_is_whole() {
    // (one decoder for all: what a picture leaves in it does not count)
    let (mut dice, mut decoder) = (Dice::new(1), Decoder::default());
    for size @ [width, height, components] in [[64, 64, 3], [300, 280, 4], [1, 1, 1], [17, 300, 2], [150, 90, 3]] {
        let (shown, file) = made_up(size, true, &mut dice);
        let (made, pixels) = decoder.picture(&file, 0, &Limits::default()).expect("a picture");
        assert!(pixels == shown, "{size:?}");
        assert_eq!(made.levels, [Mip { width, height, start: 0 }]);
        assert_eq!((made.discard, made.components), (0, components));
        assert_eq!(made.alpha.is_some(), components % 2 == 0);
        assert!(made.is_lossless && made.has_enough && made.is_complete, "{size:?}");
        assert!(is_for_fast_path(&file, 0), "{size:?}");
    }
}

#[test]
fn a_file_that_is_cut_gives_what_it_has_and_says_so() {
    let (mut dice, mut decoder) = (Dice::new(2), Decoder::default());
    let (shown, file) = made_up([256, 256, 3], false, &mut dice);
    let mut last = f64::MAX;
    for length in [file.len() / 8, file.len() / 2, file.len() - 1, file.len()] {
        let (made, pixels) = decoder
            .picture(&file[..length], 0, &Limits::default())
            .expect("what the first bytes say");
        assert!(!made.is_lossless);
        let error: f64 = pixels.iter().zip(&shown).map(|(a, b)| f64::from(a.abs_diff(*b)).powi(2)).sum();
        // (the last byte is a half of the end marker)
        let is_whole = length == file.len();
        assert!(error < last || is_whole && error == last, "{length} bytes: {error}, after {last}");
        last = error;
        assert_eq!((made.has_enough, made.is_complete), (length + 1 >= file.len(), is_whole));
    }
}

#[test]
fn what_the_fast_path_does_not_know_comes_out_by_the_other_one() {
    let (mut dice, mut decoder) = (Dice::new(3), Decoder::default());
    let (shown, file) = made_up([100, 130, 4], true, &mut dice);
    // the signature of a JP2 file, then the codestream in its box, to the end of the file
    let mut boxed = b"\0\0\0\x0CjP  \r\n\x87\n\0\0\0\0jp2c".to_vec();
    boxed.extend_from_slice(&file);
    // a tile-part longer than it says, by one byte that no packet explains
    let mut longer = file.clone();
    let end = longer.len() - 2;
    longer.insert(end, 0);
    // the same, and it says so
    let mut roomy = longer.clone();
    let start = file.windows(2).position(|pair| pair == [0xFF, 0x90]).expect("a tile-part");
    let length = u32::try_from(end + 1 - start).expect("a small file");
    roomy[start + 6..start + 10].copy_from_slice(&length.to_be_bytes());
    // markers before the packets, that may be there and are not
    let mut announced = file.clone();
    let coding = file.windows(2).position(|pair| pair == [0xFF, 0x52]).expect("a coding style");
    announced[coding + 4] = 2;
    for (what, bytes, is_fast) in [
        ("a box", &boxed, true),
        ("a byte too many", &longer, false),
        ("a byte that no packet has", &roomy, false),
        ("another way of writing packets", &announced, false),
    ] {
        assert_eq!(is_for_fast_path(bytes, 0), is_fast, "{what}");
        let (made, pixels) = decoder.picture(bytes, 0, &Limits::default()).expect(what);
        assert!(pixels == shown, "{what}");
        assert!(made.has_enough, "{what}");
    }
    let nothing = decoder.picture(&[0xFF; 300], 0, &Limits::default());
    assert!(matches!(nothing, Err(Error::Damaged(_))), "{nothing:?}");
}

#[test]
fn a_picture_within_the_limits_is_made_and_no_other() {
    let (mut dice, mut decoder) = (Dice::new(4), Decoder::default());
    let (shown, file) = made_up([128, 96, 3], true, &mut dice);
    let picture = |limits: Limits, discard, decoder: &mut Decoder| decoder.picture(&file, discard, &limits);
    let limits = Limits::default();
    let small = Limits { side: 64, ..limits };
    assert_eq!(picture(small, 0, &mut decoder).map(|_| ()), Err(Error::TooLarge));
    let (made, _) = picture(small, 1, &mut decoder).expect("half of it is within the limits");
    let half = Mip {
        width: 64,
        height: 48,
        start: 0,
    };
    assert_eq!((made.discard, &made.levels[..]), (1, &[half][..]));
    // no room for the mips, that nobody asks for
    let tight = Limits {
        bytes: shown.len() as u64,
        ..limits
    };
    assert!(picture(tight, 0, &mut decoder).expect("it is within the limits").1 == shown);
    let too_tight = Limits {
        bytes: shown.len() as u64 - 1,
        ..limits
    };
    assert_eq!(picture(too_tight, 0, &mut decoder).map(|_| ()), Err(Error::TooLarge));
}
