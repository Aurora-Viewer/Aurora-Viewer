// Original copyright notices of the code this file ports or follows, from the
// Alchemy sources (indra/):
//   [Alchemy] llimage/llimagej2c.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] llimagej2crs/alimagej2crs.cpp
//     Copyright (C) 2026, Rye
//     originally LGPL 2.1 only
// Alchemy's changes to these sources: Copyright (C) Alchemy Viewer Project.
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! The encoder: from pixels to a JPEG 2000 file (ISO/IEC 15444-1), for uploads, avatar bakes and thumbnails.
//!
//! It writes one profile, that of the grid's files: one tile, blocks of 64 x 64 samples without a style, five levels or as many as the
//! smaller side has, and quality layers that let a download stop early. Lossy files have the 9/7 wavelet, and lossless ones the reversible
//! 5/3. Pictures have 1 to 2,048 pixels a side, whatever their shape, and 1 to 5 components of 8 bits.
//!
//! The bytes depend on the picture alone, not on the processor. A picture is encoded on the thread that asks for it, and nothing is kept
//! afterwards: several threads may encode one each at the same time.
//!
//! In order: `bands` says where everything goes; `transform` brings the pixels to the bit-planes of the blocks (`bit_planes`);
//! `passes` turns these into decisions, and `arithmetic` the decisions into code strings; `choice` tells which passes are worth that,
//! `rounds` codes them, `layers` orders what they give, and `packets` and `markers` write it down. `encoder` leads.
//!
//! All this is written from the text of the standard. What a texture holds ([`TextureContent`]) is told apart as the Alchemy viewer does, a
//! lossless normal map included, which goes through the colour transform if that makes it smaller (`EJ2CContent`,
//! indra/llimage/llimagej2c.h; `contentOf`, indra/llimagej2crs/alimagej2crs.cpp; originally LGPL 2.1). `encoder` and `bands` say what they
//! have from Firestorm.

mod arithmetic;
mod bands;
mod bit_planes;
mod choice;
mod encoder;
mod instructions;
mod layers;
mod markers;
mod packets;
mod passes;
mod rounds;
#[cfg(test)]
mod tests;
mod transform;

use instructions::Instructions;

/// The longest side of a picture, and the most components. The packets have room for no more blocks, and the texture decoders take no more
/// components.
const LONGEST_SIDE: usize = 2048;
const MOST_COMPONENTS: usize = 5;

/// Why a picture is not encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A side that is empty or longer than 2,048 pixels, or a number of components that is not 1 to 5.
    Sizes,
    /// Pixels that are not as many as the sizes say.
    Pixels,
}

impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Error::Sizes => "a picture has 1 to 2,048 pixels a side and 1 to 5 components",
            Error::Pixels => "the pixels are not as many as the sizes of the picture say",
        })
    }
}

impl std::error::Error for Error {}

/// What a texture holds: the encoder transforms and weighs it by that.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextureContent {
    /// What the eye sees: through the colour transform, and errors in luma count more than those in colours.
    #[default]
    Colour,
    /// Numbers for a shader: no colour transform, and all components count alike.
    Data,
    /// A normal map: as data; when lossless, through the colour transform if this makes it smaller.
    Normal,
}

/// Pixels, rows from top to bottom, with a byte for each component.
#[derive(Clone, Copy, Debug)]
pub struct Picture<'a> {
    pub width: usize,
    pub height: usize,
    pub components: usize,
    pub pixels: &'a [u8],
}

/// The file of a picture. A lossy one has an eighth of the size of the pixels at most, or 600 bytes for the smallest pictures; fewer if
/// there is no more to say that could be seen.
pub fn encode(picture: &Picture, lossless: bool, content: TextureContent) -> Result<Vec<u8>, Error> {
    encode_with(Instructions::best(), picture, lossless, content)
}

fn encode_with(instructions: Instructions, picture: &Picture, lossless: bool, content: TextureContent) -> Result<Vec<u8>, Error> {
    let sides = 1..=LONGEST_SIDE;
    if !sides.contains(&picture.width) || !sides.contains(&picture.height) || !(1..=MOST_COMPONENTS).contains(&picture.components) {
        return Err(Error::Sizes);
    }
    if picture.pixels.len() != picture.width * picture.height * picture.components {
        return Err(Error::Pixels);
    }
    let file = |colour| encoder::file(instructions, picture, lossless, colour);
    Ok(match content {
        _ if picture.components < 3 => file(false),
        TextureContent::Colour => file(true),
        TextureContent::Normal if lossless => {
            let (with, without) = (file(true), file(false));
            if with.len() < without.len() { with } else { without }
        }
        TextureContent::Normal | TextureContent::Data => file(false),
    })
}
