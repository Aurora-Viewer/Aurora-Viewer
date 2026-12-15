// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llvoavatar.cpp, newview/llvoavatar.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Avatar impostors, after LLVOAvatar::updateImpostor / needsImpostorUpdate
//! of the Second Life / Firestorm viewer (originally LGPL 2.1, Copyright (C) 2001-2024
//! Linden Research, Inc. and the Firestorm project): avatars beyond the
//! nearest RenderAvatarMaxNonImpostors are drawn as a card showing a picture
//! of them, taken from the camera and refreshed now and then (more often when
//! near, at once when the view turns or the avatar moves).

use aurora_render::{
    IMPOSTOR_CAPTURES, IMPOSTOR_FULLBRIGHT, IMPOSTOR_MAX_TILES, IMPOSTOR_PENDING, IMPOSTOR_TILE, IMPOSTOR_TILES, ImpostorCapture,
    ImpostorSprite,
};
use glam::Vec3;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

use super::blend_order::{self, BlendEntry};

/// Half size of the framed square around an avatar (m): body, hair, worn
/// objects.
const HALF: f32 = 1.4;
/// View turned by more than this since the picture: take a new one.
const MAX_ANGLE_COS: f32 = 0.9976; // 4°
/// The avatar moved by more than this: take a new one.
const MAX_MOVE: f32 = 0.3;
/// An impostor is posed again this long before its picture is due (s), so
/// that the frame that takes it has a fresh pose.
const POSE_LEAD: f32 = 0.05;

/// How impostors are posed. The Legacy Viewer animates an impostor only on
/// the frames that may refresh its picture (LLVOAvatar::computeNeedsUpdate,
/// every 32 to 64 frames, `updateMotions(HIDDEN_UPDATE)` in between); Aurora
/// posed every avatar in range at every frame, impostors included (about
/// half the skeletons posed at KB), and the anchors of all they wear with
/// them. Now an impostor keeps its last pose until its picture is nearly
/// due ([`Impostors::pose_can_wait`]); its animations still start and stop
/// on time. AURORA_IMPOSTOR_POSES=every poses them at every frame as
/// before; `alt` alternates the two ways by the second (one second in three
/// the old way).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoseMode {
    Picture,
    Every,
    Alternate,
}

pub fn pose_mode() -> PoseMode {
    static MODE: std::sync::OnceLock<PoseMode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("AURORA_IMPOSTOR_POSES").as_deref() {
        Ok("every") => PoseMode::Every,
        Ok("alt") => PoseMode::Alternate,
        _ => PoseMode::Picture,
    })
}

static EVERY_NOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether impostors are posed at every frame in this second (the old way).
pub fn pose_every_frame() -> bool {
    match pose_mode() {
        PoseMode::Every => true,
        PoseMode::Picture => false,
        PoseMode::Alternate => EVERY_NOW.load(std::sync::atomic::Ordering::Relaxed),
    }
}

/// `AURORA_IMPOSTOR_POSES=alt`: the way of second `n` (true: the old way),
/// the same seconds as `AURORA_MATERIAL_REBUILD=alt`. None without `alt`.
pub fn alternate_poses(n: u64) -> Option<bool> {
    (pose_mode() == PoseMode::Alternate).then(|| {
        let old = n.is_multiple_of(3);
        EVERY_NOW.store(old, std::sync::atomic::Ordering::Relaxed);
        old
    })
}

/// An avatar to draw as an impostor.
#[derive(Debug, Clone, Copy)]
pub struct Far {
    /// Object index.
    pub idx: usize,
    pub center: Vec3,
    pub distance: f32,
    pub in_view: bool,
    /// Over the complexity limit: its picture is its fullbright silhouette.
    pub silhouette: bool,
}

/// The avatars drawn in full, by slot (`len` slots): the `max` nearest of
/// `ranked` (sorted by distance, ours first), and, while Autotune holds
/// `max` under the user's limit `keep_within`, the avatars of `keep` (set to
/// always render fully, friends when friends are always shown fully) among
/// the `keep_within` nearest: Autotune never makes them impostors, as the
/// Legacy Viewer's Autotune spares them (LLVOAvatar::updateTooSlow). Their
/// silhouette rules (complexity, RLVa, "never render") still apply after.
pub fn in_full(ranked: &[(f32, usize)], len: usize, max: usize, keep: &HashSet<usize>, keep_within: usize) -> Vec<bool> {
    let max = max.max(1);
    let mut full = vec![false; len];
    for (rank, (_, i)) in ranked.iter().enumerate().take(keep_within.max(max)) {
        if (rank < max || keep.contains(i))
            && let Some(f) = full.get_mut(*i)
        {
            *f = true;
        }
    }
    full
}

/// Pixels an object of radius `radius` (m) covers in the picture of its
/// avatar: its textures are of no use finer than that.
pub fn picture_pixels(radius: f32) -> f32 {
    radius / HALF * IMPOSTOR_TILE as f32
}

#[derive(Debug, Clone, Copy)]
struct State {
    tile: u32,
    /// Picture taken: when, from which direction, of which center.
    taken: Option<(Instant, Vec3, Vec3)>,
    /// The world axis the picture's up was built from (`up_axis`).
    up_axis: Vec3,
    /// The picture's own up (`card_axes`).
    up: Vec3,
    /// The picture shows the silhouette (`Far::silhouette` when taken).
    silhouette: bool,
    seen: Instant,
}

#[derive(Default)]
pub struct Impostors {
    states: HashMap<usize, State>,
    free: Vec<u32>,
    capacity: u32,
}

/// This frame's impostor work: avatars to picture (slot in the captures)
/// and the cards to draw.
pub struct Plan {
    /// Avatar object index -> capture slot.
    pub capture: HashMap<usize, usize>,
    pub captures: Vec<ImpostorCapture>,
    pub sprites: Vec<ImpostorSprite>,
}

/// Picture period: near avatars more often (LL refreshes impostors on a
/// period that grows with distance).
fn period(distance: f32) -> f32 {
    (0.15 + distance / 60.0).min(1.0)
}

impl Impostors {
    /// Whether impostor `a` (as the last frame's lists saw it) can keep the
    /// pose it was given at `posed` in this frame: posed less than its
    /// picture period ago, and, in view, its picture still good (taken less
    /// than a period ago, from about the same direction, at the same place,
    /// as what it is now). Otherwise this frame may take its picture.
    pub fn pose_can_wait(&self, a: &Far, eye: Vec3, posed: Instant, now: Instant) -> bool {
        let wait = period(a.distance) - POSE_LEAD;
        if now.duration_since(posed).as_secs_f32() >= wait {
            return false;
        }
        if !a.in_view {
            return true;
        }
        let Some(s) = self.states.get(&a.idx) else {
            return false;
        };
        let Some((at, d, c)) = s.taken else {
            return false;
        };
        let dir = (a.center - eye).normalize_or(Vec3::X);
        s.silhouette == a.silhouette
            && dir.dot(d) >= MAX_ANGLE_COS
            && a.center.distance(c) <= MAX_MOVE
            && now.duration_since(at).as_secs_f32() < wait
    }

    /// `avatars`: the avatars to draw as impostors.
    pub fn plan(&mut self, avatars: &[Far], eye: Vec3, now: Instant) -> Plan {
        if self.capacity == 0 {
            self.capacity = IMPOSTOR_TILES;
            self.free = (0..IMPOSTOR_TILES).rev().collect();
        }
        // LLVOAvatar::updateImpostors (indra/newview/llvoavatar.cpp) only
        // pictures visible avatars. Cached offscreen pictures are expendable.
        let visible: HashSet<usize> = avatars.iter().filter(|a| a.in_view).map(|a| a.idx).collect();
        // Forget absent or offscreen avatars after five seconds. A visible
        // picture survives long frames and is never evicted for a refresh.
        let free = &mut self.free;
        self.states.retain(|idx, s| {
            let keep = visible.contains(idx) || now.duration_since(s.seen).as_secs_f32() < 5.0;
            if !keep {
                free.push(s.tile);
            }
            keep
        });
        let mut wanted: Vec<(f32, usize)> = Vec::new();
        let mut in_view: Vec<&Far> = avatars.iter().filter(|a| a.in_view).collect();
        in_view.sort_by(|a, b| a.distance.total_cmp(&b.distance).then(a.idx.cmp(&b.idx)));
        for a in &in_view {
            let Far { idx, center, distance, .. } = **a;
            if !self.states.contains_key(&idx) {
                if self.free.is_empty() {
                    let victim = self
                        .states
                        .iter()
                        .filter(|(i, _)| !visible.contains(i))
                        .min_by_key(|(i, s)| (s.seen, **i))
                        .map(|(&i, _)| i);
                    if let Some(victim) = victim {
                        if let Some(s) = self.states.remove(&victim) {
                            self.free.push(s.tile);
                        }
                    } else if self.capacity < IMPOSTOR_MAX_TILES {
                        let next = (self.capacity * 2).min(IMPOSTOR_MAX_TILES);
                        self.free.extend((self.capacity..next).rev());
                        self.capacity = next;
                    }
                }
                let Some(tile) = self.free.pop() else {
                    continue; // Memory budget reached: a silhouette below, never full geometry.
                };
                self.states.insert(
                    idx,
                    State {
                        tile,
                        taken: None,
                        up_axis: Vec3::Z,
                        up: Vec3::Z,
                        silhouette: a.silhouette,
                        seen: now,
                    },
                );
            }
            let Some(s) = self.states.get_mut(&idx) else {
                continue;
            };
            s.seen = now;
            let dir = (center - eye).normalize_or(Vec3::X);
            let stale = match s.taken {
                None => f32::INFINITY,
                // it went over the complexity limit, or back under it: its
                // picture shows what it no longer is
                Some(_) if s.silhouette != a.silhouette => f32::INFINITY,
                Some((at, d, c)) => {
                    let age = now.duration_since(at).as_secs_f32();
                    if dir.dot(d) < MAX_ANGLE_COS || center.distance(c) > MAX_MOVE {
                        age + 10.0
                    } else if age > period(distance) {
                        age
                    } else {
                        continue;
                    }
                }
            };
            wanted.push((stale, idx));
        }
        // the stalest first
        wanted.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut plan = Plan {
            capture: HashMap::new(),
            captures: Vec::new(),
            sprites: Vec::new(),
        };
        for (_, idx) in wanted.into_iter().take(IMPOSTOR_CAPTURES) {
            let Some(a) = avatars.iter().find(|a| a.idx == idx) else {
                continue;
            };
            let Some(s) = self.states.get_mut(&idx) else {
                continue;
            };
            let center = a.center;
            let dir = (center - eye).normalize_or(Vec3::X);
            s.up_axis = up_axis(dir);
            let (_, up) = axes(dir, s.up_axis);
            s.up = up;
            let eye_c = center - dir * (HALF + 1.0);
            s.taken = Some((now, dir, center));
            s.silhouette = a.silhouette;
            plan.capture.insert(idx, plan.captures.len());
            plan.captures.push(ImpostorCapture {
                tile: s.tile,
                eye: eye_c,
                view: glam::camera::rh::view::look_at_mat4(eye_c, center, up),
                half: HALF,
                depth: 2.0 * HALF + 2.0,
                opaque: Vec::new(),
                blend: Vec::new(),
            });
        }
        // A card for every visible impostor, even before its first capture
        // or beyond the memory budget. Existing pictures survive refreshes.
        // The card faces the camera at every frame, as the impostor of
        // LLVOAvatar::renderImpostor (Second Life viewer,
        // indra/newview/llvoavatar.cpp; Firestorm and Alchemy the same)
        // takes its axes from the camera when it is drawn. Aurora kept the
        // axes of the picture until the next one: in a crowd the pictures
        // are taken two a frame, a camera that turns around it leaves them
        // tens of degrees behind, and each card then stood slanted and
        // jumped by that much at its next picture.
        for a in in_view {
            let s = self.states.get(&a.idx).filter(|s| s.taken.is_some());
            let dir = (a.center - eye).normalize_or(Vec3::X);
            let (right, up) = s.map_or_else(|| axes(dir, up_axis(dir)), |s| card_axes(dir, s.up_axis, s.up));
            plan.sprites.push(ImpostorSprite {
                center: a.center.to_array(),
                tile: s.map_or(IMPOSTOR_PENDING | IMPOSTOR_FULLBRIGHT, |s| {
                    s.tile | if s.silhouette { IMPOSTOR_FULLBRIGHT } else { 0 }
                }),
                right: (right * HALF).to_array(),
                up: (up * HALF).to_array(),
            });
        }
        plan
    }
}

/// The world axis a view along `dir` builds its up from: Z, or Y where the
/// view is too steep for it.
fn up_axis(dir: Vec3) -> Vec3 {
    if dir.z.abs() > 0.95 { Vec3::Y } else { Vec3::Z }
}

/// The right and up axes of a picture or a card seen along `dir`. A card
/// keeps the `up_axis` of its picture, so that the picture is not turned on
/// it where a view from above passes from one axis to the other.
fn axes(dir: Vec3, up_axis: Vec3) -> (Vec3, Vec3) {
    let right = dir.cross(up_axis).normalize_or(Vec3::X);
    (right, right.cross(dir))
}

/// From how steep a view along a picture's up axis its card leaves that
/// axis for the picture's own up, and where it has left it (the cosine
/// between the two; a picture is taken with the other axis from 0.95).
const CARD_STEEP: (f32, f32) = (0.95, 0.985);

/// The right and up axes of the card of a picture taken with `up_axis`,
/// whose own up was `pictured_up`, seen along `dir`: upright by its axis
/// (`axes`), as long as that agrees with the picture. A view that passes
/// along the axis before the next picture reverses the axes built from it,
/// and a small step of the camera turned the kept picture half a turn:
/// there (from 18° of the axis, wholly from 10°), and wherever the axis
/// would stand the picture more than a quarter turn from how it was taken
/// (from 60°), the card keeps the picture's own up, laid on the view's
/// plane, and turns from one to the other in between. Seen from that
/// close to its axis a picture shows the avatar from over its head, which
/// stays as it lies whichever side the view comes from; past it the card
/// keeps that until its next picture, which is due, and stands upright by
/// the axis again from it. (Looked along its own up, a picture a quarter
/// turn behind, it has none on the view's plane: the axis's is taken.)
fn card_axes(dir: Vec3, up_axis: Vec3, pictured_up: Vec3) -> (Vec3, Vec3) {
    let (right, up) = axes(dir, up_axis);
    // (within 0.06° of the picture's own up, what is left of it on the
    // view's plane is rounding, of no direction)
    let on_plane = pictured_up - dir * pictured_up.dot(dir);
    if on_plane.length_squared() < 1e-6 {
        return (right, up);
    }
    let kept = on_plane.normalize();
    let steep = smoothstep(CARD_STEEP.0, CARD_STEEP.1, dir.dot(up_axis).abs());
    // (from 60° apart, wholly at 90°)
    let apart = 1.0 - smoothstep(0.0, 0.5, up.dot(kept));
    let by = steep.max(apart);
    if by <= 0.0 {
        return (right, up);
    }
    let up = up.lerp(kept, by).normalize_or(kept);
    (dir.cross(up), up)
}

fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The direction a picture is taken along, from its view.
pub fn forward(capture: &ImpostorCapture) -> Vec3 {
    -capture.view.row(2).truncate()
}

/// The blended draws of the pictured avatars, each with the place of its
/// picture in `captures`, given to their pictures in the order the scene
/// draws them when the avatar is drawn in full (`blend_order::sort`: the
/// rigged meshes in their attachment order, then the other faces back to
/// front, by the depths `blend_order::filed_at` gives them along the
/// picture's own direction). The picture blends the faint texels of these
/// faces writing no depth, so their order is what mixes the layers of a
/// hair: the order they are gathered in, the scene's objects', is not the
/// one the hair is made for.
pub fn add_blend(captures: &mut [ImpostorCapture], mut entries: Vec<(usize, BlendEntry)>) {
    entries.sort_by_key(|(slot, _)| *slot);
    for of_picture in entries.chunk_by(|a, b| a.0 == b.0) {
        let Some(c) = captures.get_mut(of_picture[0].0) else {
            continue;
        };
        let mut faces: Vec<BlendEntry> = of_picture.iter().map(|(_, e)| *e).collect();
        blend_order::sort(&mut faces, true);
        c.blend.extend(faces.iter().map(|e| e.cmd));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_render::DrawCmd;
    use std::time::Duration;

    #[test]
    fn autotune_spares_the_avatars_kept_in_full_within_the_users_limit() {
        // ours (slot 0) first, then slots 1..=9 by distance
        let ranked: Vec<(f32, usize)> = std::iter::once((-1.0, 0)).chain((1..10).map(|i| (i as f32, i))).collect();
        let none = HashSet::new();
        // no Autotune: the nearest `max`, ours included
        let full = in_full(&ranked, 10, 4, &none, 0);
        assert_eq!(full.iter().filter(|f| **f).count(), 4);
        assert!(full[0] && full[3] && !full[4]);
        // Autotune at 3 of the user's 8: a kept avatar at rank 6 stays in
        // full, one at rank 9 (beyond the user's own limit) does not
        let keep: HashSet<usize> = [6, 9].into_iter().collect();
        let full = in_full(&ranked, 10, 3, &keep, 8);
        assert!(full[0] && full[1] && full[2], "ours and the two nearest");
        assert!(full[6], "kept in full");
        assert!(!full[9], "beyond the user's own limit: as without Autotune");
        assert!(!full[4] && !full[5], "the others become impostors");
        // at least ours, whatever the limit; a slot out of range is ignored
        let full = in_full(&[(-1.0, 0), (1.0, 7)], 3, 0, &none, 0);
        assert_eq!(full, vec![true, false, false]);
    }

    fn far(idx: usize, silhouette: bool) -> Far {
        Far {
            idx,
            center: Vec3::new(20.0, 0.0, 1.0),
            distance: 20.0,
            in_view: true,
            silhouette,
        }
    }

    #[test]
    fn an_impostor_keeps_its_pose_until_its_picture_is_nearly_due() {
        let mut imp = Impostors::default();
        let t0 = Instant::now();
        let a = far(1, false);
        let eye = Vec3::new(0.0, -30.0, 1.0);
        // never pictured: posed
        assert!(!imp.pose_can_wait(&a, eye, t0, t0));
        let plan = imp.plan(&[a], eye, t0);
        assert!(plan.capture.contains_key(&1));
        let p = period(a.distance);
        let soon = t0 + std::time::Duration::from_secs_f32(p * 0.5);
        assert!(imp.pose_can_wait(&a, eye, t0, soon));
        // its picture is nearly due, or its pose too old
        let late = t0 + std::time::Duration::from_secs_f32(p - POSE_LEAD * 0.5);
        assert!(!imp.pose_can_wait(&a, eye, t0, late));
        // the view turned: the plan takes it at once
        let turned = Vec3::new(10.0, -30.0, 1.0);
        assert!(!imp.pose_can_wait(&a, turned, t0, soon));
        // it moved
        let moved = Far {
            center: a.center + Vec3::X,
            ..a
        };
        assert!(!imp.pose_can_wait(&moved, eye, t0, soon));
        // out of view: only its pose's age counts
        let hidden = Far { in_view: false, ..moved };
        assert!(imp.pose_can_wait(&hidden, turned, t0, soon));
        assert!(!imp.pose_can_wait(&hidden, turned, t0, late));
    }

    #[test]
    fn a_picture_is_taken_again_when_the_avatar_becomes_a_silhouette() {
        let mut imp = Impostors::default();
        let t0 = Instant::now();
        let plan = imp.plan(&[far(7, false)], Vec3::ZERO, t0);
        assert_eq!(plan.capture.get(&7), Some(&0));
        assert_eq!(plan.sprites[0].tile & IMPOSTOR_FULLBRIGHT, 0);
        // a moment later, well within its period: the picture is kept
        let t1 = t0 + Duration::from_millis(50);
        assert!(imp.plan(&[far(7, false)], Vec3::ZERO, t1).captures.is_empty());
        // over the complexity limit: pictured at once, and its card is
        // marked fullbright with the picture that shows the silhouette
        let plan = imp.plan(&[far(7, true)], Vec3::ZERO, t1);
        assert_eq!(plan.captures.len(), 1);
        assert_eq!(plan.sprites[0].tile & IMPOSTOR_FULLBRIGHT, IMPOSTOR_FULLBRIGHT);
        assert_eq!(plan.sprites[0].tile & !IMPOSTOR_FULLBRIGHT, plan.captures[0].tile);
        // and back under the limit
        let plan = imp.plan(&[far(7, false)], Vec3::ZERO, t1);
        assert_eq!(plan.captures.len(), 1);
        assert_eq!(plan.sprites[0].tile & IMPOSTOR_FULLBRIGHT, 0);
    }

    #[test]
    fn a_card_keeps_the_flag_of_its_picture_until_the_next_one() {
        let mut imp = Impostors::default();
        let t0 = Instant::now();
        // more avatars turn into silhouettes than pictures are taken in a frame
        let n = IMPOSTOR_CAPTURES + 1;
        let before: Vec<Far> = (0..n).map(|i| far(i, false)).collect();
        let mut t = t0;
        while imp
            .plan(&before, Vec3::ZERO, t)
            .sprites
            .iter()
            .filter(|s| s.tile & IMPOSTOR_PENDING == 0)
            .count()
            < n
        {
            t += Duration::from_millis(1);
        }
        let after: Vec<Far> = (0..n).map(|i| far(i, true)).collect();
        let plan = imp.plan(&after, Vec3::ZERO, t);
        assert_eq!(plan.captures.len(), IMPOSTOR_CAPTURES);
        let marked = plan.sprites.iter().filter(|s| s.tile & IMPOSTOR_FULLBRIGHT != 0).count();
        assert_eq!(marked, IMPOSTOR_CAPTURES, "the avatar not pictured yet still shows its old picture");
    }

    #[test]
    fn offscreen_avatars_do_not_reserve_picture_slots() {
        let mut imp = Impostors::default();
        let mut crowd: Vec<_> = (0..200)
            .map(|i| Far {
                in_view: false,
                ..far(i, false)
            })
            .collect();
        crowd.push(far(200, false));
        let plan = imp.plan(&crowd, Vec3::ZERO, Instant::now());
        assert_eq!(plan.capture.len(), 1);
        assert!(plan.capture.contains_key(&200));
        assert_eq!(plan.sprites.len(), 1);
        assert_eq!(imp.states.len(), 1);
        assert_eq!(imp.capacity, IMPOSTOR_TILES);
    }

    #[test]
    fn a_camera_turn_reclaims_offscreen_slots_before_growing() {
        let mut imp = Impostors::default();
        let t = Instant::now();
        let mut crowd: Vec<_> = (0..IMPOSTOR_TILES as usize).map(|i| far(i, false)).collect();
        imp.plan(&crowd, Vec3::ZERO, t);
        for a in &mut crowd {
            a.in_view = false;
        }
        crowd.push(far(1000, false));
        let plan = imp.plan(&crowd, Vec3::ZERO, t + Duration::from_millis(1));
        assert!(plan.capture.contains_key(&1000));
        assert_eq!(plan.sprites.len(), 1);
        assert_eq!(plan.sprites[0].tile & IMPOSTOR_PENDING, 0);
        assert_eq!(imp.capacity, IMPOSTOR_TILES);
    }

    #[test]
    fn more_than_one_page_of_visible_impostors_all_receive_distinct_pictures() {
        let mut imp = Impostors::default();
        let crowd: Vec<_> = (0..96).map(|i| far(i, false)).collect();
        let mut t = Instant::now();
        for _ in 0..48 {
            let plan = imp.plan(&crowd, Vec3::ZERO, t);
            assert_eq!(plan.sprites.len(), crowd.len(), "waiting avatars still have a card");
            assert!(plan.captures.len() <= IMPOSTOR_CAPTURES);
            t += Duration::from_millis(1);
        }
        let plan = imp.plan(&crowd, Vec3::ZERO, t);
        assert!(plan.sprites.iter().all(|s| s.tile & IMPOSTOR_PENDING == 0));
        let tiles: HashSet<_> = plan.sprites.iter().map(|s| s.tile).collect();
        assert_eq!(tiles.len(), crowd.len());
        assert_eq!(imp.capacity, 128);
        // A changed view refreshes only two pictures, keeping all the others.
        let turned = imp.plan(&crowd, Vec3::new(0.0, 30.0, 0.0), t);
        assert_eq!(turned.captures.len(), IMPOSTOR_CAPTURES);
        assert!(turned.sprites.iter().all(|s| s.tile & IMPOSTOR_PENDING == 0));
    }

    #[test]
    fn excess_visible_avatars_keep_a_card_without_exceeding_the_memory_budget() {
        let mut imp = Impostors::default();
        let crowd: Vec<_> = (0..IMPOSTOR_MAX_TILES as usize + 10).map(|i| far(i, false)).collect();
        let plan = imp.plan(&crowd, Vec3::ZERO, Instant::now());
        assert_eq!(imp.capacity, IMPOSTOR_MAX_TILES);
        assert_eq!(imp.states.len(), IMPOSTOR_MAX_TILES as usize);
        assert_eq!(plan.sprites.len(), crowd.len());
        assert_eq!(
            plan.sprites.iter().filter(|s| s.tile & IMPOSTOR_PENDING == 0).count(),
            IMPOSTOR_CAPTURES
        );
        assert!(plan.captures.iter().all(|c| c.tile < IMPOSTOR_MAX_TILES));
    }

    #[test]
    fn textures_are_wanted_as_fine_as_the_picture_shows_them() {
        // the framed square is a tile wide
        assert_eq!(picture_pixels(HALF), IMPOSTOR_TILE as f32);
        assert_eq!(picture_pixels(HALF / 4.0), IMPOSTOR_TILE as f32 / 4.0);
    }

    fn picture() -> ImpostorCapture {
        ImpostorCapture {
            tile: 0,
            eye: Vec3::ZERO,
            view: glam::Mat4::IDENTITY,
            half: HALF,
            depth: 1.0,
            opaque: Vec::new(),
            blend: Vec::new(),
        }
    }

    /// A blended face of the object `record`; a rigged mesh with the
    /// attachment point and the local id of its linkset's root.
    fn blended(record: u32, distance: f32, worn: Option<(u8, u32)>) -> BlendEntry {
        BlendEntry {
            distance,
            cmd: DrawCmd {
                index_count: 3,
                first_index: 0,
                base_vertex: 0,
                record,
                bounds: [0.0; 4],
            },
            glow: false,
            double_sided: false,
            rigged: worn.is_some(),
            object: record,
            face: 0,
            rig: worn.map(|(point, root)| blend_order::RigOrder {
                skeleton: 0,
                point,
                root,
                local: root,
                face_detail: false,
            }),
        }
    }

    #[test]
    fn a_card_faces_the_camera_at_every_frame_between_two_pictures() {
        let mut imp = Impostors::default();
        let t0 = Instant::now();
        let a = far(0, false);
        assert_eq!(imp.plan(&[a], Vec3::ZERO, t0).captures.len(), 1);
        // a frame later the camera has stepped aside, by less than a new
        // picture asks for (2.9°)
        let eye = Vec3::new(0.0, 1.0, 0.0);
        let plan = imp.plan(&[a], eye, t0 + Duration::from_millis(8));
        assert!(plan.captures.is_empty(), "the picture is still good");
        let dir = (a.center - eye).normalize();
        let (right, up) = (Vec3::from_array(plan.sprites[0].right), Vec3::from_array(plan.sprites[0].up));
        assert!(right.dot(dir).abs() < 1e-4 && up.dot(dir).abs() < 1e-4, "{right:?} {up:?} {dir:?}");
        assert!((right.length() - HALF).abs() < 1e-4 && (up.length() - HALF).abs() < 1e-4);
        assert!(up.z > 0.0, "upright: {up:?}");
    }

    #[test]
    fn a_card_seen_from_above_turns_without_a_jump_where_the_up_axis_changes() {
        let mut imp = Impostors::default();
        let t0 = Instant::now();
        let a = far(0, false);
        // pictured from steeply above, just under the slope where a picture
        // takes its other up axis, then seen from just over it (2.7° apart)
        let from = |d: Vec3| a.center - d.normalize() * a.distance;
        let first = imp.plan(&[a], from(Vec3::new(0.3412, 0.0, 0.94)), t0);
        assert_eq!(first.captures.len(), 1);
        let eye = from(Vec3::new(0.2966, 0.0, 0.955));
        let plan = imp.plan(&[a], eye, t0 + Duration::from_millis(8));
        assert!(plan.captures.is_empty(), "the picture is still good");
        let dir = (a.center - eye).normalize();
        let (was, right) = (Vec3::from_array(first.sprites[0].right), Vec3::from_array(plan.sprites[0].right));
        let up = Vec3::from_array(plan.sprites[0].up);
        assert!(
            right.dot(dir).abs() < 1e-4 && up.dot(dir).abs() < 1e-4,
            "faces the camera: {right:?} {up:?} {dir:?}"
        );
        assert!(
            right.dot(was) > 0.99 * HALF * HALF,
            "the picture is not turned on its card: {was:?} {right:?}"
        );
    }

    /// The up of a picture taken along `d`, and the axis it was built from.
    fn pictured(d: Vec3) -> (Vec3, Vec3) {
        let axis = up_axis(d.normalize());
        (axis, axes(d.normalize(), axis).1)
    }

    #[test]
    fn a_kept_card_is_not_turned_over_where_the_view_passes_its_up_axis() {
        // pictured from steeply above, then seen from each side of the
        // vertical, 1.1° apart, before its next picture
        let (axis, up) = pictured(Vec3::new(0.3412, 0.0, 0.94));
        assert_eq!(axis, Vec3::Z);
        let (before, _) = card_axes(Vec3::new(0.01, 0.0, 1.0).normalize(), axis, up);
        let (after, _) = card_axes(Vec3::new(-0.01, 0.0, 1.0).normalize(), axis, up);
        assert!(before.dot(after) > 0.99, "{before:?} {after:?}");
    }

    #[test]
    fn a_kept_card_turns_by_little_at_a_time_as_the_view_passes_over_it() {
        // the view passes 0.2° beside the vertical and goes on down the
        // other side, in steps of a ninth of a degree
        let (axis, up0) = pictured(Vec3::new(0.3412, 0.0, 0.94));
        let mut last: Option<Vec3> = None;
        let mut x = 0.36_f32;
        while x > -0.9 {
            let dir = Vec3::new(x, 0.004, 1.0).normalize();
            let (right, up) = card_axes(dir, axis, up0);
            assert!(right.dot(dir).abs() < 1e-4 && up.dot(dir).abs() < 1e-4, "faces the view at {x}");
            assert!((right.length() - 1.0).abs() < 1e-4 && (up.length() - 1.0).abs() < 1e-4, "at {x}");
            if let Some(was) = last {
                assert!(
                    up.dot(was) > 0.995,
                    "turned by {:.1}° at {x}",
                    up.dot(was).clamp(-1.0, 1.0).acos().to_degrees()
                );
            }
            last = Some(up);
            x -= 0.002;
        }
    }

    #[test]
    fn a_kept_card_keeps_its_size_where_the_view_runs_along_its_pictures_up() {
        // pictured from 45° below, then seen a quarter turn further, along
        // the picture's own up: what is left of it on the view's plane is
        // rounding, of no direction
        let center = Vec3::splat(16.0);
        let pictured_from = (center - Vec3::new(1.857_864_4, 16.0, 1.857_864_4)).normalize();
        let (axis, up0) = pictured(pictured_from);
        for eye in [
            Vec3::new(30.142_134, 16.0, 1.857_866_3),
            Vec3::new(30.142_136, 16.0, 1.857_864_4),
            Vec3::new(30.14, 16.0, 1.857_864_4),
        ] {
            let dir = (center - eye).normalize();
            let (right, up) = card_axes(dir, axis, up0);
            assert!(
                (right.length() - 1.0).abs() < 1e-3 && (up.length() - 1.0).abs() < 1e-3,
                "{right:?} {up:?}"
            );
            assert!(right.dot(dir).abs() < 1e-3 && up.dot(dir).abs() < 1e-3 && right.dot(up).abs() < 1e-3);
        }
    }

    #[test]
    fn a_kept_card_stands_upright_as_before_away_from_its_up_axis() {
        // an orbit 30° above the horizon, the picture 30° behind the view
        let dir_at = |azimuth: f32| {
            let (s, c) = azimuth.to_radians().sin_cos();
            Vec3::new(c * 0.866, s * 0.866, -0.5)
        };
        let (axis, up) = pictured(dir_at(0.0));
        assert_eq!(card_axes(dir_at(30.0), axis, up), axes(dir_at(30.0), axis));
        // and seen from the other side, its picture still to take
        let (_, up) = card_axes(dir_at(180.0), axis, up);
        assert!(up.z > 0.8, "upright: {up:?}");
    }

    #[test]
    fn a_picture_looks_along_the_direction_it_was_taken_from() {
        let (eye, center) = (Vec3::new(3.0, -4.0, 1.5), Vec3::new(1.0, 2.0, 1.0));
        let dir = (center - eye).normalize();
        let capture = ImpostorCapture {
            eye,
            view: glam::camera::rh::view::look_at_mat4(eye, center, Vec3::Z),
            ..picture()
        };
        assert!((forward(&capture) - dir).length() < 1e-5, "{:?} {dir:?}", forward(&capture));
    }

    #[test]
    fn a_picture_blends_its_faces_in_the_order_the_scene_draws_them() {
        let mut captures = vec![picture(), picture()];
        // gathered in the order of the scene's objects: an unrigged prim
        // near the eye, one behind it, a hair worn on the skull (point 2)
        // and a collar worn after it on the chest (point 1), then the other
        // picture's two prims, the near one first
        let gathered = vec![
            (0, blended(1, 3.0, None)),
            (1, blended(7, 2.0, None)),
            (0, blended(2, 4.0, None)),
            (0, blended(3, 3.5, Some((1, 50)))),
            (0, blended(4, 3.5, Some((2, 40)))),
            (0, blended(5, 3.5, Some((2, 60)))),
            (1, blended(8, 6.0, None)),
        ];
        add_blend(&mut captures, gathered);
        let records = |c: &ImpostorCapture| c.blend.iter().map(|d| d.record).collect::<Vec<_>>();
        // the rigged first: the last attachment point first and, on one
        // point, the last attached first; then the others back to front
        assert_eq!(records(&captures[0]), [5, 4, 3, 2, 1]);
        assert_eq!(records(&captures[1]), [8, 7]);
        // a place no picture has is left out
        add_blend(&mut captures, vec![(2, blended(9, 1.0, None))]);
        assert_eq!(captures.iter().map(|c| c.blend.len()).sum::<usize>(), 7);
    }
}
