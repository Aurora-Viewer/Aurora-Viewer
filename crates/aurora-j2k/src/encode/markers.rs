//! What comes before the packets of a file: its main header, and that of its one tile (annex A of the standard).

use super::bands::Layout;
use crate::codestream::markers::{COD, EOC, QCD, SIZ, SOC, SOD, SOT};

#[cfg(test)]
mod tests;

/// The end of a file.
pub const END: [u8; 2] = EOC.to_be_bytes();

/// The order of the packets: by layer, then by resolution, then by component (LRCP).
const BY_LAYER: u8 = 0;
/// Blocks of 64 x 64: the exponent of each side, less two.
const BLOCK_SIDE: u8 = 4;

/// Appends the headers of a file of `layers` layers, and tells where the length of its tile is to be written: see [`close_tile`].
pub fn open(out: &mut Vec<u8>, layout: &Layout, layers: u8) -> usize {
    out.extend(SOC.to_be_bytes());
    // the picture and its one tile: sizes, and where they start
    let (width, height) = (layout.width as u32, layout.height as u32);
    let sizes = [width, height, 0, 0, width, height, 0, 0].map(u32::to_be_bytes);
    let mut body = vec![0, 0];
    body.extend(sizes.as_flattened());
    body.extend((layout.components as u16).to_be_bytes());
    // (8 bits without a sign, and every pixel has its own)
    (0..layout.components).for_each(|_| body.extend([7, 1, 1]));
    segment(out, SIZ, &body);
    let (precincts_as_large_as_can_be, no_block_style) = (0, 0);
    let coding = [
        precincts_as_large_as_can_be,
        BY_LAYER,
        0,
        layers,
        layout.colour.into(),
        layout.levels as u8,
        BLOCK_SIDE,
        BLOCK_SIDE,
        no_block_style,
        layout.lossless.into(),
    ];
    segment(out, COD, &coding);
    // the steps of the first component are those of all
    let steps = layout
        .bands
        .iter()
        .filter(|band| band.component == 0)
        .map(|band| band.step.to_be_bytes());
    let mut body = vec![layout.guard << 5 | if layout.lossless { 0 } else { 2 }];
    if layout.lossless {
        body.extend(steps.map(|[exponent, _]| exponent));
    } else {
        body.extend(steps.flatten());
    }
    segment(out, QCD, &body);
    // tile 0, its length, and its only part
    let tile = out.len();
    segment(out, SOT, &[0, 0, 0, 0, 0, 0, 0, 1]);
    out.extend(SOD.to_be_bytes());
    tile
}

/// The packets are all there: writes the length of the tile that starts at `tile`, and ends the file.
pub fn close_tile(out: &mut Vec<u8>, tile: usize) {
    let length = (out.len() - tile) as u32;
    out[tile + 6..tile + 10].copy_from_slice(&length.to_be_bytes());
    out.extend(END);
}

/// A marker, the length of what follows, itself included, and that.
fn segment(out: &mut Vec<u8>, marker: u16, body: &[u8]) {
    out.extend(marker.to_be_bytes());
    out.extend((body.len() as u16 + 2).to_be_bytes());
    out.extend_from_slice(body);
}
