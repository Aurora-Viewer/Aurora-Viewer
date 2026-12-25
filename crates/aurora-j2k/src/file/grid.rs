//! The code-blocks of a file as its packets go through them: by component, then by resolution, whose bands come one after the other.

use super::Refusal;
use super::profile::Header;
use super::tag_tree::{self, Place, TOP};
use crate::bands::{RESOLUTIONS, band_of};
use crate::block::{PLANES, SIDE};
use crate::codestream::Step;
use std::ops::Range;

/// A band, the same for all the components.
#[derive(Clone, Copy, Debug, Default)]
pub struct Band {
    pub resolution: usize,
    pub kind: usize,
    /// Its samples.
    pub width: usize,
    pub height: usize,
    /// Its blocks: in a row, rows of them, and the first one among those of the component.
    pub across: usize,
    pub down: usize,
    pub first: usize,
    /// The first node of its trees, among those of the component.
    pub first_node: usize,
    /// Bit-planes that a block may have; and those that are taken.
    pub most_planes: u8,
    pub taken_planes: u8,
}

/// The bands of a resolution, all together.
#[derive(Clone, Copy, Default)]
pub struct Resolution {
    /// Those that have blocks.
    pub bands: u8,
    /// Their blocks, and the nodes of their trees, among those of the component.
    pub first: usize,
    pub blocks: usize,
    pub first_node: usize,
    pub nodes: usize,
    /// They have their [`Grid::places`].
    is_laid_out: bool,
}

/// All the bands of a component, those of the resolutions that are not kept too: their packets come in between.
#[derive(Default)]
pub struct Grid {
    pub components: usize,
    /// The coarsest one first: see [`band_of`].
    pub bands: Vec<Band>,
    pub resolutions: [Resolution; RESOLUTIONS],
    /// Blocks of a component, and nodes of its trees, [`TOP`] included.
    pub blocks: usize,
    pub nodes: usize,
    /// For each block of a component, and for each node the one above it: only those of the resolutions that have come.
    pub places: Vec<Place>,
    pub parents: Vec<u32>,
}

impl Grid {
    /// The grid of a file. `steps`: gets the quantiser steps of the bands of the first `kept` levels, in grey levels.
    pub fn set(&mut self, header: &Header, kept: usize, steps: &mut Vec<f64>) -> Result<(), Refusal> {
        self.components = header.components;
        self.bands.clear();
        self.resolutions = Default::default();
        (self.blocks, self.nodes) = (0, TOP + 1);
        steps.clear();
        for number in 0..=3 * header.levels {
            let (resolution, kind) = band_of(number);
            let Step { exponent, mantissa } = header
                .quantiser
                .step(resolution as u32, kind as u32)
                .map_err(|_| Refusal("steps of the quantiser"))?;
            let most_planes = (header.quantiser.guard_bits + exponent)
                .checked_sub(1)
                .ok_or(Refusal("no bit-plane"))?;
            if resolution <= kept {
                steps.push(if header.lossless {
                    1.0
                } else {
                    in_grey_levels(kind, exponent, mantissa)
                });
            }

            // a low band has ceil(side / 2^n) samples, a high one ceil((side - 2^(n - 1)) / 2^n)
            let halvings = if number == 0 {
                header.levels
            } else {
                header.levels - resolution + 1
            };
            let samples =
                |side: usize, is_high: bool| (side + (1 << halvings) - 1 - if is_high { 1 << (halvings - 1) } else { 0 }) >> halvings;
            let (width, height) = (samples(header.width, kind & 1 == 1), samples(header.height, kind & 2 == 2));
            let (across, down) = (width.div_ceil(SIDE), height.div_ceil(SIDE));
            let nodes = tag_tree::nodes(across, down);
            self.bands.push(Band {
                resolution,
                kind,
                width,
                height,
                across,
                down,
                first: self.blocks,
                first_node: self.nodes,
                most_planes: most_planes as u8,
                taken_planes: taken_planes(header.lossless, kind, exponent),
            });
            let resolution = &mut self.resolutions[resolution];
            if number == 0 || kind == 1 {
                (resolution.first, resolution.first_node) = (self.blocks, self.nodes);
            }
            resolution.bands += u8::from(across * down > 0);
            resolution.blocks += across * down;
            resolution.nodes += nodes;
            self.blocks += across * down;
            self.nodes += nodes;
        }
        Ok(())
    }

    /// Works out the places of the blocks of a resolution. That is for those that come: a small picture needs few of them, and its file has
    /// them all.
    pub fn lay_out(&mut self, resolution: usize) {
        if std::mem::replace(&mut self.resolutions[resolution].is_laid_out, true) {
            return;
        }
        if self.places.len() < self.blocks {
            self.places.resize(self.blocks.next_power_of_two(), Place::default());
        }
        if self.parents.len() < self.nodes {
            self.parents.resize(self.nodes.next_power_of_two(), TOP as u32);
        }
        for band in self.bands[bands_of(resolution)].iter().filter(|band| band.across * band.down > 0) {
            let (places, parents) = (&mut self.places[band.first..], &mut self.parents[band.first_node..]);
            tag_tree::lay_out(band.across, band.down, band.first_node, band.most_planes, places, parents);
        }
    }

    /// The bands of a resolution.
    pub fn of_resolution(&self, resolution: usize) -> &[Band] {
        &self.bands[bands_of(resolution)]
    }
}

/// Where the bands of a resolution are.
fn bands_of(resolution: usize) -> Range<usize> {
    if resolution == 0 {
        0..1
    } else {
        3 * resolution - 2..3 * resolution + 1
    }
}

/// The logarithm of what a band multiplies the samples by, at the most.
const GAINS: [i32; 4] = [0, 1, 1, 2];

/// `2^(8 + gain - exponent) * (1 + mantissa / 2048)`.
fn in_grey_levels(kind: usize, exponent: u32, mantissa: u32) -> f64 {
    let power = 8 + GAINS[kind] - exponent as i32;
    f64::from(2048 + mantissa) * 2f64.powi(power - 11)
}

/// The most bit-planes of a block that is taken: those that its coefficients fit in, and stay below 2048 grey levels with, when they have a
/// quantiser step. That is more than a picture may have, and less than what the loops of the strips hold.
fn taken_planes(lossless: bool, kind: usize, exponent: u32) -> u8 {
    // `2^planes` steps are `2^(planes + 8 + gain - exponent)` levels at least, and less than twice that
    let in_range = exponent as i32 - GAINS[kind] + 2;
    let taken = if lossless { PLANES as i32 } else { in_range.min(PLANES as i32) };
    taken.max(0) as u8
}
