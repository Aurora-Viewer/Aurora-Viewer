// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] newview/llface.cpp, newview/llviewertexturelist.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/app_settings/cloud.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Firestorm] newview/llfloater360capture.cpp,
//   newview/llfloater360capture.h, newview/llviewercamera.cpp,
//   newview/llviewerobject.cpp, newview/llviewerobject.h,
//   newview/llviewerpartsim.cpp, newview/llviewerpartsim.h,
//   newview/llviewerpartsource.h, newview/llviewerregion.cpp,
//   newview/llviewerregion.h, newview/llvopartgroup.cpp,
//   newview/llvopartgroup.h, newview/llwind.cpp, newview/llwind.h,
//   newview/llworld.cpp, newview/llworld.h, newview/pipeline.h
//     Copyright (C) 2010-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/particleeditor.cpp
//     Copyright (C) 2011, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/llviewerpartsource.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Particle sources attached to objects: simulation (aurora_prim::particles)
//! and per-frame instance lists for the renderer.

use super::texture_importance::{texture_pixels, texture_pixels_bound};
use super::textures::{TexSource, TextureStreamer};
use super::{CullView, Scene};
use crate::frame_profile::{Part, Parts};
use crate::world::World;
use aurora_net::objects::ParticleUpdate;
use aurora_prim::particles::{self as ps, ParticleSim, ParticleSource, SourceContext};
use aurora_render::{ParticleInstance, Renderer, particle_flags};
use glam::Vec3;
use std::collections::HashMap;
use std::time::Instant;
use uuid::Uuid;

struct Source {
    ps: ParticleSource,
    /// Loading cloud of an avatar (not an object's particle system).
    cloud: bool,
    owner: Uuid,
    object: Uuid,
    /// The object (or avatar) whose place it follows: its own key, except for
    /// the particle editor's preview (`ParticleManager::set_preview`).
    emitter: Uuid,
}

#[derive(Default)]
struct ParticleImage {
    /// The streamer's reference is taken.
    held: bool,
    /// What this frame draws it with (`picture`), and its place in
    /// `ParticleManager::covered`; `None` when no particle of the frame has
    /// met it yet.
    drawn: Option<((u32, u32), usize)>,
}

/// The slot a particle samples and the `particle_flags` it adds: its picture,
/// or the soft dot of a particle that has none to show. Port of the image
/// choice of LLViewerObject::unpackParticleSource (Second Life viewer,
/// indra/newview/llviewerobject.cpp, originally LGPL 2.1): a null id alone
/// takes the default image, "Blank" is a picture like another.
fn picture(slot: Option<u32>) -> (u32, u32) {
    match slot {
        Some(slot) => (slot, 0),
        None => (aurora_render::textures::WHITE, particle_flags::DOT),
    }
}

/// The cameras that show the particles, for the sizes of their textures.
pub struct ParticleViews {
    /// The main camera, then the second one while its window shows our
    /// avatar (app/second_camera.rs): each with its own frustum alone
    /// (`CullView::second` is None).
    pub views: [Option<CullView>; 2],
    /// False while the particles are hidden (World overlays): simulated, but
    /// nothing of them shows.
    pub drawn: bool,
    /// The streamer lets what is near the camera ask for more than its size
    /// on screen (`TextureStreamer::boosts`).
    pub boost: bool,
}

/// The most a texture that no camera sees asks for: behind the camera it is
/// already there when the camera turns round, not sharp yet.
const UNSEEN_PIXELS: f32 = 128.0;

/// How large the particles of one texture are, for the detail it is loaded
/// at: the largest of them all, whatever source they come from.
///
/// Each particle is measured as LLViewerTextureList::updateImageDecodePriority
/// (indra/newview/llviewertexturelist.cpp) and LLFace::calcPixelArea
/// (indra/newview/llface.cpp) of the Second Life viewer measure a face
/// (`texture_importance`), on the sphere around the particle itself. That
/// viewer takes the box of the whole group of particles there, for want of a
/// size per particle ("over approximates size", its comment says), and the
/// largest size of all for a texture on more than 1024 faces: a wide cloud of
/// small particles asks for more than any of them shows. (The virtual size
/// that LLVOPartGroup::updateGeometry, indra/newview/llvopartgroup.cpp, gives
/// each face, area / distance² x 10, is not the one the detail follows.)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Covered {
    /// Pixels of the largest one in view.
    seen: f32,
    /// Pixels the largest one out of view would cover.
    away: f32,
}

impl Covered {
    /// A particle within the sphere (`c`, `r`). Thousands each frame: most
    /// are left out by the bound, once a larger one was measured.
    #[inline]
    fn add(&mut self, cameras: &ParticleViews, (c, r): (Vec3, f32)) {
        for view in cameras.views.iter().flatten() {
            let bound = texture_pixels_bound(view, c, r);
            if bound <= self.seen {
                continue;
            }
            if cameras.drawn && view.sphere_visible(c, r) {
                self.seen = self.seen.max(texture_pixels(view, c, r, cameras.boost));
            } else if bound > self.away {
                self.away = self.away.max(texture_pixels(view, c, r, false));
            }
        }
    }

    /// What the texture is loaded for (`TextureStreamer::note_usage_unseen`).
    /// Never 0, which means out of use: a particle can start from nothing
    /// and grow.
    fn wanted(&self) -> f32 {
        self.seen.max(self.away.min(UNSEEN_PIXELS)).max(1.0)
    }

    /// What shows of it (`TextureStreamer::note_usage`), for its share of
    /// the memory: not the size of a larger one that no camera sees.
    fn shown(&self) -> Option<f32> {
        (self.seen > 0.0).then_some(self.seen)
    }
}

/// Key of the particle editor's preview source of `object`, beside the
/// object's own source (ParticleEditor::updateParticles adds a separate
/// LLViewerPartSourceScript to the prim).
fn preview_key(object: Uuid) -> Uuid {
    Uuid::from_u128(object.as_u128() ^ 0x5041_5254_4943_4c45_5f50_5245_5649_4557)
}

/// Captured at the press, before asynchronous object-depth readback. Retain
/// identity even if the particle moves or its emitter leaves the object store.
#[derive(Clone, Copy, Debug)]
pub struct ParticleHit {
    pub source: Uuid,
    pub object: Uuid,
    pub owner: Uuid,
    pub point: Vec3,
    pub distance: f32,
}

impl ParticleHit {
    pub fn before_surface(&self, ray: (Vec3, Vec3), surface: Option<Vec3>) -> bool {
        surface.is_none_or(|point| self.distance <= (point - ray.0).dot(ray.1) + 0.001)
    }
}

impl Source {
    fn update(&mut self, dt: f32, ctx: &SourceContext, budget: &mut usize, world: &World) {
        self.ps.update_with_wind(dt, ctx, budget, |position| wind_at(world, position));
    }
}

/// LLViewerPartGroup::getRegion / updateParticles: use the region containing
/// the particle, even after it drifts away from its source or the source dies.
/// LLWind::getVelocity's interpolation and factor of two are in WindGrid.
fn wind_at(world: &World, position: Vec3) -> Vec3 {
    for region in world.regions.values() {
        let Some(offset) = world.region_offset(region.handle) else {
            continue;
        };
        let local = position - offset;
        if local.x >= 0.0 && local.y >= 0.0 && local.x < region.heightmap.size_x as f32 && local.y < region.heightmap.size_y as f32 {
            return region.wind.velocity(local, region.heightmap.size_x as f32);
        }
    }
    // LLViewerPartGroup falls back to the agent's region when no region
    // contains the group. WindGrid keeps its clamped/wrapped coordinates.
    world
        .main_region
        .and_then(|handle| world.regions.get(&handle))
        .map_or(Vec3::ZERO, |region| region.wind.velocity(position, region.heightmap.size_x as f32))
}

/// Loading cloud: Firestorm's app_settings/cloud.xml motion, in Aurora's
/// colors (violet to turquoise), on the default soft particle.
fn cloud_data(avatar: Uuid) -> ps::PartSysData {
    let mut d = ps::PartSysData {
        pattern: ps::LL_PART_SRC_PATTERN_ANGLE_CONE,
        max_age: 0.0,
        inner_angle: std::f32::consts::PI,
        outer_angle: 0.0,
        burst_rate: 0.02,
        burst_part_count: 1,
        burst_radius: 0.3,
        burst_speed_min: 0.1,
        burst_speed_max: 1.0,
        target_id: avatar,
        ..Default::default()
    };
    d.part.max_age = 4.0;
    d.part.start_color = [0.545, 0.361, 0.965, 0.1];
    d.part.end_color = [0.369, 0.918, 0.831, 0.9];
    d.part.start_scale = glam::Vec2::splat(0.8);
    d.part.end_scale = glam::Vec2::splat(0.02);
    d.part.flags = ps::LL_PART_EMISSIVE_MASK | ps::LL_PART_INTERP_COLOR_MASK | ps::LL_PART_INTERP_SCALE_MASK | ps::LL_PART_TARGET_POS_MASK;
    d
}

#[derive(Default)]
pub struct ParticleManager {
    sources: HashMap<Uuid, Source>,
    /// One streamer reference per image used by the current particle list.
    images: HashMap<Uuid, ParticleImage>,
    /// The size of each of those images this frame (reused).
    covered: Vec<(Uuid, Covered)>,
    property_owners: HashMap<Uuid, Uuid>,
    seed: u64,
    /// The limit shared between the sources: their walk order and their
    /// share of each burst (LLViewerPartSim).
    sim: ParticleSim,
    /// The sources' keys, for this frame's walk (reused).
    walk_tmp: Vec<Uuid>,
    /// The frame's instances in source order, and their back to front
    /// order (reused).
    inst_tmp: Vec<ParticleInstance>,
    order_tmp: Vec<u64>,
    /// Objects whose update carried a particle system change (reused).
    changed_tmp: Vec<usize>,
    /// The prim the particle editor previews on: its own system is hidden
    /// meanwhile, so that what shows is what the editor sets.
    preview: Option<Uuid>,
    pub live: usize,
    /// The world's origin the positions were last relative to, and its
    /// regions then: handle, where the region begins from that origin, its
    /// size (`follow_world`).
    origin: Option<(u32, u32)>,
    regions: Vec<(u64, Vec3, glam::Vec2)>,
}

fn to_u8(c: f32) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// LLViewerCamera::getPixelMeterRatio (indra/newview/llviewercamera.cpp,
/// originally LGPL 2.1): pixels per metre at 1 m for a view `height` pixels
/// tall, at the default vertical field of view `fov_y` (CameraAngle), not a
/// zoomed one.
pub fn pixel_meter_ratio(height: f32, fov_y: f32) -> f32 {
    height / (2.0 * (fov_y * 0.5).tan())
}

/// Sort key of an instance: ascending keys go from the farthest to the
/// nearest (`distance_sq` to the eye), then by `index` (source order) so
/// that two particles at the same distance keep their order from a frame to
/// the next. The bits of a positive float order like the float.
fn far_first_key(distance_sq: f32, index: usize) -> u64 {
    let d = if distance_sq.is_nan() { 0.0 } else { distance_sq.max(0.0) };
    ((!d.to_bits() as u64) << 32) | index as u64
}

impl ParticleManager {
    pub fn on_properties(&mut self, props: &[aurora_net::build::ObjectProps]) {
        for props in props {
            if !props.owner_id.is_nil() {
                self.property_owners.insert(props.object_id, props.owner_id);
            }
        }
    }
    /// LLViewerObject::isParticleSource excludes expired emitters even
    /// while their last particles are fading and their PSBlock is retained.
    pub fn beacon_source(&self, id: &Uuid) -> bool {
        self.sources.get(id).is_some_and(|s| !s.cloud && s.ps.is_emitting())
    }

    /// Clouds around the avatars still loading; the others stop emitting.
    pub fn sync_clouds(&mut self, avatars: &[Uuid]) {
        for (id, s) in self.sources.iter_mut() {
            if s.cloud && !avatars.contains(id) {
                s.ps.stop();
            }
        }
        for id in avatars {
            if self.sources.contains_key(id) {
                continue;
            }
            self.seed = self.seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
            self.sources.insert(
                *id,
                Source {
                    ps: ParticleSource::new(cloud_data(*id), self.seed ^ id.as_u128() as u64),
                    cloud: true,
                    owner: Uuid::nil(),
                    object: *id,
                    emitter: *id,
                },
            );
        }
    }

    /// The clouds of `avatars` go at once, their particles too (the rez
    /// effect draws those avatars instead).
    pub fn drop_clouds(&mut self, avatars: &[Uuid]) {
        for id in avatars {
            if self.sources.get(id).is_some_and(|s| s.cloud) {
                self.sources.remove(id);
            }
        }
    }

    /// Particle system of an object (render cost).
    pub fn source_data(&self, id: &Uuid) -> Option<&aurora_prim::particles::PartSysData> {
        self.sources.get(id).map(|s| s.ps.data())
    }

    pub fn emitter(&self, object: Uuid) -> Option<Uuid> {
        self.sources
            .values()
            .find(|s| s.object == object && !s.cloud && (s.ps.is_emitting() || !s.ps.particles().is_empty()))
            .map(|s| s.owner)
    }

    /// Particles alive from what the avatar `avatar` wears, and the share of
    /// each burst the sources make now (AURORA_DEMO_PARTICLES=crowd's log).
    pub(crate) fn worn_particles(&self, world: &World, avatar: Uuid) -> (usize, f32) {
        let local = world
            .objects
            .index_of_uuid(&avatar)
            .and_then(|i| world.objects.get(i))
            .map(|o| o.key.local_id);
        let worn = self
            .sources
            .values()
            .filter(|s| {
                !s.cloud
                    && world
                        .objects
                        .index_of_uuid(&s.object)
                        .and_then(|i| world.objects.get(i))
                        .is_some_and(|o| Some(o.parent_id) == local)
            })
            .map(|s| s.ps.particles().len())
            .sum();
        (worn, self.sim.burst_rate())
    }

    pub(crate) fn owner_particle_count(&self, owner: Uuid) -> usize {
        self.sources
            .values()
            .filter(|s| !s.cloud && s.owner == owner)
            .map(|s| s.ps.particles().len())
            .sum()
    }

    /// The particle a right click lands on (LLPipeline::
    /// lineSegmentIntersectParticle, LLVOPartGroup::lineSegmentIntersect):
    /// the source object of the nearest live particle the ray `origin` +
    /// t·`dir` crosses for t in 0..`max`. Use particle_vs geometry, including
    /// velocity-aligned quads and ribbons. Clouds/HUD particles are excluded.
    #[cfg(test)]
    pub fn pick(&self, ray: (Vec3, Vec3), view: (Vec3, Vec3, Vec3), max: f32) -> Option<ParticleHit> {
        self.pick_all(ray, view, max).into_iter().next()
    }

    pub fn pick_all(&self, ray: (Vec3, Vec3), view: (Vec3, Vec3, Vec3), max: f32) -> Vec<ParticleHit> {
        let (origin, dir) = ray;
        let Some(dir) = dir.try_normalize() else { return Vec::new() };
        let mut hits = Vec::new();
        for (id, s) in &self.sources {
            if s.cloud {
                continue;
            }
            let mut best: Option<ParticleHit> = None;
            for p in s.ps.particles() {
                if p.flags & ps::LL_PART_HUD != 0 {
                    continue;
                }
                let Some(t) = pick_distance(p, origin, dir, view) else {
                    continue;
                };
                if t <= max && best.is_none_or(|hit| t < hit.distance) {
                    best = Some(ParticleHit {
                        source: *id,
                        object: s.object,
                        owner: s.owner,
                        point: origin + dir * t,
                        distance: t,
                    });
                }
            }
            if let Some(hit) = best {
                hits.push(hit);
            }
        }
        hits.sort_by(|a, b| a.distance.total_cmp(&b.distance).then_with(|| a.source.cmp(&b.source)));
        let mut objects = std::collections::HashSet::new();
        hits.retain(|hit| objects.insert(hit.object));
        hits.truncate(128);
        hits
    }

    /// Build › Edit particles: show `system` on the prim `object` (local
    /// only, nothing is sent), or stop showing it with `None`. Called every
    /// frame with the editor's state; a change of parameters keeps the
    /// particles already out, as an object update would.
    /// ParticleEditor::updateParticles / clearParticles
    /// (indra/newview/particleeditor.cpp, originally LGPL 2.1).
    pub fn set_preview(&mut self, wanted: Option<(Uuid, ps::PartSysData)>) {
        let object = wanted.map(|(object, _)| object);
        let previous = self.preview;
        if let Some(old) = previous.filter(|old| Some(*old) != object)
            && let Some(s) = self.sources.get_mut(&preview_key(old))
        {
            // closed or moved to another prim: its particles go at once
            s.ps.stop();
            s.ps.clear_particles();
        }
        self.preview = object;
        let Some((object, data)) = wanted else { return };
        let key = preview_key(object);
        if let Some(s) = self.sources.get_mut(&key) {
            // the Legacy editor makes a fresh source on every change and on
            // opening: the source clock starts again, and a source max age
            // then runs out once and stays out, as the injected script's
            // does. An expired preview is never restarted on its own.
            if s.ps.data() != &data || previous != Some(object) {
                s.ps.stop();
                s.ps.set_data(data);
            }
            return;
        }
        self.seed = self.seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        self.sources.insert(
            key,
            Source {
                ps: ParticleSource::new(data, self.seed ^ key.as_u128() as u64),
                cloud: false,
                owner: Uuid::nil(),
                object,
                emitter: object,
            },
        );
    }

    /// The particles follow the world from a frame to the next. Their
    /// positions are relative to the agent's region: when that region
    /// changes (a border crossed, a teleport), they are moved to keep their
    /// place in the world, as LLWorld::shiftRegions does through
    /// LLViewerPartSim::shift (indra/newview/llworld.cpp,
    /// llviewerpartsim.cpp); left where they were, the particles of the
    /// place left showed around the avatar at its arrival. And the
    /// particles in a region that left the world go with it at once, as
    /// with LLViewerPartSim::cleanupRegion (called by ~LLViewerRegion,
    /// llviewerregion.cpp): they no longer count in the limit of the
    /// place of arrival. (After a teleport the region left stays until its
    /// simulator closes it: until then its particles are far away, where
    /// the new origin put them.)
    fn follow_world(&mut self, world: &World) {
        let Some(origin) = world.main_origin() else {
            return;
        };
        if let Some(old) = self.origin.replace(origin)
            && old != origin
        {
            let shift = Vec3::new(
                (old.0 as f64 - origin.0 as f64) as f32,
                (old.1 as f64 - origin.1 as f64) as f32,
                0.0,
            );
            for s in self.sources.values_mut() {
                s.ps.shift(shift);
            }
            for (_, min, _) in &mut self.regions {
                *min += shift;
            }
        }
        let gone: Vec<(Vec3, glam::Vec2)> = self
            .regions
            .iter()
            .filter(|(handle, ..)| !world.regions.contains_key(handle))
            .map(|&(_, min, size)| (min, size))
            .collect();
        if !gone.is_empty() {
            let in_one_gone = |at: Vec3| {
                gone.iter()
                    .any(|(min, size)| at.x >= min.x && at.y >= min.y && at.x < min.x + size.x && at.y < min.y + size.y)
            };
            for s in self.sources.values_mut() {
                s.ps.remove_particles(in_one_gone);
            }
        }
        self.regions.clear();
        self.regions.extend(world.regions.values().filter_map(|region| {
            let size = glam::Vec2::new(region.heightmap.size_x as f32, region.heightmap.size_y as f32);
            Some((region.handle, world.region_offset(region.handle)?, size))
        }));
    }

    /// Release every source and image (logout).
    pub fn clear(&mut self, textures: &mut TextureStreamer) {
        self.sources.clear();
        for (image, _) in self.images.drain() {
            textures.release(&image);
        }
        self.live = 0;
        self.property_owners.clear();
        self.preview = None;
        self.origin = None;
        self.regions.clear();
    }

    /// Apply object updates, simulate and build the sorted instance list.
    /// `frozen`: the photo mode holds the world still (issue #1154). The
    /// objects' particles get no time and no source emits, a script's new
    /// system included (LLFloater360Capture::freezeWorld calls
    /// LLViewerPartSim::enable(false), whose zero particle count makes
    /// shouldAddPart refuse every new particle; llviewerpartsim.cpp,
    /// originally LGPL 2.1). The avatars' loading clouds go on, like the
    /// rez effects. `paused`: the 3D drawing is paused (gaming mode,
    /// busy_pause.rs): the object updates still set up and stop the
    /// systems, nothing is simulated nor listed, and the particles go on
    /// from where they were once the world is drawn again.
    /// `pixel_meter_ratio`: the camera's ([`pixel_meter_ratio`]), for the
    /// sources' throttle by distance; `second`: the second camera's position
    /// and ratio, while its window shows our avatar (it draws the same
    /// particles). `cameras`: the same two, for the detail of the textures.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        renderer: &mut Renderer,
        textures: &mut TextureStreamer,
        world: &mut World,
        dt: f32,
        frozen: bool,
        paused: bool,
        eye: Vec3,
        second: Option<(Vec3, f32)>,
        cameras: &ParticleViews,
        pixel_meter_ratio: f32,
        max_particles: usize,
        draw_distance: f32,
        attached: bool,
        filters: &crate::world::particle_filters::ParticleFilters,
        out: &mut Vec<ParticleInstance>,
        parts: &mut Parts,
    ) {
        let t = Instant::now();
        out.clear();
        self.follow_world(world);
        // ---- particle system changes carried by object updates: the store
        // lists those objects (no walk over every object each frame), taken
        // in slot order so that the sources keep the seeds a walk gave them
        let mut changed = std::mem::take(&mut self.changed_tmp);
        world.objects.take_particle_changes(&mut changed);
        changed.sort_unstable();
        for &idx in &changed {
            let object = world
                .objects
                .get(crate::build::root_of(world, idx))
                .map(|o| o.full_id)
                .unwrap_or_default();
            let Some(o) = world.objects.get_mut_untracked(idx) else {
                continue;
            };
            let Some(update) = o.particle_update.take() else {
                continue;
            };
            let data = match update {
                ParticleUpdate::Set(bytes) => ps::parse(&bytes),
                _ => None,
            };
            match (data, self.sources.get_mut(&o.full_id)) {
                (Some(d), Some(s)) => s.ps.set_data(d),
                (Some(d), None) => {
                    self.seed = self.seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
                    self.sources.insert(
                        o.full_id,
                        Source {
                            ps: ParticleSource::new(d, self.seed ^ o.full_id.as_u128() as u64),
                            cloud: false,
                            owner: o.owner_id,
                            object,
                            emitter: o.full_id,
                        },
                    );
                }
                (None, Some(s)) => s.ps.stop(),
                (None, None) => {}
            }
        }
        changed.clear();
        self.changed_tmp = changed;
        let t = parts.lap(Part::ParamsPartSources, t);
        if max_particles == 0 {
            self.clear(textures);
            return;
        }
        if paused {
            return;
        }

        // ---- simulate
        let now = Instant::now();
        let dt = dt.clamp(0.0, ps::MAX_PARTICLE_DT);
        let live: usize = self.sources.values().map(|s| s.ps.particles().len()).sum();
        let mut budget = max_particles.saturating_sub(live);
        let mut dead = Vec::new();
        let previewed = self.preview;
        // the limit is shared as LLViewerPartSim::updateSimulation shares it
        // (ParticleSim): the walk starts at a random source, in a random
        // direction, and every source makes the same share of its bursts.
        // Walked in the map's order, the same sources took every free place
        // in a busy place, frame after frame (#4558).
        // (no throttle by distance without a view: a minimised window would
        // otherwise stop every source)
        let camera = (pixel_meter_ratio.is_finite() && pixel_meter_ratio > 0.0).then_some((eye, pixel_meter_ratio));
        let second = second.filter(|(_, ratio)| ratio.is_finite() && *ratio > 0.0);
        let throttle = self.sim.throttle(camera, second);
        let mut walk = std::mem::take(&mut self.walk_tmp);
        walk.clear();
        walk.extend(self.sources.keys().copied());
        for i in self.sim.walk(walk.len()) {
            let id = &walk[i];
            let Some(s) = self.sources.get_mut(id) else {
                continue;
            };
            let idx = world.objects.index_of_uuid(&s.emitter);
            if let Some(object) = idx
                .and_then(|i| world.objects.get(crate::build::root_of(world, i)))
                .map(|o| o.full_id)
            {
                s.object = object;
            }
            if let Some(owner) = idx.and_then(|i| world.objects.get(i)).map(|o| o.owner_id).filter(|id| !id.is_nil()) {
                s.owner = owner;
            } else if let Some(owner) = self.property_owners.get(&s.emitter).or_else(|| self.property_owners.get(&s.object)) {
                s.owner = *owner;
            }
            let blocked = (!s.cloud && filters.hides(s.object, s.owner))
                || previewed == Some(*id)
                || world.particles_blocked(&s.owner)
                || idx.is_some_and(|idx| !world.parcel_object_visible(idx) || !crate::snapshot::isolate::object_visible(world, idx))
                // RenderAttachedParticles off: what avatars wear emits
                // nothing (LLViewerPartSim::updateSimulation, isAttachment)
                || (!attached && idx.and_then(|i| world.objects.get(i)).is_some_and(|o| o.is_attachment()));
            if blocked {
                // Clear existing particles too, even if the emitter has gone
                // out of view. Local filters must take effect immediately.
                s.ps.clear_particles();
            }
            // (a source's clock does not run while frozen: without this,
            // a new one would burst at every frame, LL's first run)
            let held = frozen && !s.cloud;
            let dt = if held { 0.0 } else { dt };
            let transform = idx.and_then(|i| Scene::object_transform(world, i, now, 0));
            let Some((pos, rot, hud)) = transform else {
                // object gone: stop emitting, let the particles live out
                s.ps.stop();
                let mut none = 0;
                s.update(dt, &SourceContext::default(), &mut none, world);
                if s.ps.is_dead() {
                    dead.push(*id);
                }
                continue;
            };
            if hud {
                continue;
            }
            let target = {
                let t = s.ps.data().target_id;
                if t.is_nil() {
                    None
                } else {
                    world
                        .objects
                        .index_of_uuid(&t)
                        .and_then(|ti| Scene::object_transform(world, ti, now, 0))
                        .map(|(p, _, _)| p)
                }
            };
            let ctx = SourceContext {
                pos,
                rot,
                vel: Vec3::ZERO,
                target,
                wind: Vec3::ZERO,
                throttle,
            };
            // sources beyond the draw distance, or of a blocked owner
            // (LLViewerPartSourceScript, flagParticles), keep simulating but do not emit
            if blocked || held || pos.distance(eye) > draw_distance {
                let mut none = 0;
                s.update(dt, &ctx, &mut none, world);
            } else {
                s.update(dt, &ctx, &mut budget, world);
            }
            if s.ps.is_dead() {
                dead.push(*id);
            }
        }
        self.walk_tmp = walk;
        for id in dead {
            self.sources.remove(&id);
        }
        // the shares of the next frames follow the particles now alive
        let alive: usize = self.sources.values().map(|s| s.ps.particles().len()).sum();
        self.sim.end_frame(alive, max_particles);
        let t = parts.lap(Part::ParamsPartSim, t);

        // ---- instances, back to front
        self.list(eye, cameras, world.rlva.camera_texture(), |texture, held| {
            if !held {
                textures.acquire(renderer, *texture, TexSource::Asset);
            }
            textures.particle_slot(texture)
        });
        // each texture at the size of its largest particle, within the
        // maximum resolution and what memory pressure leaves; one out of
        // view keeps what it has for a while (as the faces behind the
        // camera)
        for (texture, covered) in &self.covered {
            if let Some(px) = covered.shown() {
                textures.note_usage(texture, px);
            }
            textures.note_usage_unseen(texture, covered.wanted());
            textures.note_usage_away(texture, covered.away);
        }
        self.images.retain(|texture, image| {
            if image.drawn.is_none() {
                textures.release(texture);
            }
            image.drawn.is_some()
        });
        self.live = self.inst_tmp.len();
        // the order is sorted as plain integers (8 bytes each, not the
        // 48-byte instances), then the instances are gathered
        self.order_tmp.sort_unstable();
        out.extend(self.order_tmp.iter().map(|k| self.inst_tmp[(k & 0xFFFF_FFFF) as usize]));
        parts.lap(Part::ParamsPartList, t);
    }

    /// The instances of the live particles in source order, their back to
    /// front order, and how large each texture is on them (`covered`).
    /// `image` acquires a texture unless it is already held, and gives the
    /// slot of its picture once it has one to show: asked once per texture.
    fn list(&mut self, eye: Vec3, cameras: &ParticleViews, forced_image: Option<Uuid>, mut image: impl FnMut(&Uuid, bool) -> Option<u32>) {
        self.inst_tmp.clear();
        self.order_tmp.clear();
        self.covered.clear();
        for image in self.images.values_mut() {
            image.drawn = None;
        }
        for s in self.sources.values() {
            let (mut last_texture, mut drawn, mut place) = (Uuid::nil(), picture(None), None);
            for p in s.ps.particles() {
                if p.flags & ps::LL_PART_HUD != 0 {
                    continue;
                }
                let mut flags = 0;
                if p.is_emissive() {
                    flags |= particle_flags::EMISSIVE;
                }
                if p.blend_dst == ps::LL_PART_BF_ONE {
                    flags |= particle_flags::ADDITIVE;
                }
                let Some(quad) = geometry(p) else {
                    continue;
                };
                let texture = forced_image.unwrap_or(p.texture);
                if texture != last_texture {
                    last_texture = texture;
                    (drawn, place) = if texture.is_nil() {
                        (picture(None), None)
                    } else {
                        let used = self.images.entry(texture).or_default();
                        let (drawn, place) = *used.drawn.get_or_insert_with(|| {
                            self.covered.push((texture, Covered::default()));
                            (
                                picture(image(&texture, std::mem::replace(&mut used.held, true))),
                                self.covered.len() - 1,
                            )
                        });
                        (drawn, Some(place))
                    };
                }
                if let Some(place) = place {
                    self.covered[place].1.add(cameras, quad.bounds());
                }
                let (slot, dot) = drawn;
                flags |= quad.shape | dot;
                let inst = ParticleInstance {
                    pos: quad.pos.to_array(),
                    texture: slot,
                    size: quad.size,
                    flags,
                    color: p.color.map(to_u8),
                    axis: quad.axis.to_array(),
                    glow: p.glow,
                    prev_pos: quad.prev_pos.to_array(),
                    prev_glow: p.prev_glow,
                    prev_axis: quad.prev_axis.to_array(),
                    prev_color: p.prev_color.map(to_u8),
                };
                self.order_tmp
                    .push(far_first_key(quad.centre().distance_squared(eye), self.inst_tmp.len()));
                self.inst_tmp.push(inst);
            }
        }
    }
}

/// What a particle draws, as `ParticleInstance` takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Quad {
    /// The centre of a quad facing the camera; a ribbon's end at its
    /// particle.
    pos: Vec3,
    /// The velocity a quad follows; a ribbon's width at `pos`: its
    /// direction, as long as the ribbon is wide there.
    axis: Vec3,
    size: [f32; 2],
    /// `particle_flags` shape bits.
    shape: u32,
    /// Ribbons: the parent's end of the segment and its width.
    prev_pos: Vec3,
    prev_axis: Vec3,
}

impl Quad {
    /// Where it is, for the back to front order.
    fn centre(&self) -> Vec3 {
        if self.shape == particle_flags::RIBBON {
            (self.pos + self.prev_pos) * 0.5
        } else {
            self.pos
        }
    }

    /// The sphere around it, however it turns to the camera.
    fn bounds(&self) -> (Vec3, f32) {
        let radius = if self.shape == particle_flags::RIBBON {
            // half its length, then half its wider end
            (self.size[1] + self.axis.length().max(self.prev_axis.length())) * 0.5
        } else {
            self.size[0].hypot(self.size[1]) * 0.5
        };
        (self.centre(), radius)
    }

    /// A ribbon segment's two triangles, as LLVOPartGroup lays them: the
    /// parent's two corners with the particle's corner on the side of the
    /// axis, then the particle's two with the parent's corner on the other
    /// side (object.wgsl::vs_particle draws the same two).
    fn ribbon_triangles(&self) -> [[Vec3; 3]; 2] {
        let (p0, p1) = (self.pos + self.axis * 0.5, self.pos - self.axis * 0.5);
        let (p2, p3) = (self.prev_pos + self.prev_axis * 0.5, self.prev_pos - self.prev_axis * 0.5);
        [[p2, p3, p0], [p3, p1, p0]]
    }
}

/// Quad of a particle, or `None` when it covers nothing
/// (LLVOPartGroup::getGeometry, indra/newview/llvopartgroup.cpp, originally
/// LGPL 2.1).
///
/// A ribbon's segment runs from its particle to the parent (the next newer
/// link, or the source for the newest), flat in the world: each end is as
/// wide as its own x scale, along the Z axis the source had when that link
/// left it, and `size.y` is never used. The oldest link of a chain has no
/// axis, so a trail ends in a point. It does not turn to the camera: a
/// kart's skid marks lie on the road and a blade's trail follows the blade
/// (#4995), where a segment facing the camera stood half in the ground.
///
/// Particles emitted in the same frame (several per burst, or several
/// bursts in one frame) share their position, their motion and their axis,
/// so a segment between two of them stays empty all its life; the Legacy
/// Viewer draws it as a zero-area quad. Drawing it as a billboard instead
/// stood each such link of a leash chain up `size.y` tall (#1049).
fn geometry(p: &ps::Particle) -> Option<Quad> {
    if p.is_ribbon() {
        let quad = Quad {
            pos: p.pos,
            axis: p.axis * p.size.x,
            size: [p.size.x, p.pos.distance(p.prev_pos)],
            shape: particle_flags::RIBBON,
            prev_pos: p.prev_pos,
            prev_axis: p.prev_axis * p.prev_width,
        };
        let flat = |[a, b, c]: [Vec3; 3]| (b - a).cross(c - a).length_squared() <= 1e-12;
        return (!quad.ribbon_triangles().into_iter().all(flat)).then_some(quad);
    }
    let billboard = |axis, shape| Quad {
        pos: p.pos,
        axis,
        size: [p.size.x, p.size.y],
        shape,
        prev_pos: p.pos,
        prev_axis: Vec3::ZERO,
    };
    if p.flags & ps::LL_PART_FOLLOW_VELOCITY_MASK != 0 && p.vel.length_squared() > 1e-8 {
        return Some(billboard(p.vel.normalize() * p.size.y, particle_flags::FOLLOW_VELOCITY));
    }
    Some(billboard(Vec3::ZERO, 0))
}

/// Where the ray `origin` + t·`dir` crosses what the particle shows: the
/// geometry of object.wgsl::vs_particle, not an approximation facing the
/// click ray. Picking must follow what is visible on screen.
fn pick_distance(p: &ps::Particle, origin: Vec3, dir: Vec3, (eye, mut right, mut up): (Vec3, Vec3, Vec3)) -> Option<f32> {
    let quad = geometry(p)?;
    if quad.shape == particle_flags::RIBBON {
        return quad
            .ribbon_triangles()
            .into_iter()
            .filter_map(|triangle| triangle_hit(origin, dir, triangle))
            .min_by(f32::total_cmp);
    }
    if quad.shape == particle_flags::FOLLOW_VELOCITY {
        let to_cam = (eye - quad.pos).try_normalize()?;
        let view_right = Vec3::Z.cross(to_cam);
        if view_right.length_squared() > 1e-8 {
            right = view_right.normalize();
            up = to_cam.cross(right).normalize();
        }
        let projected = glam::Vec2::new(quad.axis.dot(right), quad.axis.dot(up));
        if projected.length_squared() > 1e-8 {
            let direction = projected.normalize();
            (right, up) = (right * direction.y - up * direction.x, right * direction.x + up * direction.y);
        }
    }
    quad_hit(origin, dir, right * quad.size[0], up * quad.size[1], quad.pos)
}

/// Ray/triangle intersection, from either side (a ribbon has no back).
fn triangle_hit(origin: Vec3, dir: Vec3, [a, b, c]: [Vec3; 3]) -> Option<f32> {
    let (e1, e2) = (b - a, c - a);
    let p = dir.cross(e2);
    let det = e1.dot(p);
    if det.abs() <= 1e-10 {
        return None;
    }
    let s = origin - a;
    let u = s.dot(p) / det;
    let q = s.cross(e1);
    let v = dir.dot(q) / det;
    let t = e2.dot(q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t.is_finite() && t >= 0.0).then_some(t)
}

/// Ray/parallelogram intersection, with full edge vectors. Like
/// LLVOPartGroup triangle picking.
fn quad_hit(origin: Vec3, dir: Vec3, right: Vec3, up: Vec3, pos: Vec3) -> Option<f32> {
    let normal = right.cross(up);
    let norm2 = normal.length_squared();
    let denom = dir.dot(normal);
    if norm2 <= 1e-12 || denom.abs() <= 1e-8 {
        return None;
    }
    let t = (pos - origin).dot(normal) / denom;
    if !t.is_finite() || t < 0.0 {
        return None;
    }
    let local = origin + dir * t - pos;
    let u = local.cross(up).dot(normal) / norm2;
    let v = right.cross(local).dot(normal) / norm2;
    (u.abs() <= 0.5 && v.abs() <= 0.5).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick_source(flags: u32, size: glam::Vec2, acceleration: Vec3) -> Source {
        let mut data = ps::PartSysData {
            pattern: ps::LL_PART_SRC_PATTERN_DROP,
            burst_rate: 0.1,
            burst_part_count: 1,
            part_accel: acceleration,
            ..Default::default()
        };
        data.part.flags = flags;
        data.part.start_scale = size;
        data.part.end_scale = size;
        let mut source = Source {
            ps: ParticleSource::new(data, 1),
            cloud: false,
            owner: Uuid::from_u128(71),
            object: Uuid::from_u128(72),
            emitter: Uuid::from_u128(72),
        };
        source.ps.update_with_wind(
            0.0,
            &SourceContext {
                pos: Vec3::X * 10.0,
                ..Default::default()
            },
            &mut 1,
            |_| Vec3::ZERO,
        );
        source
    }

    #[test]
    fn particle_pick_matches_velocity_aligned_rendering_and_captures_owner() {
        let id = Uuid::from_u128(72);
        let mut source = pick_source(ps::LL_PART_FOLLOW_VELOCITY_MASK, glam::Vec2::new(0.1, 6.0), Vec3::Y * 10.0);
        source.ps.stop();
        source.ps.update_with_wind(
            0.1,
            &SourceContext {
                pos: Vec3::X * 10.0,
                ..Default::default()
            },
            &mut 0,
            |_| Vec3::ZERO,
        );
        let center = source.ps.particles()[0].pos;
        let mut manager = ParticleManager::default();
        manager.sources.insert(id, source);
        let view = (Vec3::ZERO, Vec3::NEG_Y, Vec3::Z);
        // The long axis is horizontal on screen, not the old vertical quad.
        let ray = (Vec3::ZERO, (center + Vec3::Y * 2.5).normalize());
        let hit = manager.pick(ray, view, 30.0).expect("visible stretched particle");
        assert_eq!((hit.source, hit.owner), (id, Uuid::from_u128(71)));
        assert!(
            manager
                .pick((Vec3::ZERO, (center + Vec3::Y * 2.5 + Vec3::Z * 0.2).normalize()), view, 30.0)
                .is_none()
        );
        assert!(hit.before_surface(ray, None), "a particle in front of sky is selectable");
        assert!(hit.before_surface(ray, Some(ray.1 * 20.0)));
        assert!(
            !hit.before_surface(ray, Some(ray.1 * 5.0)),
            "opaque foreground still occludes particles"
        );
        // An asynchronous click keeps the sampled point/owner after movement
        // or emitter removal, without looking them up from a reused object ID.
        manager.sources.clear();
        assert_eq!(hit.owner, Uuid::from_u128(71));
        assert!(hit.before_surface(ray, None));
    }

    #[test]
    fn particle_pick_uses_the_visible_ribbon_segment_instead_of_its_endpoint() {
        let mut source = pick_source(ps::LL_PART_RIBBON_MASK, glam::Vec2::splat(0.2), Vec3::ZERO);
        source.ps.update_with_wind(
            0.1,
            &SourceContext {
                pos: Vec3::new(10.0, 5.0, 0.0),
                ..Default::default()
            },
            &mut 1,
            |_| Vec3::ZERO,
        );
        let mut manager = ParticleManager::default();
        manager.sources.insert(Uuid::from_u128(72), source);
        let view = (Vec3::ZERO, Vec3::NEG_Y, Vec3::Z);
        let ray = (Vec3::ZERO, Vec3::new(10.0, 2.5, 0.0).normalize());
        assert!(manager.pick(ray, view, 30.0).is_some());
        assert!(
            manager
                .pick((Vec3::ZERO, Vec3::new(10.0, 2.5, 0.3).normalize()), view, 30.0)
                .is_none()
        );
    }

    #[test]
    fn particle_pick_respects_camera_billboard_axes_and_excludes_clouds_huds() {
        let id = Uuid::from_u128(72);
        let mut manager = ParticleManager::default();
        manager.sources.insert(id, pick_source(0, glam::Vec2::new(0.1, 6.0), Vec3::ZERO));
        // A rolled camera rotates the visible long axis with the billboard.
        let view = (Vec3::ZERO, Vec3::Z, Vec3::Y);
        let ray = (Vec3::ZERO, Vec3::new(10.0, 2.5, 0.0).normalize());
        assert!(manager.pick(ray, view, 30.0).is_some());
        manager.sources.get_mut(&id).unwrap().cloud = true;
        assert!(manager.pick(ray, view, 30.0).is_none());
        manager
            .sources
            .insert(id, pick_source(ps::LL_PART_HUD, glam::Vec2::splat(6.0), Vec3::ZERO));
        assert!(manager.pick(ray, view, 30.0).is_none());
    }

    #[test]
    fn particle_pick_collects_distinct_emitters_and_deduplicates_linked_sources() {
        let mut manager = ParticleManager::default();
        for (id, object) in [(1, 11), (2, 22), (3, 11)] {
            let mut source = pick_source(0, glam::Vec2::splat(2.0), Vec3::ZERO);
            source.object = Uuid::from_u128(object);
            manager.sources.insert(Uuid::from_u128(id), source);
        }
        let hits = manager.pick_all((Vec3::ZERO, Vec3::X), (Vec3::ZERO, Vec3::NEG_Y, Vec3::Z), 20.0);
        assert_eq!(hits.len(), 2);
        assert_eq!(
            hits.iter().map(|h| h.object).collect::<Vec<_>>(),
            [Uuid::from_u128(11), Uuid::from_u128(22)]
        );
    }

    /// A camera at the origin, in a window 1000 px tall and twice as wide.
    fn camera(forward: Vec3) -> CullView {
        let fov = 60f32.to_radians();
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, 2.0, 0.1);
        let view = glam::camera::rh::view::look_at_mat4(Vec3::ZERO, forward, Vec3::Z);
        CullView::new(proj * view, Vec3::ZERO, 1000.0, fov).with_texture_camera(forward, 2.0, false)
    }

    /// The main camera alone, looking along +X.
    fn cameras() -> ParticleViews {
        ParticleViews {
            views: [Some(camera(Vec3::X)), None],
            drawn: true,
            boost: true,
        }
    }

    const PICTURE: Uuid = Uuid::from_u128(0x7e1);

    /// A source with one still particle showing `PICTURE`.
    fn pictured(size: f32, at: Vec3) -> Source {
        let mut data = ps::PartSysData {
            pattern: ps::LL_PART_SRC_PATTERN_DROP,
            burst_rate: 100.0,
            burst_part_count: 1,
            part_image_id: PICTURE,
            ..Default::default()
        };
        data.part.start_scale = glam::Vec2::splat(size);
        data.part.end_scale = data.part.start_scale;
        let mut source = pick_source(0, glam::Vec2::ONE, Vec3::ZERO);
        source.ps = ParticleSource::new(data, 1);
        let ctx = SourceContext {
            pos: at,
            ..Default::default()
        };
        source.ps.update_with_wind(0.0, &ctx, &mut 1, |_| Vec3::ZERO);
        source
    }

    /// What the sources ask of `PICTURE`, and how often it was looked up.
    fn covered(cameras: &ParticleViews, sources: &[(f32, Vec3)]) -> (Covered, usize) {
        let mut manager = ParticleManager::default();
        for (i, (size, at)) in sources.iter().enumerate() {
            manager.sources.insert(Uuid::from_u128(i as u128 + 1), pictured(*size, *at));
        }
        let mut asked = 0;
        manager.list(Vec3::ZERO, cameras, None, |texture, held| {
            assert_eq!((*texture, held), (PICTURE, false));
            asked += 1;
            Some(7)
        });
        assert_eq!(manager.inst_tmp.len(), sources.len());
        assert!(manager.inst_tmp.iter().all(|i| i.texture == 7));
        assert_eq!(manager.covered.len(), 1, "one size for the texture");
        (manager.covered[0].1, asked)
    }

    /// The discard level a 1024 px texture is loaded at for that size.
    fn discard(px: f32) -> u8 {
        crate::scene::textures::discard_for(1024.0, px, None)
    }

    #[test]
    fn a_large_near_particle_asks_for_the_whole_texture() {
        // the report: a card of half a metre, seen from 2 m, was loaded at
        // 128 px whatever its size
        let near = covered(&cameras(), &[(0.5, Vec3::X * 2.0)]).0.wanted();
        assert_eq!(discard(near), 0, "{near} px");
        assert_eq!(discard(128.0), 3);
    }

    #[test]
    fn a_tiny_or_far_particle_asks_for_no_more_than_before() {
        for (size, at) in [(0.03, 5.0), (0.5, 100.0), (0.1, 20.0)] {
            let px = covered(&cameras(), &[(size, Vec3::X * at)]).0.wanted();
            assert!(px <= UNSEEN_PIXELS, "{size} m at {at} m: {px} px");
        }
        // one that starts from nothing is still in use
        assert_eq!(covered(&cameras(), &[(0.0, Vec3::X * 5.0)]).0.wanted(), 1.0);
    }

    #[test]
    fn the_largest_particle_of_a_texture_decides_whatever_its_source() {
        let cameras = cameras();
        let (large, small, far) = ((0.5, Vec3::X * 2.0), (0.05, Vec3::X * 2.0), (0.5, Vec3::X * 60.0));
        let alone = covered(&cameras, &[large]).0;
        assert!(alone.seen > covered(&cameras, &[small]).0.seen);
        for sources in [[large, small, far], [far, large, small], [small, far, large]] {
            assert_eq!(covered(&cameras, &sources), (alone, 1));
        }
    }

    #[test]
    fn particles_out_of_every_view_ask_for_no_more_than_before() {
        let mut cameras = cameras();
        let behind = [(0.5, Vec3::X * -2.0)];
        let size = covered(&cameras, &behind).0;
        assert_eq!(size.seen, 0.0);
        assert_eq!(size.wanted(), UNSEEN_PIXELS);
        // what turning round will show, for the memory to spare it a while
        assert!(size.away > 256.0);
        // the second camera's window sees it: as sharp as it needs
        cameras.views[1] = Some(camera(Vec3::NEG_X));
        assert_eq!(discard(covered(&cameras, &behind).0.wanted()), 0);
        // hidden particles show nowhere
        cameras.drawn = false;
        assert_eq!(covered(&cameras, &behind).0.wanted(), UNSEEN_PIXELS);
    }

    #[test]
    fn a_360_photo_sees_the_particles_behind_the_camera() {
        let mut cameras = cameras();
        cameras.views[0] = Some(camera(Vec3::X).all_round());
        for side in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z] {
            let size = covered(&cameras, &[(0.5, side * 2.0)]).0;
            assert_eq!(discard(size.wanted()), 0, "{side}: {size:?}");
            assert_eq!(size.shown(), Some(size.wanted()));
        }
    }

    /// The memory shares itself out by what shows: a large particle behind
    /// the camera has its texture loaded ahead, no more.
    #[test]
    fn a_larger_particle_out_of_view_is_not_what_shows() {
        let small = (0.03, Vec3::X * 5.0);
        let alone = covered(&cameras(), &[small]).0;
        let both = covered(&cameras(), &[small, (0.5, Vec3::X * -2.0)]).0;
        assert!(alone.seen > 0.0 && alone.seen < UNSEEN_PIXELS, "{alone:?}");
        assert_eq!(both.wanted(), UNSEEN_PIXELS);
        assert_eq!(both.shown(), Some(alone.seen));
        assert_eq!(covered(&cameras(), &[(0.5, Vec3::X * -2.0)]).0.shown(), None);
    }

    #[test]
    fn a_camera_within_a_particle_asks_for_a_finite_size() {
        for at in [Vec3::ZERO, Vec3::X * 0.3, Vec3::X * -0.3] {
            let px = covered(&cameras(), &[(4.0, at)]).0.wanted();
            assert!(px.is_finite() && discard(px) == 0, "{px} px");
        }
    }

    #[test]
    fn bounds_hold_every_corner_of_a_particle() {
        let ribbon = Quad {
            pos: Vec3::new(4.0, 0.0, 1.0),
            axis: Vec3::new(0.3, 0.0, 0.9),
            size: [1.0, 5.0],
            shape: particle_flags::RIBBON,
            prev_pos: Vec3::new(1.0, 4.0, 1.0),
            prev_axis: Vec3::Z * 2.0,
        };
        let (c, r) = ribbon.bounds();
        for corner in ribbon.ribbon_triangles().into_iter().flatten() {
            assert!(corner.distance(c) <= r + 1e-5, "{corner} outside {c}, {r}");
        }
        // a quad along its velocity keeps its size: half its diagonal
        let quad = Quad {
            size: [3.0, 4.0],
            shape: particle_flags::FOLLOW_VELOCITY,
            ..ribbon
        };
        assert_eq!(quad.bounds(), (quad.pos, 2.5));
    }

    /// A texture still on its way is a soft dot, and its size is asked for
    /// all the same; once there, its picture, white slot or not, is no dot.
    /// It is acquired once.
    #[test]
    fn a_particle_is_a_dot_until_its_texture_is_there() {
        use aurora_render::textures::WHITE;
        let mut manager = ParticleManager::default();
        manager.sources.insert(PICTURE, pictured(0.5, Vec3::X * 2.0));
        for (held, slot, flag) in [(false, None, particle_flags::DOT), (true, Some(WHITE), 0), (true, Some(7), 0)] {
            manager.list(Vec3::ZERO, &cameras(), None, |_, was_held| {
                assert_eq!(was_held, held);
                slot
            });
            let drawn = manager.inst_tmp[0];
            assert_eq!((drawn.texture, drawn.flags & particle_flags::DOT), (slot.unwrap_or(WHITE), flag));
            assert_eq!(manager.covered[0].1.shown(), Some(manager.covered[0].1.wanted()));
        }
    }

    #[test]
    fn hud_particles_ask_for_nothing() {
        let mut manager = ParticleManager::default();
        manager
            .sources
            .insert(PICTURE, pick_source(ps::LL_PART_HUD, glam::Vec2::ONE, Vec3::ZERO));
        manager.list(Vec3::ZERO, &cameras(), Some(PICTURE), |_, _| panic!("no particle to draw"));
        assert!(manager.covered.is_empty() && manager.inst_tmp.is_empty());
    }

    #[test]
    fn the_particle_editor_preview_follows_its_prim_and_goes_on_close() {
        let object = Uuid::from_u128(5);
        let mut manager = ParticleManager::default();
        let data = ps::PartSysData {
            burst_part_count: 3,
            ..Default::default()
        };
        manager.set_preview(Some((object, data)));
        let key = preview_key(object);
        assert_ne!(key, object);
        let s = &manager.sources[&key];
        assert_eq!((s.emitter, s.object, s.cloud), (object, object, false));
        assert_eq!(manager.preview, Some(object));
        // a change of parameters updates the same source
        let changed = ps::PartSysData {
            burst_part_count: 7,
            ..data
        };
        manager.set_preview(Some((object, changed)));
        assert_eq!(manager.sources.len(), 1);
        assert_eq!(manager.sources[&key].ps.data().burst_part_count, 7);
        // another prim: the first preview stops, the new one starts
        let other = Uuid::from_u128(6);
        manager.set_preview(Some((other, changed)));
        assert!(!manager.sources[&key].ps.is_emitting());
        assert!(manager.sources[&preview_key(other)].ps.is_emitting());
        // closed: nothing emits any more
        manager.set_preview(None);
        assert_eq!(manager.preview, None);
        assert!(manager.sources.values().all(|s| !s.ps.is_emitting() && s.ps.particles().is_empty()));
    }

    #[test]
    fn the_particle_editor_preview_runs_out_like_the_script() {
        let object = Uuid::from_u128(5);
        let mut manager = ParticleManager::default();
        let data = ps::PartSysData {
            crc: 1,
            max_age: 0.3,
            burst_rate: 0.1,
            burst_part_count: 2,
            ..Default::default()
        };
        let key = preview_key(object);
        let mut budget = usize::MAX;
        let mut run_out = |manager: &mut ParticleManager| {
            for _ in 0..20 {
                manager.set_preview(Some((object, data)));
                if let Some(s) = manager.sources.get_mut(&key) {
                    s.ps.update(0.05, &SourceContext::default(), &mut budget);
                }
            }
        };
        // the same settings every frame: past its max age it stays out
        run_out(&mut manager);
        assert!(!manager.sources[&key].ps.is_emitting());
        manager.set_preview(Some((object, data)));
        assert!(!manager.sources[&key].ps.is_emitting());
        // a changed value starts it again, the particles already out stay
        let out = manager.sources[&key].ps.particles().len();
        assert!(out > 0);
        let changed = ps::PartSysData {
            burst_part_count: 3,
            ..data
        };
        manager.set_preview(Some((object, changed)));
        assert!(manager.sources[&key].ps.is_emitting());
        assert_eq!(manager.sources[&key].ps.particles().len(), out);
        // closed and opened again with the same settings: it starts again
        run_out(&mut manager);
        manager.set_preview(None);
        manager.set_preview(Some((object, data)));
        assert!(manager.sources[&key].ps.is_emitting());
    }

    #[test]
    fn particle_beacons_exclude_clouds_and_expired_sources_with_live_particles() {
        let id = Uuid::from_u128(682);
        let mut manager = ParticleManager::default();
        manager.sources.insert(
            id,
            Source {
                ps: ParticleSource::new(
                    ps::PartSysData {
                        pattern: ps::LL_PART_SRC_PATTERN_DROP,
                        burst_part_count: 1,
                        burst_rate: 100.0,
                        ..Default::default()
                    },
                    1,
                ),
                cloud: false,
                owner: Uuid::nil(),
                object: Uuid::from_u128(72),
                emitter: id,
            },
        );
        let mut budget = 1;
        manager
            .sources
            .get_mut(&id)
            .unwrap()
            .ps
            .update_with_wind(0.0, &SourceContext::default(), &mut budget, |_| Vec3::ZERO);
        assert!(manager.beacon_source(&id));
        manager.sources.get_mut(&id).unwrap().cloud = true;
        assert!(!manager.beacon_source(&id));
        let source = manager.sources.get_mut(&id).unwrap();
        source.cloud = false;
        source.ps.stop();
        assert!(!source.ps.particles().is_empty(), "the last particles still fade");
        assert!(!manager.beacon_source(&id));
    }

    #[test]
    fn particle_wind_uses_live_region_grids_after_the_emitter_stops() {
        use aurora_net::{NetEvent, terrain::WindGrid};
        use std::sync::Arc;
        let mut world = World::new(Arc::new(super::super::avatar::AvatarLibrary::load()));
        let main = (1024u64 << 32) | 2048;
        let east = (1280u64 << 32) | 2048;
        world.main_region = Some(main);
        for handle in [main, east] {
            world.apply(NetEvent::Wind {
                handle,
                grid: Box::new(WindGrid {
                    velocities: std::array::from_fn(|i| {
                        if handle == main {
                            Vec3::X * (i % 16) as f32
                        } else {
                            Vec3::Y * -4.0
                        }
                    }),
                }),
            });
        }
        assert_eq!(wind_at(&world, Vec3::new(24.0, 8.0, 1000.0)), Vec3::X * 3.0);
        assert_eq!(wind_at(&world, Vec3::new(256.0, 8.0, 20.0)), Vec3::Y * -8.0);
        assert_eq!(wind_at(&world, Vec3::new(-1.0, 8.0, 20.0)), Vec3::ZERO);
        assert_eq!(wind_at(&world, Vec3::new(512.0, 8.0, 20.0)), Vec3::ZERO);
        assert_eq!(wind_at(&world, Vec3::new(520.0, 8.0, 20.0)), Vec3::X);

        let mut data = ps::PartSysData {
            pattern: ps::LL_PART_SRC_PATTERN_DROP,
            burst_part_count: 1,
            burst_rate: 100.0,
            ..Default::default()
        };
        data.part.flags = ps::LL_PART_WIND_MASK;
        let mut source = Source {
            ps: ParticleSource::new(data, 1),
            cloud: false,
            owner: Uuid::nil(),
            object: Uuid::from_u128(72),
            emitter: Uuid::from_u128(72),
        };
        let ctx = SourceContext {
            pos: Vec3::new(24.0, 8.0, 20.0),
            ..Default::default()
        };
        let mut budget = 1;
        source.update(0.0, &ctx, &mut budget, &world);
        source.ps.stop();
        source.update(0.1, &SourceContext::default(), &mut budget, &world);
        assert!((source.ps.particles()[0].vel.x - 0.03).abs() < 1e-6);
        world.apply(NetEvent::Wind {
            handle: main,
            grid: Box::new(WindGrid {
                velocities: [Vec3::Y * 5.0; 256],
            }),
        });
        source.update(0.1, &ctx, &mut budget, &world);
        let p = source.ps.particles()[0];
        assert!((p.vel.x - 0.0297).abs() < 1e-6);
        assert!((p.vel.y - 0.1).abs() < 1e-6);
        world.regions.clear();
        source.update(0.1, &ctx, &mut budget, &world);
        assert!((source.ps.particles()[0].vel - p.vel * 0.99).length() < 1e-6);
    }

    /// A world of the regions `handles`, the first one the agent's.
    fn world_of(handles: &[u64]) -> World {
        use aurora_net::{NetEvent, terrain::WindGrid};
        let mut world = World::new(std::sync::Arc::new(super::super::avatar::AvatarLibrary::load()));
        world.main_region = Some(handles[0]);
        for &handle in handles {
            world.apply(NetEvent::Wind {
                handle,
                grid: Box::new(WindGrid {
                    velocities: [Vec3::ZERO; 256],
                }),
            });
        }
        world
    }

    /// A manager with one source, a live particle of it at `at`.
    fn manager_with_a_particle(at: Vec3) -> ParticleManager {
        let mut manager = ParticleManager::default();
        let mut source = pick_source(0, glam::Vec2::ONE, Vec3::ZERO);
        source.ps.shift(at - source.ps.particles()[0].pos);
        manager.sources.insert(Uuid::from_u128(72), source);
        manager
    }

    fn places(manager: &ParticleManager) -> Vec<Vec3> {
        manager
            .sources
            .values()
            .flat_map(|s| s.ps.particles().iter().map(|p| p.pos))
            .collect()
    }

    const HOME: u64 = (1024u64 << 32) | 2048;
    const EAST: u64 = (1280u64 << 32) | 2048;
    const FAR: u64 = (256_000u64 << 32) | 512_000;

    /// LLWorld::shiftRegions: walking into the neighbour moves the origin
    /// of the positions, and the particles keep their place in the world.
    #[test]
    fn particles_keep_their_place_in_the_world_when_its_origin_moves() {
        let mut world = world_of(&[HOME, EAST]);
        let mut manager = manager_with_a_particle(Vec3::new(250.0, 30.0, 25.0));
        manager.follow_world(&world);
        assert_eq!(places(&manager), [Vec3::new(250.0, 30.0, 25.0)]);
        world.main_region = Some(EAST);
        manager.follow_world(&world);
        assert_eq!(places(&manager), [Vec3::new(-6.0, 30.0, 25.0)]);
        // and nothing more at the next frames
        manager.follow_world(&world);
        assert_eq!(places(&manager), [Vec3::new(-6.0, 30.0, 25.0)]);
    }

    /// A teleport far away: the snow of the place left does not fall in
    /// the place of arrival (LLViewerPartSim::cleanupRegion, the region
    /// gone), whichever comes first of the new origin and the region's end.
    #[test]
    fn the_particles_of_a_region_that_left_the_world_go_with_it() {
        for region_first in [false, true] {
            let mut world = world_of(&[HOME]);
            let mut manager = manager_with_a_particle(Vec3::new(120.0, 130.0, 40.0));
            manager.follow_world(&world);
            if region_first {
                world.regions.remove(&HOME);
                manager.follow_world(&world);
                assert!(places(&manager).is_empty(), "the region gone, its particles too");
            }
            let arrival = world_of(&[FAR]);
            world.main_region = arrival.main_region;
            world.regions.extend(arrival.regions);
            manager.follow_world(&world);
            if !region_first {
                // still connected for a moment: far away, where it was
                let [place] = places(&manager)[..] else {
                    panic!("one particle");
                };
                assert!(place.x < -200_000.0 && place.y < -500_000.0, "{place}");
                world.regions.remove(&HOME);
                manager.follow_world(&world);
            }
            assert!(places(&manager).is_empty(), "region first: {region_first}");
        }
    }

    /// The new origin and the end of the region left seen at the same
    /// frame (a simulator that closes at once, frames skipped at the
    /// arrival): the region's place moved with its particles, so they go
    /// and those of the place of arrival stay.
    #[test]
    fn a_region_gone_at_the_frame_of_the_new_origin_takes_its_own_particles() {
        let mut world = world_of(&[HOME]);
        let mut manager = manager_with_a_particle(Vec3::new(120.0, 130.0, 40.0));
        // a particle that the new origin puts at (100, 100) of the arrival
        let mut carried = pick_source(0, glam::Vec2::ONE, Vec3::ZERO);
        let there = Vec3::new(100.0 + 254_976.0, 100.0 + 509_952.0, 20.0);
        carried.ps.shift(there - carried.ps.particles()[0].pos);
        manager.sources.insert(Uuid::from_u128(73), carried);
        manager.follow_world(&world);
        let arrival = world_of(&[FAR]);
        world.main_region = arrival.main_region;
        world.regions.remove(&HOME);
        world.regions.extend(arrival.regions);
        manager.follow_world(&world);
        assert_eq!(places(&manager), [Vec3::new(100.0, 100.0, 20.0)]);
    }

    /// The neighbour disconnects: its particles go, those of the regions
    /// that stay do not, and a teleport inside the region changes nothing.
    #[test]
    fn only_the_particles_of_the_region_that_left_go() {
        let mut world = world_of(&[HOME, EAST]);
        let mut manager = manager_with_a_particle(Vec3::new(120.0, 130.0, 40.0));
        let mut over_the_border = pick_source(0, glam::Vec2::ONE, Vec3::ZERO);
        over_the_border
            .ps
            .shift(Vec3::new(300.0, 10.0, 20.0) - over_the_border.ps.particles()[0].pos);
        manager.sources.insert(Uuid::from_u128(73), over_the_border);
        manager.follow_world(&world);
        assert_eq!(places(&manager).len(), 2);
        // (the arrival of a teleport inside the region: same origin, same regions)
        manager.follow_world(&world);
        assert_eq!(places(&manager).len(), 2);
        world.regions.remove(&EAST);
        manager.follow_world(&world);
        assert_eq!(places(&manager), [Vec3::new(120.0, 130.0, 40.0)]);
    }

    #[test]
    fn ribbon_links_emitted_together_draw_nothing_instead_of_standing_up() {
        // a leash: ribbon chain from the collar towards a held point, two
        // links per burst, a long y scale that ribbons ignore
        let mut data = ps::PartSysData {
            pattern: ps::LL_PART_SRC_PATTERN_DROP,
            burst_rate: 0.05,
            burst_part_count: 2,
            part_accel: Vec3::new(0.0, 0.0, -1.0),
            ..Default::default()
        };
        data.part.flags = ps::LL_PART_RIBBON_MASK | ps::LL_PART_FOLLOW_SRC_MASK | ps::LL_PART_TARGET_POS_MASK;
        data.part.max_age = 3.5;
        data.part.start_scale = glam::Vec2::new(0.07, 3.0);
        data.part.end_scale = data.part.start_scale;
        let mut source = ParticleSource::new(data, 1);
        let ctx = SourceContext {
            pos: Vec3::new(10.0, 10.0, 21.0),
            target: Some(Vec3::new(12.0, 10.0, 21.5)),
            ..Default::default()
        };
        let mut budget = usize::MAX;
        for _ in 0..40 {
            source.update_with_wind(0.06, &ctx, &mut budget, |_| Vec3::ZERO);
        }
        let quads: Vec<_> = source.particles().iter().map(geometry).collect();
        assert!(quads.len() > 20);
        assert!(quads.iter().any(Option::is_none), "links of one burst share their position");
        for quad in quads.into_iter().flatten() {
            assert_eq!(quad.shape, particle_flags::RIBBON);
            assert_eq!(quad.size, [0.07, quad.pos.distance(quad.prev_pos)]);
            assert!(
                quad.size[1] < 0.5,
                "a segment runs between neighbouring links, not {}",
                quad.size[1]
            );
            // as wide as the x scale at most, never the long y scale
            assert!(quad.axis.length() <= 0.0701 && quad.prev_axis.length() <= 0.0701);
        }
    }

    /// A trail laid by a source that moves along x, `links` long, its Z
    /// axis turned to `across` (the width of the trail).
    fn trail(links: usize, across: Vec3, width: f32) -> ParticleSource {
        let mut data = ps::PartSysData {
            pattern: ps::LL_PART_SRC_PATTERN_DROP,
            burst_rate: 0.05,
            burst_part_count: 1,
            ..Default::default()
        };
        data.part.flags = ps::LL_PART_RIBBON_MASK | ps::LL_PART_INTERP_COLOR_MASK;
        data.part.max_age = 10.0;
        data.part.start_scale = glam::Vec2::new(width, 4.0);
        data.part.end_scale = data.part.start_scale;
        data.part.start_color = [0.0, 0.0, 0.0, 1.0];
        data.part.end_color = [0.0, 0.0, 0.0, 0.0];
        let mut source = ParticleSource::new(data, 1);
        let rot = glam::Quat::from_rotation_arc(Vec3::Z, across);
        let at = |x: f32| SourceContext {
            pos: Vec3::new(100.0 + x, 50.0, 22.0),
            rot,
            ..Default::default()
        };
        let mut budget = usize::MAX;
        for i in 0..links {
            source.update_with_wind(0.06, &at(i as f32), &mut budget, |_| Vec3::ZERO);
        }
        // (the source half a metre past its newest link, which runs to it)
        source.update_with_wind(0.0, &at(links as f32 - 0.5), &mut 0, |_| Vec3::ZERO);
        source
    }

    /// LLVOPartGroup::getGeometry: a ribbon is as wide as its x scale along
    /// the Z axis its source had, wherever the camera is. Skid marks, laid
    /// by an emitter whose Z axis lies across the road, are flat on it:
    /// facing the camera they stood half in the ground, and faded out there.
    #[test]
    fn a_ribbon_lies_along_the_axis_of_its_source_not_towards_the_camera() {
        let source = trail(6, Vec3::Y, 0.3);
        let links = source.particles();
        assert_eq!(links.len(), 6);
        let quads: Vec<Quad> = links.iter().filter_map(geometry).collect();
        assert_eq!(quads.len(), links.len());
        for (i, quad) in quads.iter().enumerate() {
            assert_eq!(quad.shape, particle_flags::RIBBON);
            // from its link to the next newer one (the source for the newest)
            assert_eq!(quad.pos, links[i].pos);
            assert_eq!(quad.prev_pos, links.get(i + 1).map_or(Vec3::new(105.5, 50.0, 22.0), |l| l.pos));
            // flat on the road: every corner at the height of the source
            for corner in quad.ribbon_triangles().into_iter().flatten() {
                assert!((corner.z - 22.0).abs() < 1e-5, "{corner}");
                assert!((corner.y - 50.0).abs() <= 0.15 + 1e-5, "{corner}");
            }
            assert!((quad.prev_axis - Vec3::Y * 0.3).length() < 1e-5, "{}", quad.prev_axis);
        }
        // the oldest link has no axis: the trail ends in a point
        assert_eq!(quads[0].axis, Vec3::ZERO);
        assert!((quads[1].axis - Vec3::Y * 0.3).length() < 1e-5);
        // seen from above or from the side, the same quads
        let hit = |from: Vec3, to: Vec3| {
            let view = (from, Vec3::X, Vec3::Y);
            links
                .iter()
                .filter_map(|p| pick_distance(p, from, (to - from).normalize(), view))
                .min_by(f32::total_cmp)
        };
        let above = Vec3::new(102.5, 50.1, 30.0);
        assert!((hit(above, Vec3::new(102.5, 50.1, 22.0)).expect("on the mark") - 8.0).abs() < 1e-3);
        assert!(hit(above, Vec3::new(102.5, 50.3, 22.0)).is_none(), "beside the mark");
        // edge on, a flat mark shows nothing above the road
        assert!(
            hit(Vec3::new(102.5, 40.0, 22.1), Vec3::new(102.5, 50.0, 22.1)).is_none(),
            "nothing stands up from the road"
        );
    }

    /// Upright, the same trail is a wall the height of its x scale: what a
    /// source with its Z axis up lays (a blade's trail, a banner).
    #[test]
    fn a_ribbon_of_an_upright_source_stands_up() {
        let source = trail(4, Vec3::Z, 0.5);
        for quad in source.particles().iter().filter_map(geometry) {
            for corner in quad.ribbon_triangles().into_iter().flatten() {
                assert!((corner.y - 50.0).abs() < 1e-5, "{corner}");
                assert!((corner.z - 22.0).abs() <= 0.25 + 1e-5, "{corner}");
            }
        }
    }

    /// Each end of a segment takes the colour of its own link (the parent's
    /// for the far end), so a trail fades along its length instead of in
    /// steps: LLVOPartGroup::getGeometry's pcolor and pglow.
    #[test]
    fn a_ribbon_segment_carries_the_colour_of_both_its_ends() {
        let source = trail(6, Vec3::Y, 0.3);
        let links = source.particles();
        for pair in links.windows(2) {
            assert_eq!(pair[0].prev_color, pair[1].color);
            assert!(pair[0].color[3] < pair[1].color[3], "the older end is the more faded");
        }
        // the newest runs to the source, in the start colour
        assert_eq!(links[links.len() - 1].prev_color, [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn a_ray_picks_a_triangle_from_either_side() {
        let triangle = [Vec3::new(10.0, -1.0, -1.0), Vec3::new(10.0, 1.0, -1.0), Vec3::new(10.0, 0.0, 1.0)];
        assert_eq!(triangle_hit(Vec3::ZERO, Vec3::X, triangle), Some(10.0));
        assert_eq!(triangle_hit(Vec3::X * 20.0, Vec3::NEG_X, triangle), Some(10.0));
        // beside it, behind the eye, and along its plane
        assert!(triangle_hit(Vec3::new(0.0, 0.9, 0.5), Vec3::X, triangle).is_none());
        assert!(triangle_hit(Vec3::X * 11.0, Vec3::X, triangle).is_none());
        assert!(triangle_hit(Vec3::new(10.0, 0.0, -5.0), Vec3::Z, triangle).is_none());
    }

    #[test]
    fn a_ray_picks_a_particle_quad_in_front_only() {
        let (dir, right, up) = (Vec3::X, Vec3::NEG_Y, Vec3::Z);
        let (right, up) = (right, up * 0.5);
        let at = Vec3::new(10.0, 0.0, 0.0);
        assert_eq!(quad_hit(Vec3::ZERO, dir, right, up, at), Some(10.0));
        // within the half sizes, sideways and up
        assert!(quad_hit(Vec3::new(0.0, 0.45, 0.2), dir, right, up, at).is_some());
        assert!(quad_hit(Vec3::new(0.0, 0.0, 0.3), dir, right, up, at).is_none());
        // behind the eye
        assert!(quad_hit(Vec3::new(11.0, 0.0, 0.0), dir, right, up, at).is_none());
    }

    #[test]
    fn instances_are_ordered_far_first_then_by_source_order() {
        // distances squared and the index each instance was built at
        let mut keys: Vec<u64> = [(4.0, 0), (100.0, 1), (0.0, 2), (4.0, 3), (f32::NAN, 4), (2.5e9, 5), (1e-30, 6)]
            .into_iter()
            .map(|(d, i)| far_first_key(d, i))
            .collect();
        keys.sort_unstable();
        let order: Vec<u64> = keys.iter().map(|k| k & 0xFFFF_FFFF).collect();
        // equal distances keep the order they were built in; a distance that
        // is not a number counts as none
        assert_eq!(order, [5, 1, 0, 3, 6, 2, 4]);
    }
}
