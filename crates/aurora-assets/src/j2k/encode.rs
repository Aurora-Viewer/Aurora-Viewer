// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/), and from the Alchemy
// viewer's (https://github.com/AlchemyViewer/Alchemy, indra/):
//   newview/llfloatersimplesnapshot.cpp, newview/llfloatersimplesnapshot.h,
//   llimagej2coj/llimagej2coj.cpp, llimagej2coj/llimagej2coj.h,
//   llkdu/llimagej2ckdu.cpp; and the Alchemy viewer's llimage/llimagej2c.h,
//   newview/llmaterialeditor.cpp
//     Copyright (C) 2010-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//   llimagej2crs/alimagej2crs.cpp (Alchemy viewer)
//     Copyright (C) 2026, Rye
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! JPEG 2000 encoding of uploads and inventory thumbnails, by pnj2k.
//!
//! The layers are those of Firestorm's release builds, which encode with
//! Kakadu (`LLImageJ2CKDU::encodeImpl`, llimagej2ckdu.cpp): a first layer of
//! `FIRST_PACKET_SIZE` (600) bytes, then 2,000 bytes and four times more
//! each layer up to an eighth of the raw image, the whole of it in a last
//! layer where reversible. pnj2k's Second Life preset
//! (`EncodeParams::second_life`) is that schedule. Before it, Aurora encoded
//! with OpenJPEG as `LLImageJ2COJ::encodeImpl` does (layers by compression
//! ratio, the same 8:1 at the end); the preset puts the bytes where they
//! show most, so a download cut early is sharper (the AV plan, task
//! `pnj2k-trial`, has the measures). The levels follow `LLImageJ2COJ`: five,
//! fewer where a side is under 32 pixels. An alpha that is opaque everywhere
//! is kept, as before: the preset would drop it, and the callers (bakes,
//! thumbnails, tests) expect the components they gave.
//!
//! pnj2k encodes as `ALImageJ2CRS::encodeImpl` has it encode in the Alchemy
//! viewer (`indra/llimagej2crs/alimagej2crs.cpp`): the Second Life preset
//! (`PNJ2K_PRESET_SECOND_LIFE`), reversible where asked
//! (`PNJ2K_ENCODE_REVERSIBLE`), on an encoder a thread kept warm between
//! encodes (`ThreadEncoder`, `threadEncoder`; [`ENCODER`] here, its
//! parameters replaced for each encode, `Encoder::set_params`), and spread
//! over the shared pool (`poolForCall`; `pool.rs`). What an image holds
//! ([`TextureContent`], Alchemy's `EJ2CContent`, `llimagej2c.h`) picks
//! pnj2k's profile for it (`contentOf`): colour through the colour
//! transform and the preset's perceptual weighting of luminance, chroma
//! and alpha, data (metallic-roughness, masks, sculpt maps) and normal maps
//! unweighted and without the colour transform, a reversible normal map
//! with whichever colour transform codes it smaller. The material import
//! passes each map's content as Alchemy's `LLMaterialEditor` does
//! (`convertToUploadFile(img, EJ2CContent::Normal / Data)`). Different
//! from Alchemy: rows stay top to bottom (no `PNJ2K_ENCODE_FLIP_ROWS`), an
//! opaque alpha is kept and the levels are `LLImageJ2COJ`'s (above), no
//! comment is written (Alchemy writes the one `LLImageJ2C` passes), and the
//! encode takes a share of the pool as a decode does where Alchemy gives it
//! every thread.

use std::cell::RefCell;

use super::AssetError;

/// What a texture to encode holds (Alchemy's `EJ2CContent`,
/// `indra/llimage/llimagej2c.h`): the encoder codes, weighs and resizes it
/// by it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum TextureContent {
    /// Base colour, emissive, any ordinary image: the colour transform, the
    /// preset's perceptual weighting, resized in linear light.
    #[default]
    Colour,
    /// Channels of packed data (metallic-roughness, masks, sculpt maps):
    /// no colour transform, every channel weighed alike, averaged as it is.
    Data,
    /// A normal map: coded as data, resized with its vectors renormalised,
    /// and uploaded lossless (`LLMaterialEditor`'s `force_lossless`).
    Normal,
}

impl TextureContent {
    /// pnj2k's profile for it (Alchemy's `contentOf`).
    pub(crate) fn pnj2k(self) -> pnj2k::encode::Content {
        match self {
            TextureContent::Colour => pnj2k::encode::Content::Colour,
            TextureContent::Data => pnj2k::encode::Content::Data,
            TextureContent::Normal => pnj2k::encode::Content::Normal,
        }
    }
}

thread_local! {
    /// The thread's pnj2k encoder, kept warm between encodes as
    /// `ALImageJ2CRS` keeps one a thread (`ThreadEncoder`, `threadEncoder`,
    /// alimagej2crs.cpp): its block coder and the wavelet's working memory
    /// serve the next encode.
    static ENCODER: RefCell<Option<pnj2k::Encoder>> = const { RefCell::new(None) };
}

/// Square, power-of-two RGB/RGBA thumbnails, 64–256 px (LLFloaterSimpleSnapshot).
pub fn encode_thumbnail_j2k(width: u32, height: u32, components: u8, data: &[u8]) -> Result<Vec<u8>, AssetError> {
    if width != height
        || !(64..=256).contains(&width)
        || !width.is_power_of_two()
        || !matches!(components, 3 | 4)
        || data.len() != width as usize * height as usize * components as usize
    {
        return Err(AssetError::invalid("invalid thumbnail dimensions or pixels"));
    }
    encode(width, height, components, data, true, TextureContent::Colour, 2 * 1024 * 1024)
}

/// A texture upload: reversible when `lossless` (small uploads, sculpt
/// maps), otherwise lossy with progressive quality layers and an 8:1 final
/// compression ratio. Pixels and codestream rows are top-to-bottom, like
/// the decoder. Callers using DecodedImage must keep its row order when
/// preparing an upload.
pub fn encode_texture_j2k(width: u32, height: u32, components: u8, data: &[u8], lossless: bool) -> Result<Vec<u8>, AssetError> {
    encode_texture_j2k_as(width, height, components, data, lossless, TextureContent::Colour)
}

/// [`encode_texture_j2k`] for a texture holding `content` (a material's
/// normal or metallic-roughness map), which the encoder codes it by.
pub fn encode_texture_j2k_as(
    width: u32,
    height: u32,
    components: u8,
    data: &[u8],
    lossless: bool,
    content: TextureContent,
) -> Result<Vec<u8>, AssetError> {
    encode(width, height, components, data, lossless, content, 32 * 1024 * 1024)
}

/// The decomposition levels of an image: five, as `LLImageJ2COJ` sets
/// (`numresolution` 6), fewer where the smaller side would go under one
/// pixel.
fn levels(width: u32, height: u32) -> u8 {
    5.min(width.min(height).ilog2()) as u8
}

fn encode(
    width: u32,
    height: u32,
    components: u8,
    data: &[u8],
    lossless: bool,
    content: TextureContent,
    maximum: usize,
) -> Result<Vec<u8>, AssetError> {
    if !(4..=2048).contains(&width)
        || !(4..=2048).contains(&height)
        || !width.is_power_of_two()
        || !height.is_power_of_two()
        || !matches!(components, 3 | 4)
        || data.len() != width as usize * height as usize * components as usize
    {
        return Err(AssetError::invalid("invalid texture dimensions or pixels"));
    }
    let params = pnj2k::EncodeParams::second_life()
        .into_builder()
        .reversible(lossless)
        .content(content.pnj2k())
        .levels(levels(width, height))
        .drop_opaque_alpha(false)
        .build()
        .map_err(|e| {
            log::warn!(target: "aurora_assets::j2k", "pnj2k encoder parameters: {e}");
            AssetError::J2k("encoder parameters refused")
        })?;
    let image = pnj2k::ImageRef::new(data, width, height, width as usize * usize::from(components), components);
    let share = super::pool::Share::take();
    let encoded = ENCODER.with_borrow_mut(|slot| {
        let encoder = match slot.take() {
            Some(mut kept) => {
                kept.set_params(params);
                kept
            }
            None => pnj2k::Encoder::new(params),
        };
        let encoder = slot.insert(encoder);
        match &share {
            Some(share) => encoder.on(share).encode(&image),
            None => encoder.encode(&image),
        }
    });
    let bytes = encoded.map_err(|e| {
        log::warn!(target: "aurora_assets::j2k", "pnj2k encode of {width}x{height}x{components}: {e}");
        AssetError::J2k("image encoding failed")
    })?;
    if bytes.len() > maximum {
        return Err(AssetError::J2k("encoded image too large"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::super::decode_j2k;
    use super::*;

    #[test]
    fn thumbnails_round_trip_without_losing_color_or_alpha() {
        for components in [3, 4] {
            let pixels: Vec<_> = (0..64 * 64 * usize::from(components)).map(|i| (i % 251) as u8).collect();
            let encoded = encode_thumbnail_j2k(64, 64, components, &pixels).expect("encode");
            let decoded = decode_j2k(&encoded, 0).expect("decode");
            assert_eq!(decoded.components, components);
            assert_eq!(decoded.data, pixels);
        }
        assert!(encode_thumbnail_j2k(64, 64, 4, &[0; 8]).is_err());
        assert!(encode_thumbnail_j2k(1024, 1024, 4, &[]).is_err());
    }

    #[test]
    fn an_opaque_alpha_is_kept() {
        let pixels = [90u8, 140, 200, 255].repeat(32 * 32);
        for lossless in [false, true] {
            let encoded = encode_texture_j2k(32, 32, 4, &pixels, lossless).expect("encode");
            assert_eq!(decode_j2k(&encoded, 0).expect("decode").components, 4);
        }
    }

    #[test]
    fn levels_are_five_unless_a_side_is_small() {
        assert_eq!(levels(2048, 2048), 5);
        assert_eq!(levels(32, 512), 5);
        assert_eq!(levels(16, 16), 4);
        assert_eq!(levels(4, 4), 2);
        let encoded = encode_texture_j2k(4, 4, 3, &[7; 48], true).expect("encode");
        assert_eq!(super::super::j2k_info(&encoded).map(|i| i.levels), Some(2));
    }

    /// Each content round-trips losslessly, and a lossy one decodes to the
    /// image's size and components: a normal map or data coded without the
    /// colour transform.
    #[test]
    fn every_content_encodes() {
        let pixels: Vec<u8> = (0..64 * 64 * 4).map(|i| ((i * 37) % 251) as u8).collect();
        for content in [TextureContent::Colour, TextureContent::Data, TextureContent::Normal] {
            let lossless = encode_texture_j2k_as(64, 64, 4, &pixels, true, content).expect("lossless");
            assert_eq!(decode_j2k(&lossless, 0).expect("decode").data, pixels, "{content:?}");
            let lossy = encode_texture_j2k_as(64, 64, 4, &pixels, false, content).expect("lossy");
            let decoded = decode_j2k(&lossy, 0).expect("decode");
            assert_eq!((decoded.width, decoded.height, decoded.components), (64, 64, 4), "{content:?}");
            let cs = pnj2k::Codestream::parse(&lossy, pnj2k::Mode::Strict).expect("parse");
            assert_eq!(cs.info().colour_transform, content == TextureContent::Colour, "{content:?}");
        }
    }

    /// The layers of `LLImageJ2CKDU::encodeImpl`: 600 bytes, then 2,000 and
    /// four times more, up to an eighth of the raw image.
    #[test]
    fn a_lossy_upload_takes_firestorm_s_layers() {
        let pixels: Vec<u8> = (0u64..512 * 512 * 3).map(|i| ((i * 7919) % 256) as u8).collect();
        let encoded = encode_texture_j2k(512, 512, 3, &pixels, false).expect("encode");
        let cs = pnj2k::Codestream::parse(&encoded, pnj2k::Mode::Strict).expect("parse");
        // 600, 2000, 8000, 32000, then 98,304 (512 x 512 x 3 / 8)
        assert_eq!(cs.info().layers, 5);
        assert!(encoded.len() <= 512 * 512 * 3 / 8 + 1024, "{} bytes", encoded.len());
    }
}
