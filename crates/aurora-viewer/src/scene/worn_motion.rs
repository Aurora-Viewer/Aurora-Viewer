//! Worn motion: hair and hanging clothes of the own avatar move on top of
//! their skinned pose. Local drawing only (nothing is sent, nothing on the
//! object changes), off by default, and only what `aurora_cloth::classify`
//! is sure of, or what the wearer ticks.
//!
//! Each frame the net points of every moving item are skinned here, the
//! solver (`aurora_cloth`) moves them, and only what it moved them by goes to
//! the GPU, into the palette buffer (object.wgsl `cloth_offset`): skinning
//! itself stays on the GPU.

use super::{GeomKey, Scene, anim};
use crate::world::World;
use aurora_cloth::classify::{self, Choice, Landmarks, Region, Why};
use aurora_cloth::wrap::Wrap;
use aurora_cloth::{Capsule, Engine, Hair, Layer};
use aurora_render::{Renderer, SkinVertex};
use glam::{Mat4, Vec3};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Instant;
use uuid::Uuid;

/// Whether geometry built from now on keeps what the solver needs of its
/// skinned faces. Set once the setting is on, before meshes are built.
static KEEP_SOURCES: AtomicBool = AtomicBool::new(false);

pub fn keep_sources() -> bool {
    KEEP_SOURCES.load(Relaxed)
}

/// A skinned face as the GPU holds it, in the GPU's vertex numbering.
pub struct WornSource {
    pub positions: Vec<[f32; 3]>,
    pub skin: Vec<SkinVertex>,
    pub indices: Vec<u16>,
}

#[derive(Default, Clone)]
pub struct Config {
    pub enabled: bool,
    /// The wearer's say per worn item (inventory item id, else object id).
    pub choices: HashMap<Uuid, bool>,
}

/// What the menu shows about one worn item.
#[derive(Clone, Copy, Debug)]
pub struct Info {
    pub why: Why,
    pub moves: bool,
}

/// Distance between the points of a net, and the most points one item gets.
const CELL: f32 = 0.03;
const MOST_POINTS: usize = 2500;
/// No vertex is drawn farther than this from its skinned place.
const MOST_OFFSET: f32 = 0.3;
/// Items with more vertices are left alone.
const MOST_VERTICES: usize = 200_000;
/// Palette vectors per skeleton-sized slot of the palette buffer.
const SLOT_VECTORS: usize = anim::PALETTE_JOINTS * 4;
/// The most room the skinned pose keeps between a net point and the body that
/// the solver may not take away. The capsules are thinner than many bodies;
/// the creator's own pose is what is known to stay outside (m).
const KEPT_GAP: f32 = 0.04;
/// A frame longer than this is a stall: the pose has jumped too far to be
/// followed (s; the engine takes no more at once).
const LONGEST_FRAME: f32 = 0.1;

/// The body, as capsules between joints: from, to, radius, and how far up
/// (in the joint's own axes) each end is moved.
const BODY: [(&str, f32, &str, f32, f32); 17] = [
    ("mHead", 0.05, "mHead", 0.09, 0.092),
    ("mNeck", 0.0, "mHead", 0.0, 0.048),
    ("mChest", 0.0, "mNeck", 0.0, 0.11),
    ("mTorso", 0.0, "mChest", 0.0, 0.11),
    ("mPelvis", 0.0, "mTorso", 0.0, 0.12),
    ("mCollarLeft", 0.0, "mShoulderLeft", 0.0, 0.05),
    ("mCollarRight", 0.0, "mShoulderRight", 0.0, 0.05),
    ("mShoulderLeft", 0.0, "mElbowLeft", 0.0, 0.045),
    ("mShoulderRight", 0.0, "mElbowRight", 0.0, 0.045),
    ("mElbowLeft", 0.0, "mWristLeft", 0.0, 0.032),
    ("mElbowRight", 0.0, "mWristRight", 0.0, 0.032),
    ("mHipLeft", 0.0, "mKneeLeft", 0.0, 0.08),
    ("mHipRight", 0.0, "mKneeRight", 0.0, 0.08),
    ("mKneeLeft", 0.0, "mAnkleLeft", 0.0, 0.055),
    ("mKneeRight", 0.0, "mAnkleRight", 0.0, 0.055),
    ("mHipLeft", 0.0, "mHipRight", 0.0, 0.09),
    ("mShoulderLeft", 0.0, "mShoulderRight", 0.0, 0.06),
];

/// One face of an item: its draw record and vertices.
#[derive(Clone, Copy, PartialEq)]
struct Face {
    record: u32,
    first_vertex: u32,
    te: u8,
}

/// A worn rigged item and what was found out about it.
#[derive(Clone, PartialEq)]
struct Found {
    object: usize,
    key: GeomKey,
    asset: Uuid,
    item: Uuid,
    name: String,
    faces: Vec<Face>,
}

/// One item the solver moves.
struct Part {
    layer: usize,
    wrap: Wrap,
    /// Vertex and net point of the vertices whose skinned place poses the net.
    samples: Vec<(u32, u32)>,
    /// Their bind place, joints and weights.
    skin: Vec<(Vec3, SkinVertex)>,
    /// The record that says how this item is placed.
    record: u32,
    points: usize,
    /// First vector of the net's offsets in the bank.
    offsets_at: usize,
    /// Records, with where their bindings start in the bank.
    faces: Vec<(Face, usize, usize)>,
}

struct Sim {
    engine: Engine,
    parts: Vec<Part>,
    /// Positions of the engine are counted from here (region axes).
    origin: Vec3,
    /// Still in the rest pose it was made in.
    fresh: bool,
}

#[derive(Default)]
pub struct WornMotion {
    pub config: Config,
    found: Vec<Found>,
    sim: Option<Sim>,
    info: HashMap<usize, (Uuid, Info)>,
    /// First slot and count of the palette slots holding the bank.
    bank: Option<(u32, u32)>,
    last: Option<Instant>,
    /// Records that carry a binding now.
    bound: Vec<u32>,
    spent: (f32, u32),
    /// The farthest a net point was moved since the last report (m), and the
    /// points the solver lost (not a number), drawn as skinned instead.
    moved_most: (f32, u32),
    /// Frames since the last report after which the net started again.
    stalls: u32,
}

impl WornMotion {
    /// The scene dropped all its palette slots and records.
    pub(super) fn forget(&mut self) {
        self.found.clear();
        self.sim = None;
        self.info.clear();
        self.bank = None;
        self.bound.clear();
        self.last = None;
    }
}

/// Matrix that places a vertex of a skinned record, as object.wgsl
/// `placed_model` does.
struct Placer<'a> {
    palettes: &'a [[[f32; 4]; 4]],
    binds: &'a [aurora_render::SkinBind],
    anchor: Mat4,
    palette: usize,
    bind: usize,
}

impl Placer<'_> {
    fn joint(&self, j: usize) -> Mat4 {
        let Some(b) = self.binds.get(self.bind + j) else {
            return Mat4::IDENTITY;
        };
        let joint = self
            .palettes
            .get(self.palette + b.joint[0] as usize)
            .map_or(Mat4::IDENTITY, Mat4::from_cols_array_2d);
        joint * Mat4::from_cols_array_2d(&b.inverse_bind)
    }

    /// `cache`: the joint matrices of this item already worked out.
    fn place(&self, p: Vec3, s: &SkinVertex, cache: &mut [Option<Mat4>; 256]) -> Vec3 {
        let mut sum = Vec3::ZERO;
        let mut total = 0.0;
        for (&j, &w) in s.joints.iter().zip(&s.weights) {
            if w == 0 {
                continue;
            }
            let m = *cache[usize::from(j)].get_or_insert_with(|| self.anchor * self.joint(usize::from(j)));
            let w = f32::from(w);
            sum += m.transform_point3(p) * w;
            total += w;
        }
        if total > 0.0 { sum / total } else { p }
    }
}

impl Scene {
    /// What is known about a worn item, for its menu.
    pub fn worn_motion_info(&self, object: usize) -> Option<(Uuid, Info)> {
        self.worn_motion.info.get(&object).copied()
    }

    /// Set once the setting is on: meshes built from now on can move.
    pub fn set_worn_motion(&mut self, config: Config) {
        if config.enabled {
            KEEP_SOURCES.store(true, Relaxed);
        }
        if config.choices != self.worn_motion.config.choices {
            // judged again with the new say
            self.worn_motion.found.clear();
        }
        self.worn_motion.config = config;
    }

    /// A border crossing changed what positions are counted from: the figure
    /// stays where it is on the avatar, so only its origin moves.
    pub fn shift_worn_motion(&mut self, delta: Vec3) {
        if let Some(sim) = &mut self.worn_motion.sim {
            sim.origin += delta;
        }
    }

    /// Step the worn motion and put its offsets in the palette buffer. Runs
    /// once the anchors of this frame are written; adds to `moved` what has
    /// to be uploaded.
    pub(super) fn update_worn_motion(&mut self, renderer: &mut Renderer, world: &World, now: Instant, moved: &mut Vec<Range<usize>>) {
        if !self.worn_motion.config.enabled {
            self.stop_worn_motion(renderer);
            return;
        }
        let began = Instant::now();
        let found = self.worn_items(world);
        if found != self.worn_motion.found {
            self.stop_worn_motion(renderer);
            self.worn_motion.found = found;
            self.build_worn_motion(renderer, world, moved);
        }
        let dt = self.worn_motion.last.map_or(0.0, |t| now.duration_since(t).as_secs_f32());
        self.worn_motion.last = Some(now);
        // after a stall, start again from the skinned pose rather than throw
        // the net after it
        if dt > LONGEST_FRAME
            && let Some(sim) = &mut self.worn_motion.sim
        {
            sim.fresh = true;
            self.worn_motion.stalls += 1;
        }
        self.step_worn_motion(renderer, dt.min(LONGEST_FRAME), moved);
        let spent = &mut self.worn_motion.spent;
        spent.0 += began.elapsed().as_secs_f32();
        spent.1 += 1;
        if spent.1 >= 300 {
            if let Some(sim) = &self.worn_motion.sim {
                let points: usize = sim.parts.iter().map(|p| p.points).sum();
                let (most, lost) = self.worn_motion.moved_most;
                log::info!(
                    "worn motion: {:.2} ms a frame, {} items, {} net points, moved up to {:.3} m, {lost} lost, {} stalls",
                    spent.0 * 1000.0 / spent.1 as f32,
                    sim.parts.len(),
                    points,
                    most,
                    self.worn_motion.stalls
                );
            }
            *spent = (0.0, 0);
            self.worn_motion.moved_most = (0.0, 0);
            self.worn_motion.stalls = 0;
        }
    }

    /// Take the offsets off every face again. The bank's slots are kept.
    fn stop_worn_motion(&mut self, renderer: &mut Renderer) {
        for record in self.worn_motion.bound.drain(..) {
            renderer.records.set_cloth(record, [0; 4]);
        }
        self.worn_motion.sim = None;
        self.worn_motion.found.clear();
        self.worn_motion.info.clear();
    }

    /// The rigged meshes the own avatar wears, whose geometry is ready.
    fn worn_items(&self, world: &World) -> Vec<Found> {
        let mut found = Vec::new();
        let Some(me) = world.objects.index_of_uuid(&world.agent_id).and_then(|i| world.objects.get(i)) else {
            return found;
        };
        // object, depth, and the root of the attachment it belongs to
        let mut stack: Vec<(usize, u8, usize)> = world.objects.children_of(&me.key).iter().map(|&c| (c, 0, c)).collect();
        while let Some((idx, depth, root)) = stack.pop() {
            let Some(object) = world.objects.get(idx) else { continue };
            if depth < 16 {
                stack.extend(world.objects.children_of(&object.key).iter().map(|&c| (c, depth + 1, root)));
            }
            let Some(gpu) = self.gpu.get(idx) else { continue };
            if gpu.hud || !gpu.rigged || gpu.skeleton_owner != Some(world.agent_id) {
                continue;
            }
            let Some(key) = gpu.geom else { continue };
            let Some(sculpt) = object.visual_volume().sculpt else { continue };
            let worn = world.objects.get(root).and_then(|o| o.attachment_item_id());
            let item = match worn {
                Some(worn) if idx == root => worn,
                // a child's object id changes at every wear; its mesh does not
                Some(worn) => Uuid::from_u128(worn.as_u128() ^ sculpt.texture.as_u128().rotate_left(1)),
                None => object.full_id,
            };
            let name = worn
                .and_then(|i| world.inventory.items.get(&i))
                .map(|i| i.name.clone())
                .unwrap_or_default();
            found.push(Found {
                object: idx,
                key,
                asset: sculpt.texture,
                item,
                name,
                faces: gpu
                    .faces
                    .iter()
                    .filter_map(|f| {
                        Some(Face {
                            record: f.record,
                            first_vertex: u32::try_from(f.cmd.base_vertex).ok()?,
                            te: f.te_index,
                        })
                    })
                    .collect(),
            });
        }
        found.sort_by_key(|f| f.object);
        found
    }

    /// The posed place of a joint of the own avatar, in region axes.
    fn joint_at(&self, palette: usize, anchor: Mat4, name: &str, up: f32) -> Option<Vec3> {
        let j = *self.avatar_lib.rig.names.get(name)?;
        let joint = Mat4::from_cols_array_2d(self.palettes.get(palette + j)?);
        Some((anchor * joint).transform_point3(Vec3::new(0.0, 0.0, up)))
    }

    /// The joint matrices of the avatar standing upright in its shape.
    fn worn_rest(&self, owner: &Uuid) -> Vec<[[f32; 4]; 4]> {
        let rig = &self.avatar_lib.rig;
        let world = match self.skeleton_base(owner) {
            Some(base) => rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale),
            None => rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale),
        };
        world.iter().map(Mat4::to_cols_array_2d).collect()
    }

    fn rest_joint(&self, rest: &[[[f32; 4]; 4]], name: &str, up: f32) -> Vec3 {
        let joint = self.avatar_lib.rig.names.get(name).and_then(|&j| rest.get(j));
        joint.map_or(Vec3::ZERO, |m| {
            Mat4::from_cols_array_2d(m).transform_point3(Vec3::new(0.0, 0.0, up))
        })
    }

    /// The body capsules of the rest pose, counted from `from`.
    fn rest_body(&self, rest: &[[[f32; 4]; 4]], from: Vec3) -> Vec<Capsule> {
        BODY.iter()
            .map(|&(a, up_a, b, up_b, r)| Capsule {
                a: (self.rest_joint(rest, a, up_a) - from).to_array(),
                b: (self.rest_joint(rest, b, up_b) - from).to_array(),
                r,
            })
            .collect()
    }

    fn worn_body(&self, palette: usize, anchor: Mat4, origin: Vec3) -> Vec<Capsule> {
        BODY.iter()
            .map(|&(a, up_a, b, up_b, r)| {
                let a = self.joint_at(palette, anchor, a, up_a);
                let b = self.joint_at(palette, anchor, b, up_b);
                let (a, b) = (a.unwrap_or(origin), b.unwrap_or(origin));
                Capsule {
                    a: (a - origin).to_array(),
                    b: (b - origin).to_array(),
                    r,
                }
            })
            .collect()
    }

    /// The matrix that places the skeleton of a record.
    fn worn_anchor(&self, renderer: &Renderer, record: u32) -> Option<(Mat4, usize, usize)> {
        use aurora_render::flags;
        let rec = renderer.records.get(record)?;
        if rec.flags[0] & flags::SKINNED == 0 {
            return None;
        }
        let palette = rec.flags[1] as usize;
        let anchor = if rec.flags[0] & flags::ANCHORED != 0 {
            Mat4::from_cols_array_2d(self.palettes.get(palette + aurora_render::SKELETON_ANCHOR as usize)?)
        } else {
            Mat4::from_cols_array_2d(&rec.model)
        };
        Some((anchor, palette, rec.flags[2] as usize))
    }

    /// Classify every item, and make one solver for those that move.
    fn build_worn_motion(&mut self, renderer: &mut Renderer, world: &World, moved: &mut Vec<Range<usize>>) {
        let found = std::mem::take(&mut self.worn_motion.found);
        // skirts first, hair last: each layer stays outside those before it
        let mut built: Vec<(bool, Part, Layer)> = Vec::new();
        let mut origin = None;
        let rest_pose = self.worn_rest(&world.agent_id);
        let rest_pelvis = self.rest_joint(&rest_pose, "mPelvis", 0.0);
        let upright = self.rest_body(&rest_pose, Vec3::ZERO);
        let body = self.rest_body(&rest_pose, rest_pelvis);
        for f in &found {
            let Some(face) = f.faces.first() else { continue };
            let Some((anchor, palette, binds)) = self.worn_anchor(renderer, face.record) else {
                continue;
            };
            let Some(pelvis) = self.joint_at(palette, anchor, "mPelvis", 0.0) else {
                continue;
            };
            origin.get_or_insert(pelvis);
            let Some(geom) = self.geom_ready(&f.key) else { continue };
            let Some(joint_names) = self.meshes.skin(&f.asset).map(|s| s.joint_names.clone()) else {
                continue;
            };
            // one vertex list for the whole item
            let (mut positions, mut skin, mut tris) = (Vec::new(), Vec::new(), Vec::new());
            let mut faces = Vec::new();
            for face in &f.faces {
                let Some(source) = geom.pick_faces.get(usize::from(face.te)).and_then(|p| p.as_ref()?.worn.as_deref()) else {
                    continue;
                };
                let first = positions.len();
                positions.extend(source.positions.iter().map(|&p| Vec3::from_array(p)));
                skin.extend_from_slice(&source.skin);
                tris.extend(
                    source
                        .indices
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .map(|t| t.map(|i| first as u32 + u32::from(i)))
                        .filter(|t| t.iter().all(|&i| (i as usize) < positions.len())),
                );
                faces.push((*face, first, source.positions.len()));
            }
            if positions.is_empty() || positions.len() > MOST_VERTICES || skin.len() != positions.len() {
                continue;
            }
            // classified in skeleton space, where the avatar stands upright
            let skeleton = Placer {
                palettes: &rest_pose,
                binds: self.skin_binds.list(),
                anchor: Mat4::IDENTITY,
                palette: 0,
                bind: binds,
            };
            let mut cache = [None; 256];
            let rest: Vec<[f32; 3]> = positions
                .iter()
                .zip(&skin)
                .map(|(&p, s)| skeleton.place(p, s, &mut cache).to_array())
                .collect();
            let regions: Vec<Region> = joint_names.iter().map(|n| classify::region_of(n)).collect();
            let weights: Vec<[(Region, f32); 4]> = skin
                .iter()
                .map(|s| {
                    std::array::from_fn(|k| {
                        let region = regions.get(usize::from(s.joints[k])).copied().unwrap_or(Region::Other);
                        (region, f32::from(s.weights[k]) / 65535.0)
                    })
                })
                .collect();
            let joint = |name, up| self.rest_joint(&rest_pose, name, up);
            let head = joint("mHead", 0.07);
            let hips = joint("mPelvis", 0.0).z;
            let marks = Landmarks {
                head: head.to_array(),
                neck_z: joint("mNeck", 0.0).z,
                waist_z: joint("mTorso", 0.0).z,
                hip_z: hips - 0.05,
                knee_z: joint("mKneeLeft", 0.0).z,
            };
            let stats = classify::measure(&rest, &weights, &upright, &marks);
            let verdict = classify::classify(&stats, &f.name);
            let choice = match self.worn_motion.config.choices.get(&f.item) {
                Some(true) => Choice::Moves,
                Some(false) => Choice::Still,
                None => Choice::Auto,
            };
            let moves = verdict.moves(choice);
            let info = Info { why: verdict.why, moves };
            self.worn_motion.info.insert(f.object, (f.item, info));
            log::info!(
                "worn motion: {:?} {:?} ({:?}), moves: {moves}, {} vertices",
                f.name,
                verdict.kind,
                verdict.why,
                rest.len()
            );
            if !moves {
                continue;
            }
            let as_hair = verdict.as_hair(&stats);
            let hold = classify::hold(&rest, as_hair, &upright, &marks);
            // the net is made in the rest pose, moved to where the engine's figure is
            let made: Vec<[f32; 3]> = rest.iter().map(|&p| (Vec3::from_array(p) - rest_pelvis).to_array()).collect();
            let mut size = CELL;
            let (wrap, layer) = loop {
                let (wrap, layer) = Wrap::new("worn", &made, &tris, &hold, &body, size);
                if layer.x.len() <= MOST_POINTS || size > 0.12 {
                    break (wrap, layer);
                }
                size *= 1.4;
            };
            let samples = wrap.samples(4);
            let skin_samples = samples.iter().map(|&(v, _)| (positions[v as usize], skin[v as usize])).collect();
            built.push((
                as_hair,
                Part {
                    layer: 0,
                    points: layer.x.len(),
                    wrap,
                    samples,
                    skin: skin_samples,
                    record: face.record,
                    offsets_at: 0,
                    faces,
                },
                layer,
            ));
        }
        self.worn_motion.found = found;
        let Some(origin) = origin.filter(|_| !built.is_empty()) else {
            return;
        };
        built.sort_by_key(|b| b.0);
        let mut layers = Vec::new();
        let mut parts = Vec::new();
        for (i, (_, mut part, layer)) in built.into_iter().enumerate() {
            part.layer = i;
            layers.push(layer);
            parts.push(part);
        }
        self.bind_worn_motion(renderer, &mut parts, moved);
        let engine = Engine::new(layers, Hair::new(3, Vec::new()), body);
        self.worn_motion.sim = Some(Sim {
            engine,
            parts,
            origin,
            fresh: true,
        });
    }

    /// Room in the palette buffer for the bindings and offsets, and the
    /// records pointed at it.
    fn bind_worn_motion(&mut self, renderer: &mut Renderer, parts: &mut [Part], moved: &mut Vec<Range<usize>>) {
        let binds: usize = parts.iter().flat_map(|p| &p.faces).map(|f| f.2).sum();
        let points: usize = parts.iter().map(|p| p.points).sum();
        let slots = (binds + points).div_ceil(SLOT_VECTORS) as u32;
        let first = match self.worn_motion.bank {
            Some((first, have)) if have >= slots => first,
            old => {
                // slots of its own at the end, so that they lie together;
                // those given up can carry a skeleton again
                if let Some((first, have)) = old {
                    self.palette_free.extend(first..first + have);
                }
                let first = self.palette_count;
                self.palette_count += slots;
                self.worn_motion.bank = Some((first, slots));
                first
            }
        };
        let end = self.palette_count as usize * anim::PALETTE_JOINTS;
        if self.palettes.len() < end {
            self.palettes.resize(end, [[0.0; 4]; 4]);
        }
        let base = first as usize * SLOT_VECTORS;
        let range = first as usize * anim::PALETTE_JOINTS..(first + slots) as usize * anim::PALETTE_JOINTS;
        let bank = self.palettes[range.clone()].as_flattened_mut();
        bank.fill([0.0; 4]);
        let (mut at, mut offsets) = (0, binds);
        for part in parts.iter_mut() {
            part.offsets_at = offsets;
            let bind = part.wrap.bind();
            for &(face, from, count) in &part.faces {
                for (v, &(tri, w)) in bind.iter().skip(from).take(count).enumerate() {
                    let packed = (w[0].clamp(0.0, 1.0) * 4095.0).round() + 4096.0 * (w[1].clamp(0.0, 1.0) * 4095.0).floor();
                    bank[at + v] = [tri[0] as f32, tri[1] as f32, tri[2] as f32, packed];
                }
                renderer.records.set_cloth(
                    face.record,
                    [(base + at) as u32, (base + offsets) as u32, face.first_vertex, count as u32],
                );
                self.worn_motion.bound.push(face.record);
                at += count;
            }
            offsets += part.points;
        }
        self.palette_fresh.extend((first..first + slots).map(|s| s as usize));
        moved.push(range);
    }

    /// Pose the nets, run the solver and write what it moved.
    fn step_worn_motion(&mut self, renderer: &Renderer, dt: f32, moved: &mut Vec<Range<usize>>) {
        let Some(mut sim) = self.worn_motion.sim.take() else {
            return;
        };
        let Some((first, _)) = self.worn_motion.bank else { return };
        let Some((anchor, palette, _)) = sim.parts.first().and_then(|p| self.worn_anchor(renderer, p.record)) else {
            self.worn_motion.sim = Some(sim);
            return;
        };
        // keep the figure near the engine's origin
        if let Some(pelvis) = self.joint_at(palette, anchor, "mPelvis", 0.0)
            && pelvis.distance_squared(sim.origin) > 16.0
        {
            let d = pelvis - sim.origin;
            sim.engine.shift(d.to_array());
            sim.origin += d;
        }
        let body = self.worn_body(palette, anchor, sim.origin);
        sim.engine.body_to.copy_from_slice(&body);
        let mut places = Vec::new();
        for part in &sim.parts {
            let Some((anchor, palette, bind)) = self.worn_anchor(renderer, part.record) else {
                continue;
            };
            let place = Placer {
                palettes: &self.palettes,
                binds: self.skin_binds.list(),
                anchor,
                palette,
                bind,
            };
            let mut cache = [None; 256];
            places.clear();
            places.extend(
                part.skin
                    .iter()
                    .map(|(p, s)| (place.place(*p, s, &mut cache) - sim.origin).to_array()),
            );
            part.wrap
                .pose_samples(&part.samples, &places, &mut sim.engine.layers[part.layer].to);
        }
        if sim.fresh {
            sim.engine.reset();
            sim.fresh = false;
        }
        // the whole frame's time: told less than the pose really moved through,
        // the solver would throw the net about at every slow frame
        if sim.engine.advance(dt) == 0 {
            self.worn_motion.sim = Some(sim);
            return;
        }
        let range = first as usize * anim::PALETTE_JOINTS
            ..self.palette_count.min(first + self.worn_motion.bank.map_or(0, |b| b.1)) as usize * anim::PALETTE_JOINTS;
        if let Some(bank) = self.palettes.get_mut(range.clone()) {
            let bank = bank.as_flattened_mut();
            let (mut lo, mut hi) = (usize::MAX, 0);
            let (mut most, mut lost) = self.worn_motion.moved_most;
            for part in &sim.parts {
                let net = &sim.engine.layers[part.layer];
                for ((&x, &to), v) in net.x.iter().zip(&net.to).zip(bank.iter_mut().skip(part.offsets_at)) {
                    let (x, to) = (Vec3::from_array(x), Vec3::from_array(to));
                    let mut o = x - to;
                    if o.is_finite() {
                        if o != Vec3::ZERO {
                            o = keep_clear(&sim.engine.body_to, to, x) - to;
                        }
                        most = most.max(o.length());
                        o = o.clamp_length_max(MOST_OFFSET);
                    } else {
                        lost += 1;
                        o = Vec3::ZERO;
                    }
                    // w stays 0: never the weather's header mark
                    *v = [o.x, o.y, o.z, 0.0];
                }
                lo = lo.min(part.offsets_at);
                hi = hi.max(part.offsets_at + part.points);
            }
            if lo < hi {
                moved.push(range.start + lo / 4..range.start + hi.div_ceil(4));
            }
            self.worn_motion.moved_most = (most, lost);
        }
        self.worn_motion.sim = Some(sim);
    }
}

/// How far `p` is from the nearest capsule (outside positive), and the way out.
fn off_capsules(body: &[Capsule], p: Vec3) -> (f32, Vec3) {
    let mut nearest = (f32::MAX, Vec3::ZERO);
    for c in body {
        let way = p - Vec3::from_array(c.a).lerp(Vec3::from_array(c.b), c.along(p.to_array()));
        let far = way.length();
        if far - c.r < nearest.0 && far > 1e-6 {
            nearest = (far - c.r, way / far);
        }
    }
    nearest
}

/// `x` moved out until it is as far from the body as its skinned place is, up
/// to [`KEPT_GAP`], so that moving never clips worse than not moving.
fn keep_clear(body: &[Capsule], skinned: Vec3, x: Vec3) -> Vec3 {
    let want = off_capsules(body, skinned).0.min(KEPT_GAP);
    let (have, way) = off_capsules(body, x);
    if have < want { x + way * (want - have) } else { x }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moved_point_stays_as_clear_as_the_skinned_one() {
        let body = [Capsule {
            a: [0.0, 0.0, 0.0],
            b: [0.0, 0.0, 1.0],
            r: 0.1,
        }];
        let at = |x| Vec3::new(x, 0.0, 0.5);
        // styled far out: the point may swing in, but not closer than the kept gap
        assert!(keep_clear(&body, at(0.3), at(0.05)).abs_diff_eq(at(0.1 + KEPT_GAP), 1e-5));
        assert_eq!(keep_clear(&body, at(0.3), at(0.2)), at(0.2));
        // styled close to the body: no farther out than it was
        assert!(keep_clear(&body, at(0.11), at(0.105)).abs_diff_eq(at(0.11), 1e-5));
        // styled inside: no deeper than it was
        assert!(keep_clear(&body, at(0.08), at(0.02)).abs_diff_eq(at(0.08), 1e-5));
    }
}
