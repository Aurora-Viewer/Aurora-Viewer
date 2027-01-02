// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llcontrolavatar.cpp, newview/llcontrolavatar.h,
//   newview/llface.cpp, newview/llface.h, newview/llvoavatar.cpp,
//   newview/llvoavatar.h, newview/llvovolume.cpp, newview/llvovolume.h,
//   newview/pipeline.cpp
//     Copyright (C) 2010-2017, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Independent animated-object skeletons, following LLVOVolume::isAnimatedObject,
//! LLControlAvatar::updateAnimations and LLVOAvatar::updateAttachmentOverrides
//! (indra/newview/llvovolume.cpp, llcontrolavatar.cpp, llvoavatar.cpp, LGPL 2.1).

use crate::world::objects::ObjectStore;
use crate::world::{PlayingAnimation, World};
pub(super) use aurora_render::gpu_cull::transformed_box;
use glam::{Mat4, Vec3, Vec3A};
use std::collections::HashMap;
use std::time::Instant;
use uuid::Uuid;

/// The linkset root owns the control skeleton even when its parent is an avatar.
/// A flag on a child cannot turn a regular attachment into an animated object.
pub fn owner(objects: &ObjectStore, mut idx: usize) -> Option<(Uuid, usize)> {
    for _ in 0..crate::world::objects::MAX_PARENT_DEPTH {
        let o = objects.get(idx)?;
        if o.is_avatar() {
            return Some((o.full_id, idx));
        }
        let parent = if o.parent_id == 0 { None } else { Some(objects.parent_of(o)?) };
        if parent.is_none_or(|p| objects.get(p).is_some_and(|p| p.is_avatar())) {
            if o.extra.extended_mesh_flags.unwrap_or(0) & aurora_prim::extra::EXTENDED_MESH_ANIMATED != 0 {
                return Some((o.full_id, idx));
            }
            return parent.and_then(|p| objects.get(p).map(|o| (o.full_id, p)));
        }
        idx = parent?;
    }
    None
}

/// The avatar wearing the animated linkset whose skeleton `owner` (its
/// root, `owner`'s first answer) drives: none for an avatar's own skeleton
/// or an animesh standing free. A worn animesh (a tail, wings, a pet on the
/// shoulder) takes its wearer's weather, as the rest of what it wears.
pub fn wearer(objects: &ObjectStore, owner: &Uuid) -> Option<Uuid> {
    let o = objects.get(objects.index_of_uuid(owner)?)?;
    if o.is_avatar() || o.parent_id == 0 {
        return None;
    }
    let parent = objects.get(objects.parent_of(o)?)?;
    parent.is_avatar().then_some(parent.full_id)
}

/// Includes an animesh's root mesh, excludes other skeletons and their children.
///
/// Same members as keeping the descendants whose `owner` is `root`, without
/// walking up from each one: below a member, a child belongs to another
/// skeleton only when it is an avatar, or an animated linkset root worn by
/// the avatar `root`; `owner` gives up beyond `MAX_PARENT_DEPTH` levels.
pub fn members(objects: &ObjectStore, root: usize) -> Vec<usize> {
    let mut result = Vec::new();
    let Some(r) = objects.get(root) else {
        return result;
    };
    // not a skeleton owner (a child prim, an unflagged attachment): its
    // descendants belong to another skeleton
    if owner(objects, root).is_none_or(|(_, p)| p != root) {
        result.push(root);
        return result;
    }
    let mut stack = vec![(root, r, 0u32)];
    while let Some((i, o, depth)) = stack.pop() {
        if result.len() >= 20_000 {
            break;
        }
        result.push(i);
        if depth >= 15 {
            continue;
        }
        for &c in objects.children_of(&o.key) {
            let Some(child) = objects.get(c) else { continue };
            let animated = child.extra.extended_mesh_flags.unwrap_or(0) & aurora_prim::extra::EXTENDED_MESH_ANIMATED != 0;
            if child.is_avatar() || (o.is_avatar() && animated) {
                continue;
            }
            stack.push((c, child, depth + 1));
        }
    }
    result
}

#[derive(Default)]
pub struct Signals {
    playing: HashMap<Uuid, PlayingAnimation>,
    sources: HashMap<Uuid, HashMap<Uuid, Instant>>,
    /// Exact inputs to the last merge, including each reporting prim and
    /// both receipt times. An animation can restart with the same sequence.
    received: Vec<(Uuid, PlayingAnimation)>,
    ordered: Vec<PlayingAnimation>,
}

impl Signals {
    /// Merge per-object signals by maximum sequence, as LLControlAvatar does.
    /// Keep the controller's clocks when the same animation changes source.
    pub fn update(&mut self, world: &World, root: usize) -> &[PlayingAnimation] {
        let members = members(&world.objects, root);
        let received = members
            .iter()
            .filter_map(|&i| world.objects.get(i))
            .flat_map(|o| world.animations_of(&o.full_id).iter().map(move |a| (o.full_id, *a)));
        if self.received.iter().copied().eq(received.clone()) {
            return &self.ordered;
        }
        self.received.clear();
        self.received.extend(received);
        let mut sequences = HashMap::<Uuid, PlayingAnimation>::new();
        let mut sources = HashMap::<Uuid, HashMap<Uuid, Instant>>::new();
        for &(object, a) in &self.received {
            sources.entry(a.id).or_default().insert(object, a.continuous_start);
            sequences
                .entry(a.id)
                .and_modify(|s| {
                    let continuous_start = s.continuous_start.min(a.continuous_start);
                    if a.sequence > s.sequence || (a.sequence == s.sequence && a.sequence_start < s.sequence_start) {
                        *s = a;
                    }
                    s.continuous_start = continuous_start;
                })
                .or_insert(a);
        }
        let next: HashMap<_, _> = sequences
            .into_iter()
            .map(|(id, received)| {
                let continuing = sources.get(&id).is_some_and(|current| {
                    current
                        .iter()
                        .any(|(obj, start)| self.sources.get(&id).and_then(|previous| previous.get(obj)) == Some(start))
                });
                let previous = self.playing.get(&id).filter(|_| continuing);
                let mut merged = PlayingAnimation::from_signal(id, received.sequence, received.sequence_start, previous);
                if previous.is_none() {
                    merged.continuous_start = received.continuous_start;
                }
                (id, merged)
            })
            .collect();
        self.playing = next;
        self.sources = sources;
        self.ordered.clear();
        self.ordered.extend(self.playing.values().copied());
        self.ordered.sort_unstable_by_key(|a| a.id);
        &self.ordered
    }
}

/// Bind-space box of vertices influenced by one mesh joint. Transforming all
/// boxes encloses linear blend skinning, including motion beyond the prim scale.
#[derive(Clone, Copy)]
pub struct JointBounds {
    pub joint: u8,
    pub min: Vec3,
    pub max: Vec3,
}

/// The sphere around the joint boxes as `matrix` poses them.
pub fn posed_bounds(bounds: &[JointBounds], matrix: impl FnMut(u8) -> Option<Mat4>) -> Option<(Vec3, f32)> {
    let (min, max) = posed_box(bounds, matrix)?;
    Some(((min + max) * 0.5, ((max - min) * 0.5).length().max(0.05)))
}

/// The box around them.
pub fn posed_box(bounds: &[JointBounds], mut matrix: impl FnMut(u8) -> Option<Mat4>) -> Option<(Vec3, Vec3)> {
    let (mut min, mut max) = (Vec3A::splat(f32::MAX), Vec3A::splat(f32::MIN));
    let mut any = false;
    for b in bounds {
        let Some(m) = matrix(b.joint) else { continue };
        if let Some((lo, hi)) = transformed_box(m, b.min, b.max) {
            min = min.min(lo.into());
            max = max.max(hi.into());
            any = true;
            continue;
        }
        for x in [b.min.x, b.max.x] {
            for y in [b.min.y, b.max.y] {
                for z in [b.min.z, b.max.z] {
                    let p = m.transform_point3(Vec3::new(x, y, z));
                    if p.is_finite() {
                        // Keep Vec3's signed-zero tie handling on every platform.
                        min = Vec3::from(min).min(p).into();
                        max = Vec3::from(max).max(p).into();
                        any = true;
                    }
                }
            }
        }
    }
    any.then(|| (min.into(), max.into()))
}

/// AURORA_DEMO_HAIR_CARDS: one face of `n` strand cards hanging around the
/// back of the head (`head`, the rest position of mHead, joint `joint`), at
/// several distances from it, in a shuffled order rather than back to front,
/// both sides of each card, as the strand cards of a mesh hair (#935).
/// `layered`: listed from the head outwards as a hair is made, the inner
/// cards on the dark half of the texture, the outer ones on the light half,
/// then drawn in the Legacy Viewer's triangle order like a mesh asset;
/// `outer_first`: listed from the outside in. `long`: down to the waist,
/// some centimetres off the back of the shells of AURORA_DEMO_SHEER.
fn demo_hair_cards(head: Vec3, joint: usize, demo: crate::demo::HairDemo) -> super::jobs::FaceGeom {
    let crate::demo::HairDemo {
        cards: n,
        layered,
        outer_first,
        long,
        physical_cards,
        ..
    } = demo;
    // Leave the transparency fixture at two rows. The physics fixture
    // needs bends between root and tip. 400 * 40 * 4 still fits u16.
    let rows: u16 = if physical_cards { 40 } else { 2 };
    let mut face = super::jobs::FaceGeom {
        vertices: Vec::new(),
        indices: Vec::new(),
        skin: Some(Vec::new()),
    };
    let mut seed = 0x2545_f491_u32;
    let mut rand = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 8) as f32 / (1u32 << 24) as f32
    };
    let mut cards: Vec<(f32, f32, f32, f32, f32)> = (0..n)
        .map(|_| {
            // around -x, the back of the head the default camera looks at
            let angle = std::f32::consts::PI + (rand() - 0.5) * 3.4;
            let radius = if long { 0.27 } else { 0.11 } + 0.09 * rand();
            (angle, radius, rand(), rand(), rand())
        })
        .collect();
    if layered {
        cards.sort_by(|a, b| if outer_first { b.1.total_cmp(&a.1) } else { a.1.total_cmp(&b.1) });
    }
    for (angle, radius, r_width, r_length, r_u) in cards {
        let (out, side) = (Vec3::new(angle.cos(), angle.sin(), 0.0), Vec3::new(-angle.sin(), angle.cos(), 0.0));
        let center = head + Vec3::new(0.0, 0.0, 0.04) + out * radius;
        let bottom = if long { -0.8 } else { -0.32 } - 0.12 * r_length;
        let (half_width, top) = (0.05 + 0.03 * r_width, 0.12);
        // (the middle of the radii's range: the inner cards, then the outer)
        let inner = radius < if long { 0.315 } else { 0.155 };
        let u0 = if layered {
            (r_u * 2.0).floor() * 0.25 + if inner { 0.0 } else { 0.5 }
        } else {
            (r_u * 4.0).floor() * 0.25
        };
        for facing in [1.0f32, -1.0] {
            let base = face.vertices.len() as u16;
            for row in 0..rows {
                let v = f32::from(row) / f32::from(rows - 1);
                let dz = top * (1.0 - v) + bottom * v;
                for (dx, u) in [(-half_width, u0), (half_width, u0 + 0.25)] {
                    let p = center + side * dx + Vec3::Z * dz;
                    face.vertices
                        .push(aurora_render::Vertex::new(p.to_array(), (out * facing).to_array(), [u, v]));
                    if let Some(s) = &mut face.skin {
                        s.push(aurora_render::SkinVertex {
                            joints: [joint as u8, 0, 0, 0],
                            weights: [u16::MAX, 0, 0, 0],
                        });
                    }
                }
            }
            let quad = if facing > 0.0 { [0, 2, 3, 0, 3, 1] } else { [0, 3, 2, 0, 1, 3] };
            for row in 0..rows - 1 {
                face.indices.extend(quad.map(|k| base + row * 2 + k));
            }
        }
    }
    if layered {
        super::jobs::order_mesh(&mut face.indices, face.vertices.len());
    }
    face
}

fn copy_demo_faces(faces: &[super::jobs::FaceData]) -> Vec<super::jobs::FaceData> {
    faces
        .iter()
        .map(|f| {
            f.as_ref().map(|f| super::jobs::FaceGeom {
                vertices: f.vertices.clone(),
                indices: f.indices.clone(),
                skin: f.skin.clone(),
            })
        })
        .collect()
}

struct ShirtBatch {
    skin: aurora_assets::SkinInfo,
    levels: Vec<(u8, super::jobs::PreparedGeom)>,
}

impl ShirtBatch {
    fn prepare(rig: &super::anim::Rig, mode: crate::demo::crowd_skin::Mode, high: u32, varying: bool, wanted: u8) -> Self {
        use super::jobs::PreparedGeom;
        use crate::demo::crowd_skin::{garment, level_triangles};
        let order = if varying { [3, 2, 1, 0] } else { [0, 1, 2, 3] };
        let mut requested = order.into_iter().filter(|&lod| wanted & (1 << lod) != 0);
        let first = requested.next().expect("at least one requested shirt level");
        let (skin, faces, lo, hi) = garment(rig, if varying { level_triangles(high, first) } else { high }, mode);
        let mut levels = Vec::with_capacity(4);
        for lod in requested {
            let geom = if varying {
                let (_, faces, lo, hi) = garment(rig, level_triangles(high, lod), mode);
                PreparedGeom::mesh(faces, lo, hi, None)
            } else {
                PreparedGeom::mesh(copy_demo_faces(&faces), lo, hi, None)
            };
            levels.push((lod, geom));
        }
        levels.insert(0, (first, PreparedGeom::mesh(faces, lo, hi, None)));
        Self { skin, levels }
    }
}

/// One private result for the offline scene. No staging slots are held while
/// the renderer starts, and cancelling startup never blocks a sender.
pub(crate) struct DemoShirts {
    ready: std::sync::mpsc::Receiver<ShirtBatch>,
    /// None on the first attempt, then the bit mask of failed levels.
    retry_levels: Option<u8>,
}

impl DemoShirts {
    const ALL: u8 = 0b1111;

    pub(crate) fn start(scene: &super::Scene) -> Option<Self> {
        Self::spawn(scene, None)
    }

    fn spawn(scene: &super::Scene, retry_levels: Option<u8>) -> Option<Self> {
        let wanted = retry_levels.unwrap_or(Self::ALL);
        let mode = crate::demo::crowd_skin::mode()?;
        let (_, high) = crate::demo::crowd_worn()?;
        let varying = crate::demo::crowd_skin::levels().is_some();
        let rig = scene.avatar_lib.rig.clone();
        let (send, ready) = std::sync::mpsc::channel();
        scene.jobs.run_skipped_at_quit(move || {
            let _ = send.send(ShirtBatch::prepare(&rig, mode, high, varying, wanted));
        });
        Some(Self { ready, retry_levels })
    }

    // When every level failed, let the single retry finish before the
    // first sync. Otherwise an object waiting on one failed level would
    // miss a different level becoming ready and have no fallback.
    fn has_fallback(&self) -> bool {
        self.retry_levels.is_some_and(|missing| missing != Self::ALL)
    }

    /// Advance the demo and its capture clock once a complete level is
    /// available or the last attempt has finished.
    pub(crate) fn poll(pending: &mut Option<Self>, scene: &mut super::Scene, renderer: &mut aurora_render::Renderer) -> bool {
        let Some(job) = pending else { return true };
        let batch = match job.ready.try_recv() {
            Ok(batch) => batch,
            Err(std::sync::mpsc::TryRecvError::Empty) => return job.has_fallback(),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                log::error!("demo shirt preparation stopped");
                *pending = None;
                return true;
            }
        };
        let id = crate::demo::CROWD_DENSE_MESH;
        if job.retry_levels.is_none() {
            scene.meshes.insert_demo_skin(id, batch.skin);
        }
        let mut missing = 0;
        for (lod, geom) in batch.levels {
            let key = super::GeomKey::Mesh { id, lod, alt: 0 };
            if job.retry_levels.is_some() && !scene.geom_failed(&key) {
                continue;
            }
            scene.upload_geom(renderer, key, geom);
            scene.pin_demo_shirt(key, |face| renderer.free_mesh(face));
            if scene.geom_failed(&key) {
                missing |= 1 << lod;
            }
        }
        *pending = if missing != 0 && job.retry_levels.is_none() {
            Self::spawn(scene, Some(missing))
        } else {
            None
        };
        pending.as_ref().is_none_or(Self::has_fallback)
    }
}

impl super::Scene {
    pub fn log_demo_animesh(&self, world: &World) {
        let Some(&head) = self.avatar_lib.rig.names.get("mHead") else {
            return;
        };
        for local in [9200, 9201, 9202, 9203, 9205, 9206] {
            let Some((i, _)) = world.objects.iter().find(|(_, o)| o.key.local_id == local) else {
                continue;
            };
            let Some(g) = self.gpu.get(i) else { continue };
            let pose = g
                .skeleton_owner
                .and_then(|id| self.palette_slots.get(&id))
                .and_then(|slot| self.palettes.get(*slot as usize * super::anim::PALETTE_JOINTS + head))
                .map(|p| Mat4::from_cols_array_2d(p).to_scale_rotation_translation().1);
            // faces that cast (the GPU lists keep the casters on the GPU):
            // blended ones too (LLPipeline::renderShadow), unless
            // AURORA_BLEND_SHADOWS=0 leaves out those that are not rigged
            let blend_casts = aurora_render::shadow_cull::blend_casts();
            let casters = g
                .faces
                .iter()
                .filter(|f| f.pass != super::Pass::Hidden && (f.pass != super::Pass::Blend || g.rigged || g.is_avatar || blend_casts))
                .count();
            log::info!(
                "demo animesh {local}: owner {:?}, head {:?}, shadow faces {casters}, center {:.3?}, radius {:.3}",
                g.skeleton_owner,
                pose,
                g.center,
                g.radius
            );
            if std::env::var("AURORA_DEMO_ANIMESH").is_ok_and(|v| matches!(v.as_str(), "alpha" | "alpha-cycle")) {
                let red = g
                    .faces
                    .iter()
                    .filter(|f| self.lists.debug_red.iter().any(|c| c.record == f.record))
                    .count();
                log::info!(
                    "demo animesh alpha {local}: records {}, red {red}, rigged {}, overlay {:?}",
                    g.faces.len(),
                    g.rigged,
                    self.debug_alpha
                );
            }
        }
        // AURORA_DEMO_ANIMESH=far: the fixups of the animesh (ground: an
        // offset of about 4.3 m back west; worn: none) and how far from its
        // point the worn root is drawn (3.5 m, sent at 5 m)
        if crate::demo::animesh_far() {
            for (local, root) in [(9200, false), (9203, true)] {
                let Some((i, o)) = world.objects.iter().find(|(_, o)| o.key.local_id == local) else {
                    continue;
                };
                let fixup = world.animesh_fixups.get(&o.full_id).copied().unwrap_or_default();
                let reach = (root && o.attachment_point() != 0)
                    .then(|| {
                        let wearer = world.objects.parent_of(o)?;
                        let now = Instant::now();
                        let (wp, wr, _) = Self::object_transform(world, wearer, now, 0)?;
                        let (p, _, _) = Self::object_transform(world, i, now, 0)?;
                        let f = super::anchors::attach_frame(world, world.objects.get(wearer)?, o.attachment_point());
                        Some(p.distance(wp + wr * f.pos))
                    })
                    .flatten();
                log::info!(
                    "demo animesh far {local}: fixup offset {:.3?} scale {:.3}, drawn from its point {reach:.3?} m",
                    fixup.offset,
                    fixup.scale
                );
            }
        }
        // (AURORA_DEMO_ANIMESH=churn: stops growing once meshes are freed)
        let (used, len) = self.skin_binds.counts();
        log::info!("demo animesh: skin bindings {used} used of {len}");
    }
    /// Skin and geometry of the synthetic quadruped as mesh asset `id` (the
    /// demo's own, or the next one of AURORA_DEMO_ANIMESH=churn).
    pub fn install_demo_animesh_mesh(&mut self, renderer: &mut aurora_render::Renderer, id: Uuid) {
        self.install_demo_rigged_mesh(renderer, id, None);
    }

    // Both the initial upload and its single retry must free partial
    // allocations before the next level can use the remaining space.
    fn pin_demo_shirt(&mut self, key: super::GeomKey, mut free: impl FnMut(aurora_render::MeshAlloc)) {
        let Some(entry) = self.geoms.get_mut(&key) else { return };
        let super::GeomState::Ready(geom) = &entry.state else { return };
        if geom.faces.len() != 3 || geom.faces.iter().any(Option::is_none) {
            for &face in geom.faces.iter().flatten() {
                free(face);
            }
            entry.state = super::GeomState::Failed;
            log::warn!("demo shirt {key:?}: incomplete upload, discarding this level");
        }
        // Pin failures too. Once collected, a failed level would be requested
        // again from a nonexistent asset and the fallback would stop counting.
        if entry.refs == 0 {
            self.geom_ref(key);
        }
    }

    /// The same skin with, for `dense`, that many triangles in spheres around
    /// the chest, a few centimeters apart (AURORA_DEMO_CROWD=<n>,<worn>: the
    /// triangle count of a worn mesh body, for the picking tests).
    pub fn install_demo_rigged_mesh(&mut self, renderer: &mut aurora_render::Renderer, id: Uuid, dense: Option<u32>) {
        use super::jobs::FaceGeom;
        use aurora_render::SkinVertex;
        let rig = self.avatar_lib.rig.clone();
        let mut local_pos = rig.local_pos.clone();
        for (name, p) in [
            ("mTorso", Vec3::new(0.15, 0.0, 0.1)),
            ("mChest", Vec3::new(0.2, 0.0, 0.0)),
            ("mNeck", Vec3::new(0.3, 0.0, 0.0)),
            ("mHead", Vec3::new(0.2, 0.0, 0.0)),
            ("mTail1", Vec3::new(-0.4, 0.0, 0.1)),
        ] {
            if let Some(&j) = rig.names.get(name) {
                local_pos[j] = p;
            }
        }
        let rest = rig.world_with(&rig.local_rot, Vec3::ZERO, &local_pos, &rig.scale);
        let mut names = vec![String::new(); rig.len()];
        // Prefer canonical m-prefixed names over skeleton aliases.
        for (name, &j) in &rig.names {
            if name.starts_with('m') {
                names[j] = name.clone();
            }
        }
        let skin = aurora_assets::SkinInfo {
            joint_names: names,
            inverse_bind: rest.iter().map(|m| m.inverse()).collect(),
            bind_shape: Mat4::IDENTITY,
            alt_inverse_bind: local_pos.iter().map(|p| Mat4::from_translation(*p)).collect(),
            pelvis_offset: 0.0,
            lock_scale_if_joint_position: true,
        };
        self.meshes.insert_demo_skin(id, skin);
        if let Some(triangles) = dense {
            let Some(&j) = rig.names.get("mChest") else { return };
            let center = rest[j].w_axis.truncate();
            // (a face holds 100 × 100 quads: within 16-bit indices)
            const N: u32 = 100;
            let count = triangles.div_ceil(2 * N * N).max(1);
            let faces: Vec<_> = (0..count)
                .map(|f| {
                    let radius = 0.3 - 0.02 * f as f32 / count as f32;
                    let mut face = FaceGeom {
                        vertices: Vec::new(),
                        indices: Vec::new(),
                        skin: Some(Vec::new()),
                    };
                    for y in 0..=N {
                        let (sin_lat, cos_lat) = (y as f32 / N as f32 * std::f32::consts::PI).sin_cos();
                        for x in 0..=N {
                            let (sin_lon, cos_lon) = (x as f32 / N as f32 * std::f32::consts::TAU).sin_cos();
                            let n = Vec3::new(sin_lat * cos_lon, sin_lat * sin_lon, cos_lat);
                            face.vertices.push(aurora_render::Vertex::new(
                                (center + n * radius).to_array(),
                                n.to_array(),
                                [x as f32 / N as f32, y as f32 / N as f32],
                            ));
                            if let Some(s) = &mut face.skin {
                                s.push(SkinVertex {
                                    joints: [j as u8, 0, 0, 0],
                                    weights: [u16::MAX, 0, 0, 0],
                                });
                            }
                        }
                    }
                    for y in 0..N {
                        for x in 0..N {
                            let a = (y * (N + 1) + x) as u16;
                            let b = a + N as u16 + 1;
                            face.indices.extend([a, b, a + 1, a + 1, b, b + 1]);
                        }
                    }
                    Some(face)
                })
                .collect();
            // Keep the full dense geometry at every distance, shared by the crowd.
            for lod in 0..4 {
                let key = super::GeomKey::Mesh { id, lod, alt: 0 };
                let radius = Vec3::splat(0.3);
                let geom = super::jobs::PreparedGeom::mesh(copy_demo_faces(&faces), center - radius, center + radius, None);
                self.upload_geom(renderer, key, geom);
            }
            return;
        }
        let mut face = FaceGeom {
            vertices: Vec::new(),
            indices: Vec::new(),
            skin: Some(Vec::new()),
        };
        let cube = aurora_prim::generate_volume(&aurora_prim::VolumeParams::default(), 1.0);
        for (name, size) in [
            ("mChest", Vec3::new(0.7, 0.28, 0.28)),
            ("mHead", Vec3::splat(0.23)),
            ("mTail1", Vec3::new(0.6, 0.07, 0.07)),
        ] {
            let Some(&j) = rig.names.get(name) else { continue };
            let transform = Mat4::from_scale_rotation_translation(size, glam::Quat::IDENTITY, rest[j].w_axis.truncate());
            for f in &cube.faces {
                let base = face.vertices.len() as u16;
                for ((p, n), uv) in f.positions.iter().zip(&f.normals).zip(&f.uvs) {
                    let p = transform.transform_point3(Vec3::from_array(*p));
                    face.vertices.push(aurora_render::Vertex::new(p.to_array(), *n, *uv));
                    if let Some(s) = &mut face.skin {
                        s.push(SkinVertex {
                            joints: [j as u8, 0, 0, 0],
                            weights: [u16::MAX, 0, 0, 0],
                        });
                    }
                }
                face.indices.extend(f.indices.iter().map(|i| base + *i));
            }
        }
        // AURORA_DEMO_ANIMESH_TRIS=<n>: about n more triangles, as faces of
        // their own (a fine tube around the chest each), so that what wears
        // the mesh weighs what an avatar of the grid does
        let mut dense = Vec::new();
        if let Some(&j) = rig.names.get("mChest") {
            // (45,000 triangles a tube, a single lighter one for less)
            let wanted = crate::demo::animesh_dense_triangles();
            let side = (wanted / 2).isqrt().clamp(1, 150);
            let center = rest[j].w_axis.truncate();
            for k in 0..wanted.div_ceil(2 * 150 * 150).min(7) {
                let mut tube = FaceGeom {
                    vertices: Vec::with_capacity((side + 1) * (side + 1)),
                    indices: Vec::with_capacity(6 * side * side),
                    skin: Some(vec![
                        SkinVertex {
                            joints: [j as u8, 0, 0, 0],
                            weights: [u16::MAX, 0, 0, 0],
                        };
                        (side + 1) * (side + 1)
                    ]),
                };
                let radius = 0.2 + 0.015 * k as f32;
                for ring in 0..=side {
                    for seg in 0..=side {
                        let (u, v) = (seg as f32 / side as f32, ring as f32 / side as f32);
                        let (sin, cos) = (u * std::f32::consts::TAU).sin_cos();
                        let p = center + Vec3::new(cos * radius, sin * radius, (v - 0.5) * 0.5);
                        tube.vertices
                            .push(aurora_render::Vertex::new(p.to_array(), [cos, sin, 0.0], [u, v]));
                    }
                }
                for ring in 0..side {
                    for seg in 0..side {
                        let a = (ring * (side + 1) + seg) as u16;
                        let b = a + side as u16 + 1;
                        tube.indices.extend([a, a + 1, b, a + 1, b + 1, b]);
                    }
                }
                dense.push(tube);
            }
        }
        for lod in 0..4 {
            let mut faces = vec![Some(FaceGeom {
                vertices: face.vertices.clone(),
                indices: face.indices.clone(),
                skin: face.skin.clone(),
            })];
            faces.extend(dense.iter().map(|t| {
                Some(FaceGeom {
                    vertices: t.vertices.clone(),
                    indices: t.indices.clone(),
                    skin: t.skin.clone(),
                })
            }));
            self.upload_geom(
                renderer,
                super::GeomKey::Mesh { id, lod, alt: 0 },
                super::jobs::PreparedGeom::new(faces, Vec3::splat(-2.0), Vec3::splat(2.0), true, None),
            );
        }
    }

    /// AURORA_DEMO_HAIR: one rigged mesh per layer, a shell around the head
    /// (bound to mHead) and one around the torso (mChest), each its own
    /// face, slightly larger from one layer to the next. With
    /// AURORA_DEMO_LASHES, a small ball inside the head shell too.
    pub fn install_demo_hair(&mut self, renderer: &mut aurora_render::Renderer, demo: crate::demo::HairDemo) {
        use super::jobs::FaceGeom;
        use aurora_render::SkinVertex;
        let rig = self.avatar_lib.rig.clone();
        let rest = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
        let mut names = vec![String::new(); rig.len()];
        for (name, &j) in &rig.names {
            if name.starts_with('m') {
                names[j] = name.clone();
            }
        }
        let seg = demo.segments;
        // a latitude / longitude sphere around a joint, the strands running down it
        let sphere = |name: &str, offset: Vec3, radii: Vec3| -> Option<FaceGeom> {
            let &j = rig.names.get(name)?;
            let center = rest[j].w_axis.truncate() + offset;
            let mut face = FaceGeom {
                vertices: Vec::new(),
                indices: Vec::new(),
                skin: Some(Vec::new()),
            };
            for row in 0..=seg {
                let lat = std::f32::consts::PI * row as f32 / seg as f32;
                for col in 0..=seg {
                    let lon = std::f32::consts::TAU * col as f32 / seg as f32;
                    let n = Vec3::new(lat.sin() * lon.cos(), lat.sin() * lon.sin(), lat.cos());
                    let p = center + n * radii;
                    let uv = [4.0 * col as f32 / seg as f32, row as f32 / seg as f32];
                    face.vertices.push(aurora_render::Vertex::new(p.to_array(), n.to_array(), uv));
                    if let Some(s) = &mut face.skin {
                        s.push(SkinVertex {
                            joints: [j as u8, 0, 0, 0],
                            weights: [u16::MAX, 0, 0, 0],
                        });
                    }
                }
            }
            let at = |row: u32, col: u32| (row * (seg + 1) + col) as u16;
            for row in 0..seg {
                for col in 0..seg {
                    let (a, b, c, d) = (at(row, col), at(row + 1, col), at(row + 1, col + 1), at(row, col + 1));
                    face.indices.extend([a, b, c, a, c, d]);
                }
            }
            Some(face)
        };
        let mut meshes: Vec<(Uuid, Vec<Option<FaceGeom>>)> = (0..demo.layers)
            .map(|layer| {
                let grow = 0.012 * layer as f32;
                let faces = [
                    ("mHead", Vec3::new(0.0, 0.0, 0.07), Vec3::splat(0.14)),
                    ("mChest", Vec3::new(0.0, 0.0, -0.05), Vec3::new(0.2, 0.25, 0.34)),
                ]
                .into_iter()
                .filter_map(|(name, offset, radii)| sphere(name, offset, radii + grow).map(Some))
                .collect();
                (crate::demo::hair_mesh(layer), faces)
            })
            .collect();
        if demo.cards > 0
            && let Some(&j) = rig.names.get("mHead")
        {
            meshes.push((
                crate::demo::HAIR_CARDS_MESH,
                vec![Some(demo_hair_cards(rest[j].w_axis.truncate(), j, demo))],
            ));
        }
        if demo.lashes {
            // behind the face for the default camera (which looks at the
            // back of the head): nearer the camera than the centre of the
            // hair around it, as eyelashes are nearer than a fringe's centre
            meshes.push((
                crate::demo::LASHES_MESH,
                vec![sphere("mHead", Vec3::new(-0.105, 0.0, 0.07), Vec3::splat(0.03))],
            ));
        }
        if demo.sheer {
            // two torso shells 1.5 cm apart: the layer, then the dress over it
            for (id, grow) in [(crate::demo::SHEER_LAYER_MESH, 0.015), (crate::demo::SHEER_DRESS_MESH, 0.03)] {
                let radii = Vec3::new(0.2, 0.25, 0.34) + grow;
                meshes.push((id, vec![sphere("mChest", Vec3::new(0.0, 0.0, -0.05), radii)]));
            }
        }
        if demo.soft_mask {
            // a flat shell around the hips, its texture on the strip whose
            // alpha fades (`crate::demo::TEX_SOFT_MASK`)
            meshes.push((
                crate::demo::SOFT_MASK_MESH,
                vec![sphere("mPelvis", Vec3::new(0.0, 0.0, 0.02), Vec3::new(0.17, 0.2, 0.1))],
            ));
        }
        for (id, faces) in meshes {
            self.meshes.insert_demo_skin(
                id,
                aurora_assets::SkinInfo {
                    joint_names: names.clone(),
                    inverse_bind: rest.iter().map(|m| m.inverse()).collect(),
                    ..Default::default()
                },
            );
            for lod in 0..4 {
                let faces = faces
                    .iter()
                    .map(|f| {
                        f.as_ref().map(|f| FaceGeom {
                            vertices: f.vertices.clone(),
                            indices: f.indices.clone(),
                            skin: f.skin.clone(),
                        })
                    })
                    .collect();
                self.upload_geom(
                    renderer,
                    super::GeomKey::Mesh { id, lod, alt: 0 },
                    super::jobs::PreparedGeom::new(faces, Vec3::splat(-2.0), Vec3::splat(2.0), true, None),
                );
            }
        }
    }

    /// AURORA_DEMO_PHYSICS: the balls of `crate::demo::physics::BALLS`, each
    /// a face skinned to its collision volume only, as the breasts, belly
    /// and butt of a mesh body.
    pub fn install_demo_physics_body(&mut self, renderer: &mut aurora_render::Renderer) {
        use super::jobs::FaceGeom;
        use aurora_render::SkinVertex;
        const SEG: u32 = 16;
        let rig = self.avatar_lib.rig.clone();
        let rest = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
        let mut names = vec![String::new(); rig.len()];
        for (name, &j) in &rig.names {
            names[j] = name.clone();
        }
        let faces: Vec<Option<FaceGeom>> = crate::demo::physics::BALLS
            .iter()
            .filter_map(|&(name, offset, radii)| {
                let &j = rig.names.get(name)?;
                let center = rest[j].w_axis.truncate() + offset;
                let mut vertices = Vec::new();
                for row in 0..=SEG {
                    let lat = std::f32::consts::PI * row as f32 / SEG as f32;
                    for col in 0..=SEG {
                        let lon = std::f32::consts::TAU * col as f32 / SEG as f32;
                        let n = Vec3::new(lat.sin() * lon.cos(), lat.sin() * lon.sin(), lat.cos());
                        let uv = [col as f32 / SEG as f32, row as f32 / SEG as f32];
                        vertices.push(aurora_render::Vertex::new((center + n * radii).to_array(), n.to_array(), uv));
                    }
                }
                let at = |row: u32, col: u32| (row * (SEG + 1) + col) as u16;
                let mut indices = Vec::new();
                for row in 0..SEG {
                    for col in 0..SEG {
                        let (a, b, c, d) = (at(row, col), at(row + 1, col), at(row + 1, col + 1), at(row, col + 1));
                        indices.extend([a, b, c, a, c, d]);
                    }
                }
                let skin = vec![
                    SkinVertex {
                        joints: [j as u8, 0, 0, 0],
                        weights: [u16::MAX, 0, 0, 0],
                    };
                    vertices.len()
                ];
                Some(Some(FaceGeom {
                    vertices,
                    indices,
                    skin: Some(skin),
                }))
            })
            .collect();
        self.meshes.insert_demo_skin(
            crate::demo::physics::BODY_MESH,
            aurora_assets::SkinInfo {
                joint_names: names,
                inverse_bind: rest.iter().map(|m| m.inverse()).collect(),
                ..Default::default()
            },
        );
        for lod in 0..4 {
            let faces = faces
                .iter()
                .map(|f| {
                    f.as_ref().map(|f| FaceGeom {
                        vertices: f.vertices.clone(),
                        indices: f.indices.clone(),
                        skin: f.skin.clone(),
                    })
                })
                .collect();
            self.upload_geom(
                renderer,
                super::GeomKey::Mesh {
                    id: crate::demo::physics::BODY_MESH,
                    lod,
                    alt: 0,
                },
                super::jobs::PreparedGeom::new(faces, Vec3::splat(-2.0), Vec3::splat(2.0), true, None),
            );
        }
    }

    /// AURORA_DEMO_COUPLE_DANCE=<m>,wings: a panel out to each side, rigged to
    /// the third joint of its wing.
    pub fn install_demo_wings(&mut self, renderer: &mut aurora_render::Renderer) {
        use crate::demo::couple_dance::{WING, WINGS_MESH};
        let rig = self.avatar_lib.rig.clone();
        let (size, out) = WING;
        let cube = aurora_prim::generate_volume(&aurora_prim::VolumeParams::default(), 1.0);
        let (mut names, mut inverse_bind, mut faces) = (Vec::new(), Vec::new(), Vec::new());
        let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for (name, side) in [("mWing3Left", 1.0), ("mWing3Right", -1.0)] {
            let Some(&j) = rig.names.get(name) else { return };
            let rest = rig.default_world_inv[j].inverse();
            let panel = Mat4::from_scale_rotation_translation(
                size,
                glam::Quat::IDENTITY,
                rest.w_axis.truncate() + Vec3::new(0.0, side * (out - 0.3), 0.0),
            );
            let (wing, _, _) = super::jobs::volume_to_faces(&cube);
            for mut face in wing.into_iter().flatten() {
                for v in &mut face.vertices {
                    let p = panel.transform_point3(Vec3::from(v.pos));
                    (min, max) = (min.min(p), max.max(p));
                    v.pos = p.to_array();
                }
                let skin = aurora_render::SkinVertex {
                    joints: [names.len() as u8, 0, 0, 0],
                    weights: [u16::MAX, 0, 0, 0],
                };
                face.skin = Some(vec![skin; face.vertices.len()]);
                faces.push(Some(face));
            }
            names.push(name.to_string());
            inverse_bind.push(rest.inverse());
        }
        self.meshes.insert_demo_skin(
            WINGS_MESH,
            aurora_assets::SkinInfo {
                joint_names: names,
                inverse_bind,
                ..Default::default()
            },
        );
        for lod in 0..4 {
            let key = super::GeomKey::Mesh {
                id: WINGS_MESH,
                lod,
                alt: 0,
            };
            self.upload_geom(
                renderer,
                key,
                super::jobs::PreparedGeom::mesh(copy_demo_faces(&faces), min, max, None),
            );
        }
    }

    /// Synthetic quadruped with a custom rest skeleton and smooth alpha fur.
    /// AURORA_DEMO_ANIMESH=points: a bar rigged to the attachment point
    /// "Groin" alone (#1492): the point is a joint of the skeleton, which
    /// the animation turns (LLVOAvatar::getJoint finds attachment points,
    /// indra/newview/llvoavatar.cpp).
    fn install_demo_point_mesh(&mut self, renderer: &mut aurora_render::Renderer) {
        use aurora_render::SkinVertex;
        let rig = self.avatar_lib.rig.clone();
        let Some(&(joint, local)) = rig.skin_points.get(crate::demo::ANIMESH_POINT) else {
            return;
        };
        let point = rig.default_world_inv[joint].inverse() * local;
        self.meshes.insert_demo_skin(
            crate::demo::ANIMESH_POINT_MESH,
            aurora_assets::SkinInfo {
                joint_names: vec![crate::demo::ANIMESH_POINT.to_string()],
                inverse_bind: vec![point.inverse()],
                ..Default::default()
            },
        );
        // a bar 0.4 m long ahead of the point, in skeleton space
        let bar = point * Mat4::from_scale_rotation_translation(Vec3::new(0.4, 0.05, 0.05), glam::Quat::IDENTITY, Vec3::new(0.2, 0.0, 0.0));
        let cube = aurora_prim::generate_volume(&aurora_prim::VolumeParams::default(), 1.0);
        let (mut faces, _, _) = super::jobs::volume_to_faces(&cube);
        let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for face in faces.iter_mut().flatten() {
            for v in &mut face.vertices {
                let p = bar.transform_point3(Vec3::from(v.pos));
                (min, max) = (min.min(p), max.max(p));
                v.pos = p.to_array();
            }
            face.skin = Some(vec![
                SkinVertex {
                    joints: [0, 0, 0, 0],
                    weights: [u16::MAX, 0, 0, 0],
                };
                face.vertices.len()
            ]);
        }
        for lod in 0..4 {
            let faces = faces
                .iter()
                .map(|f| {
                    f.as_ref().map(|f| super::jobs::FaceGeom {
                        vertices: f.vertices.clone(),
                        indices: f.indices.clone(),
                        skin: f.skin.clone(),
                    })
                })
                .collect();
            self.upload_geom(
                renderer,
                super::GeomKey::Mesh {
                    id: crate::demo::ANIMESH_POINT_MESH,
                    lod,
                    alt: 0,
                },
                super::jobs::PreparedGeom::new(faces, min, max, true, None),
            );
        }
    }

    /// AURORA_DEMO_ANIMESH=points: a stem from the root ("Avatar Center")
    /// ahead to the pelvis's rest, its back end rigged to the root and its
    /// front end to mPelvis (#1492).
    fn install_demo_stem_mesh(&mut self, renderer: &mut aurora_render::Renderer) {
        use aurora_render::SkinVertex;
        let rig = self.avatar_lib.rig.clone();
        // the root rests where the pelvis does: one bind for both joints
        let rest = Mat4::from_translation(rig.local_pos[rig.pelvis]);
        self.meshes.insert_demo_skin(
            crate::demo::ANIMESH_STEM_MESH,
            aurora_assets::SkinInfo {
                joint_names: vec!["Avatar Center".to_string(), "mPelvis".to_string()],
                inverse_bind: vec![rest.inverse(), rest.inverse()],
                ..Default::default()
            },
        );
        let stem = rest * Mat4::from_scale_rotation_translation(Vec3::new(0.4, 0.04, 0.04), glam::Quat::IDENTITY, Vec3::new(0.2, 0.0, 0.0));
        let cube = aurora_prim::generate_volume(&aurora_prim::VolumeParams::default(), 1.0);
        let (mut faces, _, _) = super::jobs::volume_to_faces(&cube);
        let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for face in faces.iter_mut().flatten() {
            let mut skin = Vec::with_capacity(face.vertices.len());
            for v in &mut face.vertices {
                // back half on the root, front half on the pelvis
                let joint = u8::from(v.pos[0] > 0.0);
                let p = stem.transform_point3(Vec3::from(v.pos));
                (min, max) = (min.min(p), max.max(p));
                v.pos = p.to_array();
                skin.push(SkinVertex {
                    joints: [joint, 0, 0, 0],
                    weights: [u16::MAX, 0, 0, 0],
                });
            }
            face.skin = Some(skin);
        }
        for lod in 0..4 {
            let faces = faces
                .iter()
                .map(|f| {
                    f.as_ref().map(|f| super::jobs::FaceGeom {
                        vertices: f.vertices.clone(),
                        indices: f.indices.clone(),
                        skin: f.skin.clone(),
                    })
                })
                .collect();
            self.upload_geom(
                renderer,
                super::GeomKey::Mesh {
                    id: crate::demo::ANIMESH_STEM_MESH,
                    lod,
                    alt: 0,
                },
                super::jobs::PreparedGeom::new(faces, min - Vec3::splat(0.5), max + Vec3::splat(0.5), true, None),
            );
        }
    }

    pub fn install_demo_animesh(&mut self, renderer: &mut aurora_render::Renderer) {
        self.install_demo_animesh_mesh(renderer, crate::demo::ANIMESH_MESH);
        if crate::demo::animesh_points() {
            self.install_demo_point_mesh(renderer);
            self.install_demo_stem_mesh(renderer);
        }
        if std::env::var("AURORA_DEMO_ANIMESH").is_ok_and(|v| matches!(v.as_str(), "alpha" | "alpha-cycle")) {
            // No skin metadata or skin vertex stream: sharing an animated
            // parent must not make these mesh children rigged.
            let cube = aurora_prim::generate_volume(&aurora_prim::VolumeParams::default(), 1.0);
            for lod in 0..4 {
                let (faces, min, max) = super::jobs::volume_to_faces(&cube);
                self.upload_geom(
                    renderer,
                    super::GeomKey::Mesh {
                        id: crate::demo::ANIMESH_UNRIGGED_MESH,
                        lod,
                        alt: 0,
                    },
                    super::jobs::PreparedGeom::new(faces, min, max, true, None),
                );
            }
        }
        let rig = self.avatar_lib.rig.clone();
        self.anims.insert(
            crate::demo::ANIMESH_ANIM,
            std::sync::Arc::new(super::anim::BoundAnim::bind(crate::demo::animesh_animation(), &rig)),
        );
        if crate::demo::animesh_far() {
            self.anims.insert(
                crate::demo::ANIMESH_FAR_ANIM,
                std::sync::Arc::new(super::anim::BoundAnim::bind(crate::demo::far_animation(), &rig)),
            );
        }
        self.textures
            .acquire(renderer, crate::demo::ANIMESH_TEXTURE, super::textures::TexSource::Asset);
        self.textures.feed_demo_animesh();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use aurora_net::NetEvent;
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn demo_shirt_can_advance_during_a_retry_only_with_a_complete_level() {
        let (_send, ready) = std::sync::mpsc::channel();
        let mut job = DemoShirts { ready, retry_levels: None };
        assert!(!job.has_fallback());
        for missing in 1..=DemoShirts::ALL {
            job.retry_levels = Some(missing);
            assert_eq!(job.has_fallback(), missing.count_ones() < 4);
        }
    }

    #[test]
    fn demo_shirt_batch_prepares_only_requested_levels_with_complete_streams() {
        use crate::demo::crowd_skin::{Mode, level_triangles};
        use crate::scene::jobs::FaceUpload;
        let lib = AvatarLibrary::load();
        for (varying, wanted, order) in [(false, 0b1111, &[0, 1, 2, 3][..]), (true, 0b0110, &[2, 1][..])] {
            let high = if varying { 32_000 } else { 6_400 };
            let batch = ShirtBatch::prepare(&lib.rig, Mode::Mix, high, varying, wanted);
            assert_eq!(batch.levels.len(), order.len());
            for ((lod, geom), &expected) in batch.levels.into_iter().zip(order) {
                assert_eq!(lod, expected);
                assert_eq!(geom.faces.len(), 3);
                assert_eq!(geom.pick_faces.len(), 3);
                assert!(geom.pick_faces.iter().all(Option::is_some));
                assert!(!geom.joint_bounds.is_empty());
                let mut indices = 0;
                for face in geom.faces {
                    let Some(FaceUpload::Memory(face)) = face else {
                        panic!("shirt preparation must be complete before the renderer starts");
                    };
                    assert_eq!(face.skin.unwrap().len(), face.vertices.len());
                    indices += face.indices.len();
                }
                let triangles = if varying { level_triangles(high, lod) } else { high };
                assert_eq!(indices, 3 * triangles as usize);
            }
        }
    }

    #[test]
    fn demo_shirt_frees_partial_uploads_and_keeps_its_fallback_across_geometry_collection() {
        use crate::scene::{GEOM_KEEP_FRAMES, GeomKey, GeomState, GpuGeom, ObjGpu, Scene};
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        let key = |lod| GeomKey::Mesh {
            id: crate::demo::CROWD_DENSE_MESH,
            lod,
            alt: 0,
        };
        let face = |i: u32| aurora_render::MeshAlloc {
            vertex_offset: i * 3,
            vertex_count: 3,
            index_offset: i * 3,
            index_count: 3,
        };
        let ready = |faces| {
            GeomState::Ready(Arc::new(GpuGeom {
                faces,
                min: Vec3::ZERO,
                max: Vec3::ONE,
                joint_bounds: vec![],
                pick_faces: vec![],
            }))
        };
        scene.geom_insert(key(1), ready(vec![Some(face(0)), Some(face(1)), Some(face(2))]));
        scene.geom_insert(key(2), ready(vec![Some(face(3)), None, Some(face(4))]));
        let mut freed = vec![];
        for lod in [1, 2, 2] {
            scene.pin_demo_shirt(key(lod), |f| freed.push(f));
        }
        assert_eq!(freed, [face(3), face(4)]);
        assert_eq!(scene.geoms[&key(1)].refs, 1);
        assert!(scene.geom_ready(&key(1)).is_some());
        assert!(scene.geom_failed(&key(2)));
        assert_eq!(scene.stand_in(key(2), None), Some(key(1)));
        assert_eq!(scene.stand_in(key(1), None), None);

        // An ordinary failed mesh expires. A shirt has no asset to fetch again.
        let ordinary = GeomKey::Mesh {
            id: Uuid::from_u128(9),
            lod: 2,
            alt: 0,
        };
        scene.geom_insert(ordinary, GeomState::Failed);
        scene.frame += GEOM_KEEP_FRAMES + 1;
        scene.collect_unused_geometry(|_| panic!("freed a pinned shirt face"));
        assert!(!scene.geoms.contains_key(&ordinary));
        let shirt = ObjGpu {
            wanted_geom: Some(key(2)),
            geom: Some(key(1)),
            stand_in: scene.stand_in(key(2), Some(key(1))),
            ..Default::default()
        };
        assert!(shirt.geometry_built());
        assert_eq!(scene.geoms[&key(2)].refs, 1);
        // A retry inherits the existing pin. A second partial upload must
        // still be discarded, without losing the complete fallback.
        scene.geoms.get_mut(&key(2)).unwrap().state = ready(vec![None, Some(face(5)), Some(face(6))]);
        scene.pin_demo_shirt(key(2), |f| freed.push(f));
        assert_eq!(freed, [face(3), face(4), face(5), face(6)]);
        assert_eq!(scene.geoms[&key(2)].refs, 1);
        assert!(scene.geom_failed(&key(2)));
        assert_eq!(scene.stand_in(key(2), shirt.geom), Some(key(1)));
        // A complete upload of the requested level takes priority.
        scene.geoms.get_mut(&key(2)).unwrap().state = ready(vec![Some(face(7)), Some(face(8)), Some(face(9))]);
        scene.pin_demo_shirt(key(2), |_| panic!("freed a complete shirt level"));
        assert_eq!(scene.geoms[&key(2)].refs, 1);
        assert_eq!(scene.stand_in(key(2), shirt.geom), None);
    }

    fn fixture() -> World {
        let mut w = World::new(Arc::new(AvatarLibrary::load()));
        for e in crate::demo::events().into_iter().chain(crate::demo::animesh_events()) {
            w.apply(e);
        }
        w
    }

    fn index(w: &World, local: u32) -> usize {
        w.objects
            .iter()
            .find(|(_, o)| o.key.local_id == local)
            .map(|(i, _)| i)
            .expect("fixture object")
    }

    #[test]
    fn posed_bounds_match_eight_corners_with_reflections_and_extreme_transforms() {
        let bounds = |min, max| JointBounds { joint: 0, min, max };
        let ordinary = bounds(Vec3::new(-1.5, 0.0001, -3.2), Vec3::new(0.7, 4.1, 0.2));
        let check = |m: Mat4, b: JointBounds| {
            let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            let mut any = false;
            for x in [b.min.x, b.max.x] {
                for y in [b.min.y, b.max.y] {
                    for z in [b.min.z, b.max.z] {
                        let p = m.transform_point3(Vec3::new(x, y, z));
                        if p.is_finite() {
                            min = min.min(p);
                            max = max.max(p);
                            any = true;
                        }
                    }
                }
            }
            let bits = |v: Vec3| v.to_array().map(f32::to_bits);
            if let Some((lo, hi)) = transformed_box(m, b.min, b.max) {
                assert!(any);
                assert_eq!((bits(lo), bits(hi)), (bits(min), bits(max)));
            }
            let reference = any.then(|| (bits((min + max) * 0.5), ((max - min) * 0.5).length().max(0.05).to_bits()));
            assert_eq!(posed_bounds(&[b], |_| Some(m)).map(|(c, r)| (bits(c), r.to_bits())), reference);
        };
        for i in 0..128 {
            let t = i as f32 * 0.11;
            let m = Mat4::from_scale_rotation_translation(
                Vec3::new(-0.9, t.cos(), 1.1),
                glam::Quat::from_rotation_x(t),
                Vec3::new(120.0, -4.0, 2560.0),
            ) * Mat4::from_rotation_y(0.7 * t);
            assert!(transformed_box(m, ordinary.min, ordinary.max).is_some());
            check(m, ordinary);
        }
        check(Mat4::IDENTITY, bounds(Vec3::splat(-0.0), Vec3::ZERO));
        check(Mat4::IDENTITY, bounds(Vec3::splat(f32::NAN), Vec3::ONE));
        check(Mat4::from_scale(Vec3::splat(f32::MAX)), bounds(Vec3::splat(0.1), Vec3::splat(2.0)));
        check(Mat4::from_scale(Vec3::splat(f32::INFINITY)), ordinary);
        check(Mat4::from_scale(Vec3::splat(f32::from_bits(1))), ordinary);
    }

    #[test]
    fn ground_and_worn_linksets_have_independent_skeletons() {
        let w = fixture();
        for (mesh, root) in [(9200, 9200), (9202, 9201), (9203, 9203), (9100, 9001)] {
            let i = index(&w, root);
            assert_eq!(
                owner(&w.objects, index(&w, mesh)),
                Some((w.objects.get(i).expect("root").full_id, i))
            );
        }
        let human = members(&w.objects, index(&w, 9001));
        assert!(human.contains(&index(&w, 9100)));
        assert!(!human.contains(&index(&w, 9203)));
        assert!(members(&w.objects, index(&w, 9200)).contains(&index(&w, 9200)));
        assert_eq!(members(&w.objects, index(&w, 9201)).len(), 2);
    }

    /// A worn animesh takes its wearer's weather; an avatar's own skeleton
    /// and an animesh standing on the ground have no wearer.
    #[test]
    fn a_worn_animesh_has_its_wearer_and_a_free_one_none() {
        let w = fixture();
        let id = |local| w.objects.get(index(&w, local)).expect("fixture object").full_id;
        assert_eq!(wearer(&w.objects, &id(9203)), Some(id(9001)));
        assert_eq!(wearer(&w.objects, &id(9200)), None);
        assert_eq!(wearer(&w.objects, &id(9001)), None);
    }

    /// `members` by its definition: the descendants whose `owner` is `root`.
    fn members_by_owner(objects: &ObjectStore, root: usize) -> Vec<usize> {
        let mut result = Vec::new();
        let mut stack = vec![root];
        while let Some(i) = stack.pop() {
            let Some(o) = objects.get(i) else { continue };
            if i != root && owner(objects, i).is_none_or(|(_, p)| p != root) {
                continue;
            }
            result.push(i);
            stack.extend_from_slice(objects.children_of(&o.key));
        }
        result.sort_unstable();
        result
    }

    #[test]
    fn members_match_their_owner_definition() {
        let mut w = fixture();
        for e in crate::demo::crowd_events(3, true) {
            w.apply(e);
        }
        // an animated attachment with a child, and a prim linked below a child
        let worn = index(&w, 9203);
        let region = w.objects.get(worn).expect("worn").key.region;
        let mut u = crate::demo::action_avatar(false);
        u.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        u.local_id = 9250;
        u.full_id = Uuid::from_u128(9250);
        u.parent_id = 9203;
        w.objects.upsert(region, u.clone());
        u.local_id = 9251;
        u.full_id = Uuid::from_u128(9251);
        u.parent_id = 9202;
        w.objects.upsert(region, u);
        let mut checked = 0;
        for (idx, _) in w.objects.iter() {
            let mut fast = members(&w.objects, idx);
            fast.sort_unstable();
            assert_eq!(fast, members_by_owner(&w.objects, idx), "members of {idx}");
            checked += 1;
        }
        assert!(checked > 100);
    }

    #[test]
    fn child_flags_do_not_override_root_and_late_parent_is_deferred() {
        let mut w = fixture();
        let child = index(&w, 9202);
        w.objects.get_mut(child).expect("child").extra.extended_mesh_flags = Some(1);
        let root = index(&w, 9201);
        w.objects.get_mut(root).expect("root").extra.extended_mesh_flags = None;
        assert_eq!(owner(&w.objects, child), None);
        w.objects.get_mut(child).expect("child").parent_id = 99999;
        assert_eq!(owner(&w.objects, child), None);
        w.objects.get_mut(child).expect("child").parent_id = 9202;
        assert_eq!(owner(&w.objects, child), None); // Malformed cycle.
    }

    #[test]
    fn linkset_animation_signals_merge_and_preserve_phase_across_sources() {
        let mut w = fixture();
        let root = index(&w, 9201);
        let child = index(&w, 9202);
        let root_id = w.objects.get(root).expect("root").full_id;
        let child_id = w.objects.get(child).expect("child").full_id;
        let id = crate::demo::ANIMESH_ANIM;
        let mut signals = Signals::default();
        let first = signals.update(&w, root).to_vec();
        assert_eq!(first.len(), 1); // Only the child has a signal.
        assert_eq!(first[0], w.animations_of(&child_id)[0]);
        assert_eq!(signals.update(&w, root), first.as_slice());
        w.apply(NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar: root_id,
            anims: vec![(id, 9)],
        });
        let second = signals.update(&w, root);
        assert_eq!(second[0].sequence, 9);
        assert_eq!(second[0].sequence_start, w.animations_of(&root_id)[0].sequence_start);
        assert_eq!(second[0].continuous_start, first[0].continuous_start);
        w.apply(NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar: root_id,
            anims: vec![],
        });
        let third = signals.update(&w, root);
        assert_eq!(third[0].sequence, 1);
        assert_eq!(third[0].continuous_start, first[0].continuous_start);
        w.apply(NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar: child_id,
            anims: vec![],
        });
        assert!(signals.update(&w, root).is_empty());
        w.apply(NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar: child_id,
            anims: vec![(id, 10)],
        });
        let restarted = signals.update(&w, root).to_vec();
        assert!(restarted[0].continuous_start > first[0].continuous_start);
        w.apply(NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar: child_id,
            anims: vec![],
        });
        w.apply(NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar: child_id,
            anims: vec![(id, 11)],
        });
        let between_frames = signals.update(&w, root);
        assert!(between_frames[0].continuous_start > restarted[0].continuous_start);
        // A restart between consecutive updates can reuse both the
        // animation UUID and sequence. Its receipt clocks must still win.
        let at = between_frames[0].continuous_start + std::time::Duration::from_secs(1);
        let same_sequence = PlayingAnimation::from_signal(id, 11, at, None);
        w.animations.insert(child_id, vec![same_sequence]);
        assert_eq!(signals.update(&w, root), &[same_sequence]);
        assert_eq!(signals.update(&w, root), &[same_sequence]);
    }

    #[test]
    fn posed_bounds_enclose_skinning_outside_the_prim_scale() {
        let b = [
            JointBounds {
                joint: 0,
                min: Vec3::splat(-1.0),
                max: Vec3::ONE,
            },
            JointBounds {
                joint: 1,
                min: Vec3::splat(-1.0),
                max: Vec3::ONE,
            },
        ];
        let transforms = [Mat4::from_translation(Vec3::X * 10.0), Mat4::from_translation(Vec3::X * -7.0)];
        let (center, radius) = posed_bounds(&b, |j| Some(transforms[j as usize])).expect("finite bounds");
        for x in [-8.0, 11.0] {
            assert!((Vec3::new(x, 1.0, 1.0) - center).length() <= radius + 1e-5);
        }
        assert!(radius > 9.0);
        assert_eq!(posed_bounds(&b, |_| None), None);
    }

    #[test]
    fn root_skin_overrides_load_without_touching_the_wearers_skeleton() {
        let mut w = fixture();
        let lib = w.avatar_lib.clone();
        let cache = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/animesh-tests")
            .join(Uuid::new_v4().to_string());
        let mut scene = super::super::Scene::new(cache, lib.clone());
        let now = Instant::now();
        let human = index(&w, 9001);
        let human_id = w.objects.get(human).expect("avatar").full_id;
        let (before, _) = scene.skeleton_of(&w, human_id, human, now);
        let chest = lib.rig.names["mChest"];
        let offset = Vec3::new(0.7, 0.0, 0.03);
        scene.meshes.insert_demo_skin(
            crate::demo::ANIMESH_MESH,
            aurora_assets::SkinInfo {
                joint_names: vec!["mChest".into()],
                inverse_bind: vec![Mat4::IDENTITY],
                alt_inverse_bind: vec![Mat4::from_translation(offset)],
                ..Default::default()
            },
        );
        let (after, _) = scene.skeleton_of(&w, human_id, human, now);
        assert!(Arc::ptr_eq(&before, &after));
        for local in [9200, 9201, 9203] {
            let root = index(&w, local);
            let id = w.objects.get(root).expect("root").full_id;
            let (base, dz) = scene.skeleton_of(&w, id, root, now);
            assert_eq!(base.local_pos[chest], offset);
            assert_eq!(dz, 0.0);
            assert!(!Arc::ptr_eq(&base, &after));
        }
        let worn = index(&w, 9203);
        w.objects.get_mut(worn).expect("worn").extra.extended_mesh_flags = None;
        let (normal_attachment, _) = scene.skeleton_of(&w, human_id, human, now);
        assert_eq!(normal_attachment.local_pos[chest], offset);
        w.objects.get_mut(worn).expect("worn").extra.extended_mesh_flags = Some(1);
        let (restored, _) = scene.skeleton_of(&w, human_id, human, now);
        assert_eq!(restored.local_pos[chest], before.local_pos[chest]);
    }

    #[test]
    fn control_skeleton_has_no_procedural_head_or_eye_motion() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let mut c = super::super::anim::Controller::for_control_avatar();
        let mut palette = vec![Mat4::IDENTITY.to_cols_array_2d(); rig.len()];
        let now = Instant::now();
        c.evaluate(rig, now, None, &mut palette);
        c.evaluate(rig, now + Duration::from_secs(5), None, &mut palette);
        for (m, inv) in palette.iter().zip(&rig.default_world_inv) {
            assert!((Mat4::from_cols_array_2d(m) * *inv).abs_diff_eq(Mat4::IDENTITY, 1e-5));
        }
    }
}
