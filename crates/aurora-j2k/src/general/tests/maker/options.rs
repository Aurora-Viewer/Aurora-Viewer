//! What a file is made of: every choice that Part 1 leaves to an encoder.

use super::rect::Rect;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Range, RangeInclusive};

/// Coding passes that a packet can bring to a block, at most.
pub const MOST_PASSES: u32 = 164;

#[derive(Clone, Debug, PartialEq)]
pub struct Component {
    pub depth: u32,
    pub is_signed: bool,
    /// It has a sample for that many columns, and rows, of the reference grid.
    pub step: (u64, u64),
}

/// How a component is cut and coded: what COD and COC say.
#[derive(Clone, Debug)]
pub struct Style {
    pub levels: u32,
    /// log2 of the sides of a block.
    pub block: (u32, u32),
    /// How its blocks are coded, bit by bit as in the file ([`super::block`]).
    pub block_style: u8,
    pub is_reversible: bool,
    /// log2 of the sides of the precincts, by resolution; empty for the largest ones.
    pub precincts: Vec<(u32, u32)>,
}

/// The kinds of quantisers, by their number in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Steps {
    /// Exponents alone: the steps are powers of two.
    None,
    /// Those of the lowest band, from which the others follow.
    Derived,
    EachBand,
}

/// What QCD and QCC say.
#[derive(Clone, Debug)]
pub struct Quantiser {
    pub steps: Steps,
    pub guard_bits: u32,
    /// About the step of the finest bands.
    pub finest: f64,
}

/// A stretch of packets in an order of its own.
#[derive(Clone, Debug)]
pub struct Change {
    pub resolutions: Range<u32>,
    pub components: Range<u32>,
    pub layers: u32,
    pub order: u8,
}

/// Where something is said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Nowhere,
    MainHeader,
    /// In the first part of each tile.
    Tiles,
    /// In the tile-part that starts with it.
    Parts,
}

/// The boxes of JP2 around the codestream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boxes {
    None,
    Plain,
    /// The box of the codestream has its length in eight bytes.
    Long,
    /// It goes on to the end of the file.
    Open,
    /// A palette, channel definitions, a resolution, depths, and something after the codestream.
    Many,
}

/// What the picture shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
    /// Waves, shapes, and noise in some components.
    Shapes,
    Noise,
    /// Each component has one value.
    OneValue,
    /// The value in the middle of the range, that is nothing at all for a decoder, but in a few places.
    Dots,
}

#[derive(Clone, Debug)]
pub struct Options {
    /// The picture, the corner of the first tile, and the size of a tile, on the reference grid.
    pub place: Rect,
    pub tile_start: (u64, u64),
    pub tile_size: (u64, u64),
    pub components: Vec<Component>,
    /// How all the components are coded, and some of them alone.
    pub style: Style,
    pub own_styles: BTreeMap<u32, Style>,
    pub quantiser: Quantiser,
    pub own_quantisers: BTreeMap<u32, Quantiser>,
    /// The same in the header of a tile, for a component or for all of them.
    pub tile_styles: BTreeMap<(u64, Option<u32>), Style>,
    pub tile_quantisers: BTreeMap<(u64, Option<u32>), Quantiser>,
    /// The colours are made into a luminance and two differences.
    pub mixes_colours: bool,
    /// The order of the packets, 0 to 4, its changes, and where these are said.
    pub order: u8,
    pub layers: u32,
    pub changes: Vec<Change>,
    pub changes_in: Place,
    /// The components with a region of interest, whether the tiles say it, and the planes that it is moved up by without need.
    pub interest: BTreeSet<u32>,
    pub interest_in_tiles: bool,
    pub extra_shift: u32,
    /// A SOP segment before each packet, or before some of them only.
    pub has_sop: bool,
    pub leaves_sop_out: bool,
    /// An EPH marker after each packet header.
    pub has_eph: bool,
    /// Where the packet headers are together, if they are: PPM or PPT.
    pub packed_headers: Place,
    /// PLT, PLM and TLM.
    pub has_lengths: bool,
    /// COM and CRG; and markers that nobody knows, with a segment and without.
    pub has_notes: bool,
    pub has_unknown_markers: bool,
    /// Tile-parts of a tile, at most, and whether the tiles take turns.
    pub parts: usize,
    pub takes_turns: bool,
    /// The last tile-part does not say its length.
    pub is_open: bool,
    /// Some blocks lose their last passes.
    pub cuts_passes: bool,
    /// What a packet brings to a block may end with 0xFF. Encoders avoid it: with the header that comes next, it may look like a marker.
    pub ends_in_ff: bool,
    pub boxes: Boxes,
    /// The profile that the file says it keeps to.
    pub profile: u16,
    /// The samples keep to that many bits around the middle of their range, and to `spare_bits` fewer than they have.
    pub most_bits: u32,
    pub spare_bits: u32,
    pub content: Content,
    pub seed: u64,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            place: Rect::new(0..40, 0..30),
            tile_start: (0, 0),
            tile_size: (40, 30),
            components: vec![
                Component {
                    depth: 8,
                    is_signed: false,
                    step: (1, 1)
                };
                3
            ],
            style: Style {
                levels: 3,
                block: (6, 6),
                block_style: 0,
                is_reversible: true,
                precincts: vec![],
            },
            own_styles: BTreeMap::new(),
            quantiser: Quantiser {
                steps: Steps::None,
                guard_bits: 2,
                finest: 0.5,
            },
            own_quantisers: BTreeMap::new(),
            tile_styles: BTreeMap::new(),
            tile_quantisers: BTreeMap::new(),
            mixes_colours: false,
            order: 0,
            layers: 1,
            changes: vec![],
            changes_in: Place::Nowhere,
            interest: BTreeSet::new(),
            interest_in_tiles: false,
            extra_shift: 0,
            has_sop: false,
            leaves_sop_out: false,
            has_eph: false,
            packed_headers: Place::Nowhere,
            has_lengths: false,
            has_notes: false,
            has_unknown_markers: false,
            parts: 1,
            takes_turns: false,
            is_open: false,
            cuts_passes: false,
            ends_in_ff: false,
            boxes: Boxes::None,
            profile: 0,
            most_bits: 40,
            spare_bits: 0,
            content: Content::Shapes,
            seed: 1,
        }
    }
}

/// The bands of a resolution: 0 is the low one, 1 high across, 2 high down, 3 both.
pub fn kinds(resolution: u32) -> RangeInclusive<u32> {
    if resolution == 0 { 0..=0 } else { 1..=3 }
}

/// Bits that a band has more than the samples.
fn gain(kind: u32) -> u32 {
    kind.count_ones()
}

impl Style {
    /// Every band, with its resolution.
    pub fn bands(&self) -> impl Iterator<Item = (u32, u32)> + use<> {
        (0..=self.levels).flat_map(|resolution| kinds(resolution).map(move |kind| (resolution, kind)))
    }

    /// log2 of the sides of the precincts of a resolution.
    pub fn precinct(&self, resolution: u32) -> (u32, u32) {
        self.precincts.get(resolution as usize).copied().unwrap_or((15, 15))
    }
}

impl Options {
    /// A component on its own grid.
    pub fn area(&self, component: usize) -> Rect {
        self.place.divided(self.components[component].step)
    }

    fn tiles_across(&self) -> u64 {
        (self.place.columns.end - self.tile_start.0).div_ceil(self.tile_size.0)
    }

    pub fn tile_count(&self) -> u64 {
        self.tiles_across() * (self.place.rows.end - self.tile_start.1).div_ceil(self.tile_size.1)
    }

    /// A tile on the reference grid.
    pub fn tile(&self, number: u64) -> Rect {
        let across = self.tiles_across();
        let side = |first: u64, size: u64, index: u64, whole: &Range<u64>| {
            (first + index * size).max(whole.start)..(first + (index + 1) * size).min(whole.end)
        };
        Rect::new(
            side(self.tile_start.0, self.tile_size.0, number % across, &self.place.columns),
            side(self.tile_start.1, self.tile_size.1, number / across, &self.place.rows),
        )
    }

    pub fn style_of(&self, tile: u64, component: u32) -> &Style {
        let in_tile = self.tile_styles.get(&(tile, Some(component)));
        let own = in_tile.or(self.tile_styles.get(&(tile, None))).or(self.own_styles.get(&component));
        own.unwrap_or(&self.style)
    }

    pub fn quantiser_of(&self, tile: u64, component: u32) -> &Quantiser {
        let in_tile = self.tile_quantisers.get(&(tile, Some(component)));
        let own = in_tile
            .or(self.tile_quantisers.get(&(tile, None)))
            .or(self.own_quantisers.get(&component));
        own.unwrap_or(&self.quantiser)
    }

    /// The styles and the quantisers of the file, wherever they are said.
    pub fn styles_mut(&mut self) -> impl Iterator<Item = &mut Style> {
        let own = self.own_styles.values_mut().chain(self.tile_styles.values_mut());
        std::iter::once(&mut self.style).chain(own)
    }

    pub fn quantisers_mut(&mut self) -> impl Iterator<Item = &mut Quantiser> {
        let own = self.own_quantisers.values_mut().chain(self.tile_quantisers.values_mut());
        std::iter::once(&mut self.quantiser).chain(own)
    }

    /// Every component of every tile.
    pub fn tile_components(&self) -> impl Iterator<Item = (u64, u32)> + use<> {
        let components = self.components.len() as u32;
        (0..self.tile_count()).flat_map(move |tile| (0..components).map(move |component| (tile, component)))
    }

    /// The exponent and the mantissa of the step of a band, as `quantiser` says them of components of that depth.
    pub fn exponent(&self, quantiser: &Quantiser, style: &Style, depth: u32, (resolution, kind): (u32, u32)) -> (u32, u32) {
        let split = |step: f64, bits: u32| {
            let log = step.log2().floor();
            let exponent = (i64::from(bits) - log as i64).clamp(0, 31) as u32;
            (exponent, (((step / log.exp2() - 1.0) * 2048.0) as u32).min(2047))
        };
        match quantiser.steps {
            // one plane more where the mix of the colours may need it; and half steps for the irreversible wavelet
            Steps::None => {
                let more = u32::from(self.mixes_colours || !style.is_reversible);
                ((depth + gain(kind) + more).min(31), 0)
            }
            // The finest level gets the step that is asked: the exponent of the low band is as many more
            Steps::Derived => {
                let (exponent, mantissa) = split(quantiser.finest, depth + 1);
                let lowest = (exponent + style.levels.max(1) - 1).min(31);
                (lowest - resolution.saturating_sub(1), mantissa)
            }
            Steps::EachBand => {
                let by_kind = [1.0, 0.77, 1.31, 1.9][kind as usize];
                let by_level = 0.8f64.powi((style.levels - resolution) as i32);
                split(quantiser.finest * by_kind * by_level, depth + gain(kind))
            }
        }
    }

    /// The step of a band.
    pub fn step(&self, (tile, component): (u64, u32), band: (u32, u32)) -> f64 {
        let (style, depth) = (self.style_of(tile, component), self.components[component as usize].depth);
        if style.is_reversible {
            return 1.0;
        }
        let (exponent, mantissa) = self.exponent(self.quantiser_of(tile, component), style, depth, band);
        2f64.powi((depth + gain(band.1)) as i32 - exponent as i32) * (1.0 + f64::from(mantissa) / 2048.0)
    }

    /// The bit-planes of a band, without those of a region of interest.
    pub fn planes(&self, (tile, component): (u64, u32), band: (u32, u32)) -> u32 {
        let (quantiser, style) = (self.quantiser_of(tile, component), self.style_of(tile, component));
        let (exponent, _) = self.exponent(quantiser, style, self.components[component as usize].depth, band);
        quantiser.guard_bits + exponent - 1
    }

    /// The most bit-planes of a band of a component of a tile.
    fn most_planes(&self, of: (u64, u32)) -> u32 {
        let bands = self.style_of(of.0, of.1).bands();
        bands.map(|band| self.planes(of, band)).max().unwrap_or(0)
    }

    /// By how many planes the region of interest of a component is moved up: above all the rest, and by one byte at most.
    pub fn shift(&self, component: u32) -> u32 {
        let most = (0..self.tile_count()).map(|tile| self.most_planes((tile, component))).max();
        (most.unwrap_or(0) + self.extra_shift).min(255)
    }

    /// The fewest layers that can bring all the passes of the deepest block.
    pub fn layers_needed(&self) -> u32 {
        let passes = self.tile_components().map(|of| {
            let shift = if self.interest.contains(&of.1) { self.shift(of.1) } else { 0 };
            3 * (self.most_planes(of) + shift)
        });
        passes.max().unwrap_or(0).div_ceil(MOST_PASSES).max(1)
    }

    /// About how many packets there are.
    pub fn packet_count(&self) -> u64 {
        let of_component = |(tile, component): (u64, u32)| {
            let (style, step) = (self.style_of(tile, component), self.components[component as usize].step);
            let precincts = (0..=style.levels).map(|resolution| {
                let (across, down) = style.precinct(resolution);
                let halvings = style.levels - resolution;
                let count = |side: u64, step: u64, precinct: u32| ((side / step) >> halvings >> precinct) + 2;
                let columns = count(self.tile_size.0.min(self.place.width() as u64), step.0, across);
                columns * count(self.tile_size.1.min(self.place.height() as u64), step.1, down)
            });
            precincts.sum::<u64>()
        };
        self.tile_components().map(of_component).sum::<u64>() * u64::from(self.layers)
    }

    /// Every sample comes back as it was.
    pub fn is_exact(&self) -> bool {
        let mut all = self.tile_components();
        !self.cuts_passes && all.all(|(tile, component)| self.style_of(tile, component).is_reversible)
    }

    /// The largest step of any band that loses something.
    pub fn coarsest_step(&self) -> f64 {
        let of_component = |of: (u64, u32)| {
            let style = self.style_of(of.0, of.1);
            let steps = style.bands().map(|band| self.step(of, band));
            if style.is_reversible { 0.0 } else { steps.fold(0.0, f64::max) }
        };
        self.tile_components().map(of_component).fold(0.0, f64::max)
    }
}
