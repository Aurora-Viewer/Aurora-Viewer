//! The packets of a tile: its samples transformed, quantised and cut into blocks, and what each layer brings of these.

use super::bits::{BitWriter, TagTree};
use super::block::{self, Sample, Segment, Shape};
use super::options::{MOST_PASSES, Options, kinds};
use super::rect::Rect;
use super::tile::{PacketName, Tile};
use super::wavelet::Plane;
use crate::witness::blocks::Dice;
use std::collections::BTreeMap;

pub struct Packet {
    /// The change of the order that it comes with, by number.
    pub change: usize,
    pub header: Vec<u8>,
    pub body: Vec<u8>,
}

/// A band of a component, quantised.
struct Band {
    kind: u32,
    place: Rect,
    samples: Vec<Sample>,
    /// Bit-planes that the headers announce.
    planes: u32,
}

/// A block, and how much of it was sent.
struct SentBlock {
    segments: Vec<Segment>,
    /// Planes that hold nothing, above the others.
    empty_planes: u32,
    passes: u32,
    /// Passes sent once each layer is there. Nothing when the block is empty: a file may have a thousand layers and ten thousand such
    /// blocks.
    passes_by_layer: Vec<u32>,
    length_bits: u32,
}

/// The blocks of a band in a precinct.
struct Group {
    across: usize,
    blocks: Vec<SentBlock>,
    /// The first layer of each, and its planes that are empty.
    inclusion: TagTree,
    empty_planes: TagTree,
}

/// The samples of a tile around zero, one plane for each component of `samples`, with the colours mixed when they are.
pub fn tile_planes(tile: &Tile, samples: &[Vec<i64>]) -> Vec<Plane> {
    let options = tile.options;
    let mut planes: Vec<Plane> = vec![];
    for (number, own) in samples.iter().enumerate() {
        let (component, area) = (&options.components[number], options.area(number));
        let middle = if component.is_signed { 0 } else { 1i64 << (component.depth - 1) };
        let place = tile.component(number as u32);
        let of_tile = place.places().map(|place| (own[area.index(place)] - middle) as f64).collect();
        planes.push(Plane { place, samples: of_tile });
    }
    if options.mixes_colours {
        let is_reversible = options.style_of(tile.number, 0).is_reversible;
        for index in 0..planes[0].samples.len() {
            let [red, green, blue] = [0, 1, 2].map(|number: usize| planes[number].samples[index]);
            let mixed = if is_reversible {
                [((red + 2.0 * green + blue) / 4.0).floor(), blue - green, red - green]
            } else {
                [
                    0.299 * red + 0.587 * green + 0.114 * blue,
                    -0.168_736 * red - 0.331_264 * green + 0.5 * blue,
                    0.5 * red - 0.418_688 * green - 0.081_312 * blue,
                ]
            };
            for (plane, sample) in planes.iter_mut().zip(mixed) {
                plane.samples[index] = sample;
            }
        }
    }
    planes
}

/// The bands of a component by resolution, quantised.
fn bands(tile: &Tile, component: u32, mut low: Plane, dice: &mut Dice) -> Vec<Vec<Band>> {
    let options = tile.options;
    let style = options.style_of(tile.number, component);
    let mut all = vec![];
    for _ in 0..style.levels {
        let [lower, across, down, both] = low.split(style.is_reversible);
        low = lower;
        all.push(vec![across, down, both]);
    }
    all.push(vec![low]);
    all.reverse();
    let shift = if options.interest.contains(&component) {
        options.shift(component)
    } else {
        0
    };
    let mut quantise = |resolution: u32, kind: u32, band: Plane| {
        let step = options.step((tile.number, component), (resolution, kind));
        // any choice will do for the region of interest: a reader tells its samples by their size
        let sample = |sample: &f64| Sample {
            magnitude: (sample.abs() / step) as u128,
            shift: if shift > 0 && dice.one_in(3) { shift } else { 0 },
            is_negative: *sample < 0.0,
            known: 0,
        };
        Band {
            kind,
            samples: band.samples.iter().map(sample).collect(),
            place: band.place,
            planes: options.planes((tile.number, component), (resolution, kind)) + shift,
        }
    };
    let by_resolution = (0..).zip(all).map(|(resolution, bands)| {
        let bands = kinds(resolution).zip(bands);
        bands.map(|(kind, band)| quantise(resolution, kind, band)).collect()
    });
    by_resolution.collect()
}

/// The parts of a side of a band that are in a precinct, by block; these have sides of `2^precinct` and `2^block`.
fn cut(side: &std::ops::Range<u64>, precinct: u32, index: u64, block: u32) -> Vec<std::ops::Range<u64>> {
    let part = side.start.max(index << precinct)..side.end.min((index + 1) << precinct);
    let blocks = part.start >> block..part.end.div_ceil(1 << block);
    let blocks = blocks.map(|number| part.start.max(number << block)..part.end.min((number + 1) << block));
    blocks.filter(|_| !part.is_empty()).collect()
}

/// How many passes of a block are there after each layer, of `all`.
fn share_passes(options: &Options, all: u32, dice: &mut Dice) -> Vec<u32> {
    if all == 0 {
        return vec![];
    }
    let mut last = all.min(MOST_PASSES * options.layers);
    assert!(options.cuts_passes || last == all, "too few layers for {all} passes");
    if options.cuts_passes && dice.one_in(2) {
        last = dice.below(all as usize + 1) as u32;
    }
    let mut shares: Vec<u32> = (1..options.layers).map(|_| dice.below(last as usize + 1) as u32).collect();
    shares.push(last);
    shares.sort_unstable();
    // none brings more than a packet can say: from the last one down, then from the first one up
    for layer in (1..shares.len()).rev() {
        shares[layer - 1] = shares[layer - 1].max(shares[layer].saturating_sub(MOST_PASSES));
    }
    let mut before = 0;
    for share in &mut shares {
        *share = (before + MOST_PASSES).min(*share);
        before = *share;
    }
    shares
}

impl Group {
    /// The blocks of the precinct `index` of a band; `None` when the band has nothing there.
    fn new(
        options: &Options,
        style: u8,
        band: &Band,
        precinct: (u32, u32),
        index: (u64, u64),
        block: (u32, u32),
        dice: &mut Dice,
    ) -> Option<Group> {
        let columns = cut(&band.place.columns, precinct.0, index.0, block.0);
        let rows = cut(&band.place.rows, precinct.1, index.1, block.1);
        if columns.is_empty() || rows.is_empty() {
            return None;
        }
        let mut blocks = vec![];
        for (rows, columns) in rows.iter().flat_map(|rows| columns.iter().map(move |columns| (rows, columns))) {
            let place = Rect::new(columns.clone(), rows.clone());
            let sample = |place: (u64, u64)| band.samples[band.place.index(place)];
            let shape = Shape {
                width: place.width(),
                height: place.height(),
                band: band.kind,
                style,
            };
            let (planes, segments) = block::write(shape, &place.places().map(sample).collect::<Vec<_>>());
            assert!(planes <= band.planes, "{planes} planes in a band of {}", band.planes);
            let passes = segments.iter().map(|segment| segment.needed.len() as u32).sum();
            blocks.push(SentBlock {
                segments,
                empty_planes: band.planes - planes,
                passes: 0,
                passes_by_layer: share_passes(options, passes, dice),
                length_bits: 3,
            });
        }
        let first_layer = |block: &SentBlock| block.passes_by_layer.iter().position(|&passes| passes > 0);
        let first_layers: Vec<u32> = blocks
            .iter()
            .map(|block| first_layer(block).map_or(u32::MAX, |layer| layer as u32))
            .collect();
        let empty_planes: Vec<u32> = blocks.iter().map(|block| block.empty_planes).collect();
        Some(Group {
            across: columns.len(),
            blocks,
            inclusion: TagTree::new(columns.len(), &first_layers),
            empty_planes: TagTree::new(columns.len(), &empty_planes),
        })
    }
}

/// The number of passes that a packet brings to a block, in the code of table B.4.
pub fn tell_passes(bits: &mut BitWriter, passes: u32) {
    match passes {
        1 => bits.put(0),
        2 => bits.number(0b10, 2),
        3..=5 => bits.number(0b1100 + (passes - 3), 4),
        6..=36 => bits.number((0b1111 << 5) + (passes - 6), 9),
        _ => bits.number((0b1_1111_1111 << 7) + (passes - 37), 16),
    }
}

/// Bits that the lengths of these pieces need, less those that their numbers of passes add: Lblock is that at least.
pub fn length_bits_for(pieces: &[(u32, &[u8])]) -> u32 {
    let bits_of = |length: usize| usize::BITS - length.leading_zeros();
    let needed = pieces
        .iter()
        .map(|(passes, piece)| bits_of(piece.len()).saturating_sub(passes.ilog2()));
    needed.max().unwrap_or(0)
}

/// The length of each piece, for a block whose Lblock becomes `to`; and its bytes.
pub fn tell_lengths(pieces: &[(u32, &[u8])], length_bits: &mut u32, to: u32, bits: &mut BitWriter, body: &mut Vec<u8>) {
    (*length_bits..to).for_each(|_| bits.put(1));
    bits.put(0);
    for (passes, piece) in pieces {
        bits.number(piece.len() as u32, to + passes.ilog2());
        body.extend(*piece);
    }
    *length_bits = to;
}

impl SentBlock {
    /// The passes that are there once that layer is.
    fn passes_with(&self, layer: u32) -> u32 {
        self.passes_by_layer.get(layer as usize).copied().unwrap_or(0)
    }

    /// What passes `self.passes..until` bring to each segment: how many of them it has, and its bytes.
    fn pieces(&self, until: u32, may_end_in_ff: bool) -> Vec<(u32, &[u8])> {
        let (mut before, mut pieces) = (0, vec![]);
        for Segment { bytes, needed } in &self.segments {
            let count = needed.len() as u32;
            let of_segment = |passes: u32| passes.clamp(before, before + count) - before;
            let (from, to) = (of_segment(self.passes), of_segment(until));
            if to > from {
                let length = |passes: u32| {
                    let length = passes.checked_sub(1).map_or(0, |last| needed[last as usize]);
                    // 0xFF at the end says nothing: a decoder goes on with ones
                    let idle = bytes[..length].iter().rev().take_while(|&&byte| byte == 0xFF).count();
                    if may_end_in_ff { length } else { length - idle }
                };
                pieces.push((to - from, &bytes[length(from)..length(to)]));
            }
            before += count;
        }
        pieces
    }

    /// What a packet says of a block that it includes, and its bytes.
    fn send(&mut self, until: u32, options: &Options, dice: &mut Dice, bits: &mut BitWriter, body: &mut Vec<u8>) {
        tell_passes(bits, until - self.passes);
        let pieces = self.pieces(until, options.ends_in_ff);
        // (an encoder may take more bits than it needs)
        let to = length_bits_for(&pieces).max(self.length_bits) + u32::from(dice.one_in(9));
        let mut length_bits = self.length_bits;
        tell_lengths(&pieces, &mut length_bits, to, bits, body);
        (self.passes, self.length_bits) = (until, length_bits);
    }
}

/// The packet that brings a layer to the blocks of a precinct.
fn packet(groups: &mut [Group], layer: u32, options: &Options, dice: &mut Dice) -> (Vec<u8>, Vec<u8>) {
    let (mut bits, mut body) = (BitWriter::default(), vec![]);
    let brings_nothing = |block: &SentBlock| block.passes_with(layer) == block.passes;
    let is_empty = groups.iter().flat_map(|group| &group.blocks).all(brings_nothing);
    // an empty one may say so of each block
    let is_short = is_empty && dice.one_in(2);
    bits.put(u32::from(!is_short));
    if is_short {
        return (bits.end_header(), body);
    }
    for group in groups {
        for (index, block) in group.blocks.iter_mut().enumerate() {
            let place = (index % group.across, index / group.across);
            let until = block.passes_with(layer);
            let is_included = until > block.passes;
            if block.passes > 0 {
                bits.put(is_included.into());
            } else {
                group.inclusion.tell(&mut bits, place, layer + 1);
                if is_included {
                    group.empty_planes.tell(&mut bits, place, u32::MAX);
                }
            }
            if is_included {
                block.send(until, options, dice, &mut bits, &mut body);
            }
        }
    }
    (bits.end_header(), body)
}

/// The packets of a tile, in the order of the file.
pub fn packets(tile: &Tile, samples: &[Vec<i64>], dice: &mut Dice) -> Vec<Packet> {
    let options = tile.options;
    let mut groups: BTreeMap<(u32, u32, u64), Vec<Group>> = BTreeMap::new();
    for (component, plane) in (0..).zip(tile_planes(tile, samples)) {
        let style = options.style_of(tile.number, component);
        for (resolution, bands) in (0..).zip(bands(tile, component, plane, dice)) {
            let ((wide, high), (across, down)) = tile.precincts(component, resolution);
            let area = tile.resolution(component, resolution);
            // a precinct of a resolution is one of half its sides in each of the three bands
            let half = u32::from(resolution > 0);
            let sides = (wide - half, high - half);
            let first = (area.columns.start >> wide, area.rows.start >> high);
            let block = (style.block.0.min(sides.0), style.block.1.min(sides.1));
            for precinct in 0..across * down {
                let index = (first.0 + precinct % across, first.1 + precinct / across);
                let of_band = |band: &Band| Group::new(options, style.block_style, band, sides, index, block, dice);
                groups.insert((component, resolution, precinct), bands.iter().filter_map(of_band).collect());
            }
        }
    }
    let names = tile.packets();
    let expected = u64::from(options.layers) * groups.len() as u64;
    assert_eq!(names.len() as u64, expected, "a packet is missing from the order");
    let mut packets = vec![];
    for name in names {
        let PacketName {
            change,
            layer,
            resolution,
            component,
            precinct,
        } = name;
        let groups = groups
            .get_mut(&(component, resolution, precinct))
            .expect("the groups of every precinct");
        let (header, body) = packet(groups, layer, options, dice);
        packets.push(Packet { change, header, body });
    }
    packets
}
