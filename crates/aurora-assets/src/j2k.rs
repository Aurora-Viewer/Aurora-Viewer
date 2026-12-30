// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] llimage/llimage.h, llimage/llimagej2c.cpp, llimage/llimagej2c.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Beq Janus (FS:Beq, layer data size estimate)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! JPEG 2000 textures: what the headers of a file say, its pixels
//! (`shown.rs`), and the encoder of the uploads (`encode.rs`).
//!
//! The codec is Aurora's own, written for it from the file format alone: it
//! takes every file of Part 1 of the standard, and nothing stands behind it
//! to fall back on. The textures of the scene are made many at a time by the
//! viewer's workshop (`scene/texture_arrival.rs`); here one picture is made,
//! for the windows, the imports, the exports and the bakes.
//!
//! A file cut short, as a download under way is, gives the picture that its
//! bytes are enough for, mid-grey where they say nothing. Samples that are not
//! 8 bits unsigned are brought to that, a sub-sampled component is stretched
//! by repetition, and the first four components are kept. Rows go from top to
//! bottom, as in the file, where `LLImageRaw` keeps them bottom up for OpenGL:
//! the texture coordinates of Second Life are read here with `v' = 1 - v`.
//!
//! Ported from Firestorm (originally LGPL 2.1): the bytes asked for each size,
//! `LLImageJ2C::calcDataSizeJ2C` and `calcHeaderSizeJ2C`
//! (`indra/llimage/llimagej2c.cpp`).

use std::ops::Range;
use std::sync::Arc;

use aurora_j2k::one_picture::Decoder;
use aurora_j2k::picture::{Error, Limits};

use crate::AssetError;
mod encode;
mod shown;
pub use encode::{TextureContent, encode_texture_j2k, encode_texture_j2k_as, encode_thumbnail_j2k};
pub use shown::{Shown, Workers, decode_kept, decode_shown, share_with};

/// `MAX_DISCARD_LEVEL` from `llimage.h`.
pub const MAX_DISCARD_LEVEL: u8 = 5;
/// `FIRST_PACKET_SIZE` from `llimage.h`, returned by `LLImageJ2C::calcHeaderSizeJ2C`.
pub const HEADER_SIZE_ESTIMATE: usize = 600;
/// `MAX_BLOCK_SIZE` from `llimage.h`.
const MAX_BLOCK_SIZE: i64 = 64;
/// `DEFAULT_COMPRESSION_RATE` from `llimagej2c.h`.
const DEFAULT_COMPRESSION_RATE: f32 = 1.0 / 8.0;

/// The largest texture taken from the grid, as its header has it.
const MAX_DIMENSION: u32 = 16384;
const MAX_PIXELS: u64 = 8192 * 8192;
/// Bytes that the pixels of one picture may take, halved as it was asked.
const DECODE_BUDGET: u64 = 512 << 20;

const TEXTURE: Limits = Limits {
    side: MAX_DIMENSION as u64,
    pixels: MAX_PIXELS,
    bytes: DECODE_BUDGET,
};
/// A picture of the user's own disk may be of any size: what counts is what
/// is made of it.
const IMPORT: Limits = Limits {
    side: u32::MAX as u64,
    pixels: DECODE_BUDGET / 4,
    bytes: DECODE_BUDGET,
};

const JP2_SIGNATURE: [u8; 12] = [0, 0, 0, 0x0C, b'j', b'P', b' ', b' ', 0x0D, 0x0A, 0x87, 0x0A];

/// Basic codestream parameters read from the SIZ/COD marker segments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct J2kInfo {
    pub width: u32,
    pub height: u32,
    pub components: u8,
    /// Number of wavelet decomposition levels (COD `SPcod` NL); the maximum
    /// usable discard level (`cp_reduce`).
    pub levels: u8,
}

impl J2kInfo {
    /// Whether a texture of the grid may be that large. A header may claim any
    /// size, and the decoder counts only what comes out, once halved: who gives it
    /// a file of the grid refuses the others first ([`texture_info`] here, a worker
    /// in the viewer).
    pub fn is_of_a_texture(&self) -> bool {
        let (width, height) = (self.width, self.height);
        width.max(height) <= MAX_DIMENSION && u64::from(width) * u64::from(height) <= MAX_PIXELS
    }
}

/// A decoded image: tightly packed 8-bit samples, `components` bytes per pixel,
/// rows top-to-bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub components: u8,
    pub data: Vec<u8>,
    /// Resolution reduction actually applied (each level halves both dimensions).
    pub discard: u8,
}

/// Locate the raw J2K codestream: either the data itself (SL textures) or the
/// contents of the `jp2c` box of a JP2 file.
pub fn locate_codestream(data: &[u8]) -> Option<&[u8]> {
    codestream_in::<false>(data).and_then(|at| data.get(at))
}

/// A progressive download may end inside the JP2 codestream box. A saved
/// original must contain every byte the box declares, even if an EOC marker
/// is already present in the available prefix.
fn codestream_in<const COMPLETE: bool>(data: &[u8]) -> Option<Range<usize>> {
    if data.starts_with(&[0xFF, 0x4F]) {
        return Some(0..data.len());
    }
    if !data.starts_with(&JP2_SIGNATURE) {
        return None;
    }
    let mut pos = 0usize;
    let mut stream = None;
    loop {
        let hdr = data.get(pos..pos.checked_add(8)?)?;
        let lbox = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
        let tbox = &hdr[4..8];
        let (header_len, box_len) = match lbox {
            0 => (8u64, (data.len() - pos) as u64),
            1 => {
                let x = data.get(pos + 8..pos.checked_add(16)?)?;
                let mut b = [0u8; 8];
                b.copy_from_slice(x);
                (16u64, u64::from_be_bytes(b))
            }
            n => (8u64, n),
        };
        if box_len < header_len {
            return None;
        }
        let content_start = pos.checked_add(header_len as usize)?;
        if !COMPLETE && tbox == b"jp2c" {
            let end = pos.saturating_add(usize::try_from(box_len).unwrap_or(usize::MAX)).min(data.len());
            return (content_start <= end).then_some(content_start..end);
        }
        pos = pos.checked_add(usize::try_from(box_len).ok()?)?;
        if COMPLETE && tbox == b"jp2c" {
            // The uploader and pixels must belong to a single, unambiguous
            // codestream. Keep walking to check any trailing boxes too.
            if stream.is_some() || pos > data.len() {
                return None;
            }
            stream = Some(content_start..pos);
        }
        if pos >= data.len() {
            return if pos == data.len() { stream } else { None };
        }
    }
}

fn be16(d: &[u8], at: usize) -> Option<u16> {
    let b = d.get(at..at.checked_add(2)?)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    let b = d.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// Parse SIZ and COD from a raw codestream main header, walked by
/// [`walk_header`] up to the first SOT. The first SIZ counts, and the last COD
/// (each one replaces the default coding style).
fn parse_main_header(cs: &[u8]) -> Option<J2kInfo> {
    if be16(cs, 0)? != 0xFF4F {
        return None;
    }
    let mut size: Option<Option<(u32, u32, u16)>> = None;
    let mut levels: Option<u8> = None;
    walk_header(cs, 2, |marker, seg| match marker {
        0xFF51 if size.is_none() => {
            // SIZ: Rsiz(2) Xsiz Ysiz XOsiz YOsiz XTsiz YTsiz XTOsiz YTOsiz (4 each) Csiz(2)
            size = Some((|| {
                let w = be32(seg, 2)?.checked_sub(be32(seg, 10)?)?;
                let h = be32(seg, 6)?.checked_sub(be32(seg, 14)?)?;
                let csiz = be16(seg, 34)?;
                (w != 0 && h != 0 && csiz != 0).then_some((w, h, csiz))
            })());
        }
        // COD: Scod(1) prog(1) layers(2) mct(1) NL(1) ...
        0xFF52 => levels = seg.get(5).copied().or(levels),
        _ => {}
    });
    let (width, height, comps) = size??;
    Some(J2kInfo {
        width,
        height,
        components: comps.min(255) as u8,
        levels: levels?,
    })
}

/// Markers that a segment follows, which begins with its length.
fn is_header_segment(marker: u16) -> bool {
    matches!(
        marker,
        0xFF50..=0xFF53 | 0xFF55 | 0xFF57..=0xFF59 | 0xFF5C..=0xFF61 | 0xFF63 | 0xFF64 | 0xFF74 | 0xFF75 | 0xFF77 | 0xFF78
    )
}

/// Hands each segment of a main header to `segment`, its marker and its
/// contents, from `pos` up to the first SOT or the end of the data. Bytes that
/// are no marker of a header are passed two at a time: files hold some, and
/// the next marker is behind them.
fn walk_header(cs: &[u8], mut pos: usize, mut segment: impl FnMut(u16, &[u8])) {
    while let Some(marker) = be16(cs, pos).filter(|&marker| marker != 0xFF90) {
        if !is_header_segment(marker) {
            pos += 2;
            continue;
        }
        // (a partial download can end anywhere)
        let Some(len) = be16(cs, pos + 2).map(usize::from).filter(|&len| len >= 2) else {
            return;
        };
        let Some(body) = cs.get(pos + 4..pos + 2 + len) else {
            return;
        };
        segment(marker, body);
        pos += 2 + len;
    }
}

/// Read image dimensions, component count and decomposition levels from the
/// codestream main header without decoding. Returns `None` if the header is
/// missing, incomplete (SIZ and COD must both be present) or malformed.
pub fn j2k_info(data: &[u8]) -> Option<J2kInfo> {
    parse_main_header(locate_codestream(data)?)
}

/// Port of `LLImageJ2C::calcDataSizeJ2C` (Firestorm FIRE-35987 variant, rate
/// `DEFAULT_COMPRESSION_RATE`): estimated number of bytes, including the
/// `FIRST_PACKET_SIZE` (600 byte) header margin, needed to decode `discard`.
/// `discard` is clamped to `0..=MAX_DISCARD_LEVEL` like `LLImageJ2C::calcDataSize`.
pub fn bytes_for_discard(info: &J2kInfo, discard: u8) -> usize {
    calc_data_size_j2c(
        info.width as i64,
        info.height as i64,
        discard.min(MAX_DISCARD_LEVEL) as i64,
        DEFAULT_COMPRESSION_RATE,
    )
}

fn calc_data_size_j2c(w: i64, h: i64, discard_level: i64, rate: f32) -> usize {
    const PRECISION: i64 = 8;
    const MAX_COMPONENTS: i64 = 4;
    const HARD_CAP: i64 = 12;
    const BASE_LAYER_AREA: i64 = MAX_BLOCK_SIZE * MAX_BLOCK_SIZE;
    const BITS_PER_TILE: i64 = MAX_COMPONENTS * PRECISION;

    let discard_layers = (5 - discard_level).max(0);
    let rate64 = rate as f64;
    let scaled_bits = |layer_area: i64| -> i64 { ((layer_area * BITS_PER_TILE) as f64 * rate64).round() as i64 };

    let total_bits = if w <= 0 || h <= 0 {
        scaled_bits(BASE_LAYER_AREA)
    } else {
        // A header can claim 2^32 - 1 on both sides: the product overflows.
        let surface = w.saturating_mul(h);
        let mut layer_area = BASE_LAYER_AREA;
        let mut nb_layers: i64 = 1;
        let mut total = scaled_bits(layer_area);
        while surface > layer_area && nb_layers < HARD_CAP {
            if nb_layers <= discard_layers {
                total += scaled_bits(layer_area);
            }
            nb_layers += 1;
            layer_area *= 4;
        }
        let max_dimension = w.max(h);
        let ratio = max_dimension as f32 / MAX_BLOCK_SIZE as f32;
        let dimension_layers = if ratio > 0.0 {
            ((ratio.log2().floor() as i64) + 1).max(1)
        } else {
            1
        };
        if dimension_layers > nb_layers {
            let mut extra = dimension_layers.min(HARD_CAP) - nb_layers;
            while extra > 0 {
                extra -= 1;
                if nb_layers <= discard_layers {
                    total += scaled_bits(layer_area);
                }
                nb_layers += 1;
                layer_area *= 4;
            }
        }
        total
    };
    let est = total_bits / 8 + HEADER_SIZE_ESTIMATE as i64;
    est.clamp(0, i32::MAX as i64) as usize
}

/// Decode a J2K codestream (or JP2 file) at the given discard level, clamped
/// to the number of decomposition levels. Truncated codestreams (partial HTTP
/// range fetches) are decoded as far as possible. To show it, [`decode_shown`]
/// spares two copies.
pub fn decode_j2k(data: &[u8], discard: u8) -> Result<DecodedImage, AssetError> {
    let cs = locate_codestream(data).ok_or(AssetError::J2k("not a JPEG2000 codestream"))?;
    decode_shown(&Arc::new(cs.to_vec()), discard).map(|shown| shown.image())
}

/// Object Export needs a whole original, including when saving J2C verbatim:
/// every tile, packet and marker of the file is checked, not only its end.
pub fn decode_export_original(data: &[u8]) -> Result<DecodedImage, AssetError> {
    let at = codestream_in::<true>(data).ok_or(AssetError::J2k("not a JPEG2000 codestream"))?;
    let cs = &data[at];
    if !cs.ends_with(&[0xFF, 0xD9]) {
        return Err(AssetError::Truncated("JPEG2000 codestream"));
    }
    texture_info(cs)?;
    match decode_alone(cs, 0, &TEXTURE)? {
        (image, true) => Ok(image),
        (_, false) => Err(AssetError::invalid("JPEG2000 export: the file is not whole")),
    }
}

/// Local import sources may be larger than network textures. Decode only
/// the wavelet levels needed for a 2K upload; retain at least that much
/// detail so a later 1K -> 2K change never enlarges a previously reduced
/// upload.
pub(crate) fn decode_j2k_for_import(data: &[u8]) -> Result<DecodedImage, AssetError> {
    let cs = locate_codestream(data).ok_or(AssetError::J2k("JPEG2000 main header"))?;
    let info = parse_main_header(cs).ok_or(AssetError::J2k("JPEG2000 main header"))?;
    decode_alone(cs, import_discard(info), &IMPORT).map(|(image, _)| image)
}

fn import_discard(info: J2kInfo) -> u8 {
    ((info.width.max(info.height) / 2048).max(1).ilog2() as u8).min(info.levels)
}

/// The headers of a texture of the grid, refused when they claim more than
/// any has.
fn texture_info(cs: &[u8]) -> Result<J2kInfo, AssetError> {
    let info = parse_main_header(cs).ok_or(AssetError::Truncated("JPEG2000 main header"))?;
    if !info.is_of_a_texture() {
        return Err(AssetError::TooLarge("JPEG2000 image dimensions"));
    }
    Ok(info)
}

fn refused(e: Error) -> AssetError {
    match e {
        Error::Damaged(why) => AssetError::J2k(why),
        Error::NotPart1(why) => AssetError::Unsupported(format!("JPEG2000: {why}")),
        Error::TooLarge => AssetError::TooLarge("JPEG2000 decoder memory"),
    }
}

/// The picture of a codestream, made on this thread, and whether every byte
/// that belongs to it was there and in order.
fn decode_alone(cs: &[u8], discard: u8, limits: &Limits) -> Result<(DecodedImage, bool), AssetError> {
    let (made, rgba) = Decoder::default().picture(cs, u32::from(discard), limits).map_err(refused)?;
    let level = made.levels.first().ok_or(AssetError::J2k("not one pixel"))?;
    let image = DecodedImage {
        width: level.width as u32,
        height: level.height as u32,
        components: made.components as u8,
        data: match made.components {
            4 => rgba,
            components => channels(&rgba, components),
        },
        discard: made.discard as u8,
    };
    Ok((image, made.is_complete))
}

/// The channels that a file of `components` has, out of RGBA8: grey, grey and
/// alpha, colours, or all of them.
fn channels(rgba: &[u8], components: usize) -> Vec<u8> {
    fn picked<const N: usize>(rgba: &[u8], channels: [usize; N]) -> Vec<u8> {
        let (pixels, _) = rgba.as_chunks::<4>();
        let mut out = vec![0; pixels.len() * N];
        for (to, pixel) in out.as_chunks_mut::<N>().0.iter_mut().zip(pixels) {
            *to = channels.map(|c| pixel[c]);
        }
        out
    }
    match components {
        1 => picked(rgba, [0]),
        2 => picked(rgba, [0, 3]),
        3 => picked(rgba, [0, 1, 2]),
        _ => rgba.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lossless J2K encode of any shape.
    fn encode(w: u32, h: u32, comps: u32, pixel: impl Fn(u32, u32, u32) -> u8) -> Vec<u8> {
        let pixels: Vec<u8> = (0..w * h * comps).map(|i| pixel(i / comps % w, i / comps / w, i % comps)).collect();
        let picture = aurora_j2k::encode::Picture {
            width: w as usize,
            height: h as usize,
            components: comps as usize,
            pixels: &pixels,
        };
        aurora_j2k::encode::encode(&picture, true, TextureContent::Colour).expect("encode")
    }

    fn pattern(x: u32, y: u32, c: u32) -> u8 {
        ((x * 4 + y * 3 + c * 50) & 0xFF) as u8
    }

    #[test]
    fn local_jpeg2000_import_reduces_large_sources_without_relaxing_network_limits() {
        // A narrow source exercises the network dimension rejection without
        // the time of a square 16K map.
        let bytes = sixteen_tiles(&encode(2048, 64, 3, |_, _, c| [30, 80, 150][c as usize]));
        assert!(matches!(
            decode_j2k(&bytes, 0),
            Err(AssetError::TooLarge("JPEG2000 image dimensions"))
        ));
        for loader in [crate::import_texture::decode, crate::import_texture::decode_map] {
            let source = loader(&bytes).expect("large local JPEG2000");
            assert_eq!((source.width, source.height, source.components, source.discard), (2048, 4, 3, 4));
            assert!(source.data.as_chunks::<3>().0.iter().all(|pixel| *pixel == [30, 80, 150]));
            for maximum in [1024, 2048] {
                let options = crate::import_texture::Options {
                    max_width: maximum,
                    max_height: maximum,
                    ..Default::default()
                };
                let pixels = crate::import_texture::prepare(&source, options).expect("resize imported J2K");
                assert_eq!((pixels.width, pixels.height), (maximum, 4));
            }
        }
    }

    /// `tile`, a file of our encoder, sixteen times side by side: wider than
    /// any that it makes.
    fn sixteen_tiles(tile: &[u8]) -> Vec<u8> {
        let sot = tile.windows(2).position(|w| w == [0xFF, 0x90]).expect("SOT");
        let mut all = tile[..sot].to_vec();
        // (after SOC, and the marker, the length and the profile of SIZ)
        let width: &mut [u8; 4] = (&mut all[8..12]).try_into().expect("SIZ");
        *width = (u32::from_be_bytes(*width) * 16).to_be_bytes();
        for number in 0..16 {
            let part = all.len();
            all.extend(&tile[sot..tile.len() - 2]);
            all[part + 5] = number;
        }
        all.extend([0xFF, 0xD9]);
        all
    }

    /// Its tiles hold nothing: mid-grey.
    #[test]
    fn local_jpeg2000_import_without_wavelet_levels_resizes_after_full_decode() {
        let mut layout = Layout::texture(32768, 4, 3);
        layout.levels = 0;
        let bytes = codestream(&layout, &[]);
        assert_eq!(j2k_info(&bytes).expect("header").levels, 0);
        assert!(matches!(
            decode_j2k(&bytes, 0),
            Err(AssetError::TooLarge("JPEG2000 image dimensions"))
        ));
        for loader in [crate::import_texture::decode, crate::import_texture::decode_map] {
            let source = loader(&bytes).expect("large local source without wavelet reductions");
            assert_eq!((source.width, source.height, source.components, source.discard), (32768, 4, 3, 0));
            for maximum in [1024, 2048] {
                let options = crate::import_texture::Options {
                    max_width: maximum,
                    max_height: maximum,
                    ..Default::default()
                };
                let pixels = crate::import_texture::prepare(&source, options).expect("resize full-resolution J2K");
                assert_eq!((pixels.width, pixels.height), (maximum, 4));
                assert!(pixels.data.as_chunks::<3>().0.iter().all(|pixel| *pixel == [128; 3]));
            }
        }
    }

    #[test]
    fn info_and_decode_rgb() {
        let enc = encode(64, 48, 3, pattern);
        let info = j2k_info(&enc).expect("info");
        assert_eq!(
            info,
            J2kInfo {
                width: 64,
                height: 48,
                components: 3,
                levels: 5
            }
        );

        let img = decode_j2k(&enc, 0).expect("decode d0");
        assert_eq!((img.width, img.height, img.components, img.discard), (64, 48, 3, 0));
        assert_eq!(img.data.len(), 64 * 48 * 3);
        for y in 0..48u32 {
            for x in 0..64u32 {
                for c in 0..3u32 {
                    assert_eq!(img.data[((y * 64 + x) * 3 + c) as usize], pattern(x, y, c));
                }
            }
        }

        let img1 = decode_j2k(&enc, 1).expect("decode d1");
        assert_eq!((img1.width, img1.height, img1.components, img1.discard), (32, 24, 3, 1));
        assert_eq!(img1.data.len(), 32 * 24 * 3);

        // Discard beyond the number of levels is clamped.
        let img9 = decode_j2k(&enc, 9).expect("decode d9");
        assert_eq!(img9.discard, 5);
        assert_eq!((img9.width, img9.height), (2, 2));
    }

    #[test]
    fn decode_gray_and_rgba() {
        let enc = encode(16, 16, 1, |x, y, _| (x * 16 + y) as u8);
        let img = decode_j2k(&enc, 0).expect("gray");
        assert_eq!(img.components, 1);
        assert_eq!(img.data[5 * 16 + 3], (3 * 16 + 5) as u8);

        let enc = encode(32, 32, 4, pattern);
        let img = decode_j2k(&enc, 0).expect("rgba");
        assert_eq!(img.components, 4);
        assert_eq!(img.data[(7 * 32 + 9) * 4 + 3], pattern(9, 7, 3));
    }

    #[test]
    fn garbage_is_rejected() {
        assert!(decode_j2k(&[], 0).is_err());
        assert!(decode_j2k(b"definitely not a jpeg2000 file", 0).is_err());
        let mut junk = vec![0xFF, 0x4F, 0xFF, 0x51];
        junk.extend((0..500u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8));
        assert!(decode_j2k(&junk, 0).is_err());
        assert!(j2k_info(&junk).is_none());
    }

    /// The same picture, on this thread: a panic, which the workers of the
    /// others would catch, reaches the test.
    fn uncaught(cs: &[u8], discard: u8) -> Option<DecodedImage> {
        decode_alone(cs, discard, &TEXTURE).ok().map(|(image, _)| image)
    }

    #[test]
    fn truncated_does_not_panic() {
        let enc = encode(128, 128, 3, pattern);
        for cut in [10, 60, 120, 200, enc.len() / 4, enc.len() / 2, enc.len() - 3] {
            let r = decode_j2k(&enc[..cut], 0);
            if let Ok(img) = &r {
                assert_eq!(img.data.len(), (img.width * img.height * img.components as u32) as usize);
            }
            assert_eq!(uncaught(&enc[..cut], 0), r.ok(), "{cut}");
        }
        // A cut that keeps the header must still decode (non-strict mode).
        let img = decode_j2k(&enc[..enc.len() / 2], 0).expect("partial decode");
        assert_eq!((img.width, img.height), (128, 128));
    }

    #[test]
    fn export_requires_the_whole_codestream_even_after_a_successful_preview() {
        let mut bytes = encode(128, 128, 3, pattern);
        let sot = bytes.windows(2).position(|w| w == [0xFF, 0x90]).unwrap();
        let comment = segment(0xFF64, b"\x00\x01a=00000000-0000-0000-0000-000000000001");
        let header = sot + comment.len();
        bytes.splice(sot..sot, comment);
        let prefix = &bytes[..bytes.len() / 2];
        assert!(prefix.len() > header);
        assert!(decode_j2k(prefix, 0).is_ok());
        assert!(decode_export_original(prefix).is_err());
        assert!(decode_export_original(&bytes[..bytes.len() - 2]).is_err());

        // A marker pair after the header, or halfway through a declared
        // tile-part, is not the end of the image.
        for cut in [header, prefix.len()] {
            let mut short = bytes[..cut].to_vec();
            short.extend_from_slice(&[0xFF, 0xD9]);
            assert!(decode_export_original(&short).is_err());
        }
        assert_eq!(decode_export_original(&bytes).unwrap(), decode_j2k(&bytes, 0).unwrap());
        assert!(decode_j2k(prefix, 0).is_ok());
    }

    #[test]
    fn what_a_header_claims_is_bounded() {
        // more than any texture of the grid, whatever the size asked
        for (w, h) in [(16385, 8), (8, 16385), (16384, 8192)] {
            let cs = codestream(&Layout::texture(w, h, 3), &[]);
            for result in [decode_j2k(&cs, 0), decode_j2k(&cs, 5), decode_export_original(&cs)] {
                assert!(
                    matches!(result, Err(AssetError::TooLarge("JPEG2000 image dimensions"))),
                    "{w} x {h}"
                );
            }
        }
        // a local picture that cannot be halved to something reasonable
        let mut huge = Layout::texture(1 << 20, 1 << 20, 3);
        huge.levels = 1;
        let cs = codestream(&huge, &[]);
        assert!(matches!(
            decode_j2k_for_import(&cs),
            Err(AssetError::TooLarge("JPEG2000 decoder memory"))
        ));
    }

    #[test]
    fn export_checks_the_codestream_inside_its_jp2_box() {
        let raw = encode_texture_j2k(16, 16, 3, &[42; 16 * 16 * 3], true).unwrap();
        let mut file = JP2_SIGNATURE.to_vec();
        file.extend_from_slice(b"\0\0\0\x14ftypjp2 \0\0\0\0jp2 ");
        file.extend_from_slice(b"\0\0\0\x2Djp2h\0\0\0\x16ihdr\0\0\0\x10\0\0\0\x10\0\x03\x07\x07\0\0");
        file.extend_from_slice(b"\0\0\0\x0Fcolr\x01\0\0\0\0\0\x10");
        let pos = file.len();
        file.extend_from_slice(&((raw.len() + 8) as u32).to_be_bytes());
        file.extend_from_slice(b"jp2c");
        file.extend_from_slice(&raw);
        let expected = decode_export_original(&raw).unwrap();
        assert_eq!(decode_export_original(&file).unwrap(), expected);
        let mut ambiguous = file.clone();
        ambiguous.extend_from_slice(&file[pos..]);
        assert!(decode_export_original(&ambiguous).is_err());
        assert_eq!(locate_codestream(&ambiguous).unwrap(), raw);
        file[pos..pos + 4].copy_from_slice(&((raw.len() + 9) as u32).to_be_bytes());
        assert!(decode_export_original(&file).is_err(), "box extends past EOF");
        file[pos..pos + 4].copy_from_slice(&((raw.len() + 8) as u32).to_be_bytes());
        file.extend_from_slice(b"\0\0\0\x0Afree\xFF\xD9");
        assert_eq!(decode_export_original(&file).unwrap(), expected);
        file[pos + 8 + raw.len() - 1] = 0;
        assert!(decode_export_original(&file).is_err(), "EOC belongs to a different box");
    }

    #[test]
    fn concurrent_decodes() {
        use rayon::prelude::*;
        let enc = encode(64, 64, 3, pattern);
        let ok = (0..32).into_par_iter().map(|i| decode_j2k(&enc, (i % 3) as u8).is_ok()).all(|b| b);
        assert!(ok);
    }

    #[test]
    fn data_size_estimate() {
        let info = J2kInfo {
            width: 1024,
            height: 1024,
            components: 4,
            levels: 5,
        };
        // Non-increasing with discard, always including the 600 byte header.
        let sizes: Vec<usize> = (0..=5).map(|d| bytes_for_discard(&info, d)).collect();
        for w in sizes.windows(2) {
            assert!(w[0] >= w[1]);
        }
        assert!(sizes[0] > sizes[2]);
        // discard 5 => only the base 64x64 layer: 64*64*32/8 bits / 8 + 600
        assert_eq!(sizes[5], 64 * 64 * 32 / 8 / 8 + 600);
        // Clamped like LLImageJ2C::calcDataSize.
        assert_eq!(bytes_for_discard(&info, 200), sizes[5]);
    }

    /// Found by fuzzing (libFuzzer): an 8x8 codestream whose tile-part claims
    /// 0x400000BF bytes.
    #[test]
    fn a_tile_part_longer_than_the_codestream_gives_what_it_holds() {
        let cs: &[u8] = &[
            0xFF, 0x4F, 0xFF, 0x51, 0x00, 0x2F, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03,
            0x07, 0x01, 0x01, 0x07, 0x01, 0x01, 0x07, 0x01, 0x01, 0xFF, 0x52, 0x00, 0x0C, 0x00, 0x00, 0x00, 0x02, 0x01, 0x03, 0x04, 0x04,
            0x00, 0x00, 0xFF, 0x5C, 0x00, 0x17, 0x42, 0x67, 0x38, 0x67, 0x50, 0x67, 0x50, 0x67, 0x68, 0x50, 0x05, 0x50, 0x05, 0x50, 0x47,
            0x57, 0xD3, 0x57, 0xD3, 0x57, 0x62, 0xFF, 0x64, 0x00, 0x25, 0x00, 0x01, 0x43, 0x72, 0x65, 0x61, 0x74, 0x65, 0x64, 0x20, 0x62,
            0x79, 0x20, 0x4F, 0x70, 0x65, 0x6E, 0x4A, 0x50, 0x45, 0x47, 0x20, 0x76, 0x65, 0x72, 0x73, 0x69, 0x6F, 0x6E, 0x20, 0x32, 0x2E,
            0x35, 0x2E, 0x33, 0xFF, 0x90, 0x00, 0x0A, 0x00, 0x00, 0x40, 0x00, 0x00, 0xBF, 0x00, 0x01, 0xFF, 0x93, 0x80, 0x80, 0x80, 0x80,
            0x80, 0x80, 0x80, 0x80, 0x80, 0x91, 0xD1, 0x80, 0x0B, 0x95, 0xE2, 0x01, 0xE8, 0xFF, 0xD9,
        ];
        assert_eq!(be32(cs, 0x81 + 6), Some(0x4000_00BF));
        let image = decode_j2k(cs, 0).expect("decode");
        assert_eq!((image.width, image.height, image.components), (8, 8, 3));
        assert!(decode_export_original(cs).is_err());
    }

    /// Found by the second Fuzz workflow run: the main header ends with a run of
    /// 0xFF fill bytes, and the tile-part behind them claims 0x6000003C bytes.
    #[test]
    fn a_tile_part_behind_fill_bytes_does_not_panic() {
        let cs: &[u8] = &[
            0xFF, 0x4F, 0xFF, 0x51, 0x00, 0x32, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04,
            0x07, 0x01, 0x01, 0x07, 0x01, 0x01, 0x07, 0x01, 0x01, 0x07, 0x05, 0x01, 0xFF, 0x52, 0x00, 0x0C, 0x00, 0x00, 0x00, 0x02, 0x01,
            0x03, 0x04, 0x04, 0x00, 0x00, 0xFF, 0x5C, 0x00, 0x17, 0x42, 0x67, 0x38, 0x67, 0x50, 0x67, 0x50, 0x67, 0x68, 0x50, 0x05, 0x50,
            0x05, 0x50, 0x47, 0x57, 0xD3, 0x57, 0xD3, 0x57, 0x62, 0xFF, 0x64, 0x00, 0x25, 0x00, 0x01, 0x43, 0x72, 0x65, 0x61, 0x74, 0x65,
            0x64, 0x20, 0x62, 0x79, 0x20, 0x4F, 0x70, 0x65, 0x7E, 0x4A, 0x50, 0x45, 0x5D, 0x47, 0x20, 0x76, 0x65, 0x72, 0x73, 0x69, 0x6F,
            0x6E, 0x20, 0x33, 0x2E, 0x35, 0x2E, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
            0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
            0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
            0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
            0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
            0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
            0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x33, 0xFF, 0x90, 0x00, 0x0A, 0x00, 0x00, 0x60, 0x00, 0x00, 0x3C, 0x00, 0x01, 0xFF, 0x93, 0x80,
            0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x91, 0xC6, 0x00, 0x11, 0x85, 0xFE, 0x0E, 0xC6, 0xDA, 0x97,
            0x23, 0x9E, 0xA6, 0xF9, 0x99, 0x80, 0x80, 0x80, 0x78, 0x7F, 0x80, 0x80, 0x80, 0x80, 0x80, 0x57, 0x57, 0x57, 0x57, 0x57, 0x80,
            0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0xFF, 0x80, 0xFF, 0xD9,
        ];
        assert_eq!(be32(cs, 0x102 + 6), Some(0x6000_003C));
        let _ = decode_j2k(cs, 0);
        assert!(decode_export_original(cs).is_err());
    }

    /// The header fields a synthetic codestream is built from.
    #[derive(Clone)]
    struct Layout {
        /// Image area on the reference grid: x0, y0, x1, y1.
        area: (u32, u32, u32, u32),
        /// Tile grid origin and tile size.
        tile_origin: (u32, u32),
        tile: (u32, u32),
        comps: u16,
        sub: (u8, u8),
        levels: u8,
        layers: u16,
        /// xcb, ycb as written (log2 of the code-block size minus 2).
        block: (u8, u8),
        /// Precinct size byte (PPy << 4 | PPx) for every resolution.
        precinct: Option<u8>,
    }

    impl Layout {
        fn texture(w: u32, h: u32, comps: u16) -> Self {
            Layout {
                area: (0, 0, w, h),
                tile_origin: (0, 0),
                tile: (w, h),
                comps,
                sub: (1, 1),
                levels: 5,
                layers: 1,
                block: (4, 4),
                precinct: None,
            }
        }
    }

    fn segment(marker: u16, body: &[u8]) -> Vec<u8> {
        let mut s = marker.to_be_bytes().to_vec();
        s.extend_from_slice(&(body.len() as u16 + 2).to_be_bytes());
        s.extend_from_slice(body);
        s
    }

    /// COD contents: Scod, progression, layers, mct, then SPcod.
    fn cod_body(l: &Layout) -> Vec<u8> {
        let mut b = vec![u8::from(l.precinct.is_some()), 0];
        b.extend_from_slice(&l.layers.to_be_bytes());
        b.extend_from_slice(&[0, l.levels, l.block.0, l.block.1, 0, 1]);
        if let Some(p) = l.precinct {
            b.extend(std::iter::repeat_n(p, usize::from(l.levels) + 1));
        }
        b
    }

    /// SOC, SIZ, COD, QCD, then one tile-part whose header holds
    /// `tile_header` and whose data is empty, and EOC.
    fn codestream(l: &Layout, tile_header: &[u8]) -> Vec<u8> {
        let mut siz = vec![0, 0];
        for v in [
            l.area.2,
            l.area.3,
            l.area.0,
            l.area.1,
            l.tile.0,
            l.tile.1,
            l.tile_origin.0,
            l.tile_origin.1,
        ] {
            siz.extend_from_slice(&v.to_be_bytes());
        }
        siz.extend_from_slice(&l.comps.to_be_bytes());
        for _ in 0..l.comps {
            siz.extend_from_slice(&[7, l.sub.0, l.sub.1]);
        }
        let mut cs = vec![0xFF, 0x4F];
        cs.extend(segment(0xFF51, &siz));
        cs.extend(segment(0xFF52, &cod_body(l)));
        // No quantization, 2 guard bits: one exponent per band.
        let mut qcd = vec![0x40];
        qcd.extend(std::iter::repeat_n(8 << 3, 3 * usize::from(l.levels) + 1));
        cs.extend(segment(0xFF5C, &qcd));
        cs.extend_from_slice(&[0xFF, 0x90, 0x00, 0x0A, 0, 0, 0, 0, 0, 0, 0, 1]);
        cs.extend_from_slice(tile_header);
        cs.extend_from_slice(&[0xFF, 0x93, 0xFF, 0xD9]);
        cs
    }

    #[test]
    fn local_jpeg2000_import_keeps_enough_resolution_for_2k() {
        for (width, levels, expected) in [(3000, 5, 0), (8192, 5, 2), (16384, 5, 3), (16384, 1, 1)] {
            let mut layout = Layout::texture(width, width, 4);
            layout.levels = levels;
            let discard = import_discard(j2k_info(&codestream(&layout, &[])).expect("source header"));
            assert_eq!(discard, expected);
            assert!((width >> discard) >= 2048);
        }
    }

    /// Whatever the tiles, the blocks, the precincts and the layers, a header
    /// followed by nothing is a grey picture, and costs little.
    #[test]
    fn any_layout_gives_its_picture() {
        let plain = Layout::texture(1024, 1024, 4);
        let layouts = [
            plain.clone(),
            Layout::texture(640, 480, 1),
            Layout::texture(512, 512, 16),
            Layout {
                tile: (256, 128),
                layers: 7,
                block: (3, 2),
                precinct: Some(0x87),
                ..plain.clone()
            },
            Layout {
                tile: (8, 8),
                ..plain.clone()
            },
            Layout {
                block: (0, 0),
                precinct: Some(0x11),
                ..plain.clone()
            },
            Layout {
                precinct: Some(0x44),
                layers: u16::MAX,
                ..plain.clone()
            },
        ];
        for layout in layouts {
            let cs = codestream(&layout, &[]);
            for discard in [0, 2, 5] {
                let image = decode_j2k(&cs, discard).expect("decode");
                let (w, h) = (layout.area.2 >> discard, layout.area.3 >> discard);
                assert_eq!((image.width, image.height, image.discard), (w, h, discard));
                assert_eq!(usize::from(image.components), usize::from(layout.comps).min(4));
                assert!(image.data.iter().all(|&v| v == 128));
            }
            assert!(decode_export_original(&cs).is_err(), "no packet is there");
        }
    }

    /// A COD in a tile-part header replaces the main header's for its tile,
    /// also behind fill bytes, and as a COC for one component.
    #[test]
    fn a_tile_part_with_its_own_coding_style_does_not_panic() {
        let l = Layout::texture(1024, 1024, 4);
        let mut costly = l.clone();
        costly.block = (0, 0);
        costly.precinct = Some(0x11);
        let cod = segment(0xFF52, &cod_body(&costly));
        let mut hidden = vec![0xFF; 6];
        hidden.extend(&cod);
        let mut coc = vec![2, 1];
        coc.extend_from_slice(&cod_body(&costly)[5..]);
        for header in [cod, hidden, segment(0xFF53, &coc)] {
            for discard in [0, 5] {
                let cs = codestream(&l, &header);
                let image = uncaught(&cs, discard).expect("a picture");
                assert_eq!((image.width, image.height), (1024 >> discard, 1024 >> discard));
                assert!(image.data.iter().all(|&v| v == 128));
                assert_eq!(decode_j2k(&cs, discard).ok(), Some(image));
            }
        }
    }

    /// The picture is the part of the reference grid that the header gives it,
    /// each component on its own grid, and each halving rounds both edges up.
    #[test]
    fn sizes_follow_the_reference_grid() {
        let mut l = Layout::texture(64, 48, 3);
        let sides = |l: &Layout, discard| {
            let image = decode_j2k(&codestream(l, &[]), discard).expect("decode");
            (image.width, image.height)
        };
        assert_eq!([sides(&l, 0), sides(&l, 1), sides(&l, 5)], [(64, 48), (32, 24), (2, 2)]);
        l.area = (1, 1, 9, 9);
        l.tile_origin = (1, 1);
        l.tile = (8, 8);
        assert_eq!(sides(&l, 0), (8, 8));
        l.sub = (2, 2);
        // x: ceil(1/2) = 1 to ceil(9/2) = 5 -> 4; halved: ceil(5/2) - ceil(1/2) = 2.
        assert_eq!([sides(&l, 0), sides(&l, 1)], [(4, 4), (2, 2)]);
    }

    /// More tile-parts than the index of the main header says.
    #[test]
    fn tile_parts_beyond_the_tlm_are_read_in_stream_order() {
        let cs = codestream(&Layout::texture(64, 64, 3), &[]);
        let sot = cs.windows(4).position(|w| w == [0xFF, 0x90, 0x00, 0x0A]).expect("SOT");
        let hiders: [&[u8]; 7] = [
            &[],
            &[0xFF, 0x31, 0x00, 0x00], // unknown marker, length 0
            &[0xFF, 0x31, 0x00, 0x01], // unknown marker, length 1
            &[0xFF, 0x31, 0xFF, 0xFF], // unknown marker, huge length
            &[0xFF, 0x6F],             // unknown marker, nothing after it
            &[0xFF, 0x4F, 0x00, 0x00], // a second SOC
            &[0xFF, 0xD9],             // EOC
        ];
        for before in hiders {
            let mut cs = cs[..sot].to_vec();
            cs.extend_from_slice(before);
            // Ztlm 0, Stlm: 8-bit Ttlm, 16-bit Ptlm; Ttlm 0, Ptlm 14.
            cs.extend(segment(0xFF55, &[0, 0x10, 0, 0, 14]));
            for part in 0..200 {
                cs.extend_from_slice(&[0xFF, 0x90, 0x00, 0x0A, 0, 0, 0, 0, 0, 14, part, 0, 0xFF, 0x93]);
            }
            cs.extend_from_slice(&[0xFF, 0xD9]);
            assert_eq!(j2k_info(&cs).map(|info| info.width), Some(64));
            let image = uncaught(&cs, 0);
            assert!(
                image.as_ref().is_none_or(|image| image.data.iter().all(|&v| v == 128)),
                "{before:?}"
            );
            assert_eq!(decode_j2k(&cs, 0).ok(), image, "{before:?}");
        }
    }

    /// Found by fuzzing: a SIZ header claiming 2^32 - 1 on both sides
    /// overflowed the surface (a panic in the overflow-checked CI profile).
    #[test]
    fn data_size_estimate_of_the_largest_claimed_size() {
        let huge = J2kInfo {
            width: u32::MAX,
            height: u32::MAX,
            components: 4,
            levels: 5,
        };
        assert!(bytes_for_discard(&huge, 0) > bytes_for_discard(&huge, 5));
    }

    /// An unknown marker of the main header is passed two bytes at a time,
    /// never by the length it declares.
    #[test]
    fn the_main_header_is_read_behind_unknown_markers() {
        let l = Layout::texture(64, 64, 3);
        let cs = codestream(&l, &[]);
        let cod = cs.windows(2).position(|w| w == [0xFF, 0x52]).expect("COD");
        // An unknown marker (0xFF6F) whose length covers the whole COD.
        let cod_len = usize::from(be16(&cs, cod + 2).expect("Lcod")) + 2;
        let mut hidden = cs[..cod].to_vec();
        hidden.extend_from_slice(&[0xFF, 0x6F]);
        hidden.extend_from_slice(&(cod_len as u16 + 2).to_be_bytes());
        hidden.extend_from_slice(&cs[cod..]);
        let info = parse_main_header(&hidden).expect("COD found behind the unknown marker");
        assert_eq!(info.levels, 5);
        // Only the first SIZ counts.
        let siz = cs.windows(2).position(|w| w == [0xFF, 0x51]).expect("SIZ");
        let siz_len = usize::from(be16(&cs, siz + 2).expect("Lsiz")) + 2;
        let other = codestream(&Layout::texture(32, 32, 3), &[]);
        let mut twice = cs[..cod].to_vec();
        twice.extend_from_slice(&other[siz..siz + siz_len]);
        twice.extend_from_slice(&cs[cod..]);
        assert_eq!((parse_main_header(&twice).expect("info").width), 64);
    }

    /// The thread's decoder serves texture after texture, a refused one and a
    /// prefix among them, each decoded as a new one decodes it.
    #[test]
    fn the_decoder_of_a_thread_serves_texture_after_texture() {
        let a = encode(64, 48, 3, pattern);
        let b = encode(32, 32, 4, |x, y, c| (x * 5 + y * 3 + c * 70) as u8);
        let broken = b"\xff\x4f\xff\x51 definitely not a codestream".to_vec();
        let half = a[..a.len() / 2].to_vec();
        for data in [&a, &b, &broken, &half, &a, &b, &half, &b] {
            let warm = decode_j2k(data, 0);
            let data = data.clone();
            let fresh = std::thread::spawn(move || decode_j2k(&data, 0)).join().expect("decode thread");
            match (warm, fresh) {
                (Ok(w), Ok(f)) => assert_eq!(w, f),
                (Err(_), Err(_)) => {}
                (w, f) => panic!("warm {:?} against fresh {:?}", w.map(|i| i.width), f.map(|i| i.width)),
            }
        }
    }
}
