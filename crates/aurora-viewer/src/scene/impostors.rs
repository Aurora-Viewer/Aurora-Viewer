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
use super::{CullView, ObjGpu, Scene};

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
    /// One of the avatar's face records, for camera clicks only.
    pub record: u32,
    /// Where it is drawn (`ObjGpu::body_place`): its picture's middle.
    pub center: Vec3,
    pub distance: f32,
    pub in_view: bool,
    /// Over the complexity limit: its picture is its fullbright silhouette.
    pub silhouette: bool,
}

/// Orders `avatars` (distance, slot) for `in_full`: those `in_view` first,
/// then those out of the view, each group by distance. Like the Second Life
/// viewer and Firestorm (LLVOAvatar::cullAvatarsByPixelArea sorts the visible
/// avatars first and gives a rank only to those whose drawable is visible),
/// an avatar behind the camera takes no place among the fully rendered ones.
/// Ours has a negative distance and is passed as in view: it stays first.
pub fn rank(avatars: &mut [(f32, usize)], in_view: impl Fn(usize) -> bool) {
    avatars.sort_by_cached_key(|&(d, i)| (!in_view(i), OrderedDistance(d)));
}

/// A distance with a total order, for `rank`'s sort key.
#[derive(Clone, Copy, PartialEq)]
struct OrderedDistance(f32);

impl Eq for OrderedDistance {}

impl PartialOrd for OrderedDistance {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for OrderedDistance {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// The avatars drawn in full, by slot (`len` slots): the first `max` of
/// `ranked` (ordered by `rank`: ours, those in view, then the others), and,
/// while Autotune holds `max` under the user's limit `keep_within`, the
/// avatars of `keep` (set to always render fully, friends when friends are
/// always shown fully) among the `keep_within` nearest, in view or not:
/// Autotune never makes them impostors, as the Autotune of the Second Life
/// viewer and Firestorm spares them (LLVOAvatar::updateTooSlow). Both count
/// against one budget, the user's own limit: Autotune never draws more
/// avatars in full than the user set (settings/autotune.rs), so the kept
/// ones are placed first and the places of `max` stop at that limit. Their
/// silhouette rules (complexity, RLVa, "never render") still apply after.
pub fn in_full(ranked: &[(f32, usize)], len: usize, max: usize, keep: &HashSet<usize>, keep_within: usize) -> Vec<bool> {
    let max = max.max(1);
    let mut full = vec![false; len];
    let mut budget = max;
    let mut count = 0;
    if keep_within > max && !keep.is_empty() {
        budget = keep_within;
        // (the window Autotune spares stays the nearest by distance, ours
        // first at -1: `rank`'s view order must not push a kept avatar
        // behind the camera out of it)
        let mut nearest: Vec<(f32, usize)> = ranked.to_vec();
        nearest.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, i) in nearest.iter().take(keep_within) {
            if keep.contains(i)
                && let Some(f) = full.get_mut(*i)
                && !*f
            {
                *f = true;
                count += 1;
            }
        }
    }
    // (ours, first in `ranked` and at -1 in the window, is kept or finds a
    // place: the other kept ones fill at most the window less ours)
    for (_, i) in ranked.iter().take(max) {
        if count >= budget {
            break;
        }
        if let Some(f) = full.get_mut(*i)
            && !*f
        {
            *f = true;
            count += 1;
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
    /// The view its card was drawn along at the frame before, and its up
    /// (`card_axes`).
    card: Option<(Vec3, Vec3)>,
    /// The picture shows the silhouette (`Far::silhouette` when taken).
    silhouette: bool,
    seen: Instant,
}

#[derive(Default)]
pub struct Impostors {
    states: HashMap<usize, State>,
    free: Vec<u32>,
    capacity: u32,
    /// Wearer of the object on which the camera is focused.
    pub(super) focus: Option<usize>,
}

impl Scene {
    /// The same restrictions apply to granting a full slot and to
    /// selecting a resident by clicking their picture with the camera.
    pub(super) fn ready_for_focus(&self, idx: usize) -> bool {
        let g = &self.gpu[idx];
        !g.faces.is_empty()
            && !g.hidden
            && !g.unseen
            && !g.parcel_hidden
            && !g.rlva_hidden
            && !self.loading.indices.contains(&idx)
            && !self.defers_avatar(idx)
            && !self.too_complex.contains(&idx)
    }

    /// The original distance order also feeds Autotune's counts. Reorder a
    /// separate list so people behind the camera do not take the places of
    /// the people in view (`rank`, as the Second Life viewer and Firestorm do,
    /// Aurora issue 5184); on modest cards a focus also uses one of those
    /// places and people not ready yet wait. Mesh detail adapts separately.
    /// There is only one full-avatar limit.
    pub(super) fn full_avatars(&self, avatars: &[(f32, usize)], view: &CullView) -> Vec<bool> {
        let adaptive = self.geometry_pressure != 0;
        // (with a place for everyone, their order changes nothing)
        let worn = if avatars.len() > self.max_avatars {
            self.worn_in_view(view)
        } else {
            Default::default()
        };
        let in_view = |i: usize| Some(i) == self.agent_idx || self.gpu.get(i).is_some_and(|g| g.body_in_view(view)) || worn.contains(&i);
        let mut ranked: Vec<(f32, usize)> = if !adaptive && self.loading.deferred.is_empty() {
            avatars.to_vec()
        } else {
            avatars
                .iter()
                .copied()
                .filter(|&(_, i)| {
                    if adaptive && Some(i) != self.agent_idx {
                        !self.loading.blocks(i, self.hide_loading)
                    } else {
                        !self.defers_avatar(i)
                    }
                })
                .collect()
        };
        if adaptive {
            // Stable, so each group keeps its distance order. The
            // camera can focus on the wearer through an attachment.
            ranked.sort_by_cached_key(|&(d, i)| {
                if Some(i) == self.agent_idx {
                    return 0;
                }
                if d >= self.draw_distance || !self.ready_for_focus(i) {
                    return 3;
                }
                if Some(i) == self.impostors.focus {
                    1
                } else if in_view(i) {
                    2
                } else {
                    3
                }
            });
        } else {
            rank(&mut ranked, in_view);
        }
        in_full(
            &ranked,
            self.gpu.len(),
            self.max_avatars,
            &self.avatar_keep_full,
            self.avatar_keep_full_within,
        )
    }

    /// How far avatar `i` is from the eye, for its rank: ours comes first.
    pub(super) fn avatar_distance(&self, i: usize, g: &ObjGpu, eye: Vec3) -> f32 {
        if Some(i) == self.agent_idx {
            -1.0
        } else {
            g.body_place().distance(eye)
        }
    }

    /// The avatars of `avatars` (distance, slot) drawn as a card: those not
    /// in `full`, within the draw distance. As when drawn in full, one still
    /// loading is a cloud until it is complete, and one over the complexity
    /// limit is its silhouette.
    pub(super) fn carded_avatars(&self, avatars: &[(f32, usize)], full: &[bool], view: &CullView) -> Vec<Far> {
        avatars
            .iter()
            .filter(|(_, index)| !full.get(*index).copied().unwrap_or(false))
            .filter(|(_, index)| !self.portals.planes.contains_key(index))
            .filter_map(|&(d, i)| {
                let g = self.gpu.get(i)?;
                let loading = self.loading.blocks(i, self.hide_loading);
                (d < self.draw_distance && !g.faces.is_empty() && !loading).then(|| Far {
                    idx: i,
                    record: if self.geometry_pressure > 0 && self.ready_for_focus(i) {
                        g.faces[0].record
                    } else {
                        u32::MAX
                    },
                    center: g.body_place(),
                    distance: d,
                    in_view: g.body_in_view(view),
                    silhouette: self.too_complex.contains(&i),
                })
            })
            .collect()
    }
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
    /// A reused slot must not inherit the previous resident's picture or focus.
    pub(super) fn forget(&mut self, idx: usize) {
        if self.focus == Some(idx) {
            self.focus = None;
        }
        if let Some(state) = self.states.remove(&idx) {
            self.free.push(state.tile);
        }
    }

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
            if !visible.contains(idx) {
                s.card = None;
            }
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
                        card: None,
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
            s.card = None;
            let (_, up) = axes(dir, s.up_axis);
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
            let mut s = self.states.get_mut(&a.idx).filter(|s| s.taken.is_some());
            let dir = (a.center - eye).normalize_or(Vec3::X);
            let (right, up) = match &mut s {
                Some(s) => {
                    let (right, up) = card_axes(dir, s.up_axis, s.card);
                    s.card = Some((dir, up));
                    (right, up)
                }
                None => axes(dir, up_axis(dir)),
            };
            plan.sprites.push(ImpostorSprite {
                record: a.record,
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

/// How far a kept card turns on itself for the angle its view turned
/// (`card_axes`), and what it may turn besides at each frame: the rounding
/// of a view that hardly moved (0.0006°).
const CARD_TURN: f32 = 4.0;
const CARD_SLACK: f32 = 1e-5;

/// The right and up axes of the card of a picture taken with `up_axis`,
/// seen along `dir`; `last` is the view it was drawn along at the frame
/// before and the up it had (none at its first frame, at a new picture, and
/// when it was not drawn). The card stands upright by its axis (`axes`), as
/// its picture was taken. Where the view passes along that axis before the
/// next picture, the axes built from it reverse, and a small step of the
/// camera turned the kept picture half a turn. No rule of the view alone
/// cures that: a card upright by its axis all around it breaks somewhere
/// within. So the card follows its own path: the up of the frame before is
/// carried to the new view by the shortest turn, and turns from there
/// toward the axis's up by `CARD_TURN` times the angle the view turned, at
/// most. Away from the axis that reaches it at every frame (the axis's up
/// turns by the tangent of the view's height over the horizon for each
/// angle of view: under 4 up to 76°, and a picture takes its other axis
/// from 72°): the card is `axes`, to the bit. Passing over the avatar it
/// turns by little, and is upright again 45° of view further, or at its
/// next picture, which is due. A camera cut of 45° or more is upright at
/// once. The angle is the view's to the avatar, whichever of the two moved,
/// and not the time: the frame rate changes nothing. The reference viewers
/// stand the card by the camera's own up (LLVOAvatar::renderImpostor); here
/// that would turn the picture, taken by a world axis, with a camera that
/// turns in place over it.
fn card_axes(dir: Vec3, up_axis: Vec3, last: Option<(Vec3, Vec3)>) -> (Vec3, Vec3) {
    let (right, up) = axes(dir, up_axis);
    let Some((was_dir, was_up)) = last else {
        return (right, up);
    };
    let cos = was_dir.dot(dir);
    let reach = CARD_TURN * was_dir.cross(dir).length().atan2(cos) + CARD_SLACK;
    if reach >= std::f32::consts::PI {
        return (right, up);
    }
    // (the view turned by less than 45°: 1 + cos is over 1.7)
    let carried = was_up - (was_dir + dir) * (was_up.dot(dir) / (1.0 + cos));
    let carried = (carried - dir * carried.dot(dir)).normalize_or(up);
    let off = carried.cross(up).dot(dir).atan2(carried.dot(up));
    if off.abs() <= reach {
        return (right, up);
    }
    let (sin, cos) = reach.copysign(off).sin_cos();
    let up = carried * cos + dir.cross(carried) * sin;
    (dir.cross(up), up)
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
pub(super) mod tests {
    use super::*;
    use aurora_render::DrawCmd;
    use std::time::Duration;

    fn crowd() -> (Scene, Vec<(f32, usize)>, CullView) {
        use crate::scene::{AvatarLibrary, ObjGpu, Pass, tests::test_face};
        let mut scene = Scene::new(Default::default(), std::sync::Arc::new(AvatarLibrary::load()));
        scene.agent_idx = Some(0);
        scene.geometry_pressure = 2;
        scene.draw_distance = 96.0;
        scene.gpu.resize_with(61, ObjGpu::default);
        let mut face = test_face(Pass::Opaque, false);
        face.cmd.index_count = 900_000;
        let mut avatars = Vec::new();
        for (i, g) in scene.gpu.iter_mut().enumerate() {
            g.is_avatar = true;
            let d = if i == 0 { -1.0 } else { i as f32 + 4.0 };
            g.center = -Vec3::Z * d;
            g.faces.push(face);
            avatars.push((d, i));
        }
        let view = CullView::new(glam::Mat4::IDENTITY, Vec3::ZERO, 900.0, std::f32::consts::FRAC_PI_3);
        (scene, avatars, view)
    }

    #[test]
    fn changing_the_full_avatar_limit_takes_effect_even_for_expensive_outfits_under_pressure() {
        let (mut scene, avatars, view) = crowd();
        for pressure in [1, 2] {
            scene.geometry_pressure = pressure;
            for max in [8, 54, 8] {
                scene.max_avatars = max;
                let full = scene.full_avatars(&avatars, &view);
                assert!(full[..max].iter().all(|&f| f));
                assert!(full[max..].iter().all(|&f| !f));
            }
        }
    }

    #[test]
    fn a_distant_focus_takes_one_place_after_self_then_near_visible_people_come_first() {
        let (mut scene, avatars, view) = crowd();
        scene.gpu[1].center = Vec3::X * 5.0;
        scene.impostors.focus = Some(60);
        let selected = |scene: &Scene| {
            scene
                .full_avatars(&avatars, &view)
                .into_iter()
                .enumerate()
                .filter_map(|(i, f)| f.then_some(i))
                .collect::<Vec<_>>()
        };
        scene.max_avatars = 1;
        assert_eq!(selected(&scene), [0]);
        scene.max_avatars = 2;
        assert_eq!(selected(&scene), [0, 60]);
        scene.max_avatars = 4;
        assert_eq!(selected(&scene), [0, 2, 3, 60]);
        // without pressure there is no focus place, but the person out of
        // the view still takes none (Aurora issue 5184)
        scene.geometry_pressure = 0;
        assert_eq!(selected(&scene), [0, 2, 3, 4], "those in view by distance");
    }

    /// An eye at 1 m turned by `turn` degrees from +X, in a 16:9 window.
    pub(in crate::scene) fn turned_view(turn: f32) -> CullView {
        let (sin, cos) = turn.to_radians().sin_cos();
        let fov = std::f32::consts::FRAC_PI_3;
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, 16.0 / 9.0, 0.1);
        let look = glam::camera::rh::view::look_at_mat4(Vec3::Z, Vec3::Z + Vec3::new(cos, sin, 0.0), Vec3::Z);
        CullView::new(proj * look, Vec3::Z, 900.0, fov)
    }

    /// Ours (slot 0) behind the eye, a couple (slots 1 and 2) that dances 4 m
    /// before it while their seats are `away` from where they are drawn, and
    /// 14 people standing behind them.
    fn seated_couple(away: Vec3) -> (Scene, [Vec3; 2]) {
        use crate::scene::{AvatarLibrary, Pass, tests::test_face};
        let mut scene = Scene::new(Default::default(), std::sync::Arc::new(AvatarLibrary::load()));
        scene.agent_idx = Some(0);
        scene.geometry_pressure = 0;
        scene.draw_distance = 128.0;
        scene.max_avatars = 11;
        scene.gpu.resize_with(17, ObjGpu::default);
        let dancers = [Vec3::new(4.0, 0.3, 1.0), Vec3::new(4.0, -0.3, 1.0)];
        for (i, g) in scene.gpu.iter_mut().enumerate() {
            let (body, seat) = match i {
                0 => (Vec3::new(-3.0, 0.0, 1.0), Vec3::ZERO),
                1 | 2 => (dancers[i - 1], away),
                _ => (Vec3::new(13.0 + i as f32 * 0.5, (i % 5) as f32 - 2.0, 1.0), Vec3::ZERO),
            };
            g.is_avatar = true;
            g.center = body + seat;
            g.posed_sphere = Some((body, 1.1));
            g.faces.push(test_face(Pass::Opaque, false));
        }
        (scene, dancers)
    }

    /// Who is drawn in full and who has a card in `view`, as the lists ask.
    pub(in crate::scene) fn drawn(scene: &Scene, view: &CullView) -> (Vec<bool>, Vec<Far>) {
        let mut avatars: Vec<(f32, usize)> = scene
            .gpu
            .iter()
            .enumerate()
            .map(|(i, g)| (scene.avatar_distance(i, g, view.eye), i))
            .collect();
        avatars.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let full = scene.full_avatars(&avatars, view);
        let cards = scene.carded_avatars(&avatars, &full, view);
        (full, cards)
    }

    #[test]
    fn a_seated_dancer_never_vanishes_while_their_body_is_on_screen() {
        for away in [Vec3::ZERO, Vec3::Y * -2.5, Vec3::Y * 2.5, Vec3::Y * -6.0, Vec3::new(3.0, 5.0, -1.0)] {
            let (scene, dancers) = seated_couple(away);
            for turn in -60..=60 {
                let view = turned_view(turn as f32);
                let (full, cards) = drawn(&scene, &view);
                for (i, body) in [1, 2].into_iter().zip(dancers) {
                    let shown = full[i] || cards.iter().any(|c| c.idx == i && c.in_view);
                    assert!(
                        shown || !view.sphere_visible(body, 0.3),
                        "seat {away} from the body, camera turned {turn} degrees: dancer {i} is on screen and not drawn"
                    );
                }
            }
        }
    }

    #[test]
    fn a_seat_on_screen_takes_no_place_for_a_body_out_of_it() {
        // the seats straight ahead, their dancers drawn behind the camera
        let (mut scene, _) = seated_couple(Vec3::ZERO);
        for i in [1, 2] {
            scene.gpu[i].posed_sphere = Some((Vec3::new(-4.0, 0.0, 1.0), 1.1));
        }
        scene.max_avatars = 5;
        let (full, cards) = drawn(&scene, &turned_view(0.0));
        assert!(!full[1] && !full[2], "nobody sees them");
        assert_eq!(full.iter().filter(|f| **f).count(), 5);
        assert!(cards.iter().filter(|c| c.idx <= 2).all(|c| !c.in_view));
    }

    #[test]
    fn a_card_is_framed_on_the_body_not_on_its_seat() {
        let (mut scene, dancers) = seated_couple(Vec3::new(0.0, -2.5, 0.4));
        // (ours alone in full)
        scene.max_avatars = 1;
        let view = turned_view(0.0);
        let (_, cards) = drawn(&scene, &view);
        let pair: Vec<Far> = cards.into_iter().filter(|c| c.idx <= 2).collect();
        assert_eq!(pair.len(), 2);
        let plan = Impostors::default().plan(&pair, view.eye, Instant::now());
        assert_eq!((plan.captures.len(), plan.sprites.len()), (2, 2));
        for (i, body) in [1, 2].into_iter().zip(dancers) {
            let capture = &plan.captures[plan.capture[&i]];
            let seen = capture.view.transform_point3(body);
            // (a body 1.1 m around fits in the frame, give or take its corners)
            assert!(
                seen.truncate().abs().max_element() <= HALF - 1.0,
                "dancer {i} is {seen} from the middle of their picture"
            );
            assert!(
                plan.sprites.iter().any(|s| Vec3::from(s.center).distance(body) <= HALF - 1.0),
                "dancer {i} has no card where they dance"
            );
        }
    }

    #[test]
    fn a_body_at_its_place_keeps_its_card_there() {
        let (mut scene, _) = seated_couple(Vec3::ZERO);
        scene.max_avatars = 1;
        // an arm raised: the middle of the body moves, the avatar does not
        let (body, r) = scene.gpu[1].posed_sphere.expect("posed");
        scene.gpu[1].posed_sphere = Some((body + Vec3::new(0.0, 0.15, 0.2), r));
        // not posed yet: where the region says
        scene.gpu[2].posed_sphere = None;
        let (_, cards) = drawn(&scene, &turned_view(0.0));
        for i in [1, 2] {
            let card = cards.iter().find(|c| c.idx == i).expect("a card");
            assert_eq!(card.center, scene.gpu[i].center);
        }
    }

    #[test]
    fn a_body_is_measured_as_far_as_an_animation_takes_it() {
        let (mut scene, _) = seated_couple(Vec3::ZERO);
        let id = uuid::Uuid::from_u128(0xDA);
        let rig = scene.avatar_lib.rig.clone();
        let (palette, binds) = (scene.palette_base(id), scene.skin_binds.system(&rig));
        scene.system_bounds = vec![crate::scene::animesh::JointBounds {
            joint: 0,
            min: Vec3::splat(-0.5),
            max: Vec3::splat(0.5),
        }];
        let bind = scene.skin_binds.list()[binds as usize];
        let seat = Vec3::new(128.0, 128.0, 25.0);
        let mut measured = |away: Vec3, size: f32| {
            let drawn = glam::Mat4::from_scale_rotation_translation(Vec3::splat(size), glam::Quat::IDENTITY, away);
            let pose = drawn * glam::Mat4::from_cols_array_2d(&bind.inverse_bind).inverse();
            scene.palettes[palette as usize + bind.joint[0] as usize] = pose.to_cols_array_2d();
            scene.posed_avatar_sphere(id, palette, binds, glam::Mat4::from_translation(seat), seat)
        };
        // an animation moves a body by 5 m at most on each axis
        // (LL_MAX_PELVIS_OFFSET)
        for away in [Vec3::ZERO, Vec3::Y * 3.0, Vec3::Y * 5.0, Vec3::new(5.0, -5.0, 5.0)] {
            let (c, _) = measured(away, 1.0).unwrap_or_else(|| panic!("a body {away} from its seat is not measured"));
            assert!(c.distance(seat + away) < 1e-3, "{c}");
        }
        assert_eq!(measured(Vec3::X * 40.0, 1.0), None, "thrown away by a palette not posed yet");
        assert_eq!(measured(Vec3::ZERO, 0.0), None, "collapsed by it");
    }

    #[test]
    fn a_focus_request_cannot_promote_an_unready_or_restricted_avatar() {
        let (mut scene, avatars, view) = crowd();
        scene.max_avatars = 2;
        scene.impostors.focus = Some(60);
        scene.loading.deferred.insert(60);
        scene.loading.deferred.insert(1);
        scene.hide_loading = true;
        scene.loading.indices.insert(2);
        let full = scene.full_avatars(&avatars, &view);
        assert!(full[0] && full[3]);
        assert!(!full[1] && !full[2] && !full[60]);
        scene.loading.deferred.remove(&60);
        scene.too_complex.insert(60);
        assert_eq!(scene.full_avatars(&avatars, &view), full);
        scene.avatar_keep_full.insert(4);
        scene.avatar_keep_full.insert(8);
        scene.avatar_keep_full_within = 4;
        let tuned = scene.full_avatars(&avatars, &view);
        assert!(tuned[0] && tuned[3] && tuned[4]);
        assert!(!tuned[8], "Autotune only spares friends inside the user limit");
    }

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

    #[test]
    fn avatars_behind_the_camera_take_no_place_among_the_fully_rendered() {
        // Aurora issue 5184: ours (slot 0), two near avatars behind the
        // camera (slots 1 and 2), then three farther ones in view
        let mut avatars = vec![(5.0, 4), (1.0, 1), (-1.0, 0), (2.0, 2), (4.0, 3), (6.0, 5)];
        let behind = [1usize, 2];
        rank(&mut avatars, |i| !behind.contains(&i));
        assert_eq!(
            avatars.iter().map(|a| a.1).collect::<Vec<_>>(),
            vec![0, 3, 4, 5, 1, 2],
            "ours, then the visible ones by distance, then those behind"
        );
        // a limit of 3: ours and the two nearest in view, not the two
        // nearer ones behind the camera
        let full = in_full(&avatars, 6, 3, &HashSet::new(), 0);
        assert_eq!(full, vec![true, false, false, true, true, false]);
        // with all in view, the order is by distance as before
        let mut all = vec![(5.0, 4), (1.0, 1), (-1.0, 0), (2.0, 2)];
        rank(&mut all, |_| true);
        assert_eq!(all.iter().map(|a| a.1).collect::<Vec<_>>(), vec![0, 1, 2, 4]);
    }

    #[test]
    fn a_kept_avatar_behind_the_camera_stays_in_full_among_the_nearest() {
        // Autotune holds 3 under the user's 8; slot 1 is kept in full,
        // behind the camera at 4 m, the others in view
        let mut avatars = vec![
            (-1.0, 0),
            (4.0, 1),
            (1.0, 2),
            (2.0, 3),
            (3.0, 4),
            (5.0, 5),
            (6.0, 6),
            (7.0, 7),
            (8.0, 8),
            (9.0, 9),
        ];
        rank(&mut avatars, |i| i != 1);
        assert_eq!(avatars.last(), Some(&(4.0, 1)), "behind the camera: last in view order");
        let keep: HashSet<usize> = [1].into_iter().collect();
        let full = in_full(&avatars, 10, 3, &keep, 8);
        // ours, the two nearest in view, and the kept one: among the 8
        // nearest by distance, wherever the view puts it
        assert_eq!(full, vec![true, true, true, true, false, false, false, false, false, false]);
        // beyond the 8 nearest it is not spared
        let mut far = vec![
            (-1.0, 0),
            (9.5, 1),
            (1.0, 2),
            (2.0, 3),
            (3.0, 4),
            (5.0, 5),
            (6.0, 6),
            (7.0, 7),
            (8.0, 8),
            (9.0, 9),
        ];
        rank(&mut far, |i| i != 1);
        assert!(!in_full(&far, 10, 3, &keep, 8)[1]);
    }

    #[test]
    fn kept_avatars_behind_the_camera_do_not_raise_the_users_limit() {
        // Autotune at 6 of the user's 8: slots 1 to 3 are kept in full,
        // behind the camera and nearer than the visible slots 4 to 8
        let mut avatars: Vec<(f32, usize)> = std::iter::once((-1.0, 0)).chain((1..9).map(|i| (i as f32, i))).collect();
        rank(&mut avatars, |i| !(1..=3).contains(&i));
        assert_eq!(avatars.iter().map(|a| a.1).collect::<Vec<_>>(), vec![0, 4, 5, 6, 7, 8, 1, 2, 3]);
        let keep: HashSet<usize> = [1, 2, 3].into_iter().collect();
        let full = in_full(&avatars, 9, 6, &keep, 8);
        assert_eq!(full.iter().filter(|f| **f).count(), 8, "never more than the user's 8");
        assert!(full[0], "ours");
        assert!(full[1] && full[2] && full[3], "the kept ones stay in full");
        assert!(full[4] && full[5] && full[6] && full[7], "then the nearest in view");
        assert!(!full[8], "the last place of the 6 is over the user's limit");
    }

    fn far(idx: usize, silhouette: bool) -> Far {
        Far {
            idx,
            record: idx as u32 + 100,
            center: Vec3::new(20.0, 0.0, 1.0),
            distance: 20.0,
            in_view: true,
            silhouette,
        }
    }

    #[test]
    fn the_focus_pick_follows_the_visible_wearer_across_reordering_and_tile_reuse() {
        let mut imp = Impostors::default();
        let now = Instant::now();
        let mut near = far(9, false);
        near.distance = 6.0;
        let mut behind = far(1, false);
        behind.in_view = false;
        let plan = imp.plan(&[behind, far(3, false), near], Vec3::ZERO, now);
        assert_eq!(plan.sprites.iter().map(|s| s.record).collect::<Vec<_>>(), [109, 103]);
        imp.forget(9);
        near.record = 0;
        let plan = imp.plan(&[near], Vec3::ZERO, now + Duration::from_millis(16));
        assert_eq!(plan.sprites[0].record, 0);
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
        assert_eq!(plan.sprites[0].record, 107);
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
    fn a_reused_slot_cannot_inherit_a_picture_or_the_focus() {
        let mut imp = Impostors::default();
        imp.plan(&[far(4, false)], Vec3::ZERO, Instant::now());
        let tile = imp.states[&4].tile;
        imp.focus = Some(4);
        imp.forget(4);
        imp.forget(4);
        assert!(imp.focus.is_none());
        assert!(!imp.states.contains_key(&4));
        assert_eq!(imp.free.iter().filter(|&&t| t == tile).count(), 1);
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

    /// A card's view, right and up along a walk of views, each drawn from
    /// the one before, the first as its picture was taken.
    fn walk(axis: Vec3, views: impl IntoIterator<Item = Vec3>) -> Vec<(Vec3, Vec3, Vec3)> {
        let mut last = None;
        views
            .into_iter()
            .map(|dir| {
                let (right, up) = card_axes(dir, axis, last);
                last = Some((dir, up));
                (dir, right, up)
            })
            .collect()
    }

    /// The views from `a` around the great circle towards `b`, `degrees` of
    /// it in steps of `step`.
    fn arc(a: Vec3, b: Vec3, degrees: f32, step: f32) -> impl Iterator<Item = Vec3> {
        let b = (b - a * b.dot(a)).normalize_or(a);
        (0..=(degrees / step).round() as u32).map(move |i| {
            let (s, c) = (i as f32 * step).to_radians().sin_cos();
            (a * c + b * s).normalize()
        })
    }

    /// The view from `azimuth` around and `elevation` above the horizon.
    fn view(azimuth: f32, elevation: f32) -> Vec3 {
        let ((sa, ca), (se, ce)) = (azimuth.to_radians().sin_cos(), elevation.to_radians().sin_cos());
        Vec3::new(ce * ca, ce * sa, -se)
    }

    fn degrees_apart(a: Vec3, b: Vec3) -> f32 {
        a.cross(b).length().atan2(a.dot(b)).to_degrees()
    }

    fn assert_a_card(dir: Vec3, right: Vec3, up: Vec3) {
        assert!(
            (right.length() - 1.0).abs() < 1e-3 && (up.length() - 1.0).abs() < 1e-3,
            "a card of its size: {right:?} {up:?} along {dir:?}"
        );
        assert!(
            right.dot(dir).abs() < 1e-3 && up.dot(dir).abs() < 1e-3 && right.dot(up).abs() < 1e-3,
            "that faces the view: {right:?} {up:?} along {dir:?}"
        );
        assert!(
            right.dot(dir.cross(up)) > 0.999,
            "its picture not mirrored: {right:?} {up:?} along {dir:?}"
        );
    }

    #[test]
    fn a_kept_card_is_not_turned_over_where_the_view_passes_its_up_axis() {
        // pictured from 70° above, the view then goes over the avatar's head
        // and down the other side before its next picture
        let steps = walk(Vec3::Z, arc(view(0.0, 70.0), view(0.0, 90.0), 21.0, 0.1));
        let (before, after) = (steps[195], steps[205]);
        assert!(before.0.x > 0.0 && after.0.x < 0.0, "each side of the vertical, 1° apart");
        assert!(before.1.dot(after.1) > 0.99, "{:?} {:?}", before.1, after.1);
    }

    #[test]
    fn a_kept_card_turns_by_little_at_a_time_as_the_view_passes_over_it() {
        // the view passes 0.2° beside the vertical and goes on down the
        // other side, in steps of a ninth of a degree
        let views = (0..630).map(|i| Vec3::new(0.36 - i as f32 * 0.002, 0.004, 1.0).normalize());
        let steps = walk(Vec3::Z, views);
        for pair in steps.windows(2) {
            let ((_, _, was), (dir, right, up)) = (pair[0], pair[1]);
            assert_a_card(dir, right, up);
            assert!(
                degrees_apart(was, up) < 0.7,
                "turned by {:.1}° along {dir:?}",
                degrees_apart(was, up)
            );
        }
    }

    #[test]
    fn a_kept_card_stands_upright_again_once_the_view_has_passed_over_it() {
        // over the head, 0.2° beside the vertical, and 50° down the other
        // side: four times what the view turned is the half turn it owed
        let over = Vec3::new(0.0, 0.0035, -1.0).normalize();
        let steps = walk(Vec3::Z, arc(view(0.0, 70.0), over, 70.0, 0.1));
        let (dir, right, up) = steps[steps.len() - 1];
        assert!(dir.x < -0.7, "the other side: {dir:?}");
        assert_eq!((right, up), axes(dir, Vec3::Z));
        // and it was on its way before: 10° past, no longer as it passed
        let (dir, _, up) = steps[300];
        let (_, upright) = axes(dir, Vec3::Z);
        assert!(
            (30.0..150.0).contains(&degrees_apart(up, upright)),
            "{:.1}°",
            degrees_apart(up, upright)
        );
    }

    #[test]
    fn a_kept_card_stands_upright_as_before_away_from_its_up_axis() {
        // orbits from the horizon to 70° over it, and looking up, in steps
        // from a hundred thousandth of a degree to five: the axes of `axes`,
        // to the bit, at every frame
        for elevation in [-60.0_f32, -20.0, 0.0, 30.0, 55.0, 70.0] {
            for step in [0.000_01_f32, 0.003, 0.1, 1.0, 5.0] {
                let views = (0..400).map(|i| view(40.0 + i as f32 * step, elevation));
                for (dir, right, up) in walk(Vec3::Z, views) {
                    assert_eq!((right, up), axes(dir, Vec3::Z), "{elevation}° up, steps of {step}°");
                }
            }
        }
        // a view that wanders, up to 70° over the horizon
        let mut seed = 0x9e37_79b9_u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0
        };
        let (mut azimuth, mut elevation) = (0.0_f32, 20.0_f32);
        let views: Vec<Vec3> = (0..20_000)
            .map(|_| {
                azimuth += next() * 1.5;
                elevation = (elevation + next() * 1.5).clamp(-70.0, 70.0);
                view(azimuth, elevation)
            })
            .collect();
        for (dir, right, up) in walk(Vec3::Z, views) {
            assert_eq!((right, up), axes(dir, Vec3::Z));
        }
        // the same around a picture taken with the other axis
        let views = (0..2000).map(|i| Vec3::new((i as f32 * 0.01).cos() * 0.3, 0.2, 1.0).normalize());
        for (dir, right, up) in walk(Vec3::Y, views) {
            assert_eq!((right, up), axes(dir, Vec3::Y));
        }
    }

    #[test]
    fn a_kept_card_seen_from_elsewhere_after_a_camera_cut_stands_upright_at_once() {
        // mid-turn past the vertical, then the camera cuts
        let over = Vec3::new(0.0, 0.0035, -1.0).normalize();
        let steps = walk(Vec3::Z, arc(view(0.0, 70.0), over, 30.0, 0.1));
        let (was_dir, _, was_up) = steps[steps.len() - 1];
        let (_, upright) = axes(was_dir, Vec3::Z);
        assert!(degrees_apart(was_up, upright) > 30.0, "still turning");
        for to in [view(200.0, 20.0), view(90.0, 45.0), -was_dir, view(0.0, 10.0)] {
            assert!(degrees_apart(was_dir, to) >= 45.0);
            assert_eq!(card_axes(to, Vec3::Z, Some((was_dir, was_up))), axes(to, Vec3::Z));
        }
    }

    #[test]
    fn a_kept_card_keeps_its_size_where_the_view_runs_along_its_pictures_up() {
        // pictured from 45° below, then seen a quarter turn further, along
        // the picture's own up, where that up has no direction on the
        // view's plane
        let center = Vec3::splat(16.0);
        let pictured = (center - Vec3::new(1.857_864_4, 16.0, 1.857_864_4)).normalize();
        let (_, pictured_up) = axes(pictured, Vec3::Z);
        let eyes = [
            Vec3::new(30.142_134, 16.0, 1.857_866_3),
            Vec3::new(30.142_136, 16.0, 1.857_864_4),
            Vec3::new(30.14, 16.0, 1.857_864_4),
        ];
        for eye in eyes {
            let dir = (center - eye).normalize();
            // at a cut from the picture's view, and at a walk to there
            let (right, up) = card_axes(dir, Vec3::Z, Some((pictured, pictured_up)));
            assert_a_card(dir, right, up);
            for (dir, right, up) in walk(Vec3::Z, arc(pictured, dir, 180.0, 0.1)) {
                assert_a_card(dir, right, up);
            }
        }
    }

    #[test]
    fn a_kept_card_stands_the_same_way_each_side_of_the_view_along_its_pictures_up() {
        // pictured along (1, 0, 1), then seen from two views 0.0001° apart
        // either side of where that picture's up leaves the view's plane
        let pictured = Vec3::new(1.0, 0.0, 1.0).normalize();
        let (_, pictured_up) = axes(pictured, Vec3::Z);
        let seen = |t: f32| {
            let dir = (pictured_up + pictured * t).normalize();
            (
                card_axes(dir, Vec3::Z, Some((pictured, pictured_up))),
                walk(Vec3::Z, arc(pictured, dir, 90.0, 0.1)),
            )
        };
        let ((cut_a, walk_a), (cut_b, walk_b)) = (seen(0.000_999), seen(0.001_001));
        assert!(cut_a.0.dot(cut_b.0) > 0.999 && cut_a.1.dot(cut_b.1) > 0.999, "{cut_a:?} {cut_b:?}");
        let (a, b) = (walk_a[walk_a.len() - 1], walk_b[walk_b.len() - 1]);
        assert!(a.1.dot(b.1) > 0.999 && a.2.dot(b.2) > 0.999, "{a:?} {b:?}");
    }

    #[test]
    fn a_kept_card_turns_by_little_at_a_time_over_the_whole_sphere() {
        // pictures from the horizon to steeply above and below, each walked
        // all around in steps of a tenth of a degree: great circles through
        // its own direction, its up, its axis (over the avatar's head) and
        // scattered points. No point of the sphere is left out.
        let mut seed = 0x2545_f491_u32;
        let mut scattered = || {
            let mut next = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0
            };
            loop {
                let v = Vec3::new(next(), next(), next());
                if (0.05..1.0).contains(&v.length()) {
                    return v.normalize();
                }
            }
        };
        let mut walks = 0;
        for elevation in [-80.0_f32, -60.0, -45.0, -20.0, 0.0, 10.0, 30.0, 45.0, 60.0, 71.0, 75.0, 88.0] {
            for azimuth in [0.0_f32, 50.0, 200.0] {
                let pictured = view(azimuth, elevation);
                let axis = up_axis(pictured);
                let (right, up) = axes(pictured, axis);
                let mut circles = vec![(pictured, up), (pictured, right), (pictured, axis), (axis, pictured), (axis, right)];
                circles.extend((0..40).map(|_| (scattered(), scattered())));
                for (a, b) in circles {
                    if a.cross(b).length() < 0.05 {
                        continue;
                    }
                    // from the picture's own view to the circle, then twice around it
                    let views = arc(pictured, a, degrees_apart(pictured, a), 0.1).chain(arc(a, b, 720.0, 0.1));
                    let steps = walk(axis, views);
                    for pair in steps.windows(2) {
                        let ((was_dir, _, was), (dir, right, up)) = (pair[0], pair[1]);
                        assert_a_card(dir, right, up);
                        assert!(degrees_apart(was_dir, dir) < 0.11, "the walk's own step");
                        assert!(
                            degrees_apart(was, up) < 0.6,
                            "a tenth of a degree of view turned a card by {:.1}° along {dir:?}, pictured along {pictured:?}",
                            degrees_apart(was, up)
                        );
                    }
                    walks += 1;
                }
            }
        }
        assert!(walks > 1500, "{walks}");
    }

    #[test]
    fn a_kept_card_turns_by_the_angle_its_view_turned_whatever_the_frame_rate() {
        // over the head, 3° beside the vertical, and 20° down the other
        // side, the card then halfway back upright: the same walk in steps
        // of 0.1° and of 2°
        let over = Vec3::new(0.0, 0.0524, -1.0).normalize();
        let end = |step: f32| {
            let steps = walk(Vec3::Z, arc(view(0.0, 60.0), over, 50.0, step));
            steps[steps.len() - 1]
        };
        let (fine, coarse) = (end(0.1), end(2.0));
        assert!(degrees_apart(fine.0, coarse.0) < 0.01, "the same view");
        let (_, upright) = axes(fine.0, Vec3::Z);
        assert!(
            (40.0..140.0).contains(&degrees_apart(fine.2, upright)),
            "{:.1}°",
            degrees_apart(fine.2, upright)
        );
        assert!(
            degrees_apart(fine.2, coarse.2) < 2.0,
            "{:.1}° apart",
            degrees_apart(fine.2, coarse.2)
        );
    }

    /// The plan of a frame where avatar 0 is a card whose picture cannot be
    /// taken again: as many avatars never pictured as a frame takes pictures
    /// come first.
    fn plan_without_a_picture_of(imp: &mut Impostors, a: Far, eye: Vec3, frame: usize, t0: Instant) -> Plan {
        let mut avatars = vec![a];
        avatars.extend((0..IMPOSTOR_CAPTURES).map(|i| Far {
            center: Vec3::new(500.0, 500.0, 0.0),
            ..far(1000 + frame * IMPOSTOR_CAPTURES + i, false)
        }));
        let plan = imp.plan(&avatars, eye, t0 + Duration::from_millis(8 * frame as u64));
        assert!(!plan.capture.contains_key(&a.idx), "no new picture at frame {frame}");
        plan
    }

    fn card_of(plan: &Plan, center: Vec3) -> (Vec3, Vec3) {
        let sprite = plan
            .sprites
            .iter()
            .find(|s| Vec3::from_array(s.center) == center)
            .expect("its card");
        (Vec3::from_array(sprite.right), Vec3::from_array(sprite.up))
    }

    /// The axes of `axes` at a card's size.
    fn sized((right, up): (Vec3, Vec3)) -> (Vec3, Vec3) {
        (right * HALF, up * HALF)
    }

    #[test]
    fn a_card_starts_upright_by_its_axis_at_its_first_frame_and_at_each_new_picture() {
        let mut imp = Impostors::default();
        let t0 = Instant::now();
        let a = far(0, false);
        let from = |d: Vec3| a.center - d * a.distance;
        let over = Vec3::new(0.0, 0.0035, -1.0).normalize();
        let views: Vec<Vec3> = arc(view(0.0, 70.0), over, 30.0, 0.1).collect();
        let first = imp.plan(&[a], from(views[0]), t0);
        assert!(first.capture.contains_key(&0));
        assert_eq!(
            card_of(&first, a.center),
            sized(axes((a.center - from(views[0])).normalize(), Vec3::Z))
        );
        // over its head and 10° down the other side without a new picture:
        // by little at a time
        let mut was = card_of(&first, a.center).1;
        for (frame, dir) in views.iter().enumerate().skip(1) {
            let (_, up) = card_of(&plan_without_a_picture_of(&mut imp, a, from(*dir), frame, t0), a.center);
            assert!(
                degrees_apart(was, up) < 0.7,
                "turned by {:.1}° at frame {frame}",
                degrees_apart(was, up)
            );
            was = up;
        }
        let eye = from(views[views.len() - 1]);
        let dir = (a.center - eye).normalize();
        assert!(degrees_apart(was, axes(dir, Vec3::Z).1) > 30.0, "not yet back upright");
        // its new picture, from the same view: upright by that picture's axis
        let plan = imp.plan(&[a], eye, t0 + Duration::from_secs(4));
        assert!(plan.capture.contains_key(&0));
        assert_eq!(card_of(&plan, a.center), sized(axes(dir, up_axis(dir))));
    }

    #[test]
    fn a_card_not_drawn_for_a_frame_starts_upright_again_as_at_a_camera_cut() {
        let mut imp = Impostors::default();
        let t0 = Instant::now();
        let a = far(0, false);
        let from = |d: Vec3| a.center - d * a.distance;
        let over = Vec3::new(0.0, 0.0035, -1.0).normalize();
        let views: Vec<Vec3> = arc(view(0.0, 70.0), over, 30.0, 0.1).collect();
        imp.plan(&[a], from(views[0]), t0);
        let mut up = Vec3::ZERO;
        for (frame, dir) in views.iter().enumerate().skip(1) {
            up = card_of(&plan_without_a_picture_of(&mut imp, a, from(*dir), frame, t0), a.center).1;
        }
        let eye = from(views[views.len() - 1]);
        let dir = (a.center - eye).normalize();
        assert!(degrees_apart(up, axes(dir, Vec3::Z).1) > 30.0, "not yet back upright");
        // out of view for a frame (or drawn in full: not in the list at all)
        for (n, gone) in [vec![Far { in_view: false, ..a }], vec![]].into_iter().enumerate() {
            let frame = views.len() + 2 * n;
            imp.plan(&gone, eye, t0 + Duration::from_millis(8 * frame as u64));
            let plan = plan_without_a_picture_of(&mut imp, a, eye, frame + 1, t0);
            assert_eq!(card_of(&plan, a.center), sized(axes(dir, Vec3::Z)), "back after {gone:?}");
        }
    }

    #[test]
    fn a_far_avatar_that_walks_under_a_still_camera_turns_its_card_by_little_as_the_view_to_it_turns() {
        let mut imp = Impostors::default();
        let t0 = Instant::now();
        // the camera 20 m over the ground; the avatar walks under it, 5 cm
        // beside the vertical, 3 cm a frame, from 70° to past the other side
        let eye = Vec3::new(0.0, 0.0, 20.0);
        let at = |frame: usize| Far {
            center: Vec3::new(7.28 - frame as f32 * 0.03, 0.05, 0.0),
            ..far(0, false)
        };
        let first = imp.plan(&[at(0)], eye, t0);
        assert!(first.capture.contains_key(&0));
        let mut was = card_of(&first, at(0).center).1;
        let mut turned = 0.0_f32;
        for frame in 1..360 {
            let a = at(frame);
            let (right, up) = card_of(&plan_without_a_picture_of(&mut imp, a, eye, frame, t0), a.center);
            assert_a_card((a.center - eye).normalize(), right / HALF, up / HALF);
            assert!(
                degrees_apart(was, up) < 0.7,
                "turned by {:.1}° at frame {frame}",
                degrees_apart(was, up)
            );
            turned = turned.max(degrees_apart(up, axes((a.center - eye).normalize(), Vec3::Z).1));
            was = up;
        }
        assert!(turned > 90.0, "it passed under the camera: {turned:.0}°");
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
