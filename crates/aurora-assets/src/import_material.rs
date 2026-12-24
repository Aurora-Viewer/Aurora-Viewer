// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lltinygltfhelper.cpp, newview/lltinygltfhelper.h
//     Copyright (C) 2022, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLTinyGLTFHelper::initFetchedTextures: RGB technical maps and occlusion
//! packed into ORM red (Firestorm indra/newview, originally LGPL 2.1); and,
//! for materials made from loose image files, separate maps packed into ORM
//! and DirectX normals turned to OpenGL (Aurora additions).

use crate::{AssetError, DecodedImage};

pub fn rgb(image: &DecodedImage) -> Result<DecodedImage, AssetError> {
    crate::import_texture::validate(image)?;
    if image.components == 3 {
        return Ok(image.clone());
    }
    let mut data = Vec::with_capacity(image.width as usize * image.height as usize * 3);
    for pixel in image.data.as_chunks::<4>().0 {
        data.extend_from_slice(&pixel[..3]);
    }
    Ok(DecodedImage {
        data,
        components: 3,
        width: image.width,
        height: image.height,
        discard: image.discard,
    })
}

/// A supplied occlusion map is resampled to ORM dimensions. A missing
/// occlusion input with `has_occlusion` retains an already packed red channel.
pub fn orm(mr: Option<&DecodedImage>, occlusion: Option<&DecodedImage>, has_occlusion: bool) -> Result<Option<DecodedImage>, AssetError> {
    let Some(source) = mr.or(occlusion) else { return Ok(None) };
    let mut result = if mr.is_some() {
        rgb(source)?
    } else {
        crate::import_texture::validate(source)?;
        DecodedImage {
            width: source.width,
            height: source.height,
            components: 3,
            data: vec![255; source.width as usize * source.height as usize * 3],
            discard: 0,
        }
    };
    if let Some(occlusion) = occlusion {
        let occlusion = rgb(occlusion)?;
        let data = if (occlusion.width, occlusion.height) == (result.width, result.height) {
            occlusion.data
        } else {
            let image = image::RgbImage::from_raw(occlusion.width, occlusion.height, occlusion.data)
                .ok_or_else(|| AssetError::invalid("occlusion image dimensions"))?;
            image::imageops::resize(&image, result.width, result.height, image::imageops::FilterType::Triangle).into_raw()
        };
        for (pixel, occlusion) in result.data.as_chunks_mut::<3>().0.iter_mut().zip(data.as_chunks::<3>().0) {
            pixel[0] = occlusion[0];
        }
    } else if !has_occlusion {
        for pixel in result.data.as_chunks_mut::<3>().0 {
            pixel[0] = 255;
        }
    }
    Ok(Some(result))
}

/// Separate occlusion, roughness and metallic maps packed into one ORM map
/// (red occlusion, green roughness, blue metallic), the layout glTF and Second
/// Life read. Each map gives its first channel; a missing one is white for
/// occlusion and roughness and black for metallic, so a material without a
/// metallic map stays non-metal. Maps of another size are resampled to the
/// first one's. An Aurora addition for materials built from loose image files.
pub fn pack(
    occlusion: Option<&DecodedImage>,
    roughness: Option<&DecodedImage>,
    metallic: Option<&DecodedImage>,
) -> Result<Option<DecodedImage>, AssetError> {
    let Some(first) = roughness.or(metallic).or(occlusion) else {
        return Ok(None);
    };
    // a single-channel map is fine here: only its first channel is read
    let validate = |image: &DecodedImage| {
        let expected = image.width as usize * image.height as usize * usize::from(image.components);
        if !(1..=4).contains(&image.components) || image.data.len() != expected || expected == 0 {
            return Err(AssetError::invalid("map channels or pixels"));
        }
        Ok(())
    };
    validate(first)?;
    let (width, height) = (first.width, first.height);
    let channel = |image: Option<&DecodedImage>, missing: u8| -> Result<Vec<u8>, AssetError> {
        let Some(image) = image else {
            return Ok(vec![missing; width as usize * height as usize]);
        };
        validate(image)?;
        let step = usize::from(image.components);
        let grey: Vec<u8> = image.data.iter().step_by(step).copied().collect();
        if (image.width, image.height) == (width, height) {
            return Ok(grey);
        }
        let source =
            image::GrayImage::from_raw(image.width, image.height, grey).ok_or_else(|| AssetError::invalid("map image dimensions"))?;
        Ok(image::imageops::resize(&source, width, height, image::imageops::FilterType::Triangle).into_raw())
    };
    let (red, green, blue) = (channel(occlusion, 255)?, channel(roughness, 255)?, channel(metallic, 0)?);
    let mut data = Vec::with_capacity(red.len() * 3);
    for ((r, g), b) in red.iter().zip(&green).zip(&blue) {
        data.extend_from_slice(&[*r, *g, *b]);
    }
    Ok(Some(DecodedImage {
        width,
        height,
        components: 3,
        data,
        discard: 0,
    }))
}

/// A DirectX normal map turned into the OpenGL convention glTF uses: its
/// green channel inverted.
pub fn flip_green(image: &DecodedImage) -> Result<DecodedImage, AssetError> {
    let mut result = rgb(image)?;
    for pixel in result.data.as_chunks_mut::<3>().0 {
        pixel[1] = 255 - pixel[1];
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pixel(values: &[u8]) -> DecodedImage {
        DecodedImage {
            width: 1,
            height: 1,
            components: values.len() as u8,
            data: values.to_vec(),
            discard: 0,
        }
    }
    #[test]
    fn packs_occlusion_preserves_roughness_metal_and_removes_alpha() {
        let mr = pixel(&[8, 100, 220, 10]);
        let occlusion = pixel(&[64, 30, 20]);
        assert_eq!(
            orm(Some(&mr), Some(&occlusion), true).expect("pack").expect("map").data,
            [64, 100, 220]
        );
        assert_eq!(orm(Some(&mr), None, false).expect("pack").expect("map").data, [255, 100, 220]);
        assert_eq!(orm(Some(&mr), None, true).expect("pack").expect("map").data, [8, 100, 220]);
        assert_eq!(orm(None, Some(&occlusion), true).expect("pack").expect("map").data, [64, 255, 255]);
        assert_eq!(rgb(&mr).expect("RGB").components, 3);
    }
    #[test]
    fn packs_separate_maps_into_orm_with_non_metal_defaults() {
        let roughness = pixel(&[90, 90, 90]);
        let metallic = pixel(&[200]);
        let occlusion = pixel(&[40, 40, 40, 255]);
        let packed = |o, r, m| pack(o, r, m).expect("pack").expect("map").data;
        assert_eq!(packed(Some(&occlusion), Some(&roughness), Some(&metallic)), [40, 90, 200]);
        assert_eq!(packed(None, Some(&roughness), None), [255, 90, 0], "no metallic map: not metal");
        assert_eq!(packed(Some(&occlusion), None, None), [40, 255, 0]);
        assert!(pack(None, None, None).expect("nothing").is_none());
    }
    #[test]
    fn resamples_maps_to_the_first_size() {
        let roughness = DecodedImage {
            width: 2,
            height: 2,
            components: 1,
            data: vec![10, 20, 30, 40],
            discard: 0,
        };
        let metallic = pixel(&[255]);
        let packed = pack(None, Some(&roughness), Some(&metallic)).expect("pack").expect("map");
        assert_eq!((packed.width, packed.height), (2, 2));
        assert!(packed.data.as_chunks::<3>().0.iter().all(|p| p[2] == 255));
    }
    #[test]
    fn flips_the_green_of_a_directx_normal() {
        assert_eq!(flip_green(&pixel(&[128, 30, 255, 255])).expect("flip").data, [128, 225, 255]);
    }
}
