//! The pixels that a file of the maker must decode to, worked out from the samples that it was made from.

use super::options::Options;
use super::packets::tile_planes;
use super::tile::Tile;

/// Components that a picture shows, at most.
const SHOWN: usize = 4;

/// Width, height, and RGBA8.
#[derive(Clone, PartialEq, Eq)]
pub struct Pixels {
    pub width: usize,
    pub height: usize,
    pub bytes: Vec<u8>,
}

/// The size of a component once halved, and that of the picture: the largest of the components that it shows.
fn component_size(options: &Options, component: usize, discard: u32) -> (usize, usize) {
    let area = options.area(component).halved(discard);
    (area.width(), area.height())
}

fn picture_size(options: &Options, discard: u32) -> (usize, usize) {
    let shown = 0..options.components.len().min(SHOWN);
    let sizes = shown.map(|component| component_size(options, component, discard));
    sizes.fold((0, 0), |most, size| (most.0.max(size.0), most.1.max(size.1)))
}

/// How many times the file can be halved: as often as the components in use have levels in every tile, and as long as a pixel is left.
pub fn most_halvings(options: &Options) -> u32 {
    let shown = options.tile_components().filter(|&(_, component)| (component as usize) < SHOWN);
    let levels = shown
        .map(|(tile, component)| options.style_of(tile, component).levels)
        .min()
        .unwrap_or(0);
    let has_a_pixel = |&discard: &u32| {
        let (width, height) = picture_size(options, discard);
        width * height > 0
    };
    (0..=levels).rev().find(has_a_pixel).unwrap_or(0)
}

/// The pixels of components, each on its own grid.
fn pixels(options: &Options, samples: &[Vec<i64>], discard: u32) -> Pixels {
    let (width, height) = picture_size(options, discard);
    let value = |number: usize, column: usize, row: usize| {
        let (own_width, own_height) = component_size(options, number, discard);
        let component = &options.components[number];
        let middle = 1i64 << (component.depth - 1);
        // one that has no sample at all is mid-grey
        let sample = if own_width * own_height == 0 {
            if component.is_signed { 0 } else { middle }
        } else {
            samples[number][row * own_height / height * own_width + column * own_width / width]
        };
        let value = sample + if component.is_signed { middle } else { 0 };
        if component.depth > 8 {
            (value >> (component.depth - 8)) as u8
        } else {
            let most = (1i64 << component.depth) - 1;
            ((2 * 255 * value + most) / (2 * most)) as u8
        }
    };
    let mut bytes = vec![];
    for row in 0..height {
        for column in 0..width {
            let value = |number| value(number, column, row);
            let first = value(0);
            bytes.extend(match options.components.len() {
                1 => [first, first, first, 255],
                2 => [first, first, first, value(1)],
                3 => [first, value(1), value(2), 255],
                _ => [first, value(1), value(2), value(3)],
            });
        }
    }
    Pixels { width, height, bytes }
}

/// What the lossless file of `samples` gives when it is read `discard` times halved: the low bands of the encoder itself.
fn low_bands(options: &Options, samples: &[Vec<i64>], discard: u32) -> Vec<Vec<i64>> {
    let samples = &samples[..samples.len().min(SHOWN)];
    let areas: Vec<_> = (0..samples.len())
        .map(|component| options.area(component).halved(discard))
        .collect();
    let mut all: Vec<Vec<i64>> = areas.iter().map(|area| vec![0; area.width() * area.height()]).collect();
    for tile in 0..options.tile_count() {
        let mut planes = tile_planes(&Tile::new(options, tile), samples);
        for _ in 0..discard {
            planes = planes.into_iter().map(|plane| plane.split(true)).map(|[low, ..]| low).collect();
        }
        if options.mixes_colours {
            for index in 0..planes[0].samples.len() {
                let [luminance, blue, red] = [0, 1, 2].map(|number: usize| planes[number].samples[index]);
                let green = luminance - ((blue + red) / 4.0).floor();
                for (plane, sample) in planes.iter_mut().zip([red + green, green, blue + green]) {
                    plane.samples[index] = sample;
                }
            }
        }
        for (number, plane) in planes.iter().enumerate() {
            let component = &options.components[number];
            let middle = 1i64 << (component.depth - 1);
            let shift = if component.is_signed { 0 } else { middle };
            for (place, sample) in plane.place.places().zip(&plane.samples) {
                let sample = (*sample as i64).clamp(-middle, middle - 1) + shift;
                all[number][areas[number].index(place)] = sample;
            }
        }
    }
    all
}

/// The picture that a decoder must find; `None` where only a decoder can tell, for a file that loses something, once halved.
pub fn expected(options: &Options, samples: &[Vec<i64>], discard: u32) -> Option<Pixels> {
    match discard.min(most_halvings(options)) {
        0 => Some(pixels(options, samples, 0)),
        halvings if options.is_exact() => Some(pixels(options, &low_bands(options, samples, halvings), halvings)),
        _ => None,
    }
}

/// How far from it a pixel may be, in levels of its component: a file that loses something is as far as its steps. `None` when it may be
/// anywhere, for blocks that lack passes.
fn tolerance(options: &Options) -> Option<f64> {
    if options.is_exact() {
        return Some(0.0);
    }
    let least_depth = options.components.iter().map(|component| component.depth).min().unwrap_or(8);
    let levels_of_a_step = 2f64.powi(8 - least_depth.max(8) as i32);
    (!options.cuts_passes).then(|| 2.0 + 8.0 * options.coarsest_step() * levels_of_a_step)
}

/// What is wrong with a picture, if something is.
pub fn complaint(options: &Options, expected: &Pixels, found: &Pixels) -> Option<String> {
    let size = |pixels: &Pixels| (pixels.width, pixels.height, pixels.bytes.len());
    if size(expected) != size(found) {
        return Some(format!("{:?} for {:?}", size(found), size(expected)));
    }
    // the component of each of the four bytes of a pixel, and how far apart two of its levels are
    let of_byte = if options.components.len() < 3 { [0, 0, 0, 1] } else { [0, 1, 2, 3] };
    let level = of_byte.map(|number: usize| {
        let depth = options.components.get(number).map_or(8, |component| component.depth.min(8));
        255u32.div_ceil((1 << depth) - 1)
    });
    let apart = |(index, (a, b)): (usize, (&u8, &u8))| u32::from(a.abs_diff(*b)).div_ceil(level[index % 4]);
    let far = expected.bytes.iter().zip(&found.bytes).enumerate().map(apart).max().unwrap_or(0);
    let tolerance = tolerance(options)?;
    (f64::from(far) > tolerance).then(|| format!("{far} levels from the original, for {tolerance:.1}"))
}
