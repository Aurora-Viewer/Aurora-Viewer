//! The file: marker segments, tile-parts, and the boxes around them.

use super::options::{Boxes, Change, Options, Place, Quantiser, Steps, Style};
use super::packets::{Packet, packets};
use super::tile::Tile;
use super::within;
use crate::witness::blocks::Dice;
use std::collections::BTreeSet;

pub const SOC: [u8; 2] = [0xFF, 0x4F];
pub const SOD: [u8; 2] = [0xFF, 0x93];
pub const EOC: [u8; 2] = [0xFF, 0xD9];
const EPH: [u8; 2] = [0xFF, 0x92];

/// Appends a marker with its segment.
pub fn segment(file: &mut Vec<u8>, marker: u16, body: &[u8]) {
    file.extend(marker.to_be_bytes());
    file.extend((body.len() as u16 + 2).to_be_bytes());
    file.extend(body);
}

/// A longer segment than this is not worth its bytes, where it is of no use to a decoder.
const LONG: usize = 60_000;

impl Style {
    /// What COD and COC end with.
    fn bytes(&self) -> Vec<u8> {
        let mut bytes = vec![
            self.levels as u8,
            self.block.0 as u8 - 2,
            self.block.1 as u8 - 2,
            self.block_style,
            self.is_reversible.into(),
        ];
        bytes.extend(self.precincts.iter().map(|&(across, down)| (down << 4 | across) as u8));
        bytes
    }
}

impl Options {
    /// The body of COD.
    fn coding_style(&self, style: &Style) -> Vec<u8> {
        let flags = u8::from(!style.precincts.is_empty()) | u8::from(self.has_sop) << 1 | u8::from(self.has_eph) << 2;
        let [high, low] = (self.layers as u16).to_be_bytes();
        let own = [flags, self.order, high, low, self.mixes_colours.into()];
        [&own[..], &style.bytes()].concat()
    }

    /// The number of a component, in one byte where that is enough for all of them.
    fn number(&self, component: u32) -> Vec<u8> {
        let bytes = (component as u16).to_be_bytes();
        bytes[usize::from(self.components.len() < 257)..].to_vec()
    }

    /// The body of COC.
    fn own_coding_style(&self, component: u32, style: &Style) -> Vec<u8> {
        [self.number(component), vec![(!style.precincts.is_empty()).into()], style.bytes()].concat()
    }

    /// The body of QCD.
    fn quantiser_bytes(&self, quantiser: &Quantiser, style: &Style, depth: u32) -> Vec<u8> {
        let mut bytes = vec![(quantiser.guard_bits << 5) as u8 | quantiser.steps as u8];
        for band in style.bands() {
            let (exponent, mantissa) = self.exponent(quantiser, style, depth, band);
            match quantiser.steps {
                Steps::None => bytes.push((exponent << 3) as u8),
                Steps::Derived if band.0 > 0 => {}
                _ => bytes.extend(((exponent << 11 | mantissa) as u16).to_be_bytes()),
            }
        }
        bytes
    }

    /// QCD for all the components, in the main header or in that of a tile, and QCC for those that it does not fit: the exponents follow
    /// the depth of the samples, and there are as many as bands.
    fn quantisers(&self, file: &mut Vec<u8>, tile: Option<u64>) {
        // (no tile has that number)
        let number = tile.unwrap_or(u64::MAX);
        let for_all = match tile {
            None => Some(&self.quantiser),
            Some(tile) => self.tile_quantisers.get(&(tile, None)),
        };
        let first = self.style_of(number, 0);
        if let Some(quantiser) = for_all {
            segment(file, 0xFF5C, &self.quantiser_bytes(quantiser, first, self.components[0].depth));
        }
        for (component, depth) in (0..).zip(self.components.iter().map(|component| component.depth)) {
            let style = self.style_of(number, component);
            let has_own = match tile {
                None => self.own_quantisers.contains_key(&component),
                Some(tile) => self.tile_quantisers.contains_key(&(tile, Some(component))),
            };
            let differs = (depth, style.levels, style.is_reversible) != (self.components[0].depth, first.levels, first.is_reversible);
            let has_new_style = [None, Some(component)]
                .iter()
                .any(|of| self.tile_styles.contains_key(&(number, *of)));
            if has_own || has_new_style || differs && for_all.is_some() {
                let bytes = self.quantiser_bytes(self.quantiser_of(number, component), style, depth);
                segment(file, 0xFF5D, &[self.number(component), bytes].concat());
            }
        }
    }

    fn regions_of_interest(&self, file: &mut Vec<u8>) {
        for &component in &self.interest {
            segment(
                file,
                0xFF5E,
                &[self.number(component), vec![0, self.shift(component) as u8]].concat(),
            );
        }
    }

    /// The body of POC.
    fn changes_bytes(&self, changes: &[Change]) -> Vec<u8> {
        let bytes = |change: &Change| {
            let mut bytes = vec![change.resolutions.start as u8];
            bytes.extend(self.number(change.components.start));
            bytes.extend((change.layers as u16).to_be_bytes());
            bytes.push(change.resolutions.end as u8);
            bytes.extend(self.number(change.components.end));
            bytes.push(change.order);
            bytes
        };
        changes.iter().flat_map(bytes).collect()
    }

    /// The main header, up to what depends on the packets.
    fn main_header(&self) -> Vec<u8> {
        let mut file = SOC.to_vec();
        let mut size = self.profile.to_be_bytes().to_vec();
        let (columns, rows) = (&self.place.columns, &self.place.rows);
        let ends = [columns.end, rows.end, columns.start, rows.start];
        let tiles = [self.tile_size.0, self.tile_size.1, self.tile_start.0, self.tile_start.1];
        size.extend(ends.into_iter().chain(tiles).flat_map(|value| (value as u32).to_be_bytes()));
        size.extend((self.components.len() as u16).to_be_bytes());
        for component in &self.components {
            let depth = (component.depth as u8 - 1) | (u8::from(component.is_signed) << 7);
            size.extend([depth, component.step.0 as u8, component.step.1 as u8]);
        }
        segment(&mut file, 0xFF51, &size);
        segment(&mut file, 0xFF52, &self.coding_style(&self.style));
        for (&component, style) in &self.own_styles {
            segment(&mut file, 0xFF53, &self.own_coding_style(component, style));
        }
        self.quantisers(&mut file, None);
        if !self.interest_in_tiles {
            self.regions_of_interest(&mut file);
        }
        if self.changes_in == Place::MainHeader {
            segment(&mut file, 0xFF5F, &self.changes_bytes(&self.changes));
        }
        if self.has_unknown_markers {
            file.extend([0xFF, 0x30, 0xFF, 0x3F]);
            segment(&mut file, 0xFF6F, &[1, 2, 3, 4, 5]);
        }
        if self.has_notes {
            segment(&mut file, 0xFF64, b"\0\x01made to be read");
            segment(&mut file, 0xFF63, &vec![0; 4 * self.components.len()]);
        }
        file
    }
}

/// A tile-part before it is written.
struct Part {
    tile: u64,
    number: usize,
    /// How many the tile has.
    count: usize,
    segments: Vec<u8>,
    /// Packet headers that are not in the body.
    headers: Vec<u8>,
    body: Vec<u8>,
    /// The length of each packet, as PLT says them.
    lengths: Vec<u8>,
}

/// SOT and SOD.
const PART_SIZE: usize = 14;

impl Part {
    fn new(tile: &Tile, (number, count): (usize, usize), first: usize, packets: &[Packet], dice: &mut Dice) -> Part {
        let options = tile.options;
        let mut part = Part {
            tile: tile.number,
            number,
            count,
            segments: vec![],
            headers: vec![],
            body: vec![],
            lengths: vec![],
        };
        for (index, packet) in packets.iter().enumerate() {
            let start = part.body.len();
            if options.has_sop && !(options.leaves_sop_out && dice.one_in(2)) {
                part.body.extend([0xFF, 0x91, 0, 4]);
                part.body.extend(((first + index) as u16).to_be_bytes());
            }
            let is_apart = options.packed_headers != Place::Nowhere;
            let headers = if is_apart { &mut part.headers } else { &mut part.body };
            headers.extend(&packet.header);
            if options.has_eph {
                headers.extend(EPH);
            }
            part.body.extend(&packet.body);
            // seven bits a byte, the high one for all but the last
            let length = part.body.len() - start;
            let groups = (usize::BITS - length.leading_zeros()).div_ceil(7).max(1);
            let byte = |group: u32| (length >> (7 * group) & 127) as u8 | u8::from(group > 0) << 7;
            part.lengths.extend((0..groups).rev().map(byte));
        }
        part
    }

    /// PLT and PPT, behind the other segments.
    fn add_segments(&mut self, options: &Options, dice: &mut Dice) {
        if options.has_lengths && self.lengths.len() < LONG {
            segment(&mut self.segments, 0xFF58, &[&[0], &self.lengths[..]].concat());
        }
        if options.packed_headers == Place::Tiles {
            // 255 pieces at most, short ones if they can be. They end anywhere, where the standard has a piece end with a packet header:
            // a decoder that puts them together has no need of that
            let length = (within(dice, 5..=400) as usize).max(self.headers.len().div_ceil(255));
            let mut pieces: Vec<&[u8]> = self.headers.chunks(length).collect();
            if pieces.is_empty() {
                pieces.push(&[]);
            }
            // their numbers say in which order they go together, not their places
            let mut segments: Vec<Vec<u8>> = (0..).zip(pieces).map(|(index, piece)| [&[index], piece].concat()).collect();
            if dice.one_in(3) {
                segments.reverse();
            }
            segments.iter().for_each(|bytes| segment(&mut self.segments, 0xFF61, bytes));
        }
    }

    fn size(&self) -> usize {
        PART_SIZE + self.segments.len() + self.body.len()
    }

    fn write(&self, file: &mut Vec<u8>, says_its_size: bool, says_the_count: bool) {
        let size = if says_its_size { self.size() as u32 } else { 0 };
        let mut start = (self.tile as u16).to_be_bytes().to_vec();
        start.extend(size.to_be_bytes());
        start.extend([self.number as u8, if says_the_count { self.count as u8 } else { 0 }]);
        segment(file, 0xFF90, &start);
        file.extend(&self.segments);
        file.extend(SOD);
        file.extend(&self.body);
    }
}

/// The tile-parts of a tile.
fn parts(options: &Options, number: u64, samples: &[Vec<i64>], dice: &mut Dice) -> Vec<Part> {
    let tile = Tile::new(options, number);
    let packets = packets(&tile, samples, dice);
    let mut starts = BTreeSet::from([0]);
    if options.changes_in == Place::Parts {
        let is_change = |&index: &usize| packets[index].change != packets[index - 1].change;
        starts.extend((1..packets.len()).filter(is_change));
    } else {
        starts.extend((1..options.parts).map(|_| dice.below(packets.len() + 1)));
    }
    let starts: Vec<usize> = starts.into_iter().collect();
    let mut parts = vec![];
    for (index, &first) in starts.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(packets.len());
        let mut part = Part::new(&tile, (index, starts.len()), first, &packets[first..end], dice);
        if index == 0 {
            options.tile_header(number, &mut part.segments);
        }
        if options.changes_in == Place::Parts {
            // the changes up to those of this part, with those that have no packet
            let after = |packet: usize| packets.get(packet).map_or(options.changes.len(), |packet| packet.change + 1);
            let from = if index == 0 { 0 } else { after(first - 1) };
            let to = if end == packets.len() {
                options.changes.len()
            } else {
                after(end - 1)
            };
            segment(&mut part.segments, 0xFF5F, &options.changes_bytes(&options.changes[from..to]));
        }
        part.add_segments(options, dice);
        parts.push(part);
    }
    parts
}

impl Options {
    /// What the first part of a tile says besides the main header.
    fn tile_header(&self, tile: u64, segments: &mut Vec<u8>) {
        for ((_, component), style) in self.tile_styles.range((tile, None)..=(tile, Some(u32::MAX))) {
            match *component {
                None => segment(segments, 0xFF52, &self.coding_style(style)),
                Some(component) => segment(segments, 0xFF53, &self.own_coding_style(component, style)),
            }
        }
        self.quantisers(segments, Some(tile));
        if self.interest_in_tiles {
            self.regions_of_interest(segments);
        }
        if self.changes_in == Place::Tiles {
            segment(segments, 0xFF5F, &self.changes_bytes(&self.changes));
        }
    }

    /// PPM: the packet headers of all the parts, each with its length before it, in pieces that end anywhere, like those of PPT.
    fn pack_headers(&self, file: &mut Vec<u8>, parts: &[Part], dice: &mut Dice) {
        let with_length = |part: &Part| [&(part.headers.len() as u32).to_be_bytes()[..], &part.headers].concat();
        let all: Vec<u8> = parts.iter().flat_map(with_length).collect();
        let length = (within(dice, 20..=3000) as usize).max(all.len().div_ceil(255));
        let mut segments: Vec<Vec<u8>> = (0..)
            .zip(all.chunks(length))
            .map(|(index, piece)| [&[index], piece].concat())
            .collect();
        if dice.one_in(3) {
            segments.reverse();
        }
        segments.iter().for_each(|bytes| segment(file, 0xFF60, bytes));
    }

    /// TLM, with a byte for the number of a tile, and PLM: only where they can say it.
    fn tell_lengths(&self, file: &mut Vec<u8>, parts: &[Part]) {
        let with_tile = |part: &Part| [&[part.tile as u8][..], &(part.size() as u32).to_be_bytes()].concat();
        let sizes: Vec<u8> = parts.iter().flat_map(with_tile).collect();
        if self.tile_count() <= 256 && sizes.len() < LONG {
            segment(file, 0xFF55, &[&[0, 0x50], &sizes[..]].concat());
        }
        if parts.iter().all(|part| part.lengths.len() < 256) {
            let with_count = |part: &Part| [&[part.lengths.len() as u8][..], &part.lengths].concat();
            let lengths: Vec<u8> = parts.iter().flat_map(with_count).collect();
            if lengths.len() < LONG {
                segment(file, 0xFF57, &[&[0], &lengths[..]].concat());
            }
        }
    }
}

/// The file that shows `samples`: those of each component, on its own grid.
pub fn encode(options: &Options, samples: &[Vec<i64>]) -> Vec<u8> {
    let dice = &mut Dice::new(options.seed);
    let mut file = options.main_header();
    let tiles = 0..options.tile_count();
    let mut by_tile: Vec<Vec<Part>> = tiles.map(|tile| parts(options, tile, samples, dice)).collect();
    let mut parts: Vec<Part> = vec![];
    if options.takes_turns {
        by_tile.iter_mut().for_each(|parts| parts.reverse());
        while by_tile.iter().any(|parts| !parts.is_empty()) {
            let tile = dice.below(by_tile.len());
            parts.extend(by_tile[tile].pop());
        }
    } else {
        parts.extend(by_tile.into_iter().flatten());
    }
    if options.packed_headers == Place::MainHeader {
        options.pack_headers(&mut file, &parts, dice);
    }
    if options.has_lengths {
        options.tell_lengths(&mut file, &parts);
    }
    for (index, part) in parts.iter().enumerate() {
        let is_last = index + 1 == parts.len();
        part.write(&mut file, !(options.is_open && is_last), !dice.one_in(3));
    }
    file.extend(EOC);
    if options.boxes == Boxes::None {
        file
    } else {
        in_boxes(options, &file)
    }
}

/// The boxes of JP2 around a codestream. Those that say something of its colours say something else than the codestream.
fn in_boxes(options: &Options, codestream: &[u8]) -> Vec<u8> {
    let new = |kind: &[u8; 4], body: &[u8]| [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat();
    let components = &options.components;
    let mut header = vec![];
    header.extend((options.place.height() as u32).to_be_bytes());
    header.extend((options.place.width() as u32).to_be_bytes());
    header.extend((components.len() as u16).to_be_bytes());
    header.extend([components[0].depth as u8 - 1, 7, 0, 0]);
    let colours: u32 = if components.len() < 3 { 17 } else { 16 };
    let mut inner = new(b"ihdr", &header);
    if options.boxes == Boxes::Many {
        let depths = components.iter().map(|own| (own.depth as u8 - 1) | (u8::from(own.is_signed) << 7));
        inner.extend(new(b"bpcc", &depths.collect::<Vec<u8>>()));
    }
    inner.extend(new(b"colr", &[&[1, 0, 0][..], &colours.to_be_bytes()].concat()));
    if options.boxes == Boxes::Many {
        // a palette of two colours, that the first component goes through; an alpha channel; a resolution
        inner.extend(new(b"pclr", &[0, 2, 3, 7, 7, 7, 1, 2, 3, 250, 251, 252]));
        inner.extend(new(b"cmap", &[0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 1, 2]));
        inner.extend(new(b"cdef", &[0, 1, 0, 0, 0, 1, 0, 0]));
        inner.extend(new(b"res ", &new(b"resc", &[0, 1, 0, 1, 0, 1, 0, 1, 0, 0])));
    }
    let last = match options.boxes {
        Boxes::Long => {
            let length = codestream.len() as u64 + 16;
            [&1u32.to_be_bytes()[..], b"jp2c", &length.to_be_bytes(), codestream].concat()
        }
        Boxes::Open => [&[0; 4][..], b"jp2c", codestream].concat(),
        Boxes::Many => [new(b"jp2c", codestream), new(b"xml ", b"<after/>")].concat(),
        _ => new(b"jp2c", codestream),
    };
    [
        new(b"jP  ", b"\r\n\x87\n"),
        new(b"ftyp", b"jp2 \0\0\0\0jp2 "),
        new(b"jp2h", &inner),
        new(b"uuid", &[7; 40]),
        last,
    ]
    .concat()
}
