// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llmeshrepository.cpp
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! Which levels of detail of a mesh are replaced by generated ones.
//!
//! Two faults are common in the levels creators upload:
//! - a level left nearly empty (a triangle or two, to lower the land
//!   impact): the object collapses or vanishes a few metres away;
//! - a level that is the high level again (often every level of a rigged
//!   mesh): what is far is drawn with all its triangles.
//!
//! The high level has no fault to repair, but a dense one holds far more
//! triangles than a screen shows unless the object fills it: [`plan`] has
//! it lightened too, for the distances the viewer draws that version at
//! (`scene::high_far`), and the uploaded one stays for the close views.
//!
//! [`plan`] suspects them from the sizes of the blocks in the header alone,
//! before anything more is downloaded. [`rebuild`] and [`lighten`] then
//! make the level with the simplifier and confirm the fault on the decoded
//! triangles: a level that was fine after all stays as uploaded.
//!
//! A third fault shows in no size: a level with a fair number of triangles
//! and the wrong shape (a few planes for a plant, a box for a chair). Every
//! other lower level is therefore compared with the high level
//! ([`Plan::Check`], [`reshape`]): the mean distance between the two
//! surfaces ([`deviation`]) says whether the level is drawn as uploaded or
//! made again from the high level.
//!
//! A fourth one shows in no shape: the right triangles under the wrong
//! texture (the levels an uploader generates often scramble the texture
//! coordinates: a staircase that turns to stripes a few metres away, human
//! report of 2026-11-17). The same comparison measures how far the texture
//! slid on the surface ([`Deviation::texture`]), and such a level is made
//! again from the high level too ([`Fault::Texture`]).
//!
//! **Different from the Legacy Viewer, deliberately:** it draws every level
//! as uploaded. A generated level stays within the error given to it, about
//! a pixel at the nearest distance the level is drawn at
//! (`lod_error_budgets` in the viewer), so that the change shows only where
//! the uploaded level was wrong.

#[cfg(test)]
use super::deviation::measure;
use super::deviation::{Deviation, Reference};
#[cfg(test)]
use super::simplify;
use super::{LodLevel, LodOptions, LodTarget, Work};
use crate::MeshFace;

/// What to do with one level of a mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// Drawn as uploaded.
    Keep,
    /// About as heavy as the high level: reduced from its own triangles.
    Lighten,
    /// Nearly empty next to the high level: made again from the high level,
    /// which has to be held.
    Rebuild,
    /// Nothing wrong in its size: compared with the high level, which has
    /// to be held, and made again from it when its shape is wrong.
    Check,
}

/// A level with this many times fewer triangles than the high level is
/// suspected empty (lowest, low, medium). A chain made with care goes down
/// by 2 to 4 at each level; these are four times under the sparsest.
const SPARSE: [usize; 3] = [256, 64, 16];
/// Below this many triangles the high level has nothing to rebuild from.
const REBUILD_FROM: usize = 96;
/// A level is heavy from this share of the high level's triangles, in
/// eighths (lowest, low, medium) ...
const HEAVY_EIGHTHS: [usize; 3] = [1, 2, 4];
/// ... and from this many triangles: a lighter one costs nothing to draw.
const HEAVY_FROM: usize = 512;
/// The uploaded level goes when it has fewer than one triangle for this
/// many of the level the shape needs.
const REBUILD_RATIO: usize = 3;
/// A high level is dense from this many triangles: under it, a lighter
/// version saves too little for the job and the second geometry.
const HIGH_DENSE_FROM: usize = 1536;
/// A creator's level has the wrong shape when it stands, on average over
/// the two surfaces, this many times the error of a generated level away
/// from the high level: the budget is 0.4 pixel where the level starts to
/// be drawn, so this is 0.6 pixel everywhere, or far more somewhere. A
/// generated level stands a third of its error away on average, and a
/// chain made with care (a quarter of the triangles at each level, for a
/// smooth shape) stays under the limit.
const POOR: f32 = 1.5;
/// A creator's level has the wrong texture when its texture stands, on
/// average over its surface, this many times the error of a generated
/// level away from where the high level has it: a pixel where the level
/// starts to be drawn. Texture coordinates are stored on 16 bits and a
/// level made with care keeps them at its corners: its texture slides far
/// less than its surface moves.
const SLID: f32 = 2.5;

/// A relief narrower than this many times the error of a level does not
/// show where the level is drawn from: 4 pixels, the error being 0.4 pixel
/// there (`lod_error_budgets` in the viewer). The normals of a generated
/// level are averaged over that width (`LodOptions::normal_detail`), so
/// that a finer relief neither holds triangles nor lights the level from
/// the normal of one of its waves. For a level seen close, this is less
/// than the side of a triangle and changes nothing.
const RELIEF: f32 = 10.0;

/// The simplifier's options for a level of error `max_error`.
fn options(max_error: f32) -> LodOptions {
    LodOptions {
        normal_detail: if max_error.is_finite() { max_error.max(0.0) * RELIEF } else { 0.0 },
        ..LodOptions::default()
    }
}

/// What [`reshape`] found wrong in an uploaded level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Its surface stands away from the high level's.
    Shape,
    /// Its surface is right and its texture stands elsewhere on it.
    Texture,
}

/// Triangles of a level from the size of its block, as the Legacy Viewer
/// estimates them for the render cost (LLMeshCostData::init,
/// indra/newview/llmeshrepository.cpp: 384 bytes of metadata, 16 bytes a
/// triangle).
pub fn estimated_triangles(block_bytes: usize) -> usize {
    block_bytes.saturating_sub(384).max(16) / 16
}

/// What the sizes of the blocks say of level `lod` (0 lowest to 2 medium,
/// 3 the high level, which is the reference of the others: only lightened,
/// when it is dense). `level_bytes` is the block drawn for the level,
/// `high_bytes` the one of the high level.
pub fn plan(lod: u8, level_bytes: usize, high_bytes: usize) -> Plan {
    let (level, high) = (estimated_triangles(level_bytes), estimated_triangles(high_bytes));
    if lod == 3 {
        return if high >= HIGH_DENSE_FROM { Plan::Lighten } else { Plan::Keep };
    }
    if lod > 3 {
        return Plan::Keep;
    }
    let i = usize::from(lod);
    if high >= REBUILD_FROM && level.saturating_mul(SPARSE[i]) < high {
        Plan::Rebuild
    } else if level >= HEAVY_FROM && level.saturating_mul(8) >= high.saturating_mul(HEAVY_EIGHTHS[i]) {
        Plan::Lighten
    } else if level.saturating_mul(4) < high.saturating_mul(3) {
        Plan::Check
    } else {
        // (three quarters of the high level or more: the high level again)
        Plan::Keep
    }
}

fn triangles(faces: &[MeshFace]) -> usize {
    faces.iter().map(|f| f.indices.len() / 3).sum()
}

/// A generated level is used when it drops a quarter of its source's
/// triangles at least: under that, the source did not have the fault.
fn worth_it(remaining: usize, source_triangles: usize) -> bool {
    remaining > 0 && remaining.saturating_mul(4) <= source_triangles.saturating_mul(3)
}

/// A heavy level without the triangles that `max_error` (a fraction of the
/// mesh's largest dimension) does not let see. None when it had few to lose.
pub fn lighten(faces: &[MeshFace], max_error: f32) -> Option<LodLevel> {
    lighten_with_helpers(faces, max_error, || 0)
}

/// Like [`lighten`], allowing spare workers in the caller's Rayon pool to
/// prepare quadrics and measure edge costs. The callback reports the number of
/// other workers available now. Return zero when other jobs need them.
/// The callback can run on any worker between batches. It must not
/// block, launch work or wait on the pool.
pub fn lighten_with_helpers(faces: &[MeshFace], max_error: f32, available: fn() -> usize) -> Option<LodLevel> {
    let count = triangles(faces);
    if count < HEAVY_FROM / 2 {
        return None;
    }
    let target = LodTarget {
        max_triangles: 0,
        max_error,
    };
    // At a fine error many meshes keep nearly every triangle. Check the
    // count before gathering their vertices, normals, skin and indices.
    // A source Work cannot build would come back unchanged from simplify.
    let mut work = Work::build_with_helpers(faces, &options(max_error), Some(available))?;
    work.reduce(&target);
    if worth_it(work.triangles(), count) {
        Some(work.finish())
    } else {
        work.recycle();
        None
    }
}

/// Reduce through the same targets as `simplify`, collecting only the
/// levels that might be drawn. A bounded level already under the ceiling
/// is also the final one. If forcing the count takes a visible face away,
/// prefer the bounded level whenever the caller allows it.
fn repaired_levels(
    high: &[MeshFace],
    max_error: f32,
    bounds: &[LodTarget],
    ceiling: usize,
    keep_bounded: bool,
) -> Option<(LodLevel, Option<LodLevel>)> {
    let Some(mut work) = Work::build(high, &options(max_error)) else {
        return Some((LodLevel::original(high), None));
    };
    for target in bounds {
        work.reduce(target);
    }
    if work.triangles() <= ceiling {
        return Some((work.finish(), None));
    }
    let bounded = keep_bounded.then(|| work.snapshot());
    work.reduce(&LodTarget {
        max_triangles: ceiling,
        max_error: f32::INFINITY,
    });
    let forced = work.finish();
    if keeps_faces(&forced.faces, high) {
        Some((forced, bounded))
    } else {
        Some((bounded?, None))
    }
}

/// Level `lod` made again from the `high` level, for a creator's level of
/// `uploaded_triangles`: what `max_error` lets through, and no more than a
/// half, a quarter or an eighth of the high level (medium, low, lowest)
/// whatever the error, so that a level stays lighter than the one before
/// it. None when the uploaded level holds its own against it.
pub fn rebuild(high: &[MeshFace], uploaded_triangles: usize, lod: u8, max_error: f32) -> Option<LodLevel> {
    let count = triangles(high);
    let ceiling = (count >> (3 - u32::from(lod.min(2)))).max(1);
    let limit = LodTarget {
        max_triangles: 0,
        max_error,
    };
    let (level, _) = repaired_levels(high, max_error, &[limit], ceiling, true)?;
    (worth_it(level.triangles, count) && uploaded_triangles.saturating_mul(REBUILD_RATIO) < level.triangles).then_some(level)
}

/// Share of a mesh's area from which a face is one the eye sees.
const SEEN_FACE: f32 = 0.01;
/// Share of its area a seen face keeps in a level made with no error bound:
/// a level within its error keeps over 90 % (a curved surface's silhouette
/// draws in a little), one that took parts away whole keeps less.
const KEPT_AREA: f32 = 0.8;

/// Whether `level` still draws every face of `high` that the eye sees,
/// with [`KEPT_AREA`] of its area at least. A level forced down to a ceiling with no
/// error bound may take a face away whole: the picture of a frame over its
/// backing, the slats of a blind (human report of 2026-12-08). Faces with
/// no area to speak of (a face for a hidden detail) are not counted.
fn keeps_faces(level: &[MeshFace], high: &[MeshFace]) -> bool {
    let before: Vec<f32> = high.iter().map(face_area).collect();
    let total: f32 = before.iter().sum();
    if level.len() != high.len() {
        return false;
    }
    if total.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return true;
    }
    before
        .iter()
        .zip(level)
        .all(|(&area, face)| area < total * SEEN_FACE || face_area(face) >= area * KEPT_AREA)
}

/// Area of a face's triangles.
fn face_area(face: &MeshFace) -> f32 {
    let at = |i: u16| glam::Vec3::from(face.positions.get(usize::from(i)).copied().unwrap_or_default());
    face.indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&[a, b, c]| {
            let (a, b, c) = (at(a), at(b), at(c));
            (b - a).cross(c - a).length() * 0.5
        })
        .filter(|a| a.is_finite())
        .sum()
}

/// Level `lod` made again from the `high` level when the `uploaded` one has
/// the wrong shape: it stands more than [`POOR`] times `max_error` away
/// from the high level ([`measure`]); or the wrong texture on the right
/// shape: its texture slid by more than [`SLID`] times `max_error`. None
/// when the uploaded level is close enough, or when nothing twice closer
/// can be made (for the texture: twice closer, on a shape still right).
///
/// The level made is what `max_error` lets through, down to the ceiling of
/// [`rebuild`] with up to [`POOR`] times the error. A shape that resists
/// (separate leaves, blades, cards, which no collapse takes away without a
/// hole) stays over the ceiling; then:
/// - when the level forced down to the ceiling took a seen face away, or
///   most of its area ([`keeps_faces`]): for a dense mesh, nothing (the
///   creator's level stays); for a light one, the level of the error;
/// - the forced level, when it still stands close to the high level, or
///   when the mesh is dense;
/// - for a light mesh, what the error lets through and no ceiling: at worst
///   the high level as it is, which costs little to draw.
pub fn reshape(high: &[MeshFace], uploaded: &[MeshFace], lod: u8, max_error: f32) -> Option<(LodLevel, Fault)> {
    let limit = max_error * POOR;
    // (the high level is put in its grid once for the measures below)
    let reference = Reference::of(high)?;
    let before = reference.measure(uploaded)?;
    let slid = before.texture.filter(|slide| *slide > max_error * SLID);
    if before.shape <= limit && slid.is_none() {
        return None;
    }
    let count = triangles(high);
    let ceiling = (count >> (3 - u32::from(lod.min(2)))).max(1);
    // The first step guides the reductions but is never drawn. For a
    // dense mesh a bounded level above the ceiling is never used either:
    // keep the creator's level if forcing the count wrecks a visible face.
    let limits = [
        LodTarget {
            max_triangles: 0,
            max_error,
        },
        LodTarget {
            max_triangles: ceiling,
            max_error: limit,
        },
    ];
    let (mut level, fallback) = repaired_levels(high, max_error, &limits, ceiling, count <= HIGH_DENSE_FROM)?;
    let mut after: Deviation = reference.measure(&level.faces)?;
    let within_limit = after.shape <= limit;
    if let Some(bounded) = fallback
        && !within_limit
    {
        after = reference.measure(&bounded.faces)?;
        level = bounded;
    }
    if level.triangles == 0 {
        return None;
    }
    if before.shape > limit {
        return (after.shape * 2.0 <= before.shape).then_some((level, Fault::Shape));
    }
    // the right shape under the wrong texture: the level made keeps the
    // shape right, and its texture twice closer at least
    let closer = after.texture.is_some_and(|after| slid.is_some_and(|before| after * 2.0 <= before));
    (closer && after.shape <= limit).then_some((level, Fault::Texture))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bumpy sphere of `nu` by `nv` quads.
    fn blob(nu: usize, nv: usize) -> MeshFace {
        let mut face = MeshFace::default();
        for j in 0..=nv {
            for i in 0..=nu {
                let a = (i % nu) as f32 / nu as f32 * std::f32::consts::TAU;
                let b = j as f32 / nv as f32 * std::f32::consts::PI;
                let r = 1.0 + 0.15 * (a * 3.0).sin() * (b * 4.0).sin();
                let n = [a.cos() * b.sin(), a.sin() * b.sin(), b.cos()];
                face.positions.push(n.map(|v| v * r));
                face.normals.push(n);
                face.uvs.push([i as f32 / nu as f32, j as f32 / nv as f32]);
            }
        }
        let row = (nu + 1) as u16;
        for j in 0..nv as u16 {
            for i in 0..nu as u16 {
                let a = j * row + i;
                face.indices.extend_from_slice(&[a, a + 1, a + row + 1, a, a + row + 1, a + row]);
            }
        }
        face
    }

    /// The size of a block of about `triangles` triangles.
    fn block(triangles: usize) -> usize {
        384 + triangles * 16
    }

    #[test]
    fn the_estimate_is_the_legacy_one() {
        assert_eq!(estimated_triangles(0), 1);
        assert_eq!(estimated_triangles(384), 1);
        assert_eq!(estimated_triangles(block(1000)), 1000);
    }

    /// Its sizes say nothing against it: its shape is compared.
    #[test]
    fn a_chain_made_with_care_is_checked() {
        let high = block(8000);
        for (lod, level) in [(2, 2000), (1, 500), (0, 125)] {
            assert_eq!(plan(lod, block(level), high), Plan::Check, "level {lod}");
        }
        assert_eq!(plan(9, 0, high), Plan::Keep);
        // the high level again, or nearly: nothing to compare
        let light = block(300);
        for lod in 0..3 {
            assert_eq!(plan(lod, light, light), Plan::Keep);
            assert_eq!(plan(lod, block(225), light), Plan::Keep);
            assert_eq!(plan(lod, block(224), light), Plan::Check);
            assert_eq!(plan(lod, 0, 0), Plan::Keep);
        }
    }

    /// The high level is the reference of the others: never rebuilt, and
    /// lightened only when it is dense.
    #[test]
    fn a_dense_high_level_is_lightened() {
        let dense = block(8000);
        assert_eq!(plan(3, dense, dense), Plan::Lighten);
        assert_eq!(plan(3, block(HIGH_DENSE_FROM), block(HIGH_DENSE_FROM)), Plan::Lighten);
        let light = block(HIGH_DENSE_FROM - 1);
        assert_eq!(plan(3, light, light), Plan::Keep);
        assert_eq!(plan(3, 0, 0), Plan::Keep);
        // within the tight error of a version seen larger, a dense shape
        // still loses most of its triangles
        let source = [blob(256, 128)];
        let level = lighten(&source, 0.0005).expect("lighter");
        assert!(level.triangles * 2 < triangles(&source), "{}", level.triangles);
        assert!(level.error <= 0.0005);
    }

    #[test]
    fn spare_workers_keep_the_same_collapses_even_when_all_are_busy() {
        let mut face = blob(144, 80);
        for p in &face.positions {
            let w = (0.5 + 0.4 * p[2]).clamp(0.0, 1.0);
            face.joints.push([1, 2, 0, 0]);
            face.weights.push([w, 1.0 - w, 0.0, 0.0]);
        }
        let source = [MeshFace::default(), face];
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().expect("workers");
        let expected = lighten(&source, 0.002).expect("lighter");
        let check = || {
            let paths = || super::super::HELD.with(std::cell::Cell::get);
            let before = paths();
            let actual = lighten_with_helpers(&source, 0.002, || 1).expect("lighter");
            let after = paths();
            assert!(after[4] > before[4]);
            assert!(after[5] > before[5]);
            assert_eq!(actual.triangles, expected.triangles);
            assert_eq!(actual.error.to_bits(), expected.error.to_bits());
            assert_eq!(actual.source_vertices, expected.source_vertices);
            assert_eq!(actual.faces, expected.faces);
        };
        pool.install(check);
        rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .expect("single worker")
            .install(check);
        // Even when both owners saw the same spare worker, neither
        // depends on a queued helper ever getting a turn.
        pool.broadcast(|_| check());
    }

    #[test]
    fn an_empty_level_is_rebuilt() {
        let high = block(8000);
        // two triangles for every level: the classic
        for lod in 0..3 {
            assert_eq!(plan(lod, 420, high), Plan::Rebuild, "level {lod}");
        }
        // sparse, not empty: the medium level alone is too poor
        assert_eq!(plan(2, block(300), high), Plan::Rebuild);
        assert_eq!(plan(1, block(300), high), Plan::Check);
        // a simple object is not rebuilt on its sizes alone
        assert_eq!(plan(2, 420, block(60)), Plan::Check);
    }

    #[test]
    fn a_level_as_heavy_as_the_high_one_is_lightened() {
        let high = block(40_000);
        for lod in 0..3 {
            assert_eq!(plan(lod, high, high), Plan::Lighten, "level {lod}");
        }
        assert_eq!(plan(2, block(21_000), high), Plan::Lighten);
        assert_eq!(plan(2, block(15_000), high), Plan::Check);
        assert_eq!(plan(1, block(15_000), high), Plan::Lighten);
        assert_eq!(plan(0, block(6000), high), Plan::Lighten);
        // a light object drawn whole at every level costs nothing
        assert_eq!(plan(0, block(300), block(300)), Plan::Keep);
    }

    #[test]
    fn checking_the_count_before_gathering_vertices_keeps_the_same_levels() {
        assert!(worth_it(300, 400));
        assert!(!worth_it(301, 400));
        assert!(!worth_it(0, 400));
        let source = [blob(48, 24)];
        let mut made = 0;
        for max_error in [0.0, 0.0001, 0.001, 0.005, 0.02] {
            let target = LodTarget {
                max_triangles: 0,
                max_error,
            };
            let full = simplify(&source, &[target], &options(max_error)).pop().expect("level");
            let light = lighten(&source, max_error);
            if full.triangles == 0 || full.triangles * 4 > triangles(&source) * 3 {
                assert!(light.is_none());
            } else {
                let light = light.expect("worth reducing");
                assert_eq!(light.triangles, full.triangles);
                assert_eq!(light.error.to_bits(), full.error.to_bits());
                assert_eq!(light.faces, full.faces);
                assert_eq!(light.source_vertices, full.source_vertices);
                made += 1;
            }
        }
        assert!((1..5).contains(&made));
        let mut broken = source;
        broken[0].positions.fill([0.0; 3]);
        assert!(lighten(&broken, 0.01).is_none());
    }

    #[test]
    fn a_dense_level_loses_what_cannot_be_seen() {
        let source = [blob(96, 48)];
        let count = triangles(&source);
        let level = lighten(&source, 0.005).expect("lighter");
        assert!(level.triangles * 2 < count, "{} of {count}", level.triangles);
        assert!(level.error <= 0.005);
        // a finer bound keeps more
        let fine = lighten(&source, 0.001).expect("lighter");
        assert!(fine.triangles > level.triangles);
        // nothing to gain on a level already light, nor within no error at all
        assert!(lighten(&[blob(10, 6)], 0.01).is_none());
        assert!(lighten(&source, 0.0).is_none());
    }

    #[test]
    fn an_empty_level_gives_way_to_a_rebuilt_one() {
        let high = [blob(64, 32)];
        let count = triangles(&high);
        for (lod, error) in [(2u8, 0.005), (1, 0.02), (0, 0.04)] {
            let level = rebuild(&high, 2, lod, error).expect("rebuilt");
            assert!(level.triangles <= count >> (3 - lod), "level {lod}: {}", level.triangles);
            assert!(level.triangles > 20, "level {lod}: {}", level.triangles);
            assert_eq!(level.faces.len(), 1);
        }
        // the coarser the level, the fewer triangles
        let (medium, lowest) = (rebuild(&high, 2, 2, 0.005), rebuild(&high, 2, 0, 0.04));
        assert!(medium.map(|l| l.triangles) > lowest.map(|l| l.triangles));
    }

    #[test]
    fn a_level_that_holds_its_own_stays() {
        let high = [blob(64, 32)];
        let needed = rebuild(&high, 0, 1, 0.02).expect("rebuilt").triangles;
        assert!(rebuild(&high, needed / 2, 1, 0.02).is_none());
        assert!(rebuild(&high, needed / 4, 1, 0.02).is_some());
        // nothing to rebuild from
        assert!(rebuild(&[], 0, 1, 0.02).is_none());
        assert!(rebuild(&[MeshFace::default()], 0, 1, 0.02).is_none());
    }

    /// A flat square of `n` by `n` quads across the blob, through its middle.
    fn sheet(n: u16) -> MeshFace {
        let mut face = MeshFace::default();
        for j in 0..=n {
            for i in 0..=n {
                let at = |k: u16| (f32::from(k) / f32::from(n) - 0.5) * 2.3;
                face.positions.push([at(i), at(j), 0.0]);
                face.normals.push([0.0, 0.0, 1.0]);
                face.uvs.push([f32::from(i) / f32::from(n), f32::from(j) / f32::from(n)]);
            }
        }
        let row = n + 1;
        for j in 0..n {
            for i in 0..n {
                let a = j * row + i;
                face.indices.extend_from_slice(&[a, a + 1, a + row + 1, a, a + row + 1, a + row]);
            }
        }
        face
    }

    /// Small squares apart from one another, on a lattice of `n` a side and
    /// turned three ways: the leaves of a plant. No collapse takes a
    /// triangle away without a hole.
    fn leaves(n: usize) -> MeshFace {
        let mut face = MeshFace::default();
        for q in 0..n * n * n {
            let cell = [q % n, q / n % n, q / (n * n)].map(|k| k as f32 / n as f32 - 0.5);
            let (u, v) = ((q % 3 + 1) % 3, (q % 3 + 2) % 3);
            let base = face.positions.len() as u16;
            for (du, dv) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                let mut p = cell;
                p[u] += du * 0.8 / n as f32;
                p[v] += dv * 0.8 / n as f32;
                face.positions.push(p);
                face.uvs.push([du, dv]);
            }
            face.indices
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        face
    }

    /// A level with a fair number of triangles and the wrong shape gives
    /// way, whatever its count; one simplified with care stays.
    #[test]
    fn a_level_of_the_wrong_shape_is_made_again() {
        let high = [blob(64, 32)];
        let count = triangles(&high);
        // a quarter of the triangles, all of them in one plane
        let flat = [sheet(22)];
        assert!(triangles(&flat) * 5 > count && rebuild(&high, triangles(&flat), 1, 0.0085).is_none());
        for (lod, error) in [(2u8, 0.0021), (1, 0.0085), (0, 0.017)] {
            let (level, fault) = reshape(&high, &flat, lod, error).expect("made again");
            assert_eq!(fault, Fault::Shape);
            assert!(
                level.triangles <= count >> (3 - lod) && level.triangles > 20,
                "level {lod}: {}",
                level.triangles
            );
            let after = measure(&level.faces, &high).unwrap().shape;
            assert!(after <= error * POOR, "level {lod}: {after}");
        }
        // the same shape with fewer triangles is what a level is
        for (lod, error, level) in [(2u8, 0.0021, blob(48, 24)), (1, 0.0085, blob(24, 12)), (0, 0.017, blob(16, 8))] {
            assert!(reshape(&high, &[level], lod, error).is_none(), "level {lod}");
        }
        // nothing to compare with, nothing to make it from
        assert!(reshape(&[], &flat, 1, 0.0085).is_none());
        assert!(reshape(&[MeshFace::default()], &flat, 1, 0.0085).is_none());
        // a level with nothing to draw is the wrong shape
        assert!(reshape(&high, &[], 1, 0.0085).is_some());
    }

    /// Separate leaves lose none without a hole: a light plant is drawn
    /// whole in place of a wrong level, a heavy one keeps its level, since
    /// the forced one takes leaves away whole.
    #[test]
    fn a_shape_that_resists_is_not_wrecked() {
        let moved = |mut face: MeshFace| {
            face.positions.iter_mut().for_each(|p| *p = p.map(|v| v + 0.006));
            face
        };
        let light = [leaves(6)];
        let count = triangles(&light);
        assert!(count <= HIGH_DENSE_FROM);
        let (level, _) = reshape(&light, &[sheet(4)], 2, 0.001).expect("made again");
        assert_eq!(level.triangles, count);
        // moved a little: wrong for a tight error, and still the closest
        let heavy = [leaves(10)];
        assert!(triangles(&heavy) > HIGH_DENSE_FROM);
        let near = [moved(leaves(10))];
        let before = measure(&near, &heavy).unwrap().shape;
        assert!(before > 0.004 && before < 0.012, "{before}");
        assert!(reshape(&heavy, &near, 2, 0.001).is_none());
        // against a level far from it too: the forced one has lost leaves
        let ceiling = [LodTarget {
            max_triangles: triangles(&heavy) / 2,
            max_error: f32::INFINITY,
        }];
        let forced = simplify(&heavy, &ceiling, &options(0.001)).pop().expect("forced");
        assert!(!keeps_faces(&forced.faces, &heavy));
        assert!(reshape(&heavy, &[sheet(4)], 2, 0.001).is_none());
    }

    /// The right shape under scrambled texture coordinates, as an uploader
    /// generates it: made again from the high level, whose texture it keeps.
    #[test]
    fn a_level_of_the_wrong_texture_is_made_again() {
        let high = [blob(64, 32)];
        let count = triangles(&high);
        let scrambled = |mut face: MeshFace| {
            let mut k = 7u32;
            for uv in &mut face.uvs {
                k = k.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *uv = [(k >> 8) as f32 / 16_777_216.0, (k >> 4 & 0xffff) as f32 / 65_536.0];
            }
            face
        };
        for (lod, error, level) in [(2u8, 0.0021, blob(48, 24)), (1, 0.0085, blob(24, 12)), (0, 0.017, blob(16, 8))] {
            // the shape alone says nothing against it
            assert!(reshape(&high, std::slice::from_ref(&level), lod, error).is_none(), "level {lod}");
            let wrong = [scrambled(level)];
            let before = measure(&wrong, &high).unwrap();
            assert!(before.shape <= error * POOR, "level {lod}: {}", before.shape);
            let (made, fault) = reshape(&high, &wrong, lod, error).expect("made again");
            assert_eq!(fault, Fault::Texture, "level {lod}");
            assert!(
                made.triangles <= count >> (3 - lod) && made.triangles > 20,
                "level {lod}: {}",
                made.triangles
            );
            let after = measure(&made.faces, &high).unwrap();
            assert!(after.shape <= error * POOR, "level {lod}: {}", after.shape);
            assert!(
                after.texture.unwrap() * 2.0 <= before.texture.unwrap(),
                "level {lod}: {:?} from {:?}",
                after.texture,
                before.texture
            );
        }
        // a texture slid by less than shows is the creator's
        let mut slid = blob(24, 12);
        slid.uvs.iter_mut().for_each(|uv| uv[0] += 0.001);
        assert!(reshape(&high, &[slid], 1, 0.0085).is_none());
        // without texture coordinates there is nothing to compare
        let mut bare = blob(24, 12);
        bare.uvs.clear();
        assert!(reshape(&high, &[bare], 1, 0.0085).is_none());
    }

    /// The width of the relief that does not show follows the error of the
    /// level, and an error that is not one asks for none.
    #[test]
    fn the_width_of_detail_follows_the_error() {
        assert_eq!(options(0.0085).normal_detail, 0.0085 * RELIEF);
        for error in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(options(error).normal_detail, 0.0, "error {error}");
        }
        let (made, default) = (options(0.002), LodOptions::default());
        assert_eq!(made.normal_weight, default.normal_weight);
        assert_eq!(made.uv_weight, default.uv_weight);
        assert_eq!(made.border_weight, default.border_weight);
    }

    /// A rectangle of two triangles at height `z`, facing up.
    fn quad(half: [f32; 2], z: f32) -> MeshFace {
        let mut face = MeshFace::default();
        for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            face.positions.push([x * half[0], y * half[1], z]);
            face.normals.push([0.0, 0.0, 1.0]);
            face.uvs.push([(x + 1.0) * 0.5, (y + 1.0) * 0.5]);
        }
        face.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
        face
    }

    /// A picture frame as the grid has them: a moulded oval ring, a dark
    /// backing under it and the picture, a quad of two triangles over the
    /// backing, each its own face (material).
    fn frame() -> [MeshFace; 3] {
        let (nu, nv) = (64u16, 6u16);
        let mut ring = MeshFace::default();
        for j in 0..=nv {
            for i in 0..=nu {
                let t = f32::from(i % nu) / f32::from(nu) * std::f32::consts::TAU;
                let d = (f32::from(j) / f32::from(nv) - 0.5) * 0.1;
                let out = [t.cos() * 0.45 / 0.35, t.sin()];
                let len = (out[0] * out[0] + out[1] * out[1]).sqrt();
                let out = [out[0] / len, out[1] / len];
                let z = 0.02 * (1.0 - (d / 0.05).powi(2));
                ring.positions.push([0.45 * t.cos() + out[0] * d, 0.35 * t.sin() + out[1] * d, z]);
                let slope = -0.02 * 2.0 * d / 0.0025;
                let n = [-out[0] * slope, -out[1] * slope, 1.0];
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                ring.normals.push(n.map(|v| v / l));
                ring.uvs.push([f32::from(i) / f32::from(nu), f32::from(j) / f32::from(nv)]);
            }
        }
        let row = nu + 1;
        for j in 0..nv {
            for i in 0..nu {
                let a = j * row + i;
                ring.indices.extend_from_slice(&[a, a + 1, a + row + 1, a, a + row + 1, a + row]);
            }
        }
        [ring, quad([0.42, 0.32], -0.005), quad([0.42, 0.32], 0.002)]
    }

    /// Area of each face of a level.
    fn areas(faces: &[MeshFace]) -> Vec<f32> {
        faces.iter().map(face_area).collect()
    }

    /// A rebuilt level keeps every face the eye sees: the picture of a
    /// frame stays over its backing at every level, whatever the ceiling.
    #[test]
    fn a_rebuilt_level_keeps_the_picture_of_a_frame() {
        let high = frame();
        let before = areas(&high);
        for (lod, error) in [(2u8, 0.0021), (1, 0.0085), (0, 0.017)] {
            let level = rebuild(&high, 2, lod, error).expect("rebuilt");
            let after = areas(&level.faces);
            for (face, (a, b)) in before.iter().zip(&after).enumerate() {
                assert!((b - a).abs() <= a * 0.25, "level {lod}, face {face}: area {b} of {a}");
            }
        }
    }

    /// A level that takes a seen face away, or most of its area, is told
    /// apart from one that keeps them; a face with no area to speak of may go.
    #[test]
    fn a_level_without_a_seen_face_is_told_apart() {
        let high = frame();
        assert!(keeps_faces(&high, &high));
        let emptied = [LodTarget {
            max_triangles: 0,
            max_error: f32::INFINITY,
        }];
        let level = simplify(&high, &emptied, &options(0.0)).pop().expect("level");
        assert!(!keeps_faces(&level.faces, &high));
        let mut no_picture = high.clone();
        no_picture[2].indices.clear();
        assert!(!keeps_faces(&no_picture, &high));
        let mut most = high.clone();
        most[0].indices.truncate(2112);
        assert!(keeps_faces(&most, &high), "eleven twelfths of the ring are kept");
        most[0].indices.truncate(1536);
        assert!(!keeps_faces(&most, &high), "two thirds of the ring are not enough");
        // a speck of a face, far under a hundredth of the area
        let mut speck = high.to_vec();
        speck.push(quad([0.01, 0.01], 0.0));
        let mut gone = speck.clone();
        gone[3].indices.clear();
        assert!(keeps_faces(&gone, &speck));
        assert!(!keeps_faces(&high[..2], &high), "a face count that differs");
    }

    #[test]
    fn a_rebuilt_level_stays_under_its_ceiling_whatever_the_error() {
        // noise no error bound lets go of
        let mut high = blob(64, 32);
        for (i, p) in high.positions.iter_mut().enumerate() {
            let k = 1.0 + 0.2 * ((i * 7919 % 97) as f32 / 97.0 - 0.5);
            *p = p.map(|v| v * k);
        }
        let high = [high];
        let count = triangles(&high);
        let level = rebuild(&high, 2, 2, 1e-5).expect("rebuilt");
        assert!(
            level.triangles <= count / 2 && level.triangles > count / 3,
            "{} of {count}",
            level.triangles
        );
    }
}
