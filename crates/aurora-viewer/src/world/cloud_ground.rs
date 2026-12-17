//! The ground under the volumetric clouds (clouds.wgsl
//! `ground_at`): a coarse map of land and sea and the land's height around
//! the camera, from what the viewer holds already: the regions it is
//! connected to, and far terrain's (the world map's regions within its
//! reach, the heights of those visited). Standard data only, drawn on this
//! viewer alone; a place nothing is known of leaves the clouds as they are.

use crate::far_terrain::RegionHeights;
use std::sync::Arc;

/// The map's side (km) and texels along it (the renderer's texture).
pub const KM: f32 = 48.0;
pub const PX: u32 = aurora_render::CLOUD_GROUND_PX;
/// How often it is made again (s), for the heights that come.
pub const EVERY_S: f32 = 2.0;

/// What is known of a place.
pub enum Known {
    Sea,
    Unknown,
    /// A region's land kept by far terrain.
    Land(Arc<RegionHeights>),
}

/// One point: open sea, unknown, or the land's height and the water's (m).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sample {
    Sea,
    Unknown,
    Ground { height: f32, water: f32 },
}

/// A new revision of the map (`CloudGround::revision`), never the same twice
/// in a run: the renderer writes the texture when it changes.
pub fn next_revision() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The texel size (m).
pub fn texel_m() -> f64 {
    f64::from(KM) * 1000.0 / f64::from(PX)
}

/// The map's centre for a camera at `camera_m` (metres on the grid): on the
/// texel grid, so that the texels sample the same places from one map to
/// the next; the `last` one while the camera is within three quarters of a
/// texel of it (a camera on a texel's edge made it anew each frame).
pub fn centre_for(camera_m: [f64; 2], last: Option<[f64; 2]>) -> [f64; 2] {
    let t = texel_m();
    if let Some(last) = last
        && (0..2).all(|i| (camera_m[i] - last[i]).abs() < 0.75 * t)
    {
        return last;
    }
    camera_m.map(|v| (v / t).round() * t)
}

/// The map around `centre_m`, each texel from 3 x 3 points of `at` (metres
/// on the grid), its rows made in parallel (some 37,000 points: about 1 ms
/// on one thread).
pub fn build(centre_m: [f64; 2], revision: u64, at: impl Fn(f64, f64) -> Sample + Sync) -> aurora_render::CloudGround {
    use rayon::prelude::*;
    let t = texel_m();
    let half = f64::from(PX) * 0.5;
    let row = |j: u32| {
        let mut texels = Vec::with_capacity((PX * 4) as usize);
        for i in 0..PX {
            let x0 = centre_m[0] + (f64::from(i) - half) * t;
            let y0 = centre_m[1] + (f64::from(j) - half) * t;
            let (mut known, mut land, mut height) = (0u32, 0u32, 0.0f32);
            for sj in 0..3 {
                for si in 0..3 {
                    let x = x0 + (f64::from(si) + 0.5) / 3.0 * t;
                    let y = y0 + (f64::from(sj) + 0.5) / 3.0 * t;
                    match at(x, y) {
                        Sample::Unknown => {}
                        Sample::Sea => known += 1,
                        Sample::Ground { height: h, water } => {
                            known += 1;
                            if h > water {
                                land += 1;
                                height += h - water;
                            }
                        }
                    }
                }
            }
            let share = |n: u32, of: u32| if of == 0 { 0.0 } else { n as f32 / of as f32 };
            let over = if land == 0 { 0.0 } else { height / land as f32 };
            texels.extend_from_slice(&[
                (share(land, known) * 255.0).round() as u8,
                ((over / 1000.0).clamp(0.0, 1.0) * 255.0).round() as u8,
                (share(known, 9) * 255.0).round() as u8,
                255,
            ]);
        }
        texels
    };
    let texels = (0..PX).into_par_iter().flat_map_iter(row).collect();
    aurora_render::CloudGround {
        centre_m,
        px: PX,
        km: KM,
        revision,
        texels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn land_sea_and_unknown_texels() {
        let centre = centre_for([10_000.0, 10_000.0], None);
        // land (60 m over water 20 m) east of the centre, sea west, nothing
        // known south of it
        let g = build(centre, 1, |x, y| {
            if y < centre[1] - 6000.0 {
                Sample::Unknown
            } else if x > centre[0] {
                Sample::Ground { height: 80.0, water: 20.0 }
            } else {
                Sample::Sea
            }
        });
        assert_eq!(g.texels.len(), (PX * PX * 4) as usize);
        let texel = |i: u32, j: u32| {
            let k = ((j * PX + i) * 4) as usize;
            [g.texels[k], g.texels[k + 1], g.texels[k + 2]]
        };
        let east = texel(PX - 4, PX / 2);
        assert_eq!(east[0], 255, "land");
        assert_eq!(east[1], (60.0f32 / 1000.0 * 255.0).round() as u8);
        assert_eq!(east[2], 255, "known");
        assert_eq!(texel(4, PX / 2), [0, 0, 255], "sea");
        assert_eq!(texel(4, 2)[2], 0, "unknown");
    }

    #[test]
    fn the_centre_sits_on_the_texel_grid() {
        let t = texel_m();
        let c = centre_for([1234.5, 98_765.4], None);
        for v in c {
            assert!((v / t - (v / t).round()).abs() < 1e-9);
        }
        // kept while the camera stays near it, across a texel's edge
        let near = [c[0] + 0.6 * t, c[1] - 0.6 * t];
        assert_eq!(centre_for(near, Some(c)), c);
        assert_ne!(centre_for([c[0] + 0.8 * t, c[1]], Some(c)), c);
    }
}
