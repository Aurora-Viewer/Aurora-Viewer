//! Smooth changes of an object's level of detail (Preferences › Graphics,
//! "Smooth detail changes"; `AURORA_LOD_FADE=0|1` overrides it; demo
//! `AURORA_DEMO_LOD_FADE`).
//!
//! The Second Life viewer, Firestorm and Alchemy swap an object's geometry
//! for that of its new level at once, with no margin (`LLVOVolume::calcLOD`
//! sets the level the moment `computeLODDetail` gives another, and the
//! volume is rebuilt): a mesh whose levels differ much pops on the screen,
//! and one that stands at a threshold pops back and forth while the camera
//! moves a little. **Wanted difference** (asked by the human on 2026-12-07),
//! in two parts:
//!
//! - **A cross-fade.** When an object gets the geometry of another level,
//!   its old faces stay drawn for [`aurora_render::LOD_FADE_MS`]: their
//!   records, their geometry and their textures are kept ([`Fade`]). The new
//!   faces and the old ones go through the masked passes ([`routed`]),
//!   whose shaders keep a pixel of the new ones where a dither is below the
//!   fade's progress and of the old ones elsewhere (object.wgsl
//!   `lod_fade_clip`): each pixel shows one of the two, depth, G-buffer and
//!   shadows included, with no sorting and no blending. Under a temporal
//!   anti-aliasing (TAA, FSR, DLSS) the dither moves each frame and the
//!   history blends it into a fade; otherwise it stays still, a fine screen
//!   door for a quarter of a second.
//! - **A margin.** A level is kept until the object is [`MARGIN`] farther
//!   than where the Second Life viewer leaves it ([`keep_finer`]); coming
//!   closer takes the finer level at the same distance as there. The detail
//!   is never lower than in the Second Life viewer, and an object at a
//!   threshold no longer switches back and forth.
//!
//! Two parts follow PR #3911, an earlier take on the same cross-fade
//! (2026-11-16): the glow and the Linden trees.
//!
//! - **The glow.** The glow pass is a CPU list of the object's faces
//!   (`ObjGpu::special`), and the new level's glow only lands where the
//!   scene's depth is its own: alone, it left out the pixels the old level
//!   still covers, and a lamp's glow dimmed at each change. The old level's
//!   glowing faces stay in that list while they fade, and object.wgsl
//!   `glow_amount` dithers both levels as their colour.
//! - **Linden trees.** A tree's four levels are four meshes of its species
//!   (`GeomKey::Tree`, levels from `plants.rs`): they fade like the others.
//!   Their levels keep the Second Life viewer's thresholds, without the
//!   margin (`object_lod` takes `plant_lod` as it is).
//!
//! Left out, swapped at once as before: rigged meshes (their records follow
//! a skeleton's palette), flexible prims (rebuilt as they bend), HUD
//! attachments, avatars, Linden grass (one level, shown or not), blended
//! faces (sorted on the CPU each frame: the old ones are not kept, the new
//! ones show at once), and every object while the draw lists are built on
//! the CPU (no `MULTI_DRAW_INDIRECT_COUNT`, or `AURORA_CPU_CULL=1`), whose
//! lists only hold the current faces.

use super::{FaceDraw, GeomKey};
use aurora_render::DrawRecord;
use aurora_render::gpu_cull::{self, CullFace};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Share of the distance at which the Second Life viewer leaves a level
/// that an object goes farther before it leaves it here.
pub const MARGIN: f32 = 0.1;

/// How long a fade lasts on the CPU's clock: its old faces are let go once
/// it is over (the shader has hidden them by then).
pub fn duration() -> Duration {
    Duration::from_millis(u64::from(aurora_render::LOD_FADE_MS))
}

/// Whether going from geometry `old` to `new` is a change of level of the
/// same shape, which may fade: the same mesh, sculpt, prim or Linden tree
/// species at another level, or a mesh level going to or from the version
/// Aurora makes of it or from one of its versions to another (`alt`: a
/// repaired level, the lighter versions of the high level,
/// scene/meshes.rs). Anything else (a new shape, a sculpt's placeholder, a
/// flexible prim, grass) is swapped at once.
pub fn level_change(old: GeomKey, new: GeomKey) -> bool {
    match (old, new) {
        (GeomKey::Prim { hash: a, lod: la }, GeomKey::Prim { hash: b, lod: lb })
        | (GeomKey::Sculpt { hash: a, lod: la }, GeomKey::Sculpt { hash: b, lod: lb }) => a == b && la != lb,
        (GeomKey::Mesh { id: a, lod: la, alt: xa }, GeomKey::Mesh { id: b, lod: lb, alt: xb }) => a == b && (la != lb || xa != xb),
        (GeomKey::Tree { species: a, lod: la }, GeomKey::Tree { species: b, lod: lb }) => a == b && la != lb,
        _ => false,
    }
}

/// The level an object takes when `raw` is the Second Life viewer's level at
/// its distance and `shown` the level it has: a finer level at once, a
/// coarser one only as far as `at_margin` allows, the Second Life viewer's
/// level at the distance divided by 1 + [`MARGIN`] (computed only then).
pub fn keep_finer(raw: u8, shown: Option<u8>, at_margin: impl FnOnce() -> u8) -> u8 {
    match shown {
        Some(shown) if raw < shown => at_margin().clamp(raw, shown),
        _ => raw,
    }
}

/// The face entry of a face taking part in a fade: its opaque passes become
/// the masked ones, whose shaders apply the fade (`lod_fade_clip`, which
/// leaves the texture alpha of an opaque face alone). The other passes are
/// as they were.
pub fn routed(mut face: CullFace) -> CullFace {
    let pass = face.bits & gpu_cull::pass::BITS;
    let to = match pass {
        gpu_cull::pass::OPAQUE => gpu_cull::pass::MASK,
        gpu_cull::pass::OPAQUE_2S => gpu_cull::pass::MASK_2S,
        other => other,
    };
    face.bits = (face.bits & !gpu_cull::pass::BITS) | to;
    face
}

/// `routed` for a face of the level that goes: the object's sphere is the
/// new level's from now on, and may not hold it.
pub fn leaving(face: CullFace) -> CullFace {
    let mut face = routed(face);
    face.bits |= gpu_cull::FACE_OLD_LEVEL;
    face
}

/// What an object fading keeps of its old level until the fade is over.
pub struct Fade {
    /// The geometry of the old level, still referenced.
    pub old_geom: GeomKey,
    /// The old faces, their records still allocated and drawn.
    pub old_faces: Vec<FaceDraw>,
    /// The textures the old faces were drawn with, still held.
    pub old_tex: Vec<Uuid>,
    /// When it started, on the renderer's `AnimClock` (ms).
    pub start_ms: u32,
    /// When the old faces go.
    pub end: Instant,
}

/// The objects whose level of detail is fading.
#[derive(Default)]
pub struct LodFades {
    /// The setting (or `AURORA_LOD_FADE`); off, every change of level is
    /// swapped at once and no margin is kept.
    pub enabled: bool,
    fading: HashMap<usize, Fade>,
}

impl LodFades {
    /// Whether object `idx` is fading (its faces are drawn through the
    /// masked passes, `routed`).
    pub fn is_fading(&self, idx: usize) -> bool {
        self.fading.contains_key(&idx)
    }

    /// The `DrawRecord::lod_fade` value of the faces object `idx` shows
    /// while it fades (its new level, built or rebuilt meanwhile), None when
    /// it does not.
    pub fn fade_in(&self, idx: usize) -> Option<u32> {
        self.fading
            .get(&idx)
            .map(|f| aurora_render::lod_fade_value(DrawRecord::LOD_FADE_IN, f.start_ms))
    }

    /// The old faces of object `idx` still drawn.
    pub fn old_faces(&self, idx: usize) -> &[FaceDraw] {
        self.fading.get(&idx).map_or(&[], |f| f.old_faces.as_slice())
    }

    /// Old draw records that can still reference a retired palette.
    pub fn old_records(&self) -> impl Iterator<Item = u32> + '_ {
        self.fading.values().flat_map(|fade| fade.old_faces.iter().map(|face| face.record))
    }

    /// Object `idx` starts fading: `fade` holds its old level. A fade it was
    /// already in is handed back, to be let go at once.
    pub fn start(&mut self, idx: usize, fade: Fade) -> Option<Fade> {
        self.fading.insert(idx, fade)
    }

    /// The fade of object `idx`, taken away (its faces were rebuilt, it is
    /// gone or no longer drawn): the caller lets its old level go.
    pub fn take(&mut self, idx: usize) -> Option<Fade> {
        self.fading.remove(&idx)
    }

    /// The fades over at `now`, taken away; every one when `all`.
    pub fn take_over(&mut self, now: Instant, all: bool) -> Vec<(usize, Fade)> {
        if self.fading.is_empty() {
            return Vec::new();
        }
        let over: Vec<usize> = self
            .fading
            .iter()
            .filter(|(_, f)| all || f.end <= now)
            .map(|(&idx, _)| idx)
            .collect();
        over.into_iter()
            .filter_map(|idx| self.fading.remove(&idx).map(|f| (idx, f)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mesh(lod: u8) -> GeomKey {
        GeomKey::Mesh {
            id: Uuid::from_u128(7),
            lod,
            alt: 0,
        }
    }

    #[test]
    fn only_another_level_of_the_same_shape_fades() {
        assert!(level_change(mesh(3), mesh(2)));
        assert!(level_change(mesh(0), mesh(3)));
        assert!(!level_change(mesh(2), mesh(2)));
        assert!(!level_change(
            mesh(2),
            GeomKey::Mesh {
                id: Uuid::from_u128(8),
                lod: 1,
                alt: 0,
            }
        ));
        // the high level as uploaded and its lighter version: the same shape
        let lighter = GeomKey::Mesh {
            id: Uuid::from_u128(7),
            lod: 3,
            alt: 1,
        };
        assert!(level_change(mesh(3), lighter) && level_change(lighter, mesh(3)));
        assert!(!level_change(lighter, lighter));
        // and a lighter one still, for an object drawn smaller
        let smaller = GeomKey::Mesh {
            id: Uuid::from_u128(7),
            lod: 3,
            alt: 2,
        };
        assert!(level_change(lighter, smaller) && level_change(smaller, lighter) && level_change(smaller, mesh(3)));
        let prim = |hash, lod| GeomKey::Prim { hash, lod };
        assert!(level_change(prim(1, 3), prim(1, 1)));
        assert!(!level_change(prim(1, 3), prim(2, 1)));
        let sculpt = |hash, lod| GeomKey::Sculpt { hash, lod };
        assert!(level_change(sculpt(5, 2), sculpt(5, 3)));
        // a Linden tree of the same species, as PR #3911 had it
        let tree = |species, lod| GeomKey::Tree { species, lod };
        assert!(level_change(tree(1, 3), tree(1, 2)));
        assert!(level_change(tree(1, 0), tree(1, 3)));
        assert!(!level_change(tree(1, 2), tree(1, 2)));
        assert!(!level_change(tree(1, 3), tree(2, 2)));
        // the placeholder of a sculpt, a flexible prim, grass: at once
        let placeholder = |lod| GeomKey::SculptPlaceholder { hash: 5, lod, part: 0 };
        assert!(!level_change(placeholder(2), sculpt(5, 3)));
        assert!(!level_change(sculpt(5, 2), placeholder(3)));
        let flexible = |lod| GeomKey::Flexible {
            id: Uuid::from_u128(1),
            hash: 1,
            lod,
        };
        assert!(!level_change(flexible(3), flexible(2)));
        let grass = |hash| GeomKey::Grass {
            id: Uuid::from_u128(2),
            hash,
        };
        assert!(!level_change(grass(1), grass(1)));
        assert!(!level_change(tree(1, 3), grass(1)));
        // another kind of geometry
        assert!(!level_change(prim(1, 3), sculpt(1, 2)));
    }

    #[test]
    fn a_finer_level_comes_at_once_a_coarser_one_past_the_margin() {
        // nothing shown yet, or a finer level: the Second Life viewer's
        assert_eq!(keep_finer(2, None, || unreachable!()), 2);
        assert_eq!(keep_finer(3, Some(1), || unreachable!()), 3);
        assert_eq!(keep_finer(2, Some(2), || unreachable!()), 2);
        // coarser, still within the margin: kept
        assert_eq!(keep_finer(2, Some(3), || 3), 3);
        // past it
        assert_eq!(keep_finer(2, Some(3), || 2), 2);
        // a jump of several levels stops where the margin allows
        assert_eq!(keep_finer(0, Some(3), || 1), 1);
        // never finer than shown, never coarser than the Second Life viewer's
        assert_eq!(keep_finer(1, Some(2), || 3), 2);
        assert_eq!(keep_finer(1, Some(2), || 0), 1);
    }

    /// With the real levels: leaving a threshold takes MARGIN more distance,
    /// coming back crosses it where the Second Life viewer does.
    #[test]
    fn the_margin_delays_only_the_coarser_level() {
        let (radius, factor, fov) = (2.0, 2.0, 60f32.to_radians());
        let level = |d: f32| super::super::lod_for(radius, d, factor, fov);
        let kept = |d: f32, shown: u8| keep_finer(level(d), Some(shown), || level(d / (1.0 + MARGIN)));
        // where the Second Life viewer leaves level 3
        let mut at = 1.0;
        while level(at) == 3 {
            at += 0.01;
        }
        assert_eq!(kept(at, 3), 3);
        assert_eq!(kept(at * (1.0 + MARGIN) - 0.05, 3), 3);
        assert_eq!(kept(at * (1.0 + MARGIN) + 0.05, 3), 2);
        // coming back from level 2: 3 as soon as the Second Life viewer's
        assert_eq!(kept(at - 0.01, 2), 3);
        assert_eq!(kept(at + 0.01, 2), 2);
    }

    #[test]
    fn a_fading_face_is_drawn_masked() {
        let face = |pass| CullFace {
            index_count: 3,
            first_index: 0,
            base_vertex: 0,
            object: 4,
            bits: pass | gpu_cull::FACE_FIRST,
            _pad: [0; 3],
        };
        let pass = |f: CullFace| f.bits & gpu_cull::pass::BITS;
        assert_eq!(pass(routed(face(gpu_cull::pass::OPAQUE))), gpu_cull::pass::MASK);
        assert_eq!(pass(routed(face(gpu_cull::pass::OPAQUE_2S))), gpu_cull::pass::MASK_2S);
        for kept in [
            gpu_cull::pass::MASK,
            gpu_cull::pass::MASK_2S,
            gpu_cull::pass::BLEND,
            gpu_cull::pass::HIDDEN,
            gpu_cull::pass::WATER_EXCLUSION,
        ] {
            assert_eq!(pass(routed(face(kept))), kept);
        }
        // the other bits stay
        assert_eq!(
            routed(face(gpu_cull::pass::OPAQUE)).bits & gpu_cull::FACE_FIRST,
            gpu_cull::FACE_FIRST
        );
        assert_eq!(routed(face(gpu_cull::pass::OPAQUE)).object, 4);
        // the level that goes says so, with the passes of the other
        let gone = leaving(face(gpu_cull::pass::OPAQUE));
        assert_eq!(gone.bits, routed(face(gpu_cull::pass::OPAQUE)).bits | gpu_cull::FACE_OLD_LEVEL);
        assert_eq!(routed(face(gpu_cull::pass::OPAQUE)).bits & gpu_cull::FACE_OLD_LEVEL, 0);
    }

    #[test]
    fn fades_end_when_their_time_is_over() {
        let now = Instant::now();
        let fade = |end| Fade {
            old_geom: mesh(3),
            old_faces: Vec::new(),
            old_tex: Vec::new(),
            start_ms: 1000,
            end,
        };
        let mut fades = LodFades::default();
        assert_eq!(fades.fade_in(1), None);
        assert!(fades.start(1, fade(now)).is_none());
        assert_eq!(fades.fade_in(1), Some(1000 | DrawRecord::LOD_FADE_IN));
        assert!(fades.old_faces(1).is_empty() && fades.old_faces(9).is_empty());
        assert!(fades.start(2, fade(now + duration())).is_none());
        assert!(fades.is_fading(1) && fades.is_fading(2));
        // a second change while one fades hands the first one back
        assert!(fades.start(2, fade(now + duration())).is_some());
        let over: Vec<usize> = fades.take_over(now, false).into_iter().map(|(i, _)| i).collect();
        assert_eq!(over, vec![1]);
        assert!(!fades.is_fading(1) && fades.is_fading(2));
        assert!(fades.take(2).is_some());
        assert!(fades.take(2).is_none());
        assert!(fades.start(3, fade(now + duration())).is_none());
        assert_eq!(fades.take_over(now, true).len(), 1);
        assert!(!fades.is_fading(3));
    }
}
