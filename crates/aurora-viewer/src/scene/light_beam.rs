//! The image a studio spot or softbox projects (`snapshot::placed_lights`): a
//! white disc with a soft edge. A projector lights the square of its frustum,
//! so the plain white texture would give a square beam.
//!
//! Drawn here at the first of them, not at start; made again on a new
//! renderer after a GPU loss, like the water's foam (water_foam.rs).

use aurora_render::{MipLevel, Renderer};

/// Its side (texels): the edge is soft, a small image is enough.
const SIDE: u32 = 256;
/// Where the edge starts to fade and where it is dark, from the middle (0)
/// to the side of the image (1). Dark a little before the side: the
/// frustum's own edge is never seen.
const FADE: (f32, f32) = (0.6, 0.97);

#[derive(Default)]
pub struct LightBeam {
    slot: Option<u32>,
    /// No slot was given: not tried again (a GPU loss tries again).
    failed: bool,
}

impl LightBeam {
    /// The image's slot, made at the first call; the plain white texture's
    /// (a square beam) when it cannot be.
    pub fn slot(&mut self, renderer: &mut Renderer) -> u32 {
        if self.slot.is_none() && !self.failed {
            let image = image();
            self.slot = renderer.create_texture(&[level(&image)]);
            if self.slot.is_none() {
                log::warn!("studio lights: no slot for the beam's image, the spots are square");
                self.failed = true;
            }
        }
        self.slot.unwrap_or(aurora_render::textures::WHITE)
    }

    /// The GPU device is lost (`Scene::forget_gpu`): the slot was the lost
    /// renderer's.
    pub fn forget_gpu(&mut self) {
        *self = Self::default();
    }

    /// Its texels could not be staged (`Scene::send_lost_textures`): sent
    /// again.
    pub fn texture_lost(&mut self, lost: &mut Vec<u32>, renderer: &mut Renderer, refused: &mut Vec<u32>) {
        let Some(slot) = self.slot.filter(|s| lost.contains(s)) else {
            return;
        };
        if !renderer.replace_texture(slot, &[level(&image())]) {
            refused.push(slot);
        }
        lost.retain(|s| *s != slot);
    }
}

fn level(image: &image::RgbaImage) -> MipLevel<'_> {
    MipLevel {
        width: image.width(),
        height: image.height(),
        data: image.as_raw(),
    }
}

/// How much of the light goes through at `r` from the middle (1: the side).
fn through(r: f32) -> f32 {
    let t = ((r - FADE.0) / (FADE.1 - FADE.0)).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// The disc, in sRGB as the projectors read it (common.wgsl
/// `projector_sample`), opaque.
fn image() -> image::RgbaImage {
    let half = SIDE as f32 * 0.5;
    image::RgbaImage::from_fn(SIDE, SIDE, |x, y| {
        let (dx, dy) = (x as f32 + 0.5 - half, y as f32 + 0.5 - half);
        let v = egui::ecolor::gamma_u8_from_linear_f32(through(dx.hypot(dy) / half));
        image::Rgba([v, v, v, 255])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_beam_is_a_round_disc_dark_at_its_border() {
        let beam = image();
        let at = |x: u32, y: u32| beam.get_pixel(x, y).0[0];
        let (middle, last) = (SIDE / 2, SIDE - 1);
        assert_eq!(at(middle, middle), 255);
        for i in 0..SIDE {
            for (x, y) in [(i, 0), (i, last), (0, i), (last, i)] {
                assert_eq!(at(x, y), 0, "{x},{y}");
            }
        }
        // round: the same at the same distance, whatever the direction
        // (3-4-5 triangles, from the middle of a texel's corner)
        for r in [10, 20] {
            let straight = at(middle + r * 5, middle);
            let aslant = at(middle + r * 3, middle + r * 4);
            assert!(straight.abs_diff(aslant) <= 4, "{r}: {straight} {aslant}");
        }
        // and never brighter outwards
        let row: Vec<u8> = (middle..SIDE).map(|x| at(x, middle)).collect();
        assert!(row.windows(2).all(|w| w[0] >= w[1]));
    }

    #[test]
    fn a_gpu_loss_forgets_the_slot_and_a_failure() {
        let mut beam = LightBeam {
            slot: Some(7),
            failed: true,
        };
        beam.forget_gpu();
        assert!(beam.slot.is_none() && !beam.failed);
    }
}
