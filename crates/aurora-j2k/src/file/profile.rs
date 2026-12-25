//! Which files the fast path takes, by what their headers say.

use super::Refusal;
use crate::bands::RESOLUTIONS;
use crate::codestream::{BlockStyle, Codestream, Progression, Quantiser, TilePart};

/// The longest side that this reader takes.
const LONGEST_SIDE: u64 = 1 << 14;
/// The most components.
pub const COMPONENTS: usize = 5;
/// The most layers: their numbers stay in a byte.
const LAYERS: u32 = 254;

/// What the headers of a file say, one that this reader takes.
#[derive(Clone, Copy)]
pub struct Header<'a> {
    pub width: usize,
    pub height: usize,
    pub components: usize,
    pub levels: usize,
    pub layers: usize,
    /// The packets go by resolution, then by layer; else the other way round.
    pub is_by_resolution: bool,
    pub lossless: bool,
    pub has_colour_transform: bool,
    pub quantiser: &'a Quantiser,
    /// Where its packets are.
    pub parts: &'a [TilePart],
}

impl Header<'_> {
    pub fn of(stream: &Codestream) -> Result<Header<'_>, Refusal> {
        let unless = |is_wrong: bool, why: &'static str| if is_wrong { Err(Refusal(why)) } else { Ok(()) };
        unless(!stream.is_sound, "damaged headers")?;
        let (columns, rows) = &stream.grid.picture;
        unless(columns.start.max(rows.start) > 0 || stream.grid.tile_count() > 1, "offset or tiles")?;
        unless(columns.end.max(rows.end) > LONGEST_SIDE, "size")?;
        let components = &stream.grid.components;
        unless(components.len() > COMPONENTS, "components")?;
        let is_plain = |depth: u32, step: (u64, u64)| depth == 8 && step == (1, 1);
        unless(
            !components.iter().all(|component| is_plain(component.depth, component.step)),
            "depth or subsampling",
        )?;

        let tile = stream.tiles.get(&0).ok_or(Refusal("no tile-part"))?;
        unless(tile.has_packed_headers, "packet headers away from their packets")?;
        let settings = stream.settings(tile);
        let of = |component: usize| {
            let (component, missing) = (component as u32, Refusal("settings"));
            let coding = settings.coding(component).map_err(|_| missing)?;
            Ok((
                coding,
                settings.quantiser(component).map_err(|_| missing)?,
                settings.region_shift(component),
            ))
        };
        let (coding, quantiser, region_shift) = of(0)?;
        for component in 1..components.len() {
            unless(
                of(component)? != (coding, quantiser, region_shift),
                "settings that change by component",
            )?;
        }
        unless(region_shift > 0, "region of interest")?;
        let packaging = settings.packaging().map_err(|_| Refusal("settings"))?;
        unless(!settings.stretches().is_empty(), "order of the packets that changes")?;
        let is_by_resolution = packaging.progression == Progression::Rlcp;
        unless(
            !is_by_resolution && packaging.progression != Progression::Lrcp,
            "order of the packets",
        )?;
        unless(packaging.has_sop || packaging.has_eph, "markers between the packets")?;
        unless(packaging.layers > LAYERS, "layers")?;
        unless(
            packaging.has_colour_transform && components.len() < 3,
            "colour transform without colours",
        )?;
        unless(coding.levels as usize >= RESOLUTIONS, "levels")?;
        unless(
            (0..=coding.levels).any(|resolution| coding.precinct_size(resolution) != (15, 15)),
            "precincts",
        )?;
        unless(coding.block_size != (6, 6) || coding.style != BlockStyle::default(), "blocks")?;
        unless(quantiser.is_lossless() != coding.is_reversible, "quantisation")?;
        Ok(Header {
            width: columns.end as usize,
            height: rows.end as usize,
            components: components.len(),
            levels: coding.levels as usize,
            layers: packaging.layers as usize,
            is_by_resolution,
            lossless: coding.is_reversible,
            has_colour_transform: packaging.has_colour_transform,
            quantiser,
            parts: &tile.parts,
        })
    }

    /// A header may announce gigabytes: whether the picture halved `discard` times is far more than `length` bytes explain. Five components
    /// of 2048 x 2048 always pass.
    pub fn announces_too_much(&self, discard: usize, length: usize) -> bool {
        let side = |side: usize| (side >> discard) + 1;
        side(self.width) * side(self.height) * self.components > (1 << 25) + 1024 * length
    }
}
