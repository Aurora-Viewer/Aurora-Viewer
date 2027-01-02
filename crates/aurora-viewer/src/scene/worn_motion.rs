//! Worn motion: hair and hanging clothes of the own avatar move on top of
//! their skinned pose. Local drawing only (nothing is sent, nothing on the
//! object changes), off by default, and only what `aurora_cloth::classify`
//! is sure of, or what the wearer ticks. The linked meshes of one item are
//! judged and moved together, as one net.
//!
//! Each frame the net points of every moving item are skinned here, the
//! solver (`aurora_cloth`) moves them, and only what it moved them by goes to
//! the GPU, into the palette buffer (object.wgsl `cloth_offset`): skinning
//! itself stays on the GPU.

use super::{GeomKey, Scene, anim};
use crate::world::World;
use aurora_cloth::classify::{self, Choice, Hang, Landmarks, Region, Stats, Surface, Why};
use aurora_cloth::wrap::{Wrap, carry};
use aurora_cloth::{Capsule, Engine, Hair, Layer};
use aurora_render::{Renderer, SkinVertex};
use glam::{Mat4, Vec3};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::LazyLock;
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
/// A frame longer than this is a stall: the net goes along with the pose
/// instead of being thrown after it (s).
const LONGEST_FRAME: f32 = 0.25;
/// Steps of the solver in a frame at the most. A slow frame takes longer ones:
/// more of them would make it slower still.
const MOST_STEPS: u32 = 8;
/// Share of gravity that pulls: the mesh was modelled as it hangs.
const WEIGHT: f32 = 0.3;
/// Push of the wind (m/s² for each m/s), and the most of it.
const WIND: f32 = 0.25;
const MOST_WIND: f32 = 1.2;
/// A net that is made again within this time goes on where it was (s).
const REMEMBERED: f32 = 2.0;
/// Meshes measured in a frame.
const MEASURED_AT_ONCE: usize = 2;

/// `AURORA_WORN_MOTION_PROBE=1`: every free point swings by 0.3 m whatever the
/// solver says, to tell what is not drawn from what does not move.
fn probe() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| std::env::var("AURORA_WORN_MOTION_PROBE").is_ok_and(|v| v == "1"));
    *ON
}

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

/// A worn rigged mesh, one linked part of an item.
#[derive(Clone, PartialEq)]
struct Found {
    object: usize,
    key: GeomKey,
    asset: Uuid,
    /// The item worn (its root's inventory item, else its root's object id).
    item: Uuid,
    /// Where it hangs from, once it is known to move. A name that arrives
    /// late can change it.
    hang: Option<Hang>,
    faces: Vec<Face>,
}

/// What was found out about a mesh. It does not change with its detail level.
struct Seen {
    key: GeomKey,
    stats: Stats,
    /// Its vertices in the rest pose, thinned out.
    points: Vec<[f32; 3]>,
}

/// The vertices of one or more linked parts as one list.
#[derive(Default)]
struct Vertices {
    positions: Vec<Vec3>,
    skin: Vec<SkinVertex>,
    tris: Vec<[u32; 3]>,
    /// Records, with their first vertex here and how many they have.
    faces: Vec<(Face, usize, usize)>,
}

/// One item the solver moves.
struct Part {
    layer: usize,
    item: Uuid,
    wrap: Wrap,
    /// Vertex and net point of the vertices whose skinned place poses the net.
    samples: Vec<(u32, u32)>,
    /// Their linked mesh (of `meshes`), bind place, joints and weights.
    skin: Vec<(u32, Vec3, SkinVertex)>,
    /// For each linked mesh, the record that says how it is placed.
    meshes: Vec<u32>,
    /// The net in the rest pose.
    rest: Vec<[f32; 3]>,
    /// How near to the body capsules each net point may come (m).
    kept: Vec<f32>,
    /// First vector of the net's offsets in the bank.
    offsets_at: usize,
    /// Records, with where their vertices start and how many they have.
    faces: Vec<(Face, usize, usize)>,
}

/// Where the points of a net are against their pose, and their speeds.
type State = Vec<([f32; 3], [f32; 3])>;

struct Sim {
    engine: Engine,
    parts: Vec<Part>,
    /// Positions of the engine are counted from here (region axes).
    origin: Vec3,
    /// Still in the rest pose it was made in; then with what each part goes
    /// on from.
    fresh: Option<Vec<Option<State>>>,
}

/// What the log says of the last frames.
#[derive(Default)]
struct Report {
    frames: u32,
    /// Seconds spent: all of it, and in the solver alone.
    spent: f32,
    solving: f32,
    /// The farthest a point was moved (m), and points lost (not a number),
    /// drawn as skinned instead.
    most: f32,
    lost: u32,
    /// Sums over the free points: how many, offset², change since the frame
    /// before².
    points: f64,
    offset2: f64,
    change2: f64,
    stalls: u32,
    /// Times the nets were made, and the seconds that took.
    builds: u32,
    building: f32,
}

#[derive(Default)]
pub struct WornMotion {
    pub config: Config,
    /// Object, mesh and item of everything worn, as it was last judged.
    roster: Vec<(usize, Uuid, Uuid)>,
    /// By mesh asset.
    seen: HashMap<Uuid, Seen>,
    /// By item; looked up again now and then, for they arrive late.
    names: HashMap<Uuid, String>,
    names_age: u32,
    judge_again: bool,
    /// The objects that move, and where they hang from.
    moving: HashMap<usize, Hang>,
    /// The meshes that stay still, the surface the others move over.
    still: Vec<Uuid>,
    /// What `sim` was made of.
    built: Vec<Found>,
    built_over: Vec<Uuid>,
    sim: Option<Sim>,
    /// Nets taken down a moment ago, by item: rest places and state.
    kept: HashMap<Uuid, (Instant, Vec<[f32; 3]>, State)>,
    info: HashMap<usize, (Uuid, Info)>,
    /// What the log said about an item last.
    said: HashMap<Uuid, String>,
    /// First slot and count of the palette slots holding the bank.
    bank: Option<(u32, u32)>,
    last: Option<Instant>,
    /// Seconds the gusts are counted from.
    clock: f32,
    /// Records that carry a binding now.
    bound: Vec<u32>,
    report: Report,
}

impl WornMotion {
    /// The scene dropped all its palette slots and records.
    pub(super) fn forget(&mut self) {
        let config = std::mem::take(&mut self.config);
        *self = WornMotion {
            config,
            ..Default::default()
        };
    }

    /// Whether the object is drawn at its finest while it is near: a coarser
    /// version is another mesh, and the net would be made again at each change.
    pub(super) fn holds(&self, object: usize) -> bool {
        self.moving.contains_key(&object)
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
            self.worn_motion.judge_again = true;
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
        let settled = !self.measure_worn(renderer, world, &found);
        self.judge_worn(world, &found, !settled);
        // only what is there to be drawn: a mesh on its way joins when it comes
        let targets: Vec<Found> = found
            .into_iter()
            .map(|mut f| {
                f.hang = self.worn_motion.moving.get(&f.object).copied();
                f
            })
            .filter(|f| {
                f.hang.is_some()
                    && self.geom_ready(&f.key).is_some()
                    && f.faces
                        .first()
                        .is_some_and(|face| self.worn_anchor(renderer, face.record).is_some())
            })
            .collect();
        if targets != self.worn_motion.built || (settled && self.worn_motion.still != self.worn_motion.built_over) {
            let start = Instant::now();
            self.unbind_worn_motion(renderer, now);
            self.build_worn_motion(renderer, world, &targets, now, moved);
            self.worn_motion.built = targets;
            self.worn_motion.built_over = self.worn_motion.still.clone();
            let report = &mut self.worn_motion.report;
            report.builds += 1;
            report.building += start.elapsed().as_secs_f32();
        }
        let dt = self.worn_motion.last.map_or(0.0, |t| now.duration_since(t).as_secs_f32());
        self.worn_motion.last = Some(now);
        self.worn_motion.clock += dt.min(1.0);
        self.step_worn_motion(renderer, world, dt, moved);
        self.report_worn_motion(began.elapsed().as_secs_f32());
    }

    fn report_worn_motion(&mut self, spent: f32) {
        let r = &mut self.worn_motion.report;
        r.frames += 1;
        r.spent += spent;
        if r.frames < 300 {
            return;
        }
        let r = std::mem::take(r);
        if let Some(sim) = &self.worn_motion.sim {
            let points: usize = sim.parts.iter().map(|p| p.rest.len()).sum();
            let ms = |s: f32| s * 1000.0 / r.frames as f32;
            let rms = |sum: f64| (sum / r.points.max(1.0)).sqrt() * 1000.0;
            log::info!(
                "worn motion: {:.2} ms a frame ({:.2} solving), {} items, {points} net points, moved up to {:.3} m, usually {:.1} mm, \
                 {:.2} mm from frame to frame, {} lost, {} stalls, made {} times in {:.0} ms",
                ms(r.spent),
                ms(r.solving),
                sim.parts.len(),
                r.most,
                rms(r.offset2),
                rms(r.change2),
                r.lost,
                r.stalls,
                r.builds,
                r.building * 1000.0
            );
        }
    }

    /// Take the offsets off every face again, and remember how the nets were.
    /// The bank's slots are kept.
    fn unbind_worn_motion(&mut self, renderer: &mut Renderer, now: Instant) {
        for record in self.worn_motion.bound.drain(..) {
            renderer.records.set_cloth(record, [0; 4]);
        }
        self.worn_motion.built.clear();
        let Some(sim) = self.worn_motion.sim.take().filter(|s| s.fresh.is_none()) else {
            return;
        };
        for part in sim.parts {
            let state = sim.engine.state(part.layer);
            self.worn_motion.kept.insert(part.item, (now, part.rest, state));
        }
    }

    fn stop_worn_motion(&mut self, renderer: &mut Renderer) {
        for record in self.worn_motion.bound.drain(..) {
            renderer.records.set_cloth(record, [0; 4]);
        }
        if !self.worn_motion.roster.is_empty() {
            let bank = self.worn_motion.bank;
            self.worn_motion.forget();
            self.worn_motion.bank = bank;
        }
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
            let Some(item) = world.objects.get(root).map(|o| o.attachment_item_id().unwrap_or(o.full_id)) else {
                continue;
            };
            found.push(Found {
                object: idx,
                key,
                asset: sculpt.texture,
                item,
                hang: None,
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

    /// Add the vertices of a mesh; false when it has none for the solver.
    fn worn_vertices(&self, f: &Found, all: &mut Vertices) -> bool {
        let Some(geom) = self.geom_ready(&f.key) else {
            return false;
        };
        let before = all.positions.len();
        for face in &f.faces {
            let Some(source) = geom.pick_faces.get(usize::from(face.te)).and_then(|p| p.as_ref()?.worn.as_deref()) else {
                continue;
            };
            if source.skin.len() != source.positions.len() {
                continue;
            }
            let first = all.positions.len();
            all.positions.extend(source.positions.iter().map(|&p| Vec3::from_array(p)));
            all.skin.extend_from_slice(&source.skin);
            let count = all.positions.len();
            all.tris.extend(
                source
                    .indices
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|t| t.map(|i| first as u32 + u32::from(i)))
                    .filter(|t| t.iter().all(|&i| (i as usize) < count)),
            );
            all.faces.push((*face, first, source.positions.len()));
        }
        all.positions.len() > before
    }

    /// Where vertices are while the avatar stands upright, in skeleton space.
    fn worn_at_rest(&self, rest_pose: &[[[f32; 4]; 4]], bind: usize, positions: &[Vec3], skin: &[SkinVertex]) -> Vec<[f32; 3]> {
        let place = Placer {
            palettes: rest_pose,
            binds: self.skin_binds.list(),
            anchor: Mat4::IDENTITY,
            palette: 0,
            bind,
        };
        let mut cache = [None; 256];
        positions
            .iter()
            .zip(skin)
            .map(|(&p, s)| place.place(p, s, &mut cache).to_array())
            .collect()
    }

    fn worn_marks(&self, rest_pose: &[[[f32; 4]; 4]]) -> Landmarks {
        let joint = |name, up| self.rest_joint(rest_pose, name, up);
        Landmarks {
            head: joint("mHead", 0.07).to_array(),
            neck_z: joint("mNeck", 0.0).z,
            waist_z: joint("mTorso", 0.0).z,
            hip_z: joint("mPelvis", 0.0).z - 0.05,
            knee_z: joint("mKneeLeft", 0.0).z,
        }
    }

    /// Measure the meshes that came since the last frame, a few at a time.
    /// Whether there were any.
    fn measure_worn(&mut self, renderer: &Renderer, world: &World, found: &[Found]) -> bool {
        let mut measured: Vec<(Uuid, Seen)> = Vec::new();
        let mut rest = None;
        for f in found {
            if measured.len() >= MEASURED_AT_ONCE {
                break;
            }
            // one without vertices is looked at again when it is built anew
            let seen = self.worn_motion.seen.get(&f.asset);
            if seen.is_some_and(|s| s.stats.vertices > 0 || s.key == f.key) || measured.iter().any(|m| m.0 == f.asset) {
                continue;
            }
            let Some((_, _, bind)) = f.faces.first().and_then(|face| self.worn_anchor(renderer, face.record)) else {
                continue;
            };
            let Some(skin) = self.meshes.skin(&f.asset).filter(|_| self.geom_ready(&f.key).is_some()) else {
                continue;
            };
            let mut all = Vertices::default();
            let (stats, points) = if self.worn_vertices(f, &mut all) && all.positions.len() <= MOST_VERTICES {
                let (pose, body, marks) = rest.get_or_insert_with(|| {
                    let pose = self.worn_rest(&world.agent_id);
                    let (body, marks) = (self.rest_body(&pose, Vec3::ZERO), self.worn_marks(&pose));
                    (pose, body, marks)
                });
                let at = self.worn_at_rest(pose, bind, &all.positions, &all.skin);
                let regions: Vec<Region> = skin.joint_names.iter().map(|n| classify::region_of(n)).collect();
                let weights: Vec<[(Region, f32); 4]> = all
                    .skin
                    .iter()
                    .map(|s| {
                        std::array::from_fn(|k| {
                            let region = regions.get(usize::from(s.joints[k])).copied().unwrap_or(Region::Other);
                            (region, f32::from(s.weights[k]) / 65535.0)
                        })
                    })
                    .collect();
                (classify::measure(&at, &weights, body, marks), Surface::thin(at.into_iter()))
            } else {
                (Stats::default(), Vec::new())
            };
            let seen = Seen { key: f.key, stats, points };
            measured.push((f.asset, seen));
        }
        let any = !measured.is_empty();
        self.worn_motion.seen.extend(measured);
        any
    }

    /// Say of every item whether it moves, when something about it changed.
    fn judge_worn(&mut self, world: &World, found: &[Found], measured: bool) {
        /// Frames after which the names are looked up again.
        const NAMES_EVERY: u32 = 60;
        let motion = &mut self.worn_motion;
        let roster: Vec<_> = found.iter().map(|f| (f.object, f.asset, f.item)).collect();
        let mut changed = std::mem::take(&mut motion.judge_again) || measured;
        if roster != motion.roster {
            let worn: HashSet<Uuid> = found.iter().map(|f| f.asset).collect();
            motion.seen.retain(|asset, _| worn.contains(asset));
            motion.roster = roster;
            changed = true;
        }
        motion.names_age += 1;
        if changed || motion.names_age >= NAMES_EVERY {
            motion.names_age = 0;
            for f in found {
                // a name once known stays: a gap in the inventory says nothing
                if let Some(item) = world.inventory.items.get(&f.item)
                    && motion.names.get(&f.item) != Some(&item.name)
                {
                    motion.names.insert(f.item, item.name.clone());
                    changed = true;
                }
            }
        }
        if !changed {
            return;
        }
        let mut items: Vec<(Uuid, Vec<&Found>)> = Vec::new();
        for f in found {
            match items.iter_mut().find(|(item, _)| *item == f.item) {
                Some((_, parts)) => parts.push(f),
                None => items.push((f.item, vec![f])),
            }
        }
        let was = std::mem::take(&mut motion.moving);
        motion.info.clear();
        motion.still.clear();
        for (item, parts) in items {
            let known: Vec<(&Found, Stats)> = parts
                .into_iter()
                .filter_map(|f| Some((f, motion.seen.get(&f.asset)?.stats)))
                .collect();
            let stats: Vec<Stats> = known.iter().map(|k| k.1).collect();
            let name = motion.names.get(&item).map_or("", String::as_str);
            let choice = match motion.config.choices.get(&item) {
                Some(true) => Choice::Moves,
                Some(false) => Choice::Still,
                None => Choice::Auto,
            };
            let verdicts = classify::judge(&stats, name);
            let whole = classify::together(&stats);
            // eyes or nails among the parts of a ticked item stay with the body
            let firm = |why| matches!(why, Why::Empty | Why::Face | Why::Fingers);
            let only_firm = verdicts.iter().all(|v| firm(v.why));
            for ((f, stats), verdict) in known.iter().zip(&verdicts) {
                let moves = stats.vertices > 0 && verdict.moves(choice) && (only_firm || !firm(verdict.why));
                motion.info.insert(f.object, (item, Info { why: verdict.why, moves }));
                if moves {
                    motion.moving.insert(f.object, verdict.hangs_from(&whole, name));
                } else {
                    motion.still.push(f.asset);
                }
            }
            let moving = known.iter().filter(|k| motion.moving.contains_key(&k.0.object)).count();
            let whys: Vec<Why> = verdicts.iter().map(|v| v.why).collect();
            let line = format!("{name:?}: {moving} of {} meshes move, {choice:?}, {whys:?}, {whole:?}", known.len());
            if motion.said.get(&item) != Some(&line) {
                log::info!("worn motion: {line}");
                motion.said.insert(item, line);
            }
        }
        motion.still.sort_unstable();
        motion.still.dedup();
        // these now keep another detail level (`WornMotion::holds`)
        for f in found {
            if motion.moving.contains_key(&f.object) != was.contains_key(&f.object) {
                self.sets.outfit_checks.push(f.object);
            }
        }
    }

    /// Make one solver for the items that move.
    fn build_worn_motion(
        &mut self,
        renderer: &mut Renderer,
        world: &World,
        targets: &[Found],
        now: Instant,
        moved: &mut Vec<Range<usize>>,
    ) {
        let anchor = targets.first().and_then(|f| self.worn_anchor(renderer, f.faces.first()?.record));
        let Some(origin) = anchor.and_then(|(anchor, palette, _)| self.joint_at(palette, anchor, "mPelvis", 0.0)) else {
            return;
        };
        let rest_pose = self.worn_rest(&world.agent_id);
        let rest_pelvis = self.rest_joint(&rest_pose, "mPelvis", 0.0);
        let upright = self.rest_body(&rest_pose, Vec3::ZERO);
        let body = self.rest_body(&rest_pose, rest_pelvis);
        let marks = self.worn_marks(&rest_pose);
        let still = self.worn_motion.still.iter().filter_map(|a| self.worn_motion.seen.get(a));
        let surface = Surface::new(still.flat_map(|s| s.points.iter().copied()));
        let mut items: Vec<Uuid> = Vec::new();
        for f in targets {
            if !items.contains(&f.item) {
                items.push(f.item);
            }
        }
        let mut built: Vec<(Hang, Part, Layer)> = Vec::new();
        for item in items {
            // one vertex list for the whole item
            let (mut all, mut rest, mut meshes) = (Vertices::default(), Vec::new(), Vec::new());
            // the mesh each vertex belongs to, as the first vertex of each
            let mut starts: Vec<usize> = Vec::new();
            let mut from = Hang::Top;
            for f in targets.iter().filter(|f| f.item == item) {
                let Some(record) = f.faces.first().map(|face| face.record) else {
                    continue;
                };
                let Some((_, _, bind)) = self.worn_anchor(renderer, record) else {
                    continue;
                };
                let first = all.positions.len();
                if first > MOST_VERTICES || !self.worn_vertices(f, &mut all) {
                    continue;
                }
                rest.extend(self.worn_at_rest(&rest_pose, bind, &all.positions[first..], &all.skin[first..]));
                starts.push(first);
                meshes.push(record);
                from = f.hang.unwrap_or(from);
            }
            if rest.is_empty() {
                continue;
            }
            let clear: Vec<f32> = rest.iter().map(|&p| surface.clear(&upright, p)).collect();
            let hold = classify::hold(&rest, &clear, from, &marks);
            // the net is made in the rest pose, moved to where the engine's figure is
            let made: Vec<[f32; 3]> = rest.iter().map(|&p| (Vec3::from_array(p) - rest_pelvis).to_array()).collect();
            let mut size = CELL;
            let (wrap, mut layer) = loop {
                let (wrap, layer) = Wrap::new("worn", &made, &all.tris, &hold, &body, size);
                if layer.x.len() <= MOST_POINTS || size > 0.12 {
                    break (wrap, layer);
                }
                size *= 1.4;
            };
            layer.weight = WEIGHT;
            layer.leash = MOST_OFFSET;
            let net = layer.x.clone();
            let free = layer.hold.iter().filter(|&&h| h < 1.0).count();
            log::info!(
                "worn motion: {:?} hangs from {from:?}: {} vertices, {free} of {} net points free, one every {:.1} cm",
                self.worn_motion.names.get(&item).map_or("", String::as_str),
                rest.len(),
                net.len(),
                size * 100.0
            );
            let kept = net
                .iter()
                .map(|&p| surface.kept(&upright, (Vec3::from_array(p) + rest_pelvis).to_array()))
                .collect();
            let mut samples = wrap.samples(4);
            samples.sort_unstable();
            let skin = samples
                .iter()
                .map(|&(v, _)| {
                    let v = v as usize;
                    let mesh = starts.partition_point(|&s| s <= v) - 1;
                    (mesh as u32, all.positions[v], all.skin[v])
                })
                .collect();
            built.push((
                from,
                Part {
                    layer: 0,
                    item,
                    wrap,
                    samples,
                    skin,
                    meshes,
                    rest: net,
                    kept,
                    offsets_at: 0,
                    faces: all.faces,
                },
                layer,
            ));
        }
        if built.is_empty() {
            return;
        }
        // skirts first, hair last: each layer stays outside those before it
        built.sort_by_key(|b| match b.0 {
            Hang::Waist => 0,
            Hang::Top => 1,
            Hang::Head => 2,
        });
        let (mut layers, mut parts, mut states) = (Vec::new(), Vec::new(), Vec::new());
        self.worn_motion
            .kept
            .retain(|_, k| now.duration_since(k.0).as_secs_f32() < REMEMBERED);
        for (i, (_, mut part, layer)) in built.into_iter().enumerate() {
            part.layer = i;
            let kept = self.worn_motion.kept.remove(&part.item);
            states.push(kept.map(|(_, rest, state)| carry(&rest, &state, &part.rest)));
            layers.push(layer);
            parts.push(part);
        }
        self.bind_worn_motion(renderer, &mut parts, moved);
        let mut engine = Engine::new(layers, Hair::new(3, Vec::new()), body);
        engine.most_steps = MOST_STEPS;
        self.worn_motion.sim = Some(Sim {
            engine,
            parts,
            origin,
            fresh: Some(states),
        });
    }

    /// Room in the palette buffer for the bindings and offsets, and the
    /// records pointed at it.
    fn bind_worn_motion(&mut self, renderer: &mut Renderer, parts: &mut [Part], moved: &mut Vec<Range<usize>>) {
        let binds: usize = parts.iter().flat_map(|p| &p.faces).map(|f| f.2).sum();
        let points: usize = parts.iter().map(|p| p.rest.len()).sum();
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
            offsets += part.rest.len();
        }
        self.palette_fresh.extend((first..first + slots).map(|s| s as usize));
        moved.push(range);
    }

    /// Pose the nets, run the solver and write what it moved.
    fn step_worn_motion(&mut self, renderer: &Renderer, world: &World, dt: f32, moved: &mut Vec<Range<usize>>) {
        let Some(mut sim) = self.worn_motion.sim.take() else {
            return;
        };
        let Some((first, slots)) = self.worn_motion.bank else { return };
        let Some((anchor, palette, _)) = sim.parts.first().and_then(|p| self.worn_anchor(renderer, *p.meshes.first()?)) else {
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
            places.clear();
            // the samples lie mesh by mesh
            for run in part.skin.chunk_by(|a, b| a.0 == b.0) {
                let record = run.first().and_then(|s| part.meshes.get(s.0 as usize));
                let Some((anchor, palette, bind)) = record.and_then(|&r| self.worn_anchor(renderer, r)) else {
                    break;
                };
                let place = Placer {
                    palettes: &self.palettes,
                    binds: self.skin_binds.list(),
                    anchor,
                    palette,
                    bind,
                };
                let mut cache = [None; 256];
                places.extend(run.iter().map(|(_, p, s)| (place.place(*p, s, &mut cache) - sim.origin).to_array()));
            }
            if places.len() == part.samples.len() {
                part.wrap
                    .pose_samples(&part.samples, &places, &mut sim.engine.layers[part.layer].to);
            }
        }
        let report = &mut self.worn_motion.report;
        if let Some(states) = sim.fresh.take() {
            sim.engine.reset();
            for (layer, state) in states.iter().enumerate() {
                if let Some(state) = state {
                    sim.engine.set_state(layer, state);
                }
            }
        } else if dt > LONGEST_FRAME {
            sim.engine.follow();
            report.stalls += 1;
        }
        let blowing = match self.weather_wind {
            Some(w) => w,
            None => super::particles::wind_at(world, sim.origin),
        };
        let air = super::flexible::weather_gusting(blowing, sim.origin, self.worn_motion.clock) * WIND;
        sim.engine.wind = if air.is_finite() {
            air.clamp_length_max(MOST_WIND).to_array()
        } else {
            [0.0; 3]
        };
        let start = Instant::now();
        let steps = sim.engine.advance(dt);
        report.solving += start.elapsed().as_secs_f32();
        if steps == 0 {
            self.worn_motion.sim = Some(sim);
            return;
        }
        let range = first as usize * anim::PALETTE_JOINTS..self.palette_count.min(first + slots) as usize * anim::PALETTE_JOINTS;
        if let Some(bank) = self.palettes.get_mut(range.clone()) {
            let bank = bank.as_flattened_mut();
            let (mut lo, mut hi) = (usize::MAX, 0);
            let swing = probe().then(|| Vec3::new(0.0, 0.3 * (self.worn_motion.clock * 4.0).sin(), 0.0));
            for part in &sim.parts {
                let net = &sim.engine.layers[part.layer];
                let points = net.x.iter().zip(&net.to).zip(part.kept.iter().zip(&net.hold));
                for (((&x, &to), (&kept, &hold)), v) in points.zip(bank.iter_mut().skip(part.offsets_at)) {
                    let (x, to) = (Vec3::from_array(x), Vec3::from_array(to));
                    let mut o = x - to;
                    if o.is_finite() {
                        if o != Vec3::ZERO {
                            o = keep_clear(&sim.engine.body_to, to, x, kept) - to;
                        }
                        if let Some(swing) = swing.filter(|_| hold < 1.0) {
                            o = swing;
                        }
                        o = o.clamp_length_max(MOST_OFFSET);
                    } else {
                        report.lost += 1;
                        o = Vec3::ZERO;
                    }
                    if hold < 1.0 {
                        report.most = report.most.max(o.length());
                        report.points += 1.0;
                        report.offset2 += f64::from(o.length_squared());
                        report.change2 += f64::from(o.distance_squared(Vec3::new(v[0], v[1], v[2])));
                    }
                    // w stays 0: never the weather's header mark
                    *v = [o.x, o.y, o.z, 0.0];
                }
                lo = lo.min(part.offsets_at);
                hi = hi.max(part.offsets_at + part.rest.len());
            }
            if lo < hi {
                moved.push(range.start + lo / 4..range.start + hi.div_ceil(4));
            }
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
/// to `kept`, so that moving never clips worse than not moving.
fn keep_clear(body: &[Capsule], skinned: Vec3, x: Vec3, kept: f32) -> Vec3 {
    let want = off_capsules(body, skinned).0.min(kept);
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
        const KEPT: f32 = 0.04;
        let at = |x| Vec3::new(x, 0.0, 0.5);
        // styled far out: the point may swing in, but not closer than the kept gap
        assert!(keep_clear(&body, at(0.3), at(0.05), KEPT).abs_diff_eq(at(0.1 + KEPT), 1e-5));
        assert_eq!(keep_clear(&body, at(0.3), at(0.2), KEPT), at(0.2));
        // styled close to the body: no farther out than it was
        assert!(keep_clear(&body, at(0.11), at(0.105), KEPT).abs_diff_eq(at(0.11), 1e-5));
        // styled inside: no deeper than it was
        assert!(keep_clear(&body, at(0.08), at(0.02), KEPT).abs_diff_eq(at(0.08), 1e-5));
    }
}
