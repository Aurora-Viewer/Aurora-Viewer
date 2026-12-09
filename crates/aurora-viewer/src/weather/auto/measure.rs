//! Measuring a region's climate for the auto weather from what the viewer
//! already has of it to draw it: the heightmap and the water height, the
//! ground's four layers and the heights where each takes over (the
//! RegionHandshake's, blended as the Second Life viewer blends them:
//! `world::terrain::Composition::value`), the mean colour of each layer's
//! texture (`TextureStreamer::colour_of`), and the particles the region's
//! objects emit. `climate.rs` scores them.

use super::climate::{self, Climate, Falling, GroundLook, GroundSample, ParticleLook};
use crate::world::terrain::{Composition, Heightmap};
use aurora_prim::particles as ps;

/// Samples per side of a region.
const SIDE: u32 = 32;

/// The ground's part of a region's climate (`looks`: each layer's, None
/// while its texture is not measured), None until most of the land has
/// come (nine patches in ten).
pub fn ground(hm: &Heightmap, comp: &Composition, water: f32, looks: [Option<GroundLook>; 4]) -> Option<Climate> {
    let received = hm.patch_received.iter().filter(|r| **r).count();
    if hm.patch_received.is_empty() || received * 10 < hm.patch_received.len() * 9 {
        return None;
    }
    let mut samples = Vec::with_capacity((SIDE * SIDE) as usize);
    for j in 0..SIDE {
        for i in 0..SIDE {
            let x = (i as f32 + 0.5) / SIDE as f32 * hm.size_x as f32;
            let y = (j as f32 + 0.5) / SIDE as f32 * hm.size_y as f32;
            let h = hm.sample(x, y);
            let v = comp.value(hm, x, y, h);
            samples.push(GroundSample {
                above_water: h - water,
                layers: layer_weights(v),
            });
        }
    }
    // where the top layer takes over at the region's middle (the
    // composition's value at 2.5: the bilinear corners' mean, the noise's
    // mean left out)
    let start = comp.start_height.iter().sum::<f32>() / 4.0;
    let range = comp.height_range.iter().sum::<f32>() / 4.0;
    let top_from = start + range * 2.5 / 4.0 - water;
    Some(climate::ground_climate(&samples, looks, Some(top_from)))
}

/// The weight of each ground layer at a composition value (0..3): the two
/// layers either side of it.
fn layer_weights(v: f32) -> [f32; 4] {
    let v = if v.is_finite() { v.clamp(0.0, 3.0) } else { 0.0 };
    let low = (v.floor() as usize).min(3);
    let f = v - low as f32;
    let mut w = [0.0; 4];
    w[low] += 1.0 - f;
    if low < 3 {
        w[low + 1] += f;
    }
    w
}

/// A ground layer's look from its texture's mean colour (sRGB) and the
/// factor its material multiplies it by (linear; white for a texture
/// layer).
pub fn layer_look(texture_srgb: Option<[f32; 3]>, factor: [f32; 3]) -> GroundLook {
    let to_linear = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    let to_srgb = |c: f32| {
        if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        }
    };
    let base = texture_srgb.unwrap_or([1.0; 3]);
    let rgb = std::array::from_fn(|i| to_srgb((to_linear(base[i]) * factor[i]).clamp(0.0, 1.0)));
    climate::ground_look(rgb)
}

/// A particle system as `climate::particle_falling` reads it.
pub fn particle_look(d: &ps::PartSysData) -> ParticleLook {
    let size = [
        d.part.start_scale.x.max(d.part.end_scale.x),
        d.part.start_scale.y.max(d.part.end_scale.y),
    ];
    ParticleLook {
        colour: d.part.start_color,
        size,
        life: d.part.max_age,
        fall: -d.part_accel.z,
        per_second: f32::from(d.burst_part_count) / d.burst_rate.max(ps::MIN_BURST_RATE),
        streaks: d.part.flags & ps::LL_PART_FOLLOW_VELOCITY_MASK != 0,
    }
}

/// What a particle system makes fall, if anything.
pub fn particle_falling(d: &ps::PartSysData) -> Option<Falling> {
    climate::particle_falling(&particle_look(d))
}

/// The particles' part of a climate: how sure it is that the place's own
/// particles make snow, or rain, fall around the avatar (one source near
/// is a good sign, two are certain).
pub fn particles_score(snow_sources: u32, rain_sources: u32) -> (f32, f32) {
    let score = |n: u32| (n as f32 * 0.6).min(1.0);
    (score(snow_sources), score(rain_sources))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layers_either_side_share_the_weight() {
        assert_eq!(layer_weights(0.0), [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(layer_weights(1.25), [0.0, 0.75, 0.25, 0.0]);
        assert_eq!(layer_weights(3.0), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(layer_weights(f32::NAN), [1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_material_factor_tints_its_texture() {
        // a white texture under a sand-coloured factor is sand
        let sand = layer_look(Some([1.0; 3]), [0.64, 0.46, 0.2]);
        assert!(sand.sand > 0.5, "{sand:?}");
        // a white factor leaves a snow texture snow
        assert!(layer_look(Some([0.92, 0.93, 0.96]), [1.0; 3]).snow > 0.9);
        // no texture: the factor alone
        assert!(layer_look(None, [0.85, 0.87, 0.9]).snow > 0.8);
    }

    #[test]
    fn a_whole_region_under_snow() {
        let mut hm = Heightmap::new(256, 256);
        hm.heights.iter_mut().for_each(|h| *h = 30.0);
        hm.patch_received.iter_mut().for_each(|r| *r = true);
        let comp = Composition {
            start_height: [0.0; 4],
            height_range: [60.0; 4],
            origin_x: 256_000.0,
            origin_y: 256_000.0,
        };
        let snow = Some(GroundLook { snow: 1.0, sand: 0.0 });
        let c = ground(&hm, &comp, 20.0, [snow; 4]).expect("measured");
        assert!(c.snowy > 0.9 && c.coast < 0.1 && (c.altitude_m - 10.0).abs() < 0.5, "{c:?}");
        // half its land not come yet: not measured
        hm.patch_received.iter_mut().step_by(2).for_each(|r| *r = false);
        assert!(ground(&hm, &comp, 20.0, [snow; 4]).is_none());
    }
}
