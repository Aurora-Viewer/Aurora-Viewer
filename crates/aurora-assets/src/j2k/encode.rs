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

//! JPEG 2000 encoding of uploads and inventory thumbnails, by Aurora's own
//! encoder.
//!
//! The layers are those of Firestorm's release builds, which encode with
//! Kakadu (`LLImageJ2CKDU::encodeImpl`, llimagej2ckdu.cpp): a first layer of
//! `FIRST_PACKET_SIZE` (600) bytes, then 2,000 bytes and four times more
//! each layer up to an eighth of the raw image, the whole of it in a last
//! layer where reversible. The levels are those of
//! `LLImageJ2COJ::encodeImpl`: five, fewer where a side is under 32 pixels.
//! What an image holds ([`TextureContent`]) is told apart as the Alchemy
//! viewer does (`EJ2CContent`, `llimagej2c.h`; `contentOf`,
//! `indra/llimagej2crs/alimagej2crs.cpp`), and the material import passes
//! each map's content as its `LLMaterialEditor` does
//! (`convertToUploadFile(img, EJ2CContent::Normal / Data)`). Different from
//! Alchemy: rows stay top to bottom, an alpha that is opaque everywhere is
//! kept (the bakes, thumbnails and tests expect the components they gave),
//! and no comment is written.

use super::AssetError;
pub use aurora_j2k::encode::TextureContent;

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
    let picture = aurora_j2k::encode::Picture {
        width: width as usize,
        height: height as usize,
        components: components.into(),
        pixels: data,
    };
    // (32 MiB at most, more than any of these takes)
    let bytes = aurora_j2k::encode::encode(&picture, lossless, content).map_err(|e| {
        log::warn!(target: "aurora_assets::j2k", "encode of {width}x{height}x{components}: {e}");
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

    /// Its quality layers, and whether it goes through the colour transform
    /// (COD, `SGcod`).
    fn coding(encoded: &[u8]) -> (u16, bool) {
        let cod = encoded.windows(2).position(|marker| marker == [0xFF, 0x52]).expect("COD");
        let style = &encoded[cod + 6..cod + 9];
        (u16::from_be_bytes([style[0], style[1]]), style[2] == 1)
    }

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
        for (w, h, levels) in [(64, 64, 5), (32, 512, 5), (16, 16, 4), (4, 4, 2)] {
            let pixels = vec![7; w as usize * h as usize * 3];
            for lossless in [false, true] {
                let encoded = encode_texture_j2k(w, h, 3, &pixels, lossless).expect("encode");
                assert_eq!(super::super::j2k_info(&encoded).map(|i| i.levels), Some(levels), "{w} x {h}");
            }
        }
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
            assert_eq!(coding(&lossy).1, content == TextureContent::Colour, "{content:?}");
        }
    }

    /// The layers of `LLImageJ2CKDU::encodeImpl`: 600 bytes, then 2,000 and
    /// four times more, up to an eighth of the raw image.
    #[test]
    fn a_lossy_upload_takes_firestorm_s_layers() {
        let pixels: Vec<u8> = (0u64..512 * 512 * 3).map(|i| ((i * 7919) % 256) as u8).collect();
        let encoded = encode_texture_j2k(512, 512, 3, &pixels, false).expect("encode");
        // 600, 2000, 8000, 32000, then 98,304 (512 x 512 x 3 / 8)
        assert_eq!(coding(&encoded), (5, true));
        assert!(encoded.len() <= 512 * 512 * 3 / 8 + 1024, "{} bytes", encoded.len());
    }
}
