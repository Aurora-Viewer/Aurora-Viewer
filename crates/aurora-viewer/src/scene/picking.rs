// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llmath/llvolume.cpp, llmath/llvolume.h, newview/llface.cpp,
//   newview/llspatialpartition.cpp, newview/lltooldraganddrop.cpp,
//   newview/lltooldraganddrop.h, newview/lltoolface.cpp, newview/lltoolface.h,
//   newview/lltoolpie.cpp, newview/lltoolpie.h, newview/lltoolpipette.cpp,
//   newview/lltoolpipette.h, newview/lltoolplacer.cpp, newview/lltoolplacer.h,
//   newview/lltoolselect.cpp, newview/lltoolselect.h,
//   newview/lltoolselectrect.cpp, newview/lltoolselectrect.h,
//   newview/llviewercamera.cpp, newview/llviewercamera.h,
//   newview/llviewerjointattachment.cpp, newview/llviewerjointattachment.h,
//   newview/llviewerobject.cpp, newview/llviewerobject.h,
//   newview/llviewerwindow.cpp, newview/llviewerwindow.h,
//   newview/llvovolume.cpp, newview/llvovolume.h, newview/pipeline.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/lltoolgrab.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLVOVolume::lineSegmentIntersect: CLICK_ACTION_IGNORE is excluded outside
//! build mode (Firestorm llvovolume.cpp / llspatialpartition.cpp, LGPL 2.1).
//! CPU triangles share the lifetime of the uploaded geometry, including sculpts.
use super::pick_accel::{self, PickAccel};
use super::*;
use crate::media::pick::{self, FaceTris};
use aurora_net::TouchSurface;
use glam::Vec2;
use rayon::prelude::*;
use std::sync::atomic::Ordering::Relaxed;

pub struct PickFace {
    pub bounds: super::blend_order::FaceBounds,
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u16>,
    /// Its normals are those of its triangles (`aurora_render::own_normals`),
    /// for its draw record; false for a skinned face, never asked.
    pub own_normals: bool,
    /// Hierarchy of the triangles, for the hover search (built on demand).
    pub accel: PickAccel,
}

/// Guard of `Scene::linear_reference` (below): while it lives, the
/// scene's exact searches stay linear.
pub(super) struct LinearReference<'a> {
    scene: &'a Scene,
}

impl Drop for LinearReference<'_> {
    fn drop(&mut self) {
        self.scene.linear_depth.fetch_sub(1, Relaxed);
    }
}

/// The ray searches over their candidates (hover every frame, clicks) run
/// the frame's way (frame_par.rs): the main thread starts on them at once
/// and the pool's workers join as they wake up. A rayon `par_iter` called
/// from the main thread, which is not a worker of the pool, slept until the
/// last worker was done: 25 to 45 ms per frame in the demo crowd while
/// other programs kept the cores busy, for a search of a fraction of a
/// millisecond.
const RAY_GRAIN: Grain = Grain { chunk: 32, per_helper: 8 };

/// `hit` on every item of `items`, in parallel as above; the hits, in no
/// particular order.
fn ray_hits<T: Sync, H: Send>(items: &[T], hit: impl Fn(&T) -> Option<H> + Sync) -> Vec<H> {
    frame_par::fold(items, RAY_GRAIN, Vec::new, |mut found, item| {
        found.extend(hit(item));
        found
    })
    .into_iter()
    .flatten()
    .collect()
}

/// The nearest of `hits` by distance (`.0`), the lowest object index
/// (`.1`) among equals: the same answer whatever the order of the hits.
fn nearest_hit<H>(hits: Vec<H>, key: impl Fn(&H) -> (f32, usize)) -> Option<H> {
    hits.into_iter().min_by(|a, b| {
        let (a, b) = (key(a), key(b));
        a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1))
    })
}

/// The box around the box `min`..`max` brought by `m`.
fn transformed_box(m: Mat4, min: Vec3, max: Vec3) -> (Vec3, Vec3) {
    (0..8).fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), i| {
        let corner = Vec3::new(
            if i & 1 == 0 { min.x } else { max.x },
            if i & 2 == 0 { min.y } else { max.y },
            if i & 4 == 0 { min.z } else { max.z },
        );
        let p = m.transform_point3(corner);
        (lo.min(p), hi.max(p))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FacePick {
    Surface,
    /// Collision/support geometry, independent of the rendered side.
    Geometry,
    /// What is drawn and nothing shows through (`in_sight`).
    Solid,
    Inventory,
    HudMove,
    /// HUD press: alpha-zero faces take the click like the Legacy Viewer's
    /// transparent pick, except a plain hidden media panel, which lets a
    /// button behind it take the click.
    HudClick,
    /// Inventory dropped on a HUD (LLToolDragAndDrop::dragOrDrop3D's pick,
    /// without `pick_transparent`): the texels shown, and the faces at alpha
    /// 0 of a prim with the special cursor, an invisible button for example
    /// (LLVOVolume::lineSegmentIntersect). `hud_drop_pick` only.
    HudDrop,
    /// Left button: only world Blend faces test exact texels at the legacy alpha threshold.
    Left,
    LeftBlend,
    /// Build face tool: like `Left` (fully transparent world Blend texels
    /// let the click through), and the visible faces of worn unrigged
    /// meshes count. World left-clicks still use only their invisible
    /// clickers (`only_hidden`).
    Edit,
    /// Build with `pick_transparent` (Select invisible objects), for the
    /// face tool and the other tools (`tool_pick`): like `Edit` for worn
    /// unrigged meshes, and every face, texture holes included, like
    /// `Surface`.
    EditAll,
    /// The build tools' selection click with Select invisible objects off
    /// (`build_pick`): `Left`, and a face no one sees lets the click through
    /// (`build_passes_invisible`), as LLVOVolume::lineSegmentIntersect does
    /// without `pick_transparent` (#6696).
    BuildLeft,
    /// The build face tool's `Edit` under the same rule.
    BuildEdit,
}

impl PickFace {
    pub fn new(positions: Vec<[f32; 3]>, uvs: Vec<[f32; 2]>, indices: Vec<u16>) -> PickFace {
        PickFace {
            bounds: super::blend_order::FaceBounds::of(&positions),
            positions,
            uvs,
            indices,
            own_normals: false,
            accel: PickAccel::default(),
        }
    }
}

/// Whether a ray can meet an object, from its world bounding sphere kept by
/// the sync: a few multiplications instead of the transform, matrix inverse
/// and box test of `face_hit`, for every object, every hovered frame. Rigged
/// meshes (sphere of the wearer, not of the bind pose) and objects without
/// bounds yet always pass.
pub(super) fn ray_may_hit(g: &super::ObjGpu, ray: (Vec3, Vec3)) -> bool {
    if g.rigged || g.radius <= 0.0 {
        return true;
    }
    let r = g.radius * 1.05 + 0.05;
    let to = g.center - ray.0;
    let along = to.dot(ray.1);
    if along < -r {
        return false;
    }
    to.length_squared() - along * along <= r * r
}

/// How far along a click's ray from `eye` the GPU draws `g` with the draw
/// distance `far`: everywhere when its culling sphere comes within it
/// (cull.wgsl, `d - r > eye.w`, the same sphere), nowhere when it does not.
/// `eye` is the camera the lists were culled from, not the click's ray's
/// origin, which lies on the near plane. Without bounds yet, up to the draw
/// distance.
pub(super) fn drawn_reach(g: &super::ObjGpu, eye: Vec3, far: f32) -> Option<f32> {
    let (center, radius) = g.sphere();
    if radius <= 0.0 {
        Some(far)
    } else {
        (center.distance(eye) - radius <= far).then_some(f32::INFINITY)
    }
}

/// Whether the GPU still draws an attachment whose wearer is `a`: full detail,
/// not loading, and not past the complexity limit (cull.wgsl / `avatar_state`).
/// World prims have no wearer and always pass.
pub(super) fn wearer_drawn_for_pick(scene: &Scene, g: &super::ObjGpu) -> bool {
    use aurora_render::gpu_cull::avatar_state;
    g.owner_avatar.is_none_or(|w| {
        scene.gpu.get(w).is_some_and(|a| {
            a.cull_state & avatar_state::FULL != 0 && a.cull_state & (avatar_state::TOO_COMPLEX | avatar_state::LOADING) == 0
        })
    })
}

/// Past the draw distance, whether a hit at `t` on `g` may win a pick: the
/// GPU draws that object that far (sphere reach) and, for an attachment, its
/// wearer is drawn in full. Within `far` every hit passes.
pub(super) fn drawn_for_pick(scene: &Scene, g: &super::ObjGpu, eye: Vec3, far: f32, t: f32) -> bool {
    t <= far || (wearer_drawn_for_pick(scene, g) && drawn_reach(g, eye, far).is_some_and(|reach| t <= reach))
}

/// How far along `ray` a hover or a left click may look. A GPU depth is a
/// surface the GPU drew, so the search reaches it even past the draw
/// distance (#4869, #5334). The sky keeps the draw distance.
pub(super) fn drawn_search_limit(ray: (Vec3, Vec3), depth: Option<Vec3>, far: f32) -> f32 {
    depth
        .map(|point| (point - ray.0).dot(ray.1))
        .filter(|t| t.is_finite())
        .map_or(far, |t| far.max(t))
}

/// How far along `ray` LLPickInfo::fetchResults casts its pick, whatever
/// the draw distance.
pub(super) const PICK_RAY: f32 = 512.0;

/// How far behind the depth read under the cursor a surface the click's ray
/// meets is still taken, and how far from that depth a surface met on the
/// way to it is still the one drawn there (`Scene::drawn_at`): the depth
/// and the CPU's geometry disagree by centimetres.
pub(super) const DEPTH_NEAR: f32 = 0.06;

/// A mesh without a skin worn by an avatar. It is placed by its attachment
/// point like a worn prim, but the GPU draws its faces at a newer pose: the
/// CPU only answers for the faces the GPU does not draw, those at alpha 0
/// (#416, #419) or under the transparent texture (`Scene::face_undrawn`). These are the invisible clickers worn on an avatar, which
/// the Legacy Viewer picks when they have a touch script or a click action
/// (LLVOVolume::lineSegmentIntersect, specialHoverCursor) (#488).
pub(super) fn worn_unrigged_mesh(o: &Object, g: &super::ObjGpu) -> bool {
    !g.rigged && !g.is_avatar && g.owner_avatar.is_some() && o.visual_volume().is_mesh()
}

/// Where an avatar's click box stands: where its body is drawn. The
/// animation editor's couple partner is drawn away from their place
/// (`World::couple_shift`), and a click on them where they show picks them.
fn avatar_center(world: &World, idx: usize, g: &ObjGpu) -> Vec3 {
    world
        .objects
        .get(idx)
        .and_then(|o| {
            world
                .avatar_models
                .get(&o.full_id)
                .and_then(|model| world.couple_shift(o.full_id, *model))
        })
        .map_or(g.center, |shift| shift.transform_point3(g.center))
}

pub fn ray_box(origin: Vec3, dir: Vec3, min: Vec3, max: Vec3) -> Option<f32> {
    let mut near = 0.0f32;
    let mut far = f32::INFINITY;
    for i in 0..3 {
        if dir[i].abs() < 1e-8 {
            if origin[i] < min[i] || origin[i] > max[i] {
                return None;
            }
        } else {
            let a = (min[i] - origin[i]) / dir[i];
            let b = (max[i] - origin[i]) / dir[i];
            near = near.max(a.min(b));
            far = far.min(a.max(b));
            if far < near {
                return None;
            }
        }
    }
    Some(near)
}

impl Scene {
    /// LLViewerWindow::pickAsync and pickImmediate
    /// (indra/newview/llviewerwindow.cpp, the same in the three reference
    /// viewers): with the build floater open and SelectInvisibleObjects on,
    /// or with Show transparency, every pick is `pick_transparent`, whatever
    /// its tool asked for. A click on the clear part of a sign selects the
    /// sign, not the wall behind it (#6696), and the creation tool, inventory
    /// drops, the pipettes, the camera focus and HUD presses meet it too
    /// (`transparent_picks`). `select_invisible`: Build is open with Select
    /// invisible objects on. `grab`: Build is open with the Grab tool, whose
    /// own click always picks transparent (LLToolGrab::handleMouseDown,
    /// lltoolgrab.cpp).
    pub fn set_pick_transparent(&mut self, select_invisible: bool, grab: bool) {
        self.build_transparent = select_invisible;
        self.grab_transparent = grab;
    }

    /// Whether every pick takes invisible faces and texture holes now:
    /// Build open with Select invisible objects on, or Show transparency
    /// (`set_pick_transparent`).
    pub fn transparent_picks(&self) -> bool {
        self.build_transparent || self.debug_alpha.is_some()
    }

    /// Whether the build tools' selection clicks take invisible faces now:
    /// `transparent_picks`, or the Grab tool's click. Also for the build
    /// press log line.
    pub fn pick_transparent(&self) -> bool {
        self.transparent_picks() || self.grab_transparent
    }

    fn movement_solid(&self, world: &World, idx: usize) -> bool {
        let Some(o) = world.objects.get(idx) else { return false };
        o.pcode == aurora_prim::params::LL_PCODE_VOLUME
            && o.update_flags & crate::build::edits::FLAGS_PHANTOM == 0
            && self.gpu.get(idx).is_some_and(|g| !g.hud && !g.rigged && g.owner_avatar.is_none())
    }
    /// Veto cannonballs over a loaded solid deck before releasing native flight.
    /// Five rays cover the body footprint, stopping at the water surface so
    /// submerged floors are not mistaken for obstacles above the water.
    pub fn cannonball_clear(&self, world: &World, frame: &crate::movement::Frame) -> bool {
        let Some(water) = frame.water.filter(|water| water.is_finite()) else {
            return false;
        };
        if !frame.position.is_finite() || !frame.height.is_finite() || frame.position.z <= water {
            return false;
        }
        let radius = (frame.height * 0.16).clamp(0.18, 0.35);
        let distance = frame.position.z - water;
        let now = Instant::now();
        let mut candidates = Vec::new();
        for offset in [Vec3::ZERO, Vec3::X * radius, -Vec3::X * radius, Vec3::Y * radius, -Vec3::Y * radius] {
            let ray = (frame.position + offset, -Vec3::Z);
            candidates.clear();
            self.pick.ray_candidates(ray, &mut candidates);
            if candidates
                .iter()
                .any(|&idx| self.movement_solid(world, idx) && self.geometry_hit(world, idx, ray, now).is_some_and(|hit| hit.t <= distance))
            {
                return false;
            }
        }
        true
    }
    /// Independent support check for water exits when Falling/foot-plane
    /// messages lag. Only a nearby upward-facing solid top counts as land.
    pub fn movement_support(&self, world: &World, position: Vec3, height: f32) -> bool {
        if !position.is_finite() || !height.is_finite() {
            return false;
        }
        let ray = (position, -Vec3::Z);
        let now = Instant::now();
        let mut candidates = Vec::new();
        self.pick.ray_candidates(ray, &mut candidates);
        candidates.iter().any(|&idx| {
            self.movement_solid(world, idx)
                && self
                    .geometry_hit(world, idx, ray, now)
                    .is_some_and(|hit| hit.normal.z > 0.7 && (height * 0.35..=height * 0.6 + 0.12).contains(&hit.t))
        })
    }
    /// Presentation prediction only: reject known solid decks, walls and roofs
    /// along the native jump arc. The simulator retains collision authority.
    pub fn water_jump_clear(
        &self,
        world: &World,
        frame: &crate::movement::Frame,
        horizontal: Vec3,
        landing: crate::movement::water_jump::Landing,
    ) -> bool {
        let now = Instant::now();
        let mut candidates = Vec::new();
        let mut clear_segment = |from: Vec3, to: Vec3| {
            let delta = to - from;
            let distance = delta.length();
            if distance < 0.001 {
                return true;
            }
            let ray = (from, delta / distance);
            candidates.clear();
            self.pick.ray_candidates(ray, &mut candidates);
            !candidates
                .iter()
                .any(|&idx| self.movement_solid(world, idx) && self.geometry_hit(world, idx, ray, now).is_some_and(|hit| hit.t <= distance))
        };
        let up = if frame.on_ground { 4.5 } else { frame.velocity.z };
        let mut previous = frame.position;
        for i in 1..=8 {
            let t = landing.seconds * i as f32 / 8.0;
            let next = frame.position + horizontal.with_z(0.0) * t + Vec3::Z * (up * t - 4.905 * t * t);
            for offset in [-frame.height * 0.35, 0.0, frame.height * 0.35] {
                if !clear_segment(previous + Vec3::Z * offset, next + Vec3::Z * offset) {
                    return false;
                }
            }
            previous = next;
        }
        clear_segment(landing.position + Vec3::Z * 0.05, landing.position - Vec3::Z * (frame.height * 0.7))
    }
    /// A short forward probe for swimming. Uses rendered surface normals,
    /// not height alone, so a shallow beach never triggers the exit jump.
    pub fn movement_obstacle(&self, world: &World, origin: Vec3, direction: Vec3) -> bool {
        let ray = (origin, direction);
        let mut candidates = Vec::new();
        self.pick.ray_candidates(ray, &mut candidates);
        let now = Instant::now();
        candidates.par_iter().any(|&idx| {
            self.movement_solid(world, idx)
                && self.gpu.get(idx).is_some_and(|g| ray_may_hit(g, ray))
                && self
                    .geometry_hit(world, idx, ray, now)
                    .is_some_and(|h| h.t < 1.4 && h.normal.z.abs() < 0.55)
        })
    }
    /// Find a nearby walkable top beyond a steep face, with room above it.
    /// The server retains collision authority; this is only a bounded jump goal.
    pub fn swim_landing(&self, world: &World, origin: Vec3, direction: Vec3, height: f32) -> Option<Vec3> {
        let now = Instant::now();
        let mut candidates = Vec::new();
        self.pick.ray_candidates((origin, direction), &mut candidates);
        let distance = candidates
            .par_iter()
            .filter_map(|&idx| {
                if !self.movement_solid(world, idx) {
                    return None;
                }
                let hit = self.geometry_hit(world, idx, (origin, direction), now)?;
                (hit.t <= 1.4 && hit.normal.z.abs() < 0.55).then_some(hit.t)
            })
            .min_by(f32::total_cmp)?;
        for ahead in [distance + 0.45, distance + 0.8, distance + 1.1] {
            let top = origin + direction * ahead + Vec3::Z * 3.5;
            let ray = (top, -Vec3::Z);
            candidates.clear();
            self.pick.ray_candidates(ray, &mut candidates);
            let hit = candidates
                .par_iter()
                .filter_map(|&idx| {
                    self.movement_solid(world, idx)
                        .then(|| self.geometry_hit(world, idx, ray, now))
                        .flatten()
                })
                .filter(|hit| hit.t <= 4.0 && hit.normal.z > 0.7)
                .min_by(|a, b| a.t.total_cmp(&b.t));
            let Some(hit) = hit else { continue };
            let feet = top - Vec3::Z * hit.t;
            let destination = feet + Vec3::Z * (height * 0.5 + 0.08);
            let delta = destination - origin;
            if !(0.1..=3.5).contains(&delta.z) || delta.length_squared() > 16.0 {
                continue;
            }
            let head_ray = (feet + Vec3::Z * 0.12, Vec3::Z);
            candidates.clear();
            self.pick.ray_candidates(head_ray, &mut candidates);
            let blocked = candidates.par_iter().any(|&idx| {
                self.movement_solid(world, idx) && self.geometry_hit(world, idx, head_ray, now).is_some_and(|hit| hit.t < height + 0.4)
            });
            let occupied = self.gpu.iter().enumerate().any(|(idx, gpu)| {
                gpu.is_avatar
                    && world.objects.get(idx).is_some_and(|object| object.full_id != world.agent_id)
                    && (gpu.center - destination).truncate().length() < 0.7
                    && (gpu.center.z - destination.z).abs() < height
            });
            if !blocked && !occupied {
                return Some(destination);
            }
        }
        None
    }
    /// Conservative avatar-sized free space behind a nearby solid object,
    /// with that object's index (whose rights the passage reads).
    /// Visual geometry cannot reproduce Havok shapes; boxes deliberately
    /// reject uncertain destinations before a bounded scripted physical passage.
    pub fn movement_exit(&self, world: &World, origin: Vec3, direction: Vec3, height: f32) -> Option<(Vec3, usize)> {
        let ray = (origin, direction);
        let mut candidates = Vec::new();
        self.pick.ray_candidates(ray, &mut candidates);
        let now = Instant::now();
        let (distance, idx) = candidates
            .par_iter()
            .filter_map(|&idx| {
                if !self.movement_solid(world, idx) {
                    return None;
                }
                let hit = self.geometry_hit(world, idx, ray, now)?;
                // Allow activation before the avatar is pressed against it.
                (hit.t <= 3.0).then_some((hit.t, idx))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        let (center, size) = self.click_bounds(world, idx)?;
        let (_, rotation, _) = Self::object_transform(world, idx, now, 0)?;
        let local_dir = rotation.inverse() * direction;
        let local_origin = rotation.inverse() * (origin - center);
        let half = size.abs() * 0.5 + Vec3::splat(0.4);
        // Backwards ray finds the far end of the same inflated box.
        let far = 8.0;
        let back = ray_box(local_origin + local_dir * far, -local_dir, -half, half)?;
        // Together with the inflated box, leave 1 m beyond a perpendicular
        // wall so the temporary anchor continues pulling until fully clear.
        let travel = (far - back + 0.60).max(distance + 0.5);
        if !(0.5..=8.0).contains(&travel) {
            return None;
        }
        let mut destination = origin + direction * travel;
        let region = world.main()?;
        if destination.x < 0.4
            || destination.y < 0.4
            || destination.x > region.heightmap.size_x as f32 - 0.4
            || destination.y > region.heightmap.size_y as f32 - 0.4
        {
            return None;
        }
        let ground = world.ground_height(destination)?;
        destination.z = destination.z.max(ground + height * 0.5 + 0.1);
        let occupied = self.gpu.par_iter().enumerate().any(|(idx, g)| {
            if g.is_avatar
                && let Some(object) = world.objects.get(idx)
            {
                if object.full_id == world.agent_id {
                    return false;
                }
                let delta = g.center - destination;
                return delta.truncate().length() < 0.7 && delta.z.abs() < (height + object.scale.z) * 0.5;
            }
            if !self.movement_solid(world, idx) {
                return false;
            }
            let Some((center, size)) = self.click_bounds(world, idx) else {
                return true;
            };
            if g.geom.is_none() {
                return center.distance(destination) < g.radius + height;
            }
            let Some((_, rotation, _)) = Self::object_transform(world, idx, now, 0) else {
                return true;
            };
            let local = (rotation.inverse() * (destination - center)).abs();
            // Rotate the capsule's conservative world box into object space.
            let inverse = glam::Mat3::from_quat(rotation.inverse());
            let ext = inverse.x_axis.abs() * 0.35 + inverse.y_axis.abs() * 0.35 + inverse.z_axis.abs() * (height * 0.5);
            local.cmple(size.abs() * 0.5 + ext).all()
        });
        (!occupied && destination.is_finite()).then_some((destination, idx))
    }
    /// LLToolPie::handleRightMouseDown / LLToolSelectRect::handleMouseDown:
    /// pick_transparent includes every volume surface, without requiring a
    /// touch handler or click action. The displayed depth still bounds the
    /// search so terrain and GPU-posed surfaces occlude CPU geometry.
    /// `select_probes` follows SelectReflectionProbes in LLToolSelect::handleMouseDown.
    pub fn selection_pick(
        &self,
        world: &World,
        ray: Option<(Vec3, Vec3)>,
        depth: Option<Vec3>,
        build: bool,
        select_probes: bool,
        far: f32,
    ) -> (Option<Vec3>, Option<usize>) {
        self.selection_pick_mode(world, ray, depth, build, select_probes, far, FacePick::Surface, false)
    }

    pub fn left_selection_pick(
        &self,
        world: &World,
        ray: Option<(Vec3, Vec3)>,
        depth: Option<Vec3>,
        build: bool,
        select_probes: bool,
        far: f32,
    ) -> (Option<Vec3>, Option<usize>) {
        self.selection_pick_mode(world, ray, depth, build, select_probes, far, self.build_pick(FacePick::Left), false)
    }

    /// The face rule of the build tools' selection clicks: every face with
    /// `pick_transparent` (Select invisible objects, Show transparency), as
    /// LLVOVolume::lineSegmentIntersect takes them all then
    /// (LLViewerWindow::pickImmediate); otherwise `base`, the left button's
    /// rule, which lets fully transparent Blend texels through.
    /// The other tools' picks follow `tool_pick`.
    pub(super) fn build_pick(&self, base: FacePick) -> FacePick {
        match (self.pick_transparent(), base) {
            (false, FacePick::Left) => FacePick::BuildLeft,
            (false, FacePick::Edit) => FacePick::BuildEdit,
            (false, _) => base,
            (true, FacePick::Edit) => FacePick::EditAll,
            (true, _) => FacePick::Surface,
        }
    }

    /// The face rule of the other picks while Build is open: every face with
    /// `transparent_picks`, as LLViewerWindow::pickAsync and pickImmediate
    /// force `pick_transparent` for every tool, the visible faces of worn
    /// unrigged meshes included; otherwise `base`, the tool's own rule.
    pub(super) fn tool_pick(&self, base: FacePick) -> FacePick {
        if self.transparent_picks() { FacePick::EditAll } else { base }
    }

    /// The photo camera's probe: the first object face within `far` m along
    /// `ray`, as Build's search finds it, what is not drawn included (a wall
    /// left out of the picture still stops the camera).
    pub fn photo_probe(&self, world: &World, ray: (Vec3, Vec3), far: f32) -> Option<Vec3> {
        self.selection_pick_mode(world, Some(ray), None, true, false, far, FacePick::Surface, true)
            .0
    }

    #[allow(clippy::too_many_arguments)] // Selection inputs, the button's alpha policy and the probe's.
    fn selection_pick_mode(
        &self,
        world: &World,
        ray: Option<(Vec3, Vec3)>,
        depth: Option<Vec3>,
        build: bool,
        select_probes: bool,
        far: f32,
        mode: FacePick,
        meets_hidden: bool,
    ) -> (Option<Vec3>, Option<usize>) {
        let now = Instant::now();
        let mut candidates = Vec::new();
        if let Some(ray) = ray {
            self.pick.ray_candidates(ray, &mut candidates);
        }
        let point = if !build && ray.is_some_and(|r| self.ignored_before(world, r, depth, far, now, Some(&candidates))) {
            ray.and_then(|r| self.point_behind_ignored_mode(world, r, far, now, Some(&candidates), mode, depth))
        } else {
            depth
        };
        if let Some(ray) = ray {
            // Up to the surface drawn under the cursor, wherever it is: the
            // GPU draws an object whose bounds reach into the draw distance
            // (cull.wgsl), so a large one shows surfaces beyond it, and a
            // click there selected nothing (#4869). With no depth (the sky,
            // the photo camera's probe), the draw distance bounds the ray as
            // before; with a depth, the depth does (`drawn_at`). A hit
            // farther than `DEPTH_NEAR` behind the depth is taken only when
            // it is the surface drawn there (`drawn_at`), at the depth's
            // point (read its surface on `surface_ray`). What is not drawn is
            // not clicked, with a depth or only the sky behind it: a hidden
            // rendering type, or what the photo or RLVa leaves out, as
            // `pick_objects` skips them. The photo camera's probe still meets
            // them (`photo_probe`): a wall left out of the picture stops it
            // as before. The Legacy Viewer casts
            // a CPU ray: LLPickInfo::fetchResults (llviewerwindow.cpp) 512 m
            // whatever the draw distance, over what LLOctreeIntersect::check
            // (llspatialpartition.cpp) finds drawn (its rendering type on,
            // visible). It needs no depth check: its ray meets no surface the
            // GPU posed elsewhere.
            let eye = self.last_cull.map_or(ray.0, |view| view.eye);
            let hits = ray_hits(&candidates, |&idx| {
                let g = self.gpu.get(idx)?;
                let o = world.objects.get(idx)?;
                if g.hud
                    || (!meets_hidden && (g.hidden || g.unseen || g.rlva_hidden))
                    || g.is_avatar
                    || g.rigged
                    || (g.owner_avatar.is_some() && o.visual_volume().is_mesh() && !worn_unrigged_mesh(o, g))
                    || (!select_probes && o.extra.reflection_probe.is_some())
                    || (!build && o.click_action == crate::interaction::code::IGNORE)
                    || !ray_may_hit(g, ray)
                {
                    return None;
                }
                let reach = match point {
                    Some(_) => drawn_reach(g, eye, far)?,
                    None => far,
                };
                let hit = self.face_hit_mode(world, idx, ray, now, true, mode)?;
                if !hit.t.is_finite() || hit.t > reach {
                    return None;
                }
                let Some(p) = point else {
                    return Some((hit.t, idx, ray.0 + ray.1 * hit.t));
                };
                // Drawn at the depth, ranked at the nearer of where the
                // texel's ray (the one the depth was drawn on) and the
                // click's meet it, so that what lies behind it on both comes
                // after it: on the click's alone, a surface a few centimetres
                // behind the one drawn there (a wall behind a poster) could
                // come before it, both seen at an angle; on the texel's alone,
                // a prim just behind it that the texel's ray misses could.
                let depth_t = (p - ray.0).dot(ray.1);
                let drawn = if hit.t >= depth_t - DEPTH_NEAR {
                    self.drawn_at(world, idx, ray.0, p, now, mode)
                } else {
                    None
                };
                if hit.t > depth_t + DEPTH_NEAR {
                    // (the ray may have gone on beside the part drawn
                    // there, through a gap of the same object)
                    Some((depth_t + drawn?, idx, p))
                } else {
                    Some((drawn.map_or(hit.t, |past| hit.t.min(depth_t + past)), idx, ray.0 + ray.1 * hit.t))
                }
            });
            let hit = nearest_hit(hits, |h| (h.0, h.1));
            if let Some((_, idx, at)) = hit {
                return (Some(at), Some(idx));
            }
            // No surface on the ray: the point is the land's (or an
            // avatar's), never an object whose box merely contains it. A
            // mesh's box spans all of it (a house, a fence, landscaping), and
            // the ground clicked beside the mesh inside that box opened the
            // object's menu instead of the land's. LLPickInfo takes an
            // object only from LLVOVolume::lineSegmentIntersect, its faces.
            let target = point
                .and_then(|p| self.interaction_at(world, p, now, build))
                .filter(|&idx| self.gpu.get(idx).is_some_and(|g| g.is_avatar));
            return (point, target);
        }
        // (no ray: only a point is known, the object around it)
        let target = point
            .and_then(|p| self.interaction_at(world, p, now, build))
            .filter(|&idx| select_probes || world.objects.get(idx).is_some_and(|o| o.extra.reflection_probe.is_none()));
        (point, target)
    }

    /// Aurora Weather: something solid within `far` m straight above
    /// `from` (a roof, a canopy, an umbrella held up): an object's face, not
    /// an avatar's nor a rigged mesh.
    pub fn covered_above(&self, world: &World, from: Vec3, far: f32) -> bool {
        let ray = (from, Vec3::Z);
        let mut candidates = Vec::new();
        self.pick.ray_candidates(ray, &mut candidates);
        let now = Instant::now();
        candidates.iter().any(|&idx| {
            let (Some(g), Some(o)) = (self.gpu.get(idx), world.objects.get(idx)) else {
                return false;
            };
            if g.hud || g.rigged || o.pcode != aurora_prim::params::LL_PCODE_VOLUME || !ray_may_hit(g, ray) {
                return false;
            }
            self.face_hit(world, idx, ray, now, false)
                .is_some_and(|hit| hit.t.is_finite() && hit.t >= 0.0 && hit.t <= far)
        })
    }

    /// Aurora Weather's tumbleweeds: something solid within `far` m of
    /// `from` along `dir` (unit): a wall, a fence, a tree (not an avatar,
    /// a rigged mesh, nor what is physical or moving).
    pub fn obstacle_ahead(&self, world: &World, from: Vec3, dir: Vec3, far: f32) -> bool {
        let ray = (from, dir);
        let mut candidates = Vec::new();
        self.pick.ray_candidates(ray, &mut candidates);
        let now = Instant::now();
        candidates.iter().any(|&idx| {
            let (Some(g), Some(o)) = (self.gpu.get(idx), world.objects.get(idx)) else {
                return false;
            };
            if g.hud || g.rigged || g.physical || g.is_avatar || o.pcode != aurora_prim::params::LL_PCODE_VOLUME || !ray_may_hit(g, ray) {
                return false;
            }
            self.face_hit(world, idx, ray, now, false)
                .is_some_and(|hit| hit.t.is_finite() && hit.t >= 0.0 && hit.t <= far)
        })
    }

    /// Aurora Weather: the height of the ground within `far` m straight below
    /// `from`: the terrain, or an object's face that does not move (not an
    /// avatar, a rigged mesh, nor what is physical or moving).
    pub fn ground_below(&self, world: &World, from: Vec3, far: f32) -> Option<f32> {
        let ray = (from, -Vec3::Z);
        let mut candidates = Vec::new();
        self.pick.ray_candidates(ray, &mut candidates);
        let now = Instant::now();
        let mut best = world.ground_height(from).filter(|h| *h <= from.z && from.z - *h <= far);
        for idx in candidates {
            let (Some(g), Some(o)) = (self.gpu.get(idx), world.objects.get(idx)) else {
                continue;
            };
            if g.hud || g.rigged || g.physical || g.is_avatar || o.pcode != aurora_prim::params::LL_PCODE_VOLUME || !ray_may_hit(g, ray) {
                continue;
            }
            if let Some(hit) = self.face_hit(world, idx, ray, now, false)
                && hit.t.is_finite()
                && hit.t >= 0.0
                && hit.t <= far
            {
                let z = from.z - hit.t;
                best = Some(best.map_or(z, |b| b.max(z)));
            }
        }
        best
    }

    /// LLToolPipette: sample the texture entry tint of the nearest volume face,
    /// independent of lighting, texture pixels, selection and modify rights.
    /// Candidate bounds and rendered triangles avoid a GPU readback.
    pub fn color_at_ray(&self, world: &World, ray: (Vec3, Vec3), hud: bool, far: f32) -> Option<(Uuid, [f32; 3])> {
        let (idx, face) = self.pipette_face_at_ray(world, ray, hud, far)?;
        let object = world.objects.get(idx)?;
        let color = object.te.as_ref()?.faces.get(face)?.color;
        Some((object.full_id, [color[0], color[1], color[2]]))
    }

    /// LLToolPipette's nearest volume face, shared by color and asset pickers.
    pub fn pipette_face_at_ray(&self, world: &World, ray: (Vec3, Vec3), hud: bool, far: f32) -> Option<(usize, usize)> {
        let mut candidates = Vec::new();
        if hud {
            let own = world.objects.index_of_uuid(&world.agent_id);
            candidates.extend(
                self.gpu
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, g)| (g.hud && g.owner_avatar == own && !world.hud_put_away(idx)).then_some(idx)),
            );
        } else {
            self.pick.ray_candidates(ray, &mut candidates);
        }
        let now = Instant::now();
        let hits = ray_hits(&candidates, |&idx| {
            let g = self.gpu.get(idx)?;
            let o = world.objects.get(idx)?;
            if g.hud != hud
                || g.rigged
                || o.extra.reflection_probe.is_some()
                || o.pcode != aurora_prim::params::LL_PCODE_VOLUME
                || !ray_may_hit(g, ray)
            {
                return None;
            }
            // (with `transparent_picks`, a face at alpha 0 too, and the
            // visible faces of worn unrigged meshes; a HUD keeps `Surface`,
            // which takes its whole faces)
            let mode = if hud {
                FacePick::Surface
            } else {
                self.tool_pick(FacePick::Surface)
            };
            let hit = self.face_hit_mode(world, idx, ray, now, self.transparent_picks(), mode)?;
            if !hit.t.is_finite() || !hud && hit.t > far {
                return None;
            }
            o.te.as_ref()?.faces.get(hit.face)?;
            Some((hit.t, idx, hit.face))
        });
        nearest_hit(hits, |h| (h.0, h.1)).map(|(_, idx, face)| (idx, face))
    }

    /// Texture/material placement uses the nearest volume face even through
    /// transparent texels and zero TE alpha (#2362). This deliberately extends
    /// LLToolDragAndDrop::dragOrDrop3D (indra/newview/lltooldraganddrop.cpp),
    /// whose ordinary inventory/rez pick skips those surfaces.
    pub fn resource_drop_face_at_ray(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        hud: bool,
        far: f32,
        candidates: &mut Vec<usize>,
    ) -> Option<(usize, usize)> {
        candidates.clear();
        if hud {
            let own = world.objects.index_of_uuid(&world.agent_id);
            candidates.extend(self.gpu.iter().enumerate().filter_map(|(idx, g)| {
                (g.hud && g.owner_avatar.is_some() && g.owner_avatar == own && !world.hud_put_away(idx)).then_some(idx)
            }));
        } else {
            self.pick.ray_candidates(ray, candidates);
        }
        let now = Instant::now();
        let hits = ray_hits(candidates, |&idx| {
            let g = self.gpu.get(idx)?;
            let o = world.objects.get(idx)?;
            if g.hud != hud
                || g.rigged
                || o.extra.reflection_probe.is_some()
                || !self.first_person_object_visible(idx, g)
                || (!g.is_avatar && !ray_may_hit(g, ray))
            {
                return None;
            }
            // Avatars/flora still occlude a resource drop, as they do a rez
            // pick. They must not redirect a texture onto a volume behind them.
            let (distance, face) = if g.is_avatar {
                (
                    ray_box(
                        ray.0,
                        ray.1,
                        avatar_center(world, idx, g) - Vec3::new(0.35, 0.35, 1.0),
                        avatar_center(world, idx, g) + Vec3::new(0.35, 0.35, 1.0),
                    )?,
                    None,
                )
            } else {
                let volume = o.pcode == aurora_prim::params::LL_PCODE_VOLUME;
                let mode = if volume { FacePick::Surface } else { FacePick::Inventory };
                let hit = self.face_hit_mode(world, idx, ray, now, volume, mode)?;
                let face = volume
                    .then_some(hit.face)
                    .filter(|&face| o.te.as_ref().is_some_and(|te| te.faces.get(face).is_some()));
                (hit.t, face)
            };
            (distance.is_finite() && distance > 0.0 && distance <= far).then_some((distance, idx, face))
        });
        let (distance, idx, face) = nearest_hit(hits, |h| (h.0, h.1))?;
        let face = face?;
        if !hud && Self::inventory_ground(world, ray, distance).is_some() {
            return None;
        }
        Some((idx, face))
    }

    /// Exact edit surfaces along the whole cursor ray, including hidden and
    /// occluded prims. Reuses hover's bounds index and the rendered triangles;
    /// the wheel never waits for a GPU depth readback.
    pub fn edit_ray_hits(&self, world: &World, ray: (Vec3, Vec3), hud: bool, select_probes: bool, select_limit: Option<f32>) -> Vec<usize> {
        self.edit_ray_hits_mode(world, ray, hud, select_probes, select_limit, FacePick::Surface)
    }

    /// The left button's hits along the ray, or every face with
    /// `transparent_picks` (`tool_pick`): the Place button's landing
    /// (`build::place`).
    pub fn left_edit_ray_hits(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        hud: bool,
        select_probes: bool,
        select_limit: Option<f32>,
    ) -> Vec<usize> {
        self.edit_ray_hits_mode(world, ray, hud, select_probes, select_limit, self.tool_pick(FacePick::Left))
    }

    /// The build face tool's hits (LLToolFace): `left_edit_ray_hits`, plus
    /// the visible faces of worn unrigged meshes.
    pub fn face_edit_ray_hits(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        hud: bool,
        select_probes: bool,
        select_limit: Option<f32>,
    ) -> Vec<usize> {
        self.edit_ray_hits_mode(world, ray, hud, select_probes, select_limit, self.build_pick(FacePick::Edit))
    }

    fn edit_ray_hits_mode(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        hud: bool,
        select_probes: bool,
        select_limit: Option<f32>,
        mode: FacePick,
    ) -> Vec<usize> {
        let mut candidates = Vec::new();
        if hud {
            let own = world.objects.index_of_uuid(&world.agent_id);
            candidates.extend(
                self.gpu
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, g)| (g.hud && g.owner_avatar == own && !world.hud_put_away(idx)).then_some(idx)),
            );
        } else {
            self.pick.ray_candidates(ray, &mut candidates);
        }
        let now = Instant::now();
        let mut hits = ray_hits(&candidates, |&idx| {
            let g = self.gpu.get(idx)?;
            let o = world.objects.get(idx)?;
            if g.hud != hud
                || (!select_probes && o.extra.reflection_probe.is_some())
                || !crate::build::selectable(world, idx)
                || !ray_may_hit(g, ray)
            {
                return None;
            }
            let hit = self.face_hit_mode(world, idx, ray, now, true, mode)?;
            if !hit.t.is_finite() || (!hud && select_limit.is_some_and(|max| (ray.0 + ray.1 * hit.t).distance(world.agent.position) > max))
            {
                return None;
            }
            Some((idx, hit.t))
        });
        hits.sort_unstable_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        hits.into_iter().map(|(idx, _)| idx).collect()
    }

    /// Inventory placement follows LLToolDragAndDrop::pick: hidden and rigged
    /// surfaces are excluded and texture holes let the ray through, except
    /// with `transparent_picks` (Build open with Select invisible objects
    /// on), which takes every face but rigged ones. CPU
    /// triangles use the maintained pick index without a GPU readback or wait.
    pub fn inventory_surface(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        far: f32,
        candidates: &mut Vec<usize>,
    ) -> Option<(Vec3, Option<usize>)> {
        self.pick.ray_candidates(ray, candidates);
        self.inventory_surface_among(world, ray, far, Some(candidates))
    }

    /// LLToolPlacer::raycastForNewObjPos: visible surfaces, excluding flora
    /// and avatars. Shared by the creation hologram and the actual click,
    /// without sampling the hologram or waiting for GPU depth.
    pub fn creation_surface(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        far: f32,
        candidates: &mut Vec<usize>,
    ) -> Option<(Vec3, Option<usize>)> {
        self.pick.ray_candidates(ray, candidates);
        candidates.retain(|&idx| world.objects.get(idx).is_some_and(|o| !o.is_avatar() && !o.is_tree()));
        self.inventory_surface_among(world, ray, far, Some(candidates))
    }

    fn inventory_surface_among(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        far: f32,
        among: Option<&[usize]>,
    ) -> Option<(Vec3, Option<usize>)> {
        let now = Instant::now();
        let mut nearest = far;
        let mut target = None;
        let mut found = false;
        for (idx, g) in self.pick_objects(among) {
            if g.hud || g.rigged {
                continue;
            }
            let t = if g.is_avatar {
                ray_box(
                    ray.0,
                    ray.1,
                    avatar_center(world, idx, g) - Vec3::new(0.35, 0.35, 1.0),
                    avatar_center(world, idx, g) + Vec3::new(0.35, 0.35, 1.0),
                )
            } else {
                // every face with `transparent_picks`: an inventory drop and
                // the creation tool while Build is open (LLToolDragAndDrop,
                // LLToolPlacer through LLViewerWindow::pickAsync)
                let transparent = self.transparent_picks();
                self.face_hit_mode(world, idx, ray, now, transparent, self.tool_pick(FacePick::Inventory))
                    .map(|h| h.t)
            };
            if let Some(t) = t
                && t > 0.0
                && t < nearest
            {
                nearest = t;
                target = Some(idx);
                found = true;
            }
        }
        if let Some(point) = Self::inventory_ground(world, ray, nearest) {
            return Some((point, None));
        }
        found.then_some((ray.0 + ray.1 * nearest, target))
    }

    /// Keep terrain occlusion identical for rez supports and face resources.
    fn inventory_ground(world: &World, ray: (Vec3, Vec3), nearest: f32) -> Option<Vec3> {
        // Same heightfield refinement as picking through IGNORE objects.
        let mut previous = 0.0;
        let mut t = 0.25;
        while t <= nearest {
            let p = ray.0 + ray.1 * t;
            if world.ground_height(p).is_some_and(|z| p.z <= z) {
                let (mut lo, mut hi) = (previous, t);
                for _ in 0..12 {
                    let mid = (lo + hi) * 0.5;
                    let p = ray.0 + ray.1 * mid;
                    if world.ground_height(p).is_some_and(|z| p.z <= z) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                return Some(ray.0 + ray.1 * hi);
            }
            previous = t;
            if t == nearest {
                break;
            }
            t = (t + 1.0).min(nearest);
        }
        None
    }

    /// The objects a search looks at, in index order: all of them, or the
    /// candidates the pick index found for the ray (hover.rs). The exact
    /// tests are the same either way.
    fn pick_objects<'a>(&'a self, among: Option<&'a [usize]>) -> impl Iterator<Item = (usize, &'a ObjGpu)> + 'a {
        let all = if among.is_some() { 0..0 } else { 0..self.gpu.len() };
        among
            .unwrap_or_default()
            .iter()
            .copied()
            .chain(all)
            .filter_map(|idx| Some((idx, self.gpu.get(idx)?)))
            // (what is not drawn is not picked: a hidden rendering type, as
            // LLPipeline::lineSegmentIntersectInWorld skips its partitions,
            // or what the photo leaves out)
            .filter(|(idx, gpu)| !gpu.hidden && !gpu.unseen && !gpu.rlva_hidden && self.first_person_object_visible(*idx, gpu))
    }

    pub fn click_bounds(&self, world: &World, idx: usize) -> Option<(Vec3, Vec3)> {
        let now = Instant::now();
        let (pos, rot, _) = Self::object_transform(world, idx, now, 0)?;
        let g = self.gpu.get(idx);
        let geom = g.and_then(|g| g.geom).and_then(|key| self.geom_ready(&key));
        let (mut min, mut max) = geom.map_or((-Vec3::splat(0.5), Vec3::splat(0.5)), |g| (g.min, g.max));
        if let Some(unbind) = g.and_then(|g| self.unbind_of(g)) {
            (min, max) = transformed_box(unbind, min, max);
        }
        let scale = world.visual_scale_at(idx, now);
        Some((pos + rot * ((min + max) * 0.5 * scale), (max - min) * scale))
    }

    /// The geometry drawn for object `idx` and its model matrix; its
    /// `pick_faces` hold the vertices on the CPU. The build tool's rectangle
    /// tests them, as LLViewerCamera::areVertsVisible walks the volume faces.
    /// None while it loads, and for a rigged mesh (bind pose).
    pub fn drawn_geometry(&self, world: &World, idx: usize, now: Instant) -> Option<(Mat4, Arc<GpuGeom>)> {
        let g = self.gpu.get(idx)?;
        let o = world.objects.get(idx)?;
        if g.rigged {
            return None;
        }
        let key = g.geom?;
        let geom = self.geom_ready(&key)?;
        let (pos, rot, _) = Self::object_transform(world, idx, now, 0)?;
        Some((self.drawn_model(g, o, world.visual_scale_at(idx, now), Some(key), pos, rot), geom))
    }

    /// The world triangles object `idx` shows: its drawn faces, without those
    /// at alpha 0 or under the transparent texture (`face_undrawn`). For the
    /// build tools' snap to objects; None while it loads, and for a rigged
    /// mesh, as `drawn_geometry`.
    pub fn visible_triangles(&self, world: &World, idx: usize, now: Instant) -> Option<Vec<[Vec3; 3]>> {
        let g = self.gpu.get(idx)?;
        let (model, geom) = self.drawn_geometry(world, idx, now)?;
        let mut out = Vec::new();
        for (face, f) in geom.pick_faces.iter().enumerate() {
            let Some(f) = f.as_ref().filter(|_| !Self::face_undrawn(g, face)) else {
                continue;
            };
            for t in f.indices.as_chunks::<3>().0 {
                let v = |k: u16| f.positions.get(k as usize).map(|p| model.transform_point3(Vec3::from(*p)));
                if let (Some(a), Some(b), Some(c)) = (v(t[0]), v(t[1]), v(t[2])) {
                    out.push([a, b, c]);
                }
            }
        }
        Some(out)
    }

    /// What undoes the bind shape of the geometry `g` draws: a skinned mesh
    /// drawn without a skeleton (`sync_plan`'s placement).
    fn unbind_of(&self, g: &ObjGpu) -> Option<Mat4> {
        match g.geom? {
            GeomKey::Mesh { id, .. } if !g.rigged => self.meshes.unbind(&id),
            _ => None,
        }
    }

    /// The model matrix of the geometry `g` draws for object `o`
    /// (`plants::geometry_model`, then `unbind_of`).
    pub(super) fn drawn_model(&self, g: &ObjGpu, o: &Object, scale: Vec3, key: Option<GeomKey>, pos: Vec3, rot: Quat) -> Mat4 {
        let model = super::plants::geometry_model(scale, o, key, pos, rot);
        self.unbind_of(g).map_or(model, |unbind| model * unbind)
    }

    pub(super) fn face_hit(
        &self,
        world: &World,
        idx: usize,
        ray: (Vec3, Vec3),
        now: Instant,
        include_hidden: bool,
    ) -> Option<pick::FaceHit> {
        self.face_hit_mode(world, idx, ray, now, include_hidden, FacePick::Surface)
    }

    pub(super) fn face_hit_mode(
        &self,
        world: &World,
        idx: usize,
        ray: (Vec3, Vec3),
        now: Instant,
        include_hidden: bool,
        mode: FacePick,
    ) -> Option<pick::FaceHit> {
        self.face_hit_in(world, idx, ray, now, include_hidden, mode, None)
    }

    pub(super) fn geometry_hit(&self, world: &World, idx: usize, ray: (Vec3, Vec3), now: Instant) -> Option<pick::FaceHit> {
        self.face_hit_mode(world, idx, ray, now, true, FacePick::Geometry)
    }

    /// Whether `idx` is the surface drawn at `depth`, a point read from the
    /// depth under the cursor: met within `DEPTH_NEAR` of it on the way from
    /// `origin`, and then how far past the depth (negative: in front). The
    /// depth is that of a render texel, up to a texel beside the click's
    /// ray: on a face seen at an angle far away, that puts it well short of
    /// or behind where the ray meets the same face, with any anti-aliasing
    /// (demo, FSR: 9 to 28 cm 70 to 120 m away; SMAA, the issue's settings:
    /// 7 to 34 cm 105 to 228 m away, #4869), and on a surface drawn in front
    /// (the terrain, an avatar, a wall) it is that surface's, which the face
    /// behind does not meet there. Only a hit in that stretch counts: a face
    /// of the same object farther in front writes no depth there (an
    /// invisible, blended or cut-out face), or the depth would be its own.
    /// An object whose bounding sphere does not reach the stretch is passed
    /// before its faces are cast.
    fn drawn_at(&self, world: &World, idx: usize, origin: Vec3, depth: Vec3, now: Instant, mode: FacePick) -> Option<f32> {
        let (center, radius) = self.gpu.get(idx)?.sphere();
        if radius > 0.0 && center.distance_squared(depth) > (radius * 1.05 + 0.05 + DEPTH_NEAR).powi(2) {
            return None;
        }
        let dir = (depth - origin).try_normalize()?;
        let hit = self.face_hit_mode(world, idx, (depth - dir * DEPTH_NEAR, dir), now, true, mode)?;
        (hit.t <= 2.0 * DEPTH_NEAR).then_some(hit.t - DEPTH_NEAR)
    }

    /// `face_hit` against the full-detail geometry held for foot placement
    /// (`foot_support`) once it is built, the drawn one until then.
    pub(super) fn support_hit(&self, world: &World, idx: usize, ray: (Vec3, Vec3), now: Instant) -> Option<pick::FaceHit> {
        let id = world.objects.get(idx)?.full_id;
        let held = self.foot_support.key(idx, id).filter(|key| self.geom_ready(key).is_some());
        self.face_hit_in(world, idx, ray, now, true, FacePick::Geometry, held)
    }

    /// `face_hit_mode` against `geometry` (another detail level of the
    /// drawn shape), or the drawn geometry.
    #[allow(clippy::too_many_arguments)] // face_hit_mode's inputs plus the geometry.
    fn face_hit_in(
        &self,
        world: &World,
        idx: usize,
        ray: (Vec3, Vec3),
        now: Instant,
        include_hidden: bool,
        mode: FacePick,
        geometry: Option<GeomKey>,
    ) -> Option<pick::FaceHit> {
        let o = world.objects.get(idx)?;
        let g = self.gpu.get(idx)?;
        if !self.first_person_object_visible(idx, g) {
            return None;
        }
        // The CPU triangles of a rigged mesh are in the bind pose. They must
        // never divert a touch from the surface actually drawn by the GPU
        // (#416, #419).
        if !g.hud && g.rigged {
            return None;
        }
        // Edit mode needs the faces the user sees on worn unrigged mesh, so
        // the face tool does not fall through to the world object behind.
        let only_hidden = !g.hud && worn_unrigged_mesh(o, g) && !matches!(mode, FacePick::Edit | FacePick::EditAll | FacePick::BuildEdit);
        if only_hidden && !include_hidden {
            return None;
        }
        let key = geometry.or(g.geom)?;
        let geom = self.geom_ready(&key)?;
        let (pos, rot, _) = Self::object_transform(world, idx, now, 0)?;
        let model = self.drawn_model(g, o, world.visual_scale_at(idx, now), Some(key), pos, rot);
        let inv = model.inverse();
        let counts = &self.exact_tests;
        counts.objects.fetch_add(1, Relaxed);
        ray_box(inv.transform_point3(ray.0), inv.transform_vector3(ray.1), geom.min, geom.max)?;
        counts.boxes.fetch_add(1, Relaxed);
        let faces = geom.pick_faces.iter().enumerate().filter_map(|(face, f)| {
            if mode == FacePick::Inventory {
                let draw = geom
                    .faces
                    .get(face)
                    .and_then(Option::as_ref)
                    .and_then(|a| g.faces.iter().find(|f| f.cmd.first_index == a.index_offset));
                if draw.is_none_or(|f| matches!(f.pass, Pass::Hidden)) {
                    return None;
                }
            }
            if mode == FacePick::LeftBlend && !self.blend_face_mode(world, o, g, face, mode == FacePick::LeftBlend) {
                return None;
            }
            let hud_click = g.hud && mode == FacePick::HudClick;
            // LLVOVolume::lineSegmentIntersect skips exactly alpha 0: a HUD
            // press keeps a face at 1/255, like the media hit test.
            let hidden = o.te.as_ref().is_some_and(|te| {
                let alpha = te.face(face).color[3];
                if hud_click || mode == FacePick::HudDrop {
                    alpha <= 0.0
                } else {
                    alpha < 0.004
                }
            });
            if only_hidden && !hidden && !Self::face_undrawn(g, face) {
                return None;
            }
            // LLToolPie::handleMouseDown presses with a transparent pick, and
            // a transparent attachment pick always wins: an invisible HUD
            // button takes the press even when only its root has the touch
            // script (a face HUD's close and minimise buttons). Only a hidden
            // prim media panel lets a press through to the button behind it,
            // unless its own prim shows the special cursor (specialHoverCursor).
            let hud_clicker =
                hud_click && (crate::interaction::special_hover_cursor(o) || !o.te.as_ref().is_some_and(|te| te.face(face).has_media()));
            let hud_button = mode == FacePick::HudDrop && crate::interaction::special_hover_cursor(o);
            if !include_hidden
                && super::plants::plant_face(o).is_none()
                && hidden
                && !(g.hud && mode == FacePick::Surface)
                && !hud_clicker
                && !hud_button
            {
                return None;
            }
            if matches!(mode, FacePick::BuildLeft | FacePick::BuildEdit) && !g.hud && Self::build_passes_invisible(o, g, face, hidden) {
                return None;
            }
            let f = f.as_ref()?;
            // (each branch below counts its own tests: through a
            // hierarchy a face tests no triangles one by one)
            Some(FaceTris {
                face,
                positions: &f.positions,
                uvs: &f.uvs,
                indices: &f.indices,
                accel: Some(&f.accel),
            })
        });
        // The ray in object space, as `pick::ray_faces_filtered` takes it
        // there; `build_hit` is its FaceHit built from a triangle hit.
        let (origin, dir) = (inv.transform_point3(ray.0), inv.transform_vector3(ray.1));
        // a legacy hover keeps its linear baseline for the hover/click
        // modes; the Geometry support traces used hierarchies in both
        // hover modes before this change and keep doing so (`face_accel_for`)
        let legacy_linear = self.hover.legacy() && mode != FacePick::Geometry;
        let build_hit = |f: &FaceTris, tri: [u16; 3], hit: &pick::TriangleHit| -> pick::FaceHit {
            let uv_of = |i: u16| f.uvs.get(i as usize).map(|a| Vec2::from_array(*a)).unwrap_or(Vec2::ZERO);
            let uv = uv_of(tri[0]) * (1.0 - hit.u - hit.v) + uv_of(tri[1]) * hit.u + uv_of(tri[2]) * hit.v;
            let normal = inv.transpose().transform_vector3(hit.e1.cross(hit.e2)).normalize_or_zero();
            let duv1 = uv_of(tri[1]) - uv_of(tri[0]);
            let duv2 = uv_of(tri[2]) - uv_of(tri[0]);
            let uv_det = duv1.x * duv2.y - duv1.y * duv2.x;
            let binormal = if uv_det.abs() > 1e-8 {
                model
                    .transform_vector3((hit.e2 * duv1.x - hit.e1 * duv2.x) / uv_det)
                    .normalize_or_zero()
            } else {
                Vec3::ZERO
            };
            pick::FaceHit {
                face: f.face,
                t: hit.t,
                uv,
                normal,
                binormal,
            }
        };
        if matches!(
            mode,
            FacePick::Left | FacePick::LeftBlend | FacePick::Edit | FacePick::BuildLeft | FacePick::BuildEdit
        ) && !g.hud
            && g.owner_avatar.is_none()
        {
            // LLVolume::lineSegmentIntersect rejects back faces. After a
            // texture hole, an invisible exit face must not reclaim the
            // click from the surface the GPU actually drew (#1574). A
            // large face is tested through its hierarchy when built
            // (`face_nearest_in_filtered`, as the support traces do),
            // every triangle until then: a press over a many-triangle
            // build paid for all of them, on every candidate.
            let actionable = std::cell::OnceCell::new();
            let mut best: Option<pick::FaceHit> = None;
            for f in faces {
                let bound = best.as_ref().map_or(f32::INFINITY, |b| b.t);
                let found = self.face_nearest_in_filtered(
                    &geom,
                    idx,
                    &f,
                    origin,
                    dir,
                    self.face_double_sided(world, o, f.face),
                    bound,
                    legacy_linear,
                    |tri, hit| {
                        let hit = build_hit(&f, tri, hit);
                        if !self.blend_face_mode(world, o, g, hit.face, true) {
                            return true;
                        }
                        if *actionable.get_or_init(|| self.touch_wins_alpha(world, idx)) {
                            return true;
                        }
                        self.left_face_mask(world, o, g, hit.face)
                            .is_none_or(|mask| mask.hits_exact(self.inventory_uv(world, o, &hit, model, ray, now)))
                    },
                );
                if let Some((hit, tri)) = found {
                    best = Some(build_hit(&f, tri, &hit));
                }
            }
            return best;
        }
        if mode == FacePick::Inventory || (g.hud && !include_hidden) {
            // The nearest hit of each face (through its hierarchy when
            // built, `face_nearest_in`), then the draw/alpha policy per
            // face below; the nearest kept hit wins, as before.
            let mut best: Option<pick::FaceHit> = None;
            for f in faces {
                let Some((thit, tri)) = self.face_nearest_in(
                    &geom,
                    idx,
                    &f,
                    origin,
                    dir,
                    self.face_double_sided(world, o, f.face),
                    f32::INFINITY,
                    legacy_linear,
                ) else {
                    continue;
                };
                let hit = build_hit(&f, tri, &thit);
                let tf = o.te.as_ref().map(|te| *te.face(hit.face)).unwrap_or_default();
                // LLToolPie::handleMouseDown prioritizes transparent
                // attachments. Left clicks own the whole HUD triangle in
                // every alpha mode, including Mask cutouts. Hover follows
                // the same target; quick movement keeps texture holes.
                // Right-click selection already includes hidden surfaces.
                let draw = geom
                    .faces
                    .get(hit.face)
                    .and_then(Option::as_ref)
                    .and_then(|a| g.faces.iter().find(|f| f.cmd.first_index == a.index_offset));
                let kept = if g.hud && matches!(mode, FacePick::Surface | FacePick::HudClick) {
                    Some(hit)
                } else if mode == FacePick::HudDrop && draw.is_none_or(|draw| draw.pass == Pass::Hidden) {
                    // Not drawn: an invisible button, or the transparent
                    // texture, whose texels a drop passes.
                    let texture = draw.map_or_else(|| o.visual_texture_face(hit.face).texture, |draw| draw.tex_id);
                    let mask = self.textures.pick_masks.get(&texture);
                    (texture != aurora_prim::te::TRANSPARENT_TEXTURE
                        && mask.is_none_or(|mask| mask.hits(self.inventory_uv(world, o, &hit, model, ray, now))))
                    .then_some(hit)
                } else if let Some(draw) = draw {
                    if g.hud && mode != FacePick::HudDrop && (draw.pass == Pass::Hidden || draw.te_alpha < 0.004) {
                        matches!(mode, FacePick::Surface | FacePick::HudClick).then_some(hit)
                    } else {
                        let ignore_alpha = draw.pbr_alpha == Some(0)
                            || matches!(
                                draw.legacy_alpha,
                                Some(legacy_mat::alpha_mode::NONE | legacy_mat::alpha_mode::EMISSIVE)
                            )
                            || (draw.legacy_alpha == Some(legacy_mat::alpha_mode::MASK)
                                && self.legacy_mats.peek(&tf.material_id).is_some_and(|m| m.alpha_cutoff == 0));
                        if ignore_alpha {
                            Some(hit)
                        } else if let Some(mask) = self.textures.pick_masks.get(&draw.tex_id) {
                            mask.hits(self.inventory_uv(world, o, &hit, model, ray, now)).then_some(hit)
                        } else {
                            Some(hit)
                        }
                    }
                } else {
                    None
                };
                if let Some(hit) = kept
                    && best.as_ref().is_none_or(|b| hit.t < b.t)
                {
                    best = Some(hit);
                }
            }
            return best;
        }
        // The nearest hit, through the faces' hierarchies when built
        // (`face_nearest_in`): the support traces (`Geometry`, every
        // frame) since #6457, and now every other mode too — a press or
        // a search over a many-triangle build tested every triangle of
        // every candidate, again and again.
        // LLVolume::lineSegmentIntersect rejects back-facing triangles.
        // Collisions still use both sides; interactions follow what is drawn.
        let mut best: Option<pick::FaceHit> = None;
        for f in faces {
            let bound = best.as_ref().map_or(f32::INFINITY, |b| b.t);
            let two_sided = mode == FacePick::Geometry || self.face_double_sided(world, o, f.face);
            if let Some((hit, tri)) = self.face_nearest_in(&geom, idx, &f, origin, dir, two_sided, bound, legacy_linear) {
                best = Some(build_hit(&f, tri, &hit));
            }
        }
        best
    }

    /// While the guard lives, the exact searches of this scene test
    /// every triangle in turn: no hierarchy, and none asked for. The
    /// `AURORA_HOVER_CHECK` reference searches (hover.rs: the hover
    /// search's and the clicks' full searches) take it, so the check
    /// compares the accelerated searches with an independent linear
    /// reference instead of with themselves once a hierarchy is built.
    pub(super) fn linear_reference(&self) -> LinearReference<'_> {
        self.linear_depth.fetch_add(1, Relaxed);
        LinearReference { scene: self }
    }

    fn linear_active(&self) -> bool {
        self.linear_depth.load(Relaxed) > 0
    }

    /// The exact-test counters since they were last taken (the demo
    /// benchmark logs them per interaction, app.rs).
    pub(crate) fn take_exact_tests(&self) -> [u64; 4] {
        self.exact_tests.take()
    }

    /// Pause pick build admission (the pool's gate, jobs.rs
    /// `pick_paused`): no pick asks for a hierarchy until the restore,
    /// however many slots builds finishing meanwhile hand back, and
    /// slot accounting itself is untouched. The demo benchmark's
    /// saturated round.
    pub(crate) fn hold_pick_slots(&self) {
        self.jobs.pick_paused.store(true, Relaxed);
    }

    /// Ask for the admission pause to end when the build release it is
    /// tied to completes (`restore_pick_slots_if_pending`, called from
    /// the release's completion path in app.rs): a press still waiting
    /// for its depth runs before its release, so restoring at the
    /// release step itself could free admission underneath it. The
    /// caller passes how many already-queued build releases complete
    /// before that one, so an earlier queued release cannot consume
    /// the restore ahead of a press queued behind it.
    pub(crate) fn request_restore_pick_slots(&self, skipping: u32) {
        self.restore_pick_slots_skip.store(skipping, Relaxed);
        self.restore_pick_slots_pending.store(true, Relaxed);
    }

    /// End a requested admission pause once its release completes: a
    /// completion ahead of the tied release only counts the skip down.
    pub(crate) fn restore_pick_slots_if_pending(&self) {
        if !self.restore_pick_slots_pending.load(Relaxed) {
            return;
        }
        if self.restore_pick_slots_skip.load(Relaxed) > 0 {
            self.restore_pick_slots_skip.fetch_sub(1, Relaxed);
            return;
        }
        self.restore_pick_slots_pending.store(false, Relaxed);
        self.jobs.pick_paused.store(false, Relaxed);
    }

    /// End a requested admission pause now: the release it was tied to
    /// was discarded (`drop_clicks`, click_pick.rs), so no completion
    /// will ever come for it.
    pub(crate) fn restore_pick_slots_now_if_pending(&self) {
        if self.restore_pick_slots_pending.swap(false, Relaxed) {
            self.restore_pick_slots_skip.store(0, Relaxed);
            self.jobs.pick_paused.store(false, Relaxed);
        }
    }

    /// The built hierarchy of a large face, asking for it (through the
    /// pool's build slots, as the hover search does) when it is not there
    /// yet; `None` until built, and for a flexible prim (its triangles
    /// change each frame, so a hierarchy would never be ready and asking
    /// for one would only spam jobs), and under a legacy hover
    /// (`AURORA_HOVER_LEGACY`, the `Geometry` support traces excepted):
    /// its old phase measures the hover and click searches without
    /// hierarchies, so the baseline stays honest. A linear reference
    /// search (`linear_reference`) gets none either.
    fn face_accel_for<'a>(&self, geom: &Arc<GpuGeom>, idx: usize, f: &FaceTris<'a>, legacy_linear: bool) -> Option<&'a pick_accel::Accel> {
        if f.indices.len() < pick_accel::MIN_TRIANGLES * 3 || self.flexibles.contains_key(&idx) || legacy_linear || self.linear_active() {
            return None;
        }
        f.accel.and_then(|a| a.for_ray(&self.jobs, geom, f.face))
    }

    /// The nearest hit of one face along the object-space ray
    /// (`origin`, `dir`), nearer than `bound`: through its hierarchy
    /// when built, every triangle until then (the support traces'
    /// search, `FacePick::Geometry` in `face_hit_in`).
    fn face_nearest_in(
        &self,
        geom: &Arc<GpuGeom>,
        idx: usize,
        f: &FaceTris,
        origin: Vec3,
        dir: Vec3,
        two_sided: bool,
        bound: f32,
        legacy_linear: bool,
    ) -> Option<(pick::TriangleHit, [u16; 3])> {
        if let Some(accel) = self.face_accel_for(geom, idx, f, legacy_linear) {
            self.exact_tests.hierarchies.fetch_add(1, Relaxed);
            return accel.nearest_hit(f.positions, f.indices, origin, dir, two_sided, bound);
        }
        self.face_nearest_brute(f, origin, dir, two_sided, bound, |_, _| true)
    }

    /// `face_nearest_in` keeping only hits `accepts` takes (a rejected
    /// hit tightens nothing, as the full search's filter).
    #[allow(clippy::too_many_arguments)]
    fn face_nearest_in_filtered<A: Fn([u16; 3], &pick::TriangleHit) -> bool>(
        &self,
        geom: &Arc<GpuGeom>,
        idx: usize,
        f: &FaceTris,
        origin: Vec3,
        dir: Vec3,
        two_sided: bool,
        bound: f32,
        legacy_linear: bool,
        accepts: A,
    ) -> Option<(pick::TriangleHit, [u16; 3])> {
        if let Some(accel) = self.face_accel_for(geom, idx, f, legacy_linear) {
            self.exact_tests.hierarchies.fetch_add(1, Relaxed);
            return accel.nearest_hit_filtered(f.positions, f.indices, origin, dir, two_sided, bound, accepts);
        }
        self.face_nearest_brute(f, origin, dir, two_sided, bound, accepts)
    }

    /// Every triangle of the face in turn, keeping the nearest accepted
    /// hit nearer than `bound` (the search the hierarchies replace).
    fn face_nearest_brute<A: Fn([u16; 3], &pick::TriangleHit) -> bool>(
        &self,
        f: &FaceTris,
        origin: Vec3,
        dir: Vec3,
        two_sided: bool,
        bound: f32,
        accepts: A,
    ) -> Option<(pick::TriangleHit, [u16; 3])> {
        self.exact_tests.triangles.fetch_add(f.indices.len() as u64 / 3, Relaxed);
        let mut bound = bound;
        let mut found = None;
        for tri in f.indices.as_chunks::<3>().0 {
            let p = |i: u16| f.positions.get(i as usize).map(|p| Vec3::from_array(*p));
            let (Some(p0), Some(p1), Some(p2)) = (p(tri[0]), p(tri[1]), p(tri[2])) else {
                continue;
            };
            if let Some(hit) = pick::ray_triangle(origin, dir, p0, p1, p2, two_sided)
                && hit.t > 0.0
                && hit.t < bound
                && accepts(*tri, &hit)
            {
                bound = hit.t;
                found = Some((hit, *tri));
            }
        }
        found
    }

    pub(crate) fn face_double_sided(&self, world: &World, o: &Object, face: usize) -> bool {
        let Some(id) = o.visual_material(face) else {
            return false;
        };
        let mut material = self.materials.peek(&id).map(|m| (*m).clone()).unwrap_or_default();
        if let Some((_, ov)) = world
            .gltf_overrides
            .get(&o.key)
            .and_then(|s| s.iter().rev().find(|(fi, _)| *fi as usize == face))
        {
            material.apply_override(ov);
        }
        material.double_sided
    }

    /// LLToolPie::handleMouseDown / LLVOVolume::lineSegmentIntersect:
    /// pick_transparent retains deliberately invisible surfaces. Their
    /// transparent texture must not erase either the click or its UVs (#2269).
    /// Ordinary Blend texture holes still use the exact alpha threshold.
    fn left_face_mask(&self, world: &World, o: &Object, g: &ObjGpu, face: usize) -> Option<&super::textures::PickMask> {
        let draw = g.faces.iter().find(|draw| usize::from(draw.te_index) == face);
        let invisible = draw.map_or_else(
            || super::te_invisible(o, face),
            |draw| draw.pass == Pass::Hidden || draw.fully_transparent(),
        );
        if invisible || !self.blend_face_mode(world, o, g, face, true) {
            return None;
        }
        let texture = draw.map_or_else(|| o.visual_texture_face(face).texture, |draw| draw.tex_id);
        self.textures.pick_masks.get(&texture)
    }

    /// With no material, the build UI's alpha-channel default is Blend,
    /// even when binary texture pixels are rendered as an automatic mask.
    fn blend_face_mode(&self, world: &World, o: &Object, g: &ObjGpu, face: usize, left: bool) -> bool {
        // LLToolPie::handleMouseDown's transparent pick also reaches Mask
        // texels on scripted/actionable objects. The visible/camera pick
        // and HUD policy retain their displayed cutouts.
        let mask_intercepts = || {
            left && !g.hud
                && world
                    .objects
                    .index_of_uuid(&o.full_id)
                    .is_some_and(|idx| self.touch_wins_alpha(world, idx))
        };
        if let Some(draw) = g.faces.iter().find(|draw| usize::from(draw.te_index) == face) {
            if left && !g.hud && (draw.pass == Pass::Hidden || draw.fully_transparent()) {
                return true;
            }
            if let Some(mode) = draw.pbr_alpha {
                return mode == 1 || (mode == 2 && mask_intercepts());
            }
            if let Some(mode) = draw.legacy_alpha {
                return mode == legacy_mat::alpha_mode::BLEND || (mode == legacy_mat::alpha_mode::MASK && mask_intercepts());
            }
            let alpha = self
                .textures
                .alpha_by_slot
                .get(draw.base_slot as usize)
                .copied()
                .unwrap_or_default();
            return draw.te_alpha < 0.999
                || alpha == AlphaKind::Blend
                || (left && !g.hud && g.owner_avatar.is_none() && alpha == AlphaKind::Mask);
        }
        // A zero-alpha TE can omit the draw record even when its legacy
        // material explicitly selects Opaque or Mask. It still stops a press.
        if left && !g.hud && super::te_invisible(o, face) {
            return true;
        }
        if let Some(id) = o.visual_material(face) {
            let mut material = self.materials.peek(&id).map(|m| (*m).clone()).unwrap_or_default();
            if let Some((_, ov)) = world
                .gltf_overrides
                .get(&o.key)
                .and_then(|s| s.iter().rev().find(|(fi, _)| usize::from(*fi) == face))
            {
                material.apply_override(ov);
            }
            return material.alpha_mode == aurora_assets::AlphaMode::Blend
                || (material.alpha_mode == aurora_assets::AlphaMode::Mask && mask_intercepts());
        }
        let tf = o.visual_texture_face(face);
        if let Some(material) = self.legacy_mats.peek(&tf.material_id) {
            return material.diffuse_alpha_mode == legacy_mat::alpha_mode::BLEND
                || (material.diffuse_alpha_mode == legacy_mat::alpha_mode::MASK && mask_intercepts());
        }
        tf.color[3] < 0.999
    }

    /// Includes faces omitted from the draw records because their TE alpha
    /// is zero, so the hover index can keep their material class as well.
    pub(super) fn has_blend_face(&self, world: &World, idx: usize) -> bool {
        self.has_blend_face_mode(world, idx, true)
    }

    fn has_blend_face_mode(&self, world: &World, idx: usize, left: bool) -> bool {
        let (Some(o), Some(g)) = (world.objects.get(idx), self.gpu.get(idx)) else {
            return false;
        };
        if let Some(geom) = g.geom.and_then(|key| self.geom_ready(&key)) {
            return geom
                .pick_faces
                .iter()
                .enumerate()
                .any(|(face, geometry)| geometry.is_some() && self.blend_face_mode(world, o, g, face, left));
        }
        g.faces
            .iter()
            .any(|draw| self.blend_face_mode(world, o, g, usize::from(draw.te_index), left))
    }

    /// The distance at which the ray meets the triangles of an object
    /// (`face_hit(…).t`). For the candidates of the hover search (`among`),
    /// through the hierarchies of its large faces when they are built.
    fn hit_distance(
        &self,
        world: &World,
        idx: usize,
        ray: (Vec3, Vec3),
        now: Instant,
        include_hidden: bool,
        among: Option<&[usize]>,
    ) -> Option<f32> {
        if among.is_some() && !self.hover.legacy() && self.gpu.get(idx).is_some_and(|g| !g.hud) {
            self.face_distance(world, idx, ray, now, include_hidden, FacePick::Surface)
        } else {
            self.face_hit(world, idx, ray, now, include_hidden).map(|h| h.t)
        }
    }

    /// The same left-button triangle/alpha rules for a distance-only query.
    /// Indexed priority searches can reuse the large-face hierarchy; the
    /// full search goes through it too once built (pick_accel's
    /// tests compare it with testing every triangle), except under a
    /// linear reference (`linear_reference`), where it tests every
    /// triangle as the independent reference the check compares with.
    fn left_hit_distance(
        &self,
        world: &World,
        idx: usize,
        ray: (Vec3, Vec3),
        now: Instant,
        include_hidden: bool,
        among: Option<&[usize]>,
    ) -> Option<f32> {
        let g = self.gpu.get(idx)?;
        if !self.first_person_object_visible(idx, g) {
            return None;
        }
        if among.is_some() && !self.hover.legacy() && !g.hud {
            self.face_distance(world, idx, ray, now, include_hidden, FacePick::Left)
        } else {
            self.face_hit_mode(world, idx, ray, now, include_hidden, FacePick::Left)
                .map(|hit| hit.t)
        }
    }

    /// LLToolPie::handleMouseDown: the transparent pick (alpha ignored) wins
    /// when its object has a touch script or a click action of its own, so
    /// the clear texels of such an object never let a left click through; a
    /// click action of None does not count.
    pub(super) fn touch_wins_alpha(&self, world: &World, idx: usize) -> bool {
        crate::interaction::target(world, idx, &HashMap::new()).is_some_and(|t| t.action != crate::interaction::Action::Disabled)
    }

    /// `face_hit(…).t` of an object of the world (not a HUD): the same
    /// box, the same faces, the same test of the same triangles, except
    /// those the hierarchy of a face rules out (pick_accel.rs). A large
    /// face of a mesh or a sculpt without its hierarchy asks for it and is
    /// tested triangle by triangle meanwhile. (Not the prims: a flexible
    /// one replaces its triangles at each frame.)
    fn face_distance(
        &self,
        world: &World,
        idx: usize,
        ray: (Vec3, Vec3),
        now: Instant,
        include_hidden: bool,
        mode: FacePick,
    ) -> Option<f32> {
        let o = world.objects.get(idx)?;
        let g = self.gpu.get(idx)?;
        if g.rigged {
            return None;
        }
        let only_hidden = worn_unrigged_mesh(o, g);
        if only_hidden && !include_hidden {
            return None;
        }
        let key = g.geom?;
        let geom = self.geom_ready(&key)?;
        let (pos, rot, _) = Self::object_transform(world, idx, now, 0)?;
        let model = self.drawn_model(g, o, world.visual_scale_at(idx, now), Some(key), pos, rot);
        let inv = model.inverse();
        // (the ray in object space, as `pick::ray_faces` takes it there)
        let (origin, dir) = (inv.transform_point3(ray.0), inv.transform_vector3(ray.1));
        let counts = &self.exact_tests;
        counts.objects.fetch_add(1, Relaxed);
        ray_box(origin, dir, geom.min, geom.max)?;
        counts.boxes.fetch_add(1, Relaxed);
        let large = !matches!(key, GeomKey::Prim { .. });
        let mut best = f32::INFINITY;
        let scripted = std::cell::OnceCell::new();
        for (face, f) in geom.pick_faces.iter().enumerate() {
            if mode == FacePick::Solid && !self.solid_face(g, face) {
                continue;
            }
            if mode == FacePick::LeftBlend && !self.blend_face_mode(world, o, g, face, mode == FacePick::LeftBlend) {
                continue;
            }
            let hidden = o.te.as_ref().is_some_and(|te| te.face(face).color[3] < 0.004);
            if only_hidden && !hidden && !Self::face_undrawn(g, face) {
                continue;
            }
            // (`solid_face` tells what is drawn: an opaque glTF material
            // ignores that alpha)
            if !include_hidden && mode != FacePick::Solid && super::plants::plant_face(o).is_none() && hidden {
                continue;
            }
            let Some(f) = f else { continue };
            let two_sided = mode == FacePick::Geometry || self.face_double_sided(world, o, face);
            let mask = if matches!(mode, FacePick::Left | FacePick::LeftBlend | FacePick::Edit)
                && !g.hud
                && g.owner_avatar.is_none()
                && self.blend_face_mode(world, o, g, face, true)
                && !*scripted.get_or_init(|| self.touch_wins_alpha(world, idx))
            {
                self.left_face_mask(world, o, g, face)
            } else {
                None
            };
            let accepts = |tri: [u16; 3], hit: &pick::TriangleHit| {
                mask.is_none_or(|mask| {
                    let uv = |i: u16| f.uvs.get(i as usize).map_or(Vec2::ZERO, |uv| Vec2::from_array(*uv));
                    let hit = pick::FaceHit {
                        face,
                        t: hit.t,
                        uv: uv(tri[0]) * (1.0 - hit.u - hit.v) + uv(tri[1]) * hit.u + uv(tri[2]) * hit.v,
                        normal: inv.transpose().transform_vector3(hit.e1.cross(hit.e2)).normalize_or_zero(),
                        binormal: Vec3::ZERO,
                    };
                    mask.hits_exact(self.inventory_uv(world, o, &hit, model, ray, now))
                })
            };
            let accel = if large && f.indices.len() >= pick_accel::MIN_TRIANGLES * 3 && !self.linear_active() {
                f.accel.for_ray(&self.jobs, &geom, face)
            } else {
                None
            };
            if let Some(accel) = accel {
                counts.hierarchies.fetch_add(1, Relaxed);
                best = accel.nearest_filtered(&f.positions, &f.indices, origin, dir, two_sided, best, accepts);
                continue;
            }
            counts.triangles.fetch_add(f.indices.len() as u64 / 3, Relaxed);
            for tri in f.indices.as_chunks::<3>().0 {
                let p = |i: u16| f.positions.get(i as usize).map(|p| Vec3::from_array(*p));
                let (Some(p0), Some(p1), Some(p2)) = (p(tri[0]), p(tri[1]), p(tri[2])) else {
                    continue;
                };
                if let Some(hit) = pick::ray_triangle(origin, dir, p0, p1, p2, two_sided)
                    && hit.t > 0.0
                    && hit.t < best
                    && accepts(*tri, &hit)
                {
                    best = hit.t;
                }
            }
        }
        (best < f32::INFINITY).then_some(best)
    }

    /// Same coordinate conventions as object.wgsl, evaluated only for a hit
    /// with a resident alpha mask. Material clones contain fixed-size fields.
    fn inventory_uv(&self, world: &World, o: &Object, hit: &pick::FaceHit, model: Mat4, ray: (Vec3, Vec3), now: Instant) -> Vec2 {
        use aurora_render::tex_anim::{AnimClock, TexXform, clock_counter, frame_from_counter};
        let tf = super::plants::plant_face(o).unwrap_or_else(|| o.te.as_ref().map(|te| *te.face(hit.face)).unwrap_or_default());
        let mut st = hit.uv;
        if tf.planar() {
            let p = model.inverse().transform_point3(ray.0 + ray.1 * hit.t) * o.visual_scale_at(now);
            let n = model.transpose().transform_vector3(hit.normal).normalize_or_zero();
            st = planar_st(p, n);
        }
        let material = o.visual_material(hit.face);
        let clock = AnimClock::new(o.tex_anim_clock.start);
        let animated = tex_anim_record(o, hit.face, &tf, clock);
        if let Some(anim) = animated
            && let Some(ta) = o.tex_anim
        {
            let params = crate::world::objects::tex_anim_params(&ta);
            let time = clock.now(now);
            let counter = clock_counter(
                &params,
                time[0].wrapping_sub(anim.anim[0]) as i32,
                f32::from_bits(time[1]),
                f32::from_bits(anim.anim[0]),
            );
            st = Vec2::from_array(
                frame_from_counter(
                    &params,
                    counter,
                    &TexXform {
                        rot: tf.rotation,
                        scale: [tf.scale_s, tf.scale_t],
                        offset: [tf.offset_s, tf.offset_t],
                    },
                )
                .apply(st.to_array()),
            );
        }
        if let Some(id) = material {
            let loaded = self.materials.peek(&id);
            let mut m = loaded.as_ref().map(|m| (**m).clone()).unwrap_or_default();
            if loaded.is_some()
                && let Some((_, ov)) = world
                    .gltf_overrides
                    .get(&o.key)
                    .and_then(|s| s.iter().rev().find(|(fi, _)| *fi as usize == hit.face))
            {
                m.apply_override(ov);
            }
            let t = m.transforms[0];
            let v = Vec2::new(st.x, 1.0 - st.y) * Vec2::from_array(t.scale);
            let (sin, cos) = t.rotation.sin_cos();
            let uv = Vec2::new(cos * v.x + sin * v.y, -sin * v.x + cos * v.y) + Vec2::from_array(t.offset);
            Vec2::new(uv.x, 1.0 - uv.y)
        } else if animated.is_some() {
            st
        } else {
            pick::te_transform(st, [tf.scale_s, tf.scale_t], [tf.offset_s, tf.offset_t], tf.rotation)
        }
    }

    /// The ray on which to read the surface of an object a selection pick
    /// on `ray` took at `point`: `ray` itself when the point lies on it;
    /// else the ray to the point from just before it, as `drawn_at` cast
    /// it. A far face is taken at the depth drawn under the cursor, beside
    /// the ray (#4869), where the ray may meet another face of the object
    /// behind: the face, its coordinates and the position a touch or a grab
    /// sends are then the drawn one's.
    pub fn surface_ray(ray: (Vec3, Vec3), point: Vec3) -> (Vec3, Vec3) {
        let off = point - ray.0;
        if (off - ray.1 * off.dot(ray.1)).length() <= 1e-3 {
            return ray;
        }
        off.try_normalize().map_or(ray, |dir| (point - dir * DEPTH_NEAR, dir))
    }

    /// The point by which an object a selection pick on `ray` took at
    /// `point` bounds the faces the GPU drew behind it on that ray
    /// (`Scene::designated`): the farther along it of `point` and where the
    /// ray meets the object. A far face taken at the depth beside the ray
    /// (#4869) can lie nearer along it than the object does on the ray,
    /// where an attachment drawn in front of the object would be cut off.
    /// `left`: the search was the left button's (`left_selection_pick`),
    /// whose faces let a fully transparent texel through (`build_pick`).
    pub fn found_bound(&self, world: &World, idx: usize, ray: (Vec3, Vec3), point: Vec3, left: bool) -> Vec3 {
        // the build tools' search and its bound share one face rule
        let mode = if left { self.build_pick(FacePick::Left) } else { FacePick::Surface };
        let Some(hit) = self.face_hit_mode(world, idx, ray, Instant::now(), true, mode) else {
            return point;
        };
        if hit.t > (point - ray.0).dot(ray.1) {
            ray.0 + ray.1 * hit.t
        } else {
            point
        }
    }

    pub fn touch_surface(&self, world: &World, idx: usize, ray: (Vec3, Vec3)) -> Option<TouchSurface> {
        self.touch_surface_mode(world, idx, ray, FacePick::Surface)
    }

    pub fn left_touch_surface(&self, world: &World, idx: usize, ray: (Vec3, Vec3)) -> Option<TouchSurface> {
        self.touch_surface_mode(world, idx, ray, FacePick::Left)
    }

    /// Face / TE pick for the build face tool: same as left click, but worn
    /// unrigged meshes keep their visible faces; every face with
    /// `pick_transparent` (`build_pick`).
    pub fn edit_touch_surface(&self, world: &World, idx: usize, ray: (Vec3, Vec3)) -> Option<TouchSurface> {
        self.touch_surface_mode(world, idx, ray, self.build_pick(FacePick::Edit))
    }

    /// The surface under the creation tool and the Place button's landing
    /// (`build::place`): the left button's rule, or every face with
    /// `transparent_picks` (`tool_pick`).
    pub fn place_touch_surface(&self, world: &World, idx: usize, ray: (Vec3, Vec3)) -> Option<TouchSurface> {
        self.touch_surface_mode(world, idx, ray, self.tool_pick(FacePick::Left))
    }

    /// The surface the move and grab tools' selection click took, under the
    /// same rule as their search (`left_selection_pick`, `build_pick`).
    pub fn build_touch_surface(&self, world: &World, idx: usize, ray: (Vec3, Vec3)) -> Option<TouchSurface> {
        self.touch_surface_mode(world, idx, ray, self.build_pick(FacePick::Left))
    }

    /// World point of an edit face hit, for comparing with GPU-posed picks.
    pub fn edit_hit_point(&self, world: &World, idx: usize, ray: (Vec3, Vec3)) -> Option<Vec3> {
        let hit = self.face_hit_mode(world, idx, ray, Instant::now(), true, self.build_pick(FacePick::Edit))?;
        Some(ray.0 + ray.1 * hit.t)
    }

    fn touch_surface_mode(&self, world: &World, idx: usize, ray: (Vec3, Vec3), mode: FacePick) -> Option<TouchSurface> {
        let o = world.objects.get(idx)?;
        let hit = self.face_hit_mode(world, idx, ray, Instant::now(), true, mode)?;
        let tf = o.te.as_ref().map(|t| *t.face(hit.face)).unwrap_or_default();
        let uv = pick::te_transform(hit.uv, [tf.scale_s, tf.scale_t], [tf.offset_s, tf.offset_t], tf.rotation);
        let mut position = ray.0 + ray.1 * hit.t;
        if let Some(root) = world.hud_root(idx) {
            let id = world.objects.get(root)?.full_id;
            let pivot = Self::object_transform(world, root, Instant::now(), 0)?.0;
            // Scripts receive the original HUD coordinates, never visual zoom.
            position = pivot - world.hud_scales.offset(id) + (position - pivot) / world.hud_scales.scale(id);
        }
        Some(TouchSurface {
            uv: uv.extend(0.0),
            st: hit.uv.extend(0.0),
            face: hit.face as i32,
            position: position
                - if self.gpu.get(idx)?.hud {
                    Vec3::ZERO
                } else {
                    world.region_offset(o.key.region)?
                },
            normal: hit.normal,
            binormal: hit.binormal,
        })
    }

    /// Usually keep the GPU depth pick. Only trace past it when an ignored
    /// object's triangles actually intercept the ray; it stays visible.
    pub fn interaction_point(&self, world: &World, ray: Option<(Vec3, Vec3)>, depth: Option<Vec3>, build: bool, far: f32) -> Option<Vec3> {
        self.interaction_point_among(world, ray, depth, build, far, None)
    }

    /// `interaction_point` over the objects of `among` (None: all).
    pub(super) fn interaction_point_among(
        &self,
        world: &World,
        ray: Option<(Vec3, Vec3)>,
        depth: Option<Vec3>,
        build: bool,
        far: f32,
        among: Option<&[usize]>,
    ) -> Option<Vec3> {
        if build {
            return depth;
        }
        let ray = ray?;
        let now = Instant::now();
        if !self.ignored_before(world, ray, depth, far, now, among) {
            return self.transparent_action_point(world, ray, depth, false, far, among);
        }
        self.point_behind_ignored(world, ray, far, now, among, depth)
    }

    /// First step of `interaction_point`: whether the triangles of an
    /// object set to IGNORE meet the ray before the depth point.
    pub(super) fn ignored_before(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        depth: Option<Vec3>,
        far: f32,
        now: Instant,
        among: Option<&[usize]>,
    ) -> bool {
        let limit = depth.map_or(far, |p| (p - ray.0).dot(ray.1) + 0.1);
        self.pick_objects(among).any(|(idx, g)| {
            !g.faces.is_empty()
                && !g.hud
                && world
                    .objects
                    .get(idx)
                    .is_some_and(|o| o.click_action == crate::interaction::code::IGNORE && o.extra.reflection_probe.is_none())
                && ray_may_hit(g, ray)
                && self.hit_distance(world, idx, ray, now, true, among).is_some_and(|t| t <= limit)
        })
    }

    /// `interaction_point` once an ignored object is in the way: the
    /// nearest surface that is not ignored, traced on the CPU.
    pub(super) fn point_behind_ignored(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        far: f32,
        now: Instant,
        among: Option<&[usize]>,
        depth: Option<Vec3>,
    ) -> Option<Vec3> {
        self.point_behind_ignored_mode(world, ray, far, now, among, FacePick::Surface, depth)
    }

    pub(super) fn point_behind_ignored_mode(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        far: f32,
        now: Instant,
        among: Option<&[usize]>,
        mode: FacePick,
        depth: Option<Vec3>,
    ) -> Option<Vec3> {
        // The depth under the cursor is the ignored prim's own face (hover
        // and the menu read the displayed depth), so it is only a lower
        // bound: look on to the 512 m pick ray, as LLPickInfo::fetchResults
        // does, or to a depth farther than that. A hit exactly on the depth
        // must count (`t < nearest`), and one past the draw distance only
        // when that object is drawn (#5334).
        // With no depth (the renderer supplied none: the sky) the search keeps
        // the draw distance, as before the pick ray reached past it.
        let has_depth = depth.is_some_and(|point| (point - ray.0).dot(ray.1).is_finite());
        let limit = if has_depth {
            drawn_search_limit(ray, depth, far).max(far.max(PICK_RAY))
        } else {
            far
        };
        let mut nearest = if limit > far { limit + DEPTH_NEAR } else { far };
        let eye = self.last_cull.map_or(ray.0, |view| view.eye);
        let mut found = false;
        for (idx, g) in self.pick_objects(among) {
            let Some(o) = world.objects.get(idx) else { continue };
            if g.faces.is_empty() || g.hud || o.extra.reflection_probe.is_some() || o.click_action == crate::interaction::code::IGNORE {
                continue;
            }
            if !g.is_avatar && !ray_may_hit(g, ray) {
                continue;
            }
            let t = if g.is_avatar {
                ray_box(
                    ray.0,
                    ray.1,
                    avatar_center(world, idx, g) - Vec3::new(0.35, 0.35, 1.0),
                    avatar_center(world, idx, g) + Vec3::new(0.35, 0.35, 1.0),
                )
            } else if matches!(mode, FacePick::Left | FacePick::BuildLeft) {
                self.face_hit_mode(world, idx, ray, now, false, mode).map(|h| h.t)
            } else {
                self.hit_distance(world, idx, ray, now, false, among)
            };
            if let Some(t) = t
                && t > 0.0
                && t < nearest
                // Avatars keep stopping the search past the draw distance, as
                // the GPU pick does; other objects need to be drawn there, and
                // only as far as that reach (unknown bounds stay at `far`).
                && (g.is_avatar || drawn_for_pick(self, g, eye, far, t))
            {
                nearest = t;
                found = true;
            }
        }
        // Terrain can also be the target behind an ignored screen.
        let mut previous = 0.0;
        let mut t = 1.0;
        while t < nearest {
            let p = ray.0 + ray.1 * t;
            if world.ground_height(p).is_some_and(|z| p.z <= z) {
                let mut lo = previous;
                let mut hi = t;
                for _ in 0..10 {
                    let mid = (lo + hi) * 0.5;
                    let p = ray.0 + ray.1 * mid;
                    if world.ground_height(p).is_some_and(|z| p.z <= z) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                nearest = hi;
                found = true;
                break;
            }
            previous = t;
            // from 2^24 m on a step of 1 m can leave `t` unchanged (f32),
            // and the depth behind an ignored prim can be that far (#5021)
            let next = t + 1.0;
            if next <= t {
                break;
            }
            t = next;
        }
        found.then_some(ray.0 + ray.1 * nearest)
    }

    /// The nearest surface the CPU finds along `ray` between `from` and
    /// `limit`, leaving out what it cannot place (rigged meshes, meshes worn
    /// by an avatar) and the avatar `wearer`, whose box holds what it wears.
    /// What a left click finds behind a rigged mesh it passes through
    /// (drawn.rs): nothing before that mesh's face is a surface (the GPU
    /// drew it nearest), not even a box of our avatar the ray grazes.
    /// Among the objects of `among` (None: all).
    pub(super) fn point_behind_rigged(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        from: f32,
        limit: f32,
        far: f32,
        wearer: Option<usize>,
        among: Option<&[usize]>,
    ) -> Option<Vec3> {
        let now = Instant::now();
        let eye = self.last_cull.map_or(ray.0, |view| view.eye);
        let mut nearest = limit;
        let mut found = false;
        for (idx, g) in self.pick_objects(among) {
            let Some(o) = world.objects.get(idx) else { continue };
            if g.hud
                || g.rigged
                || Some(idx) == wearer
                || o.extra.reflection_probe.is_some()
                || o.click_action == crate::interaction::code::IGNORE
            {
                continue;
            }
            // an invisible clicker under the mesh, often partly inside the
            // body it is worn on (#1241): its alpha-0 faces count, as in the
            // Legacy Viewer's transparent pick, which never sees the rigged
            // mesh in front of it
            let clicker = !g.is_avatar && self.invisible_clicker(world, idx, g, o);
            if (g.faces.is_empty() && !clicker)
                || (g.owner_avatar.is_some() && !g.is_avatar && o.visual_volume().is_mesh() && !(clicker && worn_unrigged_mesh(o, g)))
            {
                continue;
            }
            let t = if g.is_avatar {
                ray_box(
                    ray.0,
                    ray.1,
                    avatar_center(world, idx, g) - Vec3::new(0.35, 0.35, 1.0),
                    avatar_center(world, idx, g) + Vec3::new(0.35, 0.35, 1.0),
                )
            } else if ray_may_hit(g, ray) {
                self.face_hit_mode(world, idx, ray, now, clicker, FacePick::Left).map(|h| h.t)
            } else {
                None
            };
            if let Some(t) = t
                && t >= from
                && t < nearest
                // Avatars keep stopping the search past the draw distance, as
                // the GPU pick does; other objects need to be drawn there, and
                // only as far as that reach (unknown bounds stay at `far`).
                && (g.is_avatar || drawn_for_pick(self, g, eye, far, t))
            {
                nearest = t;
                found = true;
            }
        }
        // the ground behind an animated object
        let mut t = from.max(0.0);
        while t < nearest {
            let p = ray.0 + ray.1 * t;
            if world.ground_height(p).is_some_and(|z| p.z <= z) {
                return Some(p);
            }
            // from 2^24 m on a step of 1 m can leave `t` unchanged (f32;
            // from 2^25 m it always does), and `from` is as far as the drawn
            // face under the cursor: the window froze there (#5021)
            let next = t + 1.0;
            if next <= t {
                break;
            }
            t = next;
        }
        found.then_some(ray.0 + ray.1 * nearest)
    }

    /// Firestorm also picks actionable transparent faces: they do not write
    /// the GPU depth buffer. Hidden touch panels take clicks but no hover.
    pub(super) fn transparent_action_point(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        depth: Option<Vec3>,
        include_hidden: bool,
        far: f32,
        among: Option<&[usize]>,
    ) -> Option<Vec3> {
        self.transparent_action_point_mode(world, ray, depth, include_hidden, far, among, FacePick::Surface)
    }

    #[allow(clippy::too_many_arguments)] // Existing search inputs plus the gesture's alpha policy.
    pub(super) fn transparent_action_point_mode(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        depth: Option<Vec3>,
        include_hidden: bool,
        far: f32,
        among: Option<&[usize]>,
        mode: FacePick,
    ) -> Option<Vec3> {
        let mut nearest = depth.map_or(far, |p| (p - ray.0).dot(ray.1));
        let mut found = false;
        let props = HashMap::new();
        let eye = self.last_cull.map_or(ray.0, |view| view.eye);
        for (idx, g) in self.pick_objects(among) {
            let Some(o) = world.objects.get(idx) else { continue };
            if g.hud
                || g.is_avatar
                || o.extra.reflection_probe.is_some()
                || o.click_action == crate::interaction::code::IGNORE
                || !ray_may_hit(g, ray)
            {
                continue;
            }
            let hidden = include_hidden && o.click_action != crate::interaction::code::DISABLED;
            // (a face at alpha 0 has no draw record at all, LL's
            // PASS_ALPHA_INVISIBLE: the object built fewer records than faces)
            if !(self.see_through_face(g, hidden) || (hidden && g.faces.len() < g.built_faces))
                || crate::interaction::target(world, idx, &props).is_none()
            {
                continue;
            }
            let t = if mode == FacePick::Left && among.is_some() && !self.hover.legacy() {
                self.face_distance(world, idx, ray, Instant::now(), include_hidden, mode)
            } else if mode == FacePick::Left {
                self.face_hit_mode(world, idx, ray, Instant::now(), include_hidden, mode)
                    .map(|h| h.t)
            } else {
                self.hit_distance(world, idx, ray, Instant::now(), include_hidden, among)
            };
            // Past the draw distance only a drawn Blend face may win; an
            // undrawn one must not replace the depth of a drawn target.
            // Unknown bounds only reach as far as `far`.
            if let Some(t) = t
                && t < nearest
                && drawn_for_pick(self, g, eye, far, t)
            {
                nearest = t;
                found = true;
            }
        }
        if found { Some(ray.0 + ray.1 * nearest) } else { depth }
    }

    /// An object that `transparent_action_point` reaches through its hidden
    /// faces: one the GPU does not draw whole (alpha 0, the transparent
    /// texture) with something to do with a left click, the invisible
    /// clickers of LLToolPie::handleMouseDown's transparent pick.
    fn invisible_clicker(&self, world: &World, idx: usize, g: &ObjGpu, o: &Object) -> bool {
        o.click_action != crate::interaction::code::DISABLED
            && (self.see_through_face(g, true) || g.faces.len() < g.built_faces)
            && crate::interaction::target(world, idx, &HashMap::new()).is_some()
    }

    /// Whether a build selection click with Select invisible objects off
    /// passes face `face` (`hidden`: at alpha 0). LLVOVolume::lineSegmentIntersect
    /// (llvovolume.cpp) without `pick_transparent` skips a face at alpha 0
    /// unless the prim shows the special cursor (specialHoverCursor, a touch
    /// script or a click action), and a texel whose mask is clear whatever
    /// the cursor: the transparent texture (IMG_TRANSPARENT), clear
    /// everywhere, which the GPU does not draw here (Pass::Hidden). The
    /// `Left` rule took both, as it reads no texel of a face it does not draw.
    /// A face drawn with an opaque or masked glTF material is not passed for
    /// its alpha 0: the material ignores that alpha (`classify`), and a
    /// visible face stays clickable; a blended one at alpha 0 is not drawn
    /// and is passed. The Second Life viewer tests the
    /// texture entry's alpha alone and passes it; Aurora differs on purpose:
    /// a click on a face the user sees takes that face. A face with
    /// no draw record (alpha 0 under a touch script: never drawn) is read
    /// from the object: the transparent texture still lets the click through.
    /// A blended glTF material whose own base color alpha is 0 hides the face
    /// whatever the texture entry's alpha: it is passed like alpha 0.
    fn build_passes_invisible(o: &Object, g: &ObjGpu, face: usize, hidden: bool) -> bool {
        let material = o.visual_material(face).is_some();
        let (mut recorded, mut undrawn, mut transparent) = (false, false, false);
        for f in g.faces.iter().filter(|f| usize::from(f.te_index) == face) {
            recorded = true;
            undrawn |= f.pass == Pass::Hidden;
            transparent |= f.pass == Pass::Hidden && f.tex_id == aurora_prim::te::TRANSPARENT_TEXTURE;
        }
        // alpha 0 and not drawn: no material, or a blended glTF material
        // (`FaceDraw::fully_transparent`); an opaque or masked one is drawn
        let clear = if recorded {
            undrawn && (hidden || material) || hidden && !material
        } else {
            hidden
        };
        if clear && !crate::interaction::special_hover_cursor(o) {
            return true;
        }
        if !recorded {
            return hidden && !material && o.visual_texture_face(face).texture == aurora_prim::te::TRANSPARENT_TEXTURE;
        }
        transparent
    }

    /// Whether face `face` of `g` is built but never drawn (Pass::Hidden):
    /// the transparent texture, its alpha left at 1. A worn mesh hidden that
    /// way is a clicker the GPU does not show, like one at alpha 0; the
    /// Legacy Viewer's transparent pick reaches every face
    /// (LLVOVolume::lineSegmentIntersect, `pick_transparent`). A texture of
    /// its own that is clear everywhere is drawn (Mask) and not covered.
    fn face_undrawn(g: &ObjGpu, face: usize) -> bool {
        g.faces.iter().any(|f| usize::from(f.te_index) == face && f.pass == Pass::Hidden)
    }

    /// Whether an object has a face `transparent_action_point` looks at:
    /// blended (absent from the GPU depth), or hidden when `hidden` counts.
    /// By the alpha class of its texture as it is now.
    pub(super) fn see_through_face(&self, g: &ObjGpu, hidden: bool) -> bool {
        g.faces.iter().any(|f| {
            let alpha = self
                .textures
                .alpha_by_slot
                .get(f.base_slot as usize)
                .copied()
                .unwrap_or(AlphaKind::Opaque);
            match classify(f, alpha) {
                Pass::Blend => true,
                Pass::Hidden => hidden,
                _ => false,
            }
        })
    }

    /// Whether a surface of the world stands between `from` and `to`: the
    /// triangles of the objects the pick index finds along the way, apart
    /// from `skip` and from objects with a face that can be seen through
    /// (blended or hidden). Terrain, avatars and rigged meshes do not
    /// count. The rez effect's lines are only for what is seen (rez.rs).
    pub(super) fn segment_blocked(&self, world: &World, from: Vec3, to: Vec3, skip: &[usize], now: Instant) -> bool {
        self.segment_meets(world, from, to, FacePick::Geometry, now, |idx, g| {
            !skip.contains(&idx) && !self.see_through_face(g, true)
        })
    }

    /// Whether `eye` sees one of the `points` of someone's body past the
    /// objects of the world, face by face: glass, a fence or leaves hide
    /// nobody, the wall they are part of does. Neither do terrain, avatars
    /// and what they wear.
    pub fn in_sight(&self, world: &World, eye: Vec3, points: &[Vec3], now: Instant) -> bool {
        points.iter().any(|&p| {
            !self.segment_meets(world, eye, p, FacePick::Solid, now, |_, g| {
                g.owner_avatar.is_none() && !(g.hidden || g.unseen || g.rlva_hidden)
            })
        })
    }

    fn segment_meets(
        &self,
        world: &World,
        from: Vec3,
        to: Vec3,
        mode: FacePick,
        now: Instant,
        counts: impl Fn(usize, &ObjGpu) -> bool,
    ) -> bool {
        let d = to - from;
        let len = d.length();
        if len < 0.1 {
            return false;
        }
        let ray = (from, d / len);
        let mut candidates = Vec::new();
        self.pick.ray_candidates(ray, &mut candidates);
        candidates.iter().any(|&idx| {
            self.gpu.get(idx).is_some_and(|g| !g.hud && ray_may_hit(g, ray) && counts(idx, g))
                && self
                    .face_distance(world, idx, ray, now, false, mode)
                    .is_some_and(|t| t < len - 0.05)
        })
    }

    /// Whether what is behind that face stays hidden all over it: neither
    /// blended, nor cut out, nor left out, whatever the alpha of its color
    /// says of an opaque glTF material.
    pub(super) fn solid_face(&self, g: &ObjGpu, face: usize) -> bool {
        let mut drawn = g.faces.iter().filter(|f| usize::from(f.te_index) == face).peekable();
        drawn.peek().is_some()
            && drawn.all(|f| {
                let alpha = self.textures.alpha_by_slot.get(f.base_slot as usize).copied();
                !f.water_exclusion() && matches!(classify(f, alpha.unwrap_or(AlphaKind::Opaque)), Pass::Opaque | Pass::OpaqueTwoSided)
            })
    }

    /// Only a press near an ignored volume needs to see behind occluders.
    pub fn may_pick_ignored(&self, ray: (Vec3, Vec3)) -> bool {
        self.ignored_draws.iter().any(|&idx| {
            let object = &self.gpu[idx];
            // A deforming or anchored volume can move beyond its static
            // bounds. A bent planet is outside the straight-ray test too.
            self.planet_radius.is_some() || self.anchors.of(idx).is_some() || self.flexibles.contains_key(&idx) || ray_may_hit(object, ray)
        })
    }

    pub fn action_point(&self, world: &World, ray: Option<(Vec3, Vec3)>, depth: Option<Vec3>, build: bool, far: f32) -> Option<Vec3> {
        if build {
            return depth;
        }
        let ray = ray?;
        // Only the objects the ray can meet (hover.rs, `PickIndex`): the
        // steps walked every object of the region, 2 to 4 ms a click with
        // 23,000 of them, a spike in the frame graph at each click. Same
        // tests, same order, same answer (AURORA_HOVER_CHECK compares).
        let mut candidates = Vec::new();
        self.pick.point_candidates(ray, depth, &mut candidates);
        let point = self.action_point_among(world, ray, depth, far, Some(&candidates), depth.is_some());
        if super::hover::check_enabled() {
            let full = {
                let _linear = self.linear_reference();
                self.action_point_among(world, ray, depth, far, None, depth.is_some())
            };
            if full != point {
                log::warn!("click index check: action point {point:?} from the index, {full:?} from every object");
            }
        }
        point
    }

    /// `action_point` over the objects of `among` (None: all).
    pub(super) fn action_point_among(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        depth: Option<Vec3>,
        far: f32,
        among: Option<&[usize]>,
        depth_known: bool,
    ) -> Option<Vec3> {
        let point = if self.ignored_before(world, ray, depth, far, Instant::now(), among) {
            self.point_behind_ignored_mode(world, ray, far, Instant::now(), among, FacePick::Left, depth)
        } else {
            depth
        };
        self.left_action_surfaces(world, ray, point, far, among, depth_known)
    }

    /// The pick pass already went through ignored volumes, including opaque
    /// ones. Keep the usual priority of scripted and transparent surfaces.
    pub fn drawn_action_point(&self, world: &World, ray: (Vec3, Vec3), depth: Option<Vec3>, far: f32) -> Option<Vec3> {
        let mut candidates = Vec::new();
        self.pick.point_candidates(ray, depth, &mut candidates);
        self.left_action_surfaces(world, ray, depth, far, Some(&candidates), depth.is_some())
    }

    fn left_action_surfaces(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        depth: Option<Vec3>,
        far: f32,
        among: Option<&[usize]>,
        depth_known: bool,
    ) -> Option<Vec3> {
        // Opaque occlusion from the GPU depth (or from what Ignore / a
        // rigged pass-through settled on). Transparent and Blend may move
        // `point` nearer; they must not loosen this bound.
        let opaque = depth;
        let point = self.transparent_action_point_mode(world, ray, depth, true, far, among, FacePick::Left);
        // Unlike HUDs and worn clickers, world Blend faces let alpha-zero
        // texels through (#1574). Hover keeps its existing geometric policy.
        let blend = self.blend_hit_mode(world, ray, point, far, among, FacePick::LeftBlend);
        let point = blend.map(|(t, _)| ray.0 + ray.1 * t).or(point);
        // `point_candidates` already covers the full ray, including a
        // scripted surface behind the first transparent hit, without the
        // rigged meshes whose posed surfaces come from the GPU.
        self.visible_action_point(world, ray, point, far, among, depth_known, opaque)
            .or(point)
    }

    /// LLToolPie::handleMouseDown compares two picks: the transparent one
    /// (alpha ignored, invisible faces included) and the visible one. The
    /// transparent one wins when it is an attachment or has a touch script or
    /// a click action of its own; otherwise the visible one wins when it is
    /// an attachment or actionable, and the transparent one when it is not.
    /// So a clear or click-action-None prim in front of a scripted one lets
    /// the click reach it. Returns the visible pick's point when it wins.
    ///
    /// `opaque` is the opaque occlusion bound (GPU depth, or the surface
    /// Ignore / a rigged pass-through found). The extended search past `far`
    /// must not go behind it: a Blend or invisible face that replaced
    /// `point` must not let a click target an object behind terrain.
    pub(super) fn visible_action_point(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        point: Option<Vec3>,
        far: f32,
        candidates: Option<&[usize]>,
        depth_known: bool,
        opaque: Option<Vec3>,
    ) -> Option<Vec3> {
        let actionable = |idx: usize| {
            crate::interaction::target(world, idx, &HashMap::new()).is_some_and(|t| t.action != crate::interaction::Action::Disabled)
        };
        let attachment = |idx: usize| self.gpu.get(idx).is_some_and(|g| g.owner_avatar.is_some());
        let at = point?;
        let eye = self.last_cull.map_or(ray.0, |view| view.eye);
        let opaque_t = opaque.map(|p| (p - ray.0).dot(ray.1)).filter(|t| t.is_finite());
        let transparent = self.nearest_at_ray(world, at, ray, true, candidates, FacePick::Left)?;
        if attachment(transparent) || actionable(transparent) {
            return None;
        }
        let now = Instant::now();
        let (t, visible) = self
            .pick_objects(candidates)
            .filter_map(|(idx, g)| {
                if g.hud || g.is_avatar {
                    return None;
                }
                let t = self.left_hit_distance(world, idx, ray, now, false, candidates)?;
                // Past the draw distance only a surface the GPU draws may win,
                // and only as far as that reach (unknown bounds stay at `far`).
                // Without a depth reading the sky keeps the draw distance, as
                // `blend_hit_mode` does. The opaque bound still stops a hit
                // behind terrain; a clear prim in front only moves `point`,
                // not that bound, so it does not wrongly block the search.
                let past_far = depth_known && drawn_for_pick(self, g, eye, far, t);
                let before_opaque = opaque_t.is_none_or(|limit| t <= limit + DEPTH_NEAR);
                (t <= far || (past_far && before_opaque)).then_some((t, idx))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        (visible != transparent && (attachment(visible) || actionable(visible))).then(|| ray.0 + ray.1 * t)
    }

    /// Nearest Blend surface in front of the displayed/action point. The
    /// hover search reuses its candidate list and large-face hierarchies;
    /// a full search remains available to check the index independently.
    /// Ordinary picks exclude probes, as LLToolPie::handleMouseDown and
    /// LLOctreeIntersect::check (indra/newview/llspatialpartition.cpp) do;
    /// only the selection paths honor SelectReflectionProbes.
    pub(super) fn blend_hit(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        point: Option<Vec3>,
        far: f32,
        among: Option<&[usize]>,
    ) -> Option<(f32, usize)> {
        self.blend_hit_mode(world, ray, point, far, among, FacePick::LeftBlend)
    }

    fn blend_hit_mode(
        &self,
        world: &World,
        ray: (Vec3, Vec3),
        point: Option<Vec3>,
        far: f32,
        among: Option<&[usize]>,
        mode: FacePick,
    ) -> Option<(f32, usize)> {
        // In front of the depth, including a blend the GPU drew past the
        // draw distance. The sky (no depth) stays bounded by that distance.
        let limit = point.map(|p| (p - ray.0).dot(ray.1)).filter(|t| t.is_finite()).unwrap_or(far);
        let eye = self.last_cull.map_or(ray.0, |view| view.eye);
        let now = Instant::now();
        let hit = |idx: usize| {
            let g = self.gpu.get(idx)?;
            let o = world.objects.get(idx)?;
            // Same as `pick_objects`: a hidden rendering type, or what the
            // photo or RLVa leaves out, is not drawn and must not swallow
            // hover or click inside or past the draw distance.
            if g.hud
                || g.hidden
                || g.unseen
                || g.rlva_hidden
                || g.is_avatar
                || g.rigged
                || (g.owner_avatar.is_some() && o.visual_volume().is_mesh())
                || o.extra.reflection_probe.is_some()
                || o.click_action == crate::interaction::code::IGNORE
                || !ray_may_hit(g, ray)
            {
                return None;
            }
            // Skip the transform and box test for entirely non-Blend
            // objects, including the many opaque hover candidates.
            if !self.has_blend_face_mode(world, idx, mode == FacePick::LeftBlend) {
                return None;
            }
            let t = if among.is_some() && !self.hover.legacy() {
                self.face_distance(world, idx, ray, now, true, mode)?
            } else {
                self.face_hit_mode(world, idx, ray, now, true, mode)?.t
            };
            (t.is_finite() && t < limit && drawn_for_pick(self, g, eye, far, t)).then_some((t, idx))
        };
        let hits = match among {
            Some(indices) => ray_hits(indices, |&idx| hit(idx)),
            None => {
                let all: Vec<usize> = (0..self.gpu.len()).collect();
                ray_hits(&all, |&idx| hit(idx))
            }
        };
        nearest_hit(hits, |h| *h)
    }

    pub fn interaction_at(&self, world: &World, point: Vec3, now: Instant, build: bool) -> Option<usize> {
        self.pick_at_filtered(world, point, now, !build)
    }

    /// LLViewerWindow::cursorIntersect / LLVOVolume::lineSegmentIntersect:
    /// identify the hit surface, not the smallest overlapping prim box. The
    /// depth point bounds the ray so terrain and avatars still occlude objects.
    /// Among the objects around the ray and the point (`action_point`).
    pub fn interaction_at_ray(&self, world: &World, point: Vec3, ray: (Vec3, Vec3), include_hidden: bool) -> Option<usize> {
        self.indexed_interaction_at_ray(world, point, ray, include_hidden, FacePick::Surface)
    }

    fn indexed_interaction_at_ray(
        &self,
        world: &World,
        point: Vec3,
        ray: (Vec3, Vec3),
        include_hidden: bool,
        mode: FacePick,
    ) -> Option<usize> {
        let mut candidates = Vec::new();
        self.pick.point_candidates(ray, Some(point), &mut candidates);
        let idx = self.interaction_at_ray_mode(world, point, ray, include_hidden, Some(&candidates), mode);
        if super::hover::check_enabled() {
            let full = {
                let _linear = self.linear_reference();
                self.interaction_at_ray_mode(world, point, ray, include_hidden, None, mode)
            };
            if full != idx {
                log::warn!("click index check: object {idx:?} at {point:?} from the index, {full:?} from every object");
            }
        }
        idx
    }

    pub(super) fn left_interaction_among(&self, world: &World, point: Vec3, ray: (Vec3, Vec3), among: Option<&[usize]>) -> Option<usize> {
        self.interaction_at_ray_mode(world, point, ray, true, among, FacePick::Left)
    }

    /// `interaction_at_ray` for the left button: a texel of a world Blend
    /// face that the click passes through (`FacePick::Left`) does not claim
    /// the point, so a frame texture with a clear middle in front of a
    /// button leaves the button the target.
    pub fn left_interaction_at_ray(&self, world: &World, point: Vec3, ray: (Vec3, Vec3), include_hidden: bool) -> Option<usize> {
        self.indexed_interaction_at_ray(world, point, ray, include_hidden, FacePick::Left)
    }

    /// `interaction_at_ray` over the objects of `among` (None: all).
    pub(super) fn interaction_at_ray_among(
        &self,
        world: &World,
        point: Vec3,
        ray: (Vec3, Vec3),
        include_hidden: bool,
        among: Option<&[usize]>,
    ) -> Option<usize> {
        self.interaction_at_ray_mode(world, point, ray, include_hidden, among, FacePick::Surface)
    }

    fn interaction_at_ray_mode(
        &self,
        world: &World,
        point: Vec3,
        ray: (Vec3, Vec3),
        include_hidden: bool,
        among: Option<&[usize]>,
        mode: FacePick,
    ) -> Option<usize> {
        let picked = self.nearest_at_ray(world, point, ray, include_hidden, among, mode);
        if mode != FacePick::Left || !include_hidden {
            return picked;
        }
        // LLToolPie::handleMouseDown: the transparent pick (invisible faces
        // included) only wins when it is an attachment or actionable; else a
        // visible attachment or actionable object at the point takes the click.
        let actionable = |idx: usize| {
            crate::interaction::target(world, idx, &HashMap::new()).is_some_and(|t| t.action != crate::interaction::Action::Disabled)
        };
        let attachment = |idx: usize| self.gpu.get(idx).is_some_and(|g| g.owner_avatar.is_some());
        let picked_idx = picked?;
        if attachment(picked_idx) || actionable(picked_idx) {
            return picked;
        }
        match self.nearest_at_ray(world, point, ray, false, among, mode) {
            Some(v) if attachment(v) || actionable(v) => Some(v),
            _ => picked,
        }
    }

    fn nearest_at_ray(
        &self,
        world: &World,
        point: Vec3,
        ray: (Vec3, Vec3),
        include_hidden: bool,
        among: Option<&[usize]>,
        mode: FacePick,
    ) -> Option<usize> {
        let now = Instant::now();
        const TOLERANCE: f32 = 0.06;
        let ray = (point - ray.1 * TOLERANCE, ray.1);
        let mut nearest = TOLERANCE * 2.0;
        let mut picked = None;
        for (idx, g) in self.pick_objects(among) {
            let Some(o) = world.objects.get(idx) else { continue };
            if (g.faces.is_empty() && g.geom.is_none())
                || g.hud
                || g.is_avatar
                // (of a worn mesh, only the invisible faces of one without a
                // skin: `worn_unrigged_mesh`)
                || (g.owner_avatar.is_some() && o.visual_volume().is_mesh() && !(include_hidden && worn_unrigged_mesh(o, g)))
                || o.extra.reflection_probe.is_some()
                || o.click_action == crate::interaction::code::IGNORE
            {
                continue;
            }
            if g.radius > 0.0 && g.center.distance_squared(point) > (g.radius + TOLERANCE).powi(2) {
                continue;
            }
            let Some(geom) = g.geom.and_then(|key| self.geom_ready(&key)) else {
                continue;
            };
            let Some((pos, rot, _)) = Self::object_transform(world, idx, now, 0) else {
                continue;
            };
            let inv = self.drawn_model(g, o, o.visual_scale_at(now), g.geom, pos, rot).inverse();
            if !ray_box(inv.transform_point3(ray.0), inv.transform_vector3(ray.1), geom.min, geom.max).is_some_and(|t| t < nearest) {
                continue;
            }
            let t = if mode == FacePick::Left {
                self.left_hit_distance(world, idx, ray, now, include_hidden, among)
            } else {
                self.hit_distance(world, idx, ray, now, include_hidden, among)
            };
            if let Some(t) = t
                && t < nearest
            {
                nearest = t;
                picked = Some(idx);
            }
        }
        picked
    }
}

/// Planar texture generation of a face point: port of planarProjection
/// (indra/newview/llface.cpp, originally LGPL 2.1), the same as
/// `planar_st` in object.wgsl. `p`: the point in object space times the
/// prim's scale (metres), `n`: its object-space normal. Two repeats per
/// metre: on a 0.5 m box (the default prim) it gives back the default
/// mapping of every side, so switching Default <-> Planar changes nothing
/// visible there, in the Legacy Viewer as here.
pub(crate) fn planar_st(p: Vec3, n: Vec3) -> Vec2 {
    let b = if n.x.abs() >= 0.5 {
        Vec3::new(0.0, if n.x < 0.0 { -1.0 } else { 1.0 }, 0.0)
    } else if n.y > 0.0 {
        -Vec3::X
    } else {
        Vec3::X
    };
    Vec2::new(0.5 + 2.0 * b.dot(p), 0.5 - 2.0 * b.cross(n).dot(p))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn index_test_objects(scene: &mut Scene) {
        scene.index_objects();
    }

    /// LimitSelectDistance on, at the Legacy Viewer's default distance.
    const LIMIT: Option<f32> = Some(crate::build::MAX_SELECT_DISTANCE);

    /// Default <-> Planar on a box: identical on the default 0.5 m prim,
    /// different on a larger one (the report of #2505's grid test).
    #[test]
    fn planar_mapping_matches_default_on_a_half_metre_box_only() {
        let params = crate::build::shapes::shapes()[0].params();
        let mesh = aurora_prim::volume::generate_volume(&params, 1.0);
        let worst = |scale: f32| {
            mesh.faces
                .iter()
                // the four side faces of the box (faces 1 to 4: the top and
                // bottom caps differ); the WGSL copy of the planar mapping
                // is checked by the demo only
                .take(5)
                .skip(1)
                .flat_map(|f| f.positions.iter().zip(&f.normals).zip(&f.uvs))
                .map(|((p, n), uv)| {
                    let st = planar_st(Vec3::from_array(*p) * scale, Vec3::from_array(*n));
                    (st - Vec2::from_array(*uv)).abs().max_element()
                })
                .fold(0.0f32, f32::max)
        };
        assert!(worst(0.5) < 1e-4, "0.5 m box: planar = default ({})", worst(0.5));
        assert!(worst(2.0) > 0.5, "2 m box: planar remaps ({})", worst(2.0));
    }

    #[test]
    fn a_body_is_in_sight_past_what_is_worn_and_seen_through_not_past_a_wall() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        for (idx, x) in [(front, 3.0), (back, 7.0)] {
            scene.gpu[idx].center = Vec3::new(x, 0.0, 50.0);
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let now = Instant::now();
        let eye = Vec3::new(0.0, 0.1, 50.0);
        let (behind, aside) = (Vec3::new(4.0, 0.0, 50.0), Vec3::new(4.0, 0.0, 70.0));
        assert!(!scene.in_sight(&world, eye, &[behind], now));
        // one part of the body is enough
        assert!(scene.in_sight(&world, eye, &[behind, aside], now));
        // before the wall
        assert!(scene.in_sight(&world, eye, &[Vec3::new(1.0, 0.0, 50.0)], now));
        // the wall is a wing someone wears
        scene.gpu[front].owner_avatar = Some(back);
        assert!(scene.in_sight(&world, eye, &[behind], now));
        scene.gpu[front].owner_avatar = None;
        assert!(!scene.in_sight(&world, eye, &[behind], now));
        // glass, a fence, a face left out: whichever is before them
        let wall = scene.gpu[front].faces[0];
        for (pbr_alpha, te_alpha) in [(Some(1), 1.0), (Some(2), 1.0), (None, 0.5), (None, 0.0)] {
            scene.gpu[front].faces[0] = FaceDraw {
                pbr_alpha,
                te_alpha,
                ..wall
            };
            assert!(scene.in_sight(&world, eye, &[behind], now), "{pbr_alpha:?} {te_alpha}");
        }
        // an opaque glTF material is drawn whatever the color's alpha
        Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].color[3] = 0.0;
        scene.gpu[front].faces[0] = FaceDraw {
            pbr_alpha: Some(0),
            te_alpha: 0.0,
            ..wall
        };
        assert!(!scene.in_sight(&world, eye, &[behind], now));
        Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].color[3] = 1.0;
        scene.gpu[front].faces[0] = wall;
        // an object that is not drawn
        let hides: [fn(&mut ObjGpu, bool); 3] = [|g, on| g.hidden = on, |g, on| g.unseen = on, |g, on| g.rlva_hidden = on];
        for hide in hides {
            hide(&mut scene.gpu[front], true);
            assert!(scene.in_sight(&world, eye, &[behind], now));
            hide(&mut scene.gpu[front], false);
        }
        assert!(!scene.in_sight(&world, eye, &[behind], now));
        // a wall with a window elsewhere is a wall
        scene.gpu[front].faces.push(FaceDraw {
            te_index: 1,
            te_alpha: 0.5,
            ..wall
        });
        assert!(!scene.in_sight(&world, eye, &[behind], now));
        // (the rez effect's lines keep their own rule)
        assert!(!scene.segment_blocked(&world, eye, behind, &[], now));
    }

    #[test]
    fn world_click_posed_attachment_cannot_intercept_with_its_bind_pose() {
        use aurora_render::{Drawn, DrawnFace};
        let (mut world, mut scene, front, _) = scene_with_two_objects();
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let displayed = Vec3::new(6.0, 0.0, 50.0);
        world.objects.get_mut(front).unwrap().update_flags = 1 << 7;
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::TOUCH;
        scene.gpu[front].rigged = true;
        // another resident's, which takes the touch only with "Rigged
        // attachments of other avatars"
        scene.rigged_clicks.others = true;
        scene.gpu[front].owner_avatar = world
            .objects
            .avatars()
            .find(|(_, a)| a.full_id != world.agent_id)
            .map(|(idx, _)| idx);
        scene.gpu[front].faces[0].te_alpha = 0.5;
        let hit = scene.action_point(&world, Some(ray), Some(displayed), false, 100.0);
        assert_eq!(
            hit,
            Some(displayed),
            "rest triangles at x=2.5 must not replace the posed surface at x=6"
        );
        let drawn = Drawn {
            blend: Some(DrawnFace {
                record: scene.gpu[front].faces[0].record,
                point: displayed,
                st: glam::Vec2::splat(0.5),
                normal: -Vec3::X,
                binormal: Vec3::Z,
            }),
            ..Default::default()
        };
        let designated = scene
            .designated(
                &world,
                super::super::drawn::Gesture::Touch,
                &drawn,
                Some(ray),
                hit,
                Some(displayed),
                false,
            )
            .unwrap();
        assert_eq!(designated.idx, front);
        assert_eq!(
            crate::interaction::target(&world, designated.idx, &HashMap::new()).unwrap().action,
            crate::interaction::Action::Touch
        );
        // Neither the reference search nor the accelerated hover may use
        // the rest geometry in the empty space before the real surface.
        assert!(scene.face_hit(&world, front, ray, Instant::now(), true).is_none());
        assert_eq!(
            scene.face_distance(&world, front, ray, Instant::now(), true, FacePick::Surface),
            None
        );
        // A fast-moving mesh is still touchable after the delayed read;
        // actual CPU geometry in front must continue to stop the press.
        let moved = Drawn {
            blend: drawn.blend.map(|f| DrawnFace {
                point: displayed + Vec3::X * 0.25,
                ..f
            }),
            ..drawn
        };
        assert!(
            scene
                .designated(
                    &world,
                    super::super::drawn::Gesture::Touch,
                    &moved,
                    Some(ray),
                    hit,
                    Some(displayed),
                    false
                )
                .is_some()
        );
        assert!(
            scene
                .designated(
                    &world,
                    super::super::drawn::Gesture::Touch,
                    &moved,
                    Some(ray),
                    Some(displayed - Vec3::X),
                    Some(displayed),
                    false
                )
                .is_none()
        );
        // Local mesh previews use the rendered volume, not the original
        // server prim, for both CPU exclusion and GPU designation.
        scene.gpu[front].rigged = false;
        let mut volume = world.objects.get(front).unwrap().volume;
        volume.sculpt = Some(aurora_prim::params::SculptParams {
            texture: Uuid::from_u128(0x416),
            sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
        });
        world.objects.get_mut(front).unwrap().render.local_volume = Some(Box::new(volume));
        assert!(scene.drawn_status(&world, front).posed_by_gpu);
        assert!(scene.face_hit(&world, front, ray, Instant::now(), true).is_none());
    }

    fn invisible_linked_panel(omitted: bool, mesh: bool, worn: bool) -> (World, Scene, usize, usize) {
        let (mut world, mut scene, front, root) = indexed_scene_with_two_objects();
        let parent = world.objects.get(root).unwrap().key.local_id;
        world.objects.get_mut(root).unwrap().update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        world.objects.get_mut(root).unwrap().click_action = crate::interaction::code::TOUCH;
        let child = world.objects.get_mut(front).unwrap();
        child.parent_id = parent;
        child.position = Vec3::new(-4.0, 0.0, 0.0);
        child.click_action = crate::interaction::code::NONE;
        child.update_flags = 0;
        let texture = if omitted {
            Uuid::nil()
        } else {
            aurora_prim::te::TRANSPARENT_TEXTURE
        };
        for face in &mut Arc::make_mut(child.te.as_mut().unwrap()).faces {
            face.texture = texture;
            face.color[3] = if omitted { 0.0 } else { 1.0 };
        }
        let draw = &mut scene.gpu[front].faces[0];
        draw.tex_id = texture;
        draw.base_slot = if omitted { 0 } else { aurora_render::textures::TRANSPARENT };
        draw.pass = Pass::Hidden;
        scene.textures.pick_masks.insert(
            texture,
            super::super::textures::PickMask::from_rgba(1, 1, &[255, 255, 255, if omitted { 255 } else { 0 }]).unwrap(),
        );
        scene.textures.alpha_by_slot = vec![AlphaKind::Opaque; aurora_render::textures::TRANSPARENT as usize + 1];
        scene.textures.alpha_by_slot[aurora_render::textures::TRANSPARENT as usize] = AlphaKind::Mask;
        scene.gpu[front].built_faces = 1;
        if omitted {
            scene.gpu[front].faces.clear();
        }
        if mesh {
            let original = scene.geom_ready(&scene.gpu[front].geom.unwrap()).unwrap();
            let source = original.pick_faces[0].as_ref().unwrap();
            let face = PickFace::new(
                source.positions.clone(),
                source.uvs.clone(),
                source.indices.repeat(pick_accel::MIN_TRIANGLES),
            );
            face.accel.build(&face.positions, &face.indices);
            let key = GeomKey::Mesh {
                id: Uuid::from_u128(2269),
                lod: 0,
                alt: 0,
            };
            scene.geoms.insert(
                key,
                GeomEntry {
                    refs: 1,
                    zero_since: 0,
                    state: GeomState::Ready(Arc::new(GpuGeom {
                        faces: original.faces.clone(),
                        min: original.min,
                        max: original.max,
                        joint_bounds: Vec::new(),
                        pick_faces: vec![Some(face)],
                    })),
                },
            );
            scene.gpu[front].geom = Some(key);
            let mut volume = child.volume;
            volume.sculpt = Some(aurora_prim::params::SculptParams {
                texture: Uuid::from_u128(2269),
                sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
            });
            child.render.local_volume = Some(Box::new(volume));
        }
        if worn {
            scene.gpu[front].owner_avatar = world.objects.index_of_uuid(&world.agent_id);
        }
        for (idx, x) in [(front, 3.0), (root, 7.0)] {
            scene.gpu[idx].center = Vec3::new(x, 0.0, 50.0);
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        (world, scene, front, root)
    }

    #[test]
    fn invisible_linked_panels_keep_the_child_click_before_the_opaque_root() {
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let depth = Vec3::new(6.5, 0.0, 50.0);
        for omitted in [false, true] {
            for mesh in [false, true] {
                for worn in [false, true] {
                    let (world, mut scene, front, root) = invisible_linked_panel(omitted, mesh, worn);
                    assert_eq!(
                        scene.action_point(&world, Some(ray), Some(depth), false, 100.0),
                        Some(front_point),
                        "omitted={omitted}, mesh={mesh}, worn={worn}"
                    );
                    assert_eq!(scene.interaction_at_ray(&world, front_point, ray, true), Some(front));
                    let target = crate::interaction::target(&world, front, &HashMap::new()).unwrap();
                    assert_eq!(target.action, crate::interaction::Action::Touch);
                    assert_eq!(target.clicked, world.objects.get(front).unwrap().key);
                    assert_eq!(target.root, world.objects.get(root).unwrap().full_id);
                    assert_eq!(
                        scene.hover_pick(&world, Some(ray), Some(depth), 100.0),
                        (Some(front_point), Some(front))
                    );
                    let occluder = Vec3::new(1.0, 0.0, 50.0);
                    assert_eq!(scene.action_point(&world, Some(ray), Some(occluder), false, 100.0), Some(occluder));
                }
            }
        }
    }

    #[test]
    fn invisible_linked_panels_report_the_intersected_face_and_uv() {
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        for omitted in [false, true] {
            for mesh in [false, true] {
                for worn in [false, true] {
                    let (world, scene, front, _) = invisible_linked_panel(omitted, mesh, worn);
                    let surface = scene
                        .left_touch_surface(&world, front, ray)
                        .unwrap_or_else(|| panic!("omitted={omitted}, mesh={mesh}, worn={worn}"));
                    assert_eq!(surface.face, 0);
                    assert!((surface.st - Vec3::new(0.5, 0.5, 0.0)).length() < 1e-5);
                    assert!((surface.uv - Vec3::new(0.5, 0.5, 0.0)).length() < 1e-5);
                    assert!(
                        scene
                            .left_touch_surface(&world, front, (Vec3::new(4.0, 0.0, 50.0), -Vec3::X))
                            .is_none()
                    );
                }
            }
        }
    }

    #[test]
    fn alpha_mask_holes_on_scripted_linked_panels_keep_clicks_and_uvs() {
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let depth = Vec3::new(6.5, 0.0, 50.0);
        for (pbr, legacy) in [(Some(2), None), (None, Some(legacy_mat::alpha_mode::MASK))] {
            for (mesh, worn) in [(false, false), (true, false), (false, true)] {
                let (mut world, mut scene, front, _) = invisible_linked_panel(false, mesh, worn);
                let texture = Uuid::from_u128(22690);
                for face in &mut Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces {
                    face.texture = texture;
                }
                let draw = &mut scene.gpu[front].faces[0];
                draw.tex_id = texture;
                draw.base_slot = 0;
                draw.pass = Pass::Mask;
                draw.pbr_alpha = pbr;
                draw.legacy_alpha = legacy;
                scene.textures.alpha_by_slot[0] = AlphaKind::Mask;
                scene.textures.pick_masks.insert(
                    texture,
                    super::super::textures::PickMask::from_rgba(1, 1, &[255, 255, 255, 0]).unwrap(),
                );
                scene.pick.changed(front);
                assert_eq!(
                    scene.action_point(&world, Some(ray), Some(depth), false, 100.0),
                    Some(front_point),
                    "pbr={pbr:?}, legacy={legacy:?}, mesh={mesh}, worn={worn}"
                );
                assert_eq!(scene.left_interaction_at_ray(&world, front_point, ray, true), Some(front));
                let surface = scene
                    .left_touch_surface(&world, front, ray)
                    .expect("masked face remains a touch surface");
                assert_eq!(surface.face, 0);
                assert!((surface.uv - Vec3::new(0.5, 0.5, 0.0)).length() < 1e-5);
                assert_eq!(
                    scene.hover_pick(&world, Some(ray), Some(depth), 100.0),
                    (Some(front_point), Some(front))
                );
            }
        }
    }

    #[test]
    fn zero_te_alpha_stops_left_clicks_even_with_an_opaque_legacy_material() {
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let depth = Vec3::new(6.5, 0.0, 50.0);
        for mode in [
            legacy_mat::alpha_mode::NONE,
            legacy_mat::alpha_mode::MASK,
            legacy_mat::alpha_mode::BLEND,
        ] {
            let (mut world, mut scene, front, root) = invisible_linked_panel(true, false, false);
            let material = Uuid::from_u128(2269);
            scene.legacy_mats.insert(
                material,
                legacy_mat::LegacyMaterial {
                    diffuse_alpha_mode: mode,
                    ..Default::default()
                },
            );
            for face in &mut Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces {
                face.material_id = material;
            }
            // A surface can intercept a press without emitting a scripted touch.
            world.objects.get_mut(root).unwrap().update_flags = 0;
            assert!(crate::interaction::target(&world, front, &HashMap::new()).is_none());
            assert_eq!(
                scene.action_point(&world, Some(ray), Some(depth), false, 100.0),
                Some(front_point),
                "mode={mode}"
            );
            assert_eq!(
                scene.hover_pick(&world, Some(ray), Some(depth), 100.0),
                (Some(front_point), Some(front))
            );
            assert!(scene.left_touch_surface(&world, front, ray).is_some());
        }
    }

    #[test]
    fn invisible_worn_mesh_without_a_skin_takes_the_touch() {
        // #488: a clicker worn by another avatar, a mesh without a skin
        // whose faces are all at alpha 0. The GPU never draws it.
        let (mut world, mut scene, front, _) = indexed_scene_with_two_objects();
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let behind = Vec3::new(6.5, 0.0, 50.0);
        let o = world.objects.get_mut(front).unwrap();
        o.update_flags = 1 << 7;
        o.click_action = crate::interaction::code::TOUCH;
        let mut volume = o.volume;
        volume.sculpt = Some(aurora_prim::params::SculptParams {
            texture: Uuid::from_u128(0x488),
            sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
        });
        o.render.local_volume = Some(Box::new(volume));
        scene.gpu[front].owner_avatar = world.objects.avatars().next().map(|(idx, _)| idx);
        scene.gpu[front].built_faces = scene.gpu[front].faces.len();
        // Visible, its surface is the GPU's alone.
        assert!(scene.face_hit(&world, front, ray, Instant::now(), true).is_none());
        // Invisible: no draw record, the CPU answers for its faces.
        for f in &mut Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces {
            f.color[3] = 0.0;
        }
        scene.gpu[front].faces.clear();
        assert!(scene.face_hit(&world, front, ray, Instant::now(), false).is_none());
        assert_eq!(scene.action_point(&world, Some(ray), Some(behind), false, 100.0), Some(front_point));
        assert_eq!(scene.interaction_at_ray(&world, front_point, ray, true), Some(front));
        // The right-click menu reaches it too (pick_transparent).
        scene.gpu[front].center = Vec3::new(2.0, 0.0, 50.0);
        scene.gpu[front].radius = 1.0;
        scene.pick.set(front, super::super::hover::PickEntry::of(&scene.gpu[front]));
        assert_eq!(
            scene.selection_pick(&world, Some(ray), Some(behind), false, false, 100.0),
            (Some(front_point), Some(front))
        );
        // Hover does not see it, and with nothing to do it stops nothing.
        assert_eq!(scene.interaction_point(&world, Some(ray), Some(behind), false, 100.0), Some(behind));
        let o = world.objects.get_mut(front).unwrap();
        o.update_flags = 0;
        o.click_action = crate::interaction::code::NONE;
        assert_eq!(scene.action_point(&world, Some(ray), Some(behind), false, 100.0), Some(behind));
        // A rigged mesh stays out of the CPU's reach (bind pose).
        scene.gpu[front].rigged = true;
        assert!(scene.face_hit(&world, front, ray, Instant::now(), true).is_none());
    }

    #[test]
    fn worn_mesh_under_the_transparent_texture_takes_the_touch() {
        // A slapper's mesh worn by another avatar, hidden by the transparent
        // texture with its alpha left at 1: built (Pass::Hidden) but never
        // drawn, so only the CPU can find it.
        let (mut world, mut scene, front, _) = indexed_scene_with_two_objects();
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let behind = Vec3::new(6.5, 0.0, 50.0);
        let o = world.objects.get_mut(front).unwrap();
        o.update_flags = 1 << 7;
        o.click_action = crate::interaction::code::TOUCH;
        let mut volume = o.volume;
        volume.sculpt = Some(aurora_prim::params::SculptParams {
            texture: Uuid::from_u128(0x488),
            sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
        });
        o.render.local_volume = Some(Box::new(volume));
        scene.gpu[front].owner_avatar = world.objects.avatars().next().map(|(idx, _)| idx);
        scene.gpu[front].built_faces = scene.gpu[front].faces.len();
        // Drawn, its surface is the GPU's alone.
        assert!(scene.face_hit(&world, front, ray, Instant::now(), true).is_none());
        for f in &mut scene.gpu[front].faces {
            f.tex_id = aurora_prim::te::TRANSPARENT_TEXTURE;
            f.base_slot = aurora_render::textures::TRANSPARENT;
            // as rebuild_faces classifies it
            f.pass = super::classify(f, AlphaKind::Opaque);
            assert_eq!(f.pass, Pass::Hidden);
        }
        assert!(scene.face_hit(&world, front, ray, Instant::now(), false).is_none());
        assert!(scene.face_hit(&world, front, ray, Instant::now(), true).is_some());
        assert_eq!(scene.action_point(&world, Some(ray), Some(behind), false, 100.0), Some(front_point));
        assert_eq!(scene.interaction_at_ray(&world, front_point, ray, true), Some(front));
    }

    #[test]
    fn edit_face_tool_reaches_visible_faces_of_worn_unrigged_mesh() {
        // Build face tool must hit the worn mesh the user sees. Left click
        // still uses only invisible clickers so a mesh body does not steal
        // touches meant for scripted prims under it.
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        world.agent.position = ray.0;
        let o = world.objects.get_mut(front).unwrap();
        let mut volume = o.volume;
        volume.sculpt = Some(aurora_prim::params::SculptParams {
            texture: Uuid::from_u128(0xface),
            sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
        });
        o.render.local_volume = Some(Box::new(volume));
        scene.gpu[front].owner_avatar = world.objects.avatars().next().map(|(idx, _)| idx);
        scene.gpu[front].built_faces = scene.gpu[front].faces.len();
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        assert!(scene.face_hit(&world, front, ray, Instant::now(), false).is_none());
        assert!(
            scene
                .face_hit_mode(&world, front, ray, Instant::now(), true, FacePick::Edit)
                .is_some()
        );
        assert_eq!(scene.face_edit_ray_hits(&world, ray, false, false, None), [front, back]);
        assert_eq!(scene.left_edit_ray_hits(&world, ray, false, false, None), [back]);
        assert!(scene.edit_touch_surface(&world, front, ray).is_some());
        assert!(scene.left_touch_surface(&world, front, ray).is_none());
        assert!(scene.edit_hit_point(&world, front, ray).is_some());

        // the other tools reach them with Select invisible objects on (LL
        // forces `pick_transparent` for every tool), and only then
        for on in [false, true] {
            scene.set_pick_transparent(on, false);
            let expected = Some(if on { front } else { back });
            let mut candidates = Vec::new();
            assert_eq!(
                scene.inventory_surface(&world, ray, 100.0, &mut candidates).and_then(|s| s.1),
                expected
            );
            assert_eq!(
                scene.creation_surface(&world, ray, 100.0, &mut candidates).and_then(|s| s.1),
                expected
            );
            assert_eq!(scene.pipette_face_at_ray(&world, ray, false, 100.0).map(|h| h.0), expected);
            assert_eq!(scene.left_edit_ray_hits(&world, ray, false, false, None).first().copied(), expected);
            assert_eq!(scene.place_touch_surface(&world, front, ray).is_some(), on);
            // an ordinary click keeps its own rule
            assert!(scene.left_touch_surface(&world, front, ray).is_none());
        }
    }

    #[test]
    fn sphere_test_keeps_what_the_ray_can_reach() {
        let g = |center: Vec3, radius: f32| super::super::ObjGpu {
            center,
            radius,
            ..Default::default()
        };
        let ray = (Vec3::ZERO, Vec3::X);
        assert!(ray_may_hit(&g(Vec3::new(10.0, 0.5, 0.0), 1.0), ray));
        assert!(!ray_may_hit(&g(Vec3::new(10.0, 3.0, 0.0), 1.0), ray));
        // behind the eye, but the eye is inside it
        assert!(ray_may_hit(&g(Vec3::new(-0.5, 0.0, 0.0), 1.0), ray));
        assert!(!ray_may_hit(&g(Vec3::new(-5.0, 0.0, 0.0), 1.0), ray));
        // no bounds yet, rigged: never rejected
        assert!(ray_may_hit(&g(Vec3::new(0.0, 50.0, 0.0), 0.0), ray));
        let mut rigged = g(Vec3::new(0.0, 50.0, 0.0), 1.0);
        rigged.rigged = true;
        assert!(ray_may_hit(&rigged, ray));
    }

    #[test]
    fn box_rejects_misses_and_parallel_rays() {
        assert_eq!(ray_box(Vec3::new(-2.0, 0.0, 0.0), Vec3::X, -Vec3::ONE, Vec3::ONE), Some(1.0));
        assert!(ray_box(Vec3::new(-2.0, 3.0, 0.0), Vec3::X, -Vec3::ONE, Vec3::ONE).is_none());
        assert!(ray_box(Vec3::new(-2.0, 0.0, 0.0), -Vec3::X, -Vec3::ONE, Vec3::ONE).is_none());
    }
    #[test]
    fn movement_pass_finds_free_space_and_rejects_blocked_or_phantom_obstacles() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        for (idx, x) in [(front, 129.0), (back, 137.0)] {
            let object = world.objects.get_mut(idx).expect("object");
            object.position = Vec3::new(x, 128.0, 50.0);
            object.update_flags = 0;
            scene.gpu[idx].center = object.position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let origin = Vec3::new(128.0, 128.0, 50.0);
        assert!(scene.movement_obstacle(&world, origin, Vec3::X));
        let (exit, wall) = scene.movement_exit(&world, origin, Vec3::X, 1.7).expect("clear far side");
        assert_eq!(wall, front, "the object passed through");
        assert!(
            exit.distance(Vec3::new(130.5, 128.0, 50.0)) < 0.0001,
            "leave one metre beyond the wall's far face at x=129.5"
        );
        for distance in [1.6, 2.5, 3.0] {
            let approach = origin.with_x(128.5 - distance);
            let (farther_exit, _) = scene.movement_exit(&world, approach, Vec3::X, 1.7).expect("wall in approach range");
            assert!(
                farther_exit.distance(exit) < 0.0001,
                "the approach distance must not move the exit farther away"
            );
        }
        assert!(
            scene.movement_exit(&world, origin.with_x(125.4), Vec3::X, 1.7).is_none(),
            "wall beyond three metres"
        );
        world.objects.get_mut(back).expect("back").position.x = exit.x;
        assert!(scene.movement_exit(&world, origin, Vec3::X, 1.7).is_none(), "occupied destination");
        world.objects.get_mut(front).expect("front").update_flags |= crate::build::edits::FLAGS_PHANTOM;
        assert!(!scene.movement_obstacle(&world, origin, Vec3::X));
        assert!(
            scene.movement_exit(&world, origin, Vec3::X, 1.7).is_some(),
            "solid obstacle behind the phantom is now within reach"
        );
        world.objects.get_mut(back).expect("back").position.x = 137.0;
        assert!(scene.movement_exit(&world, origin, Vec3::X, 1.7).is_none());
    }
    #[test]
    fn swim_landing_finds_a_walkable_top_and_rejects_phantom_and_low_ceiling() {
        for ceiling in [false, true] {
            let (mut world, mut scene, front, back) = scene_with_two_objects();
            for (idx, x) in [(front, 129.0), (back, 137.0)] {
                let object = world.objects.get_mut(idx).expect("object");
                object.position = Vec3::new(x, 128.0, 50.0);
                object.update_flags = 0;
                scene.gpu[idx].center = object.position;
                scene.gpu[idx].radius = 2.0;
                scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
            }
            let key = scene.gpu[front].geom.expect("geometry");
            let GeomState::Ready(geometry) = &mut scene.geoms.get_mut(&key).expect("geometry").state else {
                panic!("ready geometry");
            };
            // One solid front and its horizontal top; the optional low
            // underside leaves insufficient avatar-sized landing room.
            let mut vertices = vec![
                [-0.5, -0.5, -0.5],
                [-0.5, 0.5, -0.5],
                [-0.5, 0.5, 0.5],
                [-0.5, -0.5, 0.5],
                [-0.5, -0.5, 0.5],
                [0.5, -0.5, 0.5],
                [0.5, 0.5, 0.5],
                [-0.5, 0.5, 0.5],
            ];
            let mut indices = vec![0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7];
            if ceiling {
                vertices.extend([[-0.5, -0.5, 1.2], [0.5, -0.5, 1.2], [0.5, 0.5, 1.2], [-0.5, 0.5, 1.2]]);
                indices.extend([8, 10, 9, 8, 11, 10]);
            }
            let uvs = vec![[0.0; 2]; vertices.len()];
            let geometry = Arc::get_mut(geometry).expect("unshared test geometry");
            geometry.max.z = if ceiling { 1.2 } else { 0.5 };
            geometry.pick_faces[0] = Some(PickFace::new(vertices, uvs, indices));
            let origin = Vec3::new(128.0, 128.0, 50.0);
            assert!(scene.movement_obstacle(&world, origin, Vec3::X));
            let landing = scene.swim_landing(&world, origin, Vec3::X, 1.7);
            if ceiling {
                assert!(landing.is_none(), "do not guide the avatar under a low ceiling");
            } else {
                let landing = landing.expect("clear top");
                assert!((128.5..129.5).contains(&landing.x));
                assert!((landing.z - 51.43).abs() < 0.01);
                world.objects.get_mut(front).expect("front").update_flags |= crate::build::edits::FLAGS_PHANTOM;
                assert!(!scene.movement_obstacle(&world, origin, Vec3::X));
                assert!(scene.swim_landing(&world, origin, Vec3::X, 1.7).is_none());
            }
        }
    }

    /// The ground clicked beside a mesh, inside the mesh's box but off its
    /// surface (a house, a fence run, landscaping): the right click is the
    /// land's, as LLPickInfo takes an object only from its faces. The box
    /// alone opened the mesh's menu, and "Edit terrain" was out of reach.
    #[test]
    fn ground_inside_an_objects_box_but_off_its_surface_is_the_lands() {
        let (world, mut scene, front, back) = scene_with_two_objects();
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        // `front` is a 1 m box at (3, 0, 50) whose only surface is its -X
        // side (x = 2.5); straight down at x = 3.2, the ray never meets it
        let ray = (Vec3::new(3.2, 0.0, 60.0), -Vec3::Z);
        let ground = Vec3::new(3.2, 0.0, 50.0);
        for build in [false, true] {
            assert_eq!(
                scene.selection_pick(&world, Some(ray), Some(ground), build, false, 100.0),
                (Some(ground), None),
                "build tools {build}"
            );
        }
        // the same point without a ray (no surface to test): the object
        // around it, as before
        assert_eq!(scene.selection_pick(&world, None, Some(ground), false, false, 100.0).1, Some(front));
        // and a ray that does meet its face still picks it
        let side = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        assert_eq!(scene.selection_pick(&world, Some(side), None, false, false, 100.0).1, Some(front));
    }

    #[test]
    fn a_surface_drawn_beyond_the_draw_distance_is_selected() {
        // #4869: the GPU draws an object whose bounds reach into the draw
        // distance, so a large one shows a surface beyond it. A click on
        // that surface selected nothing in Build and opened the land's menu.
        let (world, mut scene, front, back) = indexed_scene_with_two_objects();
        for (idx, x) in [(front, 3.0), (back, 7.0)] {
            scene.gpu[idx].center = Vec3::new(x, 0.0, 50.0);
            scene.gpu[idx].radius = 0.75f32.sqrt();
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let behind = Vec3::new(6.5, 0.0, 50.0);
        // The front cube's bounds start at 2.13 m: drawn at 2.4 m, its face at 2.5 m.
        assert_eq!(
            scene.left_selection_pick(&world, Some(ray), Some(front_point), true, false, 2.4),
            (Some(front_point), Some(front))
        );
        assert_eq!(
            scene.selection_pick(&world, Some(ray), Some(front_point), false, false, 2.4),
            (Some(front_point), Some(front))
        );
        // At 2 m the front cube is not drawn, a larger one behind it is:
        // the click goes through the first to the second.
        scene.gpu[back].radius = 5.5;
        scene.pick.set(back, super::super::hover::PickEntry::of(&scene.gpu[back]));
        assert_eq!(
            scene.left_selection_pick(&world, Some(ray), Some(behind), true, false, 2.0),
            (Some(behind), Some(back))
        );
        assert_eq!(
            scene.selection_pick(&world, Some(ray), Some(behind), false, false, 2.0),
            (Some(behind), Some(back))
        );
        // The sky: the draw distance still bounds the ray.
        assert_eq!(scene.left_selection_pick(&world, Some(ray), None, true, false, 2.4), (None, None));
        assert_eq!(
            scene.left_selection_pick(&world, Some(ray), None, true, false, 3.0),
            (Some(front_point), Some(front))
        );
    }

    /// #5334: hover and a left click follow the surface Build can already
    /// select past the draw distance (#4869). The sky stays bounded by it.
    /// A prim set to ignore clicks does not hide the drawn object behind it.
    #[test]
    fn a_surface_drawn_beyond_the_draw_distance_is_hovered_and_touched() {
        let (world, mut scene, front, back) = indexed_scene_with_two_objects();
        for (idx, x) in [(front, 3.0), (back, 7.0)] {
            scene.gpu[idx].center = Vec3::new(x, 0.0, 50.0);
            scene.gpu[idx].radius = 0.75f32.sqrt();
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let behind = Vec3::new(6.5, 0.0, 50.0);
        scene.gpu[front].faces[0].record = 7;
        let drawn = aurora_render::Drawn {
            opaque: Some(aurora_render::DrawnFace {
                record: 7,
                point: front_point,
                st: Vec2::splat(0.5),
                normal: -Vec3::X,
                binormal: Vec3::Z,
            }),
            ..Default::default()
        };
        // The front cube's bounds start at 2.13 m: drawn at 2.4 m, its face at 2.5 m.
        assert_eq!(
            scene.hover_pick(&world, Some(ray), Some(front_point), 2.4),
            (Some(front_point), Some(front))
        );
        assert_eq!(
            scene.action_point(&world, Some(ray), Some(front_point), false, 2.4),
            Some(front_point)
        );
        assert_eq!(scene.drawn_action_point(&world, ray, Some(front_point), 2.4), Some(front_point));
        assert_eq!(
            scene.touch_depth(&world, &drawn, Some(ray), Some(front_point), 2.4),
            Some(front_point)
        );
        // The sky: the draw distance still bounds the ray.
        assert_eq!(scene.hover_pick(&world, Some(ray), None, 2.4), (None, None));
        assert_eq!(scene.action_point(&world, Some(ray), None, false, 2.4), None);
        assert_eq!(scene.drawn_action_point(&world, ray, None, 2.4), None);

        // Clicking through an ignore-click prim reaches the drawn object behind it.
        let (mut world, mut scene, front, back) = indexed_scene_with_two_objects();
        for (idx, x) in [(front, 3.0), (back, 7.0)] {
            scene.gpu[idx].center = Vec3::new(x, 0.0, 50.0);
            scene.gpu[idx].radius = 0.75f32.sqrt();
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::IGNORE;
        scene.gpu[back].radius = 5.5;
        scene.pick.set(back, super::super::hover::PickEntry::of(&scene.gpu[back]));
        assert_eq!(scene.hover_pick(&world, Some(ray), Some(behind), 2.0), (Some(behind), Some(back)));
        assert_eq!(scene.action_point(&world, Some(ray), Some(behind), false, 2.0), Some(behind));
        assert_eq!(scene.drawn_action_point(&world, ray, Some(behind), 2.0), Some(behind));
    }

    /// Places the two demo cubes on the +X ray at `z` 50 and puts them in
    /// the pick index with bounds, so `drawn_reach` can tell drawn from not.
    fn two_cubes_on_the_ray() -> (World, Scene, usize, usize) {
        let (world, mut scene, front, back) = indexed_scene_with_two_objects();
        for (idx, x) in [(front, 3.0), (back, 7.0)] {
            scene.gpu[idx].center = Vec3::new(x, 0.0, 50.0);
            scene.gpu[idx].radius = 0.75f32.sqrt();
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        (world, scene, front, back)
    }

    /// #5334, review: hover and the right-click menu read the displayed
    /// depth, which over an opaque prim set to ignore clicks is that prim's
    /// own face. The drawn object behind it, past the draw distance, is
    /// still found, and one the GPU does not draw is left out.
    #[test]
    fn hover_and_the_menu_reach_a_drawn_object_behind_an_ignore_prim() {
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let on_ignore = Vec3::new(2.5, 0.0, 50.0);
        let behind = Vec3::new(6.5, 0.0, 50.0);
        let (mut world, mut scene, front, back) = two_cubes_on_the_ray();
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::IGNORE;
        // The back cube's bounds reach into the draw distance, so it is drawn.
        scene.gpu[back].radius = 5.5;
        scene.pick.set(back, super::super::hover::PickEntry::of(&scene.gpu[back]));
        assert!(scene.ignored_before(&world, ray, Some(on_ignore), 2.0, Instant::now(), None));
        assert_eq!(
            scene.hover_pick(&world, Some(ray), Some(on_ignore), 2.0),
            (Some(behind), Some(back))
        );
        assert_eq!(scene.action_point(&world, Some(ray), Some(on_ignore), false, 2.0), Some(behind));
        assert_eq!(
            scene.selection_pick(&world, Some(ray), Some(on_ignore), false, false, 2.0),
            (Some(behind), Some(back))
        );

        // The same, with the depth read behind the Ignore prim (the left
        // press's pass skips it): unchanged.
        assert_eq!(scene.hover_pick(&world, Some(ray), Some(behind), 2.0), (Some(behind), Some(back)));

        // The back cube past the draw distance and not drawn: left out.
        scene.gpu[back].radius = 0.75f32.sqrt();
        scene.pick.set(back, super::super::hover::PickEntry::of(&scene.gpu[back]));
        assert_ne!(scene.hover_pick(&world, Some(ray), Some(on_ignore), 2.0).1, Some(back));
        assert_ne!(
            scene.selection_pick(&world, Some(ray), Some(on_ignore), false, false, 2.0).1,
            Some(back)
        );
    }

    /// #5334, review: a Blend face the GPU drew past the draw distance, in
    /// front of the depth, is the hover and click point.
    #[test]
    fn a_blend_face_drawn_past_the_draw_distance_is_hovered() {
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let behind = Vec3::new(6.5, 0.0, 50.0);
        let (world, mut scene, front, back) = two_cubes_on_the_ray();
        scene.gpu[front].faces[0].pass = super::Pass::Blend;
        scene.gpu[front].faces[0].pbr_alpha = Some(1);
        scene.gpu[front].radius = 1.0;
        assert_eq!(scene.blend_hit(&world, ray, Some(behind), 2.0, None), Some((2.5, front)));
        assert_eq!(
            scene.hover_pick(&world, Some(ray), Some(behind), 2.0),
            (Some(front_point), Some(front))
        );
        // Not drawn (its bounds start past the draw distance): left out.
        scene.gpu[front].radius = 0.4;
        assert_eq!(scene.blend_hit(&world, ray, Some(behind), 2.0, None), None);
        let _ = back;
    }

    /// A clear prim with nothing to do in front of an actionable object lets
    /// the click and the hover reach that object, both inside the draw
    /// distance and when the actionable one is only drawn past it (same
    /// arrangement as
    /// `invisible_none_prim_in_front_lets_the_click_reach_a_scripted_one`).
    #[test]
    fn a_clear_prim_lets_a_click_reach_an_actionable_object_past_the_draw_distance() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let object = world.objects.get_mut(front).unwrap();
        object.click_action = crate::interaction::code::DISABLED;
        object.update_flags = 0;
        for f in &mut Arc::make_mut(object.te.as_mut().unwrap()).faces {
            f.color[3] = 0.0;
        }
        scene.gpu[front].faces.clear();
        let o = world.objects.get_mut(back).unwrap();
        o.click_action = crate::interaction::code::NONE;
        o.update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        // Past a short draw distance the back cube must still count as drawn.
        scene.gpu[back].radius = 5.5;
        scene.pick.set(back, super::super::hover::PickEntry::of(&scene.gpu[back]));
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let depth = Vec3::new(6.5, 0.0, 50.0);
        scene.pick.changed(front);
        assert!(crate::interaction::target(&world, back, &HashMap::new()).is_some());
        for far in [100.0, 2.0] {
            assert_eq!(
                scene.action_point(&world, Some(ray), Some(depth), false, far),
                Some(depth),
                "far {far}"
            );
            assert_eq!(
                scene.hover_pick(&world, Some(ray), Some(depth), far),
                (Some(depth), Some(back)),
                "far {far}"
            );
            assert_eq!(scene.left_interaction_at_ray(&world, depth, ray, true), Some(back), "far {far}");
        }
        // Not drawn past the draw distance: hover and the click leave it out.
        scene.gpu[back].radius = 0.75f32.sqrt();
        scene.pick.set(back, super::super::hover::PickEntry::of(&scene.gpu[back]));
        assert_ne!(scene.hover_pick(&world, Some(ray), Some(depth), 2.0).1, Some(back));
        let undrawn = scene.action_point(&world, Some(ray), Some(depth), false, 2.0);
        assert!(
            undrawn.is_none_or(|p| scene.left_interaction_at_ray(&world, p, ray, true) != Some(back)),
            "undrawn actionable must not keep the click: {undrawn:?}"
        );
    }

    /// Without a depth reading the sky keeps the draw distance: a visible
    /// actionable hit past `far` is rejected even when the GPU still draws it.
    /// A Blend face inside `far` supplies the action point that
    /// `visible_action_point` compares against.
    #[test]
    fn without_a_depth_reading_a_visible_hit_past_the_draw_distance_is_rejected() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::NONE;
        world.objects.get_mut(front).unwrap().update_flags = 0;
        for f in &mut Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces {
            f.color[3] = 0.0;
        }
        scene.gpu[front].faces[0].pass = super::Pass::Blend;
        scene.gpu[front].faces[0].pbr_alpha = Some(1);
        scene.gpu[front].faces[0].te_alpha = 0.0;
        let o = world.objects.get_mut(back).unwrap();
        o.click_action = crate::interaction::code::NONE;
        o.update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        // Past a short draw distance the back cube must still count as drawn.
        scene.gpu[back].radius = 5.5;
        scene.pick.set(back, super::super::hover::PickEntry::of(&scene.gpu[back]));
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let behind = Vec3::new(6.5, 0.0, 50.0);
        let far = 4.0;
        scene.pick.changed(front);
        assert!(crate::interaction::target(&world, back, &HashMap::new()).is_some());
        assert!(drawn_reach(&scene.gpu[back], ray.0, far).is_some());
        assert_eq!(
            scene.visible_action_point(&world, ray, Some(front_point), far, None, false, None),
            None,
            "no depth reading: past-far visible hit stays out"
        );
        assert_eq!(
            scene.visible_action_point(&world, ray, Some(front_point), far, None, true, Some(behind)),
            Some(behind),
            "a depth reading still lets a drawn hit past far win"
        );
        let sky = scene.action_point(&world, Some(ray), None, false, far);
        assert!(
            sky.is_none_or(|p| scene.left_interaction_at_ray(&world, p, ray, true) != Some(back)),
            "no depth reading must not click the drawn object past far: {sky:?}"
        );
        assert_ne!(scene.hover_pick(&world, Some(ray), None, far).1, Some(back));
        assert_eq!(scene.action_point(&world, Some(ray), Some(behind), false, far), Some(behind));
        assert_eq!(scene.hover_pick(&world, Some(ray), Some(behind), far), (Some(behind), Some(back)));
    }

    /// An invisible passive prim in front of terrain must not let the extended
    /// visible search target a drawn actionable object behind that terrain.
    /// The Blend search may replace the terrain depth with the invisible
    /// prim's point; the opaque bound still stops the hit behind the land.
    #[test]
    fn an_invisible_prim_does_not_let_a_click_reach_behind_terrain() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        // Front: invisible, nothing to do (passive).
        let object = world.objects.get_mut(front).unwrap();
        object.click_action = crate::interaction::code::DISABLED;
        object.update_flags = 0;
        for f in &mut Arc::make_mut(object.te.as_mut().unwrap()).faces {
            f.color[3] = 0.0;
        }
        scene.gpu[front].faces.clear();
        // Back: actionable, drawn past a short draw distance.
        let o = world.objects.get_mut(back).unwrap();
        o.click_action = crate::interaction::code::NONE;
        o.update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        scene.gpu[front].radius = 5.5;
        scene.gpu[back].radius = 5.5;
        scene.pick.set(front, super::super::hover::PickEntry::of(&scene.gpu[front]));
        scene.pick.set(back, super::super::hover::PickEntry::of(&scene.gpu[back]));
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let terrain = Vec3::new(5.0, 0.0, 50.0);
        let behind = Vec3::new(6.5, 0.0, 50.0);
        let far = 2.0;
        scene.pick.changed(front);
        assert!(crate::interaction::target(&world, back, &HashMap::new()).is_some());
        assert!(drawn_reach(&scene.gpu[back], ray.0, far).is_some());
        // Direct helper: opaque terrain between the invisible prim and the
        // actionable one rejects the past-far visible hit.
        assert_eq!(
            scene.visible_action_point(&world, ray, Some(front_point), far, None, true, Some(terrain)),
            None,
            "opaque terrain must stop the extended visible search"
        );
        // End to end: the terrain depth is the GPU reading; Blend may move the
        // action point onto the invisible prim, but hover and the click must
        // not settle on the object behind the land.
        let click = scene.action_point(&world, Some(ray), Some(terrain), false, far);
        assert!(
            click.is_none_or(|p| scene.left_interaction_at_ray(&world, p, ray, true) != Some(back)),
            "must not click the actionable object behind terrain: {click:?}"
        );
        assert_ne!(
            scene.hover_pick(&world, Some(ray), Some(terrain), far).1,
            Some(back),
            "must not hover the actionable object behind terrain"
        );
        // Without terrain in between, the same clear prim still lets the click
        // reach the drawn actionable object (opaque bound on that object).
        assert_eq!(
            scene.visible_action_point(&world, ray, Some(front_point), far, None, true, Some(behind)),
            Some(behind)
        );
        assert_eq!(scene.action_point(&world, Some(ray), Some(behind), false, far), Some(behind));
        assert_eq!(scene.hover_pick(&world, Some(ray), Some(behind), far), (Some(behind), Some(back)));
    }

    /// An attachment past the draw distance whose wearer is not drawn in full
    /// (loading, too complex, or not FULL) must not win the action point: the
    /// GPU skips those attachments even when their sphere reaches into `far`.
    #[test]
    fn an_attachment_past_far_follows_the_wearer_draw_state() {
        use aurora_render::gpu_cull::avatar_state;
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        // Front: passive Blend prim the extended visible search compares
        // against. Back: actionable attachment past `far`, worn by an avatar
        // entry that carries `cull_state`.
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::NONE;
        world.objects.get_mut(front).unwrap().update_flags = 0;
        for f in &mut Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces {
            f.color[3] = 0.0;
        }
        scene.gpu[front].faces[0].pass = super::Pass::Blend;
        scene.gpu[front].faces[0].pbr_alpha = Some(1);
        scene.gpu[front].faces[0].te_alpha = 0.0;
        let o = world.objects.get_mut(back).unwrap();
        o.click_action = crate::interaction::code::NONE;
        o.update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        // Grow the GPU table so the wearer is a distinct avatar entry.
        let wearer = scene.gpu.len();
        scene.gpu.resize_with(wearer + 1, Default::default);
        scene.gpu[wearer].is_avatar = true;
        scene.gpu[wearer].cull_state = avatar_state::FULL;
        scene.gpu[back].owner_avatar = Some(wearer);
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        scene.gpu[back].radius = 5.5;
        scene.pick.set(back, super::super::hover::PickEntry::of(&scene.gpu[back]));
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let behind = Vec3::new(6.5, 0.0, 50.0);
        let far = 2.0;
        scene.pick.changed(front);
        assert!(crate::interaction::target(&world, back, &HashMap::new()).is_some());
        assert!(drawn_reach(&scene.gpu[back], ray.0, far).is_some());
        assert!(wearer_drawn_for_pick(&scene, &scene.gpu[back]));
        assert!(drawn_for_pick(&scene, &scene.gpu[back], ray.0, far, 6.5));
        // Wearer drawn in full: the extended visible search reaches the
        // attachment past the draw distance.
        assert_eq!(
            scene.visible_action_point(&world, ray, Some(front_point), far, None, true, Some(behind)),
            Some(behind)
        );
        assert_eq!(scene.action_point(&world, Some(ray), Some(behind), false, far), Some(behind));
        assert_eq!(scene.hover_pick(&world, Some(ray), Some(behind), far).1, Some(back));
        for (label, state) in [
            ("loading", avatar_state::FULL | avatar_state::LOADING),
            ("too complex", avatar_state::FULL | avatar_state::TOO_COMPLEX),
            ("not full", 0),
        ] {
            scene.gpu[wearer].cull_state = state;
            // Wearer draw state is not in the hover cache key.
            scene.hover.invalidate();
            assert!(
                !wearer_drawn_for_pick(&scene, &scene.gpu[back]),
                "{label}: wearer must not count as drawn"
            );
            assert!(
                !drawn_for_pick(&scene, &scene.gpu[back], ray.0, far, 6.5),
                "{label}: past-far gate must reject the attachment"
            );
            assert_eq!(
                scene.visible_action_point(&world, ray, Some(front_point), far, None, true, Some(behind)),
                None,
                "{label}: extended visible search must reject the undrawn attachment"
            );
            let click = scene.action_point(&world, Some(ray), Some(behind), false, far);
            assert!(
                click.is_none_or(|p| scene.left_interaction_at_ray(&world, p, ray, true) != Some(back)),
                "{label}: must not click an undrawn attachment: {click:?}"
            );
            assert_ne!(
                scene.hover_pick(&world, Some(ray), Some(behind), far).1,
                Some(back),
                "{label}: must not hover an undrawn attachment"
            );
        }
        // Inside the draw distance the wearer state does not gate the hit.
        scene.gpu[wearer].cull_state = avatar_state::LOADING;
        scene.hover.invalidate();
        assert!(drawn_for_pick(&scene, &scene.gpu[back], ray.0, 100.0, 6.5));
        assert_eq!(
            scene.visible_action_point(&world, ray, Some(front_point), 100.0, None, true, Some(behind)),
            Some(behind)
        );
        assert_eq!(scene.action_point(&world, Some(ray), Some(behind), false, 100.0), Some(behind));
        assert_eq!(scene.hover_pick(&world, Some(ray), Some(behind), 100.0).1, Some(back));
    }

    /// Without bounds yet, `drawn_reach` only allows up to the draw distance:
    /// an object past `far` with radius 0 must not win a hover or Blend hit.
    #[test]
    fn unknown_bounds_past_the_draw_distance_are_not_hovered() {
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let behind = Vec3::new(6.5, 0.0, 50.0);
        let (world, mut scene, front, back) = two_cubes_on_the_ray();
        scene.gpu[front].faces[0].pass = super::Pass::Blend;
        scene.gpu[front].faces[0].pbr_alpha = Some(1);
        scene.gpu[front].radius = 0.0;
        scene.pick.set(front, super::super::hover::PickEntry::of(&scene.gpu[front]));
        assert_eq!(drawn_reach(&scene.gpu[front], ray.0, 2.0), Some(2.0));
        assert_eq!(scene.blend_hit(&world, ray, Some(behind), 2.0, None), None);
        assert_ne!(scene.hover_pick(&world, Some(ray), Some(behind), 2.0).1, Some(front));
        // Inside the draw distance, unknown bounds still count.
        assert_eq!(scene.blend_hit(&world, ray, Some(behind), 100.0, None), Some((2.5, front)));
        let _ = back;
    }

    /// A Blend face hidden by a rendering type, the photo, or RLVa must not
    /// swallow hover or click, inside or past the draw distance.
    #[test]
    fn a_hidden_blend_face_does_not_swallow_hover_or_click() {
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let behind = Vec3::new(6.5, 0.0, 50.0);
        let (world, mut scene, front, back) = two_cubes_on_the_ray();
        scene.gpu[front].faces[0].pass = super::Pass::Blend;
        scene.gpu[front].faces[0].pbr_alpha = Some(1);
        scene.gpu[front].radius = 5.5;
        scene.pick.set(front, super::super::hover::PickEntry::of(&scene.gpu[front]));
        scene.gpu[back].radius = 5.5;
        scene.pick.set(back, super::super::hover::PickEntry::of(&scene.gpu[back]));
        let hides: [fn(&mut ObjGpu, bool); 3] = [|g, on| g.hidden = on, |g, on| g.unseen = on, |g, on| g.rlva_hidden = on];
        for (n, hide) in hides.iter().enumerate() {
            hide(&mut scene.gpu[front], true);
            for far in [2.0, 100.0] {
                assert_eq!(scene.blend_hit(&world, ray, Some(behind), far, None), None, "flag {n}, far {far}");
                assert_eq!(
                    scene.hover_pick(&world, Some(ray), Some(behind), far),
                    (Some(behind), Some(back)),
                    "flag {n}, far {far}"
                );
                assert_eq!(
                    scene.action_point(&world, Some(ray), Some(behind), false, far),
                    Some(behind),
                    "flag {n}, far {far}"
                );
            }
            hide(&mut scene.gpu[front], false);
        }
    }

    /// An object drawn past the draw distance whose bounds do not reach
    /// into it is not drawn there, and hover leaves it out.
    #[test]
    fn an_object_past_the_draw_distance_that_is_not_drawn_is_not_hovered() {
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let (world, mut scene, front, _) = two_cubes_on_the_ray();
        scene.gpu[front].radius = 0.4;
        assert_eq!(
            scene.hover_pick(&world, Some(ray), Some(front_point), 2.0),
            (Some(front_point), None)
        );
    }

    /// An avatar past the draw distance still stops the search behind an
    /// Ignore prim, matching the GPU pick's avatar exception. A plain
    /// undrawn prim at the same place would not.
    #[test]
    fn an_avatar_past_the_draw_distance_stops_the_search_behind_an_ignore_prim() {
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let on_ignore = Vec3::new(2.5, 0.0, 50.0);
        let (mut world, mut scene, front, back) = two_cubes_on_the_ray();
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::IGNORE;
        // Avatar past the 2 m draw distance, bounds too small to count as drawn.
        world.objects.get_mut(back).unwrap().position = Vec3::new(7.0, 0.0, 50.0);
        scene.gpu[back].center = Vec3::new(7.0, 0.0, 50.0);
        scene.gpu[back].radius = 0.4;
        scene.gpu[back].is_avatar = true;
        scene.pick.set(back, super::super::hover::PickEntry::of(&scene.gpu[back]));
        assert!(drawn_reach(&scene.gpu[back], ray.0, 2.0).is_none());
        let point = scene
            .point_behind_ignored(&world, ray, 2.0, Instant::now(), None, Some(on_ignore))
            .expect("avatar stops the search");
        assert!((point.x - 7.0).abs() < 1.0, "settled on the avatar box, got {point:?}");

        // The same spot as a plain undrawn prim: left out, search keeps going.
        scene.gpu[back].is_avatar = false;
        scene.pick.set(back, super::super::hover::PickEntry::of(&scene.gpu[back]));
        let plain = scene.point_behind_ignored(&world, ray, 2.0, Instant::now(), None, Some(on_ignore));
        assert!(
            plain.is_none_or(|p| (p.x - 7.0).abs() >= 1.0),
            "undrawn prim must not stop the search: {plain:?}"
        );
    }

    /// An undrawn Blend face past the draw distance must not replace the
    /// depth of a drawn target in the transparent search.
    #[test]
    fn an_undrawn_blend_face_does_not_replace_a_drawn_target_past_draw_distance() {
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let drawn_depth = Vec3::new(6.5, 0.0, 50.0);
        let (mut world, mut scene, front, back) = two_cubes_on_the_ray();
        // Front: actionable Blend past the draw distance, not drawn.
        scene.textures.alpha_by_slot = vec![AlphaKind::Blend];
        scene.gpu[front].faces[0].base_slot = 0;
        scene.gpu[front].faces[0].pass = super::Pass::Blend;
        scene.gpu[front].faces[0].pbr_alpha = Some(1);
        scene.gpu[front].faces[0].te_alpha = 0.5;
        scene.gpu[front].radius = 0.4;
        scene.pick.set(front, super::super::hover::PickEntry::of(&scene.gpu[front]));
        world.objects.get_mut(front).unwrap().update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        assert!(crate::interaction::target(&world, front, &HashMap::new()).is_some());
        assert!(scene.see_through_face(&scene.gpu[front], false));
        assert!(drawn_reach(&scene.gpu[front], ray.0, 2.0).is_none());
        // Back: the drawn depth target past the draw distance.
        scene.gpu[back].radius = 5.5;
        scene.pick.set(back, super::super::hover::PickEntry::of(&scene.gpu[back]));
        assert!(drawn_reach(&scene.gpu[back], ray.0, 2.0).is_some());
        assert_eq!(
            scene.transparent_action_point(&world, ray, Some(drawn_depth), false, 2.0, None),
            Some(drawn_depth),
            "undrawn Blend must leave the drawn depth alone"
        );
        // Once the Blend is drawn, it may win in front of that depth.
        scene.gpu[front].radius = 5.5;
        scene.pick.set(front, super::super::hover::PickEntry::of(&scene.gpu[front]));
        let won = scene
            .transparent_action_point(&world, ray, Some(drawn_depth), false, 2.0, None)
            .expect("drawn Blend");
        assert!(won.x < drawn_depth.x, "drawn Blend in front: {won:?}");
    }

    #[test]
    fn ground_march_behind_an_ignored_prim_ends_past_2_pow_24() {
        // The depth behind an ignored prim can lie past 2^24 m, where
        // `t + 1.0 == t` in f32: the search behind it must still return.
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        for at in [16_777_216.0_f32, 1.0e9, f32::MAX / 2.0] {
            let found = walk_ends(
                || {
                    let (mut world, scene, front, _) = indexed_scene_with_two_objects();
                    world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::IGNORE;
                    (world, scene)
                },
                move |(world, scene)| {
                    // Both cubes are left out of the search (`among` empty):
                    // nothing can set `nearest`, so only the progress guard
                    // ends the ground march.
                    let depth = Some(ray.0 + ray.1 * at);
                    scene.point_behind_ignored(world, ray, 100.0, Instant::now(), Some(&[]), depth)
                },
            );
            assert_eq!(found, None, "depth at {at} m");
        }
    }

    /// With no depth from the renderer (the sky), the search behind an
    /// ignored prim keeps the draw distance: no ground is found past it.
    #[test]
    fn a_depthless_search_behind_an_ignored_prim_stops_at_the_draw_distance() {
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::new(1.0, 0.0, -0.15).normalize());
        let (mut world, scene, front, _) = indexed_scene_with_two_objects();
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::IGNORE;
        let among: [usize; 0] = [];
        let Some(first) = (1..4000)
            .map(|i| i as f32)
            .find(|t| world.ground_height(ray.0 + ray.1 * *t).is_some_and(|z| (ray.0 + ray.1 * *t).z <= z))
        else {
            panic!("no ground");
        };
        assert!(
            scene
                .point_behind_ignored(&world, ray, first * 0.5, Instant::now(), Some(&among), None)
                .is_none()
        );
        assert!(
            scene
                .point_behind_ignored(&world, ray, first * 2.0, Instant::now(), Some(&among), None)
                .is_some()
        );
    }

    #[test]
    fn a_far_surface_is_selected_where_its_depth_is_drawn() {
        // #4869: the depth under the cursor is that of a render texel up to
        // a texel beside the ray; on faces seen at an angle 70 to 120 m away
        // it read up to 28 cm short of where the ray meets the face, and the
        // click fell through to the land. A surface drawn in front of the
        // face, even one seen almost edge-on, still hides it.
        let (mut world, mut scene, front, back) = indexed_scene_with_two_objects();
        world.objects.get_mut(back).unwrap().position = Vec3::new(7.0, 20.0, 50.0);
        // the cube's -X side and its +Y side, which meet at an edge
        let key = scene.gpu[front].geom.expect("geometry");
        let GeomState::Ready(geometry) = &mut scene.geoms.get_mut(&key).expect("geometry").state else {
            panic!("ready geometry");
        };
        let vertices = vec![
            [-0.5, -0.5, -0.5],
            [-0.5, 0.5, -0.5],
            [-0.5, 0.5, 0.5],
            [-0.5, -0.5, 0.5],
            [-0.5, 0.5, -0.5],
            [0.5, 0.5, -0.5],
            [0.5, 0.5, 0.5],
            [-0.5, 0.5, 0.5],
        ];
        let indices = vec![0, 2, 1, 0, 3, 2, 4, 6, 5, 4, 7, 6];
        Arc::get_mut(geometry).expect("unshared test geometry").pick_faces[0] = Some(PickFace::new(vertices, vec![[0.0; 2]; 8], indices));
        #[derive(Debug, Clone, Copy)]
        enum Depth {
            /// On the -X side, this far short of the ray's hit along it.
            Face(f32),
            /// On the ray, this far in front of the face (the terrain, a wall).
            Ray(f32),
            /// Beside the ray on a plane this far in front of the face's (a
            /// prim buried just under flat ground).
            Plane(f32),
            /// On the +Y side, 10 cm from the edge, the ray meeting the -X
            /// side 30 cm from it.
            Edge,
        }
        for row in [
            // 100 m away, seen at 45°: a texel 28 cm short is the face's; a
            // point off the face, or a surface in front on the ray, is not.
            (45.0, 100.0, Depth::Face(0.28), 256.0, true),
            (45.0, 100.0, Depth::Face(3.0), 256.0, false),
            (45.0, 100.0, Depth::Ray(0.28), 256.0, false),
            // a texel on the side beyond the edge is the same object's
            (45.0, 100.0, Depth::Edge, 256.0, true),
            // Without bounds yet, the draw distance still bounds it: the
            // face is 99.65 m away.
            (45.0, 100.0, Depth::Face(0.28), 99.6, false),
            // Seen almost edge-on: the face where it is drawn, not behind
            // half a metre of terrain or 2 cm under it.
            (84.0, 100.0, Depth::Face(0.28), 256.0, true),
            (84.0, 100.0, Depth::Ray(0.5), 256.0, false),
            (84.0, 100.0, Depth::Plane(0.02), 256.0, false),
            // 5 m away: the same, and 6 cm behind the depth is still taken.
            (45.0, 5.0, Depth::Face(0.28), 256.0, true),
            (45.0, 5.0, Depth::Ray(0.28), 256.0, false),
            (45.0, 5.0, Depth::Ray(0.05), 256.0, true),
        ]
        .into_iter()
        // and again with the cube's bounds kept, which `drawn_at` tests
        // before casting its faces (without bounds, the draw distance row
        // has no counterpart: the sphere would reach it)
        .flat_map(|row| [(row, false), (row, true)])
        .filter(|&((.., far, _), bounded)| !(bounded && far < 100.0))
        {
            let ((deg, x, depth, far, selected), bounded) = row;
            scene.gpu[front].center = Vec3::new(x, 0.0, 50.0);
            scene.gpu[front].radius = if bounded { 0.75f32.sqrt() } else { 0.0 };
            scene.pick.set(front, super::super::hover::PickEntry::of(&scene.gpu[front]));
            let o = world.objects.get_mut(front).unwrap();
            o.position = Vec3::new(x, 0.0, 50.0);
            o.rotation = Quat::from_rotation_z(f32::to_radians(deg));
            let (c, s) = (f32::to_radians(deg).cos(), f32::to_radians(deg).sin());
            // the middle of the -X side, along it toward the edge, its normal
            let at = Vec3::new(x - 0.5 * c, -0.5 * s, 50.0);
            let along = Vec3::new(-s, c, 0.0);
            let corner = Vec3::new(x - 0.5 * (c + s), 0.5 * (c - s), 50.0);
            let (start, point) = match depth {
                Depth::Face(short) => (at, at + along * (short / s)),
                Depth::Ray(short) => (at, at - Vec3::X * short),
                Depth::Plane(gap) => (at, at - Vec3::X * (gap / c) + along * 0.05),
                Depth::Edge => (corner - along * 0.3, corner + Vec3::new(c, s, 0.0) * 0.1),
            };
            let ray = (Vec3::new(0.0, start.y, 50.0), Vec3::X);
            let want = selected.then_some(front);
            let (left, menu) = (
                scene.left_selection_pick(&world, Some(ray), Some(point), true, false, far),
                scene.selection_pick(&world, Some(ray), Some(point), false, false, far),
            );
            assert_eq!(
                (left.1, menu.1),
                (want, want),
                "{deg}°, {x} m, {depth:?}, far {far}, bounds {bounded}"
            );
            // taken where it is drawn: the point is the depth's, not the
            // ray's hit behind it
            if selected && matches!(depth, Depth::Face(_) | Depth::Edge) {
                assert_eq!((left.0, menu.0), (Some(point), Some(point)), "{deg}°, {x} m, {depth:?}");
                // and its surface (a touch, a grab) is read there, not where
                // the click's ray meets the object behind it
                let offset = world.region_offset(world.objects.get(front).unwrap().key.region).unwrap();
                let read = Scene::surface_ray(ray, point);
                for surface in [
                    scene.left_touch_surface(&world, front, read),
                    scene.touch_surface(&world, front, read),
                ] {
                    let at = surface.expect("surface").position + offset;
                    assert!(at.distance(point) < 1e-3, "{deg}°, {x} m, {depth:?}: {at} for {point}");
                }
                let behind = scene.left_touch_surface(&world, front, ray).expect("surface").position + offset;
                assert!(behind.distance(point) > 0.1, "{deg}°, {x} m, {depth:?}");
            }
        }
        // a point on the ray reads its surface on the ray itself
        let ray = (Vec3::new(0.0, 0.3, 50.0), Vec3::new(1.0, 0.1, 0.0).normalize());
        assert_eq!(Scene::surface_ray(ray, ray.0 + ray.1 * 150.0), ray);
    }

    #[test]
    fn a_surface_just_behind_the_one_drawn_at_the_depth_does_not_come_before_it() {
        // A poster drawn 10 m away, turned: the click's ray, 10 cm beside the
        // texel's, meets it a few centimetres behind the depth. A wall
        // behind it, which that ray meets more than 6 cm behind the depth:
        // drawn there only if nothing is in front, and then it is taken.
        let (mut world, mut scene, poster, wall) = indexed_scene_with_two_objects();
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let point = Vec3::new(10.0, 0.1, 50.0);
        let pick = |world: &World, scene: &Scene| {
            (
                scene.left_selection_pick(world, Some(ray), Some(point), true, false, 256.0).1,
                scene.selection_pick(world, Some(ray), Some(point), false, false, 256.0).1,
            )
        };
        // (the poster's slope, the wall's distance behind the depth on the
        // texel's ray and its slope): the click's ray meets each `slope` ×
        // 10 cm behind where the texel's ray does
        for (poster_slope, wall_behind, wall_slope) in [
            // the click's ray meets the poster 2 cm behind the depth, the
            // wall 15 cm behind it
            (0.2f32, 0.05, 1.0f32),
            // the poster 5 cm behind the depth, the wall 7 cm: but on the
            // texel's ray the wall is 2 cm behind it, nearer than the poster
            // is on the click's
            (0.5, 0.02, 0.5),
        ] {
            // each quad (the -X side of a unit cube) through `at`, turned
            // by atan(slope)
            for (idx, at, slope) in [(poster, point, poster_slope), (wall, point + Vec3::X * wall_behind, wall_slope)] {
                let turn = slope.atan();
                let o = world.objects.get_mut(idx).unwrap();
                o.rotation = Quat::from_rotation_z(turn);
                o.position = at + Vec3::new(turn.cos(), turn.sin(), 0.0) * 0.5;
            }
            let case = format!("{poster_slope}, {wall_behind}, {wall_slope}");
            assert_eq!(pick(&world, &scene), (Some(poster), Some(poster)), "{case}");
            scene.gpu[poster].hidden = true;
            assert_eq!(pick(&world, &scene), (Some(wall), Some(wall)), "{case}");
            scene.gpu[poster].hidden = false;
        }
    }

    #[test]
    fn a_prim_just_behind_the_surface_drawn_at_the_depth_that_its_texel_misses_is_not_taken() {
        // A wall drawn 10 m away, turned toward the camera: the click's ray,
        // 10 cm beside the texel's, meets it 5 cm in front of the depth. A
        // 2 cm prim 2 cm behind the wall on the click's ray, which the
        // texel's ray passes beside: hidden behind the wall, it is taken only
        // once the wall is not drawn.
        let (mut world, mut scene, prim, wall) = indexed_scene_with_two_objects();
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let point = Vec3::new(10.0, 0.1, 50.0);
        let turn = (-0.5f32).atan();
        let o = world.objects.get_mut(wall).unwrap();
        o.rotation = Quat::from_rotation_z(turn);
        o.position = point + Vec3::new(turn.cos(), turn.sin(), 0.0) * 0.5;
        let o = world.objects.get_mut(prim).unwrap();
        o.scale = Vec3::splat(0.02);
        o.position = Vec3::new(9.98, 0.0, 50.0);
        let pick = |scene: &Scene| {
            (
                scene.left_selection_pick(&world, Some(ray), Some(point), true, false, 256.0).1,
                scene.selection_pick(&world, Some(ray), Some(point), false, false, 256.0).1,
            )
        };
        assert_eq!(pick(&scene), (Some(wall), Some(wall)));
        scene.gpu[wall].hidden = true;
        assert_eq!(pick(&scene), (Some(prim), Some(prim)));
    }

    #[test]
    fn a_far_face_taken_beside_the_ray_bounds_what_is_drawn_where_the_ray_meets_it() {
        // A face turned 45° 100 m away, taken at a texel 28 cm nearer along
        // the click's ray than where that ray meets it: what is drawn in
        // front of the face on the click's ray (an attachment) is not cut
        // off at the texel (`Scene::designated`).
        let (mut world, scene, front, _) = indexed_scene_with_two_objects();
        let (x, deg) = (100.0, 45.0f32);
        let o = world.objects.get_mut(front).unwrap();
        o.position = Vec3::new(x, 0.0, 50.0);
        o.rotation = Quat::from_rotation_z(deg.to_radians());
        let (c, s) = (deg.to_radians().cos(), deg.to_radians().sin());
        let at = Vec3::new(x - 0.5 * c, -0.5 * s, 50.0);
        let point = at + Vec3::new(-s, c, 0.0) * (0.28 / s);
        let ray = (Vec3::new(0.0, at.y, 50.0), Vec3::X);
        let near = |a: Vec3, b: Vec3| a.distance(b) < 1e-3;
        assert!(
            near(scene.found_bound(&world, front, ray, point, false), at),
            "where the ray meets it"
        );
        assert!(near(scene.found_bound(&world, front, ray, at, false), at), "a point on the ray");
        let past = at + Vec3::X * 0.5;
        assert_eq!(
            scene.found_bound(&world, front, ray, past, false),
            past,
            "never nearer than the point"
        );
        let beside = (Vec3::new(0.0, 20.0, 50.0), Vec3::X);
        assert_eq!(
            scene.found_bound(&world, front, beside, point, false),
            point,
            "a ray that misses it"
        );
    }

    #[test]
    fn a_far_surface_drawn_behind_a_see_through_face_of_its_own_is_selected() {
        // A face of the same object between the camera and the depth writes
        // no depth there (an invisible, blended or cut-out face): the depth
        // is the surface behind it, which is still the one drawn.
        let (mut world, mut scene, front, back) = indexed_scene_with_two_objects();
        world.objects.get_mut(back).unwrap().position = Vec3::new(7.0, 20.0, 50.0);
        let (x, deg) = (100.0, 45.0f32);
        let (pos, rot) = (Vec3::new(x, 0.0, 50.0), Quat::from_rotation_z(deg.to_radians()));
        let o = world.objects.get_mut(front).unwrap();
        o.position = pos;
        o.rotation = rot;
        let (c, s) = (deg.to_radians().cos(), deg.to_radians().sin());
        // the middle of the -X side, and a texel 28 cm short of the ray's hit
        let at = Vec3::new(x - 0.5 * c, -0.5 * s, 50.0);
        let point = at + Vec3::new(-s, c, 0.0) * (0.28 / s);
        let ray = (Vec3::new(0.0, at.y, 50.0), Vec3::X);
        // a quad facing the camera half a metre in front of the depth, across
        // the texel's ray from the eye to the depth, beside the click's ray
        let qx = point.x - 0.5;
        let texel_y = ray.0.y + (point.y - ray.0.y) * qx / point.x;
        let (y0, y1) = ((ray.0.y + texel_y) / 2.0, texel_y + 0.2);
        let local = |w: Vec3| (rot.inverse() * (w - pos)).to_array();
        let quad = [
            local(Vec3::new(qx, y0, 49.5)),
            local(Vec3::new(qx, y1, 49.5)),
            local(Vec3::new(qx, y1, 50.5)),
            local(Vec3::new(qx, y0, 50.5)),
        ];
        let key = scene.gpu[front].geom.expect("geometry");
        let GeomState::Ready(geometry) = &mut scene.geoms.get_mut(&key).expect("geometry").state else {
            panic!("ready geometry");
        };
        let side = Arc::get_mut(geometry).expect("unshared test geometry").pick_faces[0]
            .as_ref()
            .expect("side");
        let first = u16::try_from(side.positions.len()).expect("few vertices");
        let positions: Vec<[f32; 3]> = side.positions.iter().copied().chain(quad).collect();
        let indices: Vec<u16> = side.indices.iter().copied().chain([0, 2, 1, 0, 3, 2].map(|i| first + i)).collect();
        let uvs = vec![[0.0; 2]; positions.len()];
        Arc::get_mut(geometry).expect("unshared test geometry").pick_faces[0] = Some(PickFace::new(positions, uvs, indices));
        assert_eq!(
            scene.left_selection_pick(&world, Some(ray), Some(point), true, false, 256.0),
            (Some(point), Some(front))
        );
        assert_eq!(
            scene.selection_pick(&world, Some(ray), Some(point), false, false, 256.0),
            (Some(point), Some(front))
        );
    }

    #[test]
    fn a_click_skips_what_is_not_drawn_and_measures_the_draw_distance_from_the_eye() {
        let (world, mut scene, front, back) = indexed_scene_with_two_objects();
        for (idx, x, radius) in [(front, 3.0, 0.75f32.sqrt()), (back, 7.0, 5.5)] {
            scene.gpu[idx].center = Vec3::new(x, 0.0, 50.0);
            scene.gpu[idx].radius = radius;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let behind = Vec3::new(6.5, 0.0, 50.0);
        let pick = |scene: &Scene, far: f32| {
            (
                scene.left_selection_pick(&world, Some(ray), Some(behind), true, false, far).1,
                scene.selection_pick(&world, Some(ray), Some(behind), false, false, far).1,
            )
        };
        // A hidden rendering type, or what the photo or RLVa leaves out, is
        // not drawn: the click goes to what is drawn behind it, within the
        // draw distance or beyond it.
        assert_eq!(pick(&scene, 256.0), (Some(front), Some(front)));
        let hides: [fn(&mut ObjGpu, bool); 3] = [|g, on| g.hidden = on, |g, on| g.unseen = on, |g, on| g.rlva_hidden = on];
        for (n, hide) in hides.iter().enumerate() {
            hide(&mut scene.gpu[front], true);
            for far in [2.4, 256.0] {
                assert_eq!(pick(&scene, far), (Some(back), Some(back)), "flag {n}, far {far}");
            }
            // with only the sky behind (no depth) as well, as the Legacy
            // Viewer's ray skips it with or without a surface behind
            assert_eq!(
                (
                    scene.left_selection_pick(&world, Some(ray), None, true, false, 256.0).1,
                    scene.selection_pick(&world, Some(ray), None, false, false, 256.0).1,
                ),
                (Some(back), Some(back)),
                "flag {n}, no depth"
            );
            // the photo camera's probe still meets it, at the front cube
            let probe = scene.photo_probe(&world, ray, 256.0);
            assert!(probe.is_some_and(|p| p.x < 3.0), "flag {n}, probe {probe:?}");
            hide(&mut scene.gpu[front], false);
        }
        // The front cube's bounds start at 2.134 m from the ray's origin on
        // the near plane, 2.234 m from the eye 10 cm behind it: cull.wgsl
        // measures from the eye, and does not draw it at 2.2 m.
        assert_eq!(pick(&scene, 2.2), (Some(front), Some(front)));
        scene.last_cull = Some(super::super::CullView::new(Mat4::IDENTITY, Vec3::new(-0.1, 0.0, 50.0), 1080.0, 1.0));
        assert_eq!(pick(&scene, 2.2), (Some(back), Some(back)));
    }

    #[test]
    fn a_click_takes_the_draw_distance_as_the_gpu_does_and_a_probe_its_length() {
        let (world, mut scene, front, back) = indexed_scene_with_two_objects();
        for (idx, x, radius) in [(front, 3.0, 0.75f32.sqrt()), (back, 7.0, 5.5)] {
            scene.gpu[idx].center = Vec3::new(x, 0.0, 50.0);
            scene.gpu[idx].radius = radius;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        // The front cube's bounds start at 2.134 m: at 2.1 m the GPU does
        // not draw it (cull.wgsl), and a click goes to the cube behind.
        let behind = Vec3::new(6.5, 0.0, 50.0);
        assert_eq!(
            scene.selection_pick(&world, Some(ray), Some(behind), false, false, 2.1),
            (Some(behind), Some(back))
        );
        // The photo camera's collision probe (no depth) meets the front
        // cube within its length, even with its kept bounds left behind
        // where it was: the probe is bounded by its length alone.
        scene.gpu[front].center = Vec3::new(5.0, 0.0, 50.0);
        scene.pick.set(front, super::super::hover::PickEntry::of(&scene.gpu[front]));
        assert_eq!(
            scene.selection_pick(&world, Some(ray), None, true, false, 2.6),
            (Some(Vec3::new(2.5, 0.0, 50.0)), Some(front))
        );
        assert_eq!(scene.selection_pick(&world, Some(ray), None, true, false, 2.4), (None, None));
    }

    /// `scene_with_two_objects` with both objects in the pick index, as
    /// the sync puts them (no bounds yet: candidates of every search),
    /// for the searches of a click (`action_point`, `interaction_at_ray`).
    pub(crate) fn indexed_scene_with_two_objects() -> (World, Scene, usize, usize) {
        let (world, mut scene, front, back) = scene_with_two_objects();
        for idx in [front, back] {
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        (world, scene, front, back)
    }

    /// Runs `walk` on what `setup` builds, on a thread of its own, and fails
    /// when the walk has not returned within 10 s (it takes milliseconds):
    /// a walk that no longer ends (#5021) fails by name instead of holding
    /// the test run until it is killed. The clock starts once `setup` is
    /// done. A walk that ends is waited for until its thread has dropped what
    /// `setup` built, and a panic there fails the test; a spinning thread is
    /// left behind, and the test process ends it.
    #[track_caller]
    pub(crate) fn walk_ends<S, T: Send + 'static>(
        setup: impl FnOnce() -> S + Send + 'static,
        walk: impl FnOnce(&mut S) -> T + Send + 'static,
    ) -> T {
        use std::sync::mpsc::{RecvTimeoutError, channel};
        const LIMIT: std::time::Duration = std::time::Duration::from_secs(10);
        let (ready, set_up) = channel();
        let (done, ended) = channel();
        let thread = std::thread::spawn(move || {
            let mut state = setup();
            let _ = ready.send(());
            let _ = done.send(walk(&mut state));
        });
        // a panic in `setup` or `walk` drops its sender: report it as is
        let rethrow = |thread: std::thread::JoinHandle<()>| -> ! {
            match thread.join() {
                Err(panic) => std::panic::resume_unwind(panic),
                Ok(()) => unreachable!("the thread sent its result"),
            }
        };
        if set_up.recv().is_err() {
            rethrow(thread);
        }
        match ended.recv_timeout(LIMIT) {
            Ok(out) => match thread.join() {
                Ok(()) => out,
                Err(panic) => std::panic::resume_unwind(panic),
            },
            Err(RecvTimeoutError::Timeout) => panic!("the walk did not end within {LIMIT:?}"),
            Err(RecvTimeoutError::Disconnected) => rethrow(thread),
        }
    }

    pub(crate) fn scene_with_two_objects() -> (World, Scene, usize, usize) {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        for ev in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
            world.apply(ev);
        }
        let front = world.objects.index_of_uuid(&crate::demo::action_id(970)).unwrap();
        let back = world.objects.index_of_uuid(&crate::demo::action_id(971)).unwrap();
        for (idx, x) in [(front, 3.0), (back, 7.0)] {
            let o = world.objects.get_mut(idx).unwrap();
            o.position = Vec3::new(x, 0.0, 50.0);
            o.rotation = Quat::IDENTITY;
            o.scale = Vec3::ONE;
        }
        let mut scene = Scene::new(std::path::PathBuf::new(), lib);
        scene.gpu.resize_with(front.max(back) + 1, Default::default);
        let key = GeomKey::Prim { hash: 0, lod: 0 };
        scene.geoms.insert(
            key,
            GeomEntry {
                refs: 2,
                zero_since: 0,
                state: GeomState::Ready(Arc::new(GpuGeom {
                    faces: vec![Some(aurora_render::MeshAlloc {
                        vertex_offset: 0,
                        vertex_count: 4,
                        index_offset: 0,
                        index_count: 6,
                    })],
                    min: -Vec3::splat(0.5),
                    max: Vec3::splat(0.5),
                    joint_bounds: Vec::new(),
                    pick_faces: vec![Some(PickFace::new(
                        vec![[-0.5, -0.5, -0.5], [-0.5, 0.5, -0.5], [-0.5, 0.5, 0.5], [-0.5, -0.5, 0.5]],
                        vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                        vec![0, 2, 1, 0, 3, 2],
                    ))],
                })),
            },
        );
        let face = FaceDraw {
            te_index: 0,
            record: 0,
            cmd: DrawCmd {
                index_count: 6,
                first_index: 0,
                base_vertex: 0,
                record: 0,
                bounds: [0.0; 4],
            },
            base_slot: 0,
            tex_id: Uuid::nil(),
            aux_tex: [Uuid::nil(); 3],
            bump_height_source: Uuid::nil(),
            te_alpha: 1.0,
            pbr_alpha: None,
            waiting_pbr: false,
            legacy_alpha: None,
            legacy_glare: false,
            two_sided: false,
            repeats: 1.0,
            glow: false,
            shines: false,
            pass: super::Pass::Opaque,
            glow_pool: false,
            rez_glow: false,
            system: None,
            layer: None,
            first_person_hidden: false,
        };
        for idx in [front, back] {
            scene.gpu[idx].geom = Some(key);
            scene.gpu[idx].faces.push(face);
        }
        (world, scene, front, back)
    }

    #[test]
    fn cannonball_checks_the_body_footprint_above_water_and_platform_support() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        for (idx, position) in [(front, Vec3::new(0.0, 0.0, 22.0)), (back, Vec3::new(10.0, 0.0, 22.0))] {
            let object = world.objects.get_mut(idx).unwrap();
            object.position = position;
            object.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
            object.update_flags = 0;
            scene.gpu[idx].center = position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let mut frame = crate::movement::Frame {
            position: Vec3::new(0.0, 0.0, 26.0),
            velocity: Vec3::ZERO,
            height: 1.7,
            water: Some(20.0),
            water_contact: None,
            ground: Some(16.0),
            flying: true,
            can_fly: true,
            fly_locked: false,
            seated: false,
            suspended: false,
            locked: false,
            bridge_ready: true,
            running: false,
            obstacle: false,
            landing: None,
            on_ground: false,
            jumping: false,
        };
        assert!(!scene.cannonball_clear(&world, &frame), "solid pontoon below flight");
        frame.position.x = 0.65;
        assert!(
            !scene.cannonball_clear(&world, &frame),
            "body overlaps the deck edge despite a clear centre ray"
        );
        frame.position.x = 1.0;
        assert!(scene.cannonball_clear(&world, &frame), "open water beside the deck");
        frame.position = Vec3::new(0.0, 0.0, 23.35);
        assert!(
            scene.movement_support(&world, frame.position, frame.height),
            "support independent of native Falling"
        );
        assert!(
            !scene.movement_support(&world, frame.position + Vec3::Z, frame.height),
            "hovering above a deck is not contact"
        );
        world.objects.get_mut(front).unwrap().update_flags = crate::build::edits::FLAGS_PHANTOM;
        assert!(scene.cannonball_clear(&world, &frame));
        assert!(!scene.movement_support(&world, frame.position, frame.height));
        let object = world.objects.get_mut(front).unwrap();
        object.update_flags = 0;
        object.position.z = 18.0;
        scene.gpu[front].center = object.position;
        scene.pick.set(front, super::super::hover::PickEntry::of(&scene.gpu[front]));
        assert!(scene.cannonball_clear(&world, &frame), "a submerged floor must not prevent entry");
    }

    #[test]
    fn predicted_water_jump_rejects_a_solid_wall_but_ignores_phantoms() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        for idx in [front, back] {
            let object = world.objects.get_mut(idx).unwrap();
            object.update_flags = 0;
            object.scale = Vec3::new(1.0, 6.0, 12.0);
            scene.gpu[idx].center = object.position;
            scene.gpu[idx].radius = 8.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let frame = crate::movement::Frame {
            position: Vec3::new(0.0, 0.0, 50.0),
            velocity: Vec3::new(4.0, 0.0, 4.5),
            height: 1.8,
            water: Some(46.0),
            water_contact: None,
            ground: Some(40.0),
            flying: false,
            can_fly: true,
            fly_locked: false,
            seated: false,
            suspended: false,
            locked: false,
            bridge_ready: true,
            running: false,
            obstacle: false,
            landing: None,
            on_ground: true,
            jumping: true,
        };
        let horizontal = frame.velocity.with_z(0.0);
        let landing = crate::movement::water_jump::predict(&frame, horizontal, |_| Some(40.0)).expect("deep water");
        assert!(!scene.water_jump_clear(&world, &frame, horizontal, landing));
        for idx in [front, back] {
            world.objects.get_mut(idx).unwrap().update_flags = crate::build::edits::FLAGS_PHANTOM;
        }
        assert!(scene.water_jump_clear(&world, &frame, horizontal, landing));
    }

    #[test]
    fn local_mesh_geometry_uses_an_overlay_and_preserves_server_shape() {
        let (mut world, _, front, _) = scene_with_two_objects();
        let object = world.objects.get_mut(front).expect("object");
        let original = object.volume;
        let original_scale = object.scale;
        let asset = Uuid::new_v4();
        let mut volume = original;
        volume.sculpt = Some(aurora_prim::params::SculptParams {
            texture: asset,
            sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
        });
        object.render.local_volume = Some(Box::new(volume));
        object.render.local_scale = Some(Vec3::splat(2.0));
        assert_eq!(Scene::object_geom_key(object, 3), Some(GeomKey::Mesh { id: asset, lod: 3, alt: 0 }));
        assert_eq!(object.volume, original);
        assert_eq!(object.scale, original_scale);
        assert_eq!(object.visual_scale(), Vec3::splat(2.0));
        object.render.local_volume = None;
        object.render.local_scale = None;
        assert!(matches!(Scene::object_geom_key(object, 3), Some(GeomKey::Prim { .. })));
        assert_eq!(object.visual_scale(), original_scale);
    }

    #[test]
    fn color_pipette_samples_the_nearest_face_tint_without_lighting_or_modify_rights() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        for (idx, rgb) in [(front, [0.1, 0.2, 0.3]), (back, [0.4, 0.5, 0.6])] {
            let o = world.objects.get_mut(idx).unwrap();
            o.update_flags = 0;
            let te = Arc::make_mut(o.te.as_mut().unwrap());
            te.faces[0].color = [rgb[0], rgb[1], rgb[2], 1.0];
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        assert_eq!(
            scene.color_at_ray(&world, ray, false, 100.0),
            Some((world.objects.get(front).unwrap().full_id, [0.1, 0.2, 0.3]))
        );
        scene.gpu[front].rigged = true;
        assert_eq!(
            scene.color_at_ray(&world, ray, false, 100.0),
            Some((world.objects.get(back).unwrap().full_id, [0.4, 0.5, 0.6]))
        );
        assert_eq!(scene.color_at_ray(&world, ray, false, 6.0), None);
        assert_eq!(scene.color_at_ray(&world, (ray.0 + Vec3::Y * 2.0, ray.1), false, 100.0), None);
        assert_eq!(scene.color_at_ray(&world, ray, true, 100.0), None);
        scene.gpu[front].rigged = false;
        scene.gpu[front].hud = true;
        scene.gpu[front].owner_avatar = world.objects.index_of_uuid(&world.agent_id);
        assert_eq!(
            scene.color_at_ray(&world, ray, true, 100.0),
            Some((world.objects.get(front).unwrap().full_id, [0.1, 0.2, 0.3]))
        );
    }

    #[test]
    fn reflection_probes_do_not_intercept_actions_or_hover() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let back_point = Vec3::new(6.5, 0.0, 50.0);
        world.objects.get_mut(back).unwrap().click_action = crate::interaction::code::TOUCH;
        world.objects.get_mut(back).unwrap().update_flags = 1 << 7;
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        // Ordinary transparent surfaces still stop clicks, even without an action.
        scene.gpu[front].faces[0].te_alpha = 0.4;
        let point = scene.action_point(&world, Some(ray), Some(back_point), false, 100.0).unwrap();
        assert_eq!(point, front_point);
        assert_eq!(scene.interaction_at_ray(&world, point, ray, true), Some(front));

        for flags in [0, 1, 1 | 4] {
            world.objects.get_mut(front).unwrap().extra.reflection_probe = Some(aurora_prim::extra::ReflectionProbeParams {
                flags,
                ..crate::build::edits::PROBE_DEFAULT
            });
            // Both non-actionable and scripted probes must let the click through.
            for action in [crate::interaction::code::TOUCH, crate::interaction::code::IGNORE] {
                for scripted in [false, true] {
                    let probe = world.objects.get_mut(front).unwrap();
                    probe.click_action = action;
                    probe.update_flags = if scripted { 1 << 7 } else { 0 };
                    for alpha in [0.0, 0.4] {
                        scene.gpu[front].faces[0].te_alpha = alpha;
                        scene.pick.changed(front);
                        let point = scene.action_point(&world, Some(ray), Some(back_point), false, 100.0).unwrap();
                        assert_eq!(
                            point, back_point,
                            "probe flags={flags}, action={action}, scripted={scripted}, alpha={alpha}"
                        );
                        assert_eq!(scene.interaction_at_ray(&world, point, ray, true), Some(back));
                        assert_eq!(
                            crate::interaction::target(&world, back, &HashMap::new()).unwrap().action,
                            crate::interaction::Action::Touch
                        );
                        assert_eq!(
                            scene.hover_pick(&world, Some(ray), Some(back_point), 100.0),
                            (Some(back_point), Some(back))
                        );
                        assert_eq!(
                            scene.interaction_point(&world, Some(ray), Some(back_point), false, 100.0),
                            Some(back_point)
                        );
                        assert_eq!(scene.blend_hit(&world, ray, Some(back_point), 100.0, None), None);
                        assert_eq!(
                            scene.point_behind_ignored(&world, ray, 100.0, Instant::now(), None, Some(back_point)),
                            Some(back_point)
                        );
                        assert_eq!(
                            scene.point_behind_rigged(&world, ray, 0.0, 100.0, f32::INFINITY, None, None),
                            Some(back_point)
                        );
                        // Foreground depth still occludes the scripted cube.
                        let occluder = Vec3::new(1.0, 0.0, 50.0);
                        assert_eq!(scene.action_point(&world, Some(ray), Some(occluder), false, 100.0), Some(occluder));
                        assert_eq!(scene.interaction_at_ray(&world, front_point, ray, true), None);
                    }
                }
            }
        }
        // Removing the probe parameters restores an ordinary Blend surface.
        let object = world.objects.get_mut(front).unwrap();
        object.extra.reflection_probe = None;
        object.click_action = crate::interaction::code::TOUCH;
        scene.pick.changed(front);
        assert_eq!(
            scene.hover_pick(&world, Some(ray), Some(back_point), 100.0),
            (Some(front_point), Some(front))
        );
    }

    #[test]
    fn reflection_probe_selection_toggle_passes_through_invisible_probes_for_menu_edit_and_wheel() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        world.agent.position = ray.0;
        let probe = world.objects.get_mut(front).unwrap();
        probe.extra.reflection_probe = Some(crate::build::edits::PROBE_DEFAULT);
        for face in &mut Arc::make_mut(probe.te.as_mut().unwrap()).faces {
            face.color[3] = 0.0;
        }
        scene.gpu[front].faces.clear();
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let back_point = Vec3::new(6.5, 0.0, 50.0);
        for enabled in [false, true, false] {
            let expected = if enabled { (front_point, front) } else { (back_point, back) };
            for build in [false, true] {
                for depth in [Some(back_point), None] {
                    assert_eq!(
                        scene.selection_pick(&world, Some(ray), depth, build, enabled, 100.0),
                        (Some(expected.0), Some(expected.1))
                    );
                }
                // An actual foreground surface still occludes the probe.
                let occluder = Vec3::new(1.0, 0.0, 50.0);
                assert_eq!(
                    scene.selection_pick(&world, Some(ray), Some(occluder), build, enabled, 100.0),
                    (Some(occluder), None)
                );
            }
            assert_eq!(
                scene.edit_ray_hits(&world, ray, false, enabled, LIMIT),
                if enabled { vec![front, back] } else { vec![back] }
            );
        }
        // A visible probe cannot reappear through the depth-only fallback.
        let face = scene.gpu[back].faces[0];
        scene.gpu[front].faces.push(face);
        assert_eq!(scene.selection_pick(&world, None, Some(front_point), true, false, 100.0).1, None);
        assert_eq!(
            scene.selection_pick(&world, None, Some(front_point), true, true, 100.0).1,
            Some(front)
        );
    }

    #[test]
    fn edit_stack_reaches_occluded_and_ignored_prims_and_uses_triangles() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        world.agent.position = Vec3::new(0.0, 0.0, 50.0);
        for idx in [front, back] {
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let ray = (world.agent.position, Vec3::X);
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::IGNORE;
        assert_eq!(scene.edit_ray_hits(&world, ray, false, false, LIMIT), [front, back]);
        // Bounds still cover this corner, but the only remaining triangle does not.
        let key = scene.gpu[front].geom.unwrap();
        let GeomState::Ready(geom) = &mut scene.geoms.get_mut(&key).unwrap().state else {
            panic!("ready geometry")
        };
        Arc::get_mut(geom).unwrap().pick_faces[0].as_mut().unwrap().indices = vec![0, 2, 1];
        let ray = (Vec3::new(0.0, -0.4, 50.4), Vec3::X);
        assert!(scene.edit_ray_hits(&world, ray, false, false, LIMIT).is_empty());
        assert!(
            scene
                .edit_ray_hits(&world, (Vec3::new(0.0, 2.0, 50.0), Vec3::X), false, false, LIMIT)
                .is_empty()
        );
    }

    #[test]
    fn edit_stack_respects_select_distance_and_keeps_hud_space_separate() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        world.agent.position = ray.0;
        for idx in [front, back] {
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        world.objects.get_mut(back).unwrap().position.x = 200.0;
        assert_eq!(scene.edit_ray_hits(&world, ray, false, false, LIMIT), [front]);
        // LimitSelectDistance off: the far prim stays on the stack
        assert_eq!(scene.edit_ray_hits(&world, ray, false, false, None), [front, back]);
        world.objects.get_mut(back).unwrap().position.x = 7.0;
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        scene.gpu[front].hud = true;
        scene.gpu[front].owner_avatar = Some(own);
        assert_eq!(scene.edit_ray_hits(&world, ray, false, false, LIMIT), [back]);
        assert_eq!(scene.edit_ray_hits(&world, ray, true, false, LIMIT), [front]);
        scene.gpu[front].owner_avatar = Some(back);
        assert!(scene.edit_ray_hits(&world, ray, true, false, LIMIT).is_empty());
    }

    #[test]
    fn hud_back_faces_do_not_block_visible_buttons_unless_material_is_double_sided() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let parent = world.objects.get(own).unwrap().key.local_id;
        // (within 3.5 m of the HUD point: a HUD root is drawn no further,
        // scene/draw_limits.rs)
        for (idx, x) in [(front, 1.0), (back, 3.0)] {
            let o = world.objects.get_mut(idx).unwrap();
            o.parent_id = parent;
            o.state = 31u8.rotate_left(4);
            o.position = Vec3::new(x, 0.0, 0.0);
            let g = &mut scene.gpu[idx];
            g.hud = true;
            g.owner_avatar = Some(own);
            g.center = o.position;
            g.radius = 1.0;
        }
        world.objects.get_mut(front).unwrap().rotation = Quat::from_rotation_z(std::f32::consts::PI);
        scene.index_objects();
        scene.build_huds(&world, [1280, 720], true, |_| None);
        let cursor = (640.0, 360.0);
        for hidden in [false, true] {
            assert_eq!(scene.hud_pick(&world, cursor, hidden).unwrap().0, back);
        }
        assert_eq!(scene.hud_edit_pick(&world, cursor).unwrap().0, back);
        assert_eq!(scene.hud_move_pick(&world, cursor), Some(back));
        assert!(
            scene
                .touch_surface(&world, front, scene.lists.hud_view.unwrap().ray(cursor.0, cursor.1))
                .is_none()
        );

        let mat = Uuid::from_u128(42);
        world.objects.get_mut(front).unwrap().extra.render_materials = vec![(0, mat)];
        scene.materials.insert(
            mat,
            aurora_assets::PbrMaterial {
                double_sided: true,
                ..Default::default()
            },
        );
        assert_eq!(scene.hud_pick(&world, cursor, true).unwrap().0, front);
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::IGNORE;
        assert_eq!(scene.hud_move_pick(&world, cursor), Some(front));
        let key = world.objects.get(front).unwrap().key;
        world.gltf_overrides.insert(
            key,
            vec![(
                0,
                aurora_assets::material::PbrOverride {
                    double_sided: Some(false),
                    ..Default::default()
                },
            )]
            .into(),
        );
        assert_eq!(scene.hud_pick(&world, cursor, true).unwrap().0, back);
        assert_eq!(scene.hud_move_pick(&world, cursor), Some(back));
        world.gltf_overrides.insert(
            key,
            vec![(
                0,
                aurora_assets::material::PbrOverride {
                    double_sided: Some(true),
                    ..Default::default()
                },
            )]
            .into(),
        );
        scene.materials.insert(mat, aurora_assets::PbrMaterial::default());
        assert_eq!(scene.hud_move_pick(&world, cursor), Some(front));
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::NONE;
        assert_eq!(scene.hud_pick(&world, cursor, true).unwrap().0, front);
        world.objects.get_mut(front).unwrap().render.blinn_phong_faces = u64::MAX;
        assert_eq!(scene.hud_pick(&world, cursor, true).unwrap().0, back);
        world.objects.get_mut(front).unwrap().render.blinn_phong_faces = 0;
        assert_eq!(scene.hud_pick(&world, cursor, true).unwrap().0, front);
    }

    /// LLToolDragAndDrop::dragOrDrop3D's pick on our HUDs: what is seen, and
    /// the invisible faces of a prim with the special hover cursor.
    #[test]
    fn inventory_drops_pick_the_hud_seen_under_the_pointer() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let parent = world.objects.get(own).unwrap().key.local_id;
        for (idx, x) in [(front, 1.0), (back, 3.0)] {
            let o = world.objects.get_mut(idx).unwrap();
            o.parent_id = parent;
            o.state = 31u8.rotate_left(4);
            o.position = Vec3::new(x, 0.0, 0.0);
            o.click_action = crate::interaction::code::NONE;
            o.update_flags = 0;
            let g = &mut scene.gpu[idx];
            g.hud = true;
            g.owner_avatar = Some(own);
            g.center = o.position;
            g.radius = 1.0;
        }
        scene.index_objects();
        scene.build_huds(&world, [1280, 720], true, |_| None);
        let cursor = (640.0, 360.0);
        let target = |world: &World, scene: &Scene| scene.hud_drop_pick(world, cursor).map(|(idx, _)| idx);
        let (idx, point) = scene.hud_drop_pick(&world, cursor).unwrap();
        assert_eq!(idx, front);
        assert!((point - Vec3::new(0.5, 0.0, 0.0)).length() < 1e-5);
        // The click action does not let the drop go behind.
        for action in [crate::interaction::code::IGNORE, crate::interaction::code::DISABLED] {
            world.objects.get_mut(front).unwrap().click_action = action;
            assert_eq!(target(&world, &scene), Some(front), "click action {action}");
        }
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::NONE;

        // Holes of the texture let the drop through, an opaque material has none.
        let texture = Uuid::from_u128(8888);
        let texels = |scene: &mut Scene, alpha: u8| {
            let mask = super::super::textures::PickMask::from_rgba(1, 1, &[255, 255, 255, alpha]).unwrap();
            scene.textures.pick_masks.insert(texture, mask);
        };
        scene.gpu[front].faces[0].tex_id = texture;
        scene.gpu[front].faces[0].pass = Pass::Blend;
        texels(&mut scene, 0);
        assert_eq!(target(&world, &scene), Some(back));
        scene.gpu[front].faces[0].pbr_alpha = Some(0);
        assert_eq!(target(&world, &scene), Some(front));
        scene.gpu[front].faces[0].pbr_alpha = None;
        texels(&mut scene, 255);
        assert_eq!(target(&world, &scene), Some(front));

        // A face at alpha 0, kept in the draw records or not.
        let set_alpha = |world: &mut World, scene: &mut Scene, alpha: f32| {
            Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].color[3] = alpha;
            let draw = &mut scene.gpu[front].faces[0];
            draw.te_alpha = alpha;
            draw.pass = if alpha < 0.004 { Pass::Hidden } else { Pass::Blend };
        };
        set_alpha(&mut world, &mut scene, 1.0 / 255.0);
        assert_eq!(target(&world, &scene), Some(front), "1/255 is not alpha 0");
        set_alpha(&mut world, &mut scene, 0.0);
        let drawn = scene.gpu[front].faces.clone();
        Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].texture = texture;
        for faces in [drawn, Vec::new()] {
            scene.gpu[front].faces = faces;
            for (action, flags, expected) in [
                (crate::interaction::code::NONE, 0, back),
                (crate::interaction::code::SIT, 0, front),
                (crate::interaction::code::NONE, crate::ui::context::flags::HANDLE_TOUCH, front),
            ] {
                let o = world.objects.get_mut(front).unwrap();
                o.click_action = action;
                o.update_flags = flags;
                assert_eq!(target(&world, &scene), Some(expected), "invisible, {action}/{flags:#x}");
            }
            // The button's transparent texture is a hole too.
            texels(&mut scene, 0);
            assert_eq!(target(&world, &scene), Some(back));
            texels(&mut scene, 255);
        }
        let te = Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap());
        te.faces[0].texture = aurora_prim::te::TRANSPARENT_TEXTURE;
        assert_eq!(target(&world, &scene), Some(back), "the transparent texture");
        // Highlight transparent: every face counts.
        scene.debug_alpha = Some(false);
        assert_eq!(target(&world, &scene), Some(front));
        scene.debug_alpha = None;

        // Another resident's HUD, and ours while they are hidden.
        scene.gpu[back].owner_avatar = None;
        scene.build_huds(&world, [1280, 720], true, |_| None);
        assert_eq!(target(&world, &scene), None);
        scene.gpu[back].owner_avatar = Some(own);
        scene.build_huds(&world, [1280, 720], false, |_| None);
        assert_eq!(target(&world, &scene), None);
    }

    /// Ordinary HUD hover (no media focus) and HUD presses pick the same
    /// target. An invisible button takes both, even when only its root has
    /// the touch script, as LLToolPie::handleMouseDown's transparent pick
    /// does (a face HUD's close and minimise buttons). A plain media panel
    /// at exactly alpha 0 lets the object behind it take both, a face at
    /// 1/255 keeps both, and a transparent media prim with a special hover
    /// cursor (LLViewerObject::specialHoverCursor) stays the target.
    #[test]
    fn hud_hover_and_press_share_the_transparent_panel_policy() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let parent = world.objects.get(own).unwrap().key.local_id;
        for (idx, x) in [(front, 1.0), (back, 3.0)] {
            let o = world.objects.get_mut(idx).unwrap();
            o.parent_id = parent;
            o.state = 31u8.rotate_left(4);
            o.position = Vec3::new(x, 0.0, 0.0);
            o.click_action = crate::interaction::code::NONE;
            o.update_flags = 0;
            let g = &mut scene.gpu[idx];
            g.hud = true;
            g.owner_avatar = Some(own);
            g.center = o.position;
            g.radius = 1.0;
        }
        scene.index_objects();
        scene.build_huds(&world, [1280, 720], true, |_| None);
        let cursor = (640.0, 360.0);
        let set_alpha = |world: &mut World, scene: &mut Scene, alpha: f32| {
            Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].color[3] = alpha;
            let draw = &mut scene.gpu[front].faces[0];
            draw.te_alpha = alpha;
            draw.pass = if alpha < 0.004 { Pass::Hidden } else { Pass::Blend };
        };
        let set_media = |world: &mut World, on: bool| {
            let face = &mut Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0];
            face.media_flags = if on { face.media_flags | 1 } else { face.media_flags & !1 };
        };
        let targets = |world: &World, scene: &mut Scene| {
            let press = scene.hud_click_pick(world, cursor).map(|(idx, _, _)| idx);
            let hover = scene.hover_hud(world, cursor);
            assert_eq!(hover, press, "hover and press disagree");
            press
        };

        // An invisible button with no script of its own (the touch script
        // is in the root) takes the press over the panel behind it.
        set_alpha(&mut world, &mut scene, 0.0);
        assert_eq!(targets(&world, &mut scene), Some(front), "invisible button");
        world.objects.get_mut(back).unwrap().update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        assert_eq!(targets(&world, &mut scene), Some(front), "invisible button over a scripted panel");
        world.objects.get_mut(back).unwrap().update_flags = 0;

        set_media(&mut world, true);
        assert_eq!(targets(&world, &mut scene), Some(back), "plain alpha-zero media panel");
        // Beacon and poser checks still see the panel itself.
        assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front);

        // A scripted button behind the invisible media panel takes hover and press.
        world.objects.get_mut(back).unwrap().update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        assert_eq!(targets(&world, &mut scene), Some(back), "scripted button behind");
        world.objects.get_mut(back).unwrap().update_flags = 0;

        // 1/255 is a valid nonzero alpha: the face stays the target.
        set_alpha(&mut world, &mut scene, 1.0 / 255.0);
        assert_eq!(targets(&world, &mut scene), Some(front), "alpha 1/255");

        // Special hover cursors keep a transparent front media face.
        set_alpha(&mut world, &mut scene, 0.0);
        for (click_action, flags) in [
            (crate::interaction::code::SIT, 0),
            (crate::interaction::code::NONE, crate::ui::context::flags::HANDLE_TOUCH),
            (crate::interaction::code::NONE, 1), // FLAGS_USE_PHYSICS
        ] {
            let o = world.objects.get_mut(front).unwrap();
            o.click_action = click_action;
            o.update_flags = flags;
            assert_eq!(targets(&world, &mut scene), Some(front), "special cursor {click_action}/{flags:#x}");
        }
    }

    #[test]
    fn the_menu_pick_reaches_ignore_huds_only_in_build() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let parent = world.objects.get(own).unwrap().key.local_id;
        for (idx, x) in [(front, 1.0), (back, 3.0)] {
            let o = world.objects.get_mut(idx).unwrap();
            o.parent_id = parent;
            o.state = 31u8.rotate_left(4);
            o.position = Vec3::new(x, 0.0, 0.0);
            o.click_action = crate::interaction::code::NONE;
            o.update_flags = 0;
            let g = &mut scene.gpu[idx];
            g.hud = true;
            g.owner_avatar = Some(own);
            g.center = o.position;
            g.radius = 1.0;
        }
        scene.index_objects();
        scene.build_huds(&world, [1280, 720], true, |_| None);
        let cursor = (640.0, 360.0);
        let menu = |world: &World, scene: &Scene, build_open: bool| scene.hud_menu_pick(world, cursor, build_open).map(|(idx, _, _)| idx);
        // Both plain prims: the menu takes the front one either way.
        assert_eq!(menu(&world, &scene, false), Some(front));
        assert_eq!(menu(&world, &scene, true), Some(front));
        // The front prim ignores clicks (#6417): with Build closed the menu
        // falls through to the prim behind it, with Build open the front
        // prim keeps the menu, and the Edit tool's pick is unchanged.
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::IGNORE;
        assert_eq!(menu(&world, &scene, false), Some(back));
        assert_eq!(menu(&world, &scene, true), Some(front));
        assert_eq!(scene.hud_edit_pick(&world, cursor).unwrap().0, front);
        // Both ignore: closed reaches the world behind (no HUD hit), open
        // still takes the front prim for editing.
        world.objects.get_mut(back).unwrap().click_action = crate::interaction::code::IGNORE;
        assert_eq!(menu(&world, &scene, false), None);
        assert_eq!(menu(&world, &scene, true), Some(front));
        // A plain front prim takes the menu again with Build closed.
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::NONE;
        assert_eq!(menu(&world, &scene, false), Some(front));
    }

    #[test]
    fn hud_left_clicks_ignore_alpha_while_move_picks_respect_texture_holes() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let parent = world.objects.get(own).unwrap().key.local_id;
        for (idx, x) in [(front, 1.0), (back, 3.0)] {
            let o = world.objects.get_mut(idx).unwrap();
            o.parent_id = parent;
            o.state = 31u8.rotate_left(4);
            o.position = Vec3::new(x, 0.0, 0.0);
            let g = &mut scene.gpu[idx];
            g.hud = true;
            g.owner_avatar = Some(own);
            g.center = o.position;
            g.radius = 1.0;
        }
        scene.index_objects();
        scene.build_huds(&world, [1280, 720], true, |_| None);
        let cursor = (640.0, 360.0);
        assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front);
        let texture = Uuid::from_u128(8888);
        scene.gpu[front].faces[0].tex_id = texture;
        scene.gpu[front].faces[0].pass = Pass::Blend;
        scene.textures.alpha_by_slot = vec![AlphaKind::Blend];
        scene
            .textures
            .pick_masks
            .insert(texture, super::super::textures::PickMask::from_rgba(2, 2, &[0; 16]).unwrap());
        for (pbr, legacy, texture_alpha) in [
            (None, None, AlphaKind::Blend),
            (Some(1), None, AlphaKind::Blend),
            (None, Some(legacy_mat::alpha_mode::BLEND), AlphaKind::Blend),
            (None, None, AlphaKind::Mask),
            (Some(2), None, AlphaKind::Blend),
            (None, Some(legacy_mat::alpha_mode::MASK), AlphaKind::Blend),
        ] {
            scene.textures.alpha_by_slot[0] = texture_alpha;
            for (alpha, texel_alpha) in [1.0, 0.5, 0.001, 0.0]
                .into_iter()
                .flat_map(|a| [0, 1, 32, 33, 127, 255].map(|t| (a, t)))
            {
                scene.textures.pick_masks.insert(
                    texture,
                    super::super::textures::PickMask::from_rgba(1, 1, &[255, 255, 255, texel_alpha]).unwrap(),
                );
                let draw = &mut scene.gpu[front].faces[0];
                draw.pbr_alpha = pbr;
                draw.legacy_alpha = legacy;
                draw.te_alpha = alpha;
                draw.pass = if alpha < 0.004 {
                    Pass::Hidden
                } else if pbr == Some(2) || legacy == Some(legacy_mat::alpha_mode::MASK) || texture_alpha == AlphaKind::Mask {
                    Pass::Mask
                } else {
                    Pass::Blend
                };
                Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].color[3] = alpha;
                let (idx, _, ray) = scene.hud_pick(&world, cursor, false).unwrap();
                assert_eq!(idx, front, "material {pbr:?}/{legacy:?}, alpha {alpha}, texel {texel_alpha}");
                let touch = scene.touch_surface(&world, idx, ray).unwrap();
                assert_eq!(scene.left_touch_surface(&world, idx, ray), Some(touch));
                assert_eq!(touch.face, 0);
                assert!(touch.st.abs_diff_eq(Vec3::new(0.5, 0.5, 0.0), 1e-5));
                assert_eq!(scene.hover_hud(&world, cursor), Some(front));
                let moved = if alpha >= 0.004 && texel_alpha > 32 { front } else { back };
                assert_eq!(scene.hud_move_pick(&world, cursor), Some(moved));
                assert_eq!(scene.hud_edit_pick(&world, cursor).unwrap().0, front);
            }
        }
        scene.gpu[front].faces[0].te_alpha = 1.0;
        scene.gpu[front].faces[0].pass = Pass::Blend;
        Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].color[3] = 1.0;
        scene.gpu[front].faces[0].legacy_alpha = None;
        scene.gpu[front].faces[0].pbr_alpha = None;
        scene.textures.alpha_by_slot[0] = AlphaKind::Blend;
        // Follow repeats/offsets in HUD space, rather than the raw mesh UV.
        let mut pixels = vec![255; 4 * 4 * 4];
        for y in 0..4 {
            for x in 2..4 {
                pixels[(y * 4 + x) * 4 + 3] = 0;
            }
        }
        scene
            .textures
            .pick_masks
            .insert(texture, super::super::textures::PickMask::from_rgba(4, 4, &pixels).unwrap());
        assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front);
        assert_eq!(scene.hud_move_pick(&world, cursor), Some(back));
        Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].offset_s = 0.5;
        assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front);
        assert_eq!(scene.hud_move_pick(&world, cursor), Some(front));
        Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].offset_s = 0.0;
        // Opaque materials display the texture without its alpha channel.
        scene.gpu[front].faces[0].pbr_alpha = Some(0);
        assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front);
        assert_eq!(scene.hud_move_pick(&world, cursor), Some(front));
        scene.gpu[front].faces[0].pbr_alpha = Some(2);
        assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front);
        assert_eq!(scene.hud_edit_pick(&world, cursor).unwrap().0, front);
        assert_eq!(scene.hud_move_pick(&world, cursor), Some(back));
        scene.gpu[front].faces[0].pbr_alpha = None;
        scene.textures.alpha_by_slot[0] = AlphaKind::Mask;
        assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front);
        assert_eq!(scene.hud_move_pick(&world, cursor), Some(back));
        scene.textures.alpha_by_slot[0] = AlphaKind::Blend;
        scene.gpu[front].faces[0].legacy_alpha = Some(legacy_mat::alpha_mode::MASK);
        assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front);
        assert_eq!(scene.hud_move_pick(&world, cursor), Some(back));
        scene.gpu[front].faces[0].legacy_alpha = None;
        scene.gpu[front].faces[0].pbr_alpha = Some(2);
        scene.build_huds(&world, [1280, 720], true, |_| None);
        assert!(scene.lists.hud_debug_blue.is_empty());
        // The overlay's displayed triangles become pickable, with no texture test.
        scene.debug_alpha = Some(false);
        scene.build_huds(&world, [1280, 720], true, |_| None);
        assert_eq!(scene.lists.hud_debug_red.len(), 1);
        assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front);
        scene.gpu[front].faces[0].pass = Pass::Mask;
        scene.build_huds(&world, [1280, 720], true, |_| None);
        assert_eq!(scene.lists.hud_debug_blue.len(), 1);
        assert!(scene.lists.hud_debug_red.is_empty());
        scene.debug_alpha = None;
        scene.build_huds(&world, [1280, 720], true, |_| None);
        assert!(scene.lists.hud_debug_blue.is_empty());
        // Faces that draw nothing still take ordinary clicks: a zero alpha,
        // or the library's transparent texture behind a Mask-classed slot.
        scene.gpu[front].faces[0].te_alpha = 0.0;
        scene.textures.pick_masks.remove(&texture);
        assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front);
        assert_eq!(scene.hud_move_pick(&world, cursor), Some(back));
        scene.gpu[front].faces[0].te_alpha = 1.0;
        scene.gpu[front].faces[0].pbr_alpha = None;
        scene.gpu[front].faces[0].pass = Pass::Hidden;
        scene.textures.alpha_by_slot[0] = AlphaKind::Mask;
        scene
            .textures
            .pick_masks
            .insert(texture, super::super::textures::PickMask::from_rgba(2, 2, &[0; 16]).unwrap());
        assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front);
        assert_eq!(scene.hover_hud(&world, cursor), Some(front));
        assert_eq!(scene.hud_move_pick(&world, cursor), Some(back));
        scene.textures.pick_masks.remove(&texture);

        // A Blend material can be drawn in the opaque pool when its texture
        // is opaque. The material mode still determines button interaction.
        scene.gpu[front].faces[0].te_alpha = 1.0;
        scene.gpu[front].faces[0].legacy_alpha = Some(legacy_mat::alpha_mode::BLEND);
        scene.gpu[front].faces[0].pbr_alpha = None;
        scene.gpu[front].faces[0].pass = Pass::Opaque;
        scene.textures.alpha_by_slot[0] = AlphaKind::Opaque;
        assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front);

        // Zero TE alpha omits all the draw records. Keep the CPU triangles
        // for ordinary clicks and hover, whatever the material mode.
        Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].color[3] = 0.0;
        scene.gpu[front].faces.clear();
        scene.build_huds(&world, [1280, 720], true, |_| None);
        let (_, _, ray) = scene.hud_pick(&world, cursor, false).unwrap();
        assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front);
        assert_eq!(scene.hover_hud(&world, cursor), Some(front));
        assert_eq!(scene.touch_surface(&world, front, ray).unwrap().face, 0);
        assert_eq!(scene.hud_move_pick(&world, cursor), Some(back));
        let legacy_material = Uuid::from_u128(8889);
        Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].material_id = legacy_material;
        for mode in [legacy_mat::alpha_mode::BLEND, legacy_mat::alpha_mode::MASK] {
            scene.legacy_mats.insert(
                legacy_material,
                legacy_mat::LegacyMaterial {
                    diffuse_alpha_mode: mode,
                    alpha_cutoff: 128,
                    ..Default::default()
                },
            );
            assert_eq!(
                scene.hud_pick(&world, cursor, false).unwrap().0,
                front,
                "omitted legacy face: {mode}"
            );
            assert_eq!(scene.hud_move_pick(&world, cursor), Some(back));
        }
        Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].material_id = Uuid::nil();
        let material = Uuid::from_u128(8890);
        let object = world.objects.get_mut(front).unwrap();
        object.extra.render_materials.push((0, material));
        let key = object.key;
        scene.materials.insert(material, aurora_assets::PbrMaterial::default());
        for mode in [
            aurora_assets::AlphaMode::Blend,
            aurora_assets::AlphaMode::Mask,
            aurora_assets::AlphaMode::Opaque,
        ] {
            world.gltf_overrides.insert(
                key,
                vec![(
                    0,
                    aurora_assets::material::PbrOverride {
                        alpha_mode: Some(mode),
                        ..Default::default()
                    },
                )]
                .into(),
            );
            assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front, "omitted face: {mode:?}");
            assert_eq!(scene.hover_hud(&world, cursor), Some(front));
            assert_eq!(scene.hud_move_pick(&world, cursor), Some(back));
        }
    }

    #[test]
    fn scaled_hud_pick_and_uvs_follow_the_visual_but_script_coordinates_stay_original() {
        let (mut world, mut scene, front, _) = scene_with_two_objects();
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let parent = world.objects.get(own).unwrap().key.local_id;
        let o = world.objects.get_mut(front).unwrap();
        o.parent_id = parent;
        o.state = 31u8.rotate_left(4);
        o.position = Vec3::new(3.0, 0.0, 0.0);
        o.te = None;
        let id = o.full_id;
        scene.gpu[front].hud = true;
        scene.gpu[front].owner_avatar = Some(own);
        let original_ray = (Vec3::new(0.0, 0.4, 0.2), Vec3::X);
        let original = scene.touch_surface(&world, front, original_ray).unwrap();
        let enlarged_ray = (Vec3::new(0.0, 0.8, 0.4), Vec3::X);
        assert!(scene.touch_surface(&world, front, enlarged_ray).is_none());
        world.hud_scales.set(id, 2.0);
        let enlarged = scene.touch_surface(&world, front, enlarged_ray).unwrap();
        assert!(enlarged.st.abs_diff_eq(original.st, 1e-5));
        assert!(enlarged.uv.abs_diff_eq(original.uv, 1e-5));
        assert!(enlarged.position.abs_diff_eq(original.position, 1e-5));
        world.hud_scales.set_offset(id, Vec3::new(0.0, 0.1, 0.2));
        let shifted = scene
            .touch_surface(&world, front, (enlarged_ray.0 + Vec3::new(0.0, 0.1, 0.2), Vec3::X))
            .unwrap();
        assert!(shifted.position.abs_diff_eq(original.position, 1e-5));
    }

    #[test]
    fn the_couple_partner_is_clicked_where_the_animation_editor_draws_them() {
        let (mut world, mut scene, front, _) = scene_with_two_objects();
        let id = world.objects.get(front).unwrap().full_id;
        scene.gpu[front].is_avatar = true;
        scene.gpu[front].center = Vec3::new(10.0, 10.0, 1.0);
        world.avatar_models.insert(id, Mat4::from_translation(Vec3::new(10.0, 10.0, 0.0)));
        assert_eq!(avatar_center(&world, front, &scene.gpu[front]), Vec3::new(10.0, 10.0, 1.0));
        world.couple_partner = Some(id);
        world.couple_place = (Vec3::new(0.0, 2.0, 0.0), 0.0);
        let at = avatar_center(&world, front, &scene.gpu[front]);
        assert!(at.abs_diff_eq(Vec3::new(10.0, 12.0, 1.0), 1e-4), "{at}");
    }

    #[test]
    fn resource_drops_target_the_nearest_transparent_face_without_changing_rez_picking() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let mut candidates = Vec::new();
        let texture = Uuid::from_u128(8888);
        scene.gpu[front].faces[0].tex_id = texture;
        scene.gpu[front].faces[0].pass = Pass::Blend;
        scene
            .textures
            .pick_masks
            .insert(texture, super::super::textures::PickMask::from_rgba(1, 1, &[0; 4]).unwrap());
        assert_eq!(scene.inventory_surface(&world, ray, 20.0, &mut candidates).unwrap().1, Some(back));
        assert_eq!(
            scene.resource_drop_face_at_ray(&world, ray, false, 20.0, &mut candidates),
            Some((front, 0))
        );
        scene.gpu[front].is_avatar = true;
        assert!(scene.resource_drop_face_at_ray(&world, ray, false, 20.0, &mut candidates).is_none());
        scene.gpu[front].is_avatar = false;
        // Fully hidden faces have no draw record, but retain pick geometry.
        Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].color[3] = 0.0;
        scene.gpu[front].faces.clear();
        assert_eq!(
            scene.resource_drop_face_at_ray(&world, ray, false, 20.0, &mut candidates),
            Some((front, 0))
        );
        assert_eq!(scene.inventory_surface(&world, ray, 20.0, &mut candidates).unwrap().1, Some(back));
        assert!(scene.resource_drop_face_at_ray(&world, ray, false, 2.0, &mut candidates).is_none());
        scene.gpu[front].rigged = true;
        assert_eq!(
            scene.resource_drop_face_at_ray(&world, ray, false, 20.0, &mut candidates),
            Some((back, 0))
        );
        scene.gpu[front].rigged = false;
        scene.gpu[front].hud = true;
        scene.gpu[front].owner_avatar = world.objects.index_of_uuid(&world.agent_id);
        assert_eq!(
            scene.resource_drop_face_at_ray(&world, ray, true, 20.0, &mut candidates),
            Some((front, 0))
        );
        let owner = scene.gpu[front].owner_avatar.take();
        assert!(scene.resource_drop_face_at_ray(&world, ray, true, 20.0, &mut candidates).is_none());
        scene.gpu[front].owner_avatar = owner;
        assert_eq!(
            scene.resource_drop_face_at_ray(&world, ray, false, 20.0, &mut candidates),
            Some((back, 0))
        );
        // A below-ground face cannot receive a drop through the terrain.
        scene.gpu[front].hud = false;
        let object = world.objects.get_mut(front).unwrap();
        object.position = Vec3::new(140.0, 130.0, 0.0);
        object.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        scene.gpu[front].center = object.position;
        scene.pick.set(front, super::super::hover::PickEntry::of(&scene.gpu[front]));
        let down = (Vec3::new(140.0, 130.0, 60.0), -Vec3::Z);
        assert!(
            scene
                .resource_drop_face_at_ray(&world, down, false, 100.0, &mut candidates)
                .is_none()
        );
    }

    #[test]
    fn inventory_placement_uses_triangles_and_excludes_texture_holes_rigged_and_hud_faces() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let mut candidates = Vec::new();
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::IGNORE;
        let hit = scene.inventory_surface(&world, ray, 20.0, &mut candidates).unwrap();
        assert_eq!(hit.1, Some(front));
        assert!((hit.0.x - 2.5).abs() < 1e-5);
        // Touch-only IGNORE rules must not affect inventory placement.
        scene.gpu[front].faces[0].pass = Pass::Blend;
        let texture = Uuid::from_u128(8888);
        scene.gpu[front].faces[0].tex_id = texture;
        scene
            .textures
            .pick_masks
            .insert(texture, super::super::textures::PickMask::from_rgba(2, 2, &[0; 16]).unwrap());
        assert_eq!(scene.inventory_surface(&world, ray, 20.0, &mut candidates).unwrap().1, Some(back));
        scene.gpu[front].faces[0].pass = Pass::Opaque;
        scene.textures.pick_masks.remove(&texture);
        scene.gpu[front].rigged = true;
        assert_eq!(scene.inventory_surface(&world, ray, 20.0, &mut candidates).unwrap().1, Some(back));
        scene.gpu[front].rigged = false;
        scene.gpu[front].hud = true;
        assert_eq!(scene.inventory_surface(&world, ray, 20.0, &mut candidates).unwrap().1, Some(back));
        assert!(scene.inventory_surface(&world, ray, 2.0, &mut candidates).is_none());
        let down = (Vec3::new(140.0, 130.0, 60.0), -Vec3::Z);
        let terrain = scene.inventory_surface(&world, down, 50.0, &mut candidates).unwrap();
        assert!(terrain.1.is_none());
        assert!((terrain.0.z - world.ground_height(terrain.0).unwrap()).abs() < 0.001);
    }

    #[test]
    fn creation_placement_ignores_invisible_surfaces_and_never_targets_flora_or_avatars() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let mut candidates = Vec::new();
        assert_eq!(scene.creation_surface(&world, ray, 20.0, &mut candidates).unwrap().1, Some(front));
        let pcode = world.objects.get(front).unwrap().pcode;
        for code in [
            aurora_prim::params::LL_PCODE_LEGACY_AVATAR,
            aurora_prim::params::LL_PCODE_LEGACY_TREE,
        ] {
            world.objects.get_mut(front).unwrap().pcode = code;
            assert_eq!(scene.creation_surface(&world, ray, 20.0, &mut candidates).unwrap().1, Some(back));
        }
        world.objects.get_mut(front).unwrap().pcode = pcode;
        scene.gpu[front].faces[0].pass = Pass::Hidden;
        assert_eq!(scene.creation_surface(&world, ray, 20.0, &mut candidates).unwrap().1, Some(back));
        assert!(scene.creation_surface(&world, ray, 2.0, &mut candidates).is_none());
        let down = (Vec3::new(140.0, 130.0, 60.0), -Vec3::Z);
        let (point, target) = scene.creation_surface(&world, down, 50.0, &mut candidates).unwrap();
        assert!(target.is_none());
        assert!((point.z - world.ground_height(point).unwrap()).abs() < 0.001);
    }

    #[test]
    fn inventory_alpha_uv_matches_planar_projection_and_pbr_overrides() {
        let (mut world, mut scene, front, _) = scene_with_two_objects();
        let ray = (Vec3::new(0.0, -0.15, 50.15), Vec3::X);
        let now = Instant::now();
        let model = Mat4::from_translation(world.objects.get(front).unwrap().position);
        let hit = scene.face_hit(&world, front, ray, now, true).unwrap();
        let uv = |world: &World, scene: &Scene| scene.inventory_uv(world, world.objects.get(front).unwrap(), &hit, model, ray, now);
        assert!((uv(&world, &scene) - Vec2::new(0.35, 0.65)).length() < 0.0001);
        Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].media_flags = 2;
        assert!((uv(&world, &scene) - Vec2::splat(0.8)).length() < 0.0001);
        let material = Uuid::from_u128(8890);
        let key = world.objects.get(front).unwrap().key;
        let o = world.objects.get_mut(front).unwrap();
        let tf = &mut Arc::make_mut(o.te.as_mut().unwrap()).faces[0];
        tf.media_flags = 0;
        tf.scale_s = 3.0;
        tf.offset_s = 0.2;
        o.extra.render_materials = vec![(0, material)];
        let mut m = aurora_assets::PbrMaterial::default();
        m.transforms[0] = aurora_assets::material::TextureTransform {
            scale: [2.0, 1.0],
            offset: [-0.6, 0.2],
            rotation: 0.0,
        };
        scene.materials.insert(material, m);
        assert!((uv(&world, &scene) - Vec2::new(0.1, 0.45)).length() < 0.0001);
        let mut ov = aurora_assets::material::PbrOverride::default();
        ov.transforms[0].offset = [0.2, 0.1];
        world.gltf_overrides.insert(key, vec![(0, ov)].into());
        assert!((uv(&world, &scene) - Vec2::new(0.9, 0.55)).length() < 0.0001);
        world.objects.get_mut(front).unwrap().render.blinn_phong_faces = u64::MAX;
        assert!((uv(&world, &scene) - Vec2::new(0.25, 0.65)).length() < 0.0001);
        world.objects.get_mut(front).unwrap().render.blinn_phong_faces = 0;
        assert!((uv(&world, &scene) - Vec2::new(0.9, 0.55)).length() < 0.0001);
    }

    #[test]
    #[ignore = "explicit placement performance comparison"]
    fn inventory_placement_profile() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let template = aurora_net::inventory::rez::RezInventory {
            handle: world.main_region.unwrap(),
            group: Uuid::nil(),
            item: Default::default(),
            ray_start: Vec3::ZERO,
            ray_end: Vec3::ZERO,
            target: Uuid::nil(),
            selected: false,
            remove: false,
            source_folder: Uuid::nil(),
            from_task: Uuid::nil(),
            notecard: None,
        };
        let updates: Vec<_> = (0..16_000)
            .map(|n| {
                let mut o = crate::demo::inventory_rez(&template);
                o.local_id = 20_000 + n;
                o.position = Vec3::new(3.0 + (n % 100) as f32, 10.0 + (n / 100) as f32, 50.0);
                o.text.clear();
                o
            })
            .collect();
        let ids: Vec<_> = updates.iter().map(|o| o.full_id).collect();
        world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle: template.handle,
            objects: updates,
        });
        scene
            .gpu
            .resize_with(world.objects.iter().map(|(i, _)| i).max().unwrap() + 1, Default::default);
        let faces = scene.gpu[front].faces.clone();
        let geom = scene.gpu[front].geom;
        for idx in ids.iter().filter_map(|id| world.objects.index_of_uuid(id)).chain([front, back]) {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.gpu[idx].geom = geom;
            scene.gpu[idx].faces.clone_from(&faces);
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let mut candidates = Vec::new();
        let expected = scene.inventory_surface_among(&world, ray, 200.0, None);
        assert_eq!(scene.inventory_surface(&world, ray, 200.0, &mut candidates), expected);
        let start = Instant::now();
        for _ in 0..100 {
            std::hint::black_box(scene.inventory_surface_among(&world, ray, 200.0, None));
        }
        let full = start.elapsed().as_secs_f64() * 10_000.0;
        let start = Instant::now();
        for _ in 0..100 {
            std::hint::black_box(scene.inventory_surface(&world, ray, 200.0, &mut candidates));
        }
        let indexed = start.elapsed().as_secs_f64() * 10_000.0;
        println!(
            "inventory placement: full={full:.1} us, indexed={indexed:.1} us, candidates={} / 16002",
            candidates.len()
        );
    }

    #[test]
    fn hud_picks_linked_surfaces_hides_others_and_never_uses_world_coordinates() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let avatar_id = world.objects.get(own).unwrap().key.local_id;
        for (idx, x) in [(front, 3.0), (back, 7.0)] {
            let o = world.objects.get_mut(idx).unwrap();
            o.parent_id = avatar_id;
            o.state = 31u8.rotate_left(4);
            o.position = Vec3::new(x, 0.0, 0.0);
            let g = &mut scene.gpu[idx];
            g.hud = true;
            g.owner_avatar = Some(own);
            g.center = o.position;
            g.radius = 1.0;
        }
        let front_id = world.objects.get(front).unwrap().key.local_id;
        let child = world.objects.get_mut(back).unwrap();
        child.parent_id = front_id;
        child.state = 0;
        child.position = Vec3::new(4.0, 0.0, 0.0);
        scene.index_objects();
        scene.build_huds(&world, [1280, 720], true, |_| None);
        let cursor = (640.0, 360.0);
        let (picked, p, ray) = scene.hud_pick(&world, cursor, true).unwrap();
        assert_eq!(picked, front);
        assert!((p - Vec3::new(2.5, 0.0, 0.0)).length() < 1e-5);
        let surface = scene.touch_surface(&world, front, ray).unwrap();
        assert_eq!(surface.face, 0);
        assert!((surface.st - Vec3::new(0.5, 0.5, 0.0)).length() < 1e-5);
        assert!((surface.position - p).length() < 1e-5);
        assert_eq!(scene.object_cursor_ray(front, cursor, None), Some(ray));
        // Ignore passes through the front HUD, Disabled still occludes.
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::IGNORE;
        assert_eq!(scene.hud_pick(&world, cursor, true).unwrap().0, back);
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::DISABLED;
        assert_eq!(scene.hud_pick(&world, cursor, true).unwrap().0, front);
        // Invisible touch panels take clicks and hover, whatever their
        // material, but quick movement passes through them.
        for f in &mut Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces {
            f.color[3] = 0.0;
        }
        assert_eq!(scene.hud_pick(&world, cursor, true).unwrap().0, front);
        assert_eq!(scene.hud_pick(&world, cursor, false).unwrap().0, front);
        assert_eq!(scene.hover_hud(&world, cursor), Some(front));
        assert_eq!(scene.hud_move_pick(&world, cursor), Some(back));
        scene.gpu[front].owner_avatar = None;
        scene.build_huds(&world, [1280, 720], true, |_| None);
        assert_eq!(scene.lists.hud_opaque.len(), 1);
        assert_eq!(scene.hud_pick(&world, cursor, true).unwrap().0, back);
        scene.build_huds(&world, [1280, 720], false, |_| None);
        assert!(scene.lists.hud_opaque.is_empty());
        assert!(scene.hud_pick(&world, cursor, true).is_none());
        assert!(scene.hud_move_pick(&world, cursor).is_none());
    }

    #[test]
    fn selection_reaches_transparent_surfaces_without_an_action_or_touch_handler() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        for idx in [front, back] {
            let o = world.objects.get_mut(idx).unwrap();
            o.click_action = crate::interaction::code::NONE;
            o.update_flags = 0;
            scene.gpu[idx].center = o.position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let depth = Vec3::new(6.5, 0.0, 50.0);
        assert!(crate::interaction::target(&world, front, &HashMap::new()).is_none());
        for (te_alpha, pbr_alpha, legacy_alpha, tex_alpha) in [
            (0.5, None, None, AlphaKind::Opaque),
            (1.0, Some(1), None, AlphaKind::Opaque),
            (1.0, Some(2), None, AlphaKind::Opaque),
            (1.0, None, Some(1), AlphaKind::Opaque),
            (1.0, None, None, AlphaKind::Blend),
        ] {
            scene.gpu[front].faces[0].te_alpha = te_alpha;
            scene.gpu[front].faces[0].pbr_alpha = pbr_alpha;
            scene.gpu[front].faces[0].legacy_alpha = legacy_alpha;
            scene.gpu[front].faces[0].pass = Pass::Blend;
            scene.textures.alpha_by_slot = vec![tex_alpha];
            for build in [false, true] {
                assert_eq!(
                    scene.selection_pick(&world, Some(ray), Some(depth), build, false, 100.0),
                    (Some(front_point), Some(front))
                );
                // No opaque depth (sky behind it) must still allow selection.
                assert_eq!(
                    scene.selection_pick(&world, Some(ray), None, build, false, 100.0),
                    (Some(front_point), Some(front))
                );
            }
            // Mask keeps its displayed cutout; Blend now stops left presses.
            let action = if pbr_alpha == Some(2) { depth } else { front_point };
            assert_eq!(scene.action_point(&world, Some(ray), Some(depth), false, 100.0), Some(action));
            assert_eq!(scene.interaction_point(&world, Some(ray), Some(depth), false, 100.0), Some(depth));
        }
        // Fully invisible TE faces are omitted from draw records altogether.
        scene.gpu[front].faces.clear();
        for f in &mut Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces {
            f.color[3] = 0.0;
        }
        scene.pick.set(front, super::super::hover::PickEntry::of(&scene.gpu[front]));
        for build in [false, true] {
            assert_eq!(
                scene.selection_pick(&world, Some(ray), Some(depth), build, false, 100.0),
                (Some(front_point), Some(front))
            );
        }
    }

    #[test]
    fn selection_obeys_depth_distance_and_ignore_but_disabled_remains_selectable() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let back_point = Vec3::new(6.5, 0.0, 50.0);
        let occluder = Vec3::new(1.0, 0.0, 50.0);
        for build in [false, true] {
            assert_eq!(
                scene.selection_pick(&world, Some(ray), Some(occluder), build, false, 100.0),
                (Some(occluder), None)
            );
            assert_eq!(scene.selection_pick(&world, Some(ray), None, build, false, 2.0), (None, None));
        }
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::IGNORE;
        assert_eq!(
            scene.selection_pick(&world, Some(ray), Some(front_point), false, false, 100.0),
            (Some(back_point), Some(back))
        );
        assert_eq!(
            scene.selection_pick(&world, Some(ray), Some(back_point), true, false, 100.0),
            (Some(front_point), Some(front))
        );
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::DISABLED;
        scene.gpu[front].faces[0].te_alpha = 0.5;
        assert_eq!(
            scene.selection_pick(&world, Some(ray), Some(back_point), false, false, 100.0),
            (Some(front_point), Some(front))
        );
    }

    #[test]
    fn selection_uses_the_hit_triangles_instead_of_an_overlapping_prim_box() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let o = world.objects.get_mut(front).unwrap();
        o.position.y = 2.0;
        o.scale.y = 6.0; // box contains the ray; the only face is above it
        o.click_action = crate::interaction::code::NONE;
        o.update_flags = 0;
        let key = GeomKey::Prim { hash: 123, lod: 0 };
        let source = scene.geom_ready(&scene.gpu[front].geom.unwrap()).unwrap();
        let geom = GpuGeom {
            faces: source.faces.clone(),
            min: source.min,
            max: source.max,
            joint_bounds: Vec::new(),
            pick_faces: vec![Some(PickFace::new(
                vec![[-0.5, -0.1, -0.5], [-0.5, 0.5, -0.5], [-0.5, 0.5, 0.5], [-0.5, -0.1, 0.5]],
                vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                vec![0, 2, 1, 0, 3, 2],
            ))],
        };
        scene.geoms.insert(
            key,
            GeomEntry {
                refs: 1,
                zero_since: 0,
                state: GeomState::Ready(Arc::new(geom)),
            },
        );
        scene.gpu[front].geom = Some(key);
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 4.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let depth = Vec3::new(6.5, 0.0, 50.0);
        for build in [false, true] {
            assert_eq!(
                scene.selection_pick(&world, Some(ray), Some(depth), build, false, 100.0),
                (Some(depth), Some(back))
            );
        }
    }

    #[test]
    fn world_blend_zero_texels_pass_clicks_and_hover_to_the_same_action() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::NONE;
        world.objects.get_mut(front).unwrap().update_flags = 0;
        world.objects.get_mut(back).unwrap().click_action = crate::interaction::code::BUY;
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let texture = Uuid::from_u128(8889);
        scene
            .textures
            .pick_masks
            .insert(texture, super::super::textures::PickMask::from_rgba(2, 2, &[0; 16]).unwrap());
        scene.textures.alpha_by_slot = vec![AlphaKind::Blend];
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let depth = Vec3::new(6.5, 0.0, 50.0);
        for (pbr, legacy) in [(None, None), (Some(1), None), (None, Some(legacy_mat::alpha_mode::BLEND))] {
            for alpha in [1.0, 0.5, 0.001, 0.0] {
                let draw = &mut scene.gpu[front].faces[0];
                draw.tex_id = texture;
                draw.pbr_alpha = pbr;
                draw.legacy_alpha = legacy;
                draw.te_alpha = alpha;
                for f in &mut Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces {
                    f.color[3] = alpha;
                }
                scene.pick.changed(front);
                // #2180: an inactive clear face yields to visible Buy behind it.
                let (expected, target) = (depth, back);
                assert_eq!(scene.action_point(&world, Some(ray), Some(depth), false, 100.0), Some(expected));
                assert_eq!(scene.action_point(&world, Some(ray), None, false, 100.0), Some(expected));
                assert_eq!(scene.interaction_at_ray(&world, front_point, ray, true), Some(front));
                assert!(crate::interaction::target(&world, front, &HashMap::new()).is_none());
                let hovered = scene.hover_pick(&world, Some(ray), Some(depth), 100.0);
                assert_eq!(hovered, (Some(expected), Some(target)));
                assert_eq!(
                    crate::interaction::cursor_action(&world, hovered.1.unwrap(), &HashMap::new()),
                    (target == back).then_some(crate::interaction::Action::Buy)
                );
                let reused = scene.hover.reused;
                assert_eq!(scene.hover_pick(&world, Some(ray), Some(depth), 100.0), hovered);
                assert_eq!(scene.hover.reused, reused + 1);
                assert_eq!(scene.hover_pick(&world, Some(ray), None, 100.0), hovered);
                // A genuinely nearer opaque surface still occludes Blend.
                let nearer = Vec3::new(1.0, 0.0, 50.0);
                assert_eq!(scene.action_point(&world, Some(ray), Some(nearer), false, 100.0), Some(nearer));
                assert_eq!(scene.hover_pick(&world, Some(ray), Some(nearer), 100.0), (Some(nearer), None));
            }
        }
        // Mask's transparent pixels retain their existing pass-through.
        scene.gpu[front].faces[0].te_alpha = 1.0;
        for f in &mut Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces {
            f.color[3] = 1.0;
        }
        for (pbr, legacy) in [(Some(2), None), (None, Some(legacy_mat::alpha_mode::MASK))] {
            scene.gpu[front].faces[0].pbr_alpha = pbr;
            scene.gpu[front].faces[0].legacy_alpha = legacy;
            scene.pick.changed(front);
            assert_eq!(scene.action_point(&world, Some(ray), Some(depth), false, 100.0), Some(depth));
            let hovered = scene.hover_pick(&world, Some(ray), Some(depth), 100.0);
            assert_eq!(hovered, (Some(depth), Some(back)));
            assert_eq!(
                crate::interaction::cursor_action(&world, hovered.1.unwrap(), &HashMap::new()),
                Some(crate::interaction::Action::Buy)
            );
        }
        scene.gpu[front].faces[0].pbr_alpha = Some(1);
        scene.gpu[front].faces[0].legacy_alpha = None;
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::IGNORE;
        scene.pick.changed(front);
        assert_eq!(scene.hover_object(&world, Some(ray), Some(depth), 100.0), Some(back));
    }

    #[test]
    fn hover_hierarchy_filters_the_same_transformed_texels_as_a_left_click() {
        let (mut world, mut scene, front, _) = scene_with_two_objects();
        // (nothing scripted: only the texels decide)
        let o = world.objects.get_mut(front).unwrap();
        o.click_action = crate::interaction::code::NONE;
        o.update_flags = 0;
        let texture = Uuid::from_u128(8896);
        scene.textures.alpha_by_slot = vec![AlphaKind::Blend];
        scene.textures.pick_masks.insert(
            texture,
            super::super::textures::PickMask::from_rgba(
                2,
                2,
                &[255, 255, 255, 32, 255, 255, 255, 33, 255, 255, 255, 255, 255, 255, 255, 0],
            )
            .unwrap(),
        );
        scene.gpu[front].faces[0].tex_id = texture;
        let source = scene.geom_ready(&scene.gpu[front].geom.unwrap()).unwrap();
        let original = source.pick_faces[0].as_ref().unwrap();
        let face = PickFace::new(
            original.positions.clone(),
            original.uvs.clone(),
            original.indices.repeat(pick_accel::MIN_TRIANGLES),
        );
        face.accel.build(&face.positions, &face.indices);
        let mesh = GeomKey::Mesh {
            id: texture,
            lod: 0,
            alt: 0,
        };
        scene.geoms.insert(
            mesh,
            GeomEntry {
                refs: 1,
                zero_since: 0,
                state: GeomState::Ready(Arc::new(GpuGeom {
                    faces: source.faces.clone(),
                    min: source.min,
                    max: source.max,
                    joint_bounds: Vec::new(),
                    pick_faces: vec![Some(face)],
                })),
            },
        );
        scene.gpu[front].geom = Some(mesh);
        let now = Instant::now();
        let mut outcomes = [0; 2];
        for (scale, offset, rotation, planar) in [(1.0, 0.0, 0.0, false), (2.0, 0.21, 0.7, false), (0.5, -0.3, -0.4, true)] {
            let te = Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap());
            for f in &mut te.faces {
                f.scale_s = scale;
                f.offset_t = offset;
                f.rotation = rotation;
                f.media_flags = if planar { 2 } else { 0 };
            }
            for y in [-0.4, -0.2, 0.1, 0.4] {
                for z in [-0.4, -0.1, 0.2, 0.4] {
                    let ray = (Vec3::new(0.0, y, 50.0 + z), Vec3::X);
                    // the independent linear reference: every triangle in
                    // turn, no hierarchy (`linear_reference`), as the
                    // AURORA_HOVER_CHECK searches take it
                    let full = {
                        let _linear = scene.linear_reference();
                        scene.face_hit_mode(&world, front, ray, now, true, FacePick::LeftBlend)
                    };
                    let accelerated = scene.face_hit_mode(&world, front, ray, now, true, FacePick::LeftBlend);
                    match (&full, &accelerated) {
                        (Some(reference), Some(hit)) => {
                            assert_eq!(
                                hit.face, reference.face,
                                "scale={scale}, offset={offset}, rotation={rotation}, planar={planar}, y={y}, z={z}"
                            );
                            assert_eq!(
                                hit.t.to_bits(),
                                reference.t.to_bits(),
                                "scale={scale}, offset={offset}, rotation={rotation}, planar={planar}, y={y}, z={z}"
                            );
                            assert_eq!(
                                hit.uv, reference.uv,
                                "scale={scale}, offset={offset}, rotation={rotation}, planar={planar}, y={y}, z={z}"
                            );
                            assert_eq!(
                                hit.normal, reference.normal,
                                "scale={scale}, offset={offset}, rotation={rotation}, planar={planar}, y={y}, z={z}"
                            );
                            assert_eq!(
                                hit.binormal, reference.binormal,
                                "scale={scale}, offset={offset}, rotation={rotation}, planar={planar}, y={y}, z={z}"
                            );
                        }
                        (reference, hit) => assert_eq!(
                            hit.is_some(),
                            reference.is_some(),
                            "scale={scale}, offset={offset}, rotation={rotation}, planar={planar}, y={y}, z={z}"
                        ),
                    }
                    outcomes[full.is_some() as usize] += 1;
                }
            }
        }
        assert!(
            outcomes.iter().all(|n| *n > 0),
            "both holes and blocking texels must be exercised: {outcomes:?}"
        );
    }

    /// #6696: with Build open and Select invisible objects on (or Show
    /// transparency), a click on the clear part of a sign selects the sign,
    /// as LLViewerWindow::pickImmediate forces `pick_transparent`; off, the
    /// click goes through its texture holes as before. Ordinary clicks keep
    /// their own rule either way.
    #[test]
    fn build_selection_takes_texture_holes_with_select_invisible() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let texture = Uuid::from_u128(8893);
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let depth = Vec3::new(6.5, 0.0, 50.0);
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        scene.textures.alpha_by_slot = vec![AlphaKind::Blend];
        scene.gpu[front].faces[0].tex_id = texture;
        let o = world.objects.get_mut(front).unwrap();
        o.click_action = crate::interaction::code::NONE;
        o.update_flags = 0;
        for (texel_alpha, opaque) in [(0, false), (255, true)] {
            scene.textures.pick_masks.insert(
                texture,
                super::super::textures::PickMask::from_rgba(1, 1, &[255, 255, 255, texel_alpha]).unwrap(),
            );
            scene.pick.changed(front);
            for (select_invisible, debug_alpha) in [(false, None), (true, None), (false, Some(false))] {
                scene.debug_alpha = debug_alpha;
                scene.set_pick_transparent(select_invisible, false);
                let takes = opaque || select_invisible || debug_alpha.is_some();
                let case = format!("texel {texel_alpha}, select invisible {select_invisible}, show transparency {debug_alpha:?}");
                let (point, picked) = scene.left_selection_pick(&world, Some(ray), Some(depth), true, false, 100.0);
                assert_eq!(picked, Some(if takes { front } else { back }), "{case}");
                if takes {
                    assert_eq!(point, Some(front_point), "{case}");
                }
                assert_eq!(
                    scene.face_edit_ray_hits(&world, ray, false, false, None).first(),
                    Some(&if takes { front } else { back }),
                    "{case}"
                );
                assert_eq!(scene.build_touch_surface(&world, front, ray).is_some(), takes, "{case}");
                assert_eq!(scene.edit_touch_surface(&world, front, ray).is_some(), takes, "{case}");
                assert_eq!(scene.edit_hit_point(&world, front, ray).is_some(), takes, "{case}");
                // ordinary clicks and hover keep the left button's rule
                assert_eq!(scene.left_touch_surface(&world, front, ray).is_some(), opaque, "{case}");
                assert_eq!(
                    scene.hover_pick(&world, Some(ray), Some(depth), 100.0).1,
                    Some(if opaque { front } else { back }),
                    "{case}"
                );
            }
        }
        scene.debug_alpha = None;
        scene.set_pick_transparent(false, false);
    }

    /// #6696: with Select invisible objects off, the build tools' clicks go
    /// through a face no one sees, as LLVOVolume::lineSegmentIntersect
    /// without `pick_transparent`: a face at alpha 0 unless its prim shows
    /// the special cursor (a touch script), and a face under the transparent
    /// texture whatever the cursor, its texels being clear. On, they take both.
    #[test]
    fn build_selection_passes_invisible_faces_with_select_invisible_off() {
        for (alpha_zero, touch) in [(true, false), (true, true), (false, false), (false, true)] {
            let (mut world, mut scene, front, back) = scene_with_two_objects();
            let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
            let front_point = Vec3::new(2.5, 0.0, 50.0);
            let depth = Vec3::new(6.5, 0.0, 50.0);
            let o = world.objects.get_mut(front).unwrap();
            o.click_action = crate::interaction::code::NONE;
            o.update_flags = if touch { crate::ui::context::flags::HANDLE_TOUCH } else { 0 };
            if alpha_zero {
                // zero TE alpha: no draw record, the CPU answers for its faces
                Arc::make_mut(o.te.as_mut().unwrap()).faces[0].color[3] = 0.0;
                scene.gpu[front].faces.clear();
            } else {
                // the transparent texture: built, never drawn, alpha left at 1
                scene.gpu[front].faces[0].tex_id = aurora_prim::te::TRANSPARENT_TEXTURE;
                scene.gpu[front].faces[0].pass = Pass::Hidden;
            }
            for idx in [front, back] {
                scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
                scene.gpu[idx].radius = 1.0;
                scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
            }
            for select_invisible in [false, true] {
                scene.set_pick_transparent(select_invisible, false);
                let takes = select_invisible || (alpha_zero && touch);
                let case = format!("alpha zero {alpha_zero}, touch {touch}, select invisible {select_invisible}");
                let (point, picked) = scene.left_selection_pick(&world, Some(ray), Some(depth), true, false, 100.0);
                assert_eq!(picked, Some(if takes { front } else { back }), "{case}");
                if takes {
                    assert_eq!(point, Some(front_point), "{case}");
                }
                assert_eq!(
                    scene.face_edit_ray_hits(&world, ray, false, false, None).first(),
                    Some(&if takes { front } else { back }),
                    "{case}"
                );
                assert_eq!(scene.build_touch_surface(&world, front, ray).is_some(), takes, "{case}");
                assert_eq!(scene.edit_touch_surface(&world, front, ray).is_some(), takes, "{case}");
                assert_eq!(scene.edit_hit_point(&world, front, ray).is_some(), takes, "{case}");
            }
        }
    }

    /// With Select invisible objects off, a face at alpha 0 under a touch
    /// script has no draw record: the transparent texture, read from the
    /// object, still lets the click through, as its mask is clear in the
    /// Second Life viewer whatever the cursor. A face drawn with an opaque
    /// or masked glTF material at texture entry alpha 0 is visible and stays
    /// clickable; a blended one (`Pass::Hidden`) is passed, also when the
    /// material's own alpha hides it and the texture entry's is 1.
    #[test]
    fn build_selection_reads_undrawn_faces_and_materials_with_select_invisible_off() {
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let depth = Vec3::new(6.5, 0.0, 50.0);
        for (material, blended, te_alpha) in [(false, false, 0.0), (true, false, 0.0), (true, true, 0.0), (true, true, 1.0)] {
            let (mut world, mut scene, front, back) = scene_with_two_objects();
            let o = world.objects.get_mut(front).unwrap();
            o.click_action = crate::interaction::code::NONE;
            o.update_flags = if material { 0 } else { crate::ui::context::flags::HANDLE_TOUCH };
            let te = Arc::make_mut(o.te.as_mut().unwrap());
            te.faces[0].color[3] = te_alpha;
            if material {
                let mat = Uuid::from_u128(8895);
                o.extra.render_materials = vec![(0, mat)];
                scene.materials.insert(mat, aurora_assets::PbrMaterial::default());
                if blended {
                    scene.gpu[front].faces[0].pass = Pass::Hidden;
                }
            } else {
                te.faces[0].texture = aurora_prim::te::TRANSPARENT_TEXTURE;
                scene.gpu[front].faces.clear();
            }
            for idx in [front, back] {
                scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
                scene.gpu[idx].radius = 1.0;
                scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
            }
            for select_invisible in [false, true] {
                scene.set_pick_transparent(select_invisible, false);
                let takes = select_invisible || (material && !blended);
                let case = format!("material {material}, blended {blended}, alpha {te_alpha}, select invisible {select_invisible}");
                let (_, picked) = scene.left_selection_pick(&world, Some(ray), Some(depth), true, false, 100.0);
                assert_eq!(picked, Some(if takes { front } else { back }), "{case}");
                assert_eq!(
                    scene.face_edit_ray_hits(&world, ray, false, false, None).first(),
                    Some(&if takes { front } else { back }),
                    "{case}"
                );
            }
        }
    }

    /// #6696: with Build open and Select invisible objects on, the other
    /// tools' picks take every face too, as LLViewerWindow::pickAsync and
    /// pickImmediate force `pick_transparent` for every tool: the creation
    /// tool and inventory drops (`creation_surface`, `inventory_surface`),
    /// the Place button's landing (`left_edit_ray_hits`,
    /// `place_touch_surface`) and the pipettes (`pipette_face_at_ray`). Off,
    /// each keeps its own rule. The Grab tool's own click alone changes none
    /// of them.
    #[test]
    fn tool_picks_take_invisible_faces_with_select_invisible() {
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let depth = Vec3::new(6.5, 0.0, 50.0);
        for alpha_zero in [false, true] {
            let (mut world, mut scene, front, back) = scene_with_two_objects();
            let o = world.objects.get_mut(front).unwrap();
            o.click_action = crate::interaction::code::NONE;
            o.update_flags = 0;
            if alpha_zero {
                // zero TE alpha: no draw record, the CPU answers for its faces
                Arc::make_mut(o.te.as_mut().unwrap()).faces[0].color[3] = 0.0;
                scene.gpu[front].faces.clear();
            } else {
                // a texture hole: a Blend texel at alpha 0
                let texture = Uuid::from_u128(8894);
                scene.textures.alpha_by_slot = vec![AlphaKind::Blend];
                scene.gpu[front].faces[0].tex_id = texture;
                scene.textures.pick_masks.insert(
                    texture,
                    super::super::textures::PickMask::from_rgba(1, 1, &[255, 255, 255, 0]).unwrap(),
                );
            }
            for idx in [front, back] {
                scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
                scene.gpu[idx].radius = 1.0;
                scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
            }
            for (select_invisible, grab) in [(false, false), (false, true), (true, false), (true, true)] {
                scene.set_pick_transparent(select_invisible, grab);
                assert_eq!(scene.transparent_picks(), select_invisible);
                assert_eq!(scene.pick_transparent(), select_invisible || grab);
                let expected = Some(if select_invisible { front } else { back });
                let case = format!("alpha zero {alpha_zero}, select invisible {select_invisible}, grab {grab}");
                let mut candidates = Vec::new();
                assert_eq!(
                    scene.inventory_surface(&world, ray, 100.0, &mut candidates).and_then(|s| s.1),
                    expected,
                    "{case}"
                );
                assert_eq!(
                    scene.creation_surface(&world, ray, 100.0, &mut candidates).and_then(|s| s.1),
                    expected,
                    "{case}"
                );
                if alpha_zero {
                    // the pipettes already sample a texture hole (`Surface`)
                    assert_eq!(
                        scene.pipette_face_at_ray(&world, ray, false, 100.0).map(|h| h.0),
                        expected,
                        "{case}"
                    );
                } else {
                    // the left button already takes a face at alpha 0 here
                    assert_eq!(
                        scene.left_edit_ray_hits(&world, ray, false, false, None).first().copied(),
                        expected,
                        "{case}"
                    );
                    assert_eq!(scene.place_touch_surface(&world, front, ray).is_some(), select_invisible, "{case}");
                    // ordinary clicks keep the left button's rule
                    assert!(scene.left_touch_surface(&world, front, ray).is_none(), "{case}");
                }
                // and hover its own
                assert_eq!(scene.hover_pick(&world, Some(ray), Some(depth), 100.0).1, Some(back), "{case}");
            }
        }
    }

    #[test]
    fn a_folded_blend_face_is_searched_behind_a_rejected_front_hit_by_both_paths() {
        // One Blend face folded on itself: a front grid whose texel on
        // this ray is a hole (mask column 1 transparent), and a rear
        // grid behind it whose texel is opaque (column 0). The left
        // pick must reject the front hit without tightening anything
        // and take the rear one, through the hierarchy as well as
        // linearly, with the same face, uv and normal. A second face
        // then ties two coincident accepted triangles at one distance:
        // the earlier in the face wins (its uv), by number in the
        // hierarchy and by order in the linear search.
        let (mut world, mut scene, front, _) = scene_with_two_objects();
        let o = world.objects.get_mut(front).unwrap();
        o.click_action = crate::interaction::code::NONE;
        o.update_flags = 0;
        let texture = Uuid::from_u128(8897);
        scene.textures.alpha_by_slot = vec![AlphaKind::Blend];
        // (columns, both rows: column 0 opaque, column 1 a hole)
        scene.textures.pick_masks.insert(
            texture,
            super::super::textures::PickMask::from_rgba(
                2,
                2,
                &[255, 255, 255, 255, 255, 255, 255, 0, 255, 255, 255, 255, 255, 255, 255, 0],
            )
            .unwrap(),
        );
        scene.gpu[front].faces[0].tex_id = texture;
        let now = Instant::now();
        let ray = (Vec3::new(0.0, 0.13, 50.21), Vec3::X);
        let install = |scene: &mut Scene, id: u128, face: PickFace| {
            let key = GeomKey::Mesh {
                id: Uuid::from_u128(id),
                lod: 0,
                alt: 0,
            };
            face.accel.build(&face.positions, &face.indices);
            scene.geoms.insert(
                key,
                GeomEntry {
                    refs: 1,
                    zero_since: 0,
                    state: GeomState::Ready(Arc::new(GpuGeom {
                        faces: vec![Some(aurora_render::MeshAlloc {
                            vertex_offset: 0,
                            vertex_count: 0,
                            index_offset: 0,
                            index_count: 0,
                        })],
                        min: -Vec3::splat(0.5),
                        max: Vec3::splat(0.5),
                        joint_bounds: Vec::new(),
                        pick_faces: vec![Some(face)],
                    })),
                },
            );
            scene.gpu[front].geom = Some(key);
        };
        let same_hit = |a: &pick::FaceHit, b: &pick::FaceHit| {
            assert_eq!(a.face, b.face);
            assert_eq!(a.t.to_bits(), b.t.to_bits());
            assert_eq!(a.uv, b.uv);
            assert_eq!(a.normal, b.normal);
        };
        // the folded face: front grid at x=-0.4 (uv from the grid, so
        // this ray's texel is in the hole), rear grid at x=0.4 with a
        // constant opaque uv
        const N: u16 = 16;
        let mut positions = Vec::new();
        let mut uvs = Vec::new();
        let mut indices = Vec::new();
        for (x, rear) in [(-0.4f32, false), (0.4f32, true)] {
            let base = positions.len() as u16;
            for iy in 0..=N {
                for iz in 0..=N {
                    positions.push([x, iy as f32 / N as f32 - 0.5, iz as f32 / N as f32 - 0.5]);
                    uvs.push(if rear {
                        [0.25, 0.25]
                    } else {
                        [iz as f32 / N as f32, iy as f32 / N as f32]
                    });
                }
            }
            for iy in 0..N {
                for iz in 0..N {
                    let a = base + iy * (N + 1) + iz;
                    let b = a + N + 1;
                    indices.extend([a, a + 1, b, a + 1, b + 1, b]);
                }
            }
        }
        install(&mut scene, 8897, PickFace::new(positions, uvs, indices));
        let linear = {
            let _linear = scene.linear_reference();
            scene
                .face_hit_mode(&world, front, ray, now, true, FacePick::LeftBlend)
                .expect("the rear layer is hit")
        };
        assert_eq!(linear.face, 0);
        assert!(
            (linear.t - 3.4).abs() < 1e-4,
            "the rear layer, not the rejected front one: t={}",
            linear.t
        );
        assert!((linear.uv - Vec2::splat(0.25)).length() < 1e-6, "uv={}", linear.uv);
        assert!(linear.normal.x < -0.999, "normal={}", linear.normal);
        scene.take_exact_tests();
        let accelerated = scene
            .face_hit_mode(&world, front, ray, now, true, FacePick::LeftBlend)
            .expect("the rear layer is hit");
        same_hit(&accelerated, &linear);
        let counts = scene.take_exact_tests();
        assert_eq!((counts[2], counts[3]), (0, 1), "the hierarchy answers without walking triangles");

        // the tie: two coincident accepted quads at one distance, the
        // first in the face with uv 0.25, the second with uv 0.05, over
        // filler triangles far from the ray to make a large face
        let quad = [[-0.5, -0.5], [-0.5, 0.5], [0.5, 0.5], [0.5, -0.5]];
        let mut positions = Vec::new();
        let mut uvs = Vec::new();
        let mut indices = Vec::new();
        for uv in [[0.25, 0.25], [0.05, 0.05]] {
            let base = positions.len() as u16;
            for [y, z] in quad {
                positions.push([-0.4, y, z]);
                uvs.push(uv);
            }
            indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        for i in 0..600u16 {
            let base = positions.len() as u16;
            let y = -11.0 - i as f32;
            positions.push([-0.4, y, 5.0]);
            positions.push([-0.4, y, 6.0]);
            positions.push([-0.4, y + 1.0, 5.0]);
            uvs.extend([[0.25, 0.25]; 3]);
            indices.extend([base, base + 1, base + 2]);
        }
        install(&mut scene, 8898, PickFace::new(positions, uvs, indices));
        let linear = {
            let _linear = scene.linear_reference();
            scene
                .face_hit_mode(&world, front, ray, now, true, FacePick::LeftBlend)
                .expect("the tied quads are hit")
        };
        let accelerated = scene
            .face_hit_mode(&world, front, ray, now, true, FacePick::LeftBlend)
            .expect("the tied quads are hit");
        same_hit(&accelerated, &linear);
        assert_eq!(linear.face, 0);
        assert!((linear.t - 2.6).abs() < 1e-4, "t={}", linear.t);
        assert_eq!(linear.uv, Vec2::splat(0.25), "the earlier triangle of the tie wins");
        assert!(linear.normal.x < -0.999, "normal={}", linear.normal);
    }

    #[test]
    fn a_large_face_is_searched_through_its_hierarchy_by_every_mode_once_built() {
        // face_hit_in's modes tested every triangle of a large
        // face on every press/search; through its hierarchy (asked for
        // on the first trace, as the support traces do) the same hit
        // comes back without the walk.
        let (world, mut scene, front, _) = scene_with_two_objects();
        const N: u16 = 24;
        let tris = 2 * N as u64 * N as u64;
        assert!(tris >= super::super::pick_accel::MIN_TRIANGLES as u64);
        // a fresh copy of the grid face under a new key, with its
        // hierarchy not asked for yet: each mode gets its own cold trace,
        // so neither can race the other's background build
        let grid_key = |scene: &mut Scene, suffix: u128| {
            let mut positions = Vec::new();
            let mut uvs = Vec::new();
            for y in 0..=N {
                for z in 0..=N {
                    positions.push([-0.5, y as f32 / N as f32 - 0.5, z as f32 / N as f32 - 0.5]);
                    uvs.push([z as f32 / N as f32, y as f32 / N as f32]);
                }
            }
            let mut indices = Vec::new();
            for y in 0..N {
                for z in 0..N {
                    let a = y * (N + 1) + z;
                    let b = a + N + 1;
                    // Face the ray at negative X, as the visible mesh does.
                    indices.extend([a, a + 1, b, a + 1, b + 1, b]);
                }
            }
            let key = GeomKey::Mesh {
                id: Uuid::from_u128(6478 + suffix),
                lod: 0,
                alt: 0,
            };
            scene.geoms.insert(
                key,
                GeomEntry {
                    refs: 1,
                    zero_since: 0,
                    state: GeomState::Ready(Arc::new(GpuGeom {
                        // the draw the Inventory mode keeps the hit
                        // through: the front object's opaque face at
                        // first index 0 (the fixture's)
                        faces: vec![Some(aurora_render::MeshAlloc {
                            vertex_offset: 0,
                            vertex_count: 0,
                            index_offset: 0,
                            index_count: 0,
                        })],
                        min: -Vec3::splat(0.5),
                        max: Vec3::splat(0.5),
                        joint_bounds: Vec::new(),
                        pick_faces: vec![Some(PickFace::new(positions, uvs, indices))],
                    })),
                },
            );
            key
        };
        let ray = (Vec3::new(0.0, 0.13, 50.21), Vec3::X);
        let now = Instant::now();
        let same_hit = |a: &pick::FaceHit, b: &pick::FaceHit| {
            assert_eq!(a.t.to_bits(), b.t.to_bits());
            assert_eq!(a.uv, b.uv);
            assert_eq!(a.normal, b.normal);
            assert_eq!(a.binormal, b.binormal);
        };
        let take_counts = |scene: &Scene| {
            (
                scene.exact_tests.triangles.swap(0, Relaxed),
                scene.exact_tests.hierarchies.swap(0, Relaxed),
            )
        };
        let mut cold_reference: Option<pick::FaceHit> = None;
        for (suffix, mode) in [(0, FacePick::Surface), (1, FacePick::Left), (2, FacePick::Inventory)] {
            let key = grid_key(&mut scene, suffix);
            scene.gpu[front].geom = Some(key);
            // The previous mode's build published its hierarchy before
            // its worker handed the slot back: with one slot the worker
            // can be suspended between the two, and this mode's cold
            // trace would then fail admission for a reason unrelated to
            // it (and nothing would resubmit the face). Wait, bounded,
            // for a slot to come back before the cold traces after the
            // first; the admission assertion below is unchanged.
            if suffix > 0 {
                let slots = &scene.jobs.pick_slots;
                let waited = Instant::now();
                while slots.load(Relaxed) == 0 {
                    assert!(
                        waited.elapsed() < std::time::Duration::from_secs(20),
                        "no pick build slot came back before the cold trace"
                    );
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            }
            // cold: every triangle, and the hierarchy is asked for
            take_counts(&scene);
            let cold = scene.face_hit_mode(&world, front, ray, now, true, mode).expect("the grid is hit");
            assert_eq!(take_counts(&scene), (tris, 0));
            if let Some(reference) = &cold_reference {
                same_hit(&cold, reference);
            } else {
                cold_reference = Some(cold);
            }
            // the cold pick above asked for the hierarchy through the
            // real entry (`face_hit_mode` -> `face_accel_for` ->
            // `PickAccel::for_ray`, a free build slot taken and the job
            // queued on the pool): wait, bounded, for that job to
            // publish it. No build is driven from here.
            let geom = scene.geom_ready(&key).unwrap();
            let face = geom.pick_faces[0].as_ref().unwrap();
            let waited = Instant::now();
            while face.accel.ready().is_none() {
                assert!(
                    waited.elapsed() < std::time::Duration::from_secs(20),
                    "the cold pick submitted no hierarchy build"
                );
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            // warm: the same hit through the hierarchy, no triangle walked
            take_counts(&scene);
            let warm = scene.face_hit_mode(&world, front, ray, now, true, mode).expect("the grid is hit");
            same_hit(&warm, &cold);
            assert_eq!(take_counts(&scene), (0, 1));
        }
    }

    #[test]
    fn hud_and_edit_modes_search_a_large_masked_face_through_its_hierarchy() {
        // The large-face test above covers Surface, Left and Inventory.
        // The HUD modes apply their own alpha rule after the nearest
        // hit, and Edit goes through the left-button filtered search:
        // each must give the linear search's answer cold (every
        // triangle, the independent reference) and warm (through the
        // hierarchy), on a ray through the mask's hole (right half) and
        // beside it (left half).
        let (mut world, mut scene, front, _) = scene_with_two_objects();
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let o = world.objects.get_mut(front).unwrap();
        o.click_action = crate::interaction::code::NONE;
        o.update_flags = 0;
        let texture = Uuid::from_u128(8899);
        scene.textures.alpha_by_slot = vec![AlphaKind::Blend];
        // (the right half a hole; at 8x8 the coarse plane `hits` samples
        // resolves the same halves as the exact plane)
        let mut rgba = Vec::new();
        for _ in 0..8 {
            for x in 0..8 {
                rgba.extend([255, 255, 255, if x < 4 { 255 } else { 0 }]);
            }
        }
        scene
            .textures
            .pick_masks
            .insert(texture, super::super::textures::PickMask::from_rgba(8, 8, &rgba).unwrap());
        {
            let draw = &mut scene.gpu[front].faces[0];
            draw.tex_id = texture;
            draw.pass = Pass::Blend;
        }
        const N: u16 = 24;
        let tris = 2 * N as u64 * N as u64;
        assert!(tris >= super::super::pick_accel::MIN_TRIANGLES as u64);
        let mut positions = Vec::new();
        let mut uvs = Vec::new();
        for y in 0..=N {
            for z in 0..=N {
                positions.push([-0.5, y as f32 / N as f32 - 0.5, z as f32 / N as f32 - 0.5]);
                uvs.push([z as f32 / N as f32, y as f32 / N as f32]);
            }
        }
        let mut indices = Vec::new();
        for y in 0..N {
            for z in 0..N {
                let a = y * (N + 1) + z;
                let b = a + N + 1;
                indices.extend([a, a + 1, b, a + 1, b + 1, b]);
            }
        }
        let face = PickFace::new(positions, uvs, indices);
        face.accel.build(&face.positions, &face.indices);
        let key = GeomKey::Mesh {
            id: texture,
            lod: 0,
            alt: 0,
        };
        scene.geoms.insert(
            key,
            GeomEntry {
                refs: 1,
                zero_since: 0,
                state: GeomState::Ready(Arc::new(GpuGeom {
                    faces: vec![Some(aurora_render::MeshAlloc {
                        vertex_offset: 0,
                        vertex_count: 0,
                        index_offset: 0,
                        index_count: 0,
                    })],
                    min: -Vec3::splat(0.5),
                    max: Vec3::splat(0.5),
                    joint_bounds: Vec::new(),
                    pick_faces: vec![Some(face)],
                })),
            },
        );
        scene.gpu[front].geom = Some(key);
        let now = Instant::now();
        let hole_ray = (Vec3::new(0.0, 0.13, 50.21), Vec3::X);
        let solid_ray = (Vec3::new(0.0, 0.13, 49.79), Vec3::X);
        let check = |scene: &mut Scene, world: &World, ray: (Vec3, Vec3), include_hidden: bool, mode: FacePick| {
            scene.take_exact_tests();
            let linear = {
                let _linear = scene.linear_reference();
                scene.face_hit_mode(world, front, ray, now, include_hidden, mode)
            };
            let counts = scene.take_exact_tests();
            assert_eq!((counts[2], counts[3]), (tris, 0), "the linear reference walks every triangle");
            let warm = scene.face_hit_mode(world, front, ray, now, include_hidden, mode);
            let counts = scene.take_exact_tests();
            assert_eq!((counts[2], counts[3]), (0, 1), "the warm trace uses the hierarchy");
            match (&linear, &warm) {
                (Some(reference), Some(hit)) => {
                    assert_eq!(hit.face, reference.face);
                    assert_eq!(hit.t.to_bits(), reference.t.to_bits());
                    assert_eq!(hit.uv, reference.uv);
                    assert_eq!(hit.normal, reference.normal);
                }
                (reference, hit) => assert_eq!(hit.is_some(), reference.is_some(), "cold and warm disagree"),
            }
            linear
        };
        // HUD press keeps its hit through the hole (the transparent
        // pick), a HUD drop lets the hole through and takes the solid
        // texel
        scene.gpu[front].hud = true;
        scene.gpu[front].owner_avatar = Some(own);
        let press = check(&mut scene, &world, hole_ray, false, FacePick::HudClick).expect("a HUD press keeps its hit");
        assert!((press.t - 2.5).abs() < 1e-4, "t={}", press.t);
        assert!(
            check(&mut scene, &world, hole_ray, false, FacePick::HudDrop).is_none(),
            "a HUD drop passes the hole"
        );
        assert!(
            check(&mut scene, &world, solid_ray, false, FacePick::HudDrop).is_some(),
            "a HUD drop takes the solid texel"
        );
        // Edit (the build face tool's filtered search) takes the solid
        // texel and lets the hole through, by both paths
        scene.gpu[front].hud = false;
        scene.gpu[front].owner_avatar = None;
        assert!(
            check(&mut scene, &world, solid_ray, true, FacePick::Edit).is_some(),
            "Edit takes the solid texel"
        );
        assert!(
            check(&mut scene, &world, hole_ray, true, FacePick::Edit).is_none(),
            "Edit lets the hole through"
        );
    }

    #[test]
    fn world_blend_left_clicks_test_exact_texels_but_right_clicks_and_worn_prims_do_not() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let texture = Uuid::from_u128(8891);
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let depth = Vec3::new(6.5, 0.0, 50.0);
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        world.objects.get_mut(back).unwrap().click_action = crate::interaction::code::BUY;
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::NONE;
        world.objects.get_mut(front).unwrap().update_flags = 0;
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        scene.textures.alpha_by_slot = vec![AlphaKind::Blend];
        scene.gpu[front].faces[0].tex_id = texture;
        for (pbr, legacy, texture_alpha) in [
            (None, None, AlphaKind::Blend),
            (None, None, AlphaKind::Mask),
            (Some(1), None, AlphaKind::Mask),
            (None, Some(legacy_mat::alpha_mode::BLEND), AlphaKind::Mask),
        ] {
            scene.textures.alpha_by_slot[0] = texture_alpha;
            scene.gpu[front].faces[0].pbr_alpha = pbr;
            scene.gpu[front].faces[0].legacy_alpha = legacy;
            for texel_alpha in [0, 1, 31, 32, 33, 127, 255] {
                scene.textures.pick_masks.insert(
                    texture,
                    super::super::textures::PickMask::from_rgba(1, 1, &[255, 255, 255, texel_alpha]).unwrap(),
                );
                // (nothing scripted: only the texels decide)
                let o = world.objects.get_mut(front).unwrap();
                o.click_action = crate::interaction::code::NONE;
                o.update_flags = 0;
                let expected = if texel_alpha <= 32 { depth } else { front_point };
                scene.pick.changed(front);
                let hovered = scene.hover_pick(&world, Some(ray), Some(depth), 100.0);
                assert_eq!(hovered, (Some(expected), Some(if texel_alpha <= 32 { back } else { front })));
                assert_eq!(
                    crate::interaction::cursor_action(&world, hovered.1.unwrap(), &HashMap::new()),
                    if texel_alpha <= 32 {
                        Some(crate::interaction::Action::Buy)
                    } else {
                        None
                    },
                );
                assert_eq!(
                    scene.point_behind_rigged(&world, ray, 0.0, 100.0, f32::INFINITY, None, None),
                    Some(expected)
                );
                assert_eq!(scene.left_touch_surface(&world, front, ray).is_some(), texel_alpha > 32);
                // the build face tool clicks through the same texels
                assert_eq!(scene.edit_touch_surface(&world, front, ray).is_some(), texel_alpha > 32);
                assert_eq!(
                    scene.face_edit_ray_hits(&world, ray, false, false, None),
                    scene.left_edit_ray_hits(&world, ray, false, false, None)
                );
                assert!(scene.touch_surface(&world, front, ray).is_some());
                for action in [
                    crate::interaction::code::NONE,
                    crate::interaction::code::TOUCH,
                    crate::interaction::code::DISABLED,
                ] {
                    let o = world.objects.get_mut(front).unwrap();
                    o.click_action = action;
                    o.update_flags = crate::ui::context::flags::HANDLE_TOUCH | crate::build::edits::FLAGS_PHANTOM;
                    // LLToolPie::handleMouseDown: a touch script or a click action
                    // of its own makes the transparent pick (alpha ignored) win
                    let expected = if action == crate::interaction::code::DISABLED {
                        expected
                    } else {
                        front_point
                    };
                    assert_eq!(
                        scene.action_point(&world, Some(ray), Some(depth), false, 100.0),
                        Some(expected),
                        "mode {pbr:?}/{legacy:?}, texel {texel_alpha}, action {action}"
                    );
                }
                assert_eq!(
                    scene.selection_pick(&world, Some(ray), Some(depth), false, false, 100.0),
                    (Some(front_point), Some(front))
                );
                let target = if texel_alpha <= 32 { back } else { front };
                assert_eq!(
                    scene.left_selection_pick(&world, Some(ray), Some(depth), true, false, 100.0),
                    (Some(expected), Some(target))
                );
                // Worn prims retain their existing Blend/Mask policy.
                scene.gpu[front].owner_avatar = Some(own);
                let worn_point = if pbr.is_none() && legacy.is_none() && texture_alpha == AlphaKind::Mask {
                    depth
                } else {
                    front_point
                };
                assert_eq!(scene.action_point(&world, Some(ray), Some(depth), false, 100.0), Some(worn_point));
                assert!(scene.left_touch_surface(&world, front, ray).is_some());
                scene.gpu[front].owner_avatar = None;
            }
        }
        // Resident texture coordinates, not mesh ST: offset the sampled zero
        // texel onto its opaque neighbour within the old mask's same 2x2 block.
        scene.gpu[front].faces[0].legacy_alpha = Some(legacy_mat::alpha_mode::BLEND);
        let mut rgba = vec![255; 4 * 4 * 4];
        rgba[(4 + 2) * 4 + 3] = 0;
        scene
            .textures
            .pick_masks
            .insert(texture, super::super::textures::PickMask::from_rgba(4, 4, &rgba).unwrap());
        assert_eq!(scene.action_point(&world, Some(ray), Some(depth), false, 100.0), Some(depth));
        Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap()).faces[0].offset_s = 0.25;
        assert_eq!(scene.action_point(&world, Some(ray), Some(depth), false, 100.0), Some(front_point));
        // Unknown texture pixels remain pickable during streaming.
        scene.textures.pick_masks.remove(&texture);
        assert_eq!(scene.action_point(&world, Some(ray), Some(depth), false, 100.0), Some(front_point));
        // The default Blend mode on the library's transparent texture must
        // not catch the exit face of a plaque whose top has a texture hole.
        scene.gpu[front].faces[0].legacy_alpha = None;
        scene.gpu[front].faces[0].tex_id = aurora_prim::te::TRANSPARENT_TEXTURE;
        assert_eq!(
            scene.left_selection_pick(&world, Some(ray), Some(depth), true, false, 100.0),
            (Some(depth), Some(back))
        );
        assert_eq!(
            scene.selection_pick(&world, Some(ray), Some(depth), true, false, 100.0),
            (Some(front_point), Some(front))
        );
    }

    #[test]
    fn world_back_faces_are_ignored_by_clicks_hover_selection_and_placement() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        world.objects.get_mut(front).unwrap().rotation = Quat::from_rotation_z(std::f32::consts::PI);
        world.objects.get_mut(front).unwrap().update_flags |= crate::ui::context::flags::HANDLE_TOUCH;
        for idx in [front, back] {
            let g = &mut scene.gpu[idx];
            g.center = world.objects.get(idx).unwrap().position;
            g.radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(g));
        }
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let depth = Vec3::new(6.5, 0.0, 50.0);
        let now = Instant::now();
        let mut candidates = Vec::new();
        for mode in [
            legacy_mat::alpha_mode::NONE,
            legacy_mat::alpha_mode::BLEND,
            legacy_mat::alpha_mode::MASK,
        ] {
            let draw = &mut scene.gpu[front].faces[0];
            draw.legacy_alpha = Some(mode);
            draw.pass = match mode {
                legacy_mat::alpha_mode::BLEND => Pass::Blend,
                legacy_mat::alpha_mode::MASK => Pass::Mask,
                _ => Pass::Opaque,
            };
            scene.pick.changed(front);
            assert!(scene.touch_surface(&world, front, ray).is_none());
            assert!(scene.left_touch_surface(&world, front, ray).is_none());
            assert_eq!(
                scene.selection_pick(&world, Some(ray), Some(depth), true, false, 100.0),
                (Some(depth), Some(back))
            );
            assert_eq!(
                scene.left_selection_pick(&world, Some(ray), Some(depth), true, false, 100.0),
                (Some(depth), Some(back))
            );
            assert_eq!(scene.edit_ray_hits(&world, ray, false, false, None), [back]);
            assert_eq!(scene.left_edit_ray_hits(&world, ray, false, false, None), [back]);
            assert_eq!(
                scene.inventory_surface(&world, ray, 100.0, &mut candidates),
                Some((depth, Some(back)))
            );
            assert_eq!(
                scene.color_at_ray(&world, ray, false, 100.0).unwrap().0,
                world.objects.get(back).unwrap().full_id
            );
            assert_eq!(scene.hover_pick(&world, Some(ray), Some(depth), 100.0), (Some(depth), Some(back)));
            assert_eq!(scene.interaction_point(&world, Some(ray), Some(depth), false, 100.0), Some(depth));
            assert_eq!(scene.interaction_at_ray(&world, Vec3::new(3.5, 0.0, 50.0), ray, true), None);
            // Physics still detects the same geometry from either side.
            assert!(scene.geometry_hit(&world, front, ray, now).is_some());
        }
        // Worn prims use the same facing rule, with their alpha policy preserved.
        scene.gpu[front].owner_avatar = world.objects.index_of_uuid(&world.agent_id);
        assert!(scene.touch_surface(&world, front, ray).is_none());
        assert!(scene.left_touch_surface(&world, front, ray).is_none());
        scene.gpu[front].owner_avatar = None;

        // The accelerated hover path must reject the same back face.
        let source = scene.geom_ready(&scene.gpu[front].geom.unwrap()).unwrap();
        let face = source.pick_faces[0].as_ref().unwrap();
        let face = PickFace::new(
            face.positions.clone(),
            face.uvs.clone(),
            face.indices.repeat(pick_accel::MIN_TRIANGLES),
        );
        face.accel.build(&face.positions, &face.indices);
        let mesh = GeomKey::Mesh {
            id: Uuid::from_u128(8895),
            lod: 0,
            alt: 0,
        };
        let geometry = GpuGeom {
            faces: source.faces.clone(),
            min: source.min,
            max: source.max,
            joint_bounds: Vec::new(),
            pick_faces: vec![Some(face)],
        };
        scene.geoms.insert(
            mesh,
            GeomEntry {
                refs: 1,
                zero_since: 0,
                state: GeomState::Ready(Arc::new(geometry)),
            },
        );
        scene.gpu[front].geom = Some(mesh);
        assert!(scene.face_distance(&world, front, ray, now, true, FacePick::Surface).is_none());
        scene.gpu[front].faces[0].legacy_alpha = Some(legacy_mat::alpha_mode::BLEND);
        assert!(scene.blend_hit(&world, ray, Some(depth), 100.0, Some(&[front])).is_none());

        let material = Uuid::from_u128(8894);
        world.objects.get_mut(front).unwrap().extra.render_materials = vec![(0, material)];
        scene.materials.insert(
            material,
            aurora_assets::PbrMaterial {
                double_sided: true,
                alpha_mode: aurora_assets::AlphaMode::Blend,
                ..Default::default()
            },
        );
        scene.gpu[front].faces[0].pbr_alpha = Some(1);
        scene.pick.changed(front);
        assert!(scene.touch_surface(&world, front, ray).is_some());
        assert_eq!(scene.hover_pick(&world, Some(ray), Some(depth), 100.0).1, Some(front));
    }

    #[test]
    fn world_blend_left_clicks_ignore_the_exit_faces_of_a_transparent_cube() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let mesh = aurora_prim::generate_volume(&aurora_prim::params::VolumeParams::default(), aurora_prim::volume::DETAIL_SCALES[3]);
        assert_eq!(mesh.faces.len(), 6);
        let template = scene.gpu[front].faces[0];
        let hole = Uuid::from_u128(8892);
        scene
            .textures
            .pick_masks
            .insert(hole, super::super::textures::PickMask::from_rgba(1, 1, &[0; 4]).unwrap());
        scene.textures.alpha_by_slot = vec![AlphaKind::Blend];
        let mut geometry = GpuGeom {
            faces: Vec::new(),
            min: -Vec3::splat(0.5),
            max: Vec3::splat(0.5),
            joint_bounds: Vec::new(),
            pick_faces: Vec::new(),
        };
        scene.gpu[front].faces.clear();
        for (face, mesh) in mesh.faces.into_iter().enumerate() {
            let allocation = aurora_render::MeshAlloc {
                vertex_offset: 0,
                vertex_count: mesh.positions.len() as u32,
                index_offset: face as u32 * 100,
                index_count: mesh.indices.len() as u32,
            };
            let mut draw = template;
            draw.te_index = face as u8;
            draw.cmd.first_index = allocation.index_offset;
            draw.cmd.index_count = allocation.index_count;
            draw.legacy_alpha = Some(legacy_mat::alpha_mode::BLEND);
            // The entry face has a texture hole; the exit face is solid.
            draw.tex_id = if mesh.normals[0][0] < -0.9 { hole } else { Uuid::nil() };
            scene.gpu[front].faces.push(draw);
            geometry.faces.push(Some(allocation));
            geometry
                .pick_faces
                .push(Some(PickFace::new(mesh.positions, mesh.uvs, mesh.indices)));
        }
        let key = GeomKey::Prim { hash: 8892, lod: 3 };
        scene.geoms.insert(
            key,
            GeomEntry {
                refs: 1,
                zero_since: 0,
                state: GeomState::Ready(Arc::new(geometry)),
            },
        );
        scene.gpu[front].geom = Some(key);
        world.objects.get_mut(front).unwrap().update_flags = 0;
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::NONE;
        world.objects.get_mut(back).unwrap().update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        for idx in [front, back] {
            let g = &mut scene.gpu[idx];
            g.center = world.objects.get(idx).unwrap().position;
            g.radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(g));
        }
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let depth = Vec3::new(6.5, 0.0, 50.0);
        assert!(
            scene.left_touch_surface(&world, front, ray).is_none(),
            "invisible exit face must not catch a touch"
        );
        assert_eq!(scene.action_point(&world, Some(ray), Some(depth), false, 100.0), Some(depth));
        assert_eq!(scene.action_point(&world, Some(ray), None, false, 100.0), Some(depth));
        assert_eq!(
            scene.left_selection_pick(&world, Some(ray), Some(depth), true, false, 100.0),
            (Some(depth), Some(back))
        );

        // An explicitly double-sided PBR cube really displays the exit face.
        let material = Uuid::from_u128(8893);
        scene.materials.insert(
            material,
            aurora_assets::PbrMaterial {
                alpha_mode: aurora_assets::AlphaMode::Blend,
                double_sided: true,
                ..Default::default()
            },
        );
        world.objects.get_mut(front).unwrap().extra.render_materials = (0..6).map(|face| (face, material)).collect();
        let exit = scene.left_touch_surface(&world, front, ray).unwrap().position;
        assert!(exit.distance(Vec3::new(3.5, 0.0, 50.0)) < 1e-5);
        let object = world.objects.get(front).unwrap();
        world.gltf_overrides.insert(
            object.key,
            (0..6)
                .map(|face| {
                    (
                        face,
                        aurora_assets::material::PbrOverride {
                            double_sided: Some(false),
                            ..Default::default()
                        },
                    )
                })
                .collect::<Vec<_>>()
                .into(),
        );
        assert!(scene.left_touch_surface(&world, front, ray).is_none());
    }

    #[test]
    fn blend_press_tests_the_intersected_face_in_a_mixed_material_object() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::NONE;
        world.objects.get_mut(front).unwrap().update_flags = 0;
        let source = scene.geom_ready(&scene.gpu[front].geom.unwrap()).unwrap();
        let geometry = GpuGeom {
            faces: vec![
                source.faces[0],
                Some(aurora_render::MeshAlloc {
                    index_offset: 6,
                    ..source.faces[0].unwrap()
                }),
            ],
            min: source.min,
            max: source.max,
            joint_bounds: Vec::new(),
            pick_faces: vec![
                Some(PickFace::new(
                    source.pick_faces[0].as_ref().unwrap().positions.clone(),
                    source.pick_faces[0].as_ref().unwrap().uvs.clone(),
                    source.pick_faces[0].as_ref().unwrap().indices.clone(),
                )),
                Some(PickFace::new(
                    vec![[-0.5, 0.2, -0.5], [-0.5, 0.5, -0.5], [-0.5, 0.5, 0.5], [-0.5, 0.2, 0.5]],
                    vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                    vec![0, 2, 1, 0, 3, 2],
                )),
            ],
        };
        let key = GeomKey::Prim { hash: 124, lod: 0 };
        scene.geoms.insert(
            key,
            GeomEntry {
                refs: 1,
                zero_since: 0,
                state: GeomState::Ready(Arc::new(geometry)),
            },
        );
        scene.gpu[front].geom = Some(key);
        scene.gpu[front].faces[0].pbr_alpha = Some(2);
        let mut blend = scene.gpu[front].faces[0];
        blend.te_index = 1;
        blend.cmd.first_index = 6;
        blend.pbr_alpha = Some(1);
        scene.gpu[front].faces.push(blend);
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        // The Mask face is crossed, but the Blend face elsewhere on the same
        // object must not fill its transparent hole.
        for y in [0.0, 0.3] {
            let ray = (Vec3::new(0.0, y, 50.0), Vec3::X);
            let depth = Vec3::new(6.5, y, 50.0);
            let expected = if y == 0.0 { depth } else { Vec3::new(2.5, y, 50.0) };
            assert_eq!(scene.action_point(&world, Some(ray), Some(depth), false, 100.0), Some(expected));
            let object = if y == 0.0 { back } else { front };
            assert_eq!(
                scene.hover_pick(&world, Some(ray), Some(depth), 100.0),
                (Some(expected), Some(object))
            );
        }
    }

    /// A game board's invisible click-action-None tiles in front of its
    /// scripted pieces: the click and the cursor reach the pieces
    /// (LLToolPie::handleMouseDown priorities 2 and 4).
    #[test]
    fn invisible_none_prim_in_front_lets_the_click_reach_a_scripted_one() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let object = world.objects.get_mut(front).unwrap();
        object.click_action = crate::interaction::code::DISABLED;
        object.update_flags = 0;
        for f in &mut Arc::make_mut(object.te.as_mut().unwrap()).faces {
            f.color[3] = 0.0;
        }
        scene.gpu[front].faces.clear();
        let o = world.objects.get_mut(back).unwrap();
        o.click_action = crate::interaction::code::NONE;
        o.update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let depth = Vec3::new(6.5, 0.0, 50.0);
        scene.pick.changed(front);
        assert_eq!(scene.action_point(&world, Some(ray), Some(depth), false, 100.0), Some(depth));
        assert_eq!(scene.left_interaction_at_ray(&world, depth, ray, true), Some(back));
        assert_eq!(scene.hover_pick(&world, Some(ray), Some(depth), 100.0), (Some(depth), Some(back)));
        // with a script of its own the invisible prim keeps the click
        world.objects.get_mut(front).unwrap().update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::NONE;
        scene.pick.changed(front);
        let hit = scene.action_point(&world, Some(ray), Some(depth), false, 100.0).unwrap();
        assert_eq!(scene.left_interaction_at_ray(&world, hit, ray, true), Some(front));
    }

    #[test]
    fn blend_press_reaches_omitted_faces_and_respects_material_overrides() {
        let (mut world, mut scene, front, back) = scene_with_two_objects();
        let material = Uuid::from_u128(8890);
        let object = world.objects.get_mut(front).unwrap();
        object.click_action = crate::interaction::code::NONE;
        object.update_flags = 0;
        object.extra.render_materials.push((0, material));
        for f in &mut Arc::make_mut(object.te.as_mut().unwrap()).faces {
            f.color[3] = 0.0;
        }
        let object_key = object.key;
        scene.materials.insert(material, aurora_assets::PbrMaterial::default());
        scene.gpu[front].faces.clear();
        for idx in [front, back] {
            scene.gpu[idx].center = world.objects.get(idx).unwrap().position;
            scene.gpu[idx].radius = 1.0;
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        }
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let front_point = Vec3::new(2.5, 0.0, 50.0);
        let depth = Vec3::new(6.5, 0.0, 50.0);
        for mode in [aurora_assets::AlphaMode::Blend, aurora_assets::AlphaMode::Mask] {
            world.gltf_overrides.insert(
                object_key,
                vec![(
                    0,
                    aurora_assets::material::PbrOverride {
                        alpha_mode: Some(mode),
                        ..Default::default()
                    },
                )]
                .into(),
            );
            let expected = if mode == aurora_assets::AlphaMode::Blend {
                front_point
            } else {
                depth
            };
            // the Blend face has a touch script, so the transparent pick wins
            // (LLToolPie::handleMouseDown); the Mask one has none and the
            // click goes on to what is behind its invisible face
            world.objects.get_mut(front).unwrap().update_flags = if mode == aurora_assets::AlphaMode::Blend {
                crate::ui::context::flags::HANDLE_TOUCH
            } else {
                0
            };
            scene.pick.changed(front);
            assert_eq!(scene.action_point(&world, Some(ray), Some(depth), false, 100.0), Some(expected));
            let object = if mode == aurora_assets::AlphaMode::Blend { front } else { back };
            assert_eq!(
                scene.hover_pick(&world, Some(ray), Some(depth), 100.0),
                (Some(expected), Some(object))
            );
        }
        assert_eq!(scene.interaction_at_ray(&world, front_point, ray, true), Some(front));
    }

    #[test]
    fn ignore_picks_through_disabled_occludes_and_build_includes_both() {
        let (mut world, mut scene, front, back) = indexed_scene_with_two_objects();
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let depth = Vec3::new(2.5, 0.0, 50.0);
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::IGNORE;
        let behind = scene.interaction_point(&world, Some(ray), Some(depth), false, 100.0).unwrap();
        assert_eq!(behind, Vec3::new(6.5, 0.0, 50.0));
        assert_eq!(scene.interaction_at(&world, behind, Instant::now(), false), Some(back));
        assert_eq!(scene.interaction_point(&world, Some(ray), Some(depth), true, 100.0), Some(depth));
        assert_eq!(scene.interaction_at(&world, depth, Instant::now(), true), Some(front));
        let surface = scene.touch_surface(&world, back, ray).unwrap();
        assert_eq!(surface.face, 0);
        assert_eq!(surface.st, Vec3::new(0.5, 0.5, 0.0));
        assert_eq!(surface.position, behind);
        assert!((surface.normal.length() - 1.0).abs() < 1e-5);
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::DISABLED;
        assert_eq!(scene.interaction_point(&world, Some(ray), Some(depth), false, 100.0), Some(depth));
        assert_eq!(scene.interaction_at(&world, depth, Instant::now(), false), Some(front));
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::IGNORE;
        world.objects.get_mut(back).unwrap().click_action = crate::interaction::code::IGNORE;
        assert!(scene.interaction_point(&world, Some(ray), Some(depth), false, 100.0).is_none());
        world.objects.get_mut(back).unwrap().click_action = crate::interaction::code::BUY;
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::NONE;
        world.objects.get_mut(front).unwrap().update_flags = 1 << 7;
        scene.gpu[front].faces[0].te_alpha = 0.5;
        let through = Vec3::new(6.5, 0.0, 50.0);
        assert_eq!(scene.interaction_point(&world, Some(ray), Some(through), false, 100.0), Some(depth));
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::DISABLED;
        assert_eq!(scene.interaction_point(&world, Some(ray), Some(through), false, 100.0), Some(depth));
        world.objects.get_mut(front).unwrap().click_action = crate::interaction::code::NONE;
        scene.gpu[front].faces[0].te_alpha = 0.0;
        let te = world.objects.get_mut(front).unwrap().te.as_mut().unwrap();
        for face in Arc::make_mut(te).faces.iter_mut() {
            face.color[3] = 0.0;
        }
        assert_eq!(
            scene.interaction_point(&world, Some(ray), Some(through), false, 100.0),
            Some(through)
        );
        assert_eq!(scene.action_point(&world, Some(ray), Some(through), false, 100.0), Some(depth));
    }

    #[test]
    fn linked_chair_surface_wins_over_touch_root_with_overlapping_bounds() {
        let (mut world, mut scene, front, back) = indexed_scene_with_two_objects();
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        let depth = Vec3::new(2.5, 0.0, 50.0);
        // A hollow table's smaller box contains the chair's surface, but its
        // triangles do not intersect this ray. Both belong to one linkset.
        {
            let table = world.objects.get_mut(front).unwrap();
            table.click_action = crate::interaction::code::TOUCH;
            table.update_flags = 1 << 7;
            for f in Arc::make_mut(table.te.as_mut().unwrap()).faces.iter_mut() {
                f.color[3] = 1.0;
            }
        }
        let table_local_id = world.objects.get(front).unwrap().key.local_id;
        {
            let chair = world.objects.get_mut(back).unwrap();
            chair.parent_id = table_local_id;
            chair.position = Vec3::ZERO;
            chair.scale = Vec3::splat(2.0);
            chair.click_action = crate::interaction::code::SIT;
            chair.update_flags = 0;
        }
        let chair_key = GeomKey::Prim { hash: 1, lod: 0 };
        scene.geoms.insert(
            chair_key,
            GeomEntry {
                refs: 1,
                zero_since: 0,
                state: GeomState::Ready(Arc::new(GpuGeom {
                    faces: vec![None],
                    min: -Vec3::splat(0.5),
                    max: Vec3::splat(0.5),
                    joint_bounds: Vec::new(),
                    pick_faces: vec![Some(PickFace::new(
                        vec![[-0.5, -0.5, 0.2], [0.5, -0.5, 0.2], [0.5, 0.5, 0.2], [-0.5, 0.5, 0.2]],
                        vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                        vec![0, 1, 2, 0, 2, 3],
                    ))],
                })),
            },
        );
        scene.gpu[back].geom = Some(chair_key);
        let chair_ray = (Vec3::new(3.0, 0.0, 55.0), -Vec3::Z);
        let chair_point = Vec3::new(3.0, 0.0, 50.4);
        for include_hidden in [false, true] {
            let idx = scene.interaction_at_ray(&world, chair_point, chair_ray, include_hidden).unwrap();
            assert_eq!(idx, back);
            let target = crate::interaction::target(&world, idx, &HashMap::new()).unwrap();
            assert_eq!(target.action, crate::interaction::Action::Sit);
            assert_eq!(target.object, world.objects.get(back).unwrap().full_id);
            assert_eq!(crate::interaction::cursor_action(&world, idx, &HashMap::new()), Some(target.action));
            let idx = scene.interaction_at_ray(&world, depth, ray, include_hidden).unwrap();
            assert_eq!(idx, front);
            assert_eq!(
                crate::interaction::cursor_action(&world, idx, &HashMap::new()),
                Some(crate::interaction::Action::Touch)
            );
        }
        assert!(
            scene
                .interaction_at_ray(&world, Vec3::new(3.0, 0.0, 53.0), chair_ray, false)
                .is_none()
        );
        world.objects.get_mut(back).unwrap().click_action = crate::interaction::code::IGNORE;
        assert!(scene.interaction_at_ray(&world, chair_point, chair_ray, true).is_none());
    }

    #[test]
    fn ray_pick_uses_real_geometry_bounds_and_preserves_hidden_face_rules() {
        let (mut world, mut scene, front, _) = indexed_scene_with_two_objects();
        for key in [
            GeomKey::Prim { hash: 2, lod: 0 },
            GeomKey::Sculpt { hash: 2, lod: 0 },
            GeomKey::Mesh {
                id: Uuid::nil(),
                lod: 0,
                alt: 0,
            },
        ] {
            scene.geoms.insert(
                key,
                GeomEntry {
                    refs: 1,
                    zero_since: 0,
                    state: GeomState::Ready(Arc::new(GpuGeom {
                        faces: vec![None],
                        min: Vec3::new(2.0, -0.5, -0.5),
                        max: Vec3::new(2.0, 0.5, 0.5),
                        joint_bounds: Vec::new(),
                        pick_faces: vec![Some(PickFace::new(
                            vec![[2.0, -0.5, -0.5], [2.0, 0.5, -0.5], [2.0, 0.5, 0.5], [2.0, -0.5, 0.5]],
                            vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                            vec![0, 2, 1, 0, 3, 2],
                        ))],
                    })),
                },
            );
            scene.gpu[front].geom = Some(key);
            let point = Vec3::new(5.0, 0.0, 50.0);
            let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
            assert_eq!(scene.interaction_at_ray(&world, point, ray, false), Some(front));
            for f in Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap())
                .faces
                .iter_mut()
            {
                f.color[3] = 0.0;
            }
            assert!(scene.interaction_at_ray(&world, point, ray, false).is_none());
            assert_eq!(scene.interaction_at_ray(&world, point, ray, true), Some(front));
            for f in Arc::make_mut(world.objects.get_mut(front).unwrap().te.as_mut().unwrap())
                .faces
                .iter_mut()
            {
                f.color[3] = 1.0;
            }
        }
    }

    /// LLViewerJointAttachment::setAttachmentVisibility and
    /// LLOctreeIntersect::check (llspatialpartition.cpp): what @showself or
    /// @showselfhead hides of our avatar is not picked, the ray goes on.
    #[test]
    fn rlva_hidden_attachments_let_the_pick_through() {
        let (world, mut scene, front, _) = indexed_scene_with_two_objects();
        let key = GeomKey::Prim { hash: 2, lod: 0 };
        scene.geoms.insert(
            key,
            GeomEntry {
                refs: 1,
                zero_since: 0,
                state: GeomState::Ready(Arc::new(GpuGeom {
                    faces: vec![None],
                    min: Vec3::new(2.0, -0.5, -0.5),
                    max: Vec3::new(2.0, 0.5, 0.5),
                    joint_bounds: Vec::new(),
                    pick_faces: vec![Some(PickFace::new(
                        vec![[2.0, -0.5, -0.5], [2.0, 0.5, -0.5], [2.0, 0.5, 0.5], [2.0, -0.5, 0.5]],
                        vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                        vec![0, 2, 1, 0, 3, 2],
                    ))],
                })),
            },
        );
        scene.gpu[front].geom = Some(key);
        let (point, ray) = (Vec3::new(5.0, 0.0, 50.0), (Vec3::new(0.0, 0.0, 50.0), Vec3::X));
        assert_eq!(scene.interaction_at_ray(&world, point, ray, false), Some(front));
        scene.gpu[front].rlva_hidden = true;
        assert_ne!(scene.interaction_at_ray(&world, point, ray, false), Some(front));
        assert_ne!(
            scene.interaction_at_ray(&world, point, ray, true),
            Some(front),
            "hidden faces included"
        );
    }

    #[test]
    fn ground_march_behind_a_far_avatar_face_ends() {
        // #5021: at these depths `t + 1.0 == t` in f32, while the avatar
        // branch's limit (drawn.rs, `(at + 0.1).next_up()`) stays above `t`
        let ray = (Vec3::new(0.0, 0.0, 50.0), Vec3::X);
        for at in [16_777_216.0_f32, 1.0e9, f32::MAX / 2.0] {
            let found = walk_ends(scene_with_two_objects, move |(world, scene, _, _)| {
                scene.point_behind_rigged(world, ray, at, (at + 0.1).next_up(), f32::INFINITY, None, None)
            });
            assert_eq!(found, None, "face at {at} m");
        }
    }
}
