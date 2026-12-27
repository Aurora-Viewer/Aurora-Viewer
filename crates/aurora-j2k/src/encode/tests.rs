//! Whole files, read back by the general decoder of this crate; and the made-up pictures that the tests of the other modules share.

pub mod definitions;
pub mod packet_reader;

use super::instructions::Instructions;
use super::*;
use crate::general::{self, Made, Want};
use crate::picture::Limits;
use crate::single;
use crate::witness::blocks::Dice;

/// What a made-up picture looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// Any number in any sample.
    Noise,
    /// Soft shades, and a little grain.
    Soft,
    /// Shapes of all sizes, the larger the stronger, as in a photograph.
    Clouds,
    /// One colour.
    Flat,
    /// A few points on a black ground.
    Points,
    /// Waves that get shorter from left to right; the alpha has clear parts and full ones.
    Waves,
    /// White and black, in squares of one pixel to nine: the largest differences that there are.
    Squares,
}

impl Look {
    pub const ALL: [Look; 7] = [
        Look::Noise,
        Look::Soft,
        Look::Clouds,
        Look::Flat,
        Look::Points,
        Look::Waves,
        Look::Squares,
    ];
}

/// The pixels of such a picture.
pub fn pixels(width: usize, height: usize, components: usize, look: Look, dice: &mut Dice) -> Vec<u8> {
    let (across, down) = (dice.below(7) + 1, dice.below(5) + 1);
    let side = dice.below(9) + 1;
    // for each size of cloud, a random number at each corner of squares of that side
    const CLOUDS: [usize; 7] = [1, 2, 4, 8, 16, 32, 64];
    let corners: Vec<f32> = (0..1021).map(|_| dice.below(1000) as f32 / 1000.0 - 0.5).collect();
    let cloud = |x: usize, y: usize, side: usize, component: usize| {
        let corner = |x: usize, y: usize| corners[(x * 37 + y * 101 + side * 7 + component * 211) % corners.len()];
        let (left, top) = (x / side, y / side);
        let (across, down) = ((x % side) as f32 / side as f32, (y % side) as f32 / side as f32);
        let between = |one: f32, other: f32, part: f32| one + part * (other - one);
        let [above, below] = [top, top + 1].map(|y| between(corner(left, y), corner(left + 1, y), across));
        between(above, below, down)
    };
    let mut pixels = Vec::with_capacity(width * height * components);
    for y in 0..height {
        for x in 0..width {
            for component in 0..components {
                pixels.push(match look {
                    Look::Noise => dice.bits() as u8,
                    Look::Soft => {
                        // up and down, without an edge
                        let shade = ((x * across + y * down) / 2 + component * 40) % 500;
                        (shade.min(500 - shade) + dice.below(5)) as u8
                    }
                    Look::Clouds => {
                        let clouds = |component| {
                            CLOUDS
                                .iter()
                                .map(|&side| cloud(x, y, side, component) * 9.0 * (side as f32).sqrt())
                                .sum::<f32>()
                        };
                        // (what all colours share, and a little of their own)
                        (128.0 + clouds(5) + 0.3 * clouds(component)) as u8
                    }
                    Look::Flat => [10, 200, 255, 0, 77][component],
                    Look::Points => u8::from(dice.one_in(500)) * 255,
                    Look::Waves if component == 3 => u8::from((x / 9 + y / 7) % 2 == 1) * 255,
                    Look::Waves => (x * x / 50 + y * component) as u8,
                    Look::Squares => u8::from((x / side + y / side) % 2 == component % 2) * 255,
                });
            }
        }
    }
    pixels
}

/// A picture that owns its pixels.
pub struct MadeUp {
    pub width: usize,
    pub height: usize,
    pub components: usize,
    pub look: Look,
    pub pixels: Vec<u8>,
}

impl MadeUp {
    pub fn new(width: usize, height: usize, components: usize, look: Look, dice: &mut Dice) -> Self {
        MadeUp {
            width,
            height,
            components,
            look,
            pixels: pixels(width, height, components, look, dice),
        }
    }

    pub fn picture(&self) -> Picture<'_> {
        Picture {
            width: self.width,
            height: self.height,
            components: self.components,
            pixels: &self.pixels,
        }
    }

    /// What a decoder shows of it: grey, grey and alpha, colours, or the first four components.
    pub fn shown(&self) -> Vec<u8> {
        let shown = self.pixels.chunks_exact(self.components).map(|pixel| match *pixel {
            [grey] => [grey, grey, grey, 255],
            [grey, alpha] => [grey, grey, grey, alpha],
            [red, green, blue] => [red, green, blue, 255],
            [red, green, blue, alpha, ..] => [red, green, blue, alpha],
            [] => unreachable!("a component at least"),
        });
        shown.flatten().collect()
    }
}

impl std::fmt::Display for MadeUp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} x {} x {}, {:?}", self.width, self.height, self.components, self.look)
    }
}

const CONTENTS: [TextureContent; 3] = [TextureContent::Colour, TextureContent::Data, TextureContent::Normal];

/// The file of a picture, which is the same with all kinds of instructions.
fn file(made_up: &MadeUp, lossless: bool, content: TextureContent) -> Vec<u8> {
    let file = encode(&made_up.picture(), lossless, content).expect("a picture that is taken");
    for instructions in Instructions::all() {
        let own = encode_with(instructions, &made_up.picture(), lossless, content);
        assert!(own.is_ok_and(|own| own == file), "{made_up}: other bytes with {instructions:?}");
    }
    file
}

/// What a decoder makes of a file, halved `discard` times.
pub fn read(file: &[u8], discard: u32) -> (Made, Vec<u8>) {
    let mut pixels = vec![];
    let want = Want { mips: false, proof: true };
    let mut decoder = general::Decoder::default();
    let made = decoder.decode(
        file,
        discard,
        want,
        &Limits::default(),
        &mut single::Decoder::default(),
        &mut pixels,
    );
    (made.expect("a file that says something"), pixels)
}

/// The mean of the squared differences.
pub fn error(one: &[u8], other: &[u8]) -> f64 {
    assert_eq!(one.len(), other.len());
    let squares = one.iter().zip(other).map(|(&one, &other)| f64::from(one.abs_diff(other)).powi(2));
    squares.sum::<f64>() / one.len() as f64
}

/// Encodes a picture, reads it back, and checks all that is promised of the file.
fn round_trip(made_up: &MadeUp, lossless: bool, content: TextureContent) {
    let file = file(made_up, lossless, content);
    let (made, pixels) = read(&file, 0);
    let shown = made_up.shown();
    assert!(made.is_complete, "{made_up}: a file that is not whole");
    assert_eq!(made.components, made_up.components.min(4), "{made_up}");
    assert_eq!(made.is_lossless, lossless, "{made_up}");
    if lossless {
        assert!(pixels == shown, "{made_up}, {content:?}: a pixel has changed");
        return;
    }
    assert!(file.len() <= (made_up.pixels.len() / 8).max(600), "{made_up}: {} bytes", file.len());
    let error = error(&pixels, &shown);
    // what is easy to say is said well; noise is not, and an eighth of its size leaves two thirds of its energy
    let most = match made_up.look {
        Look::Flat => 0.5,
        Look::Soft | Look::Points | Look::Waves => 3.0,
        Look::Clouds => 40.0,
        Look::Squares => 500.0,
        Look::Noise => 4100.0,
    };
    assert!(error <= most, "{made_up}, {content:?}: {error} in {} bytes", file.len());
}

#[test]
fn pictures_of_every_size_and_shape_come_back() {
    let mut dice = Dice::new(1);
    let sides = [1, 2, 3, 4, 5, 8, 13, 16, 31, 32, 33, 64, 65, 100, 129];
    for i in 0..60 {
        let (width, height) = (sides[i % sides.len()], dice.of(&sides));
        let made_up = MadeUp::new(width, height, i % 5 + 1, dice.of(&Look::ALL), &mut dice);
        round_trip(&made_up, i % 2 == 0, CONTENTS[i / 2 % 3]);
    }
}

#[test]
fn pictures_of_every_look_and_number_of_components_come_back() {
    let mut dice = Dice::new(2);
    for components in 1..=5 {
        for (i, look) in Look::ALL.into_iter().enumerate() {
            let made_up = MadeUp::new(48 + 4 * i, 70, components, look, &mut dice);
            for lossless in [false, true] {
                round_trip(&made_up, lossless, CONTENTS[(components + i) % 3]);
            }
        }
    }
}

/// A viewer asks for the first bytes of a texture, then for more.
#[test]
fn a_file_cut_anywhere_gives_a_picture_and_more_bytes_a_better_one() {
    let mut dice = Dice::new(3);
    let shapes = [(64, 64, 3), (50, 37, 4), (33, 90, 1), (4, 4, 3)];
    for (i, (width, height, components)) in shapes.into_iter().enumerate() {
        for lossless in [false, true] {
            let made_up = MadeUp::new(width, height, components, Look::ALL[i % 2], &mut dice);
            let file = file(&made_up, lossless, CONTENTS[i % 3]);
            let first = file.windows(2).position(|two| two == [0xFF, 0x93]).expect("a tile") + 2;
            let mut least = f64::MAX;
            for end in (first..file.len()).step_by((file.len() / 60).max(1)) {
                let (made, pixels) = read(&file[..end], 0);
                assert!(!made.is_complete);
                let error = error(&pixels, &made_up.shown());
                // (a pass that is cut may take some samples a little further from their values)
                assert!(
                    error <= 1.25 * least + 2.0,
                    "{made_up}: {end} bytes give {error}, fewer gave {least}"
                );
                least = least.min(error);
            }
        }
    }
}

/// A texture is mostly seen from far.
#[test]
fn a_file_has_every_halving_of_its_picture() {
    let mut dice = Dice::new(4);
    for look in [Look::Flat, Look::Soft] {
        let made_up = MadeUp::new(100, 70, 4, look, &mut dice);
        let shown = made_up.shown();
        for lossless in [false, true] {
            let file = file(&made_up, lossless, TextureContent::Colour);
            for discard in 1..=5 {
                let (made, pixels) = read(&file, discard);
                let side = 1 << discard;
                let (width, height) = (100_usize.div_ceil(side), 70_usize.div_ceil(side));
                assert_eq!((made.levels[0].width, made.levels[0].height), (width, height));
                // It has about the colours of the pixels that it keeps. (Where shades turn, a small one cannot.)
                if look == Look::Flat || discard <= 2 {
                    let kept = (0..height).flat_map(|y| (0..width).map(move |x| (y * 100 + x) * side * 4));
                    let kept: Vec<u8> = kept.flat_map(|at| shown[at..at + 4].iter().copied()).collect();
                    assert!(
                        error(&pixels, &kept) < if look == Look::Flat { 0.5 } else { 60.0 },
                        "{made_up}, 1/{side}: {}",
                        error(&pixels, &kept)
                    );
                }
            }
        }
    }
}

/// Where a pattern comes back every few pixels, the samples of a band are alike: if what a pass takes off the error was only known more or
/// less, it would be wrong the same way for all of them.
#[test]
fn a_pattern_of_a_few_pixels_loses_nothing_that_shows() {
    let patterns: [fn(usize, usize) -> bool; 5] = [
        |x, y| (x + y) % 2 == 0,
        |x, _| x % 2 == 0,
        |_, y| y % 2 == 0,
        |x, _| x / 2 % 2 == 0,
        |_, y| y % 4 == 0,
    ];
    for (i, is_ink) in patterns.into_iter().enumerate() {
        for ink in [198, 205, 255] {
            let made_up = MadeUp {
                width: 128,
                height: 128,
                components: 3,
                look: Look::Squares,
                pixels: (0..128 * 128)
                    .flat_map(|at| [if is_ink(at % 128, at / 128) { ink } else { 0 }; 3])
                    .collect(),
            };
            let file = file(&made_up, false, TextureContent::Colour);
            let error = error(&read(&file, 0).1, &made_up.shown());
            assert!(
                error <= 0.5,
                "pattern {i} of {ink}: {error} in {} bytes, with room for 6144",
                file.len()
            );
        }
    }
}

/// The smallest files have one packet, of a few bytes, that is there or not: what they need is not taken for a byte less.
#[test]
fn a_row_of_pixels_keeps_its_grey() {
    for width in [4, 23] {
        for grey in 0..=255 {
            let made_up = MadeUp {
                width,
                height: 1,
                components: 1,
                look: Look::Flat,
                pixels: vec![grey; width],
            };
            let file = file(&made_up, false, TextureContent::Colour);
            let error = error(&read(&file, 0).1, &made_up.shown());
            assert!(error <= 0.5, "{width} pixels of {grey}: {error} in {} bytes", file.len());
        }
    }
}

/// Noise of all numbers takes an eighth more than its pixels at most. The worst noise that was found is near black or near white everywhere:
/// less than a quarter more. Of that one, the largest texture, 2,048 x 2,048 pixels of four components, takes 18.9 MiB.
#[test]
fn noise_takes_a_quarter_more_than_its_pixels_at_most() {
    let mut dice = Dice::new(6);
    for components in 1..=5 {
        for content in CONTENTS {
            let [all_numbers, mut worst] = [0; 2].map(|_| MadeUp::new(128, 128, components, Look::Noise, &mut dice));
            for pixel in &mut worst.pixels {
                *pixel = if *pixel < 128 { *pixel % 16 } else { 240 + *pixel % 16 };
            }
            for (made_up, part) in [(all_numbers, 8), (worst, 4)] {
                let file = file(&made_up, true, content);
                assert!(
                    file.len() * part < made_up.pixels.len() * (part + 1),
                    "{made_up}, {content:?}: {} bytes",
                    file.len()
                );
            }
        }
    }
}

#[test]
fn a_normal_map_goes_through_the_colour_transform_if_that_is_smaller() {
    let mut dice = Dice::new(7);
    // three samples that are alike, and three that have nothing to do with each other
    let mut grey = MadeUp::new(64, 64, 1, Look::Noise, &mut dice);
    grey.components = 3;
    grey.pixels = grey.pixels.iter().flat_map(|&grey| [grey; 3]).collect();
    let noise = MadeUp::new(64, 64, 3, Look::Noise, &mut dice);
    for (made_up, is_smaller) in [(grey, true), (noise, false)] {
        let [colour, data, normal] = CONTENTS.map(|content| file(&made_up, true, content));
        assert_eq!(colour.len() < data.len(), is_smaller);
        assert!(normal == if is_smaller { colour } else { data });
        // a lossy one is data
        let [data, normal] = [TextureContent::Data, TextureContent::Normal].map(|content| file(&made_up, false, content));
        assert!(normal == data);
    }
}

#[test]
fn what_is_no_picture_is_refused() {
    let cases = [
        ((0, 5, 3), 0, Error::Sizes),
        ((5, 0, 3), 0, Error::Sizes),
        ((5, 5, 0), 0, Error::Sizes),
        ((5, 5, 6), 150, Error::Sizes),
        ((2049, 1, 1), 2049, Error::Sizes),
        ((1, 2049, 1), 2049, Error::Sizes),
        ((usize::MAX, usize::MAX, 5), 5, Error::Sizes),
        ((5, 5, 3), 74, Error::Pixels),
        ((5, 5, 3), 76, Error::Pixels),
        ((2048, 2048, 5), 0, Error::Pixels),
    ];
    for ((width, height, components), bytes, wanted) in cases {
        let picture = Picture {
            width,
            height,
            components,
            pixels: &vec![0; bytes],
        };
        for lossless in [false, true] {
            let refused = encode(&picture, lossless, TextureContent::Colour).expect_err("no picture");
            assert_eq!(refused, wanted, "{width} x {height} x {components}, {bytes} bytes");
        }
    }
}
