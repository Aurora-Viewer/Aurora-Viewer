// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llmeshrepository.cpp
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llfloatermodelpreview.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llvovolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Why a mesh costs the land impact it does: the three weights Second Life
//! returns with its price (download, physics, server; the heaviest is the
//! land impact), and where the download weight comes from, level by level.
//!
//! The weights are the server's own figures, as LLFloaterModelPreview
//! shows them (`model_streaming_cost`, `physics_cost`, `simulation_cost`,
//! `resource_cost`). The level shares are the viewer's estimate, made with
//! the rule the download weight follows: LLMeshCostData::init and
//! getRadiusWeightedTris (indra/newview/llmeshrepository.cpp, originally
//! LGPL 2.1). Each level's bytes give its estimated triangles, and each level
//! counts for the share of the region's area from which it is the one seen.

use aurora_llsd::Llsd;

/// The three weights of a calculated mesh and its land impact.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weights {
    pub download: f64,
    pub physics: f64,
    pub server: f64,
    /// `resource_cost`: what a parcel counts, before rounding.
    pub land_impact: f64,
}

/// The weight that sets the land impact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sets {
    Download,
    Physics,
    Server,
}

impl Weights {
    /// The weights of a price answer, or `None` when one is missing.
    pub fn from_quote(data: &Llsd) -> Option<Self> {
        // the network layer keeps only finite, non-negative numbers
        let number = |key: &str| {
            (!data[key].is_undef())
                .then(|| data[key].as_f64())
                .filter(|value| value.is_finite() && *value >= 0.0)
        };
        let download = number("model_streaming_cost")?;
        let physics = number("physics_cost")?;
        let server = number("simulation_cost")?;
        let land_impact = number("resource_cost").unwrap_or(download.max(physics).max(server));
        Some(Self {
            download,
            physics,
            server,
            land_impact,
        })
    }
    /// The heaviest of the three; a tie goes to download, then physics, as
    /// they are the ones a setting can lighten.
    pub fn sets(&self) -> Sets {
        if self.download >= self.physics && self.download >= self.server {
            Sets::Download
        } else if self.physics >= self.server {
            Sets::Physics
        } else {
            Sets::Server
        }
    }
    /// The whole number a parcel shows: never under one.
    pub fn rounded(&self) -> u32 {
        self.land_impact.round().max(1.0) as u32
    }
}

/// LLMeshCostData::init's defaults (MeshMetaDataDiscount,
/// MeshMinimumByteSize, MeshBytesPerTriangle in settings.xml).
const METADATA_DISCOUNT: f64 = 384.0;
const MINIMUM_SIZE: f64 = 16.0;
const BYTES_PER_TRIANGLE: f64 = 16.0;
/// getRadiusWeightedTris: the farthest a level switch is computed for, and
/// the area of the circle that holds a region (MAINT-6559).
const MAX_DISTANCE: f64 = 512.0;
const MAX_AREA: f64 = 102_944.0;
const MIN_AREA: f64 = 1.0;

/// One level's part of the download weight. Levels are Lowest, Low,
/// Medium, High (index 0 to 3), as the mesh header orders them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelShare {
    /// Where this level starts to be the one seen, in metres.
    pub from: f64,
    /// Where it stops: the next level takes over, or the region's edge.
    pub to: f64,
    /// Its part of the weighted triangles, 0 to 1.
    pub share: f64,
}

/// The estimated triangles of each level from its bytes, a missing level
/// taking the one above it (LLMeshCostData::init).
pub fn estimated_triangles(bytes: [f64; 4]) -> [f64; 4] {
    let mut sizes = bytes;
    for level in (0..3).rev() {
        if sizes[level] <= 0.0 {
            sizes[level] = sizes[level + 1];
        }
    }
    sizes.map(|size| (size - METADATA_DISCOUNT).max(MINIMUM_SIZE) / BYTES_PER_TRIANGLE)
}

/// The share of the region's area each level is seen from, and the
/// distances between which it is seen, for a model of this radius
/// (getRadiusWeightedTris).
fn areas(radius: f64) -> ([f64; 4], [f64; 3]) {
    let radius = radius.max(0.0);
    let lowest = (radius / 0.03).min(MAX_DISTANCE);
    let low = (radius / 0.06).min(MAX_DISTANCE);
    let mid = (radius / 0.24).min(MAX_DISTANCE);
    let circle = |distance: f64| (std::f64::consts::PI * distance * distance).min(MAX_AREA);
    let high_area = circle(mid);
    let mid_area = circle(low) - high_area;
    let low_area = circle(lowest) - circle(low);
    let lowest_area = MAX_AREA - circle(lowest);
    let clamped = [lowest_area, low_area, mid_area, high_area].map(|area| area.clamp(MIN_AREA, MAX_AREA));
    let total: f64 = clamped.iter().sum();
    (clamped.map(|area| area / total), [lowest, low, mid])
}

/// The weighted triangles the download weight is made of.
pub fn weighted_triangles(bytes: [f64; 4], radius: f64) -> f64 {
    let triangles = estimated_triangles(bytes);
    let (areas, _) = areas(radius);
    (0..4).map(|level| triangles[level] * areas[level]).sum()
}

/// Each level's part of the download weight and the distances it is seen
/// at. The region's edge is the radius of MAX_AREA's circle (about 181 m).
pub fn level_shares(bytes: [f64; 4], radius: f64) -> [LevelShare; 4] {
    let triangles = estimated_triangles(bytes);
    let (areas, [lowest, low, mid]) = areas(radius);
    let edge = (MAX_AREA / std::f64::consts::PI).sqrt();
    let parts: [f64; 4] = std::array::from_fn(|level| triangles[level] * areas[level]);
    let total: f64 = parts.iter().sum::<f64>().max(f64::EPSILON);
    let bounds = [
        (lowest.min(edge), edge),
        (low.min(edge), lowest.min(edge)),
        (mid.min(edge), low.min(edge)),
        (0.0, mid.min(edge)),
    ];
    std::array::from_fn(|level| LevelShare {
        from: bounds[level].0,
        to: bounds[level].1,
        share: parts[level] / total,
    })
}

/// The download weight after one level's bytes are scaled by `factor`,
/// anchored on the server's weight: the rule gives the ratio, the server
/// the figure it applies to.
pub fn download_after(download: f64, bytes: [f64; 4], radius: f64, level: usize, factor: f64) -> f64 {
    let before = weighted_triangles(bytes, radius);
    if before <= 0.0 || level > 3 {
        return download;
    }
    let mut lighter = bytes;
    // the level's own geometry shrinks; its metadata stays
    lighter[level] = METADATA_DISCOUNT + (bytes[level] - METADATA_DISCOUNT).max(0.0) * factor;
    download * weighted_triangles(lighter, radius) / before
}

/// The level bytes of a price answer (`streaming_params`, which
/// LLFloaterModelPreview shows as the streaming breakdown), Lowest first.
pub fn quote_bytes(data: &Llsd) -> Option<[f64; 4]> {
    let params = &data["streaming_params"];
    let bytes = ["lowest_lod", "low_lod", "medium_lod", "high_lod"].map(|key| params[key].as_f64().max(0.0));
    (bytes[3] > 0.0).then_some(bytes)
}

/// The radius the level switches are measured from: half the diagonal of
/// the largest part's box, as LLVOVolume measures an object (its scale's
/// length over two).
pub fn radius(draft: &super::mesh::Draft) -> f64 {
    let mut largest = 0.0f32;
    for instance in &draft.scene.instances {
        let bounds = draft
            .scene
            .normalized_bounds
            .get(&instance.model)
            .copied()
            .unwrap_or([glam::Vec3::splat(-0.5), glam::Vec3::splat(0.5)]);
        let mut min = glam::Vec3::splat(f32::MAX);
        let mut max = glam::Vec3::splat(f32::MIN);
        for x in [bounds[0].x, bounds[1].x] {
            for y in [bounds[0].y, bounds[1].y] {
                for z in [bounds[0].z, bounds[1].z] {
                    let point = instance.transform.transform_point3(glam::Vec3::new(x, y, z));
                    min = min.min(point);
                    max = max.max(point);
                }
            }
        }
        let size = (max - min) * draft.options.scale;
        if size.is_finite() {
            largest = largest.max(size.length() * 0.5);
        }
    }
    f64::from(largest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(download: f64, physics: f64, server: f64) -> Llsd {
        let mut data = Llsd::new_map();
        data.insert("model_streaming_cost", Llsd::Real(download));
        data.insert("physics_cost", Llsd::Real(physics));
        data.insert("simulation_cost", Llsd::Real(server));
        data.insert("resource_cost", Llsd::Real(download.max(physics).max(server)));
        data
    }

    #[test]
    fn the_heaviest_weight_sets_the_land_impact() {
        let weights = Weights::from_quote(&quote(1.42, 0.36, 0.5)).expect("weights");
        assert_eq!(weights.sets(), Sets::Download);
        assert_eq!(weights.rounded(), 1);
        let weights = Weights::from_quote(&quote(0.62, 2.31, 0.5)).expect("weights");
        assert_eq!(weights.sets(), Sets::Physics);
        assert_eq!(weights.rounded(), 2);
        let weights = Weights::from_quote(&quote(0.21, 0.18, 0.5)).expect("weights");
        assert_eq!(weights.sets(), Sets::Server);
        // never under one on a parcel
        assert_eq!(weights.rounded(), 1);
        assert!(Weights::from_quote(&Llsd::new_map()).is_none());
    }

    #[test]
    fn a_missing_level_takes_the_size_of_the_one_above() {
        let triangles = estimated_triangles([0.0, 0.0, 16_384.0, 65_536.0]);
        assert_eq!(triangles[1], triangles[2]);
        assert_eq!(triangles[0], triangles[2]);
        assert_eq!(triangles[3], (65_536.0 - 384.0) / 16.0);
        // nothing is free
        assert_eq!(estimated_triangles([100.0, 100.0, 100.0, 100.0])[0], 1.0);
    }

    #[test]
    fn a_small_object_is_mostly_its_lowest_level() {
        // a 10 cm item: Lowest from 3.3 m on, nearly the whole region
        let shares = level_shares([20_000.0, 20_000.0, 20_000.0, 20_000.0], 0.1);
        assert!(shares[0].share > 0.95, "{shares:?}");
        assert!((shares[0].from - 0.1 / 0.03).abs() < 1e-9);
        assert!((shares[3].to - 0.1 / 0.24).abs() < 1e-9);
        assert_eq!(shares[3].from, 0.0);
        let total: f64 = shares.iter().map(|level| level.share).sum();
        assert!((total - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_large_object_is_mostly_its_high_level() {
        // 100 m across: High is seen out to 208 m, past the region's edge
        let shares = level_shares([1_000.0, 2_000.0, 8_000.0, 64_000.0], 50.0);
        assert!(shares[3].share > 0.95, "{shares:?}");
        // the levels past the region's edge are seen from nowhere
        assert_eq!(shares[0].from, shares[0].to);
        // 60 m across: Medium still takes the region past 125 m
        let shares = level_shares([1_000.0, 2_000.0, 8_000.0, 64_000.0], 30.0);
        assert!(shares[3].share > 0.5 && shares[2].share > 0.0, "{shares:?}");
    }

    #[test]
    fn a_lighter_level_lightens_the_download_weight_in_proportion() {
        let bytes = [40_000.0, 10_000.0, 10_000.0, 40_000.0];
        let after = download_after(1.42, bytes, 0.1, 0, 0.25);
        assert!(after < 1.42 && after > 0.3, "{after}");
        assert_eq!(download_after(1.42, bytes, 0.1, 0, 1.0), 1.42);
    }

    #[test]
    fn the_quote_gives_its_level_bytes_lowest_first() {
        let mut data = quote(1.0, 1.0, 0.5);
        let mut params = Llsd::new_map();
        params.insert("high_lod", Llsd::Integer(4000));
        params.insert("medium_lod", Llsd::Integer(3000));
        params.insert("low_lod", Llsd::Integer(2000));
        params.insert("lowest_lod", Llsd::Integer(1000));
        data.insert("streaming_params", params);
        assert_eq!(quote_bytes(&data), Some([1000.0, 2000.0, 3000.0, 4000.0]));
        assert_eq!(quote_bytes(&Llsd::new_map()), None);
    }
}
