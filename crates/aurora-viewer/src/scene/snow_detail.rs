//! Aurora Weather: the detail of the snow lying on the ground ("Snow 004",
//! ambientCG, CC0; assets/snow/README.md): a normal and height map, and a
//! colour and roughness map, uploaded once as bindless textures with their
//! mips, their slots given to the wet ground pass (`RainLook::snow_detail`:
//! the first, plus the second times 4096).

use aurora_render::{MipLevel, Renderer};

const PNG: &[u8] = include_bytes!("../../../../assets/snow/snow-normal-height.png");
const COLOR_PNG: &[u8] = include_bytes!("../../../../assets/snow/snow-color-roughness.png");
/// The broken snow round footprints ("Rough Snow Surface", 3DTexel, CC0).
const ROUGH_PNG: &[u8] = include_bytes!("../../../../assets/snow/snow-rough-normal-height.png");
/// The slots' packing in `RainLook::snow_detail` (env.wgsl `snow_detail_slot`).
const PACK: u32 = 4096;

/// The textures' slots, made on first use (None if they could not be).
#[derive(Default)]
pub struct SnowDetail {
    slot: Option<u32>,
    rough: Option<u32>,
    tried: bool,
    /// The slots made, packed or not, with their mip chain: sent again
    /// as it is when the staging refuses it, not decoded again on the main
    /// thread (three 512 by 512 images, 1.4 MB each with their mips).
    made: Vec<(u32, Vec<image::RgbaImage>)>,
}

impl SnowDetail {
    /// The normal and height map's slot, plus the colour and roughness
    /// map's times 4096 (none of the second when it could not be made, or
    /// a slot is past the packing).
    pub fn slot(&mut self, renderer: &mut Renderer) -> Option<u32> {
        if !self.tried {
            self.tried = true;
            let detail_made = upload(renderer, PNG, "snow detail texture");
            let color_made = upload(renderer, COLOR_PNG, "snow colour texture");
            let (detail, color) = (detail_made.as_ref().map(|m| m.0), color_made.as_ref().map(|m| m.0));
            let rough_made = upload(renderer, ROUGH_PNG, "rough snow texture");
            self.rough = rough_made.as_ref().map(|m| m.0);
            self.made = detail_made.into_iter().chain(color_made).chain(rough_made).collect();
            self.slot = detail.map(|d| match color {
                Some(c) if d < PACK && c < PACK => d + c * PACK,
                _ => d,
            });
        }
        self.slot
    }

    /// The rough snow's slot, once `slot` has made it.
    pub fn rough(&self) -> Option<u32> {
        self.rough
    }

    /// The GPU device is lost (`Scene::forget_gpu`): the slots were the lost
    /// renderer's, and the new one gives those numbers to other textures,
    /// which the snow then drew as its colour and lumps (a tester's deep
    /// snow showed an avatar's skin). Made again on the new renderer at the
    /// next `slot` (the images decoded again: a few milliseconds, once, in a
    /// recovery that takes hundreds).
    pub fn forget_gpu(&mut self) {
        *self = Self::default();
    }

    /// The renderer could not stage the texels of these slots: each of
    /// those that is is sent again into its slot (a lost first upload left it
    /// the loading placeholder, so a layer is taken again, which video
    /// memory may refuse too); they leave `lost`. One refused again keeps
    /// its texels and goes to `refused`, to be sent again after a longer
    /// wait (app/lost_textures.rs): its slot shows the placeholder until
    /// then.
    pub fn texture_lost(&mut self, lost: &mut Vec<u32>, renderer: &mut Renderer, refused: &mut Vec<u32>) {
        for (s, levels) in &self.made {
            if lost.contains(s) && !renderer.replace_texture(*s, &mip_levels(levels)) {
                refused.push(*s);
            }
        }
        lost.retain(|s| !self.made.iter().any(|(m, ..)| m == s));
    }
}

/// The image's mip chain, down to 1 texel wide.
fn levels(png: &[u8], what: &str) -> Option<Vec<image::RgbaImage>> {
    let image = match image::load_from_memory_with_format(png, image::ImageFormat::Png) {
        Ok(i) => i.to_rgba8(),
        Err(e) => {
            log::warn!("{what}: {e}");
            return None;
        }
    };
    let mut levels = vec![image];
    while levels.last().is_some_and(|l| l.width() > 1) {
        let last = levels.last().expect("a level");
        let next = image::imageops::resize(
            last,
            (last.width() / 2).max(1),
            (last.height() / 2).max(1),
            image::imageops::FilterType::Triangle,
        );
        levels.push(next);
    }
    Some(levels)
}

fn mip_levels(levels: &[image::RgbaImage]) -> Vec<MipLevel<'_>> {
    levels
        .iter()
        .map(|l| MipLevel {
            width: l.width(),
            height: l.height(),
            data: l.as_raw(),
        })
        .collect()
}

/// The image decoded and made a texture: its slot, and its mip chain.
fn upload(renderer: &mut Renderer, png: &[u8], what: &str) -> Option<(u32, Vec<image::RgbaImage>)> {
    let levels = levels(png, what)?;
    let slot = renderer.create_texture(&mip_levels(&levels));
    if slot.is_none() {
        log::warn!("{what}: no slot");
    }
    Some((slot?, levels))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_snow_detail_is_a_square_rgba_png() {
        for png in [super::PNG, super::COLOR_PNG, super::ROUGH_PNG] {
            let image = image::load_from_memory_with_format(png, image::ImageFormat::Png).expect("decodes");
            assert_eq!((image.width(), image.height()), (512, 512));
            assert_eq!(image.color(), image::ColorType::Rgba8);
        }
    }

    #[test]
    fn a_gpu_loss_forgets_the_lost_renderers_slots() {
        let mut detail = super::SnowDetail {
            slot: Some(7 + 9 * super::PACK),
            rough: Some(11),
            tried: true,
            made: vec![(7, Vec::new()), (9, Vec::new()), (11, Vec::new())],
        };
        detail.forget_gpu();
        // nothing of the lost renderer is drawn or sent again, and the next
        // `slot` uploads the textures to the new one
        assert_eq!(detail.slot, None);
        assert_eq!(detail.rough(), None);
        assert!(!detail.tried);
        assert!(detail.made.is_empty());
    }
}
