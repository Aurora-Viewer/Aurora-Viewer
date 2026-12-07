//! Enhanced water's foam texture: "Foam 003" from ambientCG (CC0;
//! assets/water/README.md), a lace of sea foam and its thickness, uploaded
//! as a bindless texture with its mips; its slot goes to the water's
//! shaders (`RainLook::water_foam`, common.wgsl `water_foam_lace`), which
//! show as much of it as there is foam: thick foam fills its cells, thin
//! foam leaves its strands.
//!
//! Made at the first frame with enhanced water on (app.rs), not at start:
//! with it off nothing draws the foam. Its 1024 by 1024 image and mip chain
//! are decoded on a worker, so the main thread only sends them; the surface
//! keeps its drawn foam pattern for the frame or two that takes
//! (`water_foam_textured`). Like the snow's detail (snow_detail.rs), the
//! chain stays in memory to be sent again when the staging refuses it, and
//! a GPU loss makes the texture again on the new renderer: the lost
//! renderer's slot number goes to another texture, which the foam then drew.

use aurora_render::{MipLevel, Renderer};

const PNG: &[u8] = include_bytes!("../../../../assets/water/foam-lace-height.png");

type Levels = Vec<image::RgbaImage>;

#[derive(Default)]
pub struct WaterFoam {
    slot: Option<u32>,
    /// The decoded mip chain, once the worker sent it.
    levels: Option<Levels>,
    /// The worker decoding it (crossbeam's receiver: the scene is shared
    /// with the frame's workers, std's is not `Sync`).
    decoding: Option<crossbeam_channel::Receiver<Option<Levels>>>,
    /// The image could not be decoded, or no slot was given: not tried again
    /// (a GPU loss tries the slot again).
    failed: bool,
}

impl WaterFoam {
    /// The texture's slot: none until the worker has decoded the image (the
    /// first call starts it), or when it could not be made.
    pub fn slot(&mut self, renderer: &mut Renderer) -> Option<u32> {
        if self.slot.is_some() || self.failed {
            return self.slot;
        }
        if self.levels.is_none() {
            let Some(decoding) = &self.decoding else {
                let (send, receive) = crossbeam_channel::bounded(1);
                rayon::spawn(move || {
                    // (the receiver is gone only with the scene)
                    let _ = send.send(levels());
                });
                self.decoding = Some(receive);
                return None;
            };
            match decoding.try_recv() {
                Err(crossbeam_channel::TryRecvError::Empty) => return None,
                Ok(Some(levels)) => self.levels = Some(levels),
                Ok(None) | Err(crossbeam_channel::TryRecvError::Disconnected) => self.failed = true,
            }
            self.decoding = None;
        }
        let levels = self.levels.as_ref()?;
        self.slot = renderer.create_texture(&mip_levels(levels));
        if self.slot.is_none() {
            log::warn!("water foam texture: no slot");
            self.failed = true;
        }
        self.slot
    }

    /// The GPU device is lost (`Scene::forget_gpu`): the slot was the lost
    /// renderer's. Made again on the new one at the next `slot`, from the
    /// chain kept.
    pub fn forget_gpu(&mut self) {
        self.slot = None;
        self.failed &= self.levels.is_none();
    }

    /// The renderer could not stage the texels of these slots: the foam's
    /// is sent again if it is one of them, and leaves `lost`; refused again
    /// by video memory, it goes to `refused`, to be sent again after a
    /// longer wait (app/lost_textures.rs).
    pub fn texture_lost(&mut self, lost: &mut Vec<u32>, renderer: &mut Renderer, refused: &mut Vec<u32>) {
        let (Some(slot), Some(levels)) = (self.slot, &self.levels) else {
            return;
        };
        if lost.contains(&slot) {
            if !renderer.replace_texture(slot, &mip_levels(levels)) {
                refused.push(slot);
            }
            lost.retain(|s| *s != slot);
        }
    }
}

/// The image's mip chain, down to 1 texel wide (grey and alpha: the lace in
/// r, g and b, its thickness in a).
fn levels() -> Option<Levels> {
    let image = match image::load_from_memory_with_format(PNG, image::ImageFormat::Png) {
        Ok(i) => i.to_rgba8(),
        Err(e) => {
            log::warn!("water foam texture: {e}");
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

#[cfg(test)]
mod tests {
    #[test]
    fn the_foam_is_a_square_grey_and_alpha_png() {
        let image = image::load_from_memory_with_format(super::PNG, image::ImageFormat::Png).expect("decodes");
        assert_eq!((image.width(), image.height()), (1024, 1024));
        assert_eq!(image.color(), image::ColorType::La8);
    }

    #[test]
    fn its_mip_chain_goes_down_to_one_texel() {
        let levels = super::levels().expect("decodes");
        assert_eq!(levels.len(), 11);
        assert_eq!((levels[10].width(), levels[10].height()), (1, 1));
    }

    #[test]
    fn a_gpu_loss_forgets_the_slot_and_keeps_the_chain() {
        let mut foam = super::WaterFoam {
            slot: Some(7),
            levels: Some(vec![image::RgbaImage::new(1, 1)]),
            decoding: None,
            failed: false,
        };
        foam.forget_gpu();
        assert_eq!(foam.slot, None);
        assert!(foam.levels.is_some() && !foam.failed);
        // (a slot refused before is tried again on the new renderer)
        foam.failed = true;
        foam.forget_gpu();
        assert!(!foam.failed);
        // (an image that could not be decoded is not)
        let mut broken = super::WaterFoam {
            failed: true,
            ..Default::default()
        };
        broken.forget_gpu();
        assert!(broken.failed);
    }
}
