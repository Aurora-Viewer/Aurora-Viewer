//! Whole files: a picture goes through the transforms of the standard, forwards, and through the witness's block encoder; what comes out of
//! its file is that picture again, at every reduction.

use super::*;
use crate::block::{Job, SIDE};
use crate::file::tests::read_in;
use crate::file::tests::writer::{Band, Block, Header, write};
use crate::witness::blocks::Dice;
use crate::witness::{self, Samples, place};

/// The block decoder of the standard, as a machine. It leaves the squares that are not in its map as they were.
struct Witness;

impl Blocks for Witness {
    unsafe fn run(&mut self, jobs: &[Job], done: &mut dyn FnMut(usize, u64)) {
        for (number, job) in jobs.iter().enumerate() {
            let (cell, map) = witness::decode(&witness::blocks::Block {
                data: job.data.to_vec(),
                w: job.w,
                h: job.h,
                band: job.band,
                planes: job.planes,
                passes: job.passes,
                lossless: job.lossless,
            });
            // SAFETY: the caller's word.
            let out = unsafe { &mut (*job.out).0 };
            for (at, (to, sample)) in out.iter_mut().zip(&cell.0).enumerate() {
                let (x, y) = (at % SIDE, at / SIDE);
                *to = if map >> (y / 8 * 8 + x / 8) & 1 == 1 { *sample } else { 0x7A7A };
            }
            done(number, map);
        }
    }
}

/// Numbers in rows.
#[derive(Clone)]
struct Plane {
    width: usize,
    values: Vec<f64>,
}

/// A level of the forward wavelets on a line: low samples in the even places, high ones in the odd ones (F.4.8).
fn analyse(line: &mut [f64], lossless: bool) {
    let count = line.len();
    if count == 1 {
        return;
    }
    let mirrored = |place: usize| {
        let period = 2 * (count - 1);
        (place % period).min(period - place % period)
    };
    let step = |line: &mut [f64], first: usize, change: &dyn Fn(f64) -> f64| {
        for at in (first..count).step_by(2) {
            line[at] += change(line[mirrored(at + 2 * count - 3)] + line[mirrored(at + 1)]);
        }
    };
    if lossless {
        step(line, 1, &|sum| -(sum / 2.0).floor());
        step(line, 0, &|sum| ((sum + 2.0) / 4.0).floor());
        return;
    }
    for (first, factor) in [
        (1, -1.586134342059924),
        (0, -0.052980118572961),
        (1, 0.882911075530934),
        (0, 0.443506852043971),
    ] {
        step(line, first, &|sum| factor * sum);
    }
    let gain = 1.230174104914001;
    for (at, sample) in line.iter_mut().enumerate() {
        *sample *= if at % 2 == 0 { 1.0 / gain } else { gain };
    }
}

impl Plane {
    /// One level of the wavelets, down then across: the four bands.
    fn split(&self, lossless: bool) -> [Plane; 4] {
        let (width, height) = (self.width, self.values.len() / self.width);
        let mut values = self.values.clone();
        for column in 0..width {
            let mut line: Vec<f64> = values.iter().skip(column).step_by(width).copied().collect();
            analyse(&mut line, lossless);
            for (row, sample) in line.into_iter().enumerate() {
                values[row * width + column] = sample;
            }
        }
        for line in values.chunks_mut(width) {
            analyse(line, lossless);
        }
        std::array::from_fn(|kind| {
            let (across, down) = (kind & 1, kind >> 1);
            let columns = (across..width).step_by(2);
            Plane {
                width: columns.len(),
                values: (down..height)
                    .step_by(2)
                    .flat_map(|row| columns.clone().map(move |column| (row, column)))
                    .map(|(row, column)| values[row * width + column])
                    .collect(),
            }
        })
    }
}

/// A picture as the encoder takes it: by component, its samples from 0 to 255.
fn any_picture(dice: &mut Dice, [width, height]: [usize; 2], components: usize) -> Vec<Plane> {
    let mut planes = Vec::new();
    for _ in 0..components {
        let noise = dice.of(&[1, 6, 100]);
        let slopes = [dice.below(9) as f64 / 8.0 - 0.5, dice.below(9) as f64 / 8.0 - 0.5];
        // a darker rectangle on a slope, and noise
        let (left, top, shade) = (dice.below(width), dice.below(height), dice.below(255) as f64);
        let mut sample = |at: usize| {
            let (x, y) = (at % width, at / width);
            let slope = 128.0 + slopes[0] * x as f64 + slopes[1] * y as f64;
            let base = if x >= left && y >= top && x < left + 40 && y < top + 70 {
                shade
            } else {
                slope
            };
            (base + dice.below(noise) as f64).round().clamp(0.0, 255.0)
        };
        planes.push(Plane {
            width,
            values: (0..width * height).map(&mut sample).collect(),
        });
    }
    planes
}

/// The samples of the components, centred on zero, once through the colour transform (annex G).
fn to_codec(picture: &[Plane], header: &Header) -> Vec<Plane> {
    let mut planes = picture.to_vec();
    planes
        .iter_mut()
        .flat_map(|plane| &mut plane.values)
        .for_each(|sample| *sample -= 128.0);
    if header.has_colour_transform {
        for at in 0..planes[0].values.len() {
            let [r, g, b] = [0, 1, 2].map(|component| planes[component].values[at]);
            let codec = if header.lossless {
                [((r + 2.0 * g + b) / 4.0).floor(), b - g, r - g]
            } else {
                [
                    0.299 * r + 0.587 * g + 0.114 * b,
                    -0.168736 * r - 0.331264 * g + 0.5 * b,
                    0.5 * r - 0.418688 * g - 0.081312 * b,
                ]
            };
            for (component, sample) in codec.into_iter().enumerate() {
                planes[component].values[at] = sample;
            }
        }
    }
    planes
}

/// The pixels of samples that went through [`to_codec`], as exact as can be.
fn to_pixels(planes: &[Plane], header: &Header) -> Vec<u8> {
    let pixel = |at: usize| {
        let mut samples: Vec<f64> = planes.iter().take(4).map(|plane| plane.values[at]).collect();
        if header.has_colour_transform {
            let (y, u, v) = (samples[0], samples[1], samples[2]);
            let green = if header.lossless {
                y - ((u + v) / 4.0).floor()
            } else {
                y - 0.344136 * u - 0.714136 * v
            };
            let [red, blue] = if header.lossless {
                [v + green, u + green]
            } else {
                [y + 1.402 * v, y + 1.772 * u]
            };
            samples[..3].copy_from_slice(&[red, green, blue]);
        }
        let bytes: Vec<u8> = samples
            .iter()
            .map(|sample| (sample + 128.0).round().clamp(0.0, 255.0) as u8)
            .collect();
        match bytes[..] {
            [grey] => [grey, grey, grey, 255],
            [grey, alpha] => [grey, grey, grey, alpha],
            [red, green, blue] => [red, green, blue, 255],
            _ => [bytes[0], bytes[1], bytes[2], bytes[3]],
        }
    };
    (0..planes[0].values.len()).flat_map(pixel).collect()
}

/// The blocks of a band, whole: every pass in the first layer.
fn code(samples: &Plane, band: Band, component: usize, step: f64, blocks: &mut [Block]) {
    for block in blocks.iter_mut().filter(|block| (block.component, block.band) == (component, band)) {
        let mut truth = Samples::none();
        let mut largest = 0;
        for (y, x) in (0..block.height).flat_map(|y| (0..block.width).map(move |x| (y, x))) {
            let sample = samples.values[(SIDE * block.row + y) * samples.width + SIDE * block.column + x];
            let magnitude = (sample.abs() / step).floor() as u32;
            truth.magnitude[place(x, y)] = magnitude;
            truth.negative[place(x, y)] = u32::from(sample < 0.0);
            largest = largest.max(magnitude);
        }
        if largest == 0 {
            continue;
        }
        block.planes = (largest.ilog2() + 1) as usize;
        let passes = 3 * block.planes - 2;
        let shape = witness::Shape {
            w: block.width,
            h: block.height,
            band: band.kind as u8,
            planes: block.planes as u32,
            passes: passes as u32,
        };
        block.layers[0] = (passes, witness::encode(shape, &truth));
    }
}

/// A file of `picture`, and what its decoder must give at each reduction.
fn encode(picture: &[Plane], header: &Header, dice: &mut Dice) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut blocks = header.blocks();
    let mut low = to_codec(picture, header);
    let mut right = vec![to_pixels(&low, header)];
    let steps: Vec<(Band, f64)> = header
        .bands()
        .into_iter()
        .enumerate()
        .map(|(number, band)| {
            let (exponent, mantissa) = header.step(number);
            // equation E-3
            let range = 8 + [0, 1, 1, 2][band.kind];
            let step = 2f64.powi(range - exponent as i32) * (1.0 + mantissa as f64 / 2048.0);
            (band, if header.lossless { 1.0 } else { step })
        })
        .collect();
    for resolution in (0..=header.levels).rev() {
        for (component, low) in low.iter_mut().enumerate() {
            let bands = if resolution == 0 {
                vec![low.clone()]
            } else {
                low.split(header.lossless).to_vec()
            };
            for &(band, step) in steps.iter().filter(|(band, _)| band.resolution == resolution) {
                code(&bands[band.kind], band, component, step, &mut blocks);
            }
            *low = bands[0].clone();
        }
        if resolution > 0 {
            right.push(to_pixels(&low, header));
        }
    }
    (write(header, &blocks, dice).bytes, right)
}

fn header([width, height]: [usize; 2], components: usize, levels: usize, lossless: bool, dice: &mut Dice) -> Header {
    // enough planes for whole samples; or steps of 1 / 16 to 1 / 8 of a grey level
    let mut step = || if lossless { (11, 0) } else { (13, dice.below(2048)) };
    Header {
        width,
        height,
        components,
        levels,
        layers: 1,
        is_by_resolution: false,
        lossless,
        has_colour_transform: components >= 3,
        guard_bits: 2,
        steps: (0..=3 * levels).map(|_| step()).collect(),
        is_derived: false,
        is_terse: false,
    }
}

#[test]
fn a_picture_comes_back_from_its_file_at_every_reduction() {
    let (mut dice, mut texture, mut work, mut pixels) = (Dice::new(1), Texture::default(), Work::default(), Vec::new());
    let sizes = [
        [1, 1],
        [2, 1],
        [1, 7],
        [5, 3],
        [16, 16],
        [31, 33],
        [130, 20],
        [64, 64],
        [20, 390],
        [150, 210],
    ];
    for (n, size) in sizes.into_iter().enumerate() {
        for lossless in [false, true] {
            let header = header(size, 1 + (n + usize::from(lossless)) % 5, n % 6, lossless, &mut dice);
            let picture = any_picture(&mut dice, size, header.components);
            let (bytes, right) = encode(&picture, &header, &mut dice);
            for (discard, right) in right.iter().enumerate() {
                assert_eq!(read_in(&mut texture, &bytes, discard), Ok(()));
                let alpha = super::picture(&texture, &bytes, &mut Witness, &mut work, &mut pixels).expect("samples of a true picture");
                assert_eq!(alpha.is_some(), [2, 4, 5].contains(&header.components));
                let worst = right.iter().zip(&pixels).map(|(right, made)| right.abs_diff(*made)).max();
                assert!(
                    worst <= Some(u8::from(!lossless)),
                    "{worst:?} away, {discard} times halved: {header:?}"
                );
            }
        }
    }
}

/// The reader judges by the bit-planes, which say less than twice what the samples are. What it lets through, the strips see and tell.
#[test]
fn samples_that_are_too_large_are_told() {
    let (mut dice, mut texture) = (Dice::new(3), Texture::default());
    let (width, step) = (20, 256.0);
    let mut header = header([width, 20], 1, 0, false, &mut dice);
    (header.steps, header.guard_bits) = (vec![(0, 0)], 4);
    // two steps and a half, then three and a half: 640 grey levels, and 896
    for (steps, right) in [(2.0, Ok(None)), (3.0, Err(Beyond))] {
        let samples = Plane {
            width,
            values: (0..width * 20).map(|at| steps * step * (at % 2) as f64).collect(),
        };
        let mut blocks = header.blocks();
        code(&samples, header.bands()[0], 0, step, &mut blocks);
        let bytes = write(&header, &blocks, &mut dice).bytes;
        assert_eq!(read_in(&mut texture, &bytes, 0), Ok(()));
        let made = super::picture(&texture, &bytes, &mut Witness, &mut Work::default(), &mut Vec::new());
        assert_eq!(made, right, "{steps} steps");
    }
}

#[test]
fn a_picture_of_one_colour_is_filled_with_it() {
    let (mut dice, mut texture, mut work, mut pixels) = (Dice::new(2), Texture::default(), Work::default(), Vec::new());
    for n in 0..60 {
        let size = [1 + dice.below(200), 1 + dice.below(300)];
        let mut header = header(size, 1 + n % 4, 5, n % 2 == 0, &mut dice);
        header.has_colour_transform &= !dice.one_in(3);
        // (128 leaves no block at all)
        let colour: Vec<f64> = (0..header.components)
            .map(|_| dice.of(&[0, 12, 100, 128, 249, 254, 255]) as f64)
            .collect();
        let mut picture = any_picture(&mut dice, size, header.components);
        for (plane, value) in picture.iter_mut().zip(&colour) {
            plane.values.fill(*value);
        }
        let is_flat = n % 5 != 0 || size == [1, 1];
        if !is_flat {
            // one sample of the last corner, as far from the others as can be
            let last = &mut picture[0].values[size[0] * size[1] - 1];
            *last = if *last < 128.0 { 255.0 } else { 0.0 };
        }
        let (bytes, right) = encode(&picture, &header, &mut dice);
        for (discard, right) in right.iter().enumerate() {
            assert_eq!(read_in(&mut texture, &bytes, discard), Ok(()));
            assert!(texture.may_be_of_one_colour() || !is_flat);
            let alpha = super::picture(&texture, &bytes, &mut Witness, &mut work, &mut pixels).expect("samples of a true picture");
            let near = |made: &u8, right: &u8| made.abs_diff(*right) <= u8::from(!header.lossless);
            assert!(
                pixels.iter().zip(right).all(|(made, right)| near(made, right)),
                "{header:?}, {colour:?}"
            );
            if is_flat {
                assert!(
                    pixels.as_chunks::<4>().0.iter().all(|pixel| *pixel == pixels[..4]),
                    "{header:?}, {colour:?}"
                );
            }
            // the alphas are those of the picture, and not of its mips
            let alphas = pixels[..right.len()].iter().skip(3).step_by(4);
            let count = |range: std::ops::Range<u8>| alphas.clone().filter(|alpha| range.contains(alpha)).count();
            let right_alpha = Alpha {
                clear: count(0..250),
                partial: count(13..243),
                texels: right.len() / 4,
                full: count(0..255) == 0,
            };
            assert_eq!(alpha, texture.has_alpha().then_some(right_alpha));
        }
    }
}
