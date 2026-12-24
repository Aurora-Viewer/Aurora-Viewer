// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/llvovolume.cpp, newview/llpanelvolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! What a walk round obstacles plans from (src/pathing): the solid objects
//! around, shared rather than copied, and the land.
//!
//! The main thread only lists the objects of the window, once, and takes a
//! handle on the geometry of each and its placement, a slice of a frame at a
//! time. The triangles are walked by the worker.
//!
//! The faces are those the clicks are tested against, on the CPU, all of
//! them: `visible_triangles` leaves out the invisible ones, and an invisible
//! prim that is not phantom is a wall. As with the feet (`foot_support`), the
//! level drawn follows the camera, so the objects near the walk keep a
//! reference on their highest level: a route does not change because the
//! camera zoomed.

use super::*;
use crate::pathing::{self, Land, Piece, Refused, Request, Shape, Snapshot, UnitBox};
use glam::Vec2;
use std::time::Duration;

/// Objects looked at between two looks at the clock.
const SLICE: usize = 16;
/// An object still loading stands for its box up to this size. A larger one
/// is left out: a house would close its own rooms.
const STAND_IN: f32 = 4.0;
/// Frames between two refreshes of the held set.
const REFRESH_FRAMES: u32 = 30;
/// Around our avatar: farther, the drawn level is near enough until we come.
const HOLD_RANGE: f32 = 12.0;
/// Objects held at most, and the memory of their geometry.
const HOLD_OBJECTS: usize = 256;
const HOLD_BYTES: usize = 32 << 20;
/// Objects asked for at each refresh.
const HOLD_NEW: usize = 32;
/// What a geometry not loaded yet counts toward [`HOLD_BYTES`] until it is
/// weighed, at the next refresh: a guess, a mesh's top level weighs from
/// kilobytes to a few megabytes.
const PENDING_BYTES: usize = 1 << 20;
/// A parcel that refused us is avoided this long after it last did: the
/// group or the access list may have changed.
const REFUSAL_KEPT: Duration = Duration::from_secs(300);

impl Shape for GpuGeom {
    fn triangles(&self, each: &mut dyn FnMut([Vec3; 3])) {
        for f in self.pick_faces.iter().flatten() {
            let v = |k: u16| f.positions.get(k as usize).map(|p| Vec3::from(*p));
            for t in f.indices.as_chunks::<3>().0 {
                if let (Some(a), Some(b), Some(c)) = (v(t[0]), v(t[1]), v(t[2])) {
                    each([a, b, c]);
                }
            }
        }
    }
}

/// A snapshot being taken.
pub struct PathSnapshot {
    snapshot: Snapshot,
    candidates: Vec<usize>,
    next: usize,
    /// Objects without geometry yet, left out or standing in as boxes.
    pub loading: usize,
    /// Main thread time: in all, the longest frame, and the frames.
    pub spent: Duration,
    pub longest: Duration,
    pub frames: u32,
}

impl PathSnapshot {
    pub fn generation(&self) -> u64 {
        self.snapshot.request.generation
    }

    pub fn finish(self) -> Snapshot {
        self.snapshot
    }
}

#[derive(Default)]
pub(super) struct PathDetail {
    held: HashMap<usize, (Uuid, GeomKey)>,
    refreshed: Option<u32>,
    /// What the geometry met on this walk weighs: one let go for its weight
    /// is not taken again as if it weighed nothing.
    weights: HashMap<GeomKey, usize>,
    /// The longest refresh of this walk.
    longest: Duration,
}

fn recent_refusal(world: &World) -> Option<&crate::world::worldmap::Collision> {
    let last = world.map.collision.as_ref()?;
    (last.received.elapsed() < REFUSAL_KEPT).then_some(last)
}

/// The land of the loaded regions under the window.
fn lands(world: &World, corner: Vec2, wide: bool) -> Vec<Land> {
    let side = Vec2::splat(pathing::half(wide) * 2.0);
    world
        .regions
        .values()
        .filter_map(|r| {
            let at = world.region_offset(r.handle)?.truncate();
            let hm = &r.heightmap;
            let size = Vec2::new(hm.size_x as f32, hm.size_y as f32);
            let from = (corner - at).floor().max(Vec2::ZERO);
            let to = (corner + side - at).ceil().min(size - 1.0);
            if from.x > to.x || from.y > to.y {
                return None;
            }
            let (x0, y0, x1, y1) = (from.x as u32, from.y as u32, to.x as u32, to.y as u32);
            let height = |x: u32, y: u32| {
                let patch = (y / 16 * hm.patches_x + x / 16) as usize;
                // (not received yet: no ground there)
                hm.patch_received
                    .get(patch)
                    .filter(|r| **r)
                    .and_then(|_| hm.heights.get((y * hm.size_x + x) as usize))
                    .copied()
                    .unwrap_or(f32::NAN)
            };
            let info = r.info.as_ref();
            Some(Land {
                corner: at,
                size,
                x0: x0 as usize,
                y0: y0 as usize,
                width: (x1 - x0 + 1) as usize,
                heights: (y0..=y1)
                    .flat_map(|y| (x0..=x1).map(move |x| (x, y)))
                    .map(|(x, y)| height(x, y))
                    .collect(),
                water: info.map(|i| i.water_height),
                refused: recent_refusal(world).filter(|c| c.handle == r.handle).map(|c| Refused {
                    bitmap: c.bitmap.clone(),
                    per_edge: banlines::cells_per_edge(hm.size_x),
                    height: banlines::refused_height(c.kind, info.map_or(0, |i| i.region_flags)),
                }),
            })
        })
        .collect()
}

impl Scene {
    /// Whether the walk goes round object `idx`: what the simulator stops an
    /// avatar at, as far as a viewer knows. Flexible prims and reflection
    /// probes are phantom whatever their flags say (LLVOVolume::setIsFlexible,
    /// LLPanelVolume::sendIsReflectionProbe). A physics shape set to None is
    /// not told to viewers.
    fn walk_solid(&self, world: &World, idx: usize) -> bool {
        self.movement_solid(world, idx)
            && world
                .objects
                .get(idx)
                .is_some_and(|o| !o.is_flexible() && o.extra.flexible.is_none() && o.extra.reflection_probe.is_none())
    }

    /// List what the window of `request` holds.
    pub fn begin_path_snapshot(&self, world: &World, request: Request) -> PathSnapshot {
        let started = Instant::now();
        let corner = pathing::window(request.start, request.goal, request.wide);
        let (low, high) = pathing::window_heights(request.start, request.goal);
        let mut candidates = Vec::new();
        let far = corner + Vec2::splat(pathing::half(request.wide) * 2.0);
        self.pick.box_candidates(corner.extend(low), far.extend(high), &mut candidates);
        let avatars = world
            .objects
            .avatars()
            .filter(|(_, o)| o.full_id != world.agent_id && o.parent_id == 0)
            .filter_map(|(idx, o)| {
                let (p, _, _) = Self::object_transform_unshifted(world, idx, started)?;
                Some((p - Vec3::Z * o.scale.z * 0.5, o.scale.z))
            })
            .filter(|(p, height)| p.is_finite() && height.is_finite())
            .collect();
        let spent = started.elapsed();
        PathSnapshot {
            snapshot: Snapshot {
                corner,
                pieces: Vec::with_capacity(candidates.len()),
                lands: lands(world, corner, request.wide),
                avatars,
                request,
            },
            candidates,
            next: 0,
            loading: 0,
            spent,
            longest: spent,
            frames: 0,
        }
    }

    /// Go on with it for `budget` at most: true once it is whole.
    pub fn continue_path_snapshot(&self, world: &World, taken: &mut PathSnapshot, budget: Duration) -> bool {
        let started = Instant::now();
        while taken.next < taken.candidates.len() {
            let end = (taken.next + SLICE).min(taken.candidates.len());
            for i in taken.next..end {
                let idx = taken.candidates[i];
                if self.walk_solid(world, idx) {
                    match self.path_piece(world, idx, started) {
                        Ok(piece) => taken.snapshot.pieces.push(piece),
                        Err(stand_in) => {
                            taken.loading += 1;
                            taken.snapshot.pieces.extend(stand_in);
                        }
                    }
                }
            }
            taken.next = end;
            if started.elapsed() >= budget {
                break;
            }
        }
        let spent = started.elapsed();
        taken.spent += spent;
        taken.longest = taken.longest.max(spent);
        taken.frames += 1;
        taken.next >= taken.candidates.len()
    }

    /// Object `idx` at its highest level when it is held, else as drawn.
    fn path_piece(&self, world: &World, idx: usize, now: Instant) -> Result<Piece, Option<Piece>> {
        let (Some(g), Some(o)) = (self.gpu.get(idx), world.objects.get(idx)) else {
            return Err(None);
        };
        let held = self
            .path_detail
            .held
            .get(&idx)
            .filter(|(id, _)| *id == o.full_id)
            .and_then(|(_, key)| Some((*key, self.geom_ready(key)?)));
        if let Some((key, shape)) = held
            && let Some((pos, rot, _)) = Self::object_transform(world, idx, now, 0)
        {
            let model = self.drawn_model(g, o, world.visual_scale_at(idx, now), Some(key), pos, rot);
            return Ok(Piece { shape, model });
        }
        if let Some((model, shape)) = self.drawn_geometry(world, idx, now) {
            return Ok(Piece { shape, model });
        }
        let small = o.scale.is_finite() && o.scale.max_element() <= STAND_IN;
        Err(Self::object_transform(world, idx, now, 0)
            .filter(|_| small)
            .map(|(pos, rot, _)| Piece {
                shape: Arc::new(UnitBox),
                model: Mat4::from_scale_rotation_translation(o.scale, rot, pos),
            }))
    }

    /// Hold the highest level of the solid objects around `at` (our avatar
    /// on a planned walk), the nearest first, and release the others.
    pub fn update_path_detail(&mut self, world: &World, at: Option<Vec3>) {
        let Some(at) = at else {
            self.release_path_detail();
            return;
        };
        if self
            .path_detail
            .refreshed
            .is_some_and(|f| self.frame.wrapping_sub(f) < REFRESH_FRAMES)
        {
            return;
        }
        let started = Instant::now();
        self.path_detail.refreshed = Some(self.frame);
        let mut candidates = Vec::new();
        let range = Vec3::splat(HOLD_RANGE);
        self.pick.box_candidates(at - range, at + range, &mut candidates);
        let mut near: Vec<(f32, usize)> = candidates
            .into_iter()
            .filter(|&idx| self.walk_solid(world, idx))
            .map(|idx| (self.gpu[idx].center.distance(at) - self.gpu[idx].radius, idx))
            .collect();
        near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut wanted = Vec::new();
        let mut bytes = 0;
        for (_, idx) in near.into_iter().take(HOLD_OBJECTS) {
            let Some(o) = world.objects.get(idx) else { continue };
            let Some(key) = Self::object_geom_key(o, 3) else {
                continue;
            };
            if let Some(g) = self.geom_ready(&key) {
                let faces = g.pick_faces.iter().flatten();
                let weight = faces.map(|f| f.positions.len() * 64 + f.indices.len() * 4).sum();
                self.path_detail.weights.insert(key, weight);
            }
            bytes += self.path_detail.weights.get(&key).copied().unwrap_or(PENDING_BYTES);
            if bytes > HOLD_BYTES {
                break;
            }
            wanted.push((idx, (o.full_id, key)));
        }
        let kept: HashMap<usize, (Uuid, GeomKey)> = wanted.iter().copied().collect();
        let mut held = std::mem::take(&mut self.path_detail.held);
        held.retain(|idx, h| {
            // (a cleared cache entry lost its reference: taken again below)
            let known = self.geoms.contains_key(&h.1);
            let keep = known && kept.get(idx) == Some(h);
            if known && !keep {
                self.geom_unref(h.1);
            }
            keep
        });
        let mut new = 0;
        for (idx, (id, key)) in wanted {
            if new < HOLD_NEW
                && !held.contains_key(&idx)
                && let Some(o) = world.objects.get(idx)
            {
                new += 1;
                // (after what is drawn: nothing waits for it)
                self.request_geom(key, o, || MeshNeed {
                    px: 1.0,
                    own: false,
                    high: Default::default(),
                });
                if self.geoms.contains_key(&key) {
                    self.geom_ref(key);
                    held.insert(idx, (id, key));
                }
            }
        }
        self.path_detail.held = held;
        self.path_detail.longest = self.path_detail.longest.max(started.elapsed());
    }

    /// The longest refresh of what the walk holds, for the log.
    pub fn path_detail_longest(&self) -> Duration {
        self.path_detail.longest
    }

    pub(super) fn release_path_detail(&mut self) {
        for (_, (_, key)) in std::mem::take(&mut self.path_detail.held) {
            self.geom_unref(key);
        }
        self.path_detail.refreshed = None;
        self.path_detail.weights.clear();
        self.path_detail.longest = Duration::ZERO;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pathing::{Outcome, plan};
    use std::sync::atomic::AtomicBool;

    /// A pane at x = 3 across the way, from y -0.5 to 0.5 and z 49.5 to
    /// 50.5, over flat land at 49.4.
    fn pane() -> (World, Scene, usize) {
        let (mut world, mut scene, front, back) = super::super::picking::tests::scene_with_two_objects();
        for idx in [front, back] {
            world.objects.get_mut(idx).expect("object").update_flags = 0;
        }
        world.objects.get_mut(front).expect("pane").scale = Vec3::new(1.0, 6.0, 1.0);
        world.objects.get_mut(back).expect("other").position.y = 90.0;
        for (idx, y) in [(front, 0.0), (back, 90.0)] {
            scene.gpu[idx].center = Vec3::new(3.0, y, 50.0);
            scene.gpu[idx].radius = 4.0;
            scene.pick.set(idx, hover::PickEntry::of(&scene.gpu[idx]));
        }
        (world, scene, front)
    }

    fn request() -> Request {
        Request {
            generation: 7,
            start: Vec3::new(0.0, 0.0, 49.4),
            goal: Vec3::new(6.0, 0.0, 49.4),
            slack: 0.5,
            arrive: 0.5,
            height: 1.9,
            keep: Vec::new(),
            trail: Vec::new(),
            blocked: Vec::new(),
            been: Vec::new(),
            heading: None,
            wide: false,
            keep_partly: false,
        }
    }

    fn take(world: &World, scene: &Scene) -> Snapshot {
        let mut taken = scene.begin_path_snapshot(world, request());
        assert_eq!(taken.generation(), 7);
        while !scene.continue_path_snapshot(world, &mut taken, Duration::ZERO) {}
        let mut snapshot = taken.finish();
        // (the demo's land is elsewhere: flat ground under the pane)
        snapshot.lands = vec![Land {
            corner: Vec2::splat(-64.0),
            size: Vec2::splat(128.0),
            x0: 0,
            y0: 0,
            width: 128,
            heights: vec![49.4; 128 * 128],
            water: None,
            refused: None,
        }];
        snapshot
    }

    fn route(world: &World, scene: &Scene) -> Outcome {
        plan(&take(world, scene), &AtomicBool::new(false))
    }

    #[test]
    fn an_invisible_wall_is_solid_and_a_phantom_or_worn_one_is_not() {
        let (mut world, mut scene, front) = pane();
        assert!(matches!(route(&world, &scene), Outcome::Route { .. }), "a wall");
        for f in &mut scene.gpu[front].faces {
            f.te_alpha = 0.0;
            f.pass = super::super::Pass::Hidden;
        }
        assert!(
            scene.visible_triangles(&world, front, Instant::now()).is_some_and(|t| t.is_empty()),
            "nothing of it shows"
        );
        assert!(matches!(route(&world, &scene), Outcome::Route { .. }), "an invisible wall");
        world.objects.get_mut(front).expect("pane").update_flags = crate::build::edits::FLAGS_PHANTOM;
        assert!(matches!(route(&world, &scene), Outcome::Direct { .. }), "a phantom one");
        world.objects.get_mut(front).expect("pane").update_flags = 0;
        for hide in [
            (|g: &mut ObjGpu| g.hud = true) as fn(&mut ObjGpu),
            |g| g.rigged = true,
            |g| g.owner_avatar = Some(0),
        ] {
            let (world, mut scene, front) = pane();
            hide(&mut scene.gpu[front]);
            assert!(matches!(route(&world, &scene), Outcome::Direct { .. }));
        }
    }

    #[test]
    fn the_level_held_does_not_follow_the_camera() {
        let (world, mut scene, front) = pane();
        let high = Scene::object_geom_key(world.objects.get(front).expect("pane"), 3).expect("prim");
        let drawn = scene.gpu[front].geom.expect("drawn");
        let shape = scene.geom_ready(&drawn).expect("ready");
        scene.geom_insert(high, GeomState::Ready(shape));
        let at = Vec3::new(1.0, 0.0, 50.3);
        scene.update_path_detail(&world, Some(at));
        assert_eq!(scene.geoms[&high].refs, 1);
        scene.frame += REFRESH_FRAMES;
        scene.update_path_detail(&world, Some(at));
        assert_eq!(scene.geoms[&high].refs, 1, "held once");
        // the camera draws a level that is not built yet
        scene.gpu[front].geom = None;
        assert!(matches!(route(&world, &scene), Outcome::Route { .. }));
        scene.update_path_detail(&world, None);
        assert_eq!(scene.geoms[&high].refs, 0);
        assert!(scene.path_detail.held.is_empty());
    }

    #[test]
    fn a_small_object_still_loading_stands_for_its_box() {
        let (mut world, mut scene, front) = pane();
        scene.gpu[front].geom = None;
        assert!(matches!(route(&world, &scene), Outcome::Direct { .. }), "6 m wide: left out");
        world.objects.get_mut(front).expect("pane").scale.y = 3.0;
        assert!(matches!(route(&world, &scene), Outcome::Route { .. }));
    }
}
