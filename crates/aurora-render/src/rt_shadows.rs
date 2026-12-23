//! Ray-traced sun shadows of the main view, and with them the local
//! lights' shadows, the indirect light and the reflections: experimental,
//! Preferences › Graphics › Ray tracing (`RenderSettings::ray_tracing`,
//! off by default; devices opened with ray queries).
//!
//! Through wgpu's ray queries (`EXPERIMENTAL_RAY_QUERY`): a bottom level per
//! face geometry of the arena, a top level of the faces that stand still in
//! the world, built again only when their set changes (`StillTracker`; the
//! few that move go to the top level built each frame), and one compute pass after
//! the contact shadows that traces a ray per pixel of the depth prepass
//! towards the sun (shaders/rt_shadows.wgsl). Its mask takes the contact
//! shadows' place in the frame group, the darker of the two, so the shading
//! reads one texture as before.
//!
//! What is traced: the opaque and alpha-masked faces of objects placed in
//! the world, the terrain, and the skeletons (avatars with what they wear,
//! animated objects): their faces are posed on the GPU (shaders/rt_pose.wgsl,
//! the vertex shaders' skinning) into a bottom level each, built again only
//! when the skeleton moved, in a top level of their own. Every instance
//! carries its record, so a hit finds its surface (shaders/rt_common.wgsl):
//! an alpha-masked face lets the ray through under its cutoff, a blended
//! one is met by the shadow rays alone (`GLASS`, `STRANDS`). The shadow
//! maps still shade those passes the mask does not cover (blended faces,
//! reflections).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, OnceLock};

use bytemuck::{Pod, Zeroable};

use crate::arena::RecordStore;
use crate::compute_modules::ComputeModules;
use crate::gpu_cull::{CullFace, CullObject, CullTables, GpuTable, NO_OBJECT, object_flags, pass};
use crate::pipeline_cache::CachedPipelines;
use crate::types::{DrawRecord, flags};

/// The device feature ray tracing needs.
pub const FEATURES: wgpu::Features = wgpu::Features::EXPERIMENTAL_RAY_QUERY;

/// Which faces a shadow ray passes: those it meets from their front, by
/// default, as the Legacy Viewer's shadow maps draw the faces with their
/// backs culled (#3895: a one-sided face casts only from its side turned
/// to the light; a face drawn on both sides, from both, `facing`).
/// `AURORA_RT_SHADOWS=both` stops the rays at every face, `back` at those
/// met from their front, for a comparison.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cull {
    None,
    #[default]
    Front,
    Back,
}

impl Cull {
    /// The ray flags of WGSL's `RayDesc` (Vulkan's `gl_RayFlags*`).
    fn ray_flags(self) -> u32 {
        match self {
            Cull::None => 0,
            Cull::Back => 0x10,
            Cull::Front => 0x20,
        }
    }
}

/// `AURORA_RT_SHADOWS`, `AURORA_RT_LIGHTS`, `AURORA_RT_GI` and
/// `AURORA_RT_REFLECTIONS`: the options of Preferences › Graphics › Ray
/// tracing forced for a launch (a comparison, an automated run), whatever
/// the settings and without changing them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Override {
    shadows: Option<bool>,
    lights: Option<bool>,
    indirect: Option<bool>,
    reflections: Option<bool>,
    cull: Cull,
    /// `AURORA_RT_EMITTER=sphere`: a lamp's rays stop at the sphere that
    /// holds its prim, as before its prim alone was passed
    /// (rt_lights.wgsl `light_ray`), for a comparison.
    emitter_sphere: bool,
}

impl Override {
    /// From the four variables' values: `0` or `off` forces an option off,
    /// anything else on (`both` and `back`, the shadow rays with that
    /// culling, [`Cull`]); unset or empty leaves it to the settings.
    fn parse(
        shadows: Option<&str>,
        lights: Option<&str>,
        indirect: Option<&str>,
        reflections: Option<&str>,
        emitter: Option<&str>,
    ) -> Self {
        let forced = |value: Option<&str>| match value?.trim() {
            "" => None,
            "0" | "off" => Some(false),
            _ => Some(true),
        };
        Override {
            shadows: forced(shadows),
            lights: forced(lights),
            indirect: forced(indirect),
            reflections: forced(reflections),
            cull: match shadows.map(str::trim) {
                Some("both") => Cull::None,
                Some("back") => Cull::Back,
                _ => Cull::Front,
            },
            emitter_sphere: emitter.map(str::trim) == Some("sphere"),
        }
    }

    fn from_env() -> Self {
        static FORCED: OnceLock<Override> = OnceLock::new();
        let var = |name: &str| std::env::var(name).ok();
        *FORCED.get_or_init(|| {
            Override::parse(
                var("AURORA_RT_SHADOWS").as_deref(),
                var("AURORA_RT_LIGHTS").as_deref(),
                var("AURORA_RT_GI").as_deref(),
                var("AURORA_RT_REFLECTIONS").as_deref(),
                var("AURORA_RT_EMITTER").as_deref(),
            )
        })
    }

    /// Whether a device whose graphics card has them is opened with
    /// [`FEATURES`]: always, but in a launch that forces the sun's shadows
    /// off, which never traces.
    fn opens_with_ray_queries(self) -> bool {
        self.shadows != Some(false)
    }

    /// What is traced when the settings ask `asked`: nothing without the
    /// sun's shadows, whose scene the others trace.
    fn applied(self, asked: crate::RayTracing) -> crate::RayTracing {
        let shadows = self.shadows.unwrap_or(asked.shadows);
        crate::RayTracing {
            shadows,
            lights: shadows && self.lights.unwrap_or(asked.lights),
            indirect: shadows && self.indirect.unwrap_or(asked.indirect),
            reflections: shadows && self.reflections.unwrap_or(asked.reflections),
        }
    }
}

/// Whether a device is to be opened with [`FEATURES`] where the graphics
/// card has them: whatever the settings ask, so that ray tracing turned on
/// in Preferences needs no other device (a renderer made again for it held
/// the picture for 20 s). `AURORA_RT_SHADOWS=0` opens the device of a card
/// without ray queries.
pub(crate) fn wanted_at_open() -> bool {
    Override::from_env().opens_with_ray_queries()
}

/// What a renderer of `device` traces when the settings ask `asked`: nothing
/// on a device opened without ray queries, and nothing in an `external`
/// renderer (the second camera's, on the window's device): the scene traced
/// is the window's renderer's, and a second one would build it all again.
/// It keeps the shadow maps and the screen-space effects.
pub(crate) fn traced(device: &wgpu::Device, external: bool, asked: crate::RayTracing) -> crate::RayTracing {
    if !external && device.features().contains(FEATURES) {
        Override::from_env().applied(asked)
    } else {
        crate::RayTracing::default()
    }
}

/// A face to trace: its record, its geometry in the arena, where it stands,
/// whether it is opaque (an alpha-masked face is tested at each hit),
/// whether it is glass (a blended face, which colours the shadow rays
/// instead of stopping them: [`GLASS`]), and its instance's flags
/// ([`facing`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Instance {
    pub record: u32,
    pub base_vertex: i32,
    pub first_index: u32,
    pub index_count: u32,
    pub opaque: bool,
    pub glass: bool,
    pub model: [[f32; 4]; 4],
    pub flags: wgpu::TlasInstanceFlags,
}

/// A rigged or worn face: its world positions exist only once posed, so the
/// pose pass (shaders/rt_pose.wgsl) writes them on the frames its skeleton's
/// bottom level is built again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Posed {
    pub record: u32,
    pub base_vertex: u32,
    pub first_index: u32,
    pub index_count: u32,
    pub opaque: bool,
    /// Whether it is blended, a hair's strands or a sheer top ([`STRANDS`]).
    pub strands: bool,
}

/// A skeleton's faces (an avatar with what it wears, or an animated
/// object), keyed by its palette's first entry: one bottom level each, built
/// again on the frames `rebuild` says, from `Faces::posed[first..first + count]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PosedGroup {
    pub key: u32,
    pub first: u32,
    pub count: u32,
    /// Posed vertices of all its faces (one per index).
    pub vertices: u32,
    /// A hash of its faces: another set makes its bottom level again.
    pub faces: u64,
    pub rebuild: bool,
    /// Where its level stands in the top level (3×4, row-major): from
    /// where it was posed to where its anchor is now ([`Skeleton::follow`]),
    /// the identity on the frame it is built again.
    pub place: [f32; 12],
    /// How it moved since last frame.
    pub motion: Motion,
}

/// How an instance of the posed top level (a skeleton, a placed face that
/// moves) moved since last frame, for the history of the shadows it casts
/// (rt_common.wgsl `caster_shift`). The traced passes took every shadow of
/// that level for one that moves, and kept little of its history: an avatar
/// that stands and breathes, a door that opened a minute ago, the faces
/// that wait for the next still set. Grain under the hair and between the
/// limbs of every avatar whenever the view moved (2026-12-04, grid report).
/// A shadow now keeps its history for as long as what casts it lets it: on
/// a body, the point the ray met, by its own joints (rt_common.wgsl
/// `pose_step`).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Motion {
    /// Three rows (3×4, row-major) that give, from a point of it now (x,
    /// y, z, 1), where it was last frame less where it is (m), as its
    /// level was placed: all zero for one that kept its place.
    pub came: [f32; 12],
    /// How far its pose moves its points a frame besides, lately (m): a
    /// skeleton built again ([`Skeleton::pace`]), its fastest joint's. The
    /// rays take it for every point only where last frame's joints are not
    /// on the GPU ([`Motion::words`]).
    pub pace: f32,
}

impl Motion {
    /// Of an instance whose place last frame is not known (a face that
    /// just came among the moving ones): past what any shadow keeps.
    pub(crate) const UNKNOWN: Self = Self {
        came: [0.0; 12],
        pace: PACE_UNKNOWN,
    };

    /// Of an instance placed by `then` last frame and by `now` this one
    /// (each from its own space to the world). In doubles: a place is
    /// hundreds of metres from the region's corner, and a step a part of a
    /// millimetre.
    pub(crate) fn between(then: &glam::Mat4, now: &glam::Mat4) -> Self {
        if then == now {
            return Self::default();
        }
        let now = now.as_dmat4();
        if now.determinant().abs() < 1e-12 {
            return Self::UNKNOWN;
        }
        let was = then.as_dmat4() * now.inverse() - glam::DMat4::IDENTITY;
        Self {
            came: std::array::from_fn(|k| was.col(k % 4)[k / 4] as f32),
            pace: 0.0,
        }
    }

    /// As the posed records keep it, before the instance's own
    /// ([`MOTION_WORDS`]). `joints`: last frame's joints are on the GPU, so
    /// the rays read how far the point they met moved by itself
    /// (rt_common.wgsl `pose_step`); the pace says so, below zero.
    fn words(&self, joints: bool) -> [u32; MOTION_WORDS] {
        let mut words = [0; MOTION_WORDS];
        let pace = if joints && self.pace > 0.0 && self.known() {
            -self.pace
        } else {
            self.pace
        };
        for (word, value) in words.iter_mut().zip(self.came.iter().chain(std::iter::once(&pace))) {
            *word = value.to_bits();
        }
        words
    }

    /// Whether its place last frame is known.
    pub(crate) fn known(&self) -> bool {
        self.pace < PACE_UNKNOWN
    }

    /// Where the point `at` of the instance was last frame, less where it
    /// is (m), its pose aside.
    pub(crate) fn came_from(&self, at: glam::Vec3) -> glam::Vec3 {
        let p = at.extend(1.0);
        let row = |r: usize| glam::Vec4::from_slice(&self.came[4 * r..4 * r + 4]).dot(p);
        glam::Vec3::new(row(0), row(1), row(2))
    }

    /// How far the point `at` of the instance moved since last frame (m),
    /// as rt_common.wgsl `caster_shift` reads it.
    #[cfg(test)]
    fn shift(&self, at: glam::Vec3) -> f32 {
        self.came_from(at).length() + self.pace
    }
}

/// Words before the records of each instance of the posed top level: its
/// [`Motion`] (rt_common.wgsl `MOTION_WORDS`).
const MOTION_WORDS: usize = 13;
/// How far a live morph at its full weight usually moves a vertex (m): an
/// eyelid, a lip.
const MORPH_REACH: f32 = 0.005;
/// Frames a pose's jump counts over in a skeleton's pace: an idle
/// animation's poses are built a few frames apart, each a jump of its own.
const PACE_FRAMES: f32 = 8.0;
/// The pace of a level whose pose before is not known (one just made, one
/// of other faces), and the most a pace counts for (m): past what any
/// shadow keeps.
const PACE_UNKNOWN: f32 = 1.0;
/// A pace under this is none (m): a tenth of a pixel's width a hand from
/// the eye.
const PACE_LEAST: f32 = 1e-5;

/// The small still faces of a cell of the world ([`CELL`]), merged into one
/// bottom level: the pose pass writes them where they stand, as it does a
/// skeleton's, once, and the level is made again when `version` changes.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// Its place ([`cell_of`]) and which part of the cell's faces it holds
    /// ([`PART_FACES`], [`PART_VERTICES`]).
    pub key: u64,
    /// A hash of its faces, their geometry and their places.
    pub version: u64,
    pub faces: Arc<Vec<Posed>>,
    /// Posed vertices of all its faces (one per index).
    pub vertices: u32,
    /// Its faces are drawn on both sides: a ray meets them from both
    /// ([`facing`]). A cell's other faces are one-sided; a mirrored small
    /// face is placed alone ([`gather`]): the cell's level is posed in the
    /// world, where its winding shows the mirror.
    pub double: bool,
}

/// What the frame traces: faces placed by their model matrix, and the
/// skeletons' faces, posed on the GPU.
#[derive(Clone, Debug, Default)]
pub struct Faces {
    /// The placed faces that keep their place, which the scene's top level
    /// holds ([`StillTracker`]): the large ones each by its own instance,
    /// the small ones merged by cell. Their set's number: the level built
    /// from a set stands until a frame brings another number. (Every frame
    /// carries the set: the renderer does not draw every frame it is sent.)
    pub still: Arc<Vec<Instance>>,
    pub cells: Arc<Vec<Cell>>,
    pub set: u64,
    /// The eye: the cells nearest to it are made first.
    pub eye: [f32; 3],
    /// Why the sets were made, added up since the start (for the log):
    /// sets made at once for a near face, then the faces that were gone,
    /// had moved, had another geometry, were to come in and to go out; and
    /// the gone ones by cause: their slot freed, no geometry, no longer
    /// traced, now a skeleton's.
    pub why: [u64; 10],
    /// What the main thread spent on this, added up since the start: µs in
    /// all, µs on making the sets, and the faces it looked at.
    pub spent: [u64; 3],
    /// The placed faces that moved lately, or wait for the next still set:
    /// placed anew each frame, in the top level of the posed faces.
    pub moving: Vec<Instance>,
    /// How each of them moved since last frame, in their order.
    pub steps: Vec<Motion>,
    /// The faces of the skeletons built again this frame, by skeleton.
    pub posed: Vec<Posed>,
    pub groups: Vec<PosedGroup>,
    /// The skeletons that had to be built again and wait for a later frame,
    /// and the farthest one of them stands from where its level shows it
    /// (m, its level followed: [`Skeleton::follow`]): how far behind it its
    /// shadow is.
    pub waiting: u32,
    pub behind: f32,
    /// The frames the one of them that waited longest has waited.
    pub waited: u32,
    /// How far from the eye the nearest of them that has a level stands
    /// (m), if any has: the frame traces it in the pose its level was built
    /// in, and a ray from there on starts further off its surface
    /// ([`ray_late`]).
    pub late: Option<f32>,
    /// The times the world's origin changed since the start (a border
    /// crossing, a teleport): every place the frames before it knew is
    /// elsewhere now (the probes of the global illumination start again).
    pub rebased: u64,
    /// Where the see-through rigged layers of each skeleton take the
    /// place's indirect light ([`fiber_places`]): none, or [`FIBER_SLOTS`].
    pub fibers: Vec<[f32; 4]>,
    /// The things that moved since last frame, as rt_gi.wgsl reads them, and
    /// how many ([`crate::rt_movers::Movers::table`]).
    pub movers: ([[f32; 4]; MOVER_ROWS], usize),
}

/// Slots of the table of the places the see-through rigged layers take the
/// indirect light at ([`fiber_places`]; rt_gi.wgsl and common.wgsl
/// `FIBER_SLOTS`): a skeleton each, in its own ([`fiber_slot`]) or one of
/// the next few when another skeleton has it.
pub(crate) const FIBER_SLOTS: usize = 64;
/// The vectors of the things that move ([`crate::rt_movers::Movers::table`]).
pub(crate) const MOVER_ROWS: usize = crate::rt_movers::MAX_MOVERS * crate::rt_movers::MOVER_VECTORS;
const FIBER_PROBES: usize = 4;
/// The image of the light of the places the passes without a screen of their
/// own are drawn from (`GiTargets::points`): in its first row how open the
/// two of the reflections are (rt_gi.wgsl `gi_points`), then three rows an
/// impostor's picture, the last with a column a lamp (`cs_gi_pictures`).
pub(crate) const POINTS_SIZE: (u32, u32) = (crate::renderer::MAX_LIGHTS as u32, 1 + 3 * crate::types::IMPOSTOR_CAPTURES as u32);
/// Those places: the two of the reflections, then the pictures' avatars'.
pub(crate) const POINTS: usize = 2 + crate::types::IMPOSTOR_CAPTURES;
/// Rows the table takes under the layers' light in its image (`GiTargets`'
/// `shading_sky`): a slot's skeleton, then the light along the six axes,
/// then how open the place is along each.
pub(crate) const FIBER_ROWS: u32 = 13;
/// How far above its skeleton's origin an avatar's place is taken (m):
/// about its chest, clear of the floor it stands or sits on.
const FIBER_LIFT: f32 = 0.5;
/// How far around it a skeleton reaches when its object's sphere is not
/// known (m): an avatar's.
const FIGURE_RADIUS: f32 = 1.1;
/// The palette entries the table can name: 22 bits, in two 16-bit floats.
const FIBER_BASES: u32 = 1 << 22;

/// The first slot of the skeleton whose palette starts at `base` (common.wgsl
/// `read_fiber_place`).
fn fiber_slot(base: u32) -> usize {
    (base.wrapping_mul(0x9E37_79B1) >> 26) as usize
}

/// Where the see-through rigged layers of each skinned skeleton (strands of
/// hair, lashes, a gloss on the lips: object.wgsl `screen_gi_weight`) take
/// the place's indirect light, which rt_gi.wgsl `fiber_place` reads from
/// the probes there: xyz the place, about the skeleton's chest, w its
/// palette's first entry plus one (0: no skeleton). The screen's indirect
/// light describes one surface a pixel, which overlapping strands are not:
/// they took the whole sky's ambient wherever they stood, and glowed in a
/// dark room (#5729). One place a skeleton: the probes stand a metre and a
/// half apart, and every strand of a hair then takes the same light. The
/// nearest to the eye first; one whose slots are all taken is left out, and
/// its layers are lit as before.
fn fiber_places(skeletons: &BTreeMap<u32, Skeleton>, palettes: &[[[f32; 4]; 4]], camera: glam::Vec3) -> Vec<[f32; 4]> {
    let places = skeletons.iter().filter(|(_, s)| s.first & flags::SKINNED != 0).map(|(&key, s)| {
        let up = s
            .anchor(key, palettes)
            .map_or(glam::Vec3::Z, |m| m.z_axis.truncate().normalize_or(glam::Vec3::Z));
        (key, s.origin(key, palettes) + up * FIBER_LIFT)
    });
    fiber_table(places, camera)
}

/// [`fiber_places`]' table, of each skeleton's palette entry and place:
/// none without a skeleton, or [`FIBER_SLOTS`] slots.
fn fiber_table(places: impl Iterator<Item = (u32, glam::Vec3)>, camera: glam::Vec3) -> Vec<[f32; 4]> {
    let mut near: Vec<(f32, u32, glam::Vec3)> = places
        .filter(|(key, at)| *key < FIBER_BASES && at.is_finite())
        .map(|(key, at)| (at.distance_squared(camera), key, at))
        .collect();
    if near.is_empty() {
        return Vec::new();
    }
    near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut table = vec![[0.0; 4]; FIBER_SLOTS];
    for (_, key, at) in near {
        let first = fiber_slot(key);
        let free = (0..FIBER_PROBES)
            .map(|k| (first + k) % FIBER_SLOTS)
            .find(|&slot| table[slot][3] == 0.0);
        if let Some(slot) = free {
            table[slot] = [at.x, at.y, at.z, (key + 1) as f32];
        }
    }
    table
}

impl Faces {
    /// Gives back the skeletons these faces build again, on a frame that
    /// does not build them: the main thread counted them as built from the
    /// frame it sent them ([`choose_rebuilds`]), and poses them again, as
    /// never built ([`crate::rt_levels::lose_skeleton`]). A worn rigid
    /// object, which never moves nor drifts, would else cast no shadow
    /// until something else built it again.
    pub(crate) fn hand_back(&self) {
        for group in self.groups.iter().filter(|g| g.rebuild) {
            crate::rt_levels::lose_skeleton(group.key);
        }
    }
}

/// Posed triangles built again in one frame besides the nearest avatar's,
/// which is always built: the most pressing avatars first ([`pressing`]),
/// and the first of them whatever its size that the frame can pose with
/// the nearest ([`POSED_VERTICES`]); the others keep an earlier frame's
/// pose. The least a frame builds: a card with time to spare builds more
/// ([`pose_budget`]).
const REBUILD_TRIANGLES: u64 = 1 << 19;

/// The share of a frame's time the card may spend on the avatars' new
/// poses (their pose pass and their levels' builds). Five detailed avatars
/// dancing in a room took 2.7 ms of a 13.9 ms frame to be built whole at
/// every frame (RTX 5090, 10.5 million vertices). A fifth of the frame
/// cost a crowd of six heavy avatars 4.5 to 9 % of its frame rate, the cap
/// off and everything traced, and 0.15 about 2.5 %, with three skeletons
/// left waiting a frame or two against four or five for three or four at
/// the fixed count. On the grid among 190 avatars at 52 frames a second
/// (2026-12-06) it gave 10.3 million vertices a frame: the far ones waited
/// 5 to 14 frames, and nothing of it was seen.
const POSE_SHARE: f64 = 0.15;

/// `AURORA_RT_POSE_SHARE=<percent>`: that share for this launch, to
/// compare (1 to 50).
fn pose_share() -> f64 {
    static SHARE: OnceLock<f64> = OnceLock::new();
    *SHARE.get_or_init(|| {
        let percent = std::env::var("AURORA_RT_POSE_SHARE")
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok());
        percent.filter(|p| p.is_finite()).map_or(POSE_SHARE, |p| p.clamp(1.0, 50.0) / 100.0)
    })
}
/// The longest frame [`POSE_SHARE`] is taken of (ms): a window that stood
/// still, or was loading, gives no time away.
const POSE_FRAME_MS: f64 = 50.0;

/// The posed vertices a frame may build again ([`choose_rebuilds`]):
/// [`POSED_VERTICES`] at the least, which is what every card was given, and
/// more where the card is measured to pose and build them within
/// [`POSE_SHARE`] of a frame ([`next_budget`]). At the fixed count, in a
/// room of six detailed avatars dancing, two to four of 44 skeletons were
/// built at a frame and five or six waited at every frame (on the grid,
/// 2026-12-05): each was drawn in its pose and traced in an earlier one, so
/// its skin took the shadow of its own stale level, in hard patches that
/// changed at every frame between the thighs and on a raised arm, and at
/// times over a whole face and chest; the card spent 1 ms on it.
/// A card without timestamps keeps the least.
static POSE_BUDGET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(POSED_VERTICES);

/// `AURORA_RT_POSE_BUDGET=<millions of vertices>`: the budget held there,
/// for a comparison (`4`: the fixed count of before).
fn forced_budget() -> Option<u64> {
    static FORCED: OnceLock<Option<u64>> = OnceLock::new();
    *FORCED.get_or_init(|| {
        let millions = std::env::var("AURORA_RT_POSE_BUDGET").ok()?.trim().parse::<f64>().ok()?;
        (millions.is_finite() && millions >= 0.0).then(|| ((millions * 1e6) as u64).clamp(POSED_VERTICES, NEAREST_VERTICES))
    })
}

/// `AURORA_RT_POSE_EVERY=<frames>`: the skeletons' levels built again on
/// one frame in that many only, the nearest avatar's and one's own with the
/// others, for this launch (1 to 600). It shows on the avatar in view what
/// a group does to a card with no time to pose it whole: that avatar never
/// waits otherwise ([`choose_rebuilds`]).
fn pose_every() -> u64 {
    static EVERY: OnceLock<u64> = OnceLock::new();
    *EVERY.get_or_init(|| {
        let frames = std::env::var("AURORA_RT_POSE_EVERY")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok());
        frames.map_or(1, |n| n.clamp(1, 600))
    })
}

/// The ceiling [`choose_rebuilds`] is given at `frame` when the levels are
/// built again one frame in `every` ([`pose_every`]): none on the frames
/// between, which leaves every skeleton waiting.
fn ceiling_at(frame: u64, every: u64, ceiling: u64) -> u64 {
    if frame.is_multiple_of(every.max(1)) { ceiling } else { 0 }
}

/// Frames a ray's start takes to come back to the skin once no level is
/// late any more ([`ray_late`]): two seconds at 60 frames a second.
const LATE_FRAMES: f32 = 120.0;

/// Where a ray starts further off its surface, for the skeletons whose
/// levels are late (rt_view.wgsl `ray_origin`, `LIFT_LATE`): how much of
/// the way (0 to 1), and from how far from the eye (m). `nearest`: how far
/// the nearest skeleton stands that the frame traces in an older pose than
/// it is drawn in ([`Faces::late`]), if any does.
/// A ray starts a fraction of a millimetre off the skin, which takes each
/// level to be in the pose drawn ([`drift_allowed`]). A level that waits
/// its turn is not (a group, on a card with no time to pose it whole each
/// frame, [`POSE_BUDGET`]): its old pose stands through the skin by more
/// than that and shadows it (thin dark lines along a nose and a mouth seen
/// close, for a level built one frame in sixty). From where the nearest such
/// skeleton's faces begin ([`JOINT_REACH`] before it), a ray starts where
/// it did before, a centimetre off, which hid a pose that late; what is
/// nearer the eye keeps its start at the skin (the avatars nearest the eye
/// are the first built again, [`choose_rebuilds`]: in a crowd the far ones
/// wait). It comes back slowly, and no further out while it does: a card
/// that leaves a skeleton waiting every few frames keeps the centimetre,
/// and the shadows' contact does not jump between the two.
fn ray_late(was: [f32; 2], nearest: Option<f32>) -> [f32; 2] {
    let [late, from] = was;
    match nearest {
        Some(distance) => {
            let begins = (distance - JOINT_REACH).max(0.0);
            [1.0, if late > 0.0 { from.min(begins) } else { begins }]
        }
        None => [(late - 1.0 / LATE_FRAMES).max(0.0), from],
    }
}

/// `AURORA_RT_LIFT=skin` or `late`: where a ray starts held for this
/// launch, at the skin whatever waits or as far off everywhere as where a
/// level is late ([`ray_late`]), to compare the two.
fn forced_late() -> Option<[f32; 2]> {
    static FORCED: OnceLock<Option<[f32; 2]>> = OnceLock::new();
    *FORCED.get_or_init(|| match std::env::var("AURORA_RT_LIFT").ok()?.trim() {
        "skin" => Some([0.0, 0.0]),
        "late" => Some([1.0, 0.0]),
        _ => None,
    })
}

/// The video memory that must be free, past the margin every growth ahead
/// of need leaves ([`crate::gpu_alloc::ahead_allowance`]), for a budget
/// past the least: twice what the posed buffer then adds at the most (16
/// bytes a vertex; the scratch memory of the builds grows with it).
const POSE_MEMORY: u64 = 2 * (NEAREST_VERTICES - POSED_VERTICES) * POSED_BYTES;

/// Whether the budget is held at the least for the video memory
/// ([`budget_memory`]): 0 before any reading, 1 free, 2 held.
static POSE_HELD: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Whether the budget is held at the least, `allowance` bytes of video
/// memory being free past the margin: from the reading that leaves none
/// (the viewer is past what the driver gives it) until one leaves
/// [`POSE_MEMORY`], which the first reading must leave too. One threshold
/// alone would let the budget go: the posed buffer it gives back is the
/// room the next reading finds.
fn memory_holds(held: Option<bool>, allowance: u64) -> bool {
    match held {
        Some(false) => allowance == 0,
        _ => allowance < POSE_MEMORY,
    }
}

/// What the video memory leaves free past the margin, at each frame that
/// gathers (the main thread; None without a reading, which changes
/// nothing: a driver that gives none keeps the budget its time gives).
pub(crate) fn budget_memory(allowance: Option<u64>) {
    use std::sync::atomic::Ordering::Relaxed;
    let Some(allowance) = allowance else {
        return;
    };
    let was = match POSE_HELD.load(Relaxed) {
        0 => None,
        state => Some(state == 2),
    };
    let held = memory_holds(was, allowance);
    if was == Some(held) {
        return;
    }
    POSE_HELD.store(if held { 2 } else { 1 }, Relaxed);
    if held {
        log::info!(
            "rt shadows: {} MB of video memory free past the margin, a frame poses the least ({POSED_VERTICES} vertices)",
            allowance >> 20
        );
    } else if was == Some(true) {
        log::info!("rt shadows: video memory free again, a frame poses what the card has the time for");
    }
}

/// The posed vertices a frame may build again, within `ceiling`
/// ([`posed_ceiling`]): the least while the video memory is short
/// ([`budget_memory`]).
fn pose_budget(ceiling: u64) -> u64 {
    use std::sync::atomic::Ordering::Relaxed;
    let timed = || {
        if POSE_HELD.load(Relaxed) == 2 {
            POSED_VERTICES
        } else {
            POSE_BUDGET.load(Relaxed)
        }
    };
    forced_budget()
        .unwrap_or_else(timed)
        .clamp(POSED_VERTICES, ceiling.max(POSED_VERTICES))
}

/// The budget after a measure: the frames posed `posed` vertices each and
/// the card took `ms` to pose and build them, in frames of `frame_ms`, of
/// which `share` is theirs ([`POSE_SHARE`]).
/// Within its share the budget goes up to what the card would pose in that
/// share at the same pace, four times as much at most (a small load's time
/// is mostly the top level's, and promises less than the card does); past
/// its share it comes down to what fits, by half at most (the builds of an
/// arrival are in the same time). A measure of nothing posed changes
/// nothing: a budget is not taken back because the avatars stood.
fn next_budget(budget: u64, posed: f64, ms: f64, frame_ms: f64, share: f64, ceiling: u64) -> u64 {
    if !(posed >= 1.0 && ms > 0.0 && frame_ms > 0.0 && ms.is_finite() && frame_ms.is_finite()) {
        return budget;
    }
    let share = frame_ms.min(POSE_FRAME_MS) * share;
    let fits = posed * share / ms;
    let next = if ms <= share {
        fits.clamp(budget as f64, budget as f64 * 4.0)
    } else {
        fits.clamp(budget as f64 / 2.0, budget as f64)
    };
    (next as u64).clamp(POSED_VERTICES, ceiling.max(POSED_VERTICES))
}
/// How far from its joint a vertex is taken to be when a joint turns (m).
const JOINT_REACH: f32 = 1.0;

/// Frames a placed face that moved keeps its place before it counts as
/// still again (two seconds: one that stops and goes more often than that
/// stays with the moving ones, and never has the scene's level built again).
const STILL_FRAMES: u16 = 120;
/// The most doublings of [`STILL_FRAMES`] a face that keeps moving out of
/// the still set earns (a door, an object a script moves now and then): it
/// then stays with the moving ones for minutes, and the scene's level is
/// not built again each time it goes.
const RELAPSES_MAX: u8 = 6;
/// Frames between two still sets at least, unless a near face of the set
/// moved: wgpu builds the level from scratch, a few milliseconds for a
/// region's faces.
const STILL_EVERY: u64 = 15;
/// Frames a near face of the still set may be gone before a set is made
/// without it: its shadow stays that long. (A face whose slot is handed
/// out again is gone too, and its shadow should stay: made at once, such
/// sets came every few frames on a busy region.)
const QUICK: u64 = 8;
/// Faces whose change waits for a still set that make one as soon as
/// [`STILL_EVERY`] allows (a region that loads, an arrival by teleport).
const MANY: usize = 256;
/// Frames after the world's origin changed in which a face's first change
/// of place is the scene writing it relative to the new origin, not a move
/// ([`StillTracker::rebase`]): the scene does so within its frames' budget,
/// the nearest first, a few seconds for a busy region.
const REBASE_FRAMES: u64 = 600;
/// Frames a few changes wait for a still set: [`SOON`] when the set shows
/// something wrong meanwhile (a far face where it no longer is, or with
/// the shape of another level of detail), [`LATER`] when it only lacks
/// faces that are traced with the moving ones meanwhile, or holds some the
/// eye left behind. Walking through a region changes a few faces all the
/// time: the level is then built a few times a second at most.
const SOON: u64 = 30;
const LATER: u64 = 120;
/// A face of the still set whose move or leaving shows at once, and makes
/// a new set on its frame: nearer than [`NEAR`] (m), or larger than
/// [`NEAR_SIZE`] (its object's radius over its distance). The others wait
/// [`SOON`].
const NEAR: f32 = 32.0;
const NEAR_SIZE: f32 = 0.05;
/// How far past the shadows' distance a face is still traced, by its
/// object's sphere: what stands a little further still casts into it.
const FAR_MARGIN: f32 = 1.25;
/// The smallest a face's object may look (its radius over its distance) and
/// be traced: the shadow of less is under a few pixels.
const SMALL: f32 = 0.003;
/// How much further, or smaller, a traced face may get before it is left
/// out: one at the limit does not come and go as the eye moves.
const KEEP: f32 = 1.25;
/// The most triangles of a still face merged with its cell's others. wgpu
/// walks every instance of a top level on each use and stages them all at
/// each build, and on a region most placed faces are a few triangles each
/// (a busy region: 50,000 of 60,000 had 64 at most, 415,000 triangles
/// together): merged, they are a few hundred instances. A larger face
/// keeps its own instance, and the bottom level its copies share.
const MERGED_TRIANGLES: u32 = 256;
/// The side of a cell (m).
const CELL: f32 = 16.0;
/// The most faces (a geometry each) and posed vertices of a cell's bottom
/// level: the cell's faces past them make another part.
const PART_FACES: usize = 4096;
const PART_VERTICES: u32 = 1 << 19;

/// Frames a look at every face takes, each in its turn, whatever changed:
/// what the changes followed by [`gather`] would miss is noticed this late
/// at most.
const SWEEP: usize = 256;
/// How far the eye moves (m) before every placed face is weighed again
/// (how far and how large it looks: [`FAR_MARGIN`], [`SMALL`], [`NEAR`]),
/// and the frames that takes.
const EYE_STEP: f32 = 0.25;
const WEIGH_FRAMES: usize = 8;

/// A face as the main thread last looked at it.
#[derive(Clone, Copy, Default)]
struct Track {
    /// The frame of the last look (0: never).
    seen: u64,
    /// The frame from which it has kept its place long enough to count as
    /// still.
    rests_at: u64,
    /// Its place, and its geometry, hashed (`place_of`, `shape_of`).
    place: u64,
    /// A placed face's cell ([`cell_of`]).
    cell: u64,
    shape: u32,
    /// A skeleton's face: its skeleton (its palette's first entry).
    skeleton: u32,
    /// What the last look found it to be.
    kind: u8,
    /// Times it moved out of a still set: each doubles the frames it must
    /// keep its place before the next one takes it back.
    relapses: u8,
    /// What it adds to the tally ([`Tally::count`]), to take it back.
    counted: u8,
    /// It has a record and a geometry.
    present: bool,
    /// Near and large enough to trace.
    kept: bool,
    /// Its move or leaving would show at once ([`NEAR`]).
    near: bool,
    /// The last still set holds it; it was near then.
    in_still: bool,
    set_near: bool,
    /// The set holds it where it no longer is: it is traced with the
    /// moving ones as well, until the next set.
    left: bool,
    /// The set holds it with a geometry it no longer has (another level of
    /// detail): it stays so until the next set.
    stale: bool,
    /// The set holds it and a look did not find it (counted once).
    missed: bool,
    /// It is in the list of the moving faces ([`StillTracker::moving`]).
    listed: bool,
    /// A face not traced yet: neither a set nor a frame's moving faces
    /// had it ([`StillTracker::emits`]).
    new: bool,
    /// It was there when the world's origin changed
    /// ([`StillTracker::rebase`]): its place may still be the one before.
    rebase: bool,
    /// Its object leaves the level of detail it is of
    /// ([`StillTracker::leaves`]).
    leaves: bool,
    /// The set holds the level its object leaves: it is not traced before
    /// the next one, which swaps them ([`StillTracker::follows`]).
    waits: bool,
}

/// A face's kinds ([`Track::kind`]): not traced, a placed face (opaque or
/// alpha-masked), a skeleton's. A placed face's sides ([`sides_of`]) are
/// kept in the bits above ([`SIDES_SHIFT`]): a change of them is a change
/// of what it is.
const NOT_TRACED: u8 = 0;
const PLACED_OPAQUE: u8 = 1;
const PLACED_MASKED: u8 = 2;
const POSED: u8 = 3;
const KIND_BITS: u8 = 0x0f;
const SIDES_SHIFT: u8 = 4;

impl Track {
    /// Whether it kept its place long enough to count as still.
    fn rests(&self, frame: u64) -> bool {
        frame >= self.rests_at
    }

    fn placed(&self) -> bool {
        matches!(self.kind & KIND_BITS, PLACED_OPAQUE | PLACED_MASKED)
    }

    /// Whether it is traced with the moving faces: the still set does not
    /// hold it, or not where it is.
    fn moves(&self) -> bool {
        self.present && self.placed() && self.kept && (!self.in_still || self.left) && !self.waits
    }
}

/// What the faces add up to, for [`StillTracker::decide`]: each placed
/// face is counted as its last look left it, and taken back before the
/// next one changes it, so that a frame only touches the faces that changed.
#[derive(Default)]
struct Tally {
    /// Faces of the still set that are there, and the near ones of them.
    found: usize,
    found_near: usize,
    /// Faces the set holds where they no longer are, and with a geometry
    /// they no longer have: what it shows wrong.
    left: usize,
    stale: usize,
    /// Faces the set should hold and does not, and holds and should not.
    arrivals: usize,
    leavers: usize,
    /// A near face of the set moved this frame.
    urgent: bool,
}

/// [`Track::counted`]: it is counted, and as what.
const COUNTED: u8 = 1;
const AS_LEFT: u8 = 2;
const AS_STALE: u8 = 4;
const AS_ARRIVAL: u8 = 8;
const AS_LEAVER: u8 = 16;

impl Tally {
    fn class(&mut self, counted: u8) -> Option<&mut usize> {
        match counted & !COUNTED {
            AS_LEFT => Some(&mut self.left),
            AS_STALE => Some(&mut self.stale),
            AS_ARRIVAL => Some(&mut self.arrivals),
            AS_LEAVER => Some(&mut self.leavers),
            _ => None,
        }
    }

    /// Counts placed face `t`, which is there: whether it is among the
    /// moving faces.
    fn count(&mut self, t: &mut Track, frame: u64) -> bool {
        self.found += t.in_still as usize;
        self.found_near += t.set_near as usize;
        let would = t.kept && t.rests(frame);
        t.counted = COUNTED
            | match (t.left, t.stale, would == t.in_still, would) {
                (true, ..) => AS_LEFT,
                (_, true, ..) => AS_STALE,
                (_, _, true, _) => 0,
                (.., true) => AS_ARRIVAL,
                _ => AS_LEAVER,
            };
        if let Some(n) = self.class(t.counted) {
            *n += 1;
        }
        t.moves()
    }

    /// Takes `t` back, before it changes.
    fn uncount(&mut self, t: &mut Track) {
        if t.counted == 0 {
            return;
        }
        self.found -= t.in_still as usize;
        self.found_near -= t.set_near as usize;
        if let Some(n) = self.class(t.counted) {
            *n -= 1;
        }
        t.counted = 0;
    }
}

/// Which placed faces stand still, so the scene's top level holds them and
/// is built again only when their set changes, while the few that move go
/// to the top level built each frame. wgpu walks every instance of a top
/// level each frame a pass uses it, and builds it from scratch: with a
/// region's tens of thousands of faces in one level built whenever one
/// moved, that was the frame's largest cost on the grid (a busy region:
/// 98,000 faces, 10 to 23 ms on the render thread).
///
/// A near face of the level that moves makes a new set at once (the level
/// would cast its shadow where it no longer is), one that goes within
/// [`QUICK`]. The other changes are gathered ([`MANY`], [`SOON`],
/// [`LATER`]): a face that
/// arrives or comes to rest is among the moving ones meanwhile, so that
/// none is ever in neither (but the small ones of a crowd of arrivals,
/// which wait a few frames for their set: [`StillTracker::emits`]); a far
/// one that moved is in both, a far one that went still in the level; one
/// whose level of detail changed keeps the level's geometry.
///
/// A face that a set had to drop because it was gone, and that comes back
/// as it was (an object a script shows and hides, a geometry that loads
/// again), must keep its place as long as one that moved before a set
/// takes it back ([`Track::relapses`]): it is traced with the moving ones
/// meanwhile, and its blinking makes no set. One that is back before any
/// set was made without it never left.
///
/// A face is looked at when it changes ([`gather`]), not each frame: what
/// its last look found stands until the next.
#[derive(Default)]
pub(crate) struct StillTracker {
    tracks: Vec<Track>,
    tally: Tally,
    /// The faces traced with the moving ones ([`Track::listed`]).
    moving: Vec<u32>,
    /// Faces of the last still set, and the near ones of them.
    held: usize,
    held_near: usize,
    /// The frame of the last still set (0: none yet), and the first frame
    /// since with a change that waits for the next (0: none).
    set_at: u64,
    changed_at: u64,
    /// The frame the world's origin last changed ([`StillTracker::rebase`]).
    rebased_at: u64,
    /// Why the sets were made, added up since the start ([`Faces::why`]).
    why: [u64; 10],
}

/// Why a look did not find a face ([`Faces::why`], after the first six).
const SLOT_FREED: usize = 6;
const NO_GEOMETRY: usize = 7;
const NOT_TRACED_NOW: usize = 8;
const POSED_NOW: usize = 9;

impl StillTracker {
    /// Forgets every face on `frame`: the world's origin changed (a border
    /// crossing, a teleport), they all stand elsewhere and none of them
    /// moved. The scene writes them at their new places over the next
    /// frames: a face's first change of place is then an arrival, which the
    /// next set takes, and not a move, which would trace it on its own for
    /// seconds (a region's faces, tens of thousands, each with a bottom
    /// level to build and a place in the level built each frame).
    fn rebase(&mut self, frame: u64) {
        *self = Self {
            why: self.why,
            rebased_at: frame,
            ..Self::default()
        };
    }

    /// A frame begins, with `faces` face slots.
    fn begin(&mut self, faces: usize) {
        if self.tracks.len() < faces {
            self.tracks.resize(faces, Track::default());
        }
        self.tally.urgent = false;
    }

    /// Whether `frame` already looked at face `id` (or has no such face).
    fn seen(&self, id: usize, frame: u64) -> bool {
        self.tracks.get(id).is_none_or(|t| t.seen == frame)
    }

    /// The skeleton the last look found face `id` in.
    fn skeleton(&self, id: usize) -> Option<u32> {
        self.tracks.get(id).filter(|t| t.present && t.kind == POSED).map(|t| t.skeleton)
    }

    /// Whether the last look found face `id` at `place` and of `shape`.
    fn is(&self, id: usize, place: u64, shape: u32) -> bool {
        self.tracks
            .get(id)
            .is_some_and(|t| t.present && t.place == place && t.shape == shape)
    }

    /// Whether face `id` is traced (for [`KEEP`]).
    fn kept(&self, id: usize) -> bool {
        self.tracks.get(id).is_some_and(|t| t.present && t.kept)
    }

    /// Placed face `id`'s cell, its triangles being weighed there.
    fn cell(&self, id: usize) -> Option<u64> {
        self.tracks.get(id).filter(|t| t.present && t.placed()).map(|t| t.cell)
    }

    /// Counts face `id`, which a look did not find for the reason `why`,
    /// if the still set holds it (for the log).
    fn missing(&mut self, id: usize, why: usize) {
        if let Some(t) = self.tracks.get_mut(id)
            && t.in_still
            && !std::mem::replace(&mut t.missed, true)
        {
            self.why[why] += 1;
        }
    }

    /// Notes that face `id` has no record or no geometry on `frame`, for
    /// the reason `why`. One the still set holds stays so until the set
    /// made for its leaving ([`StillTracker::decide`]).
    fn absent(&mut self, id: usize, frame: u64, why: usize) {
        self.missing(id, why);
        if let Some(t) = self.tracks.get_mut(id) {
            self.tally.uncount(t);
            t.present = false;
            t.seen = frame;
        }
    }

    /// Notes face `id` on `frame` as one that is not a placed face to
    /// trace (`kind`: not traced, or a face of `skeleton`).
    fn other(&mut self, id: usize, frame: u64, place: u64, shape: u32, kind: u8, skeleton: u32) {
        self.missing(id, if kind == POSED { POSED_NOW } else { NOT_TRACED_NOW });
        if let Some(t) = self.tracks.get_mut(id) {
            self.tally.uncount(t);
            // one the still set holds stays so until the set made for its
            // leaving (`decide`: it is no longer found). A placed face that
            // is no longer traced keeps the place and the geometry it had,
            // to be known if it comes back (`visit`).
            let keeps = kind == NOT_TRACED && t.seen != 0 && t.kind != POSED;
            let (place, shape, relapses) = if keeps { (t.place, t.shape, t.relapses) } else { (place, shape, 0) };
            *t = Track {
                seen: frame,
                place,
                shape,
                kind,
                skeleton,
                relapses,
                present: true,
                in_still: t.in_still,
                set_near: t.set_near,
                missed: t.missed,
                listed: t.listed,
                waits: keeps && t.waits,
                ..Track::default()
            };
        }
    }

    /// Notes placed face `id` on `frame`, at `place` (in `cell`) and of
    /// `shape`, opaque or not, with its `sides`, traced or not (`kept`),
    /// near or not.
    #[allow(clippy::too_many_arguments)]
    fn visit(&mut self, id: usize, frame: u64, place: u64, shape: u32, cell: u64, kept: bool, near: bool, opaque: bool, sides: u8) {
        let Some(t) = self.tracks.get_mut(id) else {
            return;
        };
        self.tally.uncount(t);
        let kind = if opaque { PLACED_OPAQUE } else { PLACED_MASKED } | sides << SIDES_SHIFT;
        let rebased = t.rebase && t.place != place && frame < self.rebased_at + REBASE_FRAMES;
        if rebased && t.present && t.placed() {
            // written relative to the new origin: it arrives there
            *t = Track {
                rests_at: frame,
                place,
                shape,
                kind,
                present: true,
                listed: t.listed,
                new: true,
                ..Track::default()
            };
        } else if !t.present || !t.placed() {
            // the face that was in this slot, back as it was?
            let back = t.seen != 0 && t.place == place && t.shape == shape;
            if back && t.in_still && !t.left && t.kind == kind {
                // before a set was made without it: it never left
                t.present = true;
            } else {
                // a new face (or a slot handed out again): still from the
                // start, unless it is one a set had to drop. What the set
                // held in its slot is gone: no longer found (`decide`).
                let relapses = if back { t.relapses } else { 0 };
                let wait = if relapses > 0 {
                    (STILL_FRAMES as u64) << relapses.min(RELAPSES_MAX)
                } else {
                    0
                };
                *t = Track {
                    rests_at: frame + wait,
                    place,
                    shape,
                    kind,
                    relapses,
                    present: true,
                    listed: t.listed,
                    new: true,
                    rebase: frame == self.rebased_at,
                    ..Track::default()
                };
            }
        } else if t.place != place {
            // it moved
            t.rebase = false;
            t.place = place;
            t.shape = shape;
            t.kind = kind;
            if t.in_still {
                if !t.left {
                    t.relapses = t.relapses.saturating_add(1);
                }
                t.left = true;
                t.stale = false;
                self.tally.urgent |= t.near || near;
            }
            if std::mem::take(&mut t.waits) {
                // the set holds its object where it no longer is
                self.tally.urgent |= t.near || near;
            }
            t.rests_at = frame + ((STILL_FRAMES as u64) << t.relapses.min(RELAPSES_MAX));
        } else if t.shape != shape || t.kind != kind {
            // another geometry at the same place: a level of detail
            t.shape = shape;
            t.kind = kind;
            t.stale = t.in_still && !t.left;
        }
        t.seen = frame;
        t.cell = cell;
        t.kept = kept;
        t.near = near;
        if self.tally.count(t, frame) && !std::mem::replace(&mut t.listed, true) {
            self.moving.push(id as u32);
        }
    }

    /// Notes that face `id` is of the level of detail its object leaves on
    /// `frame`: it is still drawn, fading out (the viewer's
    /// scene/lod_fade.rs), and traced no more, but for the still set, which
    /// holds it until the next one.
    fn leaves(&mut self, id: usize, frame: u64, place: u64, shape: u32) {
        self.other(id, frame, place, shape, NOT_TRACED, 0);
        if let Some(t) = self.tracks.get_mut(id) {
            t.leaves = true;
        }
    }

    /// Placed face `id`, looked at on `frame`, is of the level of detail its
    /// object goes to, and `leaving` are the faces of the one it leaves:
    /// while the still set holds one of them the rays meet that level, and
    /// this one waits for the set that swaps the two. A level that waited
    /// itself hands its wait on.
    fn follows(&mut self, id: usize, frame: u64, mut leaving: impl Iterator<Item = usize>) {
        let arrives = |t: &Track| t.new && t.rests_at == frame && !t.waits;
        if !self.tracks.get(id).is_some_and(arrives) {
            return;
        }
        let met = |t: &Track| t.waits || t.in_still && !t.left;
        if leaving.any(|other| self.tracks.get(other).is_some_and(met)) {
            self.tracks[id].waits = true;
        }
    }

    /// Weighs placed face `id` again, the eye having moved: traced or not,
    /// near or not.
    fn weigh(&mut self, id: usize, frame: u64, kept: bool, near: bool) {
        let Some(t) = self.tracks.get_mut(id) else {
            return;
        };
        if !t.present || !t.placed() || (t.kept == kept && t.near == near) {
            return;
        }
        self.tally.uncount(t);
        t.kept = kept;
        t.near = near;
        if self.tally.count(t, frame) && !std::mem::replace(&mut t.listed, true) {
            self.moving.push(id as u32);
        }
    }

    /// Whether this frame makes a new still set, after the frame's looks;
    /// the tracks then say which faces it holds.
    fn decide(&mut self, frame: u64) -> bool {
        // the faces among the moving ones come to rest with no look at
        // them: counted again each frame
        let (tracks, tally) = (&mut self.tracks, &mut self.tally);
        self.moving.retain(|&id| {
            let t = &mut tracks[id as usize];
            if !t.moves() {
                t.listed = false;
                return false;
            }
            tally.uncount(t);
            tally.count(t, frame);
            true
        });
        let tally = &self.tally;
        let gone = self.held - tally.found.min(self.held);
        let urgent = tally.urgent;
        let gone_near = tally.found_near < self.held_near;
        let wrong = tally.left + tally.stale + gone;
        let changes = wrong + tally.arrivals + tally.leavers;
        if changes == 0 && !urgent {
            self.changed_at = 0;
            return false;
        }
        if self.changed_at == 0 {
            self.changed_at = frame;
        }
        let patience = match (gone_near, wrong > 0) {
            (true, _) => QUICK,
            (false, true) => SOON,
            (false, false) => LATER,
        };
        let gathered = changes >= MANY || frame - self.changed_at >= patience;
        if !(self.set_at == 0 || urgent || (gathered && frame - self.set_at >= STILL_EVERY)) {
            return false;
        }
        for (sum, n) in self
            .why
            .iter_mut()
            .zip([urgent as usize, gone, tally.left, tally.stale, tally.arrivals, tally.leavers])
        {
            *sum += n as u64;
        }
        self.held = 0;
        self.held_near = 0;
        for t in &mut self.tracks {
            let placed = t.present && t.placed();
            if t.in_still && !placed && !t.leaves {
                // this set drops it because it is gone
                t.relapses = t.relapses.saturating_add(1);
            }
            t.in_still = placed && t.kept && t.rests(frame);
            t.new &= !t.in_still;
            t.set_near = t.in_still && t.near;
            t.left = false;
            t.stale = false;
            t.missed = false;
            t.waits = false;
            // (as the set holds what it should, nothing waits for the next)
            t.counted = if placed { COUNTED } else { 0 };
            self.held += t.in_still as usize;
            self.held_near += t.set_near as usize;
        }
        self.tally = Tally {
            found: self.held,
            found_near: self.held_near,
            ..Tally::default()
        };
        let tracks = &mut self.tracks;
        self.moving.retain(|&id| {
            let t = &mut tracks[id as usize];
            t.listed = t.moves();
            t.listed
        });
        self.set_at = frame;
        self.changed_at = 0;
        true
    }

    /// The faces traced with the moving ones, after [`StillTracker::decide`].
    #[cfg(test)]
    fn moving(&self) -> &[u32] {
        &self.moving
    }

    /// Whether face `id` of the moving ones is traced this frame; `small`
    /// says a set would merge it with its cell's others. A new small face
    /// is not while [`MANY`] wait for a set, which then comes within
    /// [`STILL_EVERY`]: traced meanwhile, each would have a bottom level of
    /// its own built, for those few frames (an arrival by teleport: tens of
    /// thousands of them, and as many instances in the level built each
    /// frame).
    fn emits(&mut self, id: u32, small: bool) -> bool {
        let t = &mut self.tracks[id as usize];
        if t.new && small && t.counted & AS_ARRIVAL != 0 && self.tally.arrivals >= MANY {
            return false;
        }
        t.new = false;
        true
    }

    /// Face `id` of the still set: its cell, its place and geometry in one
    /// number (for its cell's version), whether it is opaque, and its
    /// sides ([`sides_of`]).
    fn held(&self, id: usize) -> Option<(u64, u64, bool, u8)> {
        self.tracks.get(id).filter(|t| t.in_still).map(|t| {
            (
                t.cell,
                t.place ^ ((t.shape as u64) << 32 | t.kind as u64),
                t.kind & KIND_BITS == PLACED_OPAQUE,
                t.kind >> SIDES_SHIFT,
            )
        })
    }

    #[cfg(test)]
    fn in_still(&self, id: usize) -> bool {
        self.tracks.get(id).is_some_and(|t| t.in_still)
    }
}

/// The faces of each object, in a chain, so that an object's change (it is
/// hidden or shown, worn or put down, its sphere moves) finds them.
#[derive(Default)]
struct ByObject {
    /// Each object's first face ([`NO_OBJECT`]: none).
    first: Vec<u32>,
    /// Each face's object, and the faces before and after it in the
    /// object's chain.
    links: Vec<[u32; 3]>,
}

impl ByObject {
    /// Face `face` is `object`'s ([`NO_OBJECT`]: no one's).
    fn set(&mut self, face: usize, object: u32) {
        if self.links.len() <= face {
            self.links.resize(face + 1, [NO_OBJECT; 3]);
        }
        let [old, before, after] = self.links[face];
        if old == object {
            return;
        }
        if old != NO_OBJECT {
            match before {
                NO_OBJECT => self.first[old as usize] = after,
                before => self.links[before as usize][2] = after,
            }
            if after != NO_OBJECT {
                self.links[after as usize][1] = before;
            }
        }
        let mut next = NO_OBJECT;
        if object != NO_OBJECT {
            if self.first.len() <= object as usize {
                self.first.resize(object as usize + 1, NO_OBJECT);
            }
            next = std::mem::replace(&mut self.first[object as usize], face as u32);
            if next != NO_OBJECT {
                self.links[next as usize][1] = face as u32;
            }
        }
        self.links[face] = [object, NO_OBJECT, next];
    }

    fn faces(&self, object: u32) -> impl Iterator<Item = usize> + '_ {
        let mut at = self.first.get(object as usize).copied().unwrap_or(NO_OBJECT);
        std::iter::from_fn(move || {
            let face = (at != NO_OBJECT).then_some(at as usize)?;
            at = self.links[face][2];
            Some(face)
        })
    }
}

/// The cell of a face placed by `model`: its origin's, in three signed 16
/// bit numbers.
fn cell_of(model: &[[f32; 4]; 4]) -> u64 {
    let at = |axis: usize| ((model[3][axis] / CELL).floor().clamp(-32768.0, 32767.0) as i16 as u16) as u64;
    at(0) << 32 | at(1) << 16 | at(2)
}

fn cell_centre(cell: u64) -> glam::Vec3 {
    let at = |shift: u32| ((cell >> shift) as u16 as i16 as f32 + 0.5) * CELL;
    glam::Vec3::new(at(32), at(16), at(0))
}

/// The distance a merged face's size is weighed at, `distance` being its
/// cell's: the power of two under it (0 within a cell's side). Weighed at
/// its own distance, the small faces of every cell around would come and
/// go as the eye moves, and each makes its cell's level again; in steps,
/// a cell changes when the eye crosses one.
fn size_step(distance: f32) -> f32 {
    if distance < CELL {
        return 0.0;
    }
    // the exponent alone
    f32::from_bits(distance.to_bits() & 0xff80_0000)
}

/// A small face of a still set, for [`cells_of`].
#[derive(Clone, Copy)]
struct Small {
    cell: u64,
    /// Its place and geometry ([`StillTracker::mark`]).
    mark: u64,
    /// Drawn on both sides: in a part of its cell with the others that are
    /// ([`Cell::double`]).
    double: bool,
    face: Posed,
}

/// The cells of a still set's small faces, by key. A cell with the faces
/// `before` had keeps its list (and its version, so its level stands).
fn cells_of(small: &mut [Small], before: &[Cell]) -> Vec<Cell> {
    small.sort_unstable_by_key(|s| (s.cell, s.double, s.face.record));
    let mut cells = Vec::new();
    let mut start = 0;
    let mut part = 0u64;
    while start < small.len() {
        let (cell, double) = (small[start].cell, small[start].double);
        // a part: the cell's faces of one kind of sides until it is full
        let mut end = start;
        let mut vertices = 0u32;
        let mut version = 0x9e37_79b9_7f4a_7c15u64;
        while end < small.len()
            && small[end].cell == cell
            && small[end].double == double
            && end - start < PART_FACES
            && (end == start || vertices + small[end].face.index_count <= PART_VERTICES)
        {
            let f = &small[end].face;
            for word in [
                small[end].mark,
                (f.record as u64) << 32 | f.base_vertex as u64,
                (f.first_index as u64) << 32 | f.index_count as u64,
                f.opaque as u64 | (double as u64) << 1,
            ] {
                version = (version ^ word).wrapping_mul(0x0000_0100_0000_01b3).rotate_left(23);
            }
            vertices += f.index_count;
            end += 1;
        }
        let key = cell << 16 | part.min(0xffff);
        let faces = match before.binary_search_by_key(&key, |c| c.key) {
            Ok(n) if before[n].version == version => before[n].faces.clone(),
            _ => {
                // the opaque ones first: the level's first geometry
                // ([`cell_geometries`])
                let mut faces: Vec<Posed> = small[start..end].iter().map(|s| s.face).collect();
                faces.sort_by_key(|f| !f.opaque);
                Arc::new(faces)
            }
        };
        cells.push(Cell {
            key,
            version,
            faces,
            vertices,
            double,
        });
        part = if small.get(end).is_some_and(|s| s.cell == cell) {
            part + 1
        } else {
            0
        };
        start = end;
    }
    cells
}

/// The geometries of a merged cell's bottom level, its `faces` being the
/// opaque ones then the alpha-masked ones ([`cells_of`]): the posed
/// vertices of each kind it has, and whether opaque. Two at most, not one
/// a face: making a level costs the render thread about a microsecond a
/// geometry, and building it as much again (a region's arrival made 6,000
/// a frame). The traversal still commits the opaque ones' hits itself.
fn cell_geometries(faces: &[Posed]) -> impl Iterator<Item = (u32, bool)> {
    let split = faces.partition_point(|f| f.opaque);
    let vertices = |faces: &[Posed]| faces.iter().map(|f| f.index_count).sum::<u32>();
    [(vertices(&faces[..split]), true), (vertices(&faces[split..]), false)]
        .into_iter()
        .filter(|&(vertices, _)| vertices > 0)
}

/// What finds the face of a hit in a merged cell's level, whose geometries
/// are not its faces ([`cell_geometries`]): the number of its opaque faces
/// and of its masked ones, then for each face, in their order, its first
/// triangle in its geometry and its record (rt_common.wgsl `hit_of`); then,
/// for each triangle of the masked geometry, its face among the masked
/// ones, two a word (a part has `PART_FACES` faces at most): the rays test
/// those triangles one by one, and read their face there.
fn cell_table(faces: &[Posed]) -> Vec<u32> {
    let split = faces.partition_point(|f| f.opaque);
    let mut table = Vec::with_capacity(2 + 2 * faces.len());
    table.extend([split as u32, (faces.len() - split) as u32]);
    for kind in [&faces[..split], &faces[split..]] {
        let mut triangle = 0;
        for f in kind {
            table.extend([triangle, f.record]);
            triangle += f.index_count / 3;
        }
    }
    let masked: Vec<u32> = faces[split..]
        .iter()
        .enumerate()
        .flat_map(|(i, f)| std::iter::repeat_n(i as u32 & 0xFFFF, (f.index_count / 3) as usize))
        .collect();
    table.extend(masked.chunks(2).map(|pair| pair[0] | pair.get(1).copied().unwrap_or(0) << 16));
    table
}

/// A placed face's place in one number.
fn place_of(model: &[[f32; 4]; 4]) -> u64 {
    let pair = |c: usize, r: usize, c2: usize, r2: usize| (model[c][r].to_bits() as u64) << 32 | model[c2][r2].to_bits() as u64;
    // the matrix without its last row, which no placement changes
    let words = [
        pair(0, 0, 0, 1),
        pair(0, 2, 1, 0),
        pair(1, 1, 1, 2),
        pair(2, 0, 2, 1),
        pair(2, 2, 3, 0),
        pair(3, 1, 3, 2),
    ];
    let mut h = 0x9e37_79b9_7f4a_7c15u64;
    for word in words {
        h = (h ^ word).wrapping_mul(0x0000_0100_0000_01b3).rotate_left(23);
    }
    h
}

/// A face's geometry (and its pass and object) in one number.
///
/// `swaps`: an opaque face is the same in the masked passes, which draw it
/// while its object changes its level of detail (the viewer's
/// `lod_fade::routed`): whether its alpha is tested is its record's to say.
fn shape_of(face: &CullFace, swaps: bool) -> u32 {
    let bits = match face.bits & pass::BITS {
        pass::MASK if swaps => face.bits & !pass::BITS | pass::OPAQUE,
        pass::MASK_2S if swaps => face.bits & !pass::BITS | pass::OPAQUE_2S,
        _ => face.bits,
    };
    let mut h = 0x811c_9dc5u32;
    for word in [face.base_vertex as u32, face.first_index, face.index_count, bits, face.object] {
        h = (h ^ word).wrapping_mul(0x0100_0193).rotate_left(13);
    }
    h
}

/// Whether `record`'s object changes its level of detail, and which of the
/// two it is of: `DrawRecord::LOD_FADE_IN`, `LOD_FADE_OUT`, or 0.
fn fade_of(record: &DrawRecord) -> u32 {
    record.identity[3] & 3
}

/// What the main thread remembers of the faces it traces, so that a frame
/// only looks at those that changed: the placed ones, still or moving
/// ([`StillTracker`]), and each skeleton's with its last built pose
/// ([`Skeleton`]).
#[derive(Default)]
pub(crate) struct PoseTracker {
    /// Our avatar's palette (its first entry), whose levels are built first
    /// ([`choose_rebuilds`]).
    pub(crate) own: Option<u32>,
    frame: u64,
    placed: StillTracker,
    by_object: ByObject,
    skeletons: BTreeMap<u32, Skeleton>,
    /// The last still set, with its number.
    still: Arc<Vec<Instance>>,
    cells: Arc<Vec<Cell>>,
    small: Vec<Small>,
    set: u64,
    /// [`Faces::rebased`].
    rebases: u64,
    /// The records and the objects that changed since the last frame.
    changed: Vec<u32>,
    objects: Vec<u32>,
    scratch: Vec<usize>,
    /// Where the turns of [`SWEEP`] and of the weighing are, the faces
    /// still to weigh, and the eye and the reach they are weighed for.
    sweep: usize,
    cursor: usize,
    owed: usize,
    weighed_at: glam::Vec3,
    far: f32,
    /// `Faces::spent`.
    spent: [u64; 3],
    /// Where each placed face among the moving ones stood last frame, by
    /// its record ([`Faces::steps`]).
    movers_were: HashMap<u32, [[f32; 4]; 4]>,
    /// The things those and the skeletons that move make up.
    movers: crate::rt_movers::Movers,
}

/// A skeleton's faces, and the pose its bottom level was last built in: a
/// skeleton whose vertices moved less than a shadow ray's start can tell
/// keeps its level (wgpu has no refit: a level is only built again from
/// scratch, wgpu-core 30 `build_acceleration_structures`), the nearest
/// skeletons first within a frame's budget.
///
/// An anchored skeleton's level follows its anchor each frame
/// ([`Skeleton::follow`]): an avatar that walks or turns moves its level in
/// the top level, and only a change of its pose (its joints in its own
/// space) waits for a build. A worn rigid object follows its attachment
/// point so, and never waits for its wearer's steps. With a crowd's levels
/// built a few each frame, every avatar's shadow, our own's too, stood
/// where its level was last built and jumped to it at the next (2026-11-22,
/// grid report of beta8: 225 skeletons, 165 waiting, up to 2.4 m behind).
#[derive(Default)]
struct Skeleton {
    /// Its faces' records, in order.
    ids: Vec<u32>,
    /// One of them came, went or changed since [`Skeleton::read`].
    dirty: bool,
    /// The faces as last read, with their models, the first one's record
    /// flags (how it is placed), their hash and their vertices.
    faces: Vec<Posed>,
    models: Vec<[[f32; 4]; 4]>,
    first: u32,
    hash: u64,
    vertices: u32,
    /// A level was built for these faces (one left waiting by the budget
    /// has none yet), with these joints and models.
    built: bool,
    joints: Vec<[[f32; 4]; 4]>,
    built_models: Vec<[[f32; 4]; 4]>,
    /// The most a face's own model moved it since, and the most a joint
    /// did, as each was last written (infinite: past what a shadow shows).
    moved: f32,
    drifted: f32,
    /// Frames it had to be built again and was left waiting.
    waited: u32,
    /// Where it stood when its level was built ([`Skeleton::origin`]), and
    /// its anchor then ([`Skeleton::anchor`]).
    built_at: glam::Vec3,
    built_anchor: Option<glam::Mat4>,
    /// Its anchor last frame: how its level moved since
    /// ([`Motion::between`]).
    anchor_was: Option<glam::Mat4>,
    /// How far its pose moves its points a frame, lately (m): the jumps of
    /// the poses it was built again in ([`Skeleton::jump`]), each counted
    /// over [`PACE_FRAMES`] frames. Its level keeps a pose until it is
    /// built again: its shadow moves by jumps, a few frames apart under an
    /// idle animation, at every frame when it walks.
    pace: f32,
    /// One of its faces has live morphs (the system avatar's).
    morphed: bool,
}

impl Skeleton {
    /// Reads its faces again: each with its model and its record's flags.
    fn read(&mut self, faces: impl Iterator<Item = (Posed, [[f32; 4]; 4], u32)>) {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.faces.clear();
        self.models.clear();
        self.vertices = 0;
        self.morphed = false;
        // (its strands last: a level of their own, [`Level::parts`])
        let mut faces: Vec<_> = faces.collect();
        faces.sort_by_key(|(face, ..)| face.strands);
        for (face, model, rf) in faces {
            if self.faces.is_empty() {
                self.first = rf;
            }
            self.morphed |= rf & flags::LIP_SYNC != 0;
            (
                face.record,
                face.base_vertex,
                face.first_index,
                face.index_count,
                face.opaque,
                face.strands,
            )
                .hash(&mut hasher);
            self.vertices += face.index_count;
            self.faces.push(face);
            self.models.push(model);
        }
        let hash = hasher.finish();
        if hash != self.hash {
            // another face set: its level is made again
            self.hash = hash;
            self.built = false;
        }
        self.moved = if self.built_models.len() == self.models.len() {
            self.built_models.iter().zip(&self.models).fold(0.0, |d, (a, b)| d.max(drift(a, b)))
        } else {
            f32::INFINITY
        };
        self.dirty = false;
    }

    /// Where it stands, as rt_pose.wgsl places its first face.
    fn origin(&self, key: u32, palettes: &[[[f32; 4]; 4]]) -> glam::Vec3 {
        let Some(model) = self.models.first() else {
            return glam::Vec3::ZERO;
        };
        let palette = |i: u32| palettes.get(i as usize);
        let at = match (self.first & flags::SKINNED != 0, self.first & flags::ANCHORED != 0) {
            (true, true) => palette(key + crate::types::SKELETON_ANCHOR).map(|m| m[3]),
            (false, true) => palette(key).map(|m| mul(m, model)[3]),
            _ => None,
        }
        .unwrap_or(model[3]);
        glam::Vec3::new(at[0], at[1], at[2])
    }

    /// The matrix its faces are placed from, which its level follows: a
    /// skinned skeleton's own anchor (skeleton space to the world, its
    /// joints being in skeleton space), a worn rigid object's attachment
    /// point (in the world, its models relative to it). None for faces
    /// placed in the world by their models.
    fn anchor(&self, key: u32, palettes: &[[[f32; 4]; 4]]) -> Option<glam::Mat4> {
        if self.first & flags::ANCHORED == 0 {
            return None;
        }
        let at = if self.first & flags::SKINNED != 0 {
            key + crate::types::SKELETON_ANCHOR
        } else {
            key
        };
        palettes.get(at as usize).map(glam::Mat4::from_cols_array_2d)
    }

    /// Where its level stands now: moved from its anchor when it was built
    /// to its anchor now (the identity when it has none, or none was kept).
    fn follow(&self, key: u32, palettes: &[[[f32; 4]; 4]]) -> glam::Mat4 {
        match (self.built_anchor, self.anchor(key, palettes)) {
            (Some(then), Some(now)) if then.determinant().abs() > 1e-12 => now * then.inverse(),
            _ => glam::Mat4::IDENTITY,
        }
    }

    /// The entries of its palette that move its vertices, besides the
    /// anchor its level follows (as offsets from `key`, within `len`): a
    /// skinned skeleton's joints and live morphs (its anchors, the
    /// attachment points', place none of its vertices); none for a worn
    /// rigid object, whose models are read with its faces. A skeleton
    /// placed in the world reads them all but the snow on it (Aurora
    /// Weather's block, `AVATAR_SNOW` on: it moves no vertex, and its
    /// header turns with the avatar, which rebuilt a snowy avatar's shadow
    /// at every frame it turned).
    fn posing(&self, len: usize) -> [std::ops::Range<usize>; 2] {
        let anchor = crate::types::SKELETON_ANCHOR as usize;
        let morphs = crate::types::LIVE_MORPH_WEIGHTS as usize;
        let end = len.min(crate::types::AVATAR_SNOW as usize);
        match (self.first & flags::ANCHORED != 0, self.first & flags::SKINNED != 0) {
            (true, true) => [0..anchor.min(end), morphs.min(end)..end],
            (true, false) => [0..0, 0..0],
            _ => [0..end, end..end],
        }
    }

    /// How far its pose now is from the one its level was built in (m), as
    /// its shadow shows it: the furthest a joint went from its place, a
    /// face's own model moved its face, or a live morph the faces that have
    /// them. A joint that turns moves what hangs on it, and the joints that
    /// hang on it with it: their places tell how far. One that turns where
    /// it is with no joint on it (an eye, an eyelid, a finger's end) moves
    /// next to nothing, and often: counted by [`JOINT_REACH`], as for what
    /// must be built again, an avatar's every glance was a jump of
    /// centimetres. [`PACE_UNKNOWN`] for one never built, or built for
    /// other faces. Read on the frames it is built again: all its joints,
    /// where [`joint_drift`] stops at the first past what a shadow shows.
    fn jump(&self, joints: &[[[f32; 4]; 4]]) -> f32 {
        if !self.built || self.joints.len() != joints.len() || self.built_models.len() != self.models.len() {
            return PACE_UNKNOWN;
        }
        let [bones, morphs] = self.posing(joints.len());
        let moved = |range: std::ops::Range<usize>, by: fn(&[[f32; 4]; 4], &[[f32; 4]; 4]) -> f32| {
            self.joints[range.clone()]
                .iter()
                .zip(&joints[range])
                .fold(0.0f32, |d, (a, b)| d.max(by(a, b)))
        };
        let mut most = self
            .built_models
            .iter()
            .zip(&self.models)
            .fold(0.0f32, |d, (a, b)| d.max(drift(a, b)));
        most = most.max(moved(bones, |a, b| {
            glam::Vec3::from_slice(&a[3][..3]).distance(glam::Vec3::from_slice(&b[3][..3]))
        }));
        if self.morphed {
            most = most.max(moved(morphs, morph_drift));
        }
        most.min(PACE_UNKNOWN)
    }

    /// Counts this frame's jump of its pose (0 on a frame it keeps its
    /// level) in its pace, and gives what its shadow moved by this frame
    /// besides its level's own move: the jump itself, or its pace.
    fn paced(&mut self, jump: f32) -> f32 {
        self.pace += (jump - self.pace) / PACE_FRAMES;
        if self.pace < PACE_LEAST {
            self.pace = 0.0;
        }
        self.pace.max(jump)
    }

    /// How far it stands from where its level puts it (m): its level built,
    /// and followed since ([`Skeleton::follow`]).
    fn lag(&self, key: u32, palettes: &[[[f32; 4]; 4]]) -> f32 {
        let shown = self.follow(key, palettes).transform_point3(self.built_at);
        self.origin(key, palettes).distance(shown)
    }
}

/// How far a vertex can have moved between two placements of its joint.
fn drift(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4]) -> f32 {
    let mut d = 0.0f32;
    for c in 0..3 {
        for r in 0..3 {
            d = d.max((a[c][r] - b[c][r]).abs() * JOINT_REACH);
        }
    }
    for r in 0..3 {
        d = d.max((a[3][r] - b[3][r]).abs());
    }
    d
}

/// How far a vertex moved between two sets of live morph weights (sixteen
/// to a palette entry, `types::LIVE_MORPH_WEIGHTS`).
fn morph_drift(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4]) -> f32 {
    let weights = a.iter().flatten().zip(b.iter().flatten());
    weights.fold(0.0f32, |d, (a, b)| d.max((a - b).abs())) * MORPH_REACH
}

/// The most a vertex can have moved between the joints `built` and `now`:
/// infinite past `allowed` (a skeleton that moves is past it at its first
/// joints: most are not read).
fn joint_drift(built: &[[[f32; 4]; 4]], now: &[[[f32; 4]; 4]], allowed: f32) -> f32 {
    let mut most = 0.0f32;
    for (a, b) in built.iter().zip(now) {
        most = most.max(drift(a, b));
        if most > allowed {
            return f32::INFINITY;
        }
    }
    most
}

/// The least drift a skeleton's level is built again for (m): what a pixel
/// shows of a face seen from 20 cm.
const DRIFT_LEAST: f32 = 0.0002;
/// The drift a skeleton may have besides, by metre from the eye: a pixel
/// of a view 1,000 high, and under what a ray's start is lifted by there
/// along its surface's normal (rt_view.wgsl `LIFT_FAR`).
const DRIFT_FAR: f32 = 0.001;

/// The drift a skeleton whose anchor is `distance` from the eye may have
/// before its shadow shows it: about a pixel where it is nearest the eye,
/// its vertices taken within [`JOINT_REACH`] of its anchor. It was the
/// whole lift of a ray's start, then a centimetre and more: a level kept
/// its pose until a vertex had gone that far, then jumped to the new one.
/// Seen close, the old pose stood through the drawn skin in places and
/// shadowed it: pale patches under the eyes and over the lip of a mesh
/// head, in the sun and under the lamps, which grew and jumped while the
/// avatar's idle animation went on (2026-12-04, grid report: "the shadow
/// does not follow the animation"). A level so stays under the part of a
/// ray's lift that is along the surface's normal, at any distance: the
/// lift is the least that keeps it so (rt_view.wgsl `LIFT_LEAST`,
/// `LIFT_FAR`), which a test holds.
fn drift_allowed(distance: f32) -> f32 {
    DRIFT_LEAST + DRIFT_FAR * (distance - JOINT_REACH).max(0.0)
}

fn mul(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    (glam::Mat4::from_cols_array_2d(a) * glam::Mat4::from_cols_array_2d(b)).to_cols_array_2d()
}

/// The instances' cull masks (rt_common.wgsl `SOLID`, `GLASS`): what stops
/// a ray, and the blended faces, which only colour the shadow rays.
const SOLID: u32 = 1;
const GLASS: u32 = 2;
/// The blended faces an avatar wears: the rays to the sun and to the
/// projectors alone meet them, and stop where their texture is dense
/// (rt_common.wgsl `strand_stops`), as in the Second Life viewer's maps.
const STRANDS: u32 = 4;
/// The placed faces that move, beside [`SOLID`]: traced with the avatars,
/// which hide no sky, where these do (rt_gi.wgsl `placed_hit`).
pub(crate) const PLACED: u32 = 8;

/// Whether a face of the records is glass: a blended one
/// ([`Instance::glass`]).
fn is_glass(record: &DrawRecord) -> bool {
    record.flags[0] & flags::ALPHA_BLEND != 0
}

/// A face of the records as a placed instance.
fn instance_of(id: usize, face: &CullFace, record: &DrawRecord) -> Instance {
    let glass = is_glass(record);
    Instance {
        record: id as u32,
        base_vertex: face.base_vertex,
        first_index: face.first_index,
        index_count: face.index_count - face.index_count % 3,
        // (glass: every hit is a candidate the shadow rays weigh)
        opaque: record.flags[0] & flags::ALPHA_MASK == 0 && !glass,
        glass,
        model: record.model,
        flags: facing(sides_of(face, record)),
    }
}

/// A face's sides as the rasterizer draws them ([`SIDE_DOUBLE`],
/// [`SIDE_MIRRORED`]): the passes and the glTF flag that turn its back-face
/// culling off, and a model that mirrors it (the rasterizer then sees its
/// winding turned).
fn sides_of(face: &CullFace, record: &DrawRecord) -> u8 {
    let double = matches!(face.bits & pass::BITS, pass::OPAQUE_2S | pass::MASK_2S) || record.flags[0] & flags::DOUBLE_SIDED != 0;
    let mirrored = glam::Mat4::from_cols_array_2d(&record.model).determinant() < 0.0;
    (if double { SIDE_DOUBLE } else { 0 }) | (if mirrored { SIDE_MIRRORED } else { 0 }) | if is_glass(record) { SIDE_GLASS } else { 0 }
}

/// A face drawn on both sides, and a face its model mirrors.
const SIDE_DOUBLE: u8 = 1;
const SIDE_MIRRORED: u8 = 2;
/// Not a side, kept with them for the still set: the face is glass
/// ([`Instance::glass`]), and keeps an instance of its own for its mask.
const SIDE_GLASS: u8 = 4;

/// An instance's cull mask ([`SOLID`], [`GLASS`]).
fn mask_of(i: &Instance) -> u8 {
    (if i.glass { GLASS } else { SOLID }) as u8
}

/// `AURORA_RT_GLASS` (docs/TESTING.md): how the sun's and the lamps' rays
/// trace the glass, for measurements. `Sun` and `Lamps` give it a
/// traversal of its own on those rays alone; `Alternate` rides along (as
/// before) and follows the choice by turns ([`alt_even`]).
#[derive(Clone, Copy, PartialEq, Debug)]
enum GlassForced {
    Chosen,
    Along,
    Apart,
    Sun,
    Lamps,
    Alternate,
}

fn glass_named(value: Option<&str>) -> GlassForced {
    match value.map(str::trim) {
        Some("along") => GlassForced::Along,
        Some("apart") => GlassForced::Apart,
        Some("sun") => GlassForced::Sun,
        Some("lamps") => GlassForced::Lamps,
        Some("alt") => GlassForced::Alternate,
        _ => GlassForced::Chosen,
    }
}

/// Whether the glass has a traversal of its own, from what the counted rays
/// met and from how it is traced now. A pane costs a ray more among the
/// opaque faces' candidates than in a traversal of the glass alone, and
/// that traversal is one more for each ray that nothing stops (`passed`):
/// apart from [`GLASS_APART_FROM`] panes weighed (`weighed`) a ray that
/// passes, along again under [`GLASS_ALONG_UNDER`]. The light is the same
/// either way. Measured on the traced passes (RTX 3090, 2026-12-09, a
/// scene of glass balls): the sun's further rays weigh 0.9 pane each with
/// 1,140 triangles of glass, and either way costs the same; 2 with 4,380,
/// and the glass's own traversal is faster by 15 %; 7 with 37,860, by
/// 14 %. The threads of a group wait for the slowest, so a few rays among
/// many panes cost their whole group.
fn glass_apart(apart: bool, weighed: f64, passed: f64) -> bool {
    weighed > passed * if apart { GLASS_ALONG_UNDER } else { GLASS_APART_FROM }
}

const GLASS_APART_FROM: f64 = 1.0;
const GLASS_ALONG_UNDER: f64 = 0.4;

/// What the counted rays of one kind (the view's rays to the sun, the lamps',
/// the sun's further rays) met over the
/// last readings, each weighing 49 fiftieths of the one after it (the
/// counted tiles change each frame, and few of them hold most of the
/// panes), and the choice they led to.
#[derive(Clone, Copy, Debug)]
struct GlassMet {
    rays: f64,
    passed: f64,
    weighed: f64,
    apart: bool,
    /// Frames since the choice last changed: it holds for `HOLD` at least.
    since: u32,
}

impl GlassMet {
    /// Fewer counted rays than this say nothing.
    const ENOUGH: f64 = 1024.0;
    const HOLD: u32 = 120;
    const KEPT: f64 = 0.98;

    const NEW: GlassMet = GlassMet {
        rays: 0.0,
        passed: 0.0,
        weighed: 0.0,
        apart: false,
        since: Self::HOLD,
    };

    /// A reading's counts (rt_shadows.wgsl `glass_tally`: the rays, those
    /// that passed, the panes they weighed, `GLASS_SLOTS` times).
    /// Whether the choice changed.
    fn add(&mut self, words: &[u32]) -> bool {
        let mut sums = [0u64; 3];
        for slot in words.as_chunks::<3>().0 {
            for (sum, word) in sums.iter_mut().zip(slot) {
                *sum += u64::from(*word);
            }
        }
        self.rays = Self::KEPT * self.rays + sums[0] as f64;
        self.passed = Self::KEPT * self.passed + sums[1] as f64;
        self.weighed = Self::KEPT * self.weighed + sums[2] as f64;
        let changes =
            self.rays >= Self::ENOUGH && self.since >= Self::HOLD && glass_apart(self.apart, self.weighed, self.passed) != self.apart;
        if changes {
            self.apart = !self.apart;
            self.since = 0;
        }
        changes
    }
}

/// How the sun's and the lamps' rays trace the glass: along with the opaque
/// faces, one traversal for both (rt_sun_ray.wgsl `sun_ray`, rt_lights.wgsl
/// `lamp_trace`), or in a traversal of its own where nothing stopped the
/// ray, whichever is the faster for what the rays meet ([`glass_apart`]),
/// chosen for each of three kinds of rays: the view's to the sun
/// (rt_shadows.wgsl), the lamps', and the further rays to the sun at sharp
/// shadows' edges and from translucent surfaces (rt_lights.wgsl), which
/// cross many more panes than the view's. The shaders count the rays of one
/// tile of 8 pixels in sixty-four, others each frame (rt_sun_ray.wgsl
/// `glass_tile_counts`), which always trace the glass along; the counts come
/// back a few frames late, without waiting on the GPU. Both ways meet the
/// same panes: the choice never changes the image.
struct GlassRays {
    /// The counts (rt_shadows.wgsl `glass_tally`): the sun's rays', then
    /// the lamps' and the sun's further rays' (rt_lights.wgsl
    /// `GLASS_LAMPS_AT`, `GLASS_MORE_AT`).
    counts: wgpu::Buffer,
    ring: Vec<(wgpu::Buffer, Arc<std::sync::atomic::AtomicU8>)>,
    next: usize,
    forced: GlassForced,
    sun: GlassMet,
    lamps: GlassMet,
    more: GlassMet,
    frame: u32,
    last: Option<bool>,
}

impl GlassRays {
    /// rt_shadows.wgsl and rt_lights.wgsl `GLASS_SLOTS`, three words each.
    const SLOTS: u64 = 8;
    const WORDS: u64 = 3 * Self::SLOTS;
    const BYTES: u64 = 3 * Self::WORDS * 4;

    fn new(device: &wgpu::Device) -> Self {
        let counts = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rt glass counts"),
            size: Self::BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ring = (0..3)
            .map(|_| {
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("rt glass counts read back"),
                    size: crate::readback::readback_size(Self::BYTES),
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                (buffer, Arc::new(std::sync::atomic::AtomicU8::new(FREE)))
            })
            .collect();
        static FORCED: OnceLock<GlassForced> = OnceLock::new();
        let forced = *FORCED.get_or_init(|| glass_named(std::env::var("AURORA_RT_GLASS").ok().as_deref()));
        if forced != GlassForced::Chosen {
            log::info!("rt shadows: the glass's traversal is forced: {forced:?} (AURORA_RT_GLASS)");
        }
        GlassRays {
            counts,
            ring,
            next: 0,
            forced,
            sun: GlassMet::NEW,
            lamps: GlassMet::NEW,
            more: GlassMet::NEW,
            frame: 0,
            last: None,
        }
    }

    /// Once a frame, before its passes: takes the counts that came back,
    /// sends last frame's to a free read back and empties them.
    fn frame(&mut self, encoder: &mut wgpu::CommandEncoder) {
        use std::sync::atomic::Ordering;
        self.frame = self.frame.wrapping_add(1);
        self.sun.since = self.sun.since.saturating_add(1);
        self.lamps.since = self.lamps.since.saturating_add(1);
        self.more.since = self.more.since.saturating_add(1);
        for (buffer, state) in &self.ring {
            match state.load(Ordering::Acquire) {
                WRITTEN => {
                    state.store(MAPPING, Ordering::Release);
                    let state = state.clone();
                    buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                        state.store(if r.is_ok() { MAPPED } else { FREE }, Ordering::Release);
                    });
                }
                MAPPED => {
                    let mut words = [0u32; 3 * Self::WORDS as usize];
                    if let Ok(data) = buffer.slice(..).get_mapped_range() {
                        words.copy_from_slice(bytemuck::cast_slice(&data[..Self::BYTES as usize]));
                    }
                    buffer.unmap();
                    state.store(FREE, Ordering::Release);
                    let (sun, rest) = words.split_at(Self::WORDS as usize);
                    let (lamps, more) = rest.split_at(Self::WORDS as usize);
                    for (met, words, whose) in [
                        (&mut self.sun, sun, "sun's"),
                        (&mut self.lamps, lamps, "lamps'"),
                        (&mut self.more, more, "sun's further"),
                    ] {
                        if met.add(words) {
                            log::info!(
                                "rt shadows: the glass on the {whose} rays now {} ({:.0} panes weighed and {:.0} rays that passed, of {:.0} counted)",
                                if met.apart { "has a traversal of its own" } else { "rides along" },
                                met.weighed,
                                met.passed,
                                met.rays
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        let (readback, state) = &self.ring[self.next];
        if state.load(Ordering::Acquire) == FREE {
            encoder.copy_buffer_to_buffer(&self.counts, 0, readback, 0, Self::BYTES);
            state.store(WRITTEN, Ordering::Release);
            self.next = (self.next + 1) % self.ring.len();
        }
        encoder.clear_buffer(&self.counts, 0, None);
        if self.forced == GlassForced::Alternate && self.last != Some(alt_even()) {
            self.last = Some(alt_even());
            log::info!(
                "rt shadows: glass alternation: now {}",
                if alt_even() { "along (as before)" } else { "the choice" }
            );
        }
        // (a forced way says what its rays meet, to compare the two)
        if self.forced != GlassForced::Chosen && self.frame.is_multiple_of(300) {
            for (met, whose) in [(&self.sun, "sun's"), (&self.lamps, "lamps'"), (&self.more, "sun's further")] {
                log::info!(
                    "rt shadows: glass counts, the {whose} rays: {:.0} counted, {:.0} passed, {:.0} panes weighed, the choice would be {}",
                    met.rays,
                    met.passed,
                    met.weighed,
                    if met.apart { "apart" } else { "along" }
                );
            }
        }
    }

    fn sun_way(&self, chosen: bool) -> bool {
        match self.forced {
            GlassForced::Chosen => chosen,
            GlassForced::Along | GlassForced::Lamps => false,
            GlassForced::Apart | GlassForced::Sun => true,
            GlassForced::Alternate => !alt_even() && chosen,
        }
    }

    /// Whether the glass has a traversal of its own on the view's rays to
    /// the sun, on the sun's further rays, and on the lamps'.
    fn sun_apart(&self) -> bool {
        self.sun_way(self.sun.apart)
    }

    fn more_apart(&self) -> bool {
        self.sun_way(self.more.apart)
    }

    fn lamps_apart(&self) -> bool {
        match self.forced {
            GlassForced::Chosen => self.lamps.apart,
            GlassForced::Along | GlassForced::Sun => false,
            GlassForced::Apart | GlassForced::Lamps => true,
            GlassForced::Alternate => !alt_even() && self.lamps.apart,
        }
    }
}

/// The instance flags that make a ray see a face's sides as the rasterizer
/// does, for the shadow rays' culling ([`Cull`]): a face drawn on both sides
/// is met from both, and a mirrored one keeps its front. A ray decides the
/// facing in the instance's own space, where the winding is the mesh's, so
/// a mirroring model needs the flip (the rt flags test, rt_flags_tests.rs).
fn facing(sides: u8) -> wgpu::TlasInstanceFlags {
    let mut f = wgpu::TlasInstanceFlags::empty();
    if sides & SIDE_DOUBLE != 0 {
        f |= wgpu::TlasInstanceFlags::TRIANGLE_FACING_CULL_DISABLE;
    }
    if sides & SIDE_MIRRORED != 0 {
        f |= wgpu::TlasInstanceFlags::TRIANGLE_FLIP_FACING;
    }
    f
}

/// Whether a face is a skeleton's (an avatar's, what it wears, an animated
/// object's): its world positions exist only once posed.
fn is_posed(object: &CullObject, rf: u32) -> bool {
    object_posed(object) || rf & (flags::SKINNED | flags::ANCHORED | flags::LIP_SYNC) != 0
}

fn object_posed(object: &CullObject) -> bool {
    object.flags & (object_flags::AVATAR | object_flags::RIGGED | object_flags::POSED) != 0 || object.anchor != 0
}

/// Whether an object changed in a way the tracing of its faces follows
/// ([`PoseTracker::look`]): it is there or not, a HUD's, hidden, posed, or
/// its sphere moved while it is placed (a posed one's moves each frame, and
/// is not read).
fn object_differs(a: &CullObject, b: &CullObject) -> bool {
    let read = object_flags::ACTIVE | object_flags::HUD | object_flags::HIDDEN;
    (a.flags ^ b.flags) & read != 0 || object_posed(a) != object_posed(b) || (a.sphere != b.sphere && !object_posed(b))
}

/// Whether a placed face of `triangles` triangles in `cell` is traced, and
/// whether its move would show at once, by its object's sphere (the
/// terrain: always). `kept` says it is traced now.
fn weigh(object: Option<&CullObject>, triangles: u32, cell: u64, camera: glam::Vec3, far: f32, kept: bool) -> (bool, bool) {
    let Some(o) = object else {
        return (true, true);
    };
    let ease = if kept { KEEP } else { 1.0 };
    let distance = glam::Vec3::new(o.sphere[0], o.sphere[1], o.sphere[2]).distance(camera);
    let radius = o.sphere[3];
    let weighed = if triangles <= MERGED_TRIANGLES {
        // (from the cell's nearest corner: no further than the face)
        size_step(cell_centre(cell).distance(camera) - CELL * 0.87)
    } else {
        distance
    };
    (
        distance - radius < far * ease && radius * ease >= SMALL * weighed,
        distance - radius < NEAR || radius >= NEAR_SIZE * distance,
    )
}

/// What a look at a face reads.
struct World<'a> {
    records: &'a RecordStore,
    objects: &'a GpuTable<CullObject>,
    camera: glam::Vec3,
    far: f32,
    frame: u64,
}

impl World<'_> {
    fn object(&self, face: &CullFace) -> Option<&CullObject> {
        match face.object {
            NO_OBJECT => None,
            object => self.objects.get(object as usize),
        }
    }
}

impl PoseTracker {
    /// Looks at face `id`: whether it is one to trace (the opaque,
    /// alpha-masked and blended faces of the terrain and of the objects
    /// that are no HUD and not hidden), a skeleton's or a placed one, and where.
    fn look(&mut self, id: usize, w: &World) {
        if self.placed.seen(id, w.frame) {
            return;
        }
        self.spent[2] += 1;
        let was = self.placed.skeleton(id);
        let found = match (w.records.faces.get(id), w.records.get(id as u32)) {
            (Some(face), Some(record)) if face.index_count >= 3 && face.base_vertex >= 0 => Ok((face, record)),
            (Some(_), Some(_)) => Err(NO_GEOMETRY),
            _ => Err(SLOT_FREED),
        };
        let (face, record) = match found {
            Ok(found) => found,
            Err(why) => {
                self.leave(was, id);
                self.by_object.set(id, NO_OBJECT);
                self.placed.absent(id, w.frame, why);
                return;
            }
        };
        self.by_object.set(id, face.object);
        let rf = record.flags[0];
        let object = w.object(face);
        let traced = match object {
            None => face.object == NO_OBJECT && rf & flags::TERRAIN != 0,
            Some(object) => {
                let solid = matches!(face.bits & pass::BITS, pass::OPAQUE | pass::OPAQUE_2S | pass::MASK | pass::MASK_2S)
                    && rf & flags::ALPHA_BLEND == 0;
                let glass = face.bits & pass::BITS == pass::BLEND && rf & flags::ALPHA_BLEND != 0;
                object.flags & object_flags::ACTIVE != 0
                    && object.flags & (object_flags::HUD | object_flags::HIDDEN) == 0
                    && (solid || glass)
            }
        };
        let swaps = !ab_level_off();
        let (place, shape) = (place_of(&record.model), shape_of(face, swaps));
        if !traced {
            self.leave(was, id);
            self.placed.other(id, w.frame, place, shape, NOT_TRACED, 0);
            return;
        }
        // an object that changes its level of detail is drawn as both for a
        // quarter of a second, each pixel showing one: a ray meets one too
        let fade = if swaps { fade_of(record) } else { 0 };
        if fade == DrawRecord::LOD_FADE_OUT {
            self.leave(was, id);
            self.placed.leaves(id, w.frame, place, shape);
            return;
        }
        if object.is_some_and(|o| is_posed(o, rf)) {
            let key = record.flags[1];
            // (how it is posed and tested is part of what it is)
            let shape =
                shape ^ (rf & (flags::ALPHA_MASK | flags::ALPHA_BLEND | flags::SKINNED | flags::ANCHORED)).wrapping_mul(0x9e37_79b1);
            let same = was == Some(key) && self.placed.is(id, place, shape);
            self.placed.other(id, w.frame, place, shape, POSED, key);
            if was != Some(key) {
                self.leave(was, id);
                let ids = &mut self.skeletons.entry(key).or_default().ids;
                if let Err(at) = ids.binary_search(&(id as u32)) {
                    ids.insert(at, id as u32);
                }
            }
            if !same && let Some(s) = self.skeletons.get_mut(&key) {
                s.dirty = true;
            }
            return;
        }
        self.leave(was, id);
        let cell = cell_of(&record.model);
        let (kept, near) = weigh(object, face.index_count / 3, cell, w.camera, w.far, self.placed.kept(id));
        let sides = sides_of(face, record);
        self.placed
            .visit(id, w.frame, place, shape, cell, kept, near, rf & flags::ALPHA_MASK == 0, sides);
        if fade == DrawRecord::LOD_FADE_IN {
            let leaving = |&other: &usize| w.records.get(other as u32).is_some_and(|r| fade_of(r) == DrawRecord::LOD_FADE_OUT);
            let faces = self.by_object.faces(face.object).filter(leaving);
            self.placed.follows(id, w.frame, faces);
        }
    }

    /// Face `id` is no longer `skeleton`'s.
    fn leave(&mut self, skeleton: Option<u32>, id: usize) {
        if let Some(s) = skeleton.and_then(|key| self.skeletons.get_mut(&key)) {
            if let Ok(at) = s.ids.binary_search(&(id as u32)) {
                s.ids.remove(at);
            }
            s.dirty = true;
        }
    }

    /// Weighs placed face `id` again, for where the eye is now.
    fn weigh(&mut self, id: usize, w: &World) {
        let (Some(cell), Some(face)) = (self.placed.cell(id), w.records.faces.get(id)) else {
            return;
        };
        let (kept, near) = weigh(w.object(face), face.index_count / 3, cell, w.camera, w.far, self.placed.kept(id));
        self.placed.weigh(id, w.frame, kept, near);
    }
}

/// The faces to trace this frame, from the records and the culling tables
/// the main thread keeps: the placed ones by their record, the skeletons'
/// posed. `palettes` is what the GPU's joint palettes hold and `written`
/// the entries written since the last frame (taken), `camera` the eye,
/// `far` the distance the shadows cover: a placed face further than
/// that (by [`FAR_MARGIN`]) or too small to cast a shadow that shows
/// ([`SMALL`]) is left out. `shifted` says the world's origin moved since
/// the last frame.
///
/// A region has a hundred thousand faces and this runs on the main thread:
/// a frame looks at the faces whose record, geometry or object changed
/// since the last one (the tables tell: `RecordStore::take_changed`,
/// `GpuTable::take_touched`), weighs the placed ones again when the eye
/// moved ([`EYE_STEP`]), and looks at every face in turn over [`SWEEP`]
/// frames. Looking at each face on each frame took 3 ms on a busy region.
/// `ceiling`: [`posed_ceiling`] of the device.
#[allow(clippy::too_many_arguments)]
pub(crate) fn gather(
    records: &mut RecordStore,
    cull: &mut CullTables,
    palettes: &[[[f32; 4]; 4]],
    written: &mut Vec<std::ops::Range<usize>>,
    camera: glam::Vec3,
    far: f32,
    shifted: bool,
    ceiling: u64,
    tracker: &mut PoseTracker,
    out: &mut Faces,
) {
    let started = std::time::Instant::now();
    tracker.frame += 1;
    let frame = tracker.frame;
    let far = far.max(16.0) * FAR_MARGIN;
    // (both: each starts being followed)
    let followed = records.watch_changes() & cull.objects.watch(object_differs);
    tracker.changed.clear();
    records.take_changed(&mut tracker.changed);
    tracker.objects.clear();
    cull.objects.take_touched(&mut tracker.objects);
    merge(written);
    if shifted {
        tracker.placed.rebase(frame);
        tracker.by_object = ByObject::default();
        tracker.skeletons.clear();
        tracker.movers_were.clear();
        tracker.still = Arc::default();
        tracker.cells = Arc::default();
        tracker.set += 1;
        tracker.rebases += 1;
    }
    // a top level's custom index holds 24 bits, one of them the merged
    // cells' (rt_common.wgsl `hit_of`)
    let faces = records.faces.len().min(1 << 23);
    tracker.placed.begin(faces);
    let world = World {
        records,
        objects: &cull.objects,
        camera,
        far,
        frame,
    };
    if !followed || shifted {
        // what changed is not known: every face
        for id in 0..faces {
            tracker.look(id, &world);
        }
        (tracker.weighed_at, tracker.far, tracker.owed) = (camera, far, 0);
    } else {
        let changed = std::mem::take(&mut tracker.changed);
        for &id in changed.iter().filter(|&&id| (id as usize) < faces) {
            tracker.look(id as usize, &world);
        }
        tracker.changed = changed;
        let mut ids = std::mem::take(&mut tracker.scratch);
        for &object in &tracker.objects {
            ids.extend(tracker.by_object.faces(object).filter(|&id| id < faces));
        }
        for id in ids.drain(..) {
            tracker.look(id, &world);
        }
        tracker.scratch = ids;
        for _ in 0..faces.div_ceil(SWEEP) {
            tracker.sweep = (tracker.sweep + 1) % faces;
            tracker.look(tracker.sweep, &world);
        }
        if camera.distance(tracker.weighed_at) > EYE_STEP || far != tracker.far {
            (tracker.weighed_at, tracker.far, tracker.owed) = (camera, far, faces);
        }
        let turn = faces.div_ceil(WEIGH_FRAMES).min(tracker.owed);
        tracker.owed -= turn;
        for _ in 0..turn {
            tracker.cursor = (tracker.cursor + 1) % faces;
            tracker.weigh(tracker.cursor, &world);
        }
    }
    let records = world.records;
    // the still set, on the frames it changes
    if tracker.placed.decide(frame) {
        let set_started = std::time::Instant::now();
        let placed = &tracker.placed;
        let mut large = Vec::new();
        tracker.small.clear();
        for id in 0..faces {
            let (Some((cell, mark, opaque, sides)), Some(face)) = (placed.held(id), records.faces.get(id)) else {
                continue;
            };
            // (a mirrored face is rare: it keeps its own instance, whose
            // flag keeps its front, [`Cell::double`]; glass too, for its
            // instance's mask)
            if face.index_count / 3 > MERGED_TRIANGLES || sides & (SIDE_MIRRORED | SIDE_GLASS) != 0 {
                if let Some(record) = records.get(id as u32) {
                    large.push(instance_of(id, face, record));
                }
                continue;
            }
            // (its cell and whether it is opaque as its last look found
            // them: a still face's record is not read)
            tracker.small.push(Small {
                cell,
                mark,
                double: sides & SIDE_DOUBLE != 0,
                face: Posed {
                    record: id as u32,
                    base_vertex: face.base_vertex as u32,
                    first_index: face.first_index,
                    index_count: whole_triangles(face.index_count),
                    opaque,
                    strands: false,
                },
            });
        }
        tracker.still = Arc::new(large);
        tracker.cells = Arc::new(cells_of(&mut tracker.small, &tracker.cells));
        tracker.set += 1;
        tracker.spent[1] += set_started.elapsed().as_micros() as u64;
    }
    out.still = tracker.still.clone();
    out.cells = tracker.cells.clone();
    out.set = tracker.set;
    out.rebased = tracker.rebases;
    out.eye = camera.to_array();
    out.why = tracker.placed.why;
    out.moving.clear();
    let moving = std::mem::take(&mut tracker.placed.moving);
    out.moving.extend(moving.iter().filter_map(|&id| {
        let (face, record) = (records.faces.get(id as usize)?, records.get(id)?);
        tracker
            .placed
            .emits(id, face.index_count / 3 <= MERGED_TRIANGLES)
            .then(|| instance_of(id as usize, face, record))
    }));
    tracker.placed.moving = moving;
    out.steps.clear();
    out.steps
        .extend(out.moving.iter().map(|i| match tracker.movers_were.get(&i.record) {
            Some(then) => Motion::between(&glam::Mat4::from_cols_array_2d(then), &glam::Mat4::from_cols_array_2d(&i.model)),
            None => Motion::UNKNOWN,
        }));
    tracker.movers_were.clear();
    tracker.movers_were.extend(out.moving.iter().map(|i| (i.record, i.model)));
    for s in tracker.skeletons.values_mut().filter(|s| s.dirty) {
        let ids = std::mem::take(&mut s.ids);
        s.read(ids.iter().filter_map(|&id| {
            let (face, record) = (records.faces.get(id as usize)?, records.get(id)?);
            let rf = record.flags[0];
            let face = Posed {
                record: id,
                base_vertex: face.base_vertex as u32,
                first_index: face.first_index,
                index_count: whole_triangles(face.index_count),
                opaque: rf & flags::ALPHA_MASK == 0 && !is_glass(record),
                strands: is_glass(record),
            };
            Some((face, record.model, rf))
        }));
        s.ids = ids;
    }
    out.posed.clear();
    out.groups.clear();
    // the skeletons whose levels the render thread could not make or build
    // (rt_levels.rs): posed again, as never built
    let lost = crate::rt_levels::take_lost();
    if lost.all || !lost.keys.is_empty() {
        for (key, s) in tracker.skeletons.iter_mut() {
            if lost.all || lost.keys.contains(key) {
                s.built = false;
            }
        }
    }
    let budget = pose_budget(ceiling);
    let ceiling = ceiling_at(frame, pose_every(), ceiling);
    choose_rebuilds(palettes, written, camera, tracker.own, ceiling, budget, &mut tracker.skeletons, out);
    out.fibers = fiber_places(&tracker.skeletons, palettes, camera);
    let movers = &mut tracker.movers;
    movers.clear();
    for (face, motion) in out.moving.iter().zip(&out.steps) {
        movers.face(&glam::Mat4::from_cols_array_2d(&face.model), *motion);
    }
    for group in &out.groups {
        let Some(s) = tracker.skeletons.get(&group.key).filter(|s| s.first & flags::SKINNED != 0) else {
            continue;
        };
        let radius = s
            .ids
            .first()
            .and_then(|&id| records.faces.get(id as usize))
            .filter(|face| face.object != NO_OBJECT)
            .and_then(|face| cull.objects.get(face.object as usize))
            .map_or(FIGURE_RADIUS, |object| object.sphere[3]);
        movers.figure(s.origin(group.key, palettes), radius, group.motion);
    }
    out.movers = movers.table(camera);
    written.clear();
    tracker.spent[0] += started.elapsed().as_micros() as u64;
    out.spent = tracker.spent;
}

impl PoseTracker {
    /// How far the avatar of the palette that starts at `base` stands from
    /// where its levels that wait were built (m): 0 when none waits,
    /// infinite when one was never built.
    pub(crate) fn behind(&self, base: u32, palettes: &[[[f32; 4]; 4]]) -> f32 {
        self.skeletons
            .range(base..base + crate::types::PALETTE_STRIDE)
            .filter(|(_, s)| s.waited > 0)
            .map(|(&key, s)| if s.built { s.lag(key, palettes) } else { f32::INFINITY })
            .fold(0.0, f32::max)
    }
}

/// Sorts `ranges` and joins those that touch.
pub(crate) fn merge(ranges: &mut Vec<std::ops::Range<usize>>) {
    ranges.sort_unstable_by_key(|r| r.start);
    let mut kept = 0;
    for i in 1..ranges.len() {
        if ranges[i].start <= ranges[kept].end {
            ranges[kept].end = ranges[kept].end.max(ranges[i].end);
        } else {
            kept += 1;
            ranges[kept] = ranges[i].clone();
        }
    }
    ranges.truncate(kept + 1);
}

/// How pressing an avatar's new levels are: more the longer it waited, and
/// more for a near one than for a far one. One that keeps moving is so
/// built again about as often as it is near, and none waits for ever.
fn pressing(distance: f32, waited: u32) -> f32 {
    (1 + waited) as f32 / distance.max(1.0)
}

/// An avatar (or an animated object) whose levels must be built again: its
/// skeleton and what it wears on its attachment points, which share its
/// palette's entries and are built in the same frame, so no hat takes its
/// wearer's turn nor leaves its head.
struct Unit {
    slot: u32,
    /// Of the nearest of its skeletons, the one that waited longest, and
    /// all of them.
    distance: f32,
    waited: u32,
    triangles: u64,
}

/// Picks the skeletons built again this frame: new ones, those whose faces
/// changed, and those whose vertices drifted past what a shadow shows, by
/// avatar ([`Unit`]). Ours always (`own`, its palette's first entry), or
/// the nearest when ours has none to build, then the most pressing within
/// [`REBUILD_TRIANGLES`], the first of them whatever its size. In a crowd
/// the nearest to the eye was often another (one walking by, one standing
/// between the eye and us), and our own shadow's pose waited its turn
/// (beta8). Taken
/// nearest first within the budget, an avatar of more triangles than it
/// that walked behind anything that moved too (the hat it wore, nearer the
/// eye) was left out at every frame, and its shadow stayed where it had
/// stood. Lists them all. The nearest is built whole whatever a frame
/// poses, up to `ceiling` vertices ([`posed_ceiling`]): one past it is never
/// built, and counted as waiting, and the next nearest takes its place.
/// `written` is the palettes' entries written since the last frame, in
/// order and apart ([`merge`]): only those are read, the other joints are
/// as they were last measured (a skeleton's are 277 matrices, a crowd's
/// megabytes, and each skeleton's anchor is written every frame).
fn choose_rebuilds(
    palettes: &[[[f32; 4]; 4]],
    written: &[std::ops::Range<usize>],
    camera: glam::Vec3,
    own: Option<u32>,
    ceiling: u64,
    budget: u64,
    skeletons: &mut BTreeMap<u32, Skeleton>,
    out: &mut Faces,
) {
    let stride = crate::types::PALETTE_STRIDE as usize;
    let joints_of = |key: u32| {
        palettes
            .get(key as usize..(key as usize + stride).min(palettes.len()))
            .unwrap_or(&[])
    };
    skeletons.retain(|_, s| !s.faces.is_empty());
    // the skeletons that must be built again, in their order, and their
    // avatars
    let mut must: Vec<u32> = Vec::new();
    let mut units: Vec<Unit> = Vec::new();
    let mut next = 0;
    for (&key, s) in skeletons.iter_mut() {
        let distance = s.origin(key, palettes).distance(camera);
        let allowed = drift_allowed(distance);
        let joints = joints_of(key);
        let first = key as usize;
        while written.get(next).is_some_and(|w| w.end <= first) {
            next += 1;
        }
        if s.joints.len() != joints.len() {
            s.drifted = f32::INFINITY;
        }
        // (its anchor's moves are followed, [`Skeleton::follow`])
        let posing = s.posing(joints.len());
        let mut at = next;
        while s.drifted <= allowed
            && let Some(w) = written.get(at).filter(|w| w.start < first + joints.len())
        {
            let (a, b) = (w.start.max(first) - first, w.end.min(first + joints.len()) - first);
            for part in &posing {
                let (a, b) = (a.max(part.start), b.min(part.end));
                if a < b {
                    s.drifted = s.drifted.max(joint_drift(&s.joints[a..b], &joints[a..b], allowed));
                }
            }
            at += 1;
        }
        if !s.built || s.moved > allowed || s.drifted > allowed {
            must.push(key);
            let slot = key / stride as u32;
            let triangles: u64 = s.faces.iter().map(|f| f.index_count as u64 / 3).sum();
            match units.last_mut().filter(|u| u.slot == slot) {
                Some(u) => {
                    u.distance = u.distance.min(distance);
                    u.waited = u.waited.max(s.waited);
                    u.triangles += triangles;
                }
                None => units.push(Unit {
                    slot,
                    distance,
                    waited: s.waited,
                    triangles,
                }),
            }
        }
    }
    units.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    // ours first, whoever stands nearer the eye (a passer-by, a pet)
    if let Some(at) = own.and_then(|base| units.iter().position(|u| u.slot == base / stride as u32)) {
        units[..=at].rotate_right(1);
    }
    let mut slots: Vec<u32> = Vec::new();
    if let Some(at) = units.iter().position(|u| u.triangles * 3 <= ceiling) {
        // (those nearer are past the ceiling, and past `room` below)
        let nearest = units.remove(at);
        let rest = &mut units[..];
        slots.push(nearest.slot);
        // (stable: the nearer of two as pressing)
        rest.sort_by(|a, b| pressing(b.distance, b.waited).total_cmp(&pressing(a.distance, a.waited)));
        // (what the render thread poses in a frame, `Poser::pose`: a level
        // past it would not be built, nor asked for again)
        let budget = budget.max(POSED_VERTICES);
        let room = (budget / 3).saturating_sub(nearest.triangles);
        // (what the budget holds past the least goes to the others)
        let others = REBUILD_TRIANGLES + (budget - POSED_VERTICES) / 3;
        let mut triangles = 0u64;
        for u in rest.iter() {
            if triangles + u.triangles > room || (triangles > 0 && triangles + u.triangles > others) {
                continue;
            }
            triangles += u.triangles;
            slots.push(u.slot);
        }
    }
    slots.sort_unstable();
    let chosen: Vec<u32> = must
        .iter()
        .copied()
        .filter(|key| slots.binary_search(&(key / stride as u32)).is_ok())
        .collect();
    (out.waiting, out.waited, out.behind, out.late) = (0, 0, 0.0, None);
    for &key in &must {
        let Some(s) = skeletons.get_mut(&key) else {
            continue;
        };
        if chosen.binary_search(&key).is_ok() {
            s.waited = 0;
            continue;
        }
        s.waited += 1;
        out.waiting += 1;
        out.waited = out.waited.max(s.waited);
        if s.built {
            out.behind = out.behind.max(s.lag(key, palettes));
            let distance = s.origin(key, palettes).distance(camera);
            out.late = Some(out.late.map_or(distance, |nearest| nearest.min(distance)));
        }
    }
    for (&key, s) in skeletons.iter_mut() {
        let rebuild = chosen.binary_search(&key).is_ok();
        let first = out.posed.len() as u32;
        // how its level moved since last frame, with its anchor, and its
        // pose with the level built again
        let anchor = s.anchor(key, palettes);
        let mut motion = match (&s.anchor_was, &anchor) {
            (Some(then), Some(now)) => Motion::between(then, now),
            _ => Motion::default(),
        };
        s.anchor_was = anchor;
        let jump = if rebuild { s.jump(joints_of(key)) } else { 0.0 };
        motion.pace = motion.pace.max(s.paced(jump));
        if rebuild {
            out.posed.extend_from_slice(&s.faces);
            s.built = true;
            s.joints.clear();
            s.joints.extend_from_slice(joints_of(key));
            s.built_models.clone_from(&s.models);
            s.built_at = s.origin(key, palettes);
            s.built_anchor = s.anchor(key, palettes);
            (s.moved, s.drifted) = (0.0, 0.0);
        }
        out.groups.push(PosedGroup {
            key,
            first,
            count: if rebuild { s.faces.len() as u32 } else { 0 },
            vertices: s.vertices,
            faces: s.hash,
            rebuild,
            place: if rebuild {
                IDENTITY
            } else {
                row_major(&s.follow(key, palettes).to_cols_array_2d())
            },
            motion,
        });
    }
}

/// The pass's constants (must match `Params` in rt_shadows.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct ParamsU {
    pub world_from_clip: [[f32; 4]; 4],
    pub camera: [f32; 4],
    pub light: [f32; 4],
    pub screen: [f32; 4],
    pub mode: [f32; 4],
    pub soft: [f32; 4],
}

/// The tangent of the radius of the sun's or the moon's disc as the traced
/// shadows take it: half a degree, about twice the real one, so a
/// penumbra is a centimetre wide per 60 cm from what casts it (the Legacy
/// Viewer's shadow maps are blurred wider than the real sun's too).
const SUN_DISC_TAN: f32 = 0.0087;

/// Bytes of an arena vertex (`types::Vertex`), its position first.
const VERTEX_BYTES: u64 = std::mem::size_of::<crate::types::Vertex>() as u64;
/// The most vertices a face's u16 indices reach past its first.
const FACE_VERTICES: u64 = 1 << 16;
/// Triangles of bottom levels built in one frame: the others wait (and their
/// faces are not traced) until a later frame.
const BUILD_TRIANGLES: u64 = 1 << 20;
/// Bottom levels a frame may make, whatever their triangles: the faces of
/// a region that comes or goes are tens of thousands of small ones. How
/// many of them it does make, [`BUILD_TIME`] says.
const BUILD_LEVELS: usize = 512;
/// The time a frame gives to making the bottom levels it chose: one costs
/// the render thread 2 to 11 microseconds, and a hundred now and then (350
/// of them took a frame 4 ms). Those it has no time for wait, as those
/// past the other budgets do ([`unmade`]).
const BUILD_TIME: std::time::Duration = std::time::Duration::from_micros(500);

/// Whether a frame that already builds `levels` bottom levels of
/// `triangles` in all has room for one more of `more` triangles (the first
/// always has).
fn build_room(levels: usize, triangles: u64, more: u64) -> bool {
    levels < BUILD_LEVELS && (triangles == 0 || triangles + more <= BUILD_TRIANGLES)
}

/// Takes back the bottom levels a frame chose (`new`: the key, its size,
/// whether the still set holds it) and had no time to make, those after
/// the `made` first: the still set's return to `queue` in their order (the
/// next one last), the others are chosen again by their moving faces.
/// Returns their triangles, and how many of them are moving faces' alone.
fn unmade<S>(new: &mut Vec<(Key, S, bool)>, made: usize, queue: &mut Vec<Key>, index: &mut HashMap<Key, usize>) -> (u64, usize) {
    let (mut triangles, mut moving) = (0, 0);
    for (key, _, held) in new.drain(made..).rev() {
        triangles += key.index_count as u64 / 3;
        index.remove(&key);
        if held {
            queue.push(key);
        } else {
            moving += 1;
        }
    }
    (triangles, moving)
}
/// Posed vertices of the merged cells whose levels are made in one frame,
/// the nearest first (the nearest is always made): the others keep the
/// level of an earlier set, or wait for theirs.
const MERGED_VERTICES: u64 = 3 << 17;
/// The bit of a top level's custom index that says a merged cell's level:
/// the rest is where its table starts ([`cell_table`], rt_common.wgsl `hit_of`).
const MERGED: u32 = 1 << 23;
/// Frames a bottom level no face used is kept.
const KEEP_FRAMES: u64 = 600;
/// Frames between two sweeps of the bottom levels no face uses.
const SWEEP_EVERY: u64 = 64;
/// Frames a bottom level nothing uses any more is held before its release:
/// the top levels and the frames still drawn let go of it first, so that
/// it ends when the frame has the time ([`RELEASE_TIME`]) and not all at
/// once inside a build or a submit.
const RETIRE_FRAMES: u64 = 8;
/// The time a frame gives to releasing retired bottom levels: one costs
/// the render thread 1 to 4 microseconds, and a region left behind has
/// thousands (their sweep took a frame 3 ms).
const RELEASE_TIME: std::time::Duration = std::time::Duration::from_micros(250);
/// Frames between two builds of the scene's top level while bottom levels
/// of its faces still wait for the frames' budget: it is built once more
/// when the last one is, and now and then on the way so that a region
/// that loads shows its shadows as they come.
const CATCH_UP: u64 = 8;
/// How far a ray goes (m).
const REACH: f32 = 512.0;

/// The masks' format (the sun's shadow and the lights' share, the sun's ray
/// image and the glass's): 16-bit floats. The dark end of a soft shadow
/// holds a few thousandths of the sun, over a shade that is itself a few
/// thousandths of it, and 8 bits' steps of 1/255 showed there as dots as
/// bright as the shade itself.
const RESULT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The posed vertices (one per index) every card poses in a frame, and the
/// most where its time is not measured or has none to spare
/// ([`pose_budget`]): the faces past the frame's budget are left out. The
/// nearest avatar alone may pass it ([`posed_ceiling`]).
const POSED_VERTICES: u64 = 1 << 22;
/// The most posed vertices of the nearest avatar when it alone passes
/// [`POSED_VERTICES`]: 5.6 million triangles, a posed buffer of 256 MB.
const NEAREST_VERTICES: u64 = 1 << 24;
/// Frames the posed buffer keeps the room a heavy nearest avatar took
/// after it was last posed (ten seconds at 60 frames a second).
const HEAVY_KEPT: u64 = 600;
/// Bytes of a posed vertex (a vec4 of f32).
const POSED_BYTES: u64 = 16;

/// A posed face of the pose pass (must match `Face` in rt_pose.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PoseFace {
    record: u32,
    base_vertex: u32,
    first_index: u32,
    index_count: u32,
    out_offset: u32,
    _pad: [u32; 3],
}

/// The pose pass's constants (must match `Params` in rt_pose.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PoseParams {
    counts: [u32; 4],
}

/// The most posed vertices the nearest avatar is built with. It is posed
/// whole whatever a frame's budget: the traced shadows take the shadow
/// maps' place, so an avatar left out casts no shadow at all, and the
/// nearest one's is the shadow looked at. Up to [`NEAREST_VERTICES`] and to
/// what the device holds in one buffer (a power of two, as the posed
/// buffer's size is).
pub(crate) fn posed_ceiling(limits: &wgpu::Limits) -> u64 {
    let held = limits.max_buffer_size.min(limits.max_storage_buffer_binding_size) / POSED_BYTES;
    held.checked_ilog2()
        .map_or(0, |bits| 1 << bits)
        .clamp(POSED_VERTICES, NEAREST_VERTICES)
}

/// The indices of a face's whole triangles. Every posed face has that many
/// posed vertices, so each starts on a triangle among them: the pose pass
/// writes a triangle a thread, from its first vertex (rt_pose.wgsl).
fn whole_triangles(index_count: u32) -> u32 {
    index_count - index_count % 3
}

/// Where each skeleton built again this frame starts in the posed vertices
/// (`offsets`) and its faces (`table`): every one `choose_rebuilds` chose,
/// which holds a frame's within its budget ([`pose_budget`]) but for the
/// nearest avatar, whole up to `ceiling`. Returns the vertices posed.
fn place_groups(faces: &Faces, ceiling: u64, offsets: &mut Vec<(usize, u32)>, table: &mut Vec<PoseFace>) -> u64 {
    let mut total = 0u64;
    for (g, group) in faces.groups.iter().enumerate() {
        if !group.rebuild || total + group.vertices as u64 > ceiling {
            continue;
        }
        let run = faces
            .posed
            .get(group.first as usize..(group.first + group.count) as usize)
            .unwrap_or(&[]);
        offsets.push((g, total as u32));
        for f in run {
            table.push(PoseFace {
                record: f.record,
                base_vertex: f.base_vertex,
                first_index: f.first_index,
                index_count: f.index_count,
                out_offset: total as u32,
                _pad: [0; 3],
            });
            total += f.index_count as u64;
        }
    }
    total
}

/// The pose pass and what it writes: the posed vertices of the skeletons
/// built again this frame, their bottom levels, and a top level of them all.
struct Poser {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    params: wgpu::Buffer,
    faces: Option<wgpu::Buffer>,
    vertices: Option<wgpu::Buffer>,
    /// The records of the top level's skeletons' faces, in its order
    /// (rt_common.wgsl `posed_records`).
    records: wgpu::Buffer,
    record_list: Vec<u32>,
    record_scratch: Vec<u32>,
    /// Each skeleton's bottom level, by its palette's first entry.
    levels: HashMap<u32, Level>,
    /// A top level of its own: built again on the frames a skeleton was,
    /// while the scene's stands as long as nothing in it moves.
    tlas: Option<wgpu::Tlas>,
    /// The skeletons the top level holds, in its order, where it places
    /// their levels ([`PosedGroup::place`]), and the moving placed faces
    /// after them.
    placed: Vec<(u32, [f32; 12])>,
    /// Whether the top level was filled with `hair` taken out
    /// ([`ab_hair_off`]).
    bald: bool,
    movers: usize,
    /// The slots of the top level its last build filled.
    filled: usize,
    /// Where each skeleton built this frame starts in the posed vertices,
    /// and each merged cell posed this frame after them.
    offsets: Vec<(usize, u32)>,
    baked: Vec<u32>,
    table: Vec<PoseFace>,
    frame: u64,
    /// [`posed_ceiling`] of the device, and the last frame that posed more
    /// than [`POSED_VERTICES`] (a heavy nearest avatar).
    ceiling: u64,
    heavy: u64,
}

/// A skeleton's bottom levels: its solid faces', then its strands'
/// ([`Posed::strands`]), which only some shadow rays meet, or the one it has.
struct Level {
    parts: Vec<Part>,
    /// The hash of the faces they were made for.
    faces: u64,
    used: u64,
}

/// One of a skeleton's bottom levels: a geometry per face, so a hit's
/// geometry index is its face (`records`).
struct Part {
    blas: wgpu::Blas,
    /// [`SOLID`] or [`STRANDS`].
    mask: u32,
    records: Vec<u32>,
    sizes: Vec<wgpu::BlasTriangleGeometrySizeDescriptor>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Key {
    base_vertex: i32,
    first_index: u32,
    index_count: u32,
    opaque: bool,
}

impl Key {
    fn of(i: &Instance) -> Self {
        Self {
            base_vertex: i.base_vertex,
            first_index: i.first_index,
            index_count: i.index_count,
            opaque: i.opaque,
        }
    }
}

struct Bottom {
    blas: wgpu::Blas,
    /// The last frame a moving face used it.
    used: u64,
    /// A face of the still set uses it.
    held: bool,
}

/// The render thread's time in [`RtShadows::encode`] since the last log.
#[derive(Default)]
struct Cpu {
    frames: u32,
    us: u64,
    most: u64,
    /// The frames a still set came, and their time.
    sets: u32,
    set_us: u64,
    slowest: Slowest,
}

/// The slowest frame of [`Cpu`]: its time by part (µs: the set and the
/// cells' posing, the bottom levels, the scene's level and the builds, the
/// moving and the posed faces, the trace), and what it made.
#[derive(Default, Debug, Clone, Copy, PartialEq)]
struct Slowest {
    parts: [u64; 5],
    set: bool,
    levels: usize,
    cells: usize,
    skeletons: usize,
    moving: usize,
}

/// A merged cell's bottom level, in world space ([`cell_geometries`]).
struct Merged {
    blas: wgpu::Blas,
    /// The version of the cell it was made for (`Cell::version`).
    version: u64,
    /// Its faces by their triangles ([`cell_table`]).
    table: Vec<u32>,
    /// A cell of the still set uses it; else the frame the last one did.
    held: bool,
    used: u64,
}

/// A moving placed face in the top level built each frame.
struct Mover<'a> {
    blas: &'a wgpu::Blas,
    transform: [f32; 12],
    motion: Motion,
    record: u32,
    flags: wgpu::TlasInstanceFlags,
    mask: u8,
}

/// The mask the shading reads in place of the contact shadows', and the
/// traced reflections SSR's composite reads.
pub(crate) struct Targets {
    size: (u32, u32),
    /// Which targets these are: a pass's history is the one it wrote to
    /// them, and new ones of the same size hold none (a photo's tiles are
    /// made one after the other, at one size).
    serial: u64,
    pub result: wgpu::TextureView,
    /// What the glass leaves of the traced sun's red, green and blue, 1
    /// where it meets none (rt_shadows.wgsl `out_glass`): the frame's
    /// binding 31 (common.wgsl `sun_glass`).
    pub glass: wgpu::TextureView,
    pub reflect: Option<ReflectTargets>,
    pub layer: LayerTargets,
    pub gi: Option<GiTargets>,
    pub lights: Option<LightTargets>,
}

/// The traced reflections' images (shaders/rt_reflect.wgsl), the three
/// SSR's composite reads and the glossy ones' history behind the last.
pub(crate) struct ReflectTargets {
    /// The mirror ray's reflection: rgb, and on a hit 1 plus its surface's
    /// distance from the eye. Two: this frame's, which the view reads
    /// (`RtShadows::mirror_written`), and last frame's, the memory of the
    /// pixels whose normal turns fast (rt_reflect.wgsl `mirror_kept`).
    pub sharp: [wgpu::TextureView; 2],
    /// The base colour of the metal pixels (`base_under`).
    pub base: wgpu::TextureView,
    /// The glossy reflection at the full resolution: rgb, and its cover.
    pub gloss: wgpu::TextureView,
    half: (u32, u32),
    /// The glossy reflection's history at half resolution, its denoiser
    /// guide and its cover (two of each: one read while the other is
    /// written).
    color: [wgpu::TextureView; 2],
    guide: [wgpu::TextureView; 2],
    cover: [wgpu::TextureView; 2],
    /// The denoiser's two images, and its first pass, kept: next frame's
    /// history takes its light from it.
    ping: [wgpu::TextureView; 2],
    fed: wgpu::TextureView,
    /// How far each pixel's reflection ray went, for DLSS Ray Reconstruction
    /// (rt_reflect.wgsl `out_hit`): a single pixel unless `told`, nothing
    /// is written to it then. And the glossy rays' own at half resolution
    /// (one over it, `out_reach`), kept from frame to frame as their cover
    /// is: their history is read where their image was by it
    /// (`image_back`).
    pub hit: wgpu::TextureView,
    reach: [wgpu::TextureView; 2],
    /// The mean luminance of a glossy pixel's last few frames, beside its
    /// history: a surface that moves keeps the long one while the two agree
    /// (rt_history.wgsl `settled_frames`).
    fast: [wgpu::TextureView; 2],
    /// Ray Reconstruction draws the frame and reads `hit`
    /// (`RenderSettings::rr_guides`).
    pub told: bool,
}

/// The traced point lights' share (two: one read while the other is
/// written), and the sun's mask before the share joins it.
pub(crate) struct LightTargets {
    share: [wgpu::TextureView; 2],
    /// The means of the lamps' share and of the sun's over each pixel's
    /// last few frames, beside the history (rt_lights.wgsl `calm_frames`).
    fast: [wgpu::TextureView; 2],
    /// The share's denoiser guide, beside it (rt_denoise.wgsl).
    guide: [wgpu::TextureView; 2],
    /// The denoiser's two images, one read while the other is written.
    ping: [wgpu::TextureView; 2],
    /// Each pixel's sample, from the trace to the reuse (rt_lights.wgsl `mid`).
    mid: wgpu::TextureView,
    sun: wgpu::TextureView,
    /// The share by colour (rt_lights.wgsl's tint), as `share`, and its two
    /// images in the denoiser: one pixel each unless `tinted`.
    tint: [wgpu::TextureView; 2],
    tint_ping: [wgpu::TextureView; 2],
    /// The point lights are traced: the tint is kept.
    tinted: bool,
    /// What the glass leaves of the sun: this frame's ray (the sun's pass
    /// writes it here rather than to [`Targets::glass`]) and its history
    /// (rt_lights.wgsl `glass_history`), which the filter writes to
    /// [`Targets::glass`].
    sun_glass: wgpu::TextureView,
    glass: [wgpu::TextureView; 2],
    /// `AURORA_RT_LIGHTS_DIAG`: what the reuse did with each pixel's
    /// history (rt_lights.wgsl `diag_note`), for rt_lights_debug.rs.
    note: Option<wgpu::TextureView>,
}

const MID_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Uint;
const LAYER_LAMPS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const SHARE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const NOTE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Uint;

// The changes to the traced indirect light that `AURORA_RT_AB` takes out
// again, each a bit rt_gi.wgsl reads (`PART_*`, `part`). `facing` and `twin`
// are two of #5720's three, which #5972 took out. `still` is the third done
// again (rt_gi.wgsl `follows`): #5720's let go of picks on avatars standing
// in place on the grid and began their pixels' history again. `crease` is
// the upsample's facing weight (`cs_gi_filter`). `stretch` is the shares'
// history a turn of the view stretched, thinned and traced again
// (`gi_sky_start`). `turn` is the same history on a face that turns on its
// own, which counts for the rays cast the way the face is turned
// (`turn_worth`). A launch runs with all of them, measured in the demo (the AV
// plan): the names are there to take each out again in one session on the
// grid.
const PART_STILL: u32 = 1;
const PART_FACING: u32 = 2;
const PART_TWIN: u32 = 4;
const PART_CREASE: u32 = 8;
const PART_STRETCH: u32 = 16;
const PART_TURN: u32 = 32;
/// `settle`: a moving surface's history as long as a still one's while its
/// last few frames agree with it (rt_history.wgsl `settled_frames`); the
/// glossy reflections read it too ([`ab_settle_off`]).
const PART_SETTLE: u32 = 64;
/// `start`: a pixel nothing is kept for begins with the probes' light, at
/// the scale of the settled light beside it (rt_gi.wgsl `started`).
const PART_START: u32 = 128;
/// `wake`: a still surface keeps fewer frames near what moves
/// (rt_gi.wgsl `movers_fresh`).
const PART_WAKE: u32 = 256;
/// `lamp`: a kept hit whose light a lamp's move changed goes without the
/// rays it stood for (rt_gi.wgsl `rays_for`).
const PART_LAMP: u32 = 512;
/// `skin`: the long history of a surface that moves catches up with its
/// light (rt_gi.wgsl `caught_up`).
const PART_SKIN: u32 = 1024;
const PARTS_DEFAULT: u32 = PART_STILL
    | PART_FACING
    | PART_TWIN
    | PART_CREASE
    | PART_STRETCH
    | PART_TURN
    | PART_SETTLE
    | PART_START
    | PART_WAKE
    | PART_LAMP
    | PART_SKIN;

/// What `AURORA_RT_AB` names (`ab_of`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ab {
    /// `height` or `both`: where the history is read.
    height: bool,
    /// `new` or `both`: the uncovered pixels' rays.
    new: bool,
    /// `lift`: where a traced ray starts.
    lift: bool,
    /// `turned`: the contact shadow of a surface turned from the light.
    turned: bool,
    /// `own`: how far a turned face's ray passes the faces of its own mesh.
    own: bool,
    /// `beside`: the contact shadow of the faces of a pixel's own rounding.
    beside: bool,
    /// `march`: how the contact shadows tell a caster the light reaches.
    march: bool,
    /// `facet`: what a turned face's ray makes of the faces the culling
    /// leaves out.
    facet: bool,
    /// `fold`: whether an alpha-masked face met from its front lies on the
    /// surface under it.
    fold: bool,
    /// `gap`: the normal of a pixel seen between nearer things.
    gap: bool,
    /// `normal`: how a hit's normal is placed in the world.
    normal: bool,
    /// `layer`: the shadow of a pane of glass near the surface it shades.
    layer: bool,
    /// `pane`: the glass between a traced hit and the sun or a lamp.
    pane: bool,
    /// `steep`: what the denoisers take for a pixel's own surface.
    steep: bool,
    /// `width`: the sun's shadows filtered no wider than their penumbra.
    width: bool,
    /// `few`: a shadow of the sun with a frame or two of history filtered
    /// from the mean around it.
    few: bool,
    /// `lone`: a pixel of the lamps' share that faces as none around it does,
    /// filtered with those at its depth while its history is short.
    lone: bool,
    /// `spread`: the noise a lamp's history holds, kept when the history is
    /// brought to the frame's rays.
    spread: bool,
    /// `lying`: a blended layer lying on the surface behind it, in the
    /// lighting depth.
    lying: bool,
    /// `strands`: the lamps' shadows on blended layers.
    strands: bool,
    /// `hair`: the shadows the worn blended faces cast.
    hair: bool,
    /// `glowmap`: a hit's emission by its emissive map.
    glow_map: bool,
    /// `grain`: the reflections' roughness on a normal map's fine grain.
    grain: bool,
    /// `steady`: the mirror rays' memory where the normal turns fast.
    steady: bool,
    /// `mask`: what FSR's generated reactive mask makes of the reflections.
    mask: bool,
    /// `records`: the record of a face built again.
    records: bool,
    /// `motion`: the camera's motion told from the two eyes.
    motion: bool,
    /// `smooth`: a mesh's smooth normal kept where it leans far from its
    /// triangle's.
    smooth: bool,
    /// `around`: the ambient occlusion's frame taken with its surface around
    /// where its history is short.
    around: bool,
    /// `card`: the impostors' pictures lit where their avatars stand.
    card: bool,
    /// `point`: how far each point of a body moved, for its shadow.
    point: bool,
    /// `guide`: how far a reflection's ray went, told to Ray Reconstruction.
    guide: bool,
    /// `calm`: the lamps' and the sun's shadows on a moving surface kept as
    /// long as a still one's while their last few frames agree with them.
    calm: bool,
    edge: bool,
    contact: bool,
    trail: bool,
    follow: bool,
    /// `body`: a lamp's shadow judged by how it moves over the surface it
    /// falls on.
    body: bool,
    /// `fill`: a glossy pixel that lost its history sends a first frame's
    /// rays.
    fill: bool,
    /// `image`: a glossy reflection's history read where its image was.
    image: bool,
    /// `level`: one level of detail of an object that changes it.
    level: bool,
    /// `still`, `facing`, `twin`, `glow`, `crease`, `stretch`: the traced
    /// indirect light's parts (`PART_*`).
    parts: u32,
    /// The seconds of each half: infinite for `on` (the first state for the
    /// whole launch), negative infinite for `off` (the second).
    seconds: f32,
}

/// `AURORA_RT_AB`'s value read: the names joined by `+`, then the seconds of
/// each half (5 without them, or when they are no positive number), `on` or
/// `off`. With a name that is none of them, that name: nothing alternates.
fn ab_of(asked: &str) -> Result<Ab, &str> {
    let mut fields = asked.split(',');
    let mut ab = Ab {
        height: false,
        new: false,
        lift: false,
        turned: false,
        own: false,
        beside: false,
        march: false,
        facet: false,
        fold: false,
        gap: false,
        normal: false,
        layer: false,
        pane: false,
        steep: false,
        width: false,
        few: false,
        lone: false,
        spread: false,
        lying: false,
        strands: false,
        hair: false,
        glow_map: false,
        grain: false,
        steady: false,
        mask: false,
        records: false,
        motion: false,
        smooth: false,
        around: false,
        guide: false,
        calm: false,
        edge: false,
        contact: false,
        trail: false,
        follow: false,
        body: false,
        card: false,
        point: false,
        fill: false,
        image: false,
        level: false,
        parts: 0,
        seconds: 5.0,
    };
    for name in fields.next().unwrap_or_default().split('+').map(str::trim) {
        match name {
            "height" => ab.height = true,
            "new" => ab.new = true,
            "both" => (ab.height, ab.new) = (true, true),
            "lift" => ab.lift = true,
            "turned" => ab.turned = true,
            "own" => ab.own = true,
            "beside" => ab.beside = true,
            "march" => ab.march = true,
            "facet" => ab.facet = true,
            "fold" => ab.fold = true,
            "gap" => ab.gap = true,
            "normal" => ab.normal = true,
            "layer" => ab.layer = true,
            "pane" => ab.pane = true,
            "steep" => ab.steep = true,
            "width" => ab.width = true,
            "few" => ab.few = true,
            "lone" => ab.lone = true,
            "spread" => ab.spread = true,
            "lying" => ab.lying = true,
            "strands" => ab.strands = true,
            "hair" => ab.hair = true,
            "glowmap" => ab.glow_map = true,
            "grain" => ab.grain = true,
            "steady" => ab.steady = true,
            "mask" => ab.mask = true,
            "motion" => ab.motion = true,
            "smooth" => ab.smooth = true,
            "around" => ab.around = true,
            "guide" => ab.guide = true,
            "calm" => ab.calm = true,
            "edge" => ab.edge = true,
            "contact" => ab.contact = true,
            "trail" => ab.trail = true,
            "follow" => ab.follow = true,
            "body" => ab.body = true,
            "card" => ab.card = true,
            "point" => ab.point = true,
            "fill" => ab.fill = true,
            "image" => ab.image = true,
            "level" => ab.level = true,
            "records" => ab.records = true,
            "still" => ab.parts |= PART_STILL,
            "facing" => ab.parts |= PART_FACING,
            "twin" => ab.parts |= PART_TWIN,
            "glow" => ab.parts |= PART_STILL | PART_FACING | PART_TWIN,
            "crease" => ab.parts |= PART_CREASE,
            "stretch" => ab.parts |= PART_STRETCH,
            "turn" => ab.parts |= PART_TURN,
            "settle" => ab.parts |= PART_SETTLE,
            "start" => ab.parts |= PART_START,
            "wake" => ab.parts |= PART_WAKE,
            "lamp" => ab.parts |= PART_LAMP,
            "skin" => ab.parts |= PART_SKIN,
            _ => return Err(name),
        }
    }
    // (`on` and `off` hold the first state and the second: no turn of the
    // clock ends the one, every moment is in the other)
    ab.seconds = match fields.next().map(str::trim) {
        Some("on") => f32::INFINITY,
        Some("off") => f32::NEG_INFINITY,
        given => given
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|s| s.is_finite() && *s > 0.0)
            .unwrap_or(5.0),
    };
    Ok(ab)
}

/// `AURORA_RT_AB=<name>[+<name>...][,<seconds>|on|off]` (docs/TESTING.md), a
/// diagnosis: the launch alternates the changes it names between two states,
/// the first one first, so that one place is seen with and without a change
/// in one session, and a fault seen on the grid is told from a change by
/// whether it follows the alternation. What it names and when it began; None
/// without it, or with a name it does not know. A change to these passes
/// that is to be compared on the grid takes a name in `ab_of`, and its old
/// path a branch on it.
fn ab() -> Option<(Ab, std::time::Instant)> {
    static AB: std::sync::OnceLock<Option<(Ab, std::time::Instant)>> = std::sync::OnceLock::new();
    *AB.get_or_init(|| {
        let asked = std::env::var("AURORA_RT_AB").ok()?;
        match ab_of(&asked) {
            Ok(ab) => {
                let names: Vec<&str> = asked.split(',').next().unwrap_or_default().split('+').map(str::trim).collect();
                log::info!("rt ab: {}, {} s each half", names.join(" + "), ab.seconds);
                Some((ab, std::time::Instant::now()))
            }
            Err(name) => {
                log::warn!("rt ab: AURORA_RT_AB names \"{name}\", which is none of its changes (docs/TESTING.md): nothing alternates");
                None
            }
        }
    })
}

/// Whether `elapsed` seconds into an alternation of `seconds` each half are
/// in a second half.
fn ab_second_half(seconds: f32, elapsed: f32) -> bool {
    seconds == f32::NEG_INFINITY || (elapsed / seconds) as u64 % 2 == 1
}

/// Whether [`ab`]'s alternation is in its second half, None without it.
fn ab_is_off() -> Option<bool> {
    ab().map(|(ab, since)| ab_second_half(ab.seconds, since.elapsed().as_secs_f32()))
}

/// What [`ab`]'s alternation takes out this frame: what it names, in its
/// second half; None in its first, and without it.
fn ab_out() -> Option<Ab> {
    ab().map(|(ab, _)| ab).filter(|_| ab_is_off() == Some(true))
}

/// With `lift`, whether [`ab`]'s alternation is in its second half (the
/// ray's start as a launch has it), None for other names or none.
fn ab_lift() -> Option<bool> {
    if ab().is_some_and(|(ab, _)| ab.lift) { ab_is_off() } else { None }
}

/// Whether `turned` is taken out this frame: the contact shadows then
/// darken the surfaces turned from the light as they did
/// (contact_shadows.wgsl `turned_from_light`).
pub(crate) fn ab_turned_off() -> bool {
    ab_out().is_some_and(|ab| ab.turned)
}

/// Whether `beside` is taken out this frame: the faces of a pixel's own
/// rounding, turned from the light, then cast a contact shadow on it as
/// they did (contact_shadows.wgsl `on_rounding`).
pub(crate) fn ab_beside_off() -> bool {
    ab_out().is_some_and(|ab| ab.beside)
}

/// Whether `march` is taken out this frame: the contact shadows then tell
/// a caster the light reaches from the march's own samples, as they did
/// (contact_shadows.wgsl `march_side`).
pub(crate) fn ab_march_off() -> bool {
    ab_out().is_some_and(|ab| ab.march)
}

/// Whether `motion` is taken out this frame: the camera's motion is then
/// told through the two views' rounded translations, as it was
/// (renderer.rs `MotionCamera`).
pub(crate) fn ab_motion_off() -> bool {
    ab_out().is_some_and(|ab| ab.motion)
}

/// Whether `around` is taken out this frame: a pixel whose history is
/// shorter than the still's then blends its own occlusion alone, as before
/// (gtao.rs `surface_gate`).
pub(crate) fn ab_around_off() -> bool {
    ab_out().is_some_and(|ab| ab.around)
}

/// Whether `wake` is taken out this frame: the still ground then keeps the
/// occlusion of what passes by it, as before (gtao.wgsl `passes_by`; the
/// traced passes read the part themselves).
pub(crate) fn ab_wake_off() -> bool {
    gi_parts() & PART_WAKE == 0
}

/// Whether `settle` is taken out this frame: a surface that moves then
/// keeps its few frames of glossy reflection whatever they show, as before
/// (rt_reflect.wgsl `cs_gloss`; the bounced light reads the part itself).
fn ab_settle_off() -> bool {
    ab_out().is_some_and(|ab| ab.parts & PART_SETTLE != 0)
}

/// Whether `level` is taken out this frame: the rays then meet both levels
/// of detail of an object that changes it, as before
/// ([`StillTracker::follows`]).
fn ab_level_off() -> bool {
    ab_out().is_some_and(|ab| ab.level)
}

/// Whether `image` is taken out this frame: a glossy reflection's history
/// is then read where its surface was alone, as before (rt_reflect.wgsl
/// `image_back`).
fn ab_image_off() -> bool {
    ab_out().is_some_and(|ab| ab.image)
}

/// Whether `fill` is taken out this frame: a glossy pixel that lost its
/// history then sends the frame's one ray, as before (`gloss_fill_rays`).
fn ab_fill_off() -> bool {
    ab_out().is_some_and(|ab| ab.fill)
}

/// Whether `calm` is taken out this frame: the lamps' and the sun's shadows
/// on a surface that moves then keep their few frames whatever they show,
/// as before (rt_lights.wgsl `calm_frames`).
fn ab_calm_off() -> bool {
    ab_out().is_some_and(|ab| ab.calm)
}

/// Whether `contact` is taken out this frame: the contact shadows are then
/// drawn over the sun's traced shadow, as before
/// (contact_shadows.rs `drawn`).
pub(crate) fn ab_contact_off() -> bool {
    ab_out().is_some_and(|ab| ab.contact)
}

/// Whether `trail` is taken out this frame: the sun's soft shadow of what
/// moves is then averaged over a still one's frames, as before
/// (rt_lights.wgsl `sun_behind`).
fn ab_trail_off() -> bool {
    ab_out().is_some_and(|ab| ab.trail)
}

/// Whether `follow` is taken out this frame: the history of a soft shadow that
/// moves is then the ground's and not the shadow's own, as before
/// (rt_lights.wgsl `history_taps_from`).
fn ab_follow_off() -> bool {
    ab_out().is_some_and(|ab| ab.follow)
}

/// Whether `body` is taken out this frame: a lamp's shadow on a body that
/// casts it then counts as going as fast as the body does, as before
/// (rt_lights.wgsl `shadow_shift`).
fn ab_body_off() -> bool {
    ab_out().is_some_and(|ab| ab.body)
}

/// Whether `point` is taken out this frame: the shadow of a posed body then
/// counts as going as fast as the body's fastest joint wherever it is from,
/// as before (rt_common.wgsl `caster_shift`).
fn ab_point_off() -> bool {
    ab_out().is_some_and(|ab| ab.point)
}

/// Whether `card` is taken out this frame: the impostors' pictures then take
/// the sun or the moon without its shadows, and the whole sky's light, as
/// before (renderer.rs `light_picture`).
pub(crate) fn ab_card_off() -> bool {
    ab_out().is_some_and(|ab| ab.card)
}

/// Whether `edge` is taken out this frame: the dark half of a soft shadow's
/// edge under glass then takes the sun's light undimmed, as before
/// (rt_lights.wgsl `glass_beside`).
fn ab_edge_off() -> bool {
    ab_out().is_some_and(|ab| ab.edge)
}

/// Whether `guide` is taken out this frame: Ray Reconstruction is then told
/// nothing of how far a reflection's ray went, as before (rt_reflect.wgsl
/// `tell`, dlss.rs `Inputs::spec_hit`).
pub(crate) fn ab_guide_off() -> bool {
    ab_out().is_some_and(|ab| ab.guide)
}

/// Whether `grain` is taken out this frame: the reflections then choose
/// their rays by a material's own roughness whatever the grain of its normal
/// map, as they did since #5745 (object.wgsl `eval_material_base`).
pub(crate) fn ab_grain_off() -> bool {
    ab_out().is_some_and(|ab| ab.grain)
}

/// Whether `steady` is taken out this frame: a mirror ray then shows what it
/// meets this frame alone wherever the normal turns fast, as it did
/// (rt_reflect.wgsl `mirror_kept`).
fn ab_steady_off() -> bool {
    ab_out().is_some_and(|ab| ab.steady)
}

/// Whether `mask` is taken out this frame: FSR's generated reactive mask
/// then compares the final colour with the scene copy, taken before the
/// reflections, and marks them as it marks the blended faces, as it did
/// (renderer.rs, `Fsr::before_blend`).
pub(crate) fn ab_mask_off() -> bool {
    ab_out().is_some_and(|ab| ab.mask)
}

/// Whether `records` is taken out this frame: an object's faces built
/// again are then freed and handed out anew, as they were, and swap their
/// records at each change (the scene's `rebuild_faces`, `RecordStore::renew`).
pub fn ab_records_off() -> bool {
    ab_out().is_some_and(|ab| ab.records)
}

/// Whether `lying` is taken out this frame: a blended layer lying on the
/// surface behind it then stands in the lighting depth at its own, where it
/// is opaque to the eye, as it did (object.wgsl `texel_lies`).
pub(crate) fn ab_lying_off() -> bool {
    ab_out().is_some_and(|ab| ab.lying)
}

/// Whether `own` is taken out this frame: a ray from a face turned from the
/// light then goes through every face of its own mesh within 4 m, as it did
/// (rt_common.wgsl `own_rounding`).
fn ab_own_off() -> bool {
    ab_out().is_some_and(|ab| ab.own)
}

/// Whether `facet` is taken out this frame: a ray from a face turned from
/// the light is then stopped by every face it meets but its own rounding's,
/// whichever side it meets it from, as it was (rt_common.wgsl
/// `shadows_at`).
fn ab_facet_off() -> bool {
    ab_out().is_some_and(|ab| ab.facet)
}

/// Whether `fold` is taken out this frame: an alpha-masked face near a
/// surface is then a layer lying on it from whichever side the ray meets
/// it, as it was (rt_view.wgsl `lies_on`).
fn ab_fold_off() -> bool {
    ab_out().is_some_and(|ab| ab.fold)
}

/// Whether `gap` is taken out this frame: a pixel seen between nearer
/// things then takes its normal from them, as it did (rt_view.wgsl
/// `normal_at`).
fn ab_gap_off() -> bool {
    ab_out().is_some_and(|ab| ab.gap)
}

/// The last word of a pass' `camera`: its normal mode (0 where it has
/// none), with [`ab_gap_off`] beside it, as every pass that reads a normal
/// from the depths has that word (rt_view.wgsl `gaps_as_before`).
fn view_word(normals: f32) -> f32 {
    normals + if ab_gap_off() { GAP_OUT } else { 0.0 }
}

const GAP_OUT: f32 = 0.0625;

/// Whether `smooth` is taken out this frame: the lamps' and the indirect
/// light's passes then take a mesh's smooth normal more than 45° from its
/// triangle's for another surface's, as they did (rt_history.wgsl
/// `smooth_normal`).
fn ab_smooth_off() -> bool {
    ab_out().is_some_and(|ab| ab.smooth)
}

/// Whether `normal` is taken out this frame: a hit's normal is then placed
/// by its mesh's matrix, as it was, instead of that matrix's cofactors
/// (rt_common.wgsl `surface_at`).
fn ab_normal_off() -> bool {
    ab_out().is_some_and(|ab| ab.normal)
}

/// Whether `layer` is taken out this frame: a pane of glass near a surface
/// then casts its whole shadow on it or none, as it did (rt_view.wgsl
/// `layer_passes`).
fn ab_layer_off() -> bool {
    ab_out().is_some_and(|ab| ab.layer)
}

/// Whether `steep` is taken out this frame: the denoisers take the
/// pixels beside one for its surface by their distance and their normal
/// alone, as they did (rt_denoise.wgsl `apart`).
fn ab_steep_off() -> bool {
    ab_out().is_some_and(|ab| ab.steep)
}

/// Whether `width` is taken out this frame: a shadow of the sun that moves is
/// filtered as the widest penumbra (rt_denoise.wgsl `sun_passes`).
fn ab_width_off() -> bool {
    ab_out().is_some_and(|ab| ab.width)
}

/// Whether `few` is taken out this frame: a pixel whose shadow of the sun has
/// a frame or two of history is filtered from its own ray, as it was
/// (rt_denoise.wgsl `sun_own`).
fn ab_few_off() -> bool {
    ab_out().is_some_and(|ab| ab.few)
}

/// Whether `lone` is taken out this frame: a pixel of the lamps' share with no
/// pixel of its surface around it is filtered with those alone, so left as it
/// is, however short its history (rt_denoise.wgsl `lone`).
fn ab_lone_off() -> bool {
    ab_out().is_some_and(|ab| ab.lone)
}

/// Whether `spread` is taken out this frame: a lamp's history brought to the
/// frame's rays keeps the second moment of the share it had
/// (rt_lights.wgsl `moment_brought`).
fn ab_spread_off() -> bool {
    ab_out().is_some_and(|ab| ab.spread)
}

/// Whether `pane` is taken out this frame: the sun and the lamps then light
/// a traced hit through a pane of glass as if it were not there, as they did
/// (rt_light.wgsl `hit_stops`).
fn ab_pane_off() -> bool {
    ab_out().is_some_and(|ab| ab.pane)
}

/// Whether `strands` is taken out this frame: the lamps' shadows on
/// blended layers are then picked, read and left unsmoothed as they were
/// (rt_lights.wgsl `cs_layer_lamps`, common.wgsl `read_layer_direct`).
pub(crate) fn ab_strands_off() -> bool {
    ab_out().is_some_and(|ab| ab.strands)
}

/// Whether `hair` is taken out this frame: the blended faces of an avatar
/// and of what it wears then cast no traced shadow, as they did.
fn ab_hair_off() -> bool {
    ab_out().is_some_and(|ab| ab.hair)
}

/// Whether `glowmap` is taken out this frame: a traced hit then sends its
/// emissive colour without its emissive map, as it did (rt_common.wgsl
/// `emissive_color`).
fn ab_glow_map_off() -> bool {
    ab_out().is_some_and(|ab| ab.glow_map)
}

/// The parts a frame runs with: those `AURORA_RT_AB` names (`named`) are on
/// in the alternation's first half and off in its second, the others as a
/// launch without it has them.
fn gi_parts_of(named: u32, first_half: bool) -> u32 {
    if first_half {
        PARTS_DEFAULT | named
    } else {
        PARTS_DEFAULT & !named
    }
}

/// The parts this frame runs with ([`gi_parts_of`]).
fn gi_parts() -> u32 {
    gi_parts_of(ab().map_or(0, |(ab, _)| ab.parts), ab_is_off() != Some(true))
}

/// (The history read at its old place, no uncovered pixels' rays) for this
/// frame: `height` and `new` taken out.
fn ab_off() -> (bool, bool) {
    ab_out().map_or((false, false), |ab| (ab.height, ab.new))
}

/// The marker the debug pass draws for [`ab`]'s alternation
/// (rt_lights_debug.wgsl): 0 none, 1 its first half, 2 its second.
pub(crate) fn ab_marker() -> f32 {
    match ab_is_off() {
        None => 0.0,
        Some(false) => 1.0,
        Some(true) => 2.0,
    }
}

/// `AURORA_RT_LIGHTS_DIAG` (docs/TESTING.md), a diagnosis of the traced
/// shadows' history: the view drawn over the image (rt_lights_debug.rs
/// `SUN`, `LAMPS`) and the seconds it stays on then off (0: always on),
/// None without it.
pub(crate) fn lights_diag() -> Option<(u32, f32)> {
    static ASKED: std::sync::OnceLock<Option<(u32, f32)>> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| {
        let asked = lights_diag_of(std::env::var("AURORA_RT_LIGHTS_DIAG").ok().as_deref());
        if let Some((view, blink)) = asked {
            log::info!(
                "rt lights diag: {}, {} (AURORA_RT_LIGHTS_DIAG, a diagnosis: colours are drawn over the image)",
                match view {
                    crate::rt_lights_debug::SUN => "sun",
                    crate::rt_lights_debug::RAYS => "rays",
                    _ => "lamps",
                },
                if blink > 0.0 {
                    format!("{blink} s on, {blink} s off")
                } else {
                    "always on".to_owned()
                }
            );
        }
        // (no view, and the notes kept all the same: for the pass that
        // draws `AURORA_RT_AB`'s marker, and for the noise meter's counts)
        asked
            .or_else(|| ab().map(|_| (0, 0.0)))
            .or_else(|| crate::rt_noise::asked().then_some((0, 0.0)))
    })
}

/// `AURORA_RT_LIGHTS_DIAG`'s value: `1`, `sun` or `lamps`, then an optional
/// `,<seconds>`.
fn lights_diag_of(asked: Option<&str>) -> Option<(u32, f32)> {
    let mut parts = asked?.split(',').map(str::trim);
    let view = match parts.next()? {
        "1" | "sun" => crate::rt_lights_debug::SUN,
        "lamps" => crate::rt_lights_debug::LAMPS,
        "rays" => crate::rt_lights_debug::RAYS,
        _ => return None,
    };
    let blink = parts
        .next()
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|s| s.is_finite() && *s > 0.0);
    Some((view, blink.unwrap_or(0.0)))
}

/// rt_lights.wgsl `diag_note`: nothing, or with `AURORA_RT_LIGHTS_DIAG` the
/// note written for the view.
const LIGHTS_NOTE_NONE: &str = "fn diag_note(pixel: vec2<i32>, note: vec4<u32>) {}";
const LIGHTS_NOTE_KEPT: &str = "@group(0) @binding(29) var out_note: texture_storage_2d<rgba8uint, write>;
fn diag_note(pixel: vec2<i32>, note: vec4<u32>) {
    textureStore(out_note, pixel, note);
}";
/// With `rays`: the sun's first ray's note (`RAYS_NOTED`) in z and w.
const LIGHTS_NOTE_RAYS: &str = "@group(0) @binding(29) var out_note: texture_storage_2d<rgba8uint, write>;
fn diag_note(pixel: vec2<i32>, note: vec4<u32>) {
    let a = u32(textureLoad(sun_glass_now, pixel, 0).a);
    let ray = select(a >> 1u, 0u, (a & 1u) != 0u);
    let sky = note.x == 0u && note.y == 0u && note.z == 0u && note.w == 0u;
    textureStore(out_note, pixel, select(vec4<u32>(max(note.x, 1u), note.y, ray & 255u, ray >> 8u), vec4<u32>(0u), sky));
}";

/// The traced lights' shader: the shared parts, `diag_note` (`noted`: with
/// `AURORA_RT_LIGHTS_DIAG`'s notes), then rt_lights.wgsl.
fn lights_source(noted: bool) -> String {
    source(&[
        RT_VIEW,
        RT_LIGHT,
        RT_HISTORY,
        RT_SUN,
        include_str!("shaders/ssao_kernel.wgsl"),
        if rays_noted() {
            LIGHTS_NOTE_RAYS
        } else if noted {
            LIGHTS_NOTE_KEPT
        } else {
            LIGHTS_NOTE_NONE
        },
        include_str!("shaders/rt_lights.wgsl"),
    ])
}

impl Targets {
    /// `AURORA_RT_LIGHTS_DIAG`'s notes of the last traced frame.
    pub(crate) fn lights_note(&self) -> Option<&wgpu::TextureView> {
        self.lights.as_ref()?.note.as_ref()
    }
}

/// The lights pass's constants (must match `Params` in rt_lights.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LightsU {
    world_from_clip: [[f32; 4]; 4],
    prev_clip_from_world: [[f32; 4]; 4],
    /// `prev_clip_from_clip`, from this frame's jittered clip positions to
    /// last frame's without its jitter, under this frame's.
    prev_clip_from_clip: [[f32; 4]; 4],
    camera: [f32; 4],
    prev_camera: [f32; 4],
    screen: [f32; 4],
    mode: [f32; 4],
    changed: [[f32; 4]; crate::rt_light_changes::MAX_CHANGES],
    changes: [f32; 4],
    sets: [f32; 4],
    columns: [[u32; 4]; crate::light_tiles::TILES / 2],
    rows: [[u32; 4]; crate::light_tiles::TILES / 2],
    slices: [[u32; 4]; crate::light_tiles::SLICES / 2],
    /// x: the lamps' softness (rt_lights.wgsl `light_size`); y:
    /// `uncovered_rays`.
    tuning: [f32; 4],
    /// x: the most frames the history averages, 0 for the shader's own
    /// (`history_cap`)
    sun: [f32; 4],
    history: [f32; 4],
}

/// A light of the frame's list (must match `Light` in rt_lights.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, PartialEq)]
struct TracedLightU {
    pos_radius: [f32; 4],
    color_falloff: [f32; 4],
    source: [f32; 4],
    /// A projector's world to texture and its frustum's apex, which its
    /// rays aim at (rt_lights.wgsl `light_target`, `light_aim`); zero for a
    /// point light.
    beam: [[f32; 4]; 4],
    apex: [f32; 4],
}

/// The most lights of the frame's list (the frame uniform's).
const MAX_TRACED_LIGHTS: usize = 64;
/// The frames the lamps' share averages at most (rt_lights.wgsl `HISTORY`).
const LIGHTS_HISTORY: f32 = 12.0;

/// The traced point lights' passes (shaders/rt_lights.wgsl), which average
/// and filter the sun's soft shadow too: they run with the traced shadows,
/// with no light listed unless `points`.
struct Lights {
    /// The point lights' shadows are traced (`AURORA_RT_LIGHTS`).
    points: bool,
    /// `AURORA_RT_LIGHTS_DIAG`: the reuse writes its notes.
    noted: bool,
    layer_layout: wgpu::BindGroupLayout,
    layer: wgpu::ComputePipeline,
    /// The lamps' rays from the translucent layers, before `layer`
    /// (rt_lights.wgsl `cs_layer_lamps`).
    layer_lamps_layout: wgpu::BindGroupLayout,
    layer_lamps: wgpu::ComputePipeline,
    trace_layout: wgpu::BindGroupLayout,
    reuse_layout: wgpu::BindGroupLayout,
    filter_layout: wgpu::BindGroupLayout,
    trace: wgpu::ComputePipeline,
    reuse: wgpu::ComputePipeline,
    /// The sun's further rays in a pass of their own (rt_lights.wgsl
    /// `cs_lights_ask`, `cs_sun_more_trace`, `cs_lights_reuse_list`).
    ask: wgpu::ComputePipeline,
    more: wgpu::ComputePipeline,
    reuse_list: wgpu::ComputePipeline,
    /// Which of the two traces them, and this frame's choice.
    sun_pass: SunMorePass,
    own_pass: bool,
    filter: wgpu::ComputePipeline,
    buffer: wgpu::Buffer,
    /// How many pixels asked for further rays to the sun, this frame and
    /// last (rt_lights.wgsl `sun_asks`), then the rays' list for the pass of
    /// their own, as large as `sun_list` says.
    sun_asks: wgpu::Buffer,
    sun_list: SunList,
    denoise: Denoise,
    /// The lights listed this frame (the timer's log counts them).
    listed: Vec<TracedLightU>,
    /// Where each light was last frame, by what it shines from
    /// (`PointLight::source_id`): how far it moved shortens its shadows'
    /// history.
    places: HashMap<u32, glam::Vec3>,
    /// The lamps that came, went or changed: the history lets go there.
    changes: crate::rt_light_changes::LightChanges,
    timer: Option<Timer>,
    last: usize,
    /// The targets the history was written to (`Targets::serial`).
    history_for: Option<u64>,
    /// Last frame's projection, without its jitter (`history_projection`).
    prev_unjittered: glam::Mat4,
    prev_camera: glam::Vec3,
    frame: u32,
}

/// The fading receivers, independent of the opaque background: images of
/// twice `size`'s height, the nearest one of each pixel in the upper half,
/// the furthest rigged one before the solid surfaces in the lower half
/// (a top under a hair: object.wgsl `fs_sky_layer`).
pub(crate) struct LayerTargets {
    pub size: (u32, u32),
    pub surface: wgpu::TextureView,
    pub depth: wgpu::TextureView,
    pub direct: wgpu::TextureView,
    /// What arrives there of the lamps' light, before `direct` smooths it.
    lamps: wgpu::TextureView,
}

/// The traced indirect light's history, at half resolution (two of each:
/// one read while the other is written), and its full resolution result.
pub(crate) struct GiTargets {
    /// The traced pixels: the screen over `step`, rounded up.
    half: (u32, u32),
    /// The screen pixels a side of a traced pixel (`RtTuning::gi_step`).
    step: u32,
    color: [wgpu::TextureView; 2],
    /// The mean luminance of each pixel's last few frames, beside the
    /// history: a surface that moves keeps the long one while the two agree
    /// (rt_history.wgsl `settled_frames`).
    fast: [wgpu::TextureView; 2],
    /// The history's denoiser guide, beside it (rt_denoise.wgsl).
    guide: [wgpu::TextureView; 2],
    /// The denoiser's two images at half resolution.
    ping: [wgpu::TextureView; 2],
    /// The denoiser's first pass, kept: next frame's history takes its
    /// light from it (rt_gi.wgsl `prev_color`).
    fed: wgpu::TextureView,
    /// The pixels' picks (rt_gi.wgsl `Pick`), their hits and their light:
    /// last frame's and this one's, in turn as the history.
    pick_hit: [wgpu::TextureView; 2],
    pick_light: [wgpu::TextureView; 2],
    /// What each traced pixel sees of the sky (rt_gi.wgsl `cs_gi_sky`),
    /// upsampled into the result's alpha; in g what its reflection sees of
    /// the place, upsampled into `open`, and in b and a the rays each is
    /// the mean of. The pass writes the first; the two are the images its
    /// shares are pooled through (`Gi::shares`).
    sky: [wgpu::TextureView; 2],
    /// What each pixel's reflection sees of the place, at the screen's size
    /// (rt_gi.wgsl `cs_gi_filter`), which the shading reads (common.wgsl
    /// `screen_open`).
    pub open: wgpu::TextureView,
    /// Both shares' histories, each with the frames it averages (rt_gi.wgsl
    /// `pack_sky`): last frame's and this one's, in turn as `color`.
    sky_kept: [wgpu::TextureView; 2],
    /// What the shading reads of the translucent layer before each traced
    /// pixel: its distance, what it sees of the sky and what its reflection
    /// sees of the place, and under them the light bounced onto it (rt_gi.wgsl
    /// `sky_layer_store`); then, in [`FIBER_ROWS`] more rows, the light of
    /// the place each skeleton's see-through rigged layers take (rt_gi.wgsl
    /// `fiber_place`, [`fiber_places`]).
    pub shading_sky: wgpu::TextureView,
    /// How open the places the reflection passes are drawn from are, 2 x 1
    /// (rt_gi.wgsl `gi_points`), read by those passes (common.wgsl
    /// `reflection_open`).
    pub points: wgpu::TextureView,
    pub result: wgpu::TextureView,
}

const GI_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The lamps' and the sun's means over a pixel's last few frames, twelve
/// bits each in the one float (`LightTargets::fast`).
const LIGHT_FAST_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
/// The mean luminance of a pixel's last few frames, and of all its history
/// averages (`GiTargets::fast`).
const GI_FAST_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;
pub(crate) struct GiReceivers<'a> {
    pub depth: &'a wgpu::TextureView,
    pub opaque_depth: &'a wgpu::TextureView,
    pub motion: Option<&'a wgpu::TextureView>,
    pub layer: Option<&'a wgpu::TextureView>,
    pub black: &'a wgpu::TextureView,
}

/// A share between 0 and 1 a pixel of the screen (`GiTargets::open`): 8 bits
/// hold it finer than the reflection it scales is drawn.
const GI_OPEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// A traced pixel's share of the sky and its reflection's share of the
/// place, each one number with the frames it averages (rt_gi.wgsl
/// `pack_sky`).
const GI_SKY_KEPT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
/// A pick's hit (rt_gi.wgsl `Pick`): a place in the world, and a whole
/// number (`pack_tail`), which 16 bits a channel would not hold.
const GI_HIT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
/// A history's denoiser guide: the normal, the distance from the eye, the
/// luminance's second moment (rt_history.wgsl `pack_normal`).
const GUIDE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The denoiser's images: rgb the value, a its variance.
const DENOISE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The denoiser's à-trous passes, their step doubling from one pixel.
const ATROUS_PASSES: usize = 4;
/// The passes that pool the sky pass's shares (`Denoise::shares`), their
/// step doubling as well: the rays of the surface up to 31 traced pixels
/// from a pixel. One more than the light's: a pixel the view has just
/// uncovered has one ray, and what it shows is its surface's around.
const SHARE_PASSES: usize = 5;
/// The variance under which the denoiser leaves a pixel alone. The share
/// multiplies the local light: a deviation under half a percent of it does
/// not show. The indirect light is added to dark places as they are: only
/// what is no noise at all is left.
const SHARE_NOISE_FLOOR: f32 = 2.5e-5;
const GI_NOISE_FLOOR: f32 = 1e-7;

/// The part of the rays `cs_atrous_shares`'s weights count that its pass of
/// `step` pixels brings (rt_denoise.wgsl `params.mode.y`). The weights
/// count the nine pixels a pass pools as holding rays of their own each:
/// 64 / 9 times one pixel's, with the kernel's 1, 1/2 and 1/4. After the
/// first pass they do not: each holds the rays of the pixels around it
/// already, a tent `step` - 1 pixels wide a side, and two of them a step
/// apart share some. What the pass really leaves is the tent twice as wide
/// (the passes' steps double for that), whose rays count as
/// 3 (h + 1)^3 / (2 h^2 + 4 h + 3) pixels' along each axis for a half width
/// `h`: the sum of the weights squared over the sum of their squares.
fn pooled_rays_brought(step: u32) -> f32 {
    let tent = |h: f64| 3.0 * (h + 1.0).powi(3) / (2.0 * h * h + 4.0 * h + 3.0);
    let step = step.max(1) as f64;
    let gain = (tent(2.0 * step - 1.0) / tent(step - 1.0)).powi(2);
    ((gain - 1.0) / (64.0 / 9.0 - 1.0)) as f32
}

/// A denoiser pass's constants (must match `Params` in rt_denoise.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DenoiseU {
    size: [f32; 4],
    mode: [f32; 4],
}

/// The view a denoised image was traced in (must match `Seen` in
/// rt_denoise.wgsl), which places its pixels: from the eye, a place on the
/// first pixel's ray (w: 1 while `AURORA_RT_AB`'s `steep` is taken out), and
/// how far it goes for the next pixel to the right (w: 1 while `width` is) and
/// down (w: 1 while `few` is, 2 more while `lone` is). The places at
/// one depth of a perspective are a plane's, so the three say them all.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DenoiseSeen {
    first: [f32; 4],
    right: [f32; 4],
    down: [f32; 4],
}

impl DenoiseSeen {
    /// `size`: the image's, one pixel of it one traced.
    fn new(clip_from_world: glam::Mat4, eye: glam::Vec3, size: (u32, u32)) -> Self {
        // (without its jitter: a surface is the same half a pixel further)
        let back = clip_from_eye(clip_from_world, eye, glam::Vec2::ZERO, glam::DVec3::ZERO).inverse();
        let at = |x: f64, y: f64| {
            let place = glam::DVec2::new(x / f64::from(size.0) * 2.0 - 1.0, 1.0 - y / f64::from(size.1) * 2.0);
            back.project_point3(place.extend(0.5))
        };
        let first = at(0.5, 0.5);
        DenoiseSeen {
            first: first.as_vec3().extend(if ab_steep_off() { 1.0 } else { 0.0 }).to_array(),
            right: (at(1.5, 0.5) - first)
                .as_vec3()
                .extend(if ab_width_off() { 1.0 } else { 0.0 })
                .to_array(),
            down: (at(0.5, 1.5) - first)
                .as_vec3()
                .extend(if ab_few_off() { 1.0 } else { 0.0 } + if ab_lone_off() { 2.0 } else { 0.0 })
                .to_array(),
        }
    }
}

/// The denoiser of a traced pass's history (shaders/rt_denoise.wgsl):
/// SVGF's variance, then its à-trous wavelet.
struct Denoise {
    layout: wgpu::BindGroupLayout,
    /// None for the shares (`Denoise::shares`), which need none: their
    /// pass marks the tiles itself.
    variance: Option<wgpu::ComputePipeline>,
    atrous: wgpu::ComputePipeline,
    /// The variance pass's constants, then each à-trous pass's.
    params: Vec<wgpu::Buffer>,
    /// The frame's view ([`DenoiseSeen`]), which every pass reads.
    seen: wgpu::Buffer,
    /// Which 8×8 tiles have any variance (rt_denoise.wgsl `tiles`).
    tiles: Option<wgpu::Buffer>,
    /// The size they were made for, and whether for a tint.
    params_for: Option<(u32, u32, bool)>,
    /// The variance under which a pixel is left as it is.
    floor: f32,
    /// The à-trous passes `encode` runs, of those `params` has: the lamps'
    /// take their ray tracing quality's ([`LampQuality`]), all of them at
    /// every level today.
    passes: usize,
    /// What says it still runs when Ray Reconstruction takes the traced
    /// passes undenoised (`set_raw`): `KEEP_GI`, `KEEP_REFLECTIONS` or
    /// `KEEP_LIGHTS`, `None` for one that steps aside.
    kept_under_rr: Option<&'static std::sync::atomic::AtomicBool>,
}
/// How far an indirect ray goes (m): the light bounced from further off
/// is faint, and shorter rays are quicker.
const GI_REACH: f32 = 64.0;
/// The frames the indirect light's history averages: about half a second
/// of them, 32 at 60 frames a second. A fixed count is a fourth of that
/// time at 240 frames a second: as much noise in each frame, crawling four
/// times as fast, which shows as grain on the still faces.
const GI_HISTORY_SECONDS: f32 = 32.0 / 60.0;
const GI_HISTORY_FRAMES: (f32, f32) = (32.0, 128.0);

/// The screen pixels a side of a traced pixel of the indirect light, for
/// `RtTuning::gi_step`: 2 (one pixel of each 2x2, the High quality) to 4.
/// Under 2 the passes' textures and their history would be the screen's,
/// which nothing was measured for; past 4 the light's detail goes.
fn gi_grid_step(step: u32) -> u32 {
    step.clamp(2, 4)
}

/// The world's pixels up to which a quality's grid traces as it says:
/// 1.4 times 2560 x 1440, so that a 3440 x 1440 screen keeps it.
const GI_GRID_PIXELS: u64 = 2560 * 1440 * 14 / 10;

/// The grid of the indirect light for a world of `width` x `height`: the
/// quality's (`gi_grid_step`) up to [`GI_GRID_PIXELS`], coarser past it,
/// so that a larger world traces about as many rays as that one does. The
/// indirect light is soft and upsampled through the depth: at 3840 x 2054
/// a grid of 3 gives each ray the screen's share a grid of 2 gives it at
/// 2560 x 1369, the same picture, where the grid of 2 traced 1.97 million
/// rays, half of the frame's ray tracing in a forest with a crowd
/// (24.4 ms of 42.4 on an RTX 5080 Laptop GPU, 2026-12-03). The fading
/// receivers' images ([`LayerTargets`]) take the same grid, as they took
/// the quality's.
fn gi_grid_step_at(step: u32, width: u32, height: u32) -> u32 {
    let base = gi_grid_step(step);
    if gi_grid_kept() {
        return base;
    }
    let pixels = width as u64 * height as u64;
    // the rays the quality's grid traces at GI_GRID_PIXELS
    let rays = GI_GRID_PIXELS / (base * base) as u64;
    (base..=4).find(|s| pixels / (s * s) as u64 <= rays).unwrap_or(4)
}

/// `AURORA_RT_GI_GRID=quality`: the quality's grid at every size, as
/// before [`gi_grid_step_at`], to compare the two on the grid.
fn gi_grid_kept() -> bool {
    static KEPT: OnceLock<bool> = OnceLock::new();
    *KEPT.get_or_init(|| gi_grid_kept_named(std::env::var("AURORA_RT_GI_GRID").ok().as_deref()))
}

fn gi_grid_kept_named(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim().eq_ignore_ascii_case("quality"))
}

/// The grid the log named last ([`gi_grid_news`]): 0 for the quality's own.
static GI_GRID_LOGGED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Whether the log is to name the grid `step` chosen in place of the
/// quality's `base`: when it is not the quality's, and not the one `logged`
/// already holds. A window being resized makes its targets again at each
/// size it passes through, and the line was written at each of them.
fn gi_grid_news(logged: &std::sync::atomic::AtomicU32, step: u32, base: u32) -> bool {
    // both are 2 to 4 (`gi_grid_step`)
    let now = if step == base { 0 } else { (step << 8) | base };
    logged.swap(now, std::sync::atomic::Ordering::Relaxed) != now && now != 0
}

/// The neighbours the indirect light's reuse weighs (rt_gi.wgsl
/// `NEIGHBOURS` at most), for `RtTuning::gi_neighbours`: one at least.
const GI_NEIGHBOURS: u32 = 2;
fn gi_neighbours(n: u32) -> u32 {
    n.clamp(1, GI_NEIGHBOURS)
}

fn gi_history_frames(frame_seconds: f32) -> f32 {
    (GI_HISTORY_SECONDS / frame_seconds.max(1e-4)).clamp(GI_HISTORY_FRAMES.0, GI_HISTORY_FRAMES.1)
}

/// The GI pass's constants (must match `Params` in rt_gi.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GiU {
    clip_from_world: [[f32; 4]; 4],
    world_from_clip: [[f32; 4]; 4],
    prev_clip_from_world: [[f32; 4]; 4],
    camera: [f32; 4],
    prev_camera: [f32; 4],
    lit: crate::rt_hit_light::HitLightU,
    screen: [f32; 4],
    half: [f32; 4],
    mode: [f32; 4],
    changed: [[f32; 4]; crate::rt_light_changes::MAX_CHANGES],
    changes: [f32; 4],
    lamps: [f32; 4],
    scene_clip_from_world: [[f32; 4]; 4],
    scene_world_from_clip: [[f32; 4]; 4],
    scene: [f32; 4],
    points: [[f32; 4]; POINTS],
    grid: [f32; 4],
    prev_clip_from_clip: [[f32; 4]; 4],
    jitter_back: [f32; 4],
    fibers: [[f32; 4]; FIBER_SLOTS],
    movers: [[f32; 4]; MOVER_ROWS],
    prev_eye_from_clip: [[f32; 4]; 4],
}

/// Last frame's clip position of what this frame draws at a clip position
/// (x, y, depth, 1), for a still surface.
///
/// Both matrices hold the eye's place in the region, rounded to single
/// precision (steps of 0.12 mm between 1024 and 2048 m), and a pixel seen
/// from 30 cm is about as wide: through them (rt_history.wgsl
/// `prev_pixel`) a floor close to the eye lands a pixel or two from where
/// it was, each frame, and a history read there slides along it. Here each
/// matrix is taken from its own eye, where its translation is the
/// projection's alone, and only the eye's move, exact as the difference of
/// two floats, joins them: a view that did not move gives the identity.
///
/// Each is taken without its frame's jitter too (`jitter`, `prev_jitter`:
/// `TraceLight::jitter`), which moves every frame: the place is the one
/// the eye's move alone gives a pixel, itself in a view that did not move,
/// where its own history is (rt_gi.wgsl `sky_kept`). A zero leaves a
/// matrix its jitter, and the opposite of a jitter puts one on: the
/// reflections read last frame as it was drawn, and the lights without its
/// jitter and under this frame's (`history_projection`).
///
/// Every traced history is read through it (rt_history.wgsl
/// `prev_pixel_through`). The lights' and the reflections' went through
/// `prev_pixel` until 2026-12-06: on a platform at 2,019 m the sun's shadow
/// on a skin seen from 30 cm kept four frames in rings that followed the
/// float's steps over the body, and showed as specks (grid report); at 22 m
/// it kept them all.
fn prev_clip_from_clip(
    clip_from_world: glam::Mat4,
    camera: glam::Vec3,
    jitter: glam::Vec2,
    prev: glam::Mat4,
    prev_camera: glam::Vec3,
    prev_jitter: glam::Vec2,
) -> glam::Mat4 {
    let moved = camera.as_dvec3() - prev_camera.as_dvec3();
    (clip_from_eye(prev, prev_camera, prev_jitter, moved) * clip_from_eye(clip_from_world, camera, jitter, glam::DVec3::ZERO).inverse())
        .as_mat4()
}

/// The clip space of the projection `m` of an eye at `eye`, without its
/// `jitter`, from a place told from an eye `moved` from that one: the eye's
/// place in the region, which a float rounds to its steps there, is taken
/// out of the projection in f64 and never added to the place.
fn clip_from_eye(m: glam::Mat4, eye: glam::Vec3, jitter: glam::Vec2, moved: glam::DVec3) -> glam::DMat4 {
    let m = glam::DMat4::from_translation((-jitter).as_dvec2().extend(0.0)) * m.as_dmat4();
    let turned = |v: glam::DVec3| m.x_axis * v.x + m.y_axis * v.y + m.z_axis * v.z;
    // (a perspective's own translation is its depth's alone)
    let depth = glam::DVec4::new(0.0, 0.0, m.w_axis.z + turned(eye.as_dvec3()).z, 0.0);
    glam::DMat4::from_cols(m.x_axis, m.y_axis, m.z_axis, turned(moved) + depth)
}

/// A jitter of the clip positions (`TraceLight::jitter`) in pixels of a
/// screen of `size`, y down: how far it moves the image.
fn jitter_pixels(jitter: glam::Vec2, size: (f32, f32)) -> glam::Vec2 {
    jitter * glam::Vec2::new(0.5 * size.0, -0.5 * size.1)
}

/// The traced indirect light's passes (shaders/rt_gi.wgsl).
struct Gi {
    trace_layout: wgpu::BindGroupLayout,
    reuse_layout: wgpu::BindGroupLayout,
    filter_layout: wgpu::BindGroupLayout,
    sky_layout: wgpu::BindGroupLayout,
    trace: wgpu::ComputePipeline,
    /// `trace` with the lying snow, once it shows.
    snow_trace: crate::rt_hit_light::SnowPipeline,
    reuse: wgpu::ComputePipeline,
    filter: wgpu::ComputePipeline,
    /// The light of the places the frame's impostor pictures are of
    /// (`cs_gi_pictures`), and what it reads.
    pictures: wgpu::ComputePipeline,
    pictures_layout: wgpu::BindGroupLayout,
    /// The probes' sight of the sky at half resolution (`cs_gi_sky`).
    sky: wgpu::ComputePipeline,
    buffer: wgpu::Buffer,
    denoise: Denoise,
    /// The pooling of the sky pass's shares (`GiTargets::sky`).
    shares: Denoise,
    timer: Option<Timer>,
    /// The history written last frame (`GiTargets::color` and `guide`).
    last: usize,
    /// The targets the history was written to (`Targets::serial`), None
    /// before the first frame.
    history_for: Option<u64>,
    prev_clip_from_world: glam::Mat4,
    prev_camera: glam::Vec3,
    prev_jitter: glam::Vec2,
    frame: u32,
    /// The view's last lit frame, kept through a photo and until the
    /// view's next frame (`hold_screen`).
    screen: Option<HeldScreen>,
    /// When the last frame was traced, and the frames' length smoothed
    /// (`gi_history_frames`).
    traced_at: Option<std::time::Instant>,
    frame_seconds: f32,
    /// Where the light changed, for the history to let go there.
    changes: crate::rt_light_changes::LightChanges,
    /// The probes whose light the hits the view does not see take for
    /// their ambient (rt_gi_probes.rs).
    probes: crate::rt_gi_probes::GiProbes,
    /// The neighbours whose picks the reuse weighs (`RtTuning::gi_neighbours`).
    neighbours: u32,
    /// `AURORA_RT_GI_DIAG`: the part of the work left out, to measure it.
    diag: GiDiag,
    /// `AURORA_RT_GI_DIAG=count`: the reads' work counted (rt_gi_counts.rs).
    counts: Option<crate::rt_gi_counts::GiCounts>,
}

/// `AURORA_RT_GI_DIAG` (docs/TESTING.md), a diagnosis of the traced
/// indirect light's cost: each variant leaves out one part of its work,
/// the image with it (rt_gi.wgsl `DIAG_*`), and `cycle` takes them in turn,
/// [`GiDiag::TURN`] each, so that one reading in a place gives each part's
/// time. Never set by a setting.
struct GiDiag {
    /// The variant asked for, or `CYCLE`; None without the variable.
    asked: Option<u32>,
    started: std::time::Instant,
    /// The variant of the last frame, for the log at each change.
    shown: u32,
}

/// The variants' names, by `params.grid.w`.
const GI_DIAG_NAMES: [&str; 5] = ["normal", "posed opaque", "no posed", "no hit shadows", "no probe rays"];
/// The views of what the probes give the screen (rt_gi.wgsl `DIAG_VIEW_*`),
/// numbered after the variants: not part of `cycle`, which measures costs.
const GI_VIEW_NAMES: [&str; 3] = ["view of the read's shares", "view of the sky's share", "view of the traced light"];
/// `views`: the three views in turn, [`GiDiag::VIEW_TURN`] each.
const GI_DIAG_VIEWS: u32 = u32::MAX - 3;
const GI_DIAG_CYCLE: u32 = u32::MAX;
/// `count`: the image and the work are the viewer's, counted
/// (rt_gi_counts.rs).
const GI_DIAG_COUNT: u32 = u32::MAX - 1;
/// `coarse`: the probes' first cascade is not read (gi_sample.wgsl
/// `GI_COARSE`), a stress test of the coarser cascades' long visibility
/// rays; the rest is the viewer's.
const GI_DIAG_COARSE: u32 = u32::MAX - 2;

impl GiDiag {
    const TURN: std::time::Duration = std::time::Duration::from_secs(20);
    const VIEW_TURN: std::time::Duration = std::time::Duration::from_secs(6);

    fn from_env() -> Self {
        let asked = std::env::var("AURORA_RT_GI_DIAG").ok().and_then(|v| gi_diag_named(&v));
        // (`count` keeps the viewer's image: rt_gi_counts.rs says so)
        if let Some(a) = asked.filter(|&a| a != GI_DIAG_COUNT) {
            log::warn!(
                "rt gi diag: {} (AURORA_RT_GI_DIAG, a diagnosis: the image is not the viewer's)",
                match a {
                    GI_DIAG_CYCLE => "cycle",
                    GI_DIAG_COARSE => "coarse",
                    GI_DIAG_VIEWS => "views",
                    a => gi_diag_name(a),
                }
            );
        }
        GiDiag {
            asked,
            started: std::time::Instant::now(),
            shown: 0,
        }
    }

    /// This frame's variant, 0 without the variable.
    fn variant(&mut self) -> u32 {
        let v = match self.asked {
            None => 0,
            Some(GI_DIAG_CYCLE) => gi_diag_turn(self.started.elapsed(), Self::TURN),
            Some(GI_DIAG_COUNT | GI_DIAG_COARSE) => 0,
            Some(GI_DIAG_VIEWS) => gi_view_turn(self.started.elapsed(), Self::VIEW_TURN),
            Some(v) => v,
        };
        if v != self.shown {
            log::info!("rt gi diag: now {}", gi_diag_name(v));
            self.shown = v;
        }
        v
    }

    /// For the profile's line: the variant last used, none without the
    /// variable.
    fn label(&self) -> String {
        match self.asked {
            None => String::new(),
            Some(GI_DIAG_COUNT) => ", diag count".to_owned(),
            Some(GI_DIAG_COARSE) => ", diag coarse".to_owned(),
            Some(_) => format!(", diag {}", gi_diag_name(self.shown)),
        }
    }
}

/// `AURORA_RT_GI_DIAG`'s value: a variant's number, `GI_DIAG_CYCLE`, or
/// None for a name it does not know.
fn gi_diag_named(name: &str) -> Option<u32> {
    match name.trim().to_ascii_lowercase().as_str() {
        "cycle" => Some(GI_DIAG_CYCLE),
        "count" => Some(GI_DIAG_COUNT),
        "coarse" => Some(GI_DIAG_COARSE),
        "normal" => Some(0),
        "opaque" => Some(1),
        "noposed" => Some(2),
        "noshadows" => Some(3),
        "novis" => Some(4),
        "views" => Some(GI_DIAG_VIEWS),
        "shares" => Some(5),
        "sky" => Some(6),
        "light" => Some(7),
        "skyprobes" => Some(8),
        "skyframes" => Some(9),
        "skyreference" => Some(10),
        "skysplit" => Some(11),
        "openprobes" => Some(12),
        "skyalone" => Some(13),
        "skyfresh" => Some(14),
        _ => None,
    }
}

/// `AURORA_RT_GI_DIAG=coarse`, for the probes' read (rt_gi_probes.rs).
pub(crate) fn gi_diag_coarse() -> bool {
    std::env::var("AURORA_RT_GI_DIAG").is_ok_and(|v| gi_diag_named(&v) == Some(GI_DIAG_COARSE))
}

/// A variant's or a view's name, by `params.grid.w`.
fn gi_diag_name(v: u32) -> &'static str {
    match v {
        8 => return "the sky's share from the probes alone",
        9 => return "view of the frames the sky's share averages",
        10 => return "the sky's share of each pixel's own rays, summed",
        11 => return "the sky's share: the viewer's on the left, each pixel's own rays summed on the right",
        12 => return "the reflection's share from the probes alone",
        13 => return "the sky's and the reflection's shares of each pixel's own rays, not pooled",
        14 => return "the sky's share of each pixel's own rays, of the frame alone",
        _ => {}
    }
    let v = v as usize;
    GI_DIAG_NAMES
        .get(v)
        .or_else(|| GI_VIEW_NAMES.get(v - GI_DIAG_NAMES.len()))
        .copied()
        .unwrap_or("unknown")
}

/// The view `views` shows `elapsed` after the start, `turn` each.
fn gi_view_turn(elapsed: std::time::Duration, turn: std::time::Duration) -> u32 {
    (GI_DIAG_NAMES.len() as u64 + (elapsed.as_secs_f64() / turn.as_secs_f64()) as u64 % GI_VIEW_NAMES.len() as u64) as u32
}

/// The variant `cycle` shows `elapsed` after the start, `turn` each.
fn gi_diag_turn(elapsed: std::time::Duration, turn: std::time::Duration) -> u32 {
    ((elapsed.as_secs_f64() / turn.as_secs_f64()) as u64 % GI_DIAG_NAMES.len() as u64) as u32
}

/// `AURORA_RT_REFLECT_OWN=1`: the reflections shade every hit themselves,
/// as they do one the view does not show, and take nothing from the scene
/// copy (rt_reflect.wgsl `seen`). Diagnosis: against the usual image, the
/// same reflection shows how far the two shadings are apart, which is what
/// a reflection changes by when what it shows leaves the screen.
fn reflect_own() -> bool {
    static OWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OWN.get_or_init(|| std::env::var("AURORA_RT_REFLECT_OWN").is_ok_and(|v| v.trim() == "1"))
}

const REFLECT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const REFLECT_BASE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// The share of a glossy pixel's rays that met something.
const REFLECT_COVER_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
/// The variance under which the denoiser leaves a glossy reflection alone:
/// a deviation of a thousandth of white does not show in one.
const GLOSS_NOISE_FLOOR: f32 = 1e-6;
/// The rays of a glossy pixel on a frame with no history to average them
/// with: the view's first, and a photo's, which is traced once.
const GLOSS_FIRST_RAYS: u32 = 4;
const GLOSS_STILL_RAYS: u32 = STILL_ROUNDS;

/// The rays of a glossy pixel that lost its history in a frame that has
/// one (rt_reflect.wgsl `cs_gloss`): a first frame's, and fewer once the
/// view's own turn uncovers more of the screen than the sun's further rays
/// are paid for there (`uncovered_rays`), down to the frame's one in a fast
/// turn, which shows no speck: nothing stays a frame. A still view pays
/// for none: no pixel of it has lost anything.
fn gloss_fill_rays(reproj: glam::Mat4) -> u32 {
    (1 + uncovered_rays(reproj)).min(GLOSS_FIRST_RAYS)
}

/// The reflection pass's constants (must match `Params` in rt_reflect.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ReflectU {
    clip_from_world: [[f32; 4]; 4],
    world_from_clip: [[f32; 4]; 4],
    camera: [f32; 4],
    lit: crate::rt_hit_light::HitLightU,
    screen: [f32; 4],
    mode: [f32; 4],
    prev_clip_from_world: [[f32; 4]; 4],
    /// `prev_clip_from_clip`, each frame with its jitter.
    prev_clip_from_clip: [[f32; 4]; 4],
    /// The same without either's: the mirror rays' memory.
    still_clip_from_clip: [[f32; 4]; 4],
    /// x: 1 for the history read at its old place (`ab_off`), y: 1 for the
    /// mirror rays without their memory (`ab_steady_off`), z: 1 when Ray
    /// Reconstruction reads how far the rays went (`ReflectTargets::told`),
    /// w: 0 for a moving surface's few frames as before (`ab_settle_off`).
    ab: [f32; 4],
    prev_camera: [f32; 4],
    half: [f32; 4],
    gloss: [f32; 4],
    changed: [[f32; 4]; crate::rt_light_changes::MAX_CHANGES],
    changes: [f32; 4],
    /// x: the bounced light's strength, y: the rays of a glossy pixel that
    /// lost its history (`gloss_fill_rays`; 0 for the frame's own), z: 1
    /// when a glossy reflection's history is read where its image was
    /// (`ab_image_off`).
    indirect: [f32; 4],
    /// Last frame's clip space from a place told from this frame's eye
    /// (`clip_from_eye`), and last frame's eye from this frame's.
    prev_clip_from_eye: [[f32; 4]; 4],
    moved: [f32; 4],
    movers: [[f32; 4]; MOVER_ROWS],
}

/// Last frame's projection as a traced pass reads its history through it
/// (rt_history.wgsl `prev_pixel`): last frame's without its jitter, under
/// this frame's jitter. A pixel's place is unprojected through this frame's
/// jittered projection, so through this one it lands where its surface was
/// on last frame's screen by the camera's move alone: on its own pixel's
/// centre while the view is still, whatever the two frames' jitters. Through
/// last frame's jittered projection it landed one jitter's difference away,
/// which the history's four taps (rt_lights.wgsl `history_taps`) would blur
/// a little more at each frame of a still view. The product is in f64, as
/// renderer.rs `camera_reproj`'s, and adds no error of its own.
pub(crate) fn history_projection(jittered: glam::Mat4, unjittered: glam::Mat4, prev_unjittered: glam::Mat4) -> glam::Mat4 {
    (jittered.as_dmat4() * unjittered.as_dmat4().inverse() * prev_unjittered.as_dmat4()).as_mat4()
}

/// The further rays the sun takes per 1,000 pixels of the view, over a
/// frame, from the pixels the view uncovered (`uncovered_rays`).
const UNCOVERED_BUDGET: f32 = 350.0;
/// The most a pixel sends (rt_lights.wgsl `UNCOVERED_RAYS`).
const UNCOVERED_RAYS: u32 = 7;

/// The further rays a pixel with no history in a frame that has one asks
/// the sun for (rt_lights.wgsl `cs_lights_reuse`; what it sends is what
/// the frame's rays leave it, `sun_uncovered_count`): `UNCOVERED_RAYS`, and fewer
/// once the view's own turn uncovers more of the screen than
/// `UNCOVERED_BUDGET` pays for at that count, down to none in a fast turn
/// (which shows no speck: nothing stays a frame). `reproj` is the lights'
/// `prev_clip_from_clip`; the part of the screen last frame did not show is
/// counted far away, where the eye's own move changes nothing.
pub(crate) fn uncovered_rays(reproj: glam::Mat4) -> u32 {
    const SIDE: u32 = 16;
    let mut off = 0;
    for i in 0..SIDE * SIDE {
        let ndc = (glam::UVec2::new(i % SIDE, i / SIDE).as_vec2() + 0.5) / SIDE as f32 * 2.0 - 1.0;
        let clip = reproj * glam::Vec4::new(ndc.x, ndc.y, 1.0e-6, 1.0);
        if clip.w <= 0.0 || clip.x.abs() >= clip.w || clip.y.abs() >= clip.w {
            off += 1;
        }
    }
    if off == 0 {
        return UNCOVERED_RAYS;
    }
    let part = off as f32 / (SIDE * SIDE) as f32;
    ((UNCOVERED_BUDGET / 1000.0 / part) as u32).min(UNCOVERED_RAYS)
}

/// The frame's view and light, as the reflections and the GI shade what
/// the view does not see.
pub(crate) struct TraceLight<'a> {
    /// The main view's lights by screen tile and depth, of the frame's
    /// list in its order (the whole list where the frame has none).
    pub light_sets: crate::light_tiles::LightSets,
    pub clip_from_world: glam::Mat4,
    /// The same without the anti-aliasing's jitter (`history_projection`).
    pub unjittered: glam::Mat4,
    pub camera: glam::Vec3,
    /// The jitter `clip_from_world` carries: what the anti-aliasing moved
    /// the frame's clip positions by (x right, y up), zero without it.
    pub jitter: glam::Vec2,
    pub sun_dir: glam::Vec3,
    pub sun_up: bool,
    pub sun_color: [f32; 4],
    pub sky_zenith: [f32; 4],
    pub sky_horizon: [f32; 4],
    pub ground_color: [f32; 4],
    /// Whether a PBR face's occlusion counts this frame (the frame
    /// uniform's `sky_ll.z`, AURORA_PBR_OCCLUSION).
    pub pbr_occlusion: bool,
    /// The sky's lighting model, a classic sky's own light and the haze
    /// (rt_hit_light.rs `sky_rows`).
    pub sky_rows: crate::rt_hit_light::SkyRows,
    /// The indirect light's strength (Indirect light intensity): the
    /// view's pixels take the traced indirect light times it, so a
    /// reflected face the view does not show takes the volume's light
    /// times it too.
    pub indirect_strength: f32,
    /// Where the hits find the lying snow (rt_hit_light.rs `snow_rows`),
    /// and the weather's memory they read it from (shaders/rt_snow.wgsl).
    pub snow: crate::rt_hit_light::SnowRows,
    pub snow_memory: &'a wgpu::TextureView,
}

impl TraceLight<'_> {
    /// rt_light.wgsl's `HitLight`.
    fn lit(&self) -> crate::rt_hit_light::HitLightU {
        let mut lit = [[0.0; 4]; crate::rt_hit_light::ROWS];
        lit[..5].copy_from_slice(&[
            self.sun_dir
                .normalize_or(glam::Vec3::Z)
                .extend(if self.sun_up { 1.0 } else { 0.0 })
                .to_array(),
            self.sun_color,
            self.sky_zenith,
            self.sky_horizon,
            self.ground_color,
        ]);
        // (rt_light.wgsl `HitLight.ground_color`'s w: the diagnosis alone)
        lit[4][3] = if ab_glow_map_off() { 1.0 } else { 0.0 };
        let sky_end = 5 + crate::rt_hit_light::SKY_ROWS;
        lit[5..sky_end].copy_from_slice(&self.sky_rows);
        lit[sky_end..].copy_from_slice(&self.snow);
        lit
    }

    fn sky(&self) -> crate::rt_light_changes::SkyLight {
        let rgb = |c: [f32; 4]| glam::Vec3::new(c[0], c[1], c[2]);
        crate::rt_light_changes::SkyLight {
            sun: self.sun_up.then(|| self.sun_dir.normalize_or(glam::Vec3::Z)),
            sun_color: rgb(self.sun_color),
            zenith: rgb(self.sky_zenith),
            horizon: rgb(self.sky_horizon),
            ground: rgb(self.ground_color),
        }
    }
}

/// The traced reflections' passes (shaders/rt_reflect.wgsl): the mirror
/// ray's, then the glossy rays', their denoiser and their filter.
struct Reflect {
    /// Bound at group 3 without the traced indirect light's probes.
    empty_gi: wgpu::BindGroup,
    layout: wgpu::BindGroupLayout,
    gloss_layout: wgpu::BindGroupLayout,
    filter_layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    gloss: wgpu::ComputePipeline,
    /// `pipeline` and `gloss` with the lying snow, once it shows.
    snow: crate::rt_hit_light::SnowPipeline,
    snow_gloss: crate::rt_hit_light::SnowPipeline,
    filter: wgpu::ComputePipeline,
    buffer: wgpu::Buffer,
    denoise: Denoise,
    timer: Option<Timer>,
    /// The glossy history written last frame (`ReflectTargets::color`,
    /// `guide` and `cover`) and the mirror rays' image
    /// (`ReflectTargets::sharp`), and the targets they were written to
    /// (`Targets::serial`), None before the first frame.
    last: usize,
    history_for: Option<u64>,
    prev_clip_from_world: glam::Mat4,
    prev_camera: glam::Vec3,
    /// The jitter `prev_clip_from_world` carries.
    prev_jitter: glam::Vec2,
    frame: u32,
    /// When the last frame was traced, and the frames' length smoothed
    /// (`gi_history_frames`).
    traced_at: Option<std::time::Instant>,
    frame_seconds: f32,
}

/// What the last frame traced (AURORA_PROFILE).
#[derive(Clone, Copy, Debug, Default)]
pub struct RtStats {
    /// Placed faces traced, and those of them in the top level built each
    /// frame.
    pub instances: usize,
    pub moving: usize,
    /// The still ones merged by cell, their cells' levels, those made last
    /// frame and those that wait.
    pub merged: usize,
    pub cells: usize,
    pub cells_built: usize,
    pub cells_waiting: usize,
    pub bottoms: usize,
    pub built: usize,
    pub built_triangles: u64,
    pub waiting: usize,
    pub posed_faces: usize,
    pub posed_vertices: u64,
    pub skeletons: usize,
    pub skeletons_built: usize,
}

/// What an effect turned on needs and the ray tracer lacks
/// ([`RtShadows::parts_maker`]), made like it on a worker thread.
pub(crate) struct Parts {
    reflect: Option<Reflect>,
    gi: Option<Gi>,
}

pub(crate) struct RtShadows {
    /// Its number, no other ray tracer's and never 0: the main thread
    /// starts what it follows for one from nothing when another one draws
    /// (`FrameResult::rt`).
    pub(crate) made: u32,
    layout: wgpu::BindGroupLayout,
    /// The scene's tables as the ray-traced passes read them (group 1 of
    /// rt_common.wgsl).
    scene_layout: wgpu::BindGroupLayout,
    /// A buffer past the device's binding size was logged.
    warned: bool,
    pipeline: wgpu::ComputePipeline,
    buffer: wgpu::Buffer,
    bottoms: HashMap<Key, Bottom>,
    /// The making of the levels, which a full video memory refuses
    /// (rt_levels.rs).
    making: crate::rt_levels::Making,
    /// The bottom levels nothing uses any more, with the frame each was
    /// retired on, the oldest first ([`RETIRE_FRAMES`]).
    retired: VecDeque<(u64, wgpu::Blas)>,
    /// The arena buffers the bottom levels were built from: a new one
    /// (the arena grew) builds them all again.
    arena: Option<(wgpu::Buffer, wgpu::Buffer)>,
    tlas: Option<wgpu::Tlas>,
    /// The still faces the top level is made of (`Faces::still`), and
    /// their set's number: it stands, with no build, until another comes.
    still: Arc<Vec<Instance>>,
    set: Option<u64>,
    /// How the rays trace the glass, from what they meet.
    glass: GlassRays,
    /// The merged cells of the set (`Faces::cells`), their levels by key,
    /// those of `cells` whose level is to make (the next one last), and
    /// the records of the levels the top level places, one after the
    /// other (rt_common.wgsl `merged_records`).
    cells: Arc<Vec<Cell>>,
    merged: HashMap<u64, Merged>,
    cell_queue: Vec<usize>,
    merged_records: wgpu::Buffer,
    merged_list: Vec<u32>,
    merged_faces: usize,
    /// The texture animations' clock, then where a ray starts further off
    /// (rt_common.wgsl `tex_clock`; `write_texture_clock`, [`ray_late`]).
    tex_clock: wgpu::Buffer,
    /// [`ray_late`] of the last frame traced.
    late: [f32; 2],
    /// The geometries of `still` with no bottom level yet, the next one
    /// last.
    queue: Vec<Key>,
    /// The top level lacks faces of `still` whose bottom levels waited.
    stale: bool,
    /// The frame the top level was last built, the faces it then placed,
    /// and its builds since the last log.
    built_at: u64,
    scene_instances: usize,
    scene_builds: u32,
    /// The most skeletons left waiting in a frame, and the farthest one's
    /// level stood behind it, since the last log line; and the longest any
    /// waited, in frames.
    left_waiting: (u32, f32),
    waited: u32,
    /// The measure [`next_budget`] is given at the timer's next report.
    paced: Paced,
    /// The frame's places for the see-through rigged layers
    /// ([`Faces::fibers`]), for the indirect light's pass.
    fibers: Vec<[f32; 4]>,
    /// The things that moved ([`Faces::movers`]), for the same pass.
    movers: ([[f32; 4]; MOVER_ROWS], usize),
    /// The still faces by size, for the log: how many have up to 64, 256,
    /// 1024 and 4096 triangles or more, and their triangles.
    still_sizes: [(u32, u64); 5],
    /// `Faces::why`, `Faces::spent` and the set's number at the last log,
    /// and since then: the frames encoded, the time it took on the render
    /// thread (µs) in all, at most, and on the frames a set came.
    why: [u64; 10],
    spent: [u64; 3],
    logged_set: u64,
    /// The last [`Faces::rebased`] seen.
    rebased: u64,
    cpu: Cpu,
    frame: u64,
    /// The frame's point lights (rt_light.wgsl `Light`, in the frame
    /// uniform's order) and how many: written by [`Self::encode_lights`],
    /// for its pass and for the hits the reflections and the indirect light
    /// shade.
    lamps: wgpu::Buffer,
    lamps_count: u32,
    /// Whether one of them moved since the last frame.
    lamps_moved: bool,
    /// The sun's pass's constants as `write` left them, for a photo's later
    /// rounds (`retrace`).
    sun: ParamsU,
    /// A photo's lamps as its first round listed them, for the others.
    lamps_still: Vec<TracedLightU>,
    pub stats: RtStats,
    timer: Option<Timer>,
    poser: Poser,
    reflect: Option<Reflect>,
    gi: Option<Gi>,
    lights: Option<Lights>,
    /// `AURORA_RT_NOISE=1`: the traced lights' speckle measured (rt_noise.rs).
    noise: Option<crate::rt_noise::NoiseMeter>,
    /// The posed top level holds a skeleton this frame.
    posed_live: bool,
    /// Whether it holds a placed face that moves and stops a ray.
    posed_placed: bool,
}

/// The frames since the timer's last report, for [`next_budget`].
struct Paced {
    /// The last frame's start.
    last: std::time::Instant,
    /// The frames, and their time (ms, each frame's up to
    /// [`POSE_FRAME_MS`]: a pause or a load is no slow frame).
    frames: u32,
    ms: f64,
}

impl Paced {
    fn new(last: std::time::Instant) -> Self {
        Self { last, frames: 0, ms: 0.0 }
    }
}

/// Readbacks in flight for the pass's timestamps.
const RING: usize = 4;

/// What the frames a [`Timer`] measured weighed (the shadows': the vertices
/// they posed), kept with each readback until its timestamps are taken: a
/// mean of the times is of the frames whose timestamps were accepted, and
/// what is divided by it has to be of those same frames. A frame that is
/// not timed, one whose timestamps are refused ([`one_frame`]) and one
/// still in flight at a report are in no time the report has.
#[derive(Default)]
struct Weighed {
    /// This frame's, until its timestamps go to a readback.
    frame: u64,
    slots: [u64; RING],
    /// Of the timestamps accepted since the last report.
    sum: u64,
}

impl Weighed {
    fn frame(&mut self, weight: u64) {
        self.frame = weight;
    }

    /// This frame's timestamps go to the readback `slot`.
    fn stamped(&mut self, slot: usize) {
        self.slots[slot] = self.frame;
    }

    /// The timestamps of `slot` are read: one frame's, or refused.
    fn taken(&mut self, slot: usize, accepted: bool) {
        if accepted {
            self.sum += self.slots[slot];
        }
    }

    fn report(&mut self) -> u64 {
        std::mem::take(&mut self.sum)
    }
}

/// The GPU time of a pass's steps: a timestamp at each step's start and one
/// at the last one's end, resolved and read back a few frames later; their
/// averages come out every [`Timer::REPORT`] frames. The shadows have four
/// (before the pose, after it, before the trace, after it), the reflections
/// two.
pub(crate) struct Timer {
    /// The set this frame's passes write; on Metal its readback's own
    /// ([`Later`]).
    pub(crate) queries: wgpu::QuerySet,
    /// Timestamps a frame writes.
    count: u32,
    resolve: wgpu::Buffer,
    ring: Vec<(wgpu::Buffer, std::sync::Arc<std::sync::atomic::AtomicU8>)>,
    next: usize,
    period_ns: f32,
    sums: Vec<f64>,
    samples: u32,
    frames: u32,
    later: Option<Later>,
    weighed: Weighed,
    /// What the frames of the last report weighed ([`Timer::weigh`]).
    pub(crate) weight: u64,
}

/// Metal: one frame in [`Later::EVERY`] is timed, and its timestamps are
/// read at the end of a later frame, once the GPU has finished it. An Apple
/// GPU writes them when the frame's commands complete: read by those same
/// commands, right after the passes, they were an earlier frame's or none,
/// and the read stood between the frame's passes. Reading them costs frame
/// time wherever it is. Everything traced, with the profile's timers
/// (five), the frame took (Apple M5 Pro, 2026-12-12, ms): 28.8 with none
/// read, 36 read by the frame's own commands after each trace, 31.4 a
/// finished frame's read there instead, 30.0 read at the frame's end, 28.9
/// one frame in eight read there. The frame's own timer reads at the
/// frame's end too (renderer.rs `GpuTimer::slot_sets`).
struct Later {
    queue: wgpu::Queue,
    /// One set per readback of the ring.
    sets: Vec<wgpu::QuerySet>,
    /// The set of a frame that is not timed: never read.
    spare: wgpu::QuerySet,
    /// The readback of this frame's set, in a frame that is timed.
    slot: Option<usize>,
    /// Frames since the last one timed.
    since: u32,
    /// What a mark's pass runs ([`Timer::mark`]), in a timer that has some.
    mark: Option<wgpu::ComputePipeline>,
}

impl Later {
    /// Frames from one timed to the next: the means are of 30 frames in
    /// [`Timer::REPORT`], and the reads cost an eighth.
    const EVERY: u32 = 8;
}

/// Whether `stamps` are one frame's, all written: none is 0 (a timestamp
/// the GPU never wrote: its step would be the hours the clock has run), and
/// none is before the one before it (a step timed in an earlier frame).
fn one_frame(stamps: &[u64]) -> bool {
    stamps.first().is_some_and(|&first| first != 0) && stamps.windows(2).all(|w| w[1] >= w[0])
}

/// `Timer::ring` states.
const FREE: u8 = 0;
const WRITTEN: u8 = 1;
const MAPPING: u8 = 2;
const MAPPED: u8 = 3;
/// [`Later`]: the frame wrote the readback's set, and is to be submitted.
const STAMPED: u8 = 4;
/// [`Later`]: the GPU has that frame.
const RUNNING: u8 = 5;
/// [`Later`]: the GPU has finished that frame, its set is read next.
const DONE: u8 = 6;

impl Timer {
    const REPORT: u32 = 240;

    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, count: u32) -> Option<Self> {
        // the timings are the profile's: nothing is measured, read back or
        // logged in a run without AURORA_PROFILE (but the shadows' own:
        // `Timer::pacing`)
        if !crate::renderer::profile() {
            return None;
        }
        Self::made(device, queue, count, false)
    }

    /// A timer in every run, on a device with timestamps: the shadows',
    /// whose pose and build times set what a frame poses ([`next_budget`]).
    /// It times between passes too ([`Timer::mark`]).
    fn pacing(device: &wgpu::Device, queue: &wgpu::Queue, count: u32) -> Option<Self> {
        Self::made(device, queue, count, true)
    }

    fn made(device: &wgpu::Device, queue: &wgpu::Queue, count: u32, marks: bool) -> Option<Self> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let set = || {
            device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("rt timer"),
                ty: wgpu::QueryType::Timestamp,
                count,
            })
        };
        let queries = set();
        let later = (device.adapter_info().backend == wgpu::Backend::Metal).then(|| Later {
            queue: queue.clone(),
            sets: (0..RING).map(|_| set()).collect(),
            spare: queries.clone(),
            slot: None,
            since: Later::EVERY,
            mark: marks.then(|| {
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("rt timer mark"),
                    source: wgpu::ShaderSource::Wgsl("@compute @workgroup_size(1) fn mark() {}".into()),
                });
                device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                    label: Some("rt timer mark"),
                    layout: None,
                    module: &module,
                    entry_point: Some("mark"),
                    compilation_options: Default::default(),
                    cache: None,
                })
            }),
        });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rt timestamps"),
            size: count as u64 * 8,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let ring = (0..RING)
            .map(|_| {
                let b = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("rt timestamps readback"),
                    size: crate::readback::readback_size(count as u64 * 8),
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                (b, std::sync::Arc::new(std::sync::atomic::AtomicU8::new(FREE)))
            })
            .collect();
        Some(Self {
            queries,
            count,
            resolve,
            ring,
            next: 0,
            period_ns: queue.get_timestamp_period(),
            sums: vec![0.0; count as usize - 1],
            samples: 0,
            frames: 0,
            later,
            weighed: Weighed::default(),
            weight: 0,
        })
    }

    /// The timestamp `index`, between two passes: the start of a pass of
    /// its own, empty. On Metal the pass runs a shader that does nothing:
    /// an Apple GPU keeps no time for a pass with nothing in it, and the
    /// timestamp stayed 0. It runs in the frames that are not timed too:
    /// left out of those, the frame took 1 ms more with everything traced
    /// and 0.5 ms more with the indirect light alone (Apple M5 Pro,
    /// 2026-12-12; the mark before the pose is the one that counts).
    pub(crate) fn mark(&self, encoder: &mut wgpu::CommandEncoder, label: &str, index: u32) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(label),
            timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                query_set: &self.queries,
                beginning_of_pass_write_index: Some(index),
                end_of_pass_write_index: None,
            }),
        });
        if let Some(mark) = self.later.as_ref().and_then(|later| later.mark.as_ref()) {
            pass.set_pipeline(mark);
            pass.dispatch_workgroups(1, 1, 1);
        }
    }

    /// Whether this frame's times are read, between [`Timer::harvest`] and
    /// [`Timer::resolve`]: every frame's, on Metal ([`Later`]) one frame's
    /// in [`Later::EVERY`].
    #[cfg(test)]
    pub(crate) fn timed(&self) -> bool {
        self.later.as_ref().is_none_or(|later| later.slot.is_some())
    }

    /// What this frame weighs, for [`Timer::weight`] if its timestamps are
    /// taken.
    pub(crate) fn weigh(&mut self, weight: u64) {
        self.weighed.frame(weight);
    }

    /// Before this frame's work: the readbacks the last frames wrote are
    /// mapped, those mapped are read. Every [`Timer::REPORT`] frames, the
    /// mean time of each step (ms) and the frames they cover. On Metal
    /// ([`Later`]) the frame's set is chosen too: a readback's own in a
    /// frame that is timed, the spare one in the others.
    pub(crate) fn harvest(&mut self) -> Option<(Vec<f64>, u32)> {
        use std::sync::atomic::Ordering;
        let n = self.count as usize;
        for (slot, (buffer, state)) in self.ring.iter().enumerate() {
            match state.load(Ordering::Acquire) {
                STAMPED => {
                    // (its frame is submitted: the GPU's word that it is done)
                    if let Some(later) = &self.later {
                        state.store(RUNNING, Ordering::Release);
                        let state = state.clone();
                        later.queue.on_submitted_work_done(move || state.store(DONE, Ordering::Release));
                    }
                }
                WRITTEN => {
                    state.store(MAPPING, Ordering::Release);
                    let state = state.clone();
                    buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                        state.store(if r.is_ok() { MAPPED } else { FREE }, Ordering::Release);
                    });
                }
                MAPPED => {
                    if let Ok(data) = buffer.slice(..).get_mapped_range() {
                        let mut t = vec![0u64; n];
                        bytemuck::cast_slice_mut::<u64, u8>(&mut t).copy_from_slice(&data[..n * 8]);
                        let accepted = one_frame(&t);
                        if accepted {
                            let ms = |a: u64, b: u64| (b - a) as f64 * self.period_ns as f64 / 1e6;
                            for (k, sum) in self.sums.iter_mut().enumerate() {
                                *sum += ms(t[k], t[k + 1]);
                            }
                            self.samples += 1;
                        }
                        self.weighed.taken(slot, accepted);
                    }
                    buffer.unmap();
                    state.store(FREE, Ordering::Release);
                }
                _ => {}
            }
        }
        if let Some(later) = &mut self.later {
            later.since += 1;
            later.slot = (later.since >= Later::EVERY)
                .then(|| self.ring.iter().position(|(_, state)| state.load(Ordering::Acquire) == FREE))
                .flatten();
            self.queries = later.slot.map_or(&later.spare, |slot| &later.sets[slot]).clone();
        }
        self.frames += 1;
        if self.frames < Self::REPORT || self.samples == 0 {
            return None;
        }
        let k = self.samples as f64;
        let means = self.sums.iter().map(|s| s / k).collect();
        let samples = self.samples;
        self.sums.iter_mut().for_each(|s| *s = 0.0);
        self.samples = 0;
        self.frames = 0;
        self.weight = self.weighed.report();
        Some((means, samples))
    }

    /// Metal ([`Later`]), at the frame's end: the timestamps of the frames
    /// the GPU has finished since, to their readbacks.
    pub(crate) fn read(&mut self, encoder: &mut wgpu::CommandEncoder) {
        use std::sync::atomic::Ordering;
        let Some(later) = &self.later else { return };
        for ((buffer, state), set) in self.ring.iter().zip(&later.sets) {
            if state.load(Ordering::Acquire) == DONE {
                encoder.resolve_query_set(set, 0..self.count, &self.resolve, 0);
                encoder.copy_buffer_to_buffer(&self.resolve, 0, buffer, 0, self.count as u64 * 8);
                state.store(WRITTEN, Ordering::Release);
            }
        }
    }

    /// After this frame's work: its timestamps to a free readback. On
    /// Metal ([`Later`]) a timed frame's wait for the GPU instead
    /// ([`Timer::read`]).
    pub(crate) fn resolve(&mut self, encoder: &mut wgpu::CommandEncoder) {
        use std::sync::atomic::Ordering;
        if let Some(later) = &mut self.later {
            if let Some(slot) = later.slot.take() {
                self.ring[slot].1.store(STAMPED, Ordering::Release);
                self.weighed.stamped(slot);
                later.since = 0;
            }
            return;
        }
        encoder.resolve_query_set(&self.queries, 0..self.count, &self.resolve, 0);
        let (buffer, state) = &self.ring[self.next];
        if state.load(Ordering::Acquire) == FREE {
            encoder.copy_buffer_to_buffer(&self.resolve, 0, buffer, 0, self.count as u64 * 8);
            state.store(WRITTEN, Ordering::Release);
            self.weighed.stamped(self.next);
            self.next = (self.next + 1) % RING;
        }
    }
}

impl RtShadows {
    /// The ray tracer of a device opened with ray queries, tracing
    /// `options` ([`traced`], with the sun's shadows). Its pipelines are
    /// the driver's to compile, seconds the first time on a PC: the
    /// renderer makes it on a worker thread.
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, textures: &wgpu::BindGroupLayout, options: crate::RayTracing) -> Self {
        static MADE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let made = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed).wrapping_add(1).max(1);
        // (a renderer made again, after a device lost, measures its card
        // anew)
        POSE_BUDGET.store(POSED_VERTICES, std::sync::atomic::Ordering::Relaxed);
        let cull = Override::from_env().cull;
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("rt shadows"),
            source: wgpu::ShaderSource::Wgsl(source(&[RT_VIEW, RT_SUN, include_str!("shaders/rt_shadows.wgsl")]).into()),
        });
        let scene_entries: Vec<wgpu::BindGroupLayoutEntry> = (0..11).map(|b| storage_entry(b, true)).collect();
        let scene_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt scene"),
            entries: &scene_entries,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt shadows"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<ParamsU>() as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::AccelerationStructure { vertex_return: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: RESULT_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::AccelerationStructure { vertex_return: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: RESULT_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                storage_entry(7, false),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rt shadows"),
            bind_group_layouts: &[Some(&layout), Some(&scene_layout), Some(textures)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("rt shadows"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("cs_trace"),
            compilation_options: Default::default(),
            cache: None,
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rt shadows"),
            size: std::mem::size_of::<ParamsU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        log::info!("ray tracing on: {options:?} ({cull:?} faces culled)");
        Self {
            layout,
            pipeline,
            buffer,
            bottoms: HashMap::new(),
            making: crate::rt_levels::Making::new(),
            retired: VecDeque::new(),
            arena: None,
            tlas: None,
            still: Arc::default(),
            set: None,
            glass: GlassRays::new(device),
            cells: Arc::default(),
            merged: HashMap::new(),
            cell_queue: Vec::new(),
            merged_records: records_buffer(device, "rt shadows merged records", 4096),
            merged_list: Vec::new(),
            merged_faces: 0,
            tex_clock: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("rt texture clock"),
                size: 16,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            late: [0.0; 2],
            queue: Vec::new(),
            stale: true,
            built_at: 0,
            scene_instances: 0,
            scene_builds: 0,
            left_waiting: (0, 0.0),
            waited: 0,
            fibers: Vec::new(),
            movers: ([[0.0; 4]; MOVER_ROWS], 0),
            still_sizes: [(0, 0); 5],
            why: [0; 10],
            spent: [0; 3],
            logged_set: 0,
            rebased: 0,
            cpu: Cpu::default(),
            frame: 0,
            lamps: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("rt lights list"),
                size: (std::mem::size_of::<TracedLightU>() * MAX_TRACED_LIGHTS) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            lamps_count: 0,
            lamps_moved: false,
            sun: ParamsU::zeroed(),
            lamps_still: Vec::new(),
            stats: RtStats::default(),
            timer: Timer::pacing(device, queue, 4),
            paced: Paced::new(std::time::Instant::now()),
            poser: Poser::new(device, &scene_layout),
            reflect: options.reflections.then(|| Reflect::new(device, queue, &scene_layout, textures)),
            gi: options.indirect.then(|| Gi::new(device, queue, &scene_layout, textures)),
            lights: Some(Lights::new(device, queue, &scene_layout, textures, options.lights)),
            noise: crate::rt_noise::asked().then(|| crate::rt_noise::NoiseMeter::new(device)),
            posed_live: false,
            posed_placed: false,
            scene_layout,
            warned: false,
            made,
        }
    }
}

/// The parts of a skeleton's faces `run`, each with what its rays are met
/// by ([`Level::parts`]).
fn posed_parts(run: &[Posed]) -> impl Iterator<Item = (&[Posed], u32)> {
    let (solid, strands) = run.split_at(run.partition_point(|f| !f.strands));
    [(solid, SOLID), (strands, STRANDS)].into_iter().filter(|(run, _)| !run.is_empty())
}

impl Poser {
    fn new(device: &wgpu::Device, scene_layout: &wgpu::BindGroupLayout) -> Self {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("rt shadows pose"),
            source: wgpu::ShaderSource::Wgsl(source(&[include_str!("shaders/rt_pose.wgsl")]).into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt shadows pose"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<PoseParams>() as u64),
                    },
                    count: None,
                },
                storage_entry(1, true),
                storage_entry(2, false),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rt shadows pose"),
            bind_group_layouts: &[Some(&layout), Some(scene_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("rt shadows pose"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("cs_pose"),
            compilation_options: Default::default(),
            cache: None,
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rt shadows pose"),
            size: std::mem::size_of::<PoseParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            layout,
            pipeline,
            params,
            faces: None,
            vertices: None,
            records: posed_records_buffer(device, 4096),
            record_list: Vec::new(),
            record_scratch: Vec::new(),
            levels: HashMap::new(),
            tlas: None,
            placed: Vec::new(),
            bald: false,
            movers: 0,
            filled: 0,
            offsets: Vec::new(),
            baked: Vec::new(),
            table: Vec::new(),
            frame: 0,
            ceiling: posed_ceiling(&device.limits()),
            heavy: 0,
        }
    }

    /// Poses the faces of the skeletons built again this frame into the
    /// posed buffer ([`place_groups`]), then those of `cells` in their
    /// order (`baked`: the ones that fit), up to the frame's budget in all
    /// ([`pose_budget`]): the skeletons' faces and vertices posed.
    fn pose(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_group: &wgpu::BindGroup,
        faces: &Faces,
        cells: &[&Cell],
    ) -> (usize, u32) {
        self.frame += 1;
        self.table.clear();
        self.offsets.clear();
        self.baked.clear();
        let mut total = place_groups(faces, self.ceiling, &mut self.offsets, &mut self.table);
        if total > POSED_VERTICES {
            self.heavy = self.frame;
        }
        let skeletons = (self.table.len(), total as u32);
        // (the cells in what the skeletons left of the frame's budget)
        let budget = pose_budget(self.ceiling);
        for cell in cells {
            if total + cell.vertices as u64 > budget {
                break;
            }
            self.baked.push(total as u32);
            for f in cell.faces.iter() {
                self.table.push(PoseFace {
                    record: f.record,
                    base_vertex: f.base_vertex,
                    first_index: f.first_index,
                    index_count: f.index_count,
                    out_offset: total as u32,
                    _pad: [0; 3],
                });
                total += f.index_count as u64;
            }
        }
        if total == 0 {
            return (0, 0);
        }
        let table_bytes = (self.table.len() * std::mem::size_of::<PoseFace>()) as u64;
        if self.faces.as_ref().is_none_or(|b| b.size() < table_bytes) {
            self.faces = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("rt shadows posed faces"),
                size: table_bytes.next_power_of_two().max(4096),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let bytes = total.next_power_of_two().max(3 << 10) * POSED_BYTES;
        // (the room a heavy nearest avatar took is given back once it has
        // not been posed for a while)
        let kept = self.frame - self.heavy <= HEAVY_KEPT;
        let roomy = (POSED_VERTICES * POSED_BYTES).max(bytes);
        if !self
            .vertices
            .as_ref()
            .is_some_and(|b| b.size() >= bytes && (kept || b.size() <= roomy))
        {
            self.vertices = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("rt shadows posed vertices"),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::BLAS_INPUT,
                mapped_at_creation: false,
            }));
        }
        let (Some(table), Some(posed)) = (self.faces.as_ref(), self.vertices.as_ref()) else {
            self.offsets.clear();
            self.baked.clear();
            return (0, 0);
        };
        queue.write_buffer(table, 0, bytemuck::cast_slice(&self.table));
        // (a thread a triangle, rt_pose.wgsl)
        let workgroups = (total as u32 / 3).div_ceil(64).max(1);
        let x = workgroups.min(65_535);
        let y = workgroups.div_ceil(x);
        let params = PoseParams {
            counts: [self.table.len() as u32, total as u32, 0, x * 64],
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt shadows pose"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: table.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: posed.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("rt shadows pose"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.set_bind_group(1, scene_group, &[]);
        pass.dispatch_workgroups(x, y, 1);
        skeletons
    }

    /// Builds the bottom levels of the skeletons posed this frame, and the
    /// top level (with its faces' records) of the skeletons and of
    /// `movers`, the placed faces that move, when a skeleton was built,
    /// the skeletons changed or a face moves: the levels built, and the
    /// skeletons the top level holds.
    fn build(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        faces: &Faces,
        movers: &[Mover<'_>],
        joints: bool,
        making: &mut crate::rt_levels::Making,
    ) -> (usize, usize) {
        let frame = self.frame;
        // a level made for each skeleton built with faces its level was
        // not made for
        for &(g, _) in &self.offsets {
            let group = faces.groups[g];
            if self.levels.get(&group.key).is_some_and(|l| l.faces == group.faces) {
                continue;
            }
            let run = faces
                .posed
                .get(group.first as usize..(group.first + group.count) as usize)
                .unwrap_or(&[]);
            let parts: Option<Vec<Part>> = posed_parts(run)
                .map(|(run, mask)| {
                    let sizes: Vec<_> = run.iter().map(|f| posed_size(f.index_count, f.opaque)).collect();
                    let blas = making.blas(
                        device,
                        "rt shadows skeleton",
                        posed_build_flags(),
                        posed_update(),
                        wgpu::BlasGeometrySizeDescriptors::Triangles {
                            descriptors: sizes.clone(),
                        },
                    )?;
                    Some(Part {
                        blas,
                        mask,
                        records: run.iter().map(|f| f.record).collect(),
                        sizes,
                    })
                })
                .collect();
            let Some(parts) = parts else {
                // refused (rt_levels.rs): the skeleton is not traced, nor
                // its level of other faces built from these, and it is
                // posed again for a later try
                self.levels.remove(&group.key);
                crate::rt_levels::lose_skeleton(group.key);
                continue;
            };
            self.levels.insert(
                group.key,
                Level {
                    parts,
                    faces: group.faces,
                    used: frame,
                },
            );
        }
        for group in &faces.groups {
            if let Some(level) = self.levels.get_mut(&group.key) {
                level.used = frame;
            }
        }
        self.levels.retain(|_, l| l.used == frame);
        let held = || faces.groups.iter().filter(|g| self.levels.contains_key(&g.key));
        let placed: Vec<(u32, [f32; 12])> = held().map(|g| (g.key, g.place)).collect();
        // the faces' records, each skeleton's where its instance says, then
        // each moving face's own, each after how its instance moved
        // ([`Motion`]): written on the frames the top level stands too,
        // which a skeleton's pace outlasts
        let mut list = std::mem::take(&mut self.record_scratch);
        list.clear();
        let parts_of = |key: u32| self.levels.get(&key).map_or(&[][..], |l| &l.parts[..]);
        let starts = motion_records(
            &mut list,
            joints,
            held().flat_map(|g| parts_of(g.key).iter().map(|p| (g.motion, &p.records[..]))),
        );
        let mover_starts = motion_records(
            &mut list,
            joints,
            movers.iter().map(|m| (m.motion, std::slice::from_ref(&m.record))),
        );
        if list != self.record_list {
            let bytes = (list.len().max(1) * 4) as u64;
            if self.records.size() < bytes {
                self.records = posed_records_buffer(device, bytes.next_power_of_two());
            }
            queue.write_buffer(&self.records, 0, bytemuck::cast_slice(&list));
            std::mem::swap(&mut self.record_list, &mut list);
        }
        self.record_scratch = list;
        // nothing posed, the same skeletons where they were, no face that
        // moves (nor one to take out): the top level stands
        let bald = ab_hair_off();
        if self.offsets.is_empty() && placed == self.placed && bald == self.bald && movers.is_empty() && self.movers == 0 {
            return (0, placed.len());
        }
        let wanted = (starts.len() + movers.len()).max(1).next_power_of_two().max(64);
        if self.tlas.as_ref().is_none_or(|t| !fits(t.get().len(), wanted)) {
            let Some(tlas) = making.tlas(device, "rt shadows skeletons", wanted as u32) else {
                // refused (rt_levels.rs): nothing posed is traced until it
                // is made, and the levels made for this frame's poses, now
                // not built, are made again with the skeletons posed again
                for &(g, _) in &self.offsets {
                    let key = faces.groups[g].key;
                    self.levels.remove(&key);
                    crate::rt_levels::lose_skeleton(key);
                }
                self.tlas = None;
                self.placed.clear();
                self.movers = 0;
                self.filled = 0;
                return (0, 0);
            };
            self.tlas = Some(tlas);
            self.filled = 0;
        }
        let Some(tlas) = self.tlas.as_mut() else {
            return (0, 0);
        };
        {
            // this frame's slots, and those the last build filled past
            // them, which would keep its instances
            let filled = starts.len() + movers.len();
            let slots = filled.max(std::mem::replace(&mut self.filled, filled));
            let slots = tlas.get_mut_slice(0..slots).expect("the top level's own slots");
            let parts = placed
                .iter()
                .flat_map(|(key, place)| self.levels.get(key).into_iter().flat_map(|l| &l.parts).map(move |p| (p, *place)));
            // a skeleton's faces are met from both sides: its level is posed
            // in the world, all its faces together (an Aurora difference: the
            // Legacy Viewer's maps cull an avatar's backs too, which a closed
            // body does not show), and placed where its anchor took it since
            let parts = parts.zip(&starts).map(|((part, place), &start)| {
                let mask = if bald && part.mask == STRANDS { 0 } else { part.mask as u8 };
                wgpu::TlasInstance::new(&part.blas, place, start & 0xff_ffff, mask)
                    .with_flags(wgpu::TlasInstanceFlags::TRIANGLE_FACING_CULL_DISABLE)
            });
            let movers = movers.iter().zip(&mover_starts).map(|(mover, &start)| {
                wgpu::TlasInstance::new(mover.blas, mover.transform, start & 0xff_ffff, mover.mask).with_flags(mover.flags)
            });
            let mut instances = parts.chain(movers);
            for slot in slots {
                *slot = instances.next();
            }
        }
        let entries: Vec<wgpu::BlasBuildEntry<'_>> = match self.vertices.as_ref() {
            Some(buffer) => self
                .offsets
                .iter()
                .filter_map(|&(g, offset)| Some((self.levels.get(&faces.groups[g].key)?, offset)))
                .flat_map(|(level, offset)| {
                    let mut first = offset;
                    level.parts.iter().map(move |part| {
                        let geometries = part
                            .sizes
                            .iter()
                            .map(|size| {
                                let geometry = wgpu::BlasTriangleGeometry {
                                    size,
                                    vertex_buffer: buffer,
                                    first_vertex: first,
                                    vertex_stride: POSED_BYTES,
                                    index_buffer: None,
                                    first_index: None,
                                    transform_buffer: None,
                                    transform_buffer_offset: None,
                                };
                                first += size.vertex_count;
                                geometry
                            })
                            .collect();
                        wgpu::BlasBuildEntry {
                            blas: &part.blas,
                            geometry: wgpu::BlasGeometries::TriangleGeometries(geometries),
                        }
                    })
                })
                .collect(),
            None => Vec::new(),
        };
        encoder.build_acceleration_structures(entries.iter(), std::iter::once(&*tlas));
        let built = entries.len();
        drop(entries);
        self.placed = placed;
        self.bald = bald;
        self.movers = movers.len();
        (built, self.placed.len())
    }

    /// The posed top level to trace this frame, if it holds a skeleton or
    /// a moving face.
    fn traced(&self) -> Option<&wgpu::Tlas> {
        self.tlas.as_ref().filter(|_| !self.placed.is_empty() || self.movers > 0)
    }

    /// Every level let go of, to be made again ([`RtShadows::start_afresh`]).
    fn start_afresh(&mut self) {
        self.levels.clear();
        self.tlas = None;
        self.placed.clear();
        self.movers = 0;
        self.filled = 0;
        crate::rt_levels::lose_skeletons();
    }
}

/// Adds to the posed top level's records those of `instances`, each after
/// how it moved ([`Motion::words`]): where each one's records start, which
/// its instance carries (rt_common.wgsl `hit_of`, `caster_shift`).
fn motion_records<'a>(list: &mut Vec<u32>, joints: bool, instances: impl Iterator<Item = (Motion, &'a [u32])>) -> Vec<u32> {
    instances
        .map(|(motion, records)| {
            list.extend_from_slice(&motion.words(joints));
            let start = list.len() as u32;
            list.extend_from_slice(records);
            start
        })
        .collect()
}

fn posed_records_buffer(device: &wgpu::Device, bytes: u64) -> wgpu::Buffer {
    records_buffer(device, "rt shadows posed records", bytes)
}

fn records_buffer(device: &wgpu::Device, label: &'static str, bytes: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub(crate) fn storage_entry(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// A ray-traced shader's source: the enables, rt_common.wgsl, then `parts`
/// in order (the shared rt_view.wgsl and rt_light.wgsl, then its own).
/// `CULL_FACE_WORDS` is [`CullFace`]'s size: the rays read the culling's
/// faces by it (rt_common.wgsl `cull_face`), whatever it adds.
pub(crate) fn source(parts: &[&str]) -> String {
    let mut src = format!(
        "enable wgpu_ray_query;\nenable wgpu_binding_array;\nconst SHADOW_CULL: u32 = {}u;\nconst EMITTER_SPHERE: bool = {};\nconst CULL_FACE_WORDS: u32 = {}u;\n{}\n",
        Override::from_env().cull.ray_flags(),
        Override::from_env().emitter_sphere,
        std::mem::size_of::<CullFace>() / 4,
        include_str!("shaders/rt_common.wgsl")
    );
    for part in parts {
        // A screen bounce traces the same lights as hit_direct, but with its
        // existing query. Expand the shared selection in both scopes to keep
        // the two arrays of rays and contributions local to their caller.
        if let Some((before, after)) = part.split_once("/*HIT_LIGHT_PLAN*/") {
            src.push_str(before);
            src.push_str(include_str!("shaders/rt_hit_plan.wgsl"));
            src.push_str(after);
        } else {
            src.push_str(part);
        }
        src.push('\n');
    }
    if rays_noted() {
        for (none, kept) in RAYS_NOTED {
            src = src.replace(none, kept);
        }
    }
    src
}

/// `AURORA_RT_LIGHTS_DIAG=rays`: the sun's first ray of each pixel says what
/// stopped it. The functions that keep nothing (rt_common.wgsl `stop_note`,
/// rt_sun_ray.wgsl `sun_ray_noted` and `ray_noted`), and what they are with
/// the view: bits 0-2 what stopped the ray (0 nothing, 6 an opaque face the
/// traversal took by itself), 3 a pixel turned from the sun, 4-5 how far
/// (within the pixel's own surface, 16 m, 128 m, beyond), 6-8 the object,
/// 9 a tile that counts its glass, 10 glass that dims a ray nothing stopped.
/// Doubled, so that it is never the 1 of a pixel with no note.
const RAYS_NOTED: [(&str, &str); 4] = [
    ("fn stop_note(kind: u32) {}", "fn stop_note(kind: u32) { ray_stop = max(ray_stop, kind); }"),
    (
        "fn sun_ray_noted(met: RayIntersection, posed: bool, curved: bool, dist: f32) {}",
        "fn sun_ray_noted(met: RayIntersection, posed: bool, curved: bool, dist: f32) {
    let h = hit_of(posed, met.instance_custom_data, met.geometry_index, met.primitive_index);
    let object = cull_face(h.record).object;
    let reach = select(select(select(3u, 2u, met.t <= 128.0), 1u, met.t <= 16.0), 0u, met.t <= 4.0 * ray_lift(dist));
    ray_note = select(ray_stop, 6u, ray_stop == 0u) | select(0u, 8u, curved) | (reach << 4u) | ((((object + 1u) * 0x9E3779B1u) >> 29u) << 6u);
    ray_stop = 0u;
}",
    ),
    (
        "fn ray_noted(counted: bool, sun: vec4<f32>, contact: f32) -> f32 { return 1.0; }",
        "fn ray_noted(counted: bool, sun: vec4<f32>, contact: f32) -> f32 {
    let dims = sun.w > 0.5 && sun.r + sun.g + sun.b < 2.85;
    var note = ray_note;
    if (dims && pane_seen != 0u) {
        note = pane_seen;
    } else if (!dims && sun.w > 0.5 && contact > 0.05) {
        note = 7u;
    }
    return f32(2u * (note | select(0u, 512u, counted) | select(0u, 1024u, dims)));
}",
    ),
    // with glass that dims (bit 10), bits 0-2 say why the pane cast: 1 clear
    // of the surface, 2 a share by its distance, 3 near but turned from it,
    // 4 a surface the ray goes into; 4-5 how far along the ray (1 m, 16 m,
    // 128 m, beyond), 6-8 its object. 7 with no glass: a contact shadow.
    (
        "fn pane_note(t: f32, record: u32, height: f32, near: f32, along: f32, leaves: vec3<f32>) {}",
        "fn pane_note(t: f32, record: u32, height: f32, near: f32, along: f32, leaves: vec3<f32>) {
    if (leaves.r + leaves.g + leaves.b > 2.85) {
        return;
    }
    var why = 1u;
    if (height <= 0.0) {
        why = 4u;
    } else if (near > 0.0 && along < 1.0) {
        why = 3u;
    } else if (near > 0.0) {
        why = 2u;
    }
    let object = cull_face(record).object;
    let reach = select(select(select(3u, 2u, t <= 128.0), 1u, t <= 16.0), 0u, t <= 1.0);
    pane_seen = why | (reach << 4u) | ((((object + 1u) * 0x9E3779B1u) >> 29u) << 6u);
}",
    ),
];

pub(crate) fn rays_noted() -> bool {
    lights_diag().is_some_and(|(view, _)| view == crate::rt_lights_debug::RAYS)
}

const RT_SUN: &str = include_str!("shaders/rt_sun_ray.wgsl");
const RT_VIEW: &str = include_str!("shaders/rt_view.wgsl");
pub(crate) const RT_SNOW: &str = include_str!("shaders/rt_snow.wgsl");
pub(crate) const RT_LIGHT: &str = include_str!("shaders/rt_light.wgsl");
const RT_HISTORY: &str = include_str!("shaders/rt_history.wgsl");
const RT_PROBES: &str = include_str!("shaders/rt_probes.wgsl");

/// A posed face's geometry: `vertices` unindexed, three a triangle; an
/// alpha-masked face is tested at its hits.
fn posed_size(vertices: u32, opaque: bool) -> wgpu::BlasTriangleGeometrySizeDescriptor {
    wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: vertices,
        index_format: None,
        index_count: None,
        flags: geometry_flags(opaque),
    }
}

fn geometry_flags(opaque: bool) -> wgpu::AccelerationStructureGeometryFlags {
    if opaque {
        wgpu::AccelerationStructureGeometryFlags::OPAQUE
    } else {
        wgpu::AccelerationStructureGeometryFlags::empty()
    }
}

impl Targets {
    /// The mask and what the other traced effects of `options` write
    /// ([`traced`]), when the sun's shadows are traced.
    pub(crate) fn new(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        options: crate::RayTracing,
        gi_step: u32,
        told: bool,
    ) -> Option<Self> {
        if !options.shadows {
            return None;
        }
        let size = (width.max(1), height.max(1));
        let mask = |label: &'static str| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: RESULT_FORMAT,
                    usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let result = mask("rt shadows");
        let glass = mask("rt sun glass");
        let reflect = options.reflections.then(|| {
            let half = (size.0.div_ceil(2), size.1.div_ceil(2));
            let view = |label: &'static str, (width, height): (u32, u32), format: wgpu::TextureFormat| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&wgpu::TextureViewDescriptor::default())
            };
            let pair = |label: &'static str, format: wgpu::TextureFormat| [view(label, half, format), view(label, half, format)];
            ReflectTargets {
                sharp: [
                    view("rt reflections", size, REFLECT_FORMAT),
                    view("rt reflections", size, REFLECT_FORMAT),
                ],
                base: view("rt reflections base", size, REFLECT_BASE_FORMAT),
                gloss: view("rt reflections glossy", size, REFLECT_FORMAT),
                half,
                color: pair("rt reflections history", REFLECT_FORMAT),
                guide: pair("rt reflections guide", GUIDE_FORMAT),
                cover: pair("rt reflections cover", REFLECT_COVER_FORMAT),
                ping: pair("rt reflections denoise", DENOISE_FORMAT),
                fed: view("rt reflections denoise fed", half, DENOISE_FORMAT),
                hit: view("rt reflections reach", if told { size } else { (1, 1) }, REFLECT_COVER_FORMAT),
                reach: pair("rt reflections glossy reach", REFLECT_COVER_FORMAT),
                fast: pair("rt reflections last frames", REFLECT_COVER_FORMAT),
                told,
            }
        });
        let step = gi_grid_step_at(gi_step, size.0, size.1);
        let base = gi_grid_step(gi_step);
        if gi_grid_news(&GI_GRID_LOGGED, step, base) {
            log::info!(
                "ray tracing: indirect light traced on a grid of {step} at {}x{} (the quality asks {base})",
                size.0,
                size.1
            );
        }
        let half = (size.0.div_ceil(step), size.1.div_ceil(step));
        let layer = LayerTargets {
            size: half,
            surface: crate::renderer::make_view(
                device,
                "rt alpha surface",
                half.0,
                2 * half.1,
                GI_FORMAT,
                1,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            )
            .1,
            depth: crate::renderer::make_view(
                device,
                "rt alpha depth",
                half.0,
                2 * half.1,
                wgpu::TextureFormat::Depth32Float,
                1,
                wgpu::TextureUsages::RENDER_ATTACHMENT,
            )
            .1,
            direct: crate::renderer::make_view(
                device,
                "rt alpha direct light",
                half.0,
                2 * half.1,
                MID_FORMAT,
                1,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            )
            .1,
            lamps: crate::renderer::make_view(
                device,
                "rt alpha lamps",
                half.0,
                2 * half.1,
                LAYER_LAMPS_FORMAT,
                1,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            )
            .1,
        };
        let gi = options.indirect.then(|| {
            let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
            let view = |label: &'static str, (width, height): (u32, u32), format: wgpu::TextureFormat| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage,
                        view_formats: &[],
                    })
                    .create_view(&wgpu::TextureViewDescriptor::default())
            };
            GiTargets {
                half,
                step,
                color: [view("rt gi history", half, GI_FORMAT), view("rt gi history", half, GI_FORMAT)],
                fast: [
                    view("rt gi last frames", half, GI_FAST_FORMAT),
                    view("rt gi last frames", half, GI_FAST_FORMAT),
                ],
                guide: [view("rt gi guide", half, GUIDE_FORMAT), view("rt gi guide", half, GUIDE_FORMAT)],
                ping: [
                    view("rt gi denoise", half, DENOISE_FORMAT),
                    view("rt gi denoise", half, DENOISE_FORMAT),
                ],
                fed: view("rt gi denoise fed", half, DENOISE_FORMAT),
                pick_hit: [
                    view("rt gi pick hit", half, GI_HIT_FORMAT),
                    view("rt gi pick hit", half, GI_HIT_FORMAT),
                ],
                pick_light: [view("rt gi pick light", half, GI_FORMAT), view("rt gi pick light", half, GI_FORMAT)],
                sky: [view("rt gi sky", half, GI_FORMAT), view("rt gi sky", half, GI_FORMAT)],
                open: view("rt gi open", size, GI_OPEN_FORMAT),
                sky_kept: [
                    view("rt gi sky history", half, GI_SKY_KEPT_FORMAT),
                    view("rt gi sky history", half, GI_SKY_KEPT_FORMAT),
                ],
                shading_sky: view("rt gi surface lighting", (half.0, 2 * half.1 + FIBER_ROWS), GI_FORMAT),
                points: view("rt gi points", POINTS_SIZE, GI_FORMAT),
                result: view("rt gi", size, GI_FORMAT),
            }
        });
        let lights = Some({
            let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
            let sized = |label: &'static str, format: wgpu::TextureFormat, (width, height): (u32, u32)| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage,
                        view_formats: &[],
                    })
                    .create_view(&wgpu::TextureViewDescriptor::default())
            };
            let view = |label: &'static str, format: wgpu::TextureFormat| sized(label, format, size);
            // (the passes bind a tint whether they keep one or not)
            let tint = |label: &'static str| sized(label, SHARE_FORMAT, if options.lights { size } else { (1, 1) });
            LightTargets {
                share: [view("rt light share", SHARE_FORMAT), view("rt light share", SHARE_FORMAT)],
                fast: [
                    view("rt light last frames", LIGHT_FAST_FORMAT),
                    view("rt light last frames", LIGHT_FAST_FORMAT),
                ],
                guide: [view("rt light guide", GUIDE_FORMAT), view("rt light guide", GUIDE_FORMAT)],
                ping: [view("rt light denoise", DENOISE_FORMAT), view("rt light denoise", DENOISE_FORMAT)],
                mid: view("rt light samples", MID_FORMAT),
                sun: view("rt sun mask", RESULT_FORMAT),
                tint: [tint("rt light tint"), tint("rt light tint")],
                tint_ping: [tint("rt light tint denoise"), tint("rt light tint denoise")],
                tinted: options.lights,
                sun_glass: view("rt sun glass ray", RESULT_FORMAT),
                glass: [
                    view("rt sun glass history", SHARE_FORMAT),
                    view("rt sun glass history", SHARE_FORMAT),
                ],
                note: lights_diag().map(|_| view("rt light notes", NOTE_FORMAT)),
            }
        });
        static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Some(Targets {
            size,
            serial: MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            result,
            glass,
            reflect,
            layer,
            gi,
            lights,
        })
    }
}

/// The rounds of a photo's traced passes ([`Round::Still`]). A photo is one
/// frame: it has no frame before it to average, where the view's light is
/// the mean of the lamps' 12 frames and of the indirect light's half second
/// (32 frames at 60 a second). Its passes run this many times over its
/// view instead, each on the history the round before left, so a photo
/// holds the light the view shows and not one frame's rays.
pub(crate) const STILL_ROUNDS: u32 = 32;

/// Which run of a frame's traced passes this is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Round {
    /// The view's frame: one run, on last frame's history.
    Live,
    /// A photo's (a tile's, a 360° face's): the first has no history,
    /// whatever the passes kept, and each of the others has the one before
    /// it, of the same view (0 to [`STILL_ROUNDS`] - 1).
    Still(u32),
}

impl Round {
    /// The run that does what a frame does once: the scene's levels, the
    /// frame's lights, the timers.
    pub(crate) fn first(self) -> bool {
        !matches!(self, Round::Still(n) if n > 0)
    }

    /// Whether the pass has a history to read: the view's when the pass
    /// wrote it to these targets (`kept`), a photo's from its second round.
    fn history(self, kept: bool) -> bool {
        match self {
            Round::Live => kept,
            Round::Still(n) => n > 0,
        }
    }

    /// Nothing moves between two rounds of a photo: the prepass's motion,
    /// which is since the view's last frame, is not read.
    fn still(self) -> bool {
        matches!(self, Round::Still(_))
    }

    /// A pass's word on the prepass's normals target (`params.camera.w`):
    /// 0 without it, 1 with it, 2 with it on a photo's round, whose motion
    /// is not read (rt_history.wgsl `back_from`). `near`: a quarter more,
    /// for `AURORA_RT_AB=smooth` taken out (rt_history.wgsl
    /// `smooth_normal`).
    fn normal_mode(self, present: bool, near: bool) -> f32 {
        match (present, self.still()) {
            (false, _) => 0.0,
            (true, false) => 1.0 + if near { 0.25 } else { 0.0 },
            (true, true) => 2.0 + if near { 0.25 } else { 0.0 },
        }
    }
}

/// The GPU time a photo of a frame's pixels is planned by (ms): the
/// frame's (`frame_ms`) and the `more` rounds its traced passes run that
/// the frame did not, each of `traced_ms`.
pub(crate) fn still_gpu_ms(frame_ms: f32, traced_ms: f32, more: u32) -> f32 {
    frame_ms + more as f32 * traced_ms
}

/// Writes a pass's constants. The queue's writes all land before the
/// frame's commands, so a later round of a photo, which changes them
/// between two runs of one encoder, goes through a copy the encoder orders:
/// from a buffer of its own each time, since every copy reads its source
/// when the encoder runs. wgpu's `create_buffer_init` panicked when the full
/// video memory or a lost device refused that buffer (#4845); a refused one
/// now leaves the round on the constants it had, said once in a while.
pub(crate) fn put(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    buffer: &wgpu::Buffer,
    bytes: &[u8],
    round: Round,
) {
    if round.first() {
        queue.write_buffer(buffer, 0, bytes);
        return;
    }
    // AURORA_GPU_OOM_STILL=1: every such buffer refused, as on a full card
    static INJECTED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("AURORA_GPU_OOM_STILL").is_some_and(|v| v == "1"));
    let staged = if *INJECTED {
        Err("AURORA_GPU_OOM_STILL".to_owned())
    } else {
        crate::gpu_alloc::try_buffer_init(device, "rt still round", bytes, wgpu::BufferUsages::COPY_SRC)
    };
    match staged {
        Ok(staged) => encoder.copy_buffer_to_buffer(&staged, 0, buffer, 0, bytes.len() as u64),
        Err(why) => {
            static SAID: std::sync::LazyLock<std::sync::Mutex<crate::gpu_alloc::LogThrottle>> =
                std::sync::LazyLock::new(|| std::sync::Mutex::new(crate::gpu_alloc::LogThrottle::new(std::time::Duration::from_secs(10))));
            let line = SAID.lock().ok().and_then(|mut t| {
                t.note(
                    &format!("photo round: constants not updated, buffer refused ({why})"),
                    std::time::Instant::now(),
                )
            });
            if let Some(line) = line {
                log::warn!("{line}");
            }
        }
    }
}

/// The view's last lit frame, kept through a photo for the hits of its
/// indirect light and of the view's next frame (`RtShadows::hold_screen`).
struct HeldScreen {
    view: wgpu::TextureView,
    /// The depth it was drawn with: what it shows of a hit is told by it,
    /// the same in every tile of a photo.
    depth: wgpu::TextureView,
    clip_from_world: glam::Mat4,
    size: (u32, u32),
}

impl RtShadows {
    /// The constants of this frame's pass: the projection the depth prepass
    /// was drawn with, the eye, the light (w: whether it is up), and whether
    /// the contact mask is read.
    pub(crate) fn write(
        &mut self,
        queue: &wgpu::Queue,
        t: &Targets,
        clip_from_world: glam::Mat4,
        camera: glam::Vec3,
        light: glam::Vec3,
        light_up: bool,
        contact: bool,
        sun_softness: f32,
    ) {
        let (w, h) = (t.size.0 as f32, t.size.1 as f32);
        let u = ParamsU {
            world_from_clip: clip_from_world.inverse().to_cols_array_2d(),
            camera: camera.extend(view_word(1.0)).to_array(),
            light: light
                .normalize_or(glam::Vec3::Z)
                .extend(if light_up { 1.0 } else { 0.0 })
                .to_array(),
            screen: [w, h, 1.0 / w, 1.0 / h],
            mode: [0.0, if contact { 1.0 } else { 0.0 }, REACH, 0.0],
            // soft where the lights' passes average and filter it, as
            // Preferences set it (0: sharp, its ray to the sun's centre);
            // then how the glass is traced and which tiles count it
            soft: {
                let [soft, frame] = match (&self.lights, &t.lights) {
                    (Some(l), Some(_)) => [SUN_DISC_TAN * sun_softness.max(0.0), (l.frame % (1 << 20)) as f32],
                    _ => [0.0; 2],
                };
                [
                    soft,
                    frame,
                    f32::from(self.glass.sun_apart()),
                    (self.glass.frame % (1 << 20)) as f32,
                ]
            },
        };
        queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&u));
        self.sun = u;
    }

    /// A later round of a photo: the sun's mask traced again, its ray to
    /// another point of the disc (the frame number the lights' pass counts).
    pub(crate) fn retrace(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        t: &Targets,
        depth: &wgpu::TextureView,
        contact: &wgpu::TextureView,
        scene: &crate::packet::SceneGpu,
        round: Round,
    ) {
        if let Some(l) = &self.lights {
            self.sun.soft[1] = (l.frame % (1 << 20)) as f32;
        }
        put(device, queue, encoder, &self.buffer, bytemuck::bytes_of(&self.sun), round);
        self.trace(device, encoder, t, depth, contact, scene, round);
    }

    /// Poses the posed faces, builds what is missing of the bottom levels
    /// (within a budget), the scene's top level when the still faces' set
    /// changed, and the top level of the skeletons and of the moving faces,
    /// then traces the mask from `depth` (and `contact`, the contact
    /// shadows' mask, or a black texture).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        t: &Targets,
        depth: &wgpu::TextureView,
        contact: &wgpu::TextureView,
        scene: &crate::packet::SceneGpu,
        faces: &Faces,
        motion_kept: bool,
    ) {
        let started = std::time::Instant::now();
        let (vertices, indices) = (&scene.vertices, &scene.indices);
        self.frame += 1;
        let frame = self.frame;
        self.left_waiting = (self.left_waiting.0.max(faces.waiting), self.left_waiting.1.max(faces.behind));
        self.waited = self.waited.max(faces.waited);
        self.late = ray_late(self.late, faces.late);
        let mut late = forced_late().unwrap_or(self.late);
        // (`AURORA_RT_AB`'s `lift` starts the rays at the skin in its first
        // half)
        if ab_lift() == Some(false) {
            late = [0.0, 0.0];
        }
        // `AURORA_RT_AB`'s `own`, `facet`, `normal`, `layer`, `fold` and
        // `pane` taken out, in the six low bits of the last word (a distance in
        // metres, which they do not move)
        let words = [
            late[0].to_bits(),
            (late[1].to_bits() & !63)
                | u32::from(ab_own_off())
                | (u32::from(ab_facet_off()) << 1)
                | (u32::from(ab_normal_off()) << 2)
                | (u32::from(ab_layer_off()) << 3)
                | (u32::from(ab_fold_off()) << 4)
                | (u32::from(ab_pane_off()) << 5),
        ];
        queue.write_buffer(&self.tex_clock, 8, bytemuck::cast_slice(&words));
        self.fibers.clone_from(&faces.fibers);
        self.movers = faces.movers;
        if let Some(timer) = &mut self.timer {
            let last = std::mem::replace(&mut self.paced.last, started);
            self.paced.frames += 1;
            self.paced.ms += (started.duration_since(last).as_secs_f64() * 1000.0).min(POSE_FRAME_MS);
            let report = timer.harvest();
            // the frames a report covers: the main thread's sums below are
            // of all of them, the timer's count of those it read alone (on
            // Metal one in eight, [`Later`])
            let encoded = self.paced.frames;
            if let Some((ms, samples)) = &report {
                let paced = std::mem::replace(&mut self.paced, Paced::new(started));
                let frame_ms = paced.ms / f64::from(paced.frames.max(1));
                let budget = POSE_BUDGET.load(std::sync::atomic::Ordering::Relaxed);
                let next = next_budget(
                    budget,
                    // (of the frames those times are of, [`Weighed`])
                    timer.weight as f64 / f64::from((*samples).max(1)),
                    ms[0] + ms[1],
                    frame_ms,
                    pose_share(),
                    self.poser.ceiling,
                );
                POSE_BUDGET.store(next, std::sync::atomic::Ordering::Relaxed);
            }
            if let Some((ms, frames)) = report.filter(|_| crate::renderer::profile()) {
                let st = &self.stats;
                let main: [u64; 3] =
                    std::array::from_fn(|i| faces.spent[i].saturating_sub(std::mem::replace(&mut self.spent[i], faces.spent[i])));
                let sets = faces.set.saturating_sub(std::mem::replace(&mut self.logged_set, faces.set));
                let cpu = std::mem::take(&mut self.cpu);
                let left_waiting = std::mem::take(&mut self.left_waiting);
                let waited = std::mem::take(&mut self.waited);
                log::info!(
                    "rt shadows: pose {:.3} ms, build {:.3} ms, trace {:.3} ms (GPU, mean of {frames} frames); {} placed faces ({} moving, {} merged into {} cells: {} made last frame, {} waiting; the still ones' level built {} times, for [at once, gone, moved, other geometry, to come in, to go out; gone: slot freed, no geometry, no longer traced, now posed]: {:?}; still faces of up to 64 / 256 / 1024 / 4096 / more triangles: {:?}), {} bottom levels ({} built last frame, {} triangles), {} waiting; {} skeletons ({} built last frame: {} faces, {} vertices; {} left waiting at most, for {} frames at most, {:.2} m behind at most; a frame may pose {} vertices; a ray's start {:.0} % out from {:.1} m); CPU: main thread {:.2} ms a frame ({} faces looked at), {:.2} ms a set ({} sets); render thread {:.2} ms a frame, {:.2} at most, {:.2} on a set's frame; the slowest: {:?}",
                    ms[0],
                    ms[1],
                    ms[2],
                    st.instances,
                    st.moving,
                    st.merged,
                    st.cells,
                    st.cells_built,
                    st.cells_waiting,
                    std::mem::take(&mut self.scene_builds),
                    std::array::from_fn::<u64, 10, _>(|i| faces.why[i].saturating_sub(std::mem::replace(&mut self.why[i], faces.why[i]))),
                    self.still_sizes,
                    st.bottoms,
                    st.built,
                    st.built_triangles,
                    st.waiting,
                    st.skeletons,
                    st.skeletons_built,
                    st.posed_faces,
                    st.posed_vertices,
                    left_waiting.0,
                    waited,
                    left_waiting.1,
                    pose_budget(self.poser.ceiling),
                    late[0] * 100.0,
                    late[1],
                    main[0] as f64 / 1000.0 / encoded.max(1) as f64,
                    main[2] / encoded.max(1) as u64,
                    main[1] as f64 / 1000.0 / sets.max(1) as f64,
                    sets,
                    cpu.us as f64 / 1000.0 / cpu.frames.max(1) as f64,
                    cpu.most as f64 / 1000.0,
                    cpu.set_us as f64 / 1000.0 / cpu.sets.max(1) as f64,
                    cpu.slowest,
                );
            }
            // the pose's start: a mark, as the pose may not run and wgpu
            // times no build of its own
            timer.mark(encoder, "rt shadows start", 0);
        }
        if faces.rebased != self.rebased {
            self.rebased = faces.rebased;
            if let Some(g) = self.gi.as_mut() {
                g.probes.rebase();
            }
        }
        // the last frame's refusals, and a frame wgpu rejected for a level
        // never built, which every frame after it would be too
        // (rt_levels.rs)
        self.making.settle();
        if self.making.reset_due() {
            self.start_afresh();
        }
        let new_set = self.set != Some(faces.set);
        if new_set {
            self.still = faces.still.clone();
            self.cells = faces.cells.clone();
            self.set = Some(faces.set);
            // the merged cells: the levels the set holds, and the cells
            // that have none, or one made for other faces (which stands
            // until theirs is made)
            for m in self.merged.values_mut() {
                if std::mem::take(&mut m.held) {
                    m.used = frame;
                }
            }
            self.cell_queue.clear();
            for (n, cell) in self.cells.iter().enumerate() {
                match self.merged.get_mut(&cell.key) {
                    Some(m) => {
                        m.held = true;
                        if m.version != cell.version {
                            self.cell_queue.push(n);
                        }
                    }
                    None => self.cell_queue.push(n),
                }
            }
            let eye = glam::Vec3::from(faces.eye);
            let cells = &self.cells;
            self.cell_queue
                .sort_by_cached_key(|&n| std::cmp::Reverse(cell_centre(cells[n].key >> 16).distance_squared(eye).to_bits()));
            if self.timer.is_some() {
                self.still_sizes = [(0, 0); 5];
                let counts = self
                    .still
                    .iter()
                    .map(|i| i.index_count)
                    .chain(self.cells.iter().flat_map(|c| c.faces.iter().map(|f| f.index_count)));
                for count in counts {
                    let triangles = count as u64 / 3;
                    let size = &mut self.still_sizes[[64, 256, 1024, 4096].iter().take_while(|&&most| triangles > most).count()];
                    *size = (size.0 + 1, size.1 + triangles);
                }
            }
        }
        // no top level, and a refusal being waited out (rt_levels.rs): no
        // level can be made this frame, so nothing is posed for one; the
        // cells stay queued and the skeletons are handed back, as when the
        // top level is refused below
        if self.tlas.is_none() && self.making.waiting(started) {
            faces.hand_back();
            return;
        }
        // the cells whose levels this frame makes, nearest first
        let cells = self.cells.clone();
        let mut bake: Vec<usize> = Vec::new();
        let mut bake_vertices = 0u64;
        while let Some(&n) = self.cell_queue.last() {
            let wanted = cells[n].vertices as u64;
            if !bake.is_empty() && bake_vertices + wanted > MERGED_VERTICES {
                break;
            }
            bake_vertices += wanted;
            bake.push(n);
            self.cell_queue.pop();
        }
        let mut parts = [0u64; 5];
        let mut lap = started;
        let mut part = |n: usize| parts[n] += std::mem::replace(&mut lap, std::time::Instant::now()).elapsed().as_micros() as u64;
        let pose_group = self.scene_group(device, scene);
        let (posed_faces, posed) = {
            let bake: Vec<&Cell> = bake.iter().map(|&n| &cells[n]).collect();
            self.poser.pose(device, queue, encoder, &pose_group, faces, &bake)
        };
        // (those the posed buffer had no room for wait)
        self.cell_queue.extend(bake.drain(self.poser.baked.len()..).rev());
        // (the vertices posed are the timer's to keep with the frame's
        // timestamps: counted over every frame, with a timer that reads one
        // frame in eight and the levels built one frame in eight,
        // `AURORA_RT_POSE_EVERY`, they were the builds' and the time that
        // of frames that posed nothing, or of the builds alone: the budget
        // went to the ceiling, or was held at an eighth of the card's)
        if let Some(timer) = &mut self.timer {
            timer.weigh(posed as u64 + bake.iter().map(|&n| cells[n].vertices as u64).sum::<u64>());
            timer.mark(encoder, "rt shadows posed", 1);
        }
        part(0);
        let same_arena = self.arena.as_ref().is_some_and(|(v, i)| v == vertices && i == indices);
        if !same_arena {
            self.retired.extend(self.bottoms.drain().map(|(_, b)| (frame, b.blas)));
            self.arena = Some((vertices.clone(), indices.clone()));
        }
        let arena_vertices = vertices.size() / VERTEX_BYTES;
        let arena_indices = indices.size() / 2;
        let in_arena = |key: &Key| {
            (key.base_vertex.max(0) as u64) < arena_vertices && key.first_index as u64 + key.index_count as u64 <= arena_indices
        };
        let size_of = |key: &Key| wgpu::BlasTriangleGeometrySizeDescriptor {
            vertex_format: wgpu::VertexFormat::Float32x3,
            vertex_count: (arena_vertices - key.base_vertex.max(0) as u64).min(FACE_VERTICES) as u32,
            index_format: Some(wgpu::IndexFormat::Uint16),
            index_count: Some(key.index_count),
            flags: geometry_flags(key.opaque),
        };
        // a new still set (or a new arena): the bottom levels it holds,
        // and the geometries it has none for yet
        let fresh = new_set || !same_arena || self.tlas.is_none();
        if fresh {
            for b in self.bottoms.values_mut() {
                b.held = false;
            }
            self.queue.clear();
            let mut queued = std::collections::HashSet::new();
            for i in self.still.iter() {
                let key = Key::of(i);
                match self.bottoms.get_mut(&key) {
                    Some(b) => b.held = true,
                    None if in_arena(&key) && queued.insert(key) => self.queue.push(key),
                    None => {}
                }
            }
            self.queue.reverse();
            self.stale = true;
        }
        // the bottom levels to build, until the frame's budget: the moving
        // faces' first (this frame's top level places them), then the
        // still set's in its order
        let mut new: Vec<(Key, wgpu::BlasTriangleGeometrySizeDescriptor, bool)> = Vec::new();
        let mut index: HashMap<Key, usize> = HashMap::new();
        let mut triangles = 0u64;
        let mut waiting = 0usize;
        for i in &faces.moving {
            let key = Key::of(i);
            if let Some(b) = self.bottoms.get_mut(&key) {
                b.used = frame;
                continue;
            }
            if index.contains_key(&key) || !in_arena(&key) {
                continue;
            }
            let tris = key.index_count as u64 / 3;
            if !build_room(new.len(), triangles, tris) {
                waiting += 1;
                continue;
            }
            triangles += tris;
            index.insert(key, new.len());
            new.push((key, size_of(&key), false));
        }
        while let Some(key) = self.queue.last().copied() {
            if let Some(b) = self.bottoms.get_mut(&key) {
                b.held = true;
            } else if let Some(&n) = index.get(&key) {
                new[n].2 = true;
            } else {
                let tris = key.index_count as u64 / 3;
                if !build_room(new.len(), triangles, tris) {
                    break;
                }
                triangles += tris;
                index.insert(key, new.len());
                new.push((key, size_of(&key), true));
            }
            self.queue.pop();
        }
        // made within the frame's time for it, the first always
        let making_since = std::time::Instant::now();
        let mut created: Vec<wgpu::Blas> = Vec::with_capacity(new.len());
        for (_, size, _) in &new {
            if !created.is_empty() && making_since.elapsed() >= BUILD_TIME {
                break;
            }
            // one the memory refuses ends the frame's making: it and those
            // after it wait like those the frame had no time for
            // (rt_levels.rs)
            let Some(blas) = self.making.blas(
                device,
                "rt shadows face",
                wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                false,
                wgpu::BlasGeometrySizeDescriptors::Triangles {
                    descriptors: vec![size.clone()],
                },
            ) else {
                break;
            };
            created.push(blas);
        }
        let (late, moving) = unmade(&mut new, created.len(), &mut self.queue, &mut index);
        triangles -= late;
        waiting += moving + self.queue.len();
        // the levels of the cells posed this frame; a cell whose level the
        // memory refuses waits for a later frame, keeping the level an
        // earlier set left it if any
        let mut baked: Vec<(usize, u32, Vec<wgpu::BlasTriangleGeometrySizeDescriptor>, wgpu::Blas)> = Vec::with_capacity(bake.len());
        let mut refused_cells: Vec<usize> = Vec::new();
        for (&n, &offset) in bake.iter().zip(&self.poser.baked) {
            let sizes: Vec<_> = cell_geometries(&cells[n].faces)
                .map(|(vertices, opaque)| posed_size(vertices, opaque))
                .collect();
            match self.making.blas(
                device,
                "rt shadows cell",
                wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                false,
                wgpu::BlasGeometrySizeDescriptors::Triangles {
                    descriptors: sizes.clone(),
                },
            ) {
                Some(blas) => baked.push((n, offset, sizes, blas)),
                None => refused_cells.push(n),
            }
        }
        part(1);
        // the scene's top level: built when its set changed, when a cell's
        // level is made, when the last bottom level it waited for is, and
        // now and then on the way
        let mut rebuild = fresh || !baked.is_empty() || (self.stale && (self.queue.is_empty() || frame - self.built_at >= CATCH_UP));
        if rebuild {
            // grown in powers of two
            let wanted = (self.still.len() + cells.len()).max(1).next_power_of_two().max(1024);
            if self.tlas.as_ref().is_none_or(|t| !fits(t.get().len(), wanted)) {
                match self.making.tlas(device, "rt shadows scene", wanted as u32) {
                    Some(tlas) => self.tlas = Some(tlas),
                    // refused (rt_levels.rs): the top level stands as it
                    // was built, with levels that all were, and is built
                    // again on a later frame; the levels made now are
                    // built all the same
                    None => {
                        rebuild = false;
                        self.stale = true;
                    }
                }
            }
        }
        let Some(tlas) = self.tlas.as_mut() else {
            // no top level yet to build: the cells chosen wait (the faces
            // are chosen again from the set, `fresh`)
            self.cell_queue.extend(refused_cells.iter().chain(baked.iter().map(|b| &b.0)).rev());
            // (nor the skeletons' levels)
            faces.hand_back();
            return;
        };
        self.cell_queue.extend(refused_cells.iter().rev());
        if rebuild {
            let mut placed = 0usize;
            // every slot: one past this set's would keep an earlier set's
            // face
            let slots = tlas.get().len();
            let slots = tlas.get_mut_slice(0..slots).expect("the top level's own slots");
            for i in self.still.iter() {
                let key = Key::of(i);
                let blas = match self.bottoms.get(&key) {
                    Some(b) => &b.blas,
                    None => match index.get(&key) {
                        Some(&n) => &created[n],
                        None => continue,
                    },
                };
                slots[placed] = Some(wgpu::TlasInstance::new(blas, row_major(&i.model), i.record, mask_of(i)).with_flags(i.flags));
                placed += 1;
            }
            // the cells' levels after them: this frame's, or the one an
            // earlier set left
            let placed_faces = placed;
            self.merged_list.clear();
            self.merged_faces = 0;
            let made: HashMap<usize, &wgpu::Blas> = baked.iter().map(|(n, _, _, blas)| (*n, blas)).collect();
            for (n, cell) in cells.iter().enumerate() {
                let (blas, table) = match made.get(&n) {
                    Some(&blas) => (blas, None),
                    None => match self.merged.get(&cell.key) {
                        Some(m) => (&m.blas, Some(&m.table)),
                        None => continue,
                    },
                };
                let first = self.merged_list.len() as u32;
                if first >= MERGED {
                    break;
                }
                let from = self.merged_list.len();
                match table {
                    Some(table) => self.merged_list.extend_from_slice(table),
                    None => self.merged_list.extend(cell_table(&cell.faces)),
                }
                self.merged_faces += self.merged_list.get(from..from + 2).map_or(0, |w| (w[0] + w[1]) as usize);
                let sides = if cell.double { SIDE_DOUBLE } else { 0 };
                slots[placed] = Some(wgpu::TlasInstance::new(blas, IDENTITY, MERGED | first, SOLID as u8).with_flags(facing(sides)));
                placed += 1;
            }
            for slot in &mut slots[placed..] {
                *slot = None;
            }
            let bytes = (self.merged_list.len().max(1) * 4) as u64;
            if self.merged_records.size() < bytes {
                self.merged_records = records_buffer(device, "rt shadows merged records", bytes.next_power_of_two());
            }
            queue.write_buffer(&self.merged_records, 0, bytemuck::cast_slice(&self.merged_list));
            self.built_at = frame;
            self.stale = !self.queue.is_empty();
            self.scene_instances = placed_faces;
            self.scene_builds += 1;
        }
        let entries: Vec<wgpu::BlasBuildEntry<'_>> = new
            .iter()
            .zip(&created)
            .map(|((key, size, _), blas)| wgpu::BlasBuildEntry {
                blas,
                geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                    size,
                    vertex_buffer: vertices,
                    first_vertex: key.base_vertex.max(0) as u32,
                    vertex_stride: VERTEX_BYTES,
                    index_buffer: Some(indices),
                    first_index: Some(key.first_index),
                    transform_buffer: None,
                    transform_buffer_offset: None,
                }]),
            })
            .chain(baked.iter().filter_map(|(_, offset, sizes, blas)| {
                let buffer = self.poser.vertices.as_ref()?;
                let mut first = *offset;
                let geometries = sizes
                    .iter()
                    .map(|size| {
                        let geometry = wgpu::BlasTriangleGeometry {
                            size,
                            vertex_buffer: buffer,
                            first_vertex: first,
                            vertex_stride: POSED_BYTES,
                            index_buffer: None,
                            first_index: None,
                            transform_buffer: None,
                            transform_buffer_offset: None,
                        };
                        first += size.vertex_count;
                        geometry
                    })
                    .collect();
                Some(wgpu::BlasBuildEntry {
                    blas,
                    geometry: wgpu::BlasGeometries::TriangleGeometries(geometries),
                })
            }))
            .collect();
        if rebuild || !entries.is_empty() {
            encoder.build_acceleration_structures(entries.iter(), rebuild.then_some(&*tlas));
        }
        drop(entries);
        let cells_built = baked.len();
        for (n, _, _, blas) in baked {
            let cell = &cells[n];
            let before = self.merged.insert(
                cell.key,
                Merged {
                    blas,
                    version: cell.version,
                    table: cell_table(&cell.faces),
                    held: true,
                    used: frame,
                },
            );
            self.retired.extend(before.map(|m| (frame, m.blas)));
        }
        let built = created.len();
        for ((key, _, held), blas) in new.into_iter().zip(created) {
            self.bottoms.insert(key, Bottom { blas, used: frame, held });
        }
        // the levels no face used for a while are retired, and those
        // retired a while ago released, within the frame's time for it
        if frame.is_multiple_of(SWEEP_EVERY) {
            let old = self.bottoms.extract_if(|_, b| !b.held && frame - b.used > KEEP_FRAMES);
            self.retired.extend(old.map(|(_, b)| (frame, b.blas)));
            let old = self.merged.extract_if(|_, m| !m.held && frame - m.used > KEEP_FRAMES);
            self.retired.extend(old.map(|(_, m)| (frame, m.blas)));
        }
        let releasing = std::time::Instant::now();
        while self.retired.front().is_some_and(|&(at, _)| frame >= at + RETIRE_FRAMES) && releasing.elapsed() < RELEASE_TIME {
            self.retired.pop_front();
        }
        part(2);
        // the moving faces, placed with the skeletons: after the bottom
        // levels' build, which theirs may be part of
        let movers: Vec<Mover<'_>> = faces
            .moving
            .iter()
            .enumerate()
            .filter_map(|(n, i)| {
                self.bottoms.get(&Key::of(i)).map(|b| Mover {
                    blas: &b.blas,
                    transform: row_major(&i.model),
                    motion: faces.steps.get(n).copied().unwrap_or(Motion::UNKNOWN),
                    record: i.record,
                    flags: i.flags,
                    mask: mask_of(i) | if i.glass { 0 } else { PLACED as u8 },
                })
            })
            .collect();
        // (one buffer for both while video memory refuses the older's)
        let joints = motion_kept && scene.palettes != scene.prev_palettes && !ab_point_off();
        let (skeletons_built, skeletons) = self.poser.build(device, queue, encoder, faces, &movers, joints, &mut self.making);
        let moving = movers.len();
        let placed_moves = movers.iter().any(|m| u32::from(m.mask) & PLACED != 0);
        drop(movers);
        part(3);
        self.posed_live = skeletons > 0 || moving > 0;
        self.posed_placed = placed_moves;
        // the trace reads the posed top level only when it holds a face
        queue.write_buffer(
            &self.buffer,
            (std::mem::offset_of!(ParamsU, mode) + 12) as u64,
            bytemuck::bytes_of(&if self.posed_live { 1.0f32 } else { 0.0 }),
        );
        self.stats = RtStats {
            instances: self.scene_instances + self.merged_faces + moving,
            moving,
            merged: self.merged_faces,
            cells: cells.len(),
            cells_built,
            cells_waiting: self.cell_queue.len(),
            bottoms: self.bottoms.len(),
            built,
            built_triangles: triangles,
            waiting,
            posed_faces,
            posed_vertices: posed as u64,
            skeletons,
            skeletons_built,
        };
        self.trace(device, encoder, t, depth, contact, scene, Round::Live);
        part(4);
        let us = started.elapsed().as_micros() as u64;
        self.cpu.frames += 1;
        self.cpu.us += us;
        if us > self.cpu.most {
            self.cpu.most = us;
            self.cpu.slowest = Slowest {
                parts,
                set: new_set,
                levels: built,
                cells: cells_built,
                skeletons: skeletons_built,
                moving,
            };
        }
        if new_set {
            self.cpu.sets += 1;
            self.cpu.set_us += us;
        }
    }

    /// Every level let go of, for the frames to make them again as the
    /// budgets allow, as for a region that comes: a submit was rejected
    /// for one never built, which the top levels would go on placing.
    fn start_afresh(&mut self) {
        let frame = self.frame;
        self.retired.extend(self.bottoms.drain().map(|(_, b)| (frame, b.blas)));
        self.retired.extend(self.merged.drain().map(|(_, m)| (frame, m.blas)));
        self.tlas = None;
        // (a new set for the frame: the cells and the faces queued again)
        self.set = None;
        self.queue.clear();
        self.cell_queue.clear();
        self.stale = true;
        self.poser.start_afresh();
    }

    /// The trace of the mask through the top level as it stands.
    fn trace(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        t: &Targets,
        depth: &wgpu::TextureView,
        contact: &wgpu::TextureView,
        scene: &crate::packet::SceneGpu,
        round: Round,
    ) {
        // after the build: the posed records' buffer may have grown
        let scene_group = self.scene_group(device, scene);
        let Some(tlas) = self.tlas.as_ref() else {
            return;
        };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt shadows"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(contact),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::AccelerationStructure(tlas),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    // with the traced lights, their filter writes the mask
                    resource: wgpu::BindingResource::TextureView(t.lights.as_ref().map_or(&t.result, |l| &l.sun)),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    // without posed faces the scene's stands in, unread
                    resource: wgpu::BindingResource::AccelerationStructure(self.poser.traced().unwrap_or(tlas)),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    // with the traced lights, their passes average it
                    resource: wgpu::BindingResource::TextureView(t.lights.as_ref().map_or(&t.glass, |l| &l.sun_glass)),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: self.glass.counts.as_entire_binding(),
                },
            ],
        });
        if round.first() {
            self.glass.frame(encoder);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt shadows"),
                timestamp_writes: self
                    .timer
                    .as_ref()
                    .filter(|_| round.first())
                    .map(|timer| wgpu::ComputePassTimestampWrites {
                        query_set: &timer.queries,
                        beginning_of_pass_write_index: Some(2),
                        end_of_pass_write_index: Some(3),
                    }),
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.set_bind_group(1, &scene_group, &[]);
            pass.set_bind_group(2, &scene.textures, &[]);
            pass.dispatch_workgroups(t.size.0.div_ceil(8), t.size.1.div_ceil(8), 1);
        }
        if let Some(timer) = self.timer.as_mut().filter(|_| round.first()) {
            timer.resolve(encoder);
        }
    }
}

pub(crate) fn texture_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

pub(crate) fn tlas_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::AccelerationStructure { vertex_return: false },
        count: None,
    }
}

impl Reflect {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, scene_layout: &wgpu::BindGroupLayout, textures: &wgpu::BindGroupLayout) -> Self {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("rt reflections"),
            source: wgpu::ShaderSource::Wgsl(reflect_source().into()),
        });
        let unfiltered = wgpu::TextureSampleType::Float { filterable: false };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt reflections"),
            entries: &[
                uniform_entry::<ReflectU>(),
                texture_entry(1, wgpu::TextureSampleType::Depth),
                texture_entry(2, unfiltered),
                texture_entry(3, unfiltered),
                tlas_entry(4),
                tlas_entry(5),
                storage_texture_entry(6, REFLECT_FORMAT),
                storage_entry(7, true),
                texture_entry(8, unfiltered),
                storage_texture_entry(9, REFLECT_BASE_FORMAT),
                storage_entry(21, true),
                probe_cubes_entry(22),
                probe_sampler_entry(23),
                probe_cubes_entry(24),
                texture_entry(25, unfiltered),
                texture_entry(26, unfiltered),
                storage_texture_entry(27, REFLECT_COVER_FORMAT),
            ],
        });
        let gloss_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt reflections glossy"),
            entries: &[
                uniform_entry::<ReflectU>(),
                texture_entry(1, wgpu::TextureSampleType::Depth),
                texture_entry(2, unfiltered),
                texture_entry(3, unfiltered),
                tlas_entry(4),
                tlas_entry(5),
                storage_entry(7, true),
                texture_entry(8, unfiltered),
                texture_entry(10, unfiltered),
                texture_entry(11, unfiltered),
                storage_texture_entry(12, REFLECT_FORMAT),
                storage_texture_entry(13, GUIDE_FORMAT),
                texture_entry(14, unfiltered),
                texture_entry(15, unfiltered),
                storage_texture_entry(16, REFLECT_COVER_FORMAT),
                storage_entry(21, true),
                probe_cubes_entry(22),
                probe_sampler_entry(23),
                probe_cubes_entry(24),
                texture_entry(25, unfiltered),
                texture_entry(28, unfiltered),
                storage_texture_entry(29, REFLECT_COVER_FORMAT),
                texture_entry(31, unfiltered),
                storage_texture_entry(32, REFLECT_COVER_FORMAT),
            ],
        });
        let filter_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt reflections filter"),
            entries: &[
                uniform_entry::<ReflectU>(),
                texture_entry(1, wgpu::TextureSampleType::Depth),
                texture_entry(2, unfiltered),
                texture_entry(8, unfiltered),
                texture_entry(17, unfiltered),
                texture_entry(18, unfiltered),
                texture_entry(19, unfiltered),
                storage_texture_entry(20, REFLECT_FORMAT),
                storage_texture_entry(27, REFLECT_COVER_FORMAT),
                texture_entry(30, unfiltered),
            ],
        });
        let pipeline = |label: &'static str, layouts: &[Option<&wgpu::BindGroupLayout>], entry: &'static str| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: layouts,
                immediate_size: 0,
            });
            device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        // (group 3: the traced probes' sight of the sky at the hits, or
        // `empty_gi` without them)
        let gi_layout = crate::gi::sample_layout(device);
        let trace = pipeline(
            "rt reflections",
            &[Some(&layout), Some(scene_layout), Some(textures), Some(&gi_layout)],
            "cs_reflect",
        );
        let gloss = pipeline(
            "rt reflections glossy",
            &[Some(&gloss_layout), Some(scene_layout), Some(textures), Some(&gi_layout)],
            "cs_gloss",
        );
        let snow_pipeline = |label: &'static str, layouts: &[Option<&wgpu::BindGroupLayout>], entry: &'static str| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: layouts,
                immediate_size: 0,
            });
            crate::rt_hit_light::SnowPipeline::new(device, label, &layout, &module, entry)
        };
        let snow = snow_pipeline(
            "rt reflections, snow",
            &[Some(&layout), Some(scene_layout), Some(textures), Some(&gi_layout)],
            "cs_reflect",
        );
        let snow_gloss = snow_pipeline(
            "rt reflections glossy, snow",
            &[Some(&gloss_layout), Some(scene_layout), Some(textures), Some(&gi_layout)],
            "cs_gloss",
        );
        let filter = pipeline("rt reflections filter", &[Some(&filter_layout)], "cs_gloss_filter");
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rt reflections"),
            size: std::mem::size_of::<ReflectU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        log::info!("ray tracing: reflections on, in SSR's place");
        Reflect {
            empty_gi: crate::gi::empty_sample_group(device),
            layout,
            gloss_layout,
            filter_layout,
            pipeline: trace,
            gloss,
            snow,
            snow_gloss,
            filter,
            buffer,
            denoise: Denoise {
                kept_under_rr: Some(&KEEP_REFLECTIONS),
                ..Denoise::new(device, "rt reflections denoise", GLOSS_NOISE_FLOOR, false)
            },
            timer: Timer::new(device, queue, 5),
            last: 0,
            history_for: None,
            prev_clip_from_world: glam::Mat4::IDENTITY,
            prev_camera: glam::Vec3::ZERO,
            prev_jitter: glam::Vec2::ZERO,
            frame: 0,
            traced_at: None,
            frame_seconds: 1.0 / 60.0,
        }
    }
}

/// The reflection probes' cubes (probes.rs `array_view`, `irradiance_view`)
/// and their sampler, as rt_probes.wgsl reads them.
fn probe_cubes_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::CubeArray,
            multisampled: false,
        },
        count: None,
    }
}

fn probe_sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

fn storage_texture_entry(binding: u32, format: wgpu::TextureFormat) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    }
}

pub(crate) fn uniform_entry<T>() -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<T>() as u64),
        },
        count: None,
    }
}

fn view(binding: u32, v: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(v),
    }
}

/// The à-trous denoiser steps aside this frame (`set_raw`).
static RAW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The temporal history steps aside too: each frame's samples alone
/// (`set_raw`).
static RAW_TEMPORAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// GI's à-trous filter runs all the same (`set_raw`).
static KEEP_GI: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The reflections' à-trous filter runs all the same (`set_raw`).
static KEEP_REFLECTIONS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The lights' à-trous filter, the sun's soft shadow's too, runs all the
/// same (`set_raw`).
static KEEP_LIGHTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the traced passes' denoising is skipped: when DLSS Ray
/// Reconstruction denoises the frame, the à-trous filter;
/// the temporal history stays, as RR alone left a static of single bright
/// samples in dim interiors with many lights on the grid, though in
/// demo it took away the history's blotches. Forced for a comparison by
/// `AURORA_RT_RAW`: `1` both skipped, `spatial` the à-trous filter only,
/// `0` neither, even under RR.
///
/// GI's à-trous filter stays under RR unless forced: its half-size rays,
/// unfiltered, left specks on shadowed skin and cloth that RR sharpened,
/// flaring at each camera turn (on the grid: gone with GI off, not with
/// the lights off). The pooling of its sky pass's shares goes with it
/// (`Denoise::shares`). `AURORA_RT_GI_RAW=1` hands it raw to RR too. The
/// reflections' stays too: RR was given no specular hit distance and no
/// reflection motion (dlss.rs), so the camera's matrices alone had to
/// carry a moving reflection. It is told how far their rays went since
/// (rt_reflect.wgsl `tell`), and `AURORA_RT_REFLECT_RAW=1` hands them to
/// it unfiltered, to compare: the filter stays until a grid look says RR
/// does as well without. The lights' stays too: their passes
/// average and filter the sun's soft shadow as well ([`Lights`]), and
/// handed to RR unfiltered it crawled as grain over shadowed skin and
/// washed out a blended layer over it, with the point lights off too (on
/// the grid, 2026-11-25: grainy at RR's default, clean with
/// `AURORA_RT_RAW=0`, the same build and place). So under RR, unforced,
/// every traced pass keeps its own denoiser.
pub(crate) fn set_raw(rr_on: bool) {
    static FORCED: OnceLock<Option<(bool, bool)>> = OnceLock::new();
    let forced = *FORCED.get_or_init(|| match std::env::var("AURORA_RT_RAW").ok()?.trim() {
        "1" => Some((true, true)),
        "spatial" => Some((true, false)),
        "0" => Some((false, false)),
        _ => None,
    });
    static GI_RAW: OnceLock<bool> = OnceLock::new();
    let gi_raw = *GI_RAW.get_or_init(|| std::env::var("AURORA_RT_GI_RAW").is_ok_and(|v| v.trim() == "1"));
    static REFLECT_RAW: OnceLock<bool> = OnceLock::new();
    let reflect_raw = *REFLECT_RAW.get_or_init(|| std::env::var("AURORA_RT_REFLECT_RAW").is_ok_and(|v| v.trim() == "1"));
    let choice = RawChoice::new(rr_on, forced, gi_raw, reflect_raw);
    KEEP_GI.store(choice.keep_gi, std::sync::atomic::Ordering::Relaxed);
    KEEP_REFLECTIONS.store(choice.keep_reflections, std::sync::atomic::Ordering::Relaxed);
    KEEP_LIGHTS.store(choice.keep_lights, std::sync::atomic::Ordering::Relaxed);
    RAW.store(choice.spatial, std::sync::atomic::Ordering::Relaxed);
    RAW_TEMPORAL.store(choice.temporal, std::sync::atomic::Ordering::Relaxed);
}

/// What `set_raw` skips this frame: the à-trous filter (`spatial`) and the
/// temporal history, and the passes whose à-trous filter runs all the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RawChoice {
    spatial: bool,
    temporal: bool,
    keep_gi: bool,
    keep_reflections: bool,
    keep_lights: bool,
}

impl RawChoice {
    /// `forced`: `AURORA_RT_RAW`'s (à-trous, history) skipped, for every
    /// pass; `gi_raw`: `AURORA_RT_GI_RAW=1`; `reflect_raw`:
    /// `AURORA_RT_REFLECT_RAW=1`.
    fn new(rr_on: bool, forced: Option<(bool, bool)>, gi_raw: bool, reflect_raw: bool) -> Self {
        let (spatial, temporal) = forced.unwrap_or((rr_on, false));
        let kept = forced.is_none();
        RawChoice {
            spatial,
            temporal,
            keep_gi: kept && !gi_raw,
            keep_reflections: kept && !reflect_raw,
            keep_lights: kept,
        }
    }

    /// Whether a pass kept by `keep` goes without its à-trous filter.
    #[cfg(test)]
    fn skips(self, keep: bool) -> bool {
        filter_skipped(self.spatial, keep)
    }
}

/// Whether a pass goes without its à-trous filter this frame: skipped
/// (`RAW`) and not kept all the same (`Denoise::kept_under_rr`).
fn filter_skipped(spatial: bool, kept: bool) -> bool {
    spatial && !kept
}

/// The most frames a traced pass's history averages this frame, 0 for its
/// shader's own (`set_raw`): 1 keeps each frame's samples alone.
fn history_cap() -> f32 {
    if RAW_TEMPORAL.load(std::sync::atomic::Ordering::Relaxed) {
        1.0
    } else {
        0.0
    }
}

/// A pixel's further rays to the sun at a sharp shadow's edge, at most
/// (rt_lights.wgsl `SHARP_RAYS`, `sun_more`).
const SHARP_RAYS: u32 = 3;
/// The shares the view's pixels that ask for those rays are counted in
/// (rt_lights.wgsl `SUN_ASK_SLOTS`, `sun_more_count`).
const SUN_ASK_SLOTS: u32 = 64;
/// The most `RtTuning::sun_more` asks for: every pixel its `SHARP_RAYS`.
const SUN_MORE_MOST: u32 = SHARP_RAYS * 1024;

/// The further rays to the sun that the pixels of one share of a view of
/// `size` may send a frame (rt_lights.wgsl `params.tuning.y`): `more` for
/// each 1024 of the view's pixels (`RtTuning::sun_more`), over the
/// shader's shares. What the frame spends on them then follows the view's
/// size, as the sun's own ray a pixel does, and not what the view shows.
fn sun_more_budget(size: (u32, u32), more: u32) -> f32 {
    size.0 as f32 * size.1 as f32 * more.min(SUN_MORE_MOST) as f32 / (1024.0 * SUN_ASK_SLOTS as f32)
}

/// What `sun_asks` holds after its counts for the pass of the sun's further
/// rays (rt_lights.wgsl `MORE_LIST_AT`): room for `room` rays (a word each,
/// then six for what each found) and a word for each of `pixels` pixels.
/// None of it until that pass first runs: a place whose rays never meet
/// alpha-masked faces keeps the 1 KB of the counts.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct SunList {
    room: u32,
    pixels: u64,
}

impl SunList {
    /// rt_lights.wgsl `MORE_COUNT`, `MORE_ROOM`, `TALLY_AT`, `TALLY_SLOTS`
    /// and `MORE_LIST_AT`, in words.
    const COUNT: u64 = 128;
    const ROOM: u64 = 129;
    const TALLY: u64 = 160;
    const TALLY_SLOTS: u64 = 32;
    const HEAD: u64 = 256;
    /// The most rays a list holds (58 MB of them), and the widest view a
    /// ray's word names a pixel of (13 bits each way).
    const MOST: u32 = 1 << 21;
    const WIDEST: u32 = 8191;

    /// The list a view of `size` needs where each of its `SUN_ASK_SLOTS`
    /// shares sends `rays` further rays a frame (`sun_more_budget`): room
    /// for twice the frame's rays, the most `sun_more_count` lets go
    /// whatever asks (and a margin for the parts of a ray it rounds up).
    /// `None` for a view or a count of rays the pass of their own is not
    /// made for: the reuse then traces them, as it always can.
    fn of(size: (u32, u32), rays: f32) -> Option<SunList> {
        let most = 2.0 * f64::from(rays.max(0.0)) * f64::from(SUN_ASK_SLOTS);
        let fits = size.0.max(size.1) <= Self::WIDEST && most > 0.0 && most + 4096.0 <= f64::from(Self::MOST);
        fits.then(|| SunList {
            room: (most as u32 + 4096).next_multiple_of(64),
            pixels: u64::from(size.0) * u64::from(size.1),
        })
    }

    fn holds(self, other: SunList) -> bool {
        self.room >= other.room && self.pixels >= other.pixels
    }

    fn bytes(self) -> u64 {
        (Self::HEAD + 7 * u64::from(self.room) + self.pixels) * 4
    }

    fn buffer(self, device: &wgpu::Device) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rt lights sun asks"),
            size: self.bytes(),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }
}

/// `AURORA_RT_SUN_MORE_PASS` (docs/TESTING.md): the pass that traces the
/// sun's further rays, forced for a launch.
#[derive(Clone, Copy, PartialEq, Debug)]
enum SunMoreForced {
    /// Unset: chosen by what the rays meet.
    Chosen,
    /// `reuse`: always the reuse, as before the pass of their own.
    Reuse,
    /// `own`: always the pass of their own.
    Own,
    /// `alt`: the reuse while the clock's seconds, divided by
    /// `AURORA_ALT_SECONDS` (five by default), are even, the choice
    /// otherwise: a comparison within one session.
    Alternate,
}

fn sun_more_pass_named(value: Option<&str>) -> SunMoreForced {
    match value.map(str::trim) {
        Some("reuse") => SunMoreForced::Reuse,
        Some("own") => SunMoreForced::Own,
        Some("alt") => SunMoreForced::Alternate,
        _ => SunMoreForced::Chosen,
    }
}

/// The share of the sun's further rays that tested an alpha-masked face,
/// over the last readings: each reading weighs nine tenths of the one
/// after it, so that a few pixels' counts of one frame do not swing it.
#[derive(Clone, Copy, Default, Debug)]
struct MaskedShare {
    traced: f64,
    masked: f64,
}

impl MaskedShare {
    /// Fewer counted rays than this say nothing.
    const ENOUGH: f64 = 256.0;

    fn add(&mut self, traced: u64, masked: u64) -> Option<f64> {
        self.traced = 0.9 * self.traced + traced as f64;
        self.masked = 0.9 * self.masked + masked as f64;
        (self.traced >= Self::ENOUGH).then(|| self.masked / self.traced)
    }
}

/// Which of the two passes is the faster for the sun's further rays, by the
/// GPU's clock: every [`SunTrial::WAIT`] frames the passes are timed over
/// [`SunTrial::WINDOW`] frames with the rays where they go, as many with
/// them in the other pass, and as many where they go again. The other pass
/// takes them when its median is under the mean of the two around it by
/// [`SunTrial::MARGIN`]. Both send the same rays: a comparison changes no
/// pixel. The share of masked faces ([`sun_more_own`]) says which is the
/// faster on the card it was measured on (an RTX 3090); on an RTX 5090 the
/// pass of their own is, by 0.19 ms of 2.04 on a body's close-up, where
/// that rule keeps the reuse (2026-12-20).
#[derive(Debug, Default)]
struct SunTrial {
    /// Frames until the next comparison.
    wait: u32,
    /// Frames the comparison under way has lasted.
    age: u32,
    /// The window being filled: the choice, the other, the choice again.
    step: usize,
    windows: [Vec<f32>; 3],
}

impl SunTrial {
    const FIRST: u32 = 120;
    const WAIT: u32 = 1800;
    const SOON: u32 = 300;
    const WINDOW: usize = 32;
    const MARGIN: f32 = 0.03;
    /// The two windows of the choice further apart than this: the view
    /// changed under the comparison, which says nothing.
    const DRIFT: f32 = 0.1;
    const GIVE_UP: u32 = 600;

    fn new() -> Self {
        SunTrial {
            wait: Self::FIRST,
            ..Default::default()
        }
    }

    /// Where this frame's rays go, of a choice of `own`: in the other pass
    /// for the comparison's middle window.
    fn wants(&self, own: bool) -> bool {
        own != (self.wait == 0 && self.step == 1)
    }

    /// Once a frame. A comparison that gets no time (no free read back, a
    /// list too short for the pass of their own) is given up.
    fn frame(&mut self) {
        if self.wait > 0 {
            self.wait -= 1;
        } else {
            self.age += 1;
            if self.age > Self::GIVE_UP {
                self.rest(Self::WAIT);
            }
        }
    }

    fn rest(&mut self, wait: u32) {
        *self = SunTrial {
            wait,
            ..Default::default()
        };
    }

    /// The next comparison within [`Self::SOON`] frames: the view changed.
    fn sooner(&mut self) {
        self.wait = self.wait.min(Self::SOON);
    }

    /// A frame's time on the clock (any unit), with its rays in the pass
    /// of their own or not (`ran_own`), under a choice of `own`. The new
    /// choice, when a comparison ends: (it, the other pass's time over the
    /// choice's).
    fn sample(&mut self, ran_own: bool, own: bool, time: f32) -> Option<(bool, f32)> {
        if self.wait > 0 || ran_own != self.wants(own) || !(time > 0.0 && time.is_finite()) {
            return None;
        }
        self.windows[self.step].push(time);
        if self.windows[self.step].len() < Self::WINDOW {
            return None;
        }
        self.step += 1;
        if self.step < self.windows.len() {
            return None;
        }
        // (the median: a frame the GPU spent elsewhere does not count)
        let [before, other, after] = std::mem::take(&mut self.windows).map(|mut window| {
            window.sort_by(f32::total_cmp);
            window[window.len() / 2]
        });
        let ours = 0.5 * (before + after);
        if (before - after).abs() > Self::DRIFT * ours {
            self.rest(Self::SOON);
            return None;
        }
        self.rest(Self::WAIT);
        Some((own != (other < ours * (1.0 - Self::MARGIN)), other / ours))
    }
}

/// The GPU's clock around the passes that differ by where the sun's further
/// rays go (the reuse, or the asking, the rays' own and the list's reuse):
/// two marks a frame, read back with the rays' counts a few frames late.
struct SunClock {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    /// Last frame's marks were written, its rays in the pass of their own
    /// or not.
    marked: Option<bool>,
}

impl SunClock {
    const BYTES: u64 = 16;

    /// None where the device writes no mark between passes, and on Metal,
    /// whose marks between passes are not the passes' times.
    fn new(device: &wgpu::Device) -> Option<Self> {
        let marks = wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        (device.features().contains(marks) && device.adapter_info().backend != wgpu::Backend::Metal).then(|| SunClock {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("rt lights sun more clock"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("rt lights sun more clock"),
                size: Self::BYTES,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            marked: None,
        })
    }
}

/// Whether the sun's further rays go in a pass of their own, from the share
/// of them that tested an alpha-masked face and from where they go now:
/// above six tenths they move there, under four tenths they come back.
/// Measured on an RTX 3090 (2026-12-08): the pass of their own is the
/// faster where the rays cross foliage or lace, the reuse where they meet
/// opaque faces, by a few percent of the lights' passes each way.
fn sun_more_own(own: bool, share: f64) -> bool {
    if own { share > 0.4 } else { share > 0.6 }
}

/// Which pass traces the sun's further rays: the reuse, each pixel its own
/// (rt_lights.wgsl `cs_lights_reuse`), or a pass of their own
/// (`cs_lights_ask`, `cs_sun_more_trace`, `cs_lights_reuse_list`), whichever
/// is the faster for what they meet: by the GPU's clock where it has one
/// ([`SunTrial`], [`SunClock`]), by the share of masked faces until its
/// first comparison and where it has none (`sun_more_own`). Both send the
/// same rays and add them in the same order: the choice never changes the
/// image.
/// The shader counts the rays of one pixel in sixteen (`sun_more_tally`);
/// the counts come back a few frames late, without waiting on the GPU.
struct SunMorePass {
    ring: Vec<(wgpu::Buffer, Arc<std::sync::atomic::AtomicU8>)>,
    next: usize,
    forced: SunMoreForced,
    own: bool,
    share: MaskedShare,
    clock: Option<SunClock>,
    /// Each read back's frame: timed with its rays in the pass of their
    /// own or not (None: not timed).
    tags: Vec<Option<bool>>,
    trial: SunTrial,
    /// The clock has chosen once: the share of masked faces no longer
    /// does, and a change of what it says brings the next comparison
    /// forward (`hint`: what it said last).
    timed: bool,
    hint: bool,
    /// Frames since the choice last changed: it holds for `HOLD` at least.
    since: u32,
    /// Frames left in the reuse after a list that was too short.
    rest: u32,
    last: Option<bool>,
}

impl SunMorePass {
    /// The count of the listed rays and the tally, in `sun_asks`.
    const AT: u64 = SunList::COUNT * 4;
    const BYTES: u64 = (SunList::TALLY + 2 * SunList::TALLY_SLOTS - SunList::COUNT) * 4;
    const HOLD: u32 = 60;
    const REST: u32 = 600;

    fn new(device: &wgpu::Device) -> Self {
        let ring = (0..3)
            .map(|_| {
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("rt lights sun more read back"),
                    size: crate::readback::readback_size(Self::BYTES + SunClock::BYTES),
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                (buffer, Arc::new(std::sync::atomic::AtomicU8::new(FREE)))
            })
            .collect();
        static FORCED: OnceLock<SunMoreForced> = OnceLock::new();
        let forced = *FORCED.get_or_init(|| sun_more_pass_named(std::env::var("AURORA_RT_SUN_MORE_PASS").ok().as_deref()));
        if forced != SunMoreForced::Chosen {
            log::info!("rt lights: the sun's further rays' pass is forced: {forced:?} (AURORA_RT_SUN_MORE_PASS)");
        }
        SunMorePass {
            ring,
            next: 0,
            forced,
            own: false,
            share: MaskedShare::default(),
            clock: SunClock::new(device).filter(|_| forced == SunMoreForced::Chosen),
            tags: vec![None; 3],
            trial: SunTrial::new(),
            timed: false,
            hint: false,
            since: Self::HOLD,
            rest: 0,
            last: None,
        }
    }

    /// Once a frame, before its passes: takes the counts that came back,
    /// sends last frame's to a free read back and empties them. Whether
    /// this frame's rays go in the pass of their own, whose list holds
    /// `room` rays.
    fn own(&mut self, encoder: &mut wgpu::CommandEncoder, sun_asks: &wgpu::Buffer, room: u32) -> bool {
        use std::sync::atomic::Ordering;
        self.since = self.since.saturating_add(1);
        self.rest = self.rest.saturating_sub(1);
        if self.clock.is_some() {
            self.trial.frame();
        }
        for (slot, (buffer, state)) in self.ring.iter().enumerate() {
            match state.load(Ordering::Acquire) {
                WRITTEN => {
                    state.store(MAPPING, Ordering::Release);
                    let state = state.clone();
                    buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                        state.store(if r.is_ok() { MAPPED } else { FREE }, Ordering::Release);
                    });
                }
                MAPPED => {
                    let (mut listed, mut traced, mut masked) = (0u32, 0u64, 0u64);
                    let mut time = None;
                    if let Ok(data) = buffer.slice(..).get_mapped_range() {
                        if let Some(ran) = self.tags[slot].take() {
                            let at = Self::BYTES as usize;
                            let [begin, end] = crate::readback::u64_array::<2>(&data[at..at + SunClock::BYTES as usize]);
                            time = (end > begin).then(|| (ran, (end - begin) as f32));
                        }
                        let words: &[u32] = bytemuck::cast_slice(&data[..Self::BYTES as usize]);
                        listed = words[0];
                        for pair in words[(SunList::TALLY - SunList::COUNT) as usize..].as_chunks::<2>().0 {
                            traced += u64::from(pair[0]);
                            masked += u64::from(pair[1]);
                        }
                    }
                    buffer.unmap();
                    state.store(FREE, Ordering::Release);
                    // (cannot be, by what `sun_more_count` lets go: pixels
                    // went without their rays that frame)
                    if room > 0 && listed > room && self.rest == 0 {
                        log::warn!("rt lights: {listed} further rays to the sun for a list of {room}: the reuse traces them for a while");
                        self.rest = Self::REST;
                    }
                    let share = self.share.add(traced, masked);
                    if let Some(share) = share
                        && self.timed
                    {
                        if sun_more_own(self.hint, share) != self.hint {
                            self.hint = !self.hint;
                            self.trial.sooner();
                        }
                    } else if let Some(share) = share
                        && self.since >= Self::HOLD
                        && sun_more_own(self.own, share) != self.own
                    {
                        self.own = !self.own;
                        self.hint = self.own;
                        self.since = 0;
                        log::info!(
                            "rt lights: the sun's further rays now go in {} ({:.0} % of those counted tested an alpha-masked face)",
                            if self.own { "a pass of their own" } else { "the reuse" },
                            100.0 * share
                        );
                    }
                    if let Some((ran, time)) = time
                        && let Some((own, ratio)) = self.trial.sample(ran, self.own, time)
                    {
                        self.timed = true;
                        if own != self.own {
                            self.own = own;
                            self.since = 0;
                            log::info!(
                                "rt lights: the sun's further rays now go in {} ({:.0} % of the other's time on the GPU's clock)",
                                if self.own { "a pass of their own" } else { "the reuse" },
                                100.0 * ratio
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        let (readback, state) = &self.ring[self.next];
        if state.load(Ordering::Acquire) == FREE {
            encoder.copy_buffer_to_buffer(sun_asks, Self::AT, readback, 0, Self::BYTES);
            self.tags[self.next] = None;
            if let Some(clock) = &mut self.clock
                && let Some(ran) = clock.marked.take()
            {
                encoder.copy_buffer_to_buffer(&clock.resolve, 0, readback, Self::BYTES, SunClock::BYTES);
                self.tags[self.next] = Some(ran);
            }
            state.store(WRITTEN, Ordering::Release);
            self.next = (self.next + 1) % self.ring.len();
        }
        encoder.clear_buffer(sun_asks, SunList::TALLY * 4, Some(2 * SunList::TALLY_SLOTS * 4));
        let own = self.rest == 0
            && match self.forced {
                SunMoreForced::Chosen if self.clock.is_some() => self.trial.wants(self.own),
                SunMoreForced::Chosen => self.own,
                SunMoreForced::Reuse => false,
                SunMoreForced::Own => true,
                SunMoreForced::Alternate => !alt_even() && self.own,
            };
        if self.forced == SunMoreForced::Alternate && self.last != Some(alt_even()) {
            self.last = Some(alt_even());
            log::info!(
                "rt lights: sun more pass alternation: now {}",
                if alt_even() { "the reuse (as before)" } else { "the choice" }
            );
        }
        own
    }

    /// Before and after the passes that differ by where the rays go
    /// (`ran_own`: in the pass of their own this frame): the clock's marks.
    fn mark_begin(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(clock) = &self.clock {
            encoder.write_timestamp(&clock.queries, 0);
        }
    }

    fn mark_end(&mut self, encoder: &mut wgpu::CommandEncoder, ran_own: bool) {
        if let Some(clock) = &mut self.clock {
            encoder.write_timestamp(&clock.queries, 1);
            encoder.resolve_query_set(&clock.queries, 0..2, &clock.resolve, 0);
            clock.marked = Some(ran_own);
        }
    }
}

/// Whether the clock's seconds, divided by `AURORA_ALT_SECONDS` (five
/// unless a whole number from 1 to 3600), are even: the half of
/// `AURORA_RT_SUN_MORE_PASS=alt` and of `AURORA_RT_GLASS=alt` that draws as
/// before.
fn alt_even() -> bool {
    static SECONDS: OnceLock<u64> = OnceLock::new();
    let seconds = *SECONDS.get_or_init(|| {
        std::env::var("AURORA_ALT_SECONDS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|s| (1..=3600).contains(s))
            .unwrap_or(5)
    });
    (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
        / seconds)
        .is_multiple_of(2)
}

/// `AURORA_RT_SUN_MORE=<count>` (docs/TESTING.md): the further rays to the
/// sun for each 1024 pixels this launch, whatever the ray tracing quality:
/// 0 for none, 3072 for every pixel that asks.
fn sun_more_named(value: Option<&str>) -> Option<u32> {
    value?.trim().parse::<u32>().ok().map(|more| more.min(SUN_MORE_MOST))
}

impl Denoise {
    /// `pair`: two numbers filtered at once, each by its own variance
    /// (rt_denoise.wgsl `cs_variance_pair`), in place of one colour, with a
    /// tint beside that takes the first's weights.
    fn new(device: &wgpu::Device, label: &'static str, floor: f32, pair: bool) -> Self {
        let variance = if pair { "cs_variance_pair" } else { "cs_variance" };
        Self::with(
            device,
            label,
            floor,
            pair,
            Some(variance),
            if pair { "cs_atrous_pair" } else { "cs_atrous" },
            ATROUS_PASSES,
        )
    }

    /// The pooling of two shares, each with the rays it is the mean of
    /// (rt_denoise.wgsl `cs_atrous_shares`, for rt_gi.wgsl's sky pass). No
    /// variance pass: the caller's own pass marks the tiles (`tiles`, made
    /// by `prepare`), and the image it wrote is the first of the two
    /// `encode` is given. Under Ray Reconstruction it runs when GI's own
    /// filter does (`set_raw`): a share is the mean of a pixel's few rays,
    /// and handed on unpooled it showed as grain and blotches on skin while
    /// the view moved (on the grid, 2026-12-05: clean again with
    /// `AURORA_RT_RAW=0`, the same build and place).
    fn shares(device: &wgpu::Device, label: &'static str) -> Self {
        Denoise {
            kept_under_rr: Some(&KEEP_GI),
            ..Self::with(device, label, 0.0, false, None, "cs_atrous_shares", SHARE_PASSES)
        }
    }

    fn with(
        device: &wgpu::Device,
        label: &'static str,
        floor: f32,
        pair: bool,
        variance: Option<&'static str>,
        atrous: &'static str,
        passes: usize,
    ) -> Self {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/rt_denoise.wgsl").into()),
        });
        let unfiltered = wgpu::TextureSampleType::Float { filterable: false };
        let mut entries = vec![
            uniform_entry::<DenoiseU>(),
            texture_entry(1, unfiltered),
            texture_entry(2, unfiltered),
            storage_texture_entry(3, DENOISE_FORMAT),
            storage_entry(4, false),
        ];
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 7,
            ..uniform_entry::<DenoiseSeen>()
        });
        if pair {
            entries.extend([
                texture_entry(5, unfiltered),
                storage_texture_entry(6, SHARE_FORMAT),
                texture_entry(8, unfiltered),
            ]);
        }
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(label),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &'static str| {
            device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let uniform = |size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let params = (0..=passes).map(|_| uniform(std::mem::size_of::<DenoiseU>())).collect();
        let seen = uniform(std::mem::size_of::<DenoiseSeen>());
        Denoise {
            variance: variance.map(&pipeline),
            atrous: pipeline(atrous),
            layout,
            params,
            seen,
            tiles: None,
            params_for: None,
            floor,
            passes,
            kept_under_rr: None,
        }
    }

    /// The passes' constants for images of `size` traced in the view `seen`,
    /// written before the denoiser's compute pass begins (`encode`). `first` is the frame
    /// number of an instance that keeps its first à-trous pass as the next
    /// frame's history: what is kept is rounded by a chance that changes
    /// with it (rt_denoise.wgsl `dithered`), at each round of a photo too.
    #[allow(clippy::too_many_arguments)]
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        size: (u32, u32),
        seen: &DenoiseSeen,
        tinted: bool,
        first: Option<u32>,
        round: Round,
    ) {
        put(device, queue, encoder, &self.seen, bytemuck::bytes_of(seen), round);
        if self.params_for != Some((size.0, size.1, tinted)) {
            for (k, buffer) in self.params.iter().enumerate() {
                let step = if k == 0 { 0 } else { 1u32 << (k - 1) };
                // (an instance is always given a first image, or never)
                let (held, tint_held) = calm_held(k, first.is_some());
                let flag = |on: bool| if on { 1.0 } else { 0.0 };
                // (the shares' passes: `pooled_rays_brought`)
                let brought = if self.variance.is_none() && k > 0 {
                    pooled_rays_brought(step)
                } else {
                    0.0
                };
                let u = DenoiseU {
                    size: [size.0 as f32, size.1 as f32, step as f32, self.floor],
                    mode: [flag(tinted), brought, flag(held), flag(tint_held)],
                };
                put(device, queue, encoder, buffer, bytemuck::bytes_of(&u), round);
            }
            let count = size.0.div_ceil(8) as u64 * size.1.div_ceil(8) as u64;
            self.tiles = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("rt denoise tiles"),
                size: count * 4,
                // (a pass marks them; a test writes them itself)
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.params_for = Some((size.0, size.1, tinted));
        }
        if let (Some(frame), Some(buffer)) = (first, self.params.get(1)) {
            let u = DenoiseU {
                size: [size.0 as f32, size.1 as f32, 1.0, self.floor],
                mode: [if tinted { 1.0 } else { 0.0 }, 1.0 + (frame % (1 << 20)) as f32, 0.0, 0.0],
            };
            put(device, queue, encoder, buffer, bytemuck::bytes_of(&u), round);
        }
    }

    /// Filters `history` (rgb its mean, a its frames) of `size` beside its
    /// `guide`, through `ping`: the image of the two that holds the result.
    /// With `first`, the first à-trous pass is written there in place of
    /// `ping`, for the caller to keep as the next frame's history
    /// (`prepare` was given its frame number).
    /// A pair's `tint` is its history, its two images and whether it is
    /// kept (one pixel each otherwise, bound and left alone): the second
    /// image returned holds its result. Then the rays the pair's second
    /// number is the history of (rt_denoise.wgsl `sun_rays`).
    /// The shares have no variance pass: `history` is `ping[0]`, the image
    /// that pass would have written, and their passes go on from it.
    fn encode<'a>(
        &mut self,
        device: &wgpu::Device,
        pass: &mut wgpu::ComputePass<'_>,
        size: (u32, u32),
        history: &'a wgpu::TextureView,
        guide: &wgpu::TextureView,
        ping: &'a [wgpu::TextureView; 2],
        first: Option<&'a wgpu::TextureView>,
        tint: Option<(&'a wgpu::TextureView, &'a [wgpu::TextureView; 2], bool, &wgpu::TextureView)>,
    ) -> (&'a wgpu::TextureView, Option<&'a wgpu::TextureView>) {
        let mut input_tint = tint.map(|(history, ..)| history);
        // Ray Reconstruction denoises the traced passes itself (`set_raw`);
        // an instance that keeps its first pass as next frame's history
        // (`first`) runs that pass alone, or that history would never be
        // written, and hands on its input unfiltered
        let raw = filter_skipped(
            RAW.load(std::sync::atomic::Ordering::Relaxed),
            self.kept_under_rr
                .is_some_and(|keep| keep.load(std::sync::atomic::Ordering::Relaxed)),
        );
        if raw && first.is_none() {
            return (history, input_tint);
        }
        let raw_tint = input_tint;
        let Some(tiles) = &self.tiles else {
            return (history, input_tint);
        };
        let groups = (size.0.div_ceil(8), size.1.div_ceil(8));
        let mut input = history;
        for (k, params) in self.params.iter().enumerate().take(self.passes.max(1) + 1) {
            if raw && k > 1 {
                break;
            }
            let Some(pipeline) = (if k == 0 { self.variance.as_ref() } else { Some(&self.atrous) }) else {
                continue;
            };
            let output = first.filter(|_| k == 1).unwrap_or(&ping[k % 2]);
            let mut entries = vec![
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                view(1, input),
                view(2, guide),
                view(3, output),
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: tiles.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: self.seen.as_entire_binding(),
                },
            ];
            if let (Some((_, images, _, rays)), Some(read)) = (tint, input_tint) {
                entries.extend([view(5, read), view(6, &images[k % 2]), view(8, rays)]);
                // (the variance pass leaves the tint where it is)
                if k > 0 {
                    input_tint = Some(&images[k % 2]);
                }
            }
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("rt denoise"),
                layout: &self.layout,
                entries: &entries,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(groups.0, groups.1, 1);
            input = output;
        }
        if raw {
            return (history, raw_tint);
        }
        (input, input_tint)
    }
}

/// Whether the image pass `k` of the denoiser writes to holds this frame's
/// tiles with no noise already, and whether its tint's does: a pass copies
/// them as they are, so the image an earlier pass of the frame wrote to has
/// them. The passes write to two images in turn (`Denoise::encode`), the
/// second to `kept` instead where there is one; the tint's start at the
/// second pass.
fn calm_held(k: usize, kept: bool) -> (bool, bool) {
    let image = |pass: usize| if kept && pass == 1 { 2 } else { pass % 2 };
    (
        (0..k).any(|before| image(before) == image(k)),
        (1..k).any(|before| before % 2 == k % 2),
    )
}

impl Gi {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, scene_layout: &wgpu::BindGroupLayout, textures: &wgpu::BindGroupLayout) -> Self {
        let diag = GiDiag::from_env();
        let counts = (diag.asked == Some(GI_DIAG_COUNT)).then(|| crate::rt_gi_counts::GiCounts::new(device));
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("rt gi"),
            source: wgpu::ShaderSource::Wgsl(gi_source(counts.is_some()).into()),
        });
        // (binding 24 of the trace and the sky: the counters, with them)
        let counted = |mut entries: Vec<wgpu::BindGroupLayoutEntry>| {
            if counts.is_some() {
                entries.push(storage_entry(24, false));
            }
            entries
        };
        let unfiltered = wgpu::TextureSampleType::Float { filterable: false };
        let trace_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt gi trace"),
            entries: &counted(vec![
                uniform_entry::<GiU>(),
                texture_entry(1, wgpu::TextureSampleType::Depth),
                texture_entry(3, unfiltered),
                tlas_entry(4),
                tlas_entry(5),
                texture_entry(8, unfiltered),
                texture_entry(12, unfiltered),
                texture_entry(14, unfiltered),
                texture_entry(15, unfiltered),
                storage_texture_entry(16, GI_HIT_FORMAT),
                storage_texture_entry(17, GI_FORMAT),
                storage_entry(20, true),
                texture_entry(21, wgpu::TextureSampleType::Depth),
                texture_entry(25, unfiltered),
                texture_entry(30, unfiltered),
            ]),
        });
        let reuse_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt gi reuse"),
            entries: &[
                uniform_entry::<GiU>(),
                texture_entry(1, wgpu::TextureSampleType::Depth),
                texture_entry(2, unfiltered),
                texture_entry(3, unfiltered),
                tlas_entry(4),
                tlas_entry(5),
                storage_texture_entry(6, GI_FORMAT),
                storage_texture_entry(7, GUIDE_FORMAT),
                texture_entry(12, unfiltered),
                texture_entry(13, unfiltered),
                texture_entry(18, unfiltered),
                texture_entry(19, unfiltered),
                storage_entry(20, true),
                texture_entry(25, unfiltered),
                texture_entry(31, unfiltered),
                storage_texture_entry(32, GI_FAST_FORMAT),
            ],
        });
        let filter_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt gi filter"),
            entries: &[
                uniform_entry::<GiU>(),
                texture_entry(1, wgpu::TextureSampleType::Depth),
                texture_entry(9, unfiltered),
                texture_entry(10, unfiltered),
                storage_texture_entry(11, GI_FORMAT),
                // (the smooth normal: the upsample's facing weight)
                texture_entry(12, unfiltered),
                texture_entry(22, unfiltered),
                storage_texture_entry(24, GI_OPEN_FORMAT),
            ],
        });
        let sky_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt gi sky"),
            entries: &counted(vec![
                uniform_entry::<GiU>(),
                texture_entry(1, wgpu::TextureSampleType::Depth),
                texture_entry(3, unfiltered),
                tlas_entry(4),
                tlas_entry(5),
                texture_entry(9, unfiltered),
                texture_entry(10, unfiltered),
                texture_entry(12, unfiltered),
                texture_entry(18, unfiltered),
                storage_texture_entry(21, GI_FORMAT),
                storage_texture_entry(23, GI_FORMAT),
                texture_entry(25, unfiltered),
                storage_texture_entry(26, GI_FORMAT),
                texture_entry(27, unfiltered),
                storage_texture_entry(28, GI_SKY_KEPT_FORMAT),
                storage_entry(29, false),
            ]),
        });
        let pipeline = |label: &'static str, layouts: &[Option<&wgpu::BindGroupLayout>], entry: &'static str| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: layouts,
                immediate_size: 0,
            });
            device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let probes = crate::rt_gi_probes::GiProbes::new(device, queue, scene_layout, textures, counts.is_some());
        // (group 3: the probes' light, crate::gi::SAMPLE_GROUP)
        let trace = pipeline(
            "rt gi trace",
            &[
                Some(&trace_layout),
                Some(scene_layout),
                Some(textures),
                Some(&probes.volume.sample_layout),
            ],
            "cs_gi",
        );
        let snow_trace = {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("rt gi trace, snow"),
                bind_group_layouts: &[
                    Some(&trace_layout),
                    Some(scene_layout),
                    Some(textures),
                    Some(&probes.volume.sample_layout),
                ],
                immediate_size: 0,
            });
            crate::rt_hit_light::SnowPipeline::new(device, "rt gi trace, snow", &layout, &module, "cs_gi")
        };
        // (the reuse's shadow ray reads the scene's tables and textures too)
        let reuse = pipeline(
            "rt gi reuse",
            &[
                Some(&reuse_layout),
                Some(scene_layout),
                Some(textures),
                Some(&probes.volume.sample_layout),
            ],
            "cs_gi_reuse",
        );
        let filter = pipeline("rt gi filter", &[Some(&filter_layout)], "cs_gi_filter");
        // (group 3: the probes' sight of the sky; the scene's faces, tables
        // and textures for the rays that tell which probes see a pixel,
        // gi_hit.wgsl `gi_probe_seen`)
        let sky = pipeline(
            "rt gi sky",
            &[
                Some(&sky_layout),
                Some(scene_layout),
                Some(textures),
                Some(&probes.volume.sample_layout),
            ],
            "cs_gi_sky",
        );
        let pictures_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt gi pictures"),
            entries: &counted(vec![
                uniform_entry::<GiU>(),
                texture_entry(1, wgpu::TextureSampleType::Depth),
                tlas_entry(4),
                tlas_entry(5),
                texture_entry(9, unfiltered),
                texture_entry(10, unfiltered),
                storage_entry(20, true),
                texture_entry(22, unfiltered),
                storage_texture_entry(23, GI_FORMAT),
                texture_entry(25, unfiltered),
            ]),
        });
        let pictures = pipeline(
            "rt gi pictures",
            &[
                Some(&pictures_layout),
                Some(scene_layout),
                Some(textures),
                Some(&probes.volume.sample_layout),
            ],
            "cs_gi_pictures",
        );
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rt gi"),
            size: std::mem::size_of::<GiU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        log::info!("ray tracing: indirect light on, in the screen-space indirect light's place");
        Gi {
            trace_layout,
            reuse_layout,
            filter_layout,
            sky_layout,
            pictures,
            pictures_layout,
            trace,
            snow_trace,
            reuse,
            filter,
            sky,
            buffer,
            denoise: Denoise {
                kept_under_rr: Some(&KEEP_GI),
                ..Denoise::new(device, "rt gi denoise", GI_NOISE_FLOOR, false)
            },
            shares: Denoise::shares(device, "rt gi shares"),
            // the trace, the reuse, the denoiser, the sky, its shares'
            // pooling, the upsample
            timer: Timer::new(device, queue, 7),
            last: 0,
            history_for: None,
            prev_clip_from_world: glam::Mat4::IDENTITY,
            prev_camera: glam::Vec3::ZERO,
            prev_jitter: glam::Vec2::ZERO,
            frame: 0,
            screen: None,
            traced_at: None,
            frame_seconds: 1.0 / 60.0,
            changes: crate::rt_light_changes::LightChanges::default(),
            probes,
            neighbours: GI_NEIGHBOURS,
            diag,
            counts,
        }
    }
}

/// The traced indirect light's shader: the shared parts, the probes' read
/// (crate::gi), then rt_gi.wgsl.
fn reflect_source() -> String {
    source(&[
        RT_VIEW,
        RT_LIGHT,
        RT_PROBES,
        RT_HISTORY,
        RT_SNOW,
        &crate::gi::bound_sample_source(),
        include_str!("shaders/rt_reflect.wgsl"),
    ])
}

/// `counted`: with the hooks of `AURORA_RT_GI_DIAG=count`
/// (rt_gi_counts.rs).
fn gi_source(counted: bool) -> String {
    let read = if counted {
        crate::gi::bound_sample_source_with(&crate::rt_gi_counts::hooks())
    } else {
        crate::gi::bound_sample_source()
    };
    source(&[RT_VIEW, RT_LIGHT, RT_HISTORY, RT_SNOW, &read, include_str!("shaders/rt_gi.wgsl")])
}

impl Lights {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene_layout: &wgpu::BindGroupLayout,
        textures: &wgpu::BindGroupLayout,
        points: bool,
    ) -> Self {
        let noted = lights_diag().is_some();
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("rt lights"),
            source: wgpu::ShaderSource::Wgsl(lights_source(noted).into()),
        });
        let unfiltered = wgpu::TextureSampleType::Float { filterable: false };
        let lights_entry = storage_entry(2, true);
        let trace_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt lights trace"),
            entries: &[
                uniform_entry::<LightsU>(),
                texture_entry(1, wgpu::TextureSampleType::Depth),
                lights_entry,
                tlas_entry(5),
                tlas_entry(6),
                texture_entry(12, unfiltered),
                storage_texture_entry(15, MID_FORMAT),
                storage_entry(30, false),
            ],
        });
        let layer_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt translucent direct light"),
            entries: &[
                uniform_entry::<LightsU>(),
                texture_entry(1, wgpu::TextureSampleType::Depth),
                lights_entry,
                tlas_entry(5),
                tlas_entry(6),
                texture_entry(27, unfiltered),
                storage_texture_entry(28, MID_FORMAT),
                storage_entry(30, false),
                texture_entry(32, unfiltered),
            ],
        });
        let layer_lamps_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt translucent lamps"),
            entries: &[
                uniform_entry::<LightsU>(),
                texture_entry(1, wgpu::TextureSampleType::Depth),
                lights_entry,
                tlas_entry(5),
                tlas_entry(6),
                texture_entry(27, unfiltered),
                storage_entry(30, false),
                storage_texture_entry(31, LAYER_LAMPS_FORMAT),
            ],
        });
        let mut reuse_entries = vec![
            uniform_entry::<LightsU>(),
            texture_entry(1, wgpu::TextureSampleType::Depth),
            lights_entry,
            texture_entry(7, unfiltered),
            tlas_entry(5),
            tlas_entry(6),
            storage_texture_entry(8, SHARE_FORMAT),
            texture_entry(10, unfiltered),
            texture_entry(12, unfiltered),
            texture_entry(13, unfiltered),
            storage_texture_entry(14, GUIDE_FORMAT),
            texture_entry(16, wgpu::TextureSampleType::Uint),
            texture_entry(17, unfiltered),
            storage_texture_entry(18, SHARE_FORMAT),
            texture_entry(20, unfiltered),
            texture_entry(21, unfiltered),
            storage_texture_entry(22, SHARE_FORMAT),
            storage_entry(25, false),
            storage_entry(30, false),
            texture_entry(33, unfiltered),
            storage_texture_entry(34, LIGHT_FAST_FORMAT),
        ];
        if noted {
            reuse_entries.push(storage_texture_entry(29, NOTE_FORMAT));
        }
        let reuse_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt lights reuse"),
            entries: &reuse_entries,
        });
        let filter_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rt lights filter"),
            entries: &[
                uniform_entry::<LightsU>(),
                texture_entry(9, unfiltered),
                texture_entry(10, unfiltered),
                storage_texture_entry(11, RESULT_FORMAT),
                texture_entry(19, unfiltered),
                texture_entry(23, unfiltered),
                storage_texture_entry(24, RESULT_FORMAT),
                texture_entry(26, unfiltered),
            ],
        });
        let pipeline = |label: &'static str, layouts: &[Option<&wgpu::BindGroupLayout>], entry: &'static str| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: layouts,
                immediate_size: 0,
            });
            device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        // the trace reads the scene's tables and textures at each candidate
        // hit (rt_common.wgsl `stops`)
        let trace = pipeline(
            "rt lights trace",
            &[Some(&trace_layout), Some(scene_layout), Some(textures)],
            "cs_lights",
        );
        let layer = pipeline(
            "rt translucent direct light",
            &[Some(&layer_layout), Some(scene_layout), Some(textures)],
            "cs_layer_direct",
        );
        let layer_lamps = pipeline(
            "rt translucent lamps",
            &[Some(&layer_lamps_layout), Some(scene_layout), Some(textures)],
            "cs_layer_lamps",
        );
        // the reuse traces the sun's further rays at a sharp shadow's edge
        // (rt_lights.wgsl `sun_more`), and counts the pixels that ask for
        // them in `sun_asks`: this frame's and last frame's, by share
        let reuse = pipeline(
            "rt lights reuse",
            &[Some(&reuse_layout), Some(scene_layout), Some(textures)],
            "cs_lights_reuse",
        );
        let ask = pipeline(
            "rt lights ask",
            &[Some(&reuse_layout), Some(scene_layout), Some(textures)],
            "cs_lights_ask",
        );
        let more = pipeline(
            "rt lights sun more",
            &[Some(&reuse_layout), Some(scene_layout), Some(textures)],
            "cs_sun_more_trace",
        );
        let reuse_list = pipeline(
            "rt lights reuse list",
            &[Some(&reuse_layout), Some(scene_layout), Some(textures)],
            "cs_lights_reuse_list",
        );
        let filter = pipeline("rt lights filter", &[Some(&filter_layout)], "cs_lights_filter");
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rt lights"),
            size: std::mem::size_of::<LightsU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sun_list = SunList::default();
        let sun_asks = sun_list.buffer(device);
        Lights {
            points,
            noted,
            layer,
            layer_layout,
            layer_lamps,
            layer_lamps_layout,
            trace_layout,
            reuse_layout,
            filter_layout,
            trace,
            reuse,
            ask,
            more,
            reuse_list,
            sun_pass: SunMorePass::new(device),
            own_pass: false,
            filter,
            buffer,
            sun_asks,
            sun_list,
            denoise: Denoise {
                kept_under_rr: Some(&KEEP_LIGHTS),
                ..Denoise::new(device, "rt lights denoise", SHARE_NOISE_FLOOR, true)
            },
            listed: Vec::new(),
            places: HashMap::new(),
            changes: crate::rt_light_changes::LightChanges::default(),
            timer: Timer::new(device, queue, 5),
            last: 0,
            history_for: None,
            prev_unjittered: glam::Mat4::IDENTITY,
            prev_camera: glam::Vec3::ZERO,
            frame: 0,
        }
    }
}

/// The object a light shines from as rt_common.wgsl `shadows_but` compares
/// it with a face's (`CullFace::object` plus one, `PointLight::source_id`):
/// a float, exact up to 2^24 objects; 0 (none) beyond.
fn emitter_key(source_id: u32) -> f32 {
    if source_id < 1 << 24 { source_id as f32 } else { 0.0 }
}

/// The lamps' part of a ray tracing quality, which trades their shadows'
/// noise for time (RtTuning's `lamps` and `lamp_*`): how many lights cast
/// traced shadows ([`traced_count`]), the neighbours whose samples a pixel
/// reuses (`neighbours`), and the denoiser's à-trous passes
/// over their share ([`Denoise::passes`]). Each ray tracing quality keeps
/// every lamp's shadow on: one ray a pixel, at its full resolution.
/// [`LampQuality::HIGH`] is the pass as it was before the qualities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LampQuality {
    pub lamps: u32,
    pub reuse: u32,
    pub denoise: u32,
    /// The further rays the lamps' reuse sends to the sun at sharp
    /// shadows' edges, for each 1024 pixels (`RtTuning::sun_more`).
    pub sun_more: u32,
}

impl LampQuality {
    pub const HIGH: Self = Self {
        lamps: 64,
        reuse: 4,
        denoise: 4,
        sun_more: 64,
    };
    /// Medium and Low filter with High's passes: two reach 3 pixels each
    /// way and three 7, and what the history leaves on a surface under
    /// several lamps is wider, so it crawled from frame to frame on floors
    /// and on avatars' skin, more so under DLSS Ray Reconstruction (grid
    /// report, 2026-12-02). They save on the lamps traced and on the
    /// neighbours reused.
    pub const MEDIUM: Self = Self {
        lamps: 16,
        reuse: 3,
        denoise: 4,
        sun_more: 32,
    };
    pub const LOW: Self = Self {
        lamps: 8,
        reuse: 2,
        denoise: 4,
        sun_more: 16,
    };

    /// What `tuning` asks for, within what the passes do.
    pub fn of(tuning: crate::RtTuning) -> Self {
        Self {
            lamps: traced_count(tuning) as u32,
            reuse: tuning.lamp_reuse.min(Self::HIGH.reuse),
            denoise: tuning.lamp_denoise.clamp(1, ATROUS_PASSES as u32),
            sun_more: tuning.sun_more.min(SUN_MORE_MOST),
        }
    }

    /// `tuning` with this quality's lamps.
    pub fn apply(self, tuning: crate::RtTuning) -> crate::RtTuning {
        crate::RtTuning {
            lamps: self.lamps,
            lamp_reuse: self.reuse,
            lamp_denoise: self.denoise,
            sun_more: self.sun_more,
            ..tuning
        }
    }

    /// The quality `AURORA_RT_LAMPS` names: `low`, `medium` or `high`.
    fn named(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "low" => Some(Self::LOW),
            "medium" => Some(Self::MEDIUM),
            "high" => Some(Self::HIGH),
            _ => None,
        }
    }
}

/// `tuning` with the lamps' quality `AURORA_RT_LAMPS` forces for a launch
/// (a measurement of each quality, whatever the settings and without
/// changing them), then with the sun's further rays `AURORA_RT_SUN_MORE`
/// sets (`sun_more_named`); as it is when a variable is unset or names none.
pub(crate) fn forced_tuning(tuning: crate::RtTuning) -> crate::RtTuning {
    static FORCED: OnceLock<(Option<LampQuality>, Option<u32>)> = OnceLock::new();
    let (quality, more) = *FORCED.get_or_init(|| {
        (
            std::env::var("AURORA_RT_LAMPS").ok().as_deref().and_then(LampQuality::named),
            sun_more_named(std::env::var("AURORA_RT_SUN_MORE").ok().as_deref()),
        )
    });
    let tuning = quality.map_or(tuning, |q| q.apply(tuning));
    crate::RtTuning {
        sun_more: more.unwrap_or(tuning.sun_more),
        ..tuning
    }
}

/// The build flags of the skeletons' bottom levels: `PREFER_FAST_BUILD`, as
/// they are built again whenever their pose drifts, or `PREFER_FAST_TRACE`
/// with `AURORA_RT_POSED_BUILD=trace`, to measure on the grid what every
/// ray near people gains against what each build costs. The same
/// triangles either way: the picture does not change.
fn posed_build_flags() -> wgpu::AccelerationStructureFlags {
    static FLAGS: OnceLock<wgpu::AccelerationStructureFlags> = OnceLock::new();
    *FLAGS.get_or_init(|| posed_build_named(std::env::var("AURORA_RT_POSED_BUILD").ok().as_deref()))
}

/// Whether the skeletons' bottom levels are updated in place when they are
/// built again ([`crate::rt_levels::Making::blas`]): they are, unless
/// `AURORA_RT_POSED_UPDATE=0` asks for a build from scratch each time, as
/// before, to compare. A level keeps the faces it was made for, so every
/// build of it after the first is an update: its tree is the first
/// build's, with its boxes moved to where the pose put the triangles. Six
/// avatars of 250,000 triangles posed at every frame took 1.22 ms of the
/// card's time built from scratch and 0.33 ms updated (RTX 5090); a ray
/// through such a level costs a little more (the shadows' trace went from
/// 0.29 to 0.36 ms there), and a full build now and then gave nothing
/// back. The pose pass writes every triangle at every build
/// (rt_pose.wgsl), which an update needs.
fn posed_update() -> bool {
    static UPDATE: OnceLock<bool> = OnceLock::new();
    *UPDATE.get_or_init(|| posed_update_named(std::env::var("AURORA_RT_POSED_UPDATE").ok().as_deref()))
}

/// [`posed_update`] from the variable's value: `0` builds from scratch,
/// anything else (unset) updates.
fn posed_update_named(value: Option<&str>) -> bool {
    value.map(str::trim) != Some("0")
}

/// [`posed_build_flags`] from the variable's value: `trace` the fast
/// trace, anything else (`build`, unset) the fast build.
fn posed_build_named(value: Option<&str>) -> wgpu::AccelerationStructureFlags {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("trace") => wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
        _ => wgpu::AccelerationStructureFlags::PREFER_FAST_BUILD,
    }
}

/// How many of the frame's first lights cast traced shadows, as
/// Preferences set it: common.wgsl `shared_light` leaves the others
/// unshadowed (the frame's `light_mode.z`, renderer.rs).
pub(crate) fn traced_count(tuning: crate::RtTuning) -> usize {
    (tuning.lamps as usize).clamp(1, MAX_TRACED_LIGHTS)
}

/// The frame's lights as rt_lights.wgsl reads them, in the frame uniform's
/// order, as many as cast traced shadows ([`traced_count`]); `places` is
/// where each was last frame, then where it is. A projector whose shadows
/// are off is listed (the lights keep their place) but never drawn
/// (`source.y` 2, rt_lights.wgsl `light_target`).
fn traced_lights(lights: &[crate::types::PointLight], places: &mut HashMap<u32, glam::Vec3>, tuning: crate::RtTuning) -> Vec<TracedLightU> {
    let before = std::mem::take(places);
    lights
        .iter()
        .take(traced_count(tuning))
        .map(|l| {
            let mut moved = 0.0;
            if l.source_id != 0 {
                moved = before.get(&l.source_id).map_or(0.0, |was| was.distance(l.position));
                places.insert(l.source_id, l.position);
            }
            TracedLightU {
                pos_radius: l.position.extend(l.radius).to_array(),
                color_falloff: l.color.extend(l.falloff).to_array(),
                source: [
                    l.source_radius,
                    match (l.projector.is_some(), tuning.projectors) {
                        (false, _) => 0.0,
                        (true, true) => 1.0,
                        (true, false) => 2.0,
                    },
                    if moved.is_finite() { moved } else { 0.0 },
                    emitter_key(l.source_id),
                ],
                beam: l.projector.map_or([[0.0; 4]; 4], |p| p.matrix.to_cols_array_2d()),
                apex: l.projector.map_or([0.0; 4], |p| p.origin.extend(0.0).to_array()),
            }
        })
        .collect()
}

impl RtShadows {
    /// Follows `options` with what it has: drops what an effect turned off
    /// held. What an effect turned on lacks is made apart
    /// ([`RtShadows::parts_maker`]) and comes later ([`RtShadows::take`]):
    /// until then the frame keeps that effect's screen-space one.
    pub(crate) fn set_options(&mut self, options: crate::RayTracing) {
        if !options.reflections {
            self.reflect = None;
        }
        if !options.indirect {
            self.gi = None;
        }
        if let Some(l) = &mut self.lights {
            l.points = options.lights;
        }
    }

    /// What makes, on a worker thread, the parts `options` asks for and it
    /// lacks; None when it lacks none.
    pub(crate) fn parts_maker(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        textures: &wgpu::BindGroupLayout,
        options: crate::RayTracing,
    ) -> Option<impl FnOnce() -> Parts + Send + 'static> {
        let reflect = options.reflections && self.reflect.is_none();
        let gi = options.indirect && self.gi.is_none();
        if !reflect && !gi {
            return None;
        }
        let (device, queue, scene, textures) = (device.clone(), queue.clone(), self.scene_layout.clone(), textures.clone());
        Some(move || Parts {
            reflect: reflect.then(|| Reflect::new(&device, &queue, &scene, &textures)),
            gi: gi.then(|| Gi::new(&device, &queue, &scene, &textures)),
        })
    }

    /// Takes the parts a worker made, those it still lacks.
    pub(crate) fn take(&mut self, parts: Parts) {
        if self.reflect.is_none() {
            self.reflect = parts.reflect;
        }
        if self.gi.is_none() {
            self.gi = parts.gi;
        }
    }

    /// At the frame's end: the timers' reads that wait for it
    /// ([`Timer::read`]).
    pub(crate) fn read_timers(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let gi = self.gi.as_mut();
        let (gi, probes) = gi.map_or((None, None), |g| (g.timer.as_mut(), g.probes.timer_mut()));
        let timers = [
            self.timer.as_mut(),
            self.lights.as_mut().and_then(|l| l.timer.as_mut()),
            self.reflect.as_mut().and_then(|r| r.timer.as_mut()),
            gi,
            probes,
        ];
        for timer in timers.into_iter().flatten() {
            timer.read(encoder);
        }
    }

    /// Whether the point lights' shadows are traced: the frame then binds
    /// the mask with their share (common.wgsl `local_share`).
    pub(crate) fn traces_lights(&self) -> bool {
        self.lights.as_ref().is_some_and(|l| l.points)
    }

    /// Averages and filters the sun's soft shadow and, with the traced
    /// lights, traces the point lights' share by colour into the mask's
    /// `.gba`: after
    /// the sun's pass (which wrote this frame's ray to the targets' sun
    /// mask) and before the scene is lit. Runs on every traced frame: the
    /// mask the frame binds is its. `motion` is the prepass's normals and
    /// motion, or None without them.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode_lights(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        t: &Targets,
        light: &TraceLight,
        point_lights: &[crate::types::PointLight],
        depth: &wgpu::TextureView,
        layer_drawn: bool,
        legacy_ao: u8,
        motion: Option<&wgpu::TextureView>,
        black: &wgpu::TextureView,
        scene: &crate::packet::SceneGpu,
        round: Round,
        tuning: crate::RtTuning,
    ) {
        let scene_group = self.scene_group(device, scene);
        // the frame's lights, for the hits the reflections and the indirect
        // light shade too (a photo's later rounds have the first's)
        let lamps = match (round.first(), self.lights.as_mut()) {
            (false, Some(l)) if l.points => self.lamps_still.clone(),
            (false, _) => Vec::new(),
            (true, Some(l)) => traced_lights(point_lights, &mut l.places, tuning),
            (true, None) => traced_lights(point_lights, &mut HashMap::new(), tuning),
        };
        if round.first() {
            if !lamps.is_empty() {
                queue.write_buffer(&self.lamps, 0, bytemuck::cast_slice(&lamps));
            }
            self.lamps_count = lamps.len() as u32;
            self.lamps_moved = lamps.iter().any(|l| l.source[2] > 0.0);
            if round.still() {
                self.lamps_still = lamps.clone();
            }
        } else if std::mem::take(&mut self.lamps_moved) {
            // a lamp that moved since the view's last frame stands still
            // between two rounds: the history near it is no longer let go
            for lamp in &mut self.lamps_still {
                lamp.source[2] = 0.0;
            }
            put(device, queue, encoder, &self.lamps, bytemuck::cast_slice(&self.lamps_still), round);
        }
        let (Some(l), Some(tlas), Some(lt)) = (self.lights.as_mut(), self.tlas.as_ref(), t.lights.as_ref()) else {
            return;
        };
        let mesh_normals = motion.is_some();
        let motion = motion.unwrap_or(black);
        if let Some(timer) = l.timer.as_mut().filter(|_| round.first())
            && let Some((ms, frames)) = timer.harvest()
        {
            log::info!(
                "rt lights: trace {:.3} ms, reuse {:.3} ms, denoise {:.3} ms, filter {:.3} ms (GPU, mean of {frames} frames, {} lights listed)",
                ms[0],
                ms[1],
                ms[2],
                ms[3],
                l.listed.len()
            );
        }
        let (clip_from_world, camera) = (light.clip_from_world, light.camera);
        let listed = if l.points { lamps } else { Vec::new() };
        l.listed = listed;
        let (read, write) = (l.last, 1 - l.last);
        let valid = round.history(l.history_for == Some(t.serial));
        // (2: the motion beside the prepass's normals is not read, rt_history.wgsl)
        let normals = round.normal_mode(mesh_normals, ab_smooth_off());
        let tinted = l.points && lt.tinted;
        let traced = &point_lights[..point_lights.len().min(if l.points { traced_count(tuning) } else { 0 })];
        let changed = l
            .changes
            .update(traced, light.sky(), clip_from_world, camera, 1.0 / LIGHTS_HISTORY, valid);
        let (w, h) = (t.size.0 as f32, t.size.1 as f32);
        // (last frame's without its jitter, under this frame's: a still
        // view reads its own pixel, `history_projection`)
        let reproj = prev_clip_from_clip(
            clip_from_world,
            camera,
            glam::Vec2::ZERO,
            l.prev_unjittered,
            l.prev_camera,
            -light.jitter,
        );
        // (`AURORA_RT_AB`'s `height` and `new` taken out)
        let (old_place, no_rays) = ab_off();
        let u = LightsU {
            world_from_clip: clip_from_world.inverse().to_cols_array_2d(),
            prev_clip_from_world: history_projection(clip_from_world, light.unjittered, l.prev_unjittered).to_cols_array_2d(),
            prev_clip_from_clip: reproj.to_cols_array_2d(),
            camera: camera.extend(view_word(normals)).to_array(),
            prev_camera: l.prev_camera.extend(if tinted { 1.0 } else { 0.0 }).to_array(),
            screen: [w, h, 1.0 / w, 1.0 / h],
            mode: [
                l.listed.len() as f32,
                if self.posed_live { 1.0 } else { 0.0 },
                (l.frame % (1 << 20)) as f32,
                if valid { 1.0 } else { 0.0 },
            ],
            changed: changed.places,
            changes: [
                changed.count as f32,
                0.0,
                changed.flags()[2],
                f32::from(u8::from(self.glass.lamps_apart()) + 2 * u8::from(self.glass.more_apart()) + 4 * u8::from(ab_strands_off())),
            ],
            sets: [
                light.light_sets.forward[0],
                light.light_sets.forward[1],
                light.light_sets.forward[2],
                light.light_sets.mode[0] as f32,
            ],
            columns: light.light_sets.columns,
            rows: light.light_sets.rows,
            slices: light.light_sets.slices,
            tuning: {
                let uncovered = if valid && !no_rays { uncovered_rays(reproj) } else { 0 };
                [
                    tuning.lamp_softness.max(0.0),
                    sun_more_budget(t.size, LampQuality::of(tuning).sun_more),
                    LampQuality::of(tuning).reuse as f32,
                    // (16 more for the history's old place, `ab_off`; 32
                    // more for a moving surface's few frames, `ab_calm_off`;
                    // 64 more for a soft edge's white glass, `ab_edge_off`;
                    // 128 more for a moving soft shadow's still frames,
                    // `ab_trail_off`; 256 more for a moving shadow's history,
                    // `ab_follow_off`; 512 more for a body's own shadows,
                    // `ab_body_off`; 1024 more for a history brought to the rays,
                    // `ab_spread_off`)
                    uncovered as f32
                        + if old_place { 16.0 } else { 0.0 }
                        + if ab_calm_off() { 32.0 } else { 0.0 }
                        + if ab_edge_off() { 64.0 } else { 0.0 }
                        + if ab_trail_off() { 128.0 } else { 0.0 }
                        + if ab_follow_off() { 256.0 } else { 0.0 }
                        + if ab_body_off() { 512.0 } else { 0.0 }
                        + if ab_spread_off() { 1024.0 } else { 0.0 },
                ]
            },
            sun: self.sun.light,
            history: [history_cap(), self.sun.soft[0], self.sun.mode[2], f32::from(legacy_ao.min(2)) * 8.0],
        };
        put(device, queue, encoder, &l.buffer, bytemuck::bytes_of(&u), round);
        // this frame's half of the pixels that ask for further rays to the
        // sun, by its parity as the shader takes it from `mode.z`
        // (rt_lights.wgsl `sun_more_count`): the other half is last frame's
        let half = u64::from(SUN_ASK_SLOTS) * 4;
        encoder.clear_buffer(&l.sun_asks, u64::from(l.frame & 1) * half, Some(half));
        // the sun's further rays in a pass of their own, where that is the
        // faster (`SunMorePass`) and the view has a list for them
        if round.first() {
            l.own_pass = l.sun_pass.own(encoder, &l.sun_asks, l.sun_list.room);
        }
        let list = SunList::of(t.size, u.tuning[1]).filter(|_| l.own_pass);
        if let Some(list) = list.filter(|list| !l.sun_list.holds(*list)) {
            // a longer list: the counts go with it, the rest starts empty
            let grown = SunList {
                room: list.room.max(l.sun_list.room),
                pixels: list.pixels.max(l.sun_list.pixels),
            };
            let buffer = grown.buffer(device);
            encoder.copy_buffer_to_buffer(&l.sun_asks, 0, &buffer, 0, 2 * half);
            queue.write_buffer(&buffer, SunList::ROOM * 4, bytemuck::bytes_of(&grown.room));
            l.sun_asks = buffer;
            l.sun_list = grown;
        }
        encoder.clear_buffer(&l.sun_asks, SunList::COUNT * 4, Some(4));
        let timer = l.timer.as_ref().filter(|_| round.first());
        let uniform = wgpu::BindGroupEntry {
            binding: 0,
            resource: l.buffer.as_entire_binding(),
        };
        if layer_drawn && round.first() && !l.listed.is_empty() {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("rt translucent lamps"),
                layout: &l.layer_lamps_layout,
                entries: &[
                    uniform.clone(),
                    view(1, depth),
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.lamps.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::AccelerationStructure(tlas),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::AccelerationStructure(self.poser.traced().unwrap_or(tlas)),
                    },
                    view(27, &t.layer.surface),
                    wgpu::BindGroupEntry {
                        binding: 30,
                        resource: self.glass.counts.as_entire_binding(),
                    },
                    view(31, &t.layer.lamps),
                ],
            });
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt translucent lamps"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&l.layer_lamps);
            pass.set_bind_group(0, &group, &[]);
            pass.set_bind_group(1, &scene_group, &[]);
            pass.set_bind_group(2, &scene.textures, &[]);
            pass.dispatch_workgroups(t.layer.size.0.div_ceil(8), (2 * t.layer.size.1).div_ceil(8), 1);
        }
        if layer_drawn && round.first() {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("rt translucent direct light"),
                layout: &l.layer_layout,
                entries: &[
                    uniform.clone(),
                    view(1, depth),
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.lamps.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::AccelerationStructure(tlas),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::AccelerationStructure(self.poser.traced().unwrap_or(tlas)),
                    },
                    view(27, &t.layer.surface),
                    view(28, &t.layer.direct),
                    wgpu::BindGroupEntry {
                        binding: 30,
                        resource: self.glass.counts.as_entire_binding(),
                    },
                    view(32, &t.layer.lamps),
                ],
            });
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt translucent direct light"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&l.layer);
            pass.set_bind_group(0, &group, &[]);
            pass.set_bind_group(1, &scene_group, &[]);
            pass.set_bind_group(2, &scene.textures, &[]);
            pass.dispatch_workgroups(t.layer.size.0.div_ceil(8), (2 * t.layer.size.1).div_ceil(8), 1);
        }
        let trace_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt lights trace"),
            layout: &l.trace_layout,
            entries: &[
                uniform.clone(),
                view(1, depth),
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.lamps.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::AccelerationStructure(tlas),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    // without posed faces the scene's stands in, unread
                    resource: wgpu::BindingResource::AccelerationStructure(self.poser.traced().unwrap_or(tlas)),
                },
                view(12, motion),
                view(15, &lt.mid),
                wgpu::BindGroupEntry {
                    binding: 30,
                    resource: self.glass.counts.as_entire_binding(),
                },
            ],
        });
        let mut reuse_entries = vec![
            uniform.clone(),
            view(1, depth),
            wgpu::BindGroupEntry {
                binding: 2,
                resource: self.lamps.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::AccelerationStructure(tlas),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::AccelerationStructure(self.poser.traced().unwrap_or(tlas)),
            },
            view(7, &lt.share[read]),
            view(8, &lt.share[write]),
            view(10, &lt.sun),
            view(12, motion),
            view(13, &lt.guide[read]),
            view(14, &lt.guide[write]),
            view(16, &lt.mid),
            view(17, &lt.tint[read]),
            view(18, &lt.tint[write]),
            view(20, &lt.sun_glass),
            view(21, &lt.glass[read]),
            view(22, &lt.glass[write]),
            view(33, &lt.fast[read]),
            view(34, &lt.fast[write]),
            wgpu::BindGroupEntry {
                binding: 25,
                resource: l.sun_asks.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 30,
                resource: self.glass.counts.as_entire_binding(),
            },
        ];
        if let Some(note) = lt.note.as_ref().filter(|_| l.noted) {
            reuse_entries.push(view(29, note));
        }
        let reuse_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt lights reuse"),
            layout: &l.reuse_layout,
            entries: &reuse_entries,
        });
        let groups = (t.size.0.div_ceil(8), t.size.1.div_ceil(8));
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt lights trace"),
                timestamp_writes: timer.map(|timer| wgpu::ComputePassTimestampWrites {
                    query_set: &timer.queries,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: None,
                }),
            });
            // with no light listed the reuse reads no sample
            if !l.listed.is_empty() {
                pass.set_pipeline(&l.trace);
                pass.set_bind_group(0, &trace_group, &[]);
                pass.set_bind_group(1, &scene_group, &[]);
                pass.set_bind_group(2, &scene.textures, &[]);
                pass.dispatch_workgroups(groups.0, groups.1, 1);
            }
        }
        if round.first() {
            l.sun_pass.mark_begin(encoder);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt lights reuse"),
                timestamp_writes: timer.map(|timer| wgpu::ComputePassTimestampWrites {
                    query_set: &timer.queries,
                    beginning_of_pass_write_index: Some(1),
                    end_of_pass_write_index: None,
                }),
            });
            pass.set_bind_group(0, &reuse_group, &[]);
            pass.set_bind_group(1, &scene_group, &[]);
            pass.set_bind_group(2, &scene.textures, &[]);
            if list.is_some() {
                pass.set_pipeline(&l.ask);
            } else {
                pass.set_pipeline(&l.reuse);
            }
            pass.dispatch_workgroups(groups.0, groups.1, 1);
        }
        // (a pass each: what one writes in `sun_asks` the next one reads)
        if list.is_some() {
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("rt lights sun more"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&l.more);
                pass.set_bind_group(0, &reuse_group, &[]);
                pass.set_bind_group(1, &scene_group, &[]);
                pass.set_bind_group(2, &scene.textures, &[]);
                pass.dispatch_workgroups(l.sun_list.room / 64, 1, 1);
            }
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt lights reuse list"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&l.reuse_list);
            pass.set_bind_group(0, &reuse_group, &[]);
            pass.set_bind_group(1, &scene_group, &[]);
            pass.set_bind_group(2, &scene.textures, &[]);
            pass.dispatch_workgroups(groups.0, groups.1, 1);
        }
        if round.first() {
            l.sun_pass.mark_end(encoder, list.is_some());
        }
        l.denoise.passes = LampQuality::of(tuning).denoise as usize;
        let seen = DenoiseSeen::new(clip_from_world, camera, t.size);
        l.denoise.prepare(device, queue, encoder, t.size, &seen, tinted, None, round);
        let (denoised, denoised_tint) = {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt lights denoise"),
                timestamp_writes: timer.map(|timer| wgpu::ComputePassTimestampWrites {
                    query_set: &timer.queries,
                    beginning_of_pass_write_index: Some(2),
                    end_of_pass_write_index: None,
                }),
            });
            l.denoise.encode(
                device,
                &mut pass,
                t.size,
                &lt.share[write],
                &lt.guide[write],
                &lt.ping,
                None,
                Some((&lt.tint[write], &lt.tint_ping, tinted, &lt.sun)),
            )
        };
        let filter_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt lights filter"),
            layout: &l.filter_layout,
            entries: &[
                uniform,
                view(9, denoised),
                view(10, &lt.sun),
                view(11, &t.result),
                view(19, denoised_tint.unwrap_or(&lt.tint[write])),
                view(23, &lt.glass[write]),
                view(24, &t.glass),
                view(26, &lt.guide[write]),
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt lights filter"),
                timestamp_writes: timer.map(|timer| wgpu::ComputePassTimestampWrites {
                    query_set: &timer.queries,
                    beginning_of_pass_write_index: Some(3),
                    end_of_pass_write_index: Some(4),
                }),
            });
            pass.set_pipeline(&l.filter);
            pass.set_bind_group(0, &filter_group, &[]);
            pass.dispatch_workgroups(groups.0, groups.1, 1);
        }
        if let Some(timer) = l.timer.as_mut().filter(|_| round.first()) {
            timer.resolve(encoder);
        }
        l.last = write;
        l.history_for = Some(t.serial);
        l.prev_unjittered = light.unjittered;
        l.prev_camera = camera;
        l.frame = l.frame.wrapping_add(1);
    }
}

impl RtShadows {
    /// Before a photo's targets are made: keeps `scene_copy`, the view's
    /// last lit frame and its `depth` (of `t`'s size), for the hits of the photo's indirect
    /// light, with the view it was drawn with. The first call of a photo
    /// counts (its tiles and faces follow one another with no frame of the
    /// view between them); nothing is kept unless the indirect light was
    /// traced into `t` last frame, which is when that view is known.
    pub(crate) fn hold_screen(&mut self, t: &Targets, scene_copy: &wgpu::TextureView, depth: &wgpu::TextureView) {
        if let Some(g) = self.gi.as_mut()
            && g.screen.is_none()
            && g.history_for == Some(t.serial)
        {
            g.screen = Some(HeldScreen {
                view: scene_copy.clone(),
                depth: depth.clone(),
                clip_from_world: g.prev_clip_from_world,
                size: t.size,
            });
        }
    }

    /// The rounds of a photo's traced passes into `t`: one when none of
    /// them averages over frames (the sun's hard shadow alone).
    pub(crate) fn still_rounds(&self, t: &Targets) -> u32 {
        if t.lights.is_some() || t.gi.is_some() { STILL_ROUNDS } else { 1 }
    }

    /// A frame of the view that traces no indirect light: the screen kept
    /// for a photo is let go (one that traces it reads it first, when it
    /// starts afresh, and lets it go: `encode_gi`).
    pub(crate) fn release_screen(&mut self) {
        if let Some(g) = self.gi.as_mut() {
            g.screen = None;
        }
    }

    /// Whether the traced indirect light is on: the shading reads it this
    /// frame when the frame traces.
    pub(crate) fn lights_indirectly(&self) -> bool {
        self.gi.is_some()
    }

    /// Whether the traced indirect light's result holds, in its alpha, the
    /// share of the sky's ambient the probes let through (common.wgsl
    /// TRACED_SKY): with the indirect light, unless `AURORA_GI=0`.
    pub(crate) fn sees_the_sky(&self) -> bool {
        self.gi.as_ref().is_some_and(|g| g.probes.enabled())
    }

    /// The global illumination probes follow the settings
    /// (`RtTuning::probes`).
    pub(crate) fn want_probes(&mut self, on: bool) {
        if let Some(g) = self.gi.as_mut() {
            g.probes.set_wanted(on);
        }
    }

    /// The traced indirect light follows the ray tracing quality: the
    /// probes updated a frame and the reuse's neighbours (its grid,
    /// `RtTuning::gi_step`, is the targets').
    pub(crate) fn tune_gi(&mut self, tuning: crate::RtTuning) {
        if let Some(g) = self.gi.as_mut() {
            g.probes.set_updates(tuning.gi_probe_updates);
            g.neighbours = gi_neighbours(tuning.gi_neighbours);
        }
    }

    /// Traces this frame's indirect light into the targets' GI result,
    /// after the shadows' pass built this frame's levels and before the
    /// scene is lit; the view's hits read `scene_copy`, last frame's.
    /// `intensity` scales it as it scales GTAO's (Indirect light intensity).
    /// `point_lights` are the frame's, as the shading takes them: where one
    /// changed, the history lets go (rt_light_changes.rs).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode_gi(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        t: &Targets,
        light: &TraceLight,
        point_lights: &[crate::types::PointLight],
        intensity: f32,
        receivers: GiReceivers<'_>,
        scene_copy: &wgpu::TextureView,
        scene: &crate::packet::SceneGpu,
        round: Round,
        points: [Option<glam::Vec3>; POINTS],
    ) {
        let scene_group = self.scene_group(device, scene);
        let lamps_shadowed = self.traces_lights();
        let receiver_depth = receivers.depth;
        let opaque_depth = receivers.opaque_depth;
        let motion = receivers.motion.unwrap_or(receivers.black);
        let (Some(g), Some(tlas), Some(gt)) = (self.gi.as_mut(), self.tlas.as_ref(), t.gi.as_ref()) else {
            return;
        };
        if let Some(timer) = g.timer.as_mut().filter(|_| round.first())
            && let Some((ms, frames)) = timer.harvest()
        {
            // (the sums first, as the lines before the split: the tools
            // that read them keep their columns)
            log::info!(
                "rt gi: trace and reuse {:.3} ms, denoise {:.3} ms, filter {:.3} ms (GPU, mean of {frames} frames, {}x{} rays; trace {:.3}, reuse {:.3}, sky {:.3}, shares {:.3}, upsample {:.3}){}",
                ms[0] + ms[1],
                ms[2],
                ms[3] + ms[4] + ms[5],
                gt.half.0,
                gt.half.1,
                ms[0],
                ms[1],
                ms[3],
                ms[4],
                ms[5],
                g.diag.label(),
            );
        }
        if let Some(counts) = g.counts.as_mut().filter(|_| round.first())
            && let Some(text) = counts.harvest()
        {
            log::info!("{text}");
        }
        let (read, write) = (g.last, 1 - g.last);
        let valid = round.history(g.history_for == Some(t.serial));
        let (w, h) = (t.size.0 as f32, t.size.1 as f32);
        if round.still() {
            // (a photo's rounds are no frames of the view: the next one's
            // length is counted from itself)
            g.traced_at = None;
        } else {
            let now = std::time::Instant::now();
            if let Some(before) = g.traced_at.replace(now) {
                // a pause (a window left aside) is not a frame's length
                let seconds = now.duration_since(before).as_secs_f32().min(0.1);
                g.frame_seconds += (seconds - g.frame_seconds) * 0.05;
            }
        }
        // The image a hit the view sees is read from, and the view it was
        // drawn with: `scene_copy`, last frame's. A frame with no history
        // has new targets, whose image holds nothing yet: a photo, and the
        // view's first frame after one, read the view's last frame, kept
        // for them (`hold_screen`), or shade every hit where it is.
        let (screen, screen_depth, screen_clip, screen_size) = match (&g.screen, round.still() || !valid) {
            (Some(s), true) => (&s.view, Some(&s.depth), s.clip_from_world, Some(s.size)),
            (None, true) => (scene_copy, None, g.prev_clip_from_world, None),
            (_, false) => (scene_copy, None, g.prev_clip_from_world, Some(t.size)),
        };
        let history_frames = gi_history_frames(g.frame_seconds);
        let changed = g.changes.update(
            point_lights,
            light.sky(),
            light.clip_from_world,
            light.camera,
            1.0 / history_frames,
            valid,
        );
        let mut fibers = [[0.0; 4]; FIBER_SLOTS];
        if self.fibers.len() == FIBER_SLOTS {
            fibers.copy_from_slice(&self.fibers);
        }
        let u = GiU {
            clip_from_world: light.clip_from_world.to_cols_array_2d(),
            world_from_clip: light.clip_from_world.inverse().to_cols_array_2d(),
            prev_clip_from_world: g.prev_clip_from_world.to_cols_array_2d(),
            // (2: the prepass's motion is not read, rt_history.wgsl)
            camera: light
                .camera
                .extend(view_word(round.normal_mode(receivers.motion.is_some(), ab_smooth_off())))
                .to_array(),
            prev_camera: g.prev_camera.extend(1.0).to_array(),
            lit: light.lit(),
            screen: [w, h, 1.0 / w, 1.0 / h],
            half: [
                gt.half.0 as f32,
                gt.half.1 as f32,
                intensity,
                if history_cap() > 0.0 {
                    history_frames.min(history_cap())
                } else {
                    history_frames
                },
            ],
            mode: [
                GI_REACH,
                match (self.posed_live, self.posed_placed) {
                    (false, _) => 0.0,
                    (true, false) => 1.0,
                    (true, true) => 2.0,
                },
                (g.frame % (1 << 20)) as f32,
                if valid { 1.0 } else { 0.0 },
            ],
            changed: changed.places,
            changes: {
                let [count, everywhere, frames, _] = changed.flags();
                [count, everywhere, frames, self.movers.1 as f32]
            },
            lamps: [
                self.lamps_count as f32,
                if lamps_shadowed { 1.0 } else { 0.0 },
                if self.lamps_moved { 1.0 } else { 0.0 },
                if receivers.layer.is_some() { 1.0 } else { 0.0 },
            ],
            scene_clip_from_world: screen_clip.to_cols_array_2d(),
            scene_world_from_clip: screen_clip.inverse().to_cols_array_2d(),
            scene: match screen_size {
                Some((w, h)) => [w as f32, h as f32, 1.0, if screen_depth.is_some() { 1.0 } else { 0.0 }],
                None => [1.0, 1.0, 0.0, 0.0],
            },
            points: points.map(|p| p.map_or([0.0; 4], |p| p.extend(1.0).to_array())),
            grid: [gt.step as f32, 1.0 / gt.step as f32, g.neighbours as f32, g.diag.variant() as f32],
            prev_clip_from_clip: prev_clip_from_clip(
                light.clip_from_world,
                light.camera,
                light.jitter,
                g.prev_clip_from_world,
                g.prev_camera,
                g.prev_jitter,
            )
            .to_cols_array_2d(),
            // z: the parts this frame runs with (`gi_parts`), w: 1 for the
            // history's old place (`ab_off`)
            jitter_back: jitter_pixels(g.prev_jitter - light.jitter, (w, h))
                .extend(gi_parts() as f32)
                .extend(if ab_off().0 { 1.0 } else { 0.0 })
                .to_array(),
            fibers,
            movers: self.movers.0,
            prev_eye_from_clip: clip_from_eye(g.prev_clip_from_world, g.prev_camera, g.prev_jitter, glam::DVec3::ZERO)
                .inverse()
                .as_mat4()
                .to_cols_array_2d(),
        };
        put(device, queue, encoder, &g.buffer, bytemuck::bytes_of(&u), round);
        // the probes first: the hits of this frame's rays read their light
        g.probes.encode(
            device,
            queue,
            encoder,
            &crate::rt_gi_probes::ProbeFrame {
                camera: light.camera,
                lit: light.lit(),
                lamps: self.lamps_count,
                lamps_shadowed,
                reach: GI_REACH,
                scene_tlas: tlas,
                posed_tlas: self.poser.traced().filter(|_| self.posed_live),
                lights: &self.lamps,
                snow_memory: light.snow_memory,
                snowing: crate::rt_hit_light::snowing(&light.snow),
                scene_group: &scene_group,
                textures: &scene.textures,
                movers: if gi_parts() & PART_WAKE != 0 {
                    &self.movers.0[..self.movers.1 * crate::rt_movers::MOVER_VECTORS]
                } else {
                    &[]
                },
                counts: g.counts.as_ref().map(|c| &c.buffer),
            },
            round,
        );
        let timer = g.timer.as_ref().filter(|_| round.first());
        let levels = [
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::AccelerationStructure(tlas),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                // without posed faces the scene's stands in, unread
                resource: wgpu::BindingResource::AccelerationStructure(self.poser.traced().unwrap_or(tlas)),
            },
        ];
        // (binding 24: the counters of AURORA_RT_GI_DIAG=count)
        let counters = g.counts.as_ref().map(|c| wgpu::BindGroupEntry {
            binding: 24,
            resource: c.buffer.as_entire_binding(),
        });
        let trace_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt gi trace"),
            layout: &g.trace_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: g.buffer.as_entire_binding(),
                },
                view(1, receiver_depth),
                view(3, &gt.guide[read]),
                levels[0].clone(),
                levels[1].clone(),
                view(8, screen),
                view(21, screen_depth.unwrap_or(opaque_depth)),
                view(25, receivers.layer.unwrap_or(receivers.black)),
                view(30, light.snow_memory),
                view(12, motion),
                view(14, &gt.pick_hit[read]),
                view(15, &gt.pick_light[read]),
                view(16, &gt.pick_hit[write]),
                view(17, &gt.pick_light[write]),
                wgpu::BindGroupEntry {
                    binding: 20,
                    resource: self.lamps.as_entire_binding(),
                },
            ]
            .into_iter()
            .chain(counters.clone())
            .collect::<Vec<_>>(),
        });
        let reuse_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt gi reuse"),
            layout: &g.reuse_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: g.buffer.as_entire_binding(),
                },
                view(1, receiver_depth),
                view(2, &gt.color[read]),
                view(3, &gt.guide[read]),
                levels[0].clone(),
                levels[1].clone(),
                view(6, &gt.color[write]),
                view(7, &gt.guide[write]),
                view(12, motion),
                view(13, &gt.fed),
                view(18, &gt.pick_hit[write]),
                view(19, &gt.pick_light[write]),
                view(25, receivers.layer.unwrap_or(receivers.black)),
                wgpu::BindGroupEntry {
                    binding: 20,
                    resource: self.lamps.as_entire_binding(),
                },
                view(31, &gt.fast[read]),
                view(32, &gt.fast[write]),
            ],
        });
        // the trace, then the reuse, each its own pass so that the profile
        // times each (timestamps 0 and 1)
        let trace = g.snow_trace.pick(&g.trace, crate::rt_hit_light::snowing(&light.snow));
        for (step, pipeline, group) in [(0, trace, &trace_group), (1, &g.reuse, &reuse_group)] {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some(if step == 0 { "rt gi trace" } else { "rt gi reuse" }),
                timestamp_writes: timer.map(|timer| wgpu::ComputePassTimestampWrites {
                    query_set: &timer.queries,
                    beginning_of_pass_write_index: Some(step),
                    end_of_pass_write_index: None,
                }),
            });
            let groups = (gt.half.0.div_ceil(8), gt.half.1.div_ceil(8));
            pass.set_bind_group(1, &scene_group, &[]);
            pass.set_bind_group(2, &scene.textures, &[]);
            pass.set_bind_group(crate::gi::SAMPLE_GROUP, &g.probes.volume.sample_group, &[]);
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(groups.0, groups.1, 1);
        }
        let seen = DenoiseSeen::new(light.clip_from_world, light.camera, gt.half);
        g.denoise
            .prepare(device, queue, encoder, gt.half, &seen, false, Some(g.frame), round);
        let denoised = {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt gi denoise"),
                timestamp_writes: timer.map(|timer| wgpu::ComputePassTimestampWrites {
                    query_set: &timer.queries,
                    beginning_of_pass_write_index: Some(2),
                    end_of_pass_write_index: None,
                }),
            });
            g.denoise
                .encode(
                    device,
                    &mut pass,
                    gt.half,
                    &gt.color[write],
                    &gt.guide[write],
                    &gt.ping,
                    Some(&gt.fed),
                    None,
                )
                .0
        };
        // (its tiles, which the sky pass marks, are made here)
        g.shares.prepare(device, queue, encoder, gt.half, &seen, false, None, round);
        let sky_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt gi sky"),
            layout: &g.sky_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: g.buffer.as_entire_binding(),
                },
                view(1, receiver_depth),
                view(3, &gt.guide[read]),
                levels[0].clone(),
                levels[1].clone(),
                view(9, denoised),
                view(10, &gt.guide[write]),
                view(12, motion),
                view(18, &gt.pick_hit[write]),
                view(21, &gt.sky[0]),
                view(23, &gt.points),
                view(25, receivers.layer.unwrap_or(receivers.black)),
                view(26, &gt.shading_sky),
                view(27, &gt.sky_kept[read]),
                view(28, &gt.sky_kept[write]),
            ]
            .into_iter()
            .chain(g.shares.tiles.as_ref().map(|tiles| wgpu::BindGroupEntry {
                binding: 29,
                resource: tiles.as_entire_binding(),
            }))
            .chain(counters.clone())
            .collect::<Vec<_>>(),
        });
        // the sky at half resolution first (timestamp 3), its shares pooled
        // (4), then the light and they upsampled (5, ending at 6)
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt gi sky"),
                timestamp_writes: timer.map(|timer| wgpu::ComputePassTimestampWrites {
                    query_set: &timer.queries,
                    beginning_of_pass_write_index: Some(3),
                    end_of_pass_write_index: None,
                }),
            });
            pass.set_pipeline(&g.sky);
            pass.set_bind_group(0, &sky_group, &[]);
            pass.set_bind_group(1, &scene_group, &[]);
            pass.set_bind_group(2, &scene.textures, &[]);
            pass.set_bind_group(3, &g.probes.volume.sample_group, &[]);
            pass.dispatch_workgroups(gt.half.0.div_ceil(8), gt.half.1.div_ceil(8), 1);
        }
        let shares = {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt gi shares"),
                timestamp_writes: timer.map(|timer| wgpu::ComputePassTimestampWrites {
                    query_set: &timer.queries,
                    beginning_of_pass_write_index: Some(4),
                    end_of_pass_write_index: None,
                }),
            });
            g.shares
                .encode(device, &mut pass, gt.half, &gt.sky[0], &gt.guide[write], &gt.sky, None, None)
                .0
        };
        // the light of the places this frame's impostor pictures are of
        // (counted with the shares), on the frames that take one
        if points[2..].iter().any(Option::is_some) {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("rt gi pictures"),
                layout: &g.pictures_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: g.buffer.as_entire_binding(),
                    },
                    view(1, receiver_depth),
                    levels[0].clone(),
                    levels[1].clone(),
                    view(9, denoised),
                    view(10, &gt.guide[write]),
                    wgpu::BindGroupEntry {
                        binding: 20,
                        resource: self.lamps.as_entire_binding(),
                    },
                    view(22, shares),
                    view(23, &gt.points),
                    view(25, receivers.layer.unwrap_or(receivers.black)),
                ]
                .into_iter()
                .chain(counters)
                .collect::<Vec<_>>(),
            });
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt gi pictures"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&g.pictures);
            pass.set_bind_group(0, &group, &[]);
            pass.set_bind_group(1, &scene_group, &[]);
            pass.set_bind_group(2, &scene.textures, &[]);
            pass.set_bind_group(3, &g.probes.volume.sample_group, &[]);
            pass.dispatch_workgroups(crate::types::IMPOSTOR_CAPTURES as u32, 1, 1);
        }
        let filter_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt gi filter"),
            layout: &g.filter_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: g.buffer.as_entire_binding(),
                },
                view(1, receiver_depth),
                view(9, denoised),
                view(10, &gt.guide[write]),
                view(11, &gt.result),
                view(12, motion),
                view(22, shares),
                view(24, &gt.open),
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt gi filter"),
                timestamp_writes: timer.map(|timer| wgpu::ComputePassTimestampWrites {
                    query_set: &timer.queries,
                    beginning_of_pass_write_index: Some(5),
                    end_of_pass_write_index: Some(6),
                }),
            });
            pass.set_pipeline(&g.filter);
            pass.set_bind_group(0, &filter_group, &[]);
            pass.dispatch_workgroups(t.size.0.div_ceil(8), t.size.1.div_ceil(8), 1);
        }
        if let Some(timer) = g.timer.as_mut().filter(|_| round.first()) {
            timer.resolve(encoder);
        }
        if let Some(counts) = g.counts.as_mut().filter(|_| round.first()) {
            counts.finish(encoder);
        }
        if round == Round::Live {
            g.screen = None;
        }
        g.last = write;
        g.history_for = Some(t.serial);
        g.prev_clip_from_world = light.clip_from_world;
        g.prev_camera = light.camera;
        g.prev_jitter = light.jitter;
        g.frame = g.frame.wrapping_add(1);
    }
}

impl RtShadows {
    /// `AURORA_RT_NOISE=1`: measures the speckle of what this frame's traced
    /// passes left for the shading (rt_noise.rs), after them.
    pub(crate) fn encode_noise(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        t: &Targets,
        black: &wgpu::TextureView,
    ) {
        let (Some(meter), Some(l), Some(lt)) = (self.noise.as_mut(), self.lights.as_ref(), t.lights.as_ref()) else {
            return;
        };
        // (the reuse's notes, for the counts of why a history is short)
        let Some(note) = t.lights_note() else {
            return;
        };
        let gi = match (self.gi.as_ref(), t.gi.as_ref()) {
            (Some(g), Some(gt)) => Some((&gt.result, &gt.color[g.last], &gt.sky_kept[g.last], gt.step)),
            _ => None,
        };
        meter.encode(
            device,
            queue,
            encoder,
            t.size,
            crate::rt_noise::NoiseViews {
                mask: &t.result,
                share: &lt.share[l.last],
                guide: &lt.guide[l.last],
                gi,
                black,
                note,
            },
        );
    }

    /// Whether the traced reflections can take SSR's place this frame:
    /// they are on and the frame traced.
    /// Which of `ReflectTargets::sharp` the last traced frame wrote: the
    /// one the view's composite reads (ssr.wgsl `fs_ssr_rt`).
    pub(crate) fn mirror_written(&self) -> usize {
        self.reflect.as_ref().map_or(0, |r| r.last)
    }

    /// The things that moved near the view this frame ([`Faces::movers`]).
    pub(crate) fn movers(&self) -> ([[f32; 4]; MOVER_ROWS], usize) {
        self.movers
    }

    pub(crate) fn reflects(&self) -> bool {
        self.reflect.is_some() && self.tlas.is_some()
    }

    /// Traces the reflections of the glossy pixels of `gbuf` into the
    /// targets' reflection images, after the shadows' pass built this
    /// frame's levels; the view's hits read `scene_copy`. `still`: a photo's
    /// frame, traced once with no history.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode_reflections(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        t: &Targets,
        light: &TraceLight,
        depth: &wgpu::TextureView,
        gbuf: &wgpu::TextureView,
        normals: Option<&wgpu::TextureView>,
        black: &wgpu::TextureView,
        scene_copy: &wgpu::TextureView,
        scene: &crate::packet::SceneGpu,
        probes: &crate::probes::Probes,
        still: bool,
    ) {
        let scene_group = self.scene_group(device, scene);
        let lamps_shadowed = self.traces_lights();
        let (Some(r), Some(tlas), Some(rt)) = (self.reflect.as_mut(), self.tlas.as_ref(), t.reflect.as_ref()) else {
            return;
        };
        // the probes' sight of the sky and their light at the hits
        // (rt_reflect.wgsl `hit_color`)
        let gi_group = match self.gi.as_ref() {
            Some(g) => &g.probes.volume.sample_group,
            None => &r.empty_gi,
        };
        if let Some(timer) = &mut r.timer
            && let Some((ms, frames)) = timer.harvest()
        {
            log::info!(
                "rt reflections: trace {:.3} ms, glossy trace {:.3} ms, denoise {:.3} ms, filter {:.3} ms (GPU, mean of {frames} frames, {}x{} glossy rays)",
                ms[0],
                ms[1],
                ms[2],
                ms[3],
                rt.half.0,
                rt.half.1
            );
        }
        let (read, write) = (r.last, 1 - r.last);
        let valid = !still && r.history_for == Some(t.serial);
        if still {
            // (a photo is no frame of the view: the next one's length is
            // counted from itself)
            r.traced_at = None;
        } else {
            let now = std::time::Instant::now();
            if let Some(before) = r.traced_at.replace(now) {
                // a pause (a window left aside) is not a frame's length
                let seconds = now.duration_since(before).as_secs_f32().min(0.1);
                r.frame_seconds += (seconds - r.frame_seconds) * 0.05;
            }
        }
        let rays = match (valid, still) {
            (true, _) => 1,
            (false, false) => GLOSS_FIRST_RAYS,
            (false, true) => GLOSS_STILL_RAYS,
        };
        let (w, h) = (t.size.0 as f32, t.size.1 as f32);
        let reproj = prev_clip_from_clip(
            light.clip_from_world,
            light.camera,
            glam::Vec2::ZERO,
            r.prev_clip_from_world,
            r.prev_camera,
            glam::Vec2::ZERO,
        );
        let u = ReflectU {
            clip_from_world: light.clip_from_world.to_cols_array_2d(),
            world_from_clip: light.clip_from_world.inverse().to_cols_array_2d(),
            camera: light.camera.extend(view_word(if normals.is_some() { 1.0 } else { 0.0 })).to_array(),
            lit: light.lit(),
            screen: [w, h, 1.0 / w, 1.0 / h],
            mode: [
                REACH,
                if self.posed_live { 1.0 } else { 0.0 },
                self.lamps_count as f32,
                if lamps_shadowed { 1.0 } else { 0.0 },
            ],
            prev_clip_from_world: r.prev_clip_from_world.to_cols_array_2d(),
            prev_clip_from_clip: reproj.to_cols_array_2d(),
            still_clip_from_clip: prev_clip_from_clip(
                light.clip_from_world,
                light.camera,
                light.jitter,
                r.prev_clip_from_world,
                r.prev_camera,
                r.prev_jitter,
            )
            .to_cols_array_2d(),
            // (`AURORA_RT_AB`'s `height` taken out)
            ab: [
                if ab_off().0 { 1.0 } else { 0.0 },
                if ab_steady_off() { 1.0 } else { 0.0 },
                if rt.told && !ab_guide_off() { 1.0 } else { 0.0 },
                if ab_settle_off() { 0.0 } else { 1.0 },
            ],
            prev_camera: r.prev_camera.extend(if reflect_own() { 0.0 } else { 1.0 }).to_array(),
            half: [
                rt.half.0 as f32,
                rt.half.1 as f32,
                (r.frame % (1 << 20)) as f32,
                gi_history_frames(r.frame_seconds),
            ],
            gloss: [
                if valid { 1.0 } else { 0.0 },
                rays as f32,
                if light.pbr_occlusion { 1.0 } else { 0.0 },
                // (applied after the shader's own floor: `half.w` alone
                // would not hold it, rt_reflect.wgsl)
                history_cap(),
            ],
            changed: [[0.0; 4]; crate::rt_light_changes::MAX_CHANGES],
            changes: [0.0; 4],
            indirect: [
                light.indirect_strength,
                if valid && !ab_fill_off() {
                    gloss_fill_rays(reproj) as f32
                } else {
                    0.0
                },
                if valid && !ab_image_off() { 1.0 } else { 0.0 },
                if gi_parts() & PART_WAKE != 0 { self.movers.1 as f32 } else { 0.0 },
            ],
            prev_clip_from_eye: clip_from_eye(
                r.prev_clip_from_world,
                r.prev_camera,
                glam::Vec2::ZERO,
                light.camera.as_dvec3() - r.prev_camera.as_dvec3(),
            )
            .as_mat4()
            .to_cols_array_2d(),
            moved: (r.prev_camera.as_dvec3() - light.camera.as_dvec3())
                .as_vec3()
                .extend(0.0)
                .to_array(),
            movers: self.movers.0,
        };
        queue.write_buffer(&r.buffer, 0, bytemuck::bytes_of(&u));
        let params = wgpu::BindGroupEntry {
            binding: 0,
            resource: r.buffer.as_entire_binding(),
        };
        let levels = [
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::AccelerationStructure(tlas),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                // without posed faces the scene's stands in, unread
                resource: wgpu::BindingResource::AccelerationStructure(self.poser.traced().unwrap_or(tlas)),
            },
        ];
        let lamps = wgpu::BindGroupEntry {
            binding: 7,
            resource: self.lamps.as_entire_binding(),
        };
        let motion = normals.unwrap_or(black);
        let probe_entries = [
            wgpu::BindGroupEntry {
                binding: 21,
                resource: probes.buffer.as_entire_binding(),
            },
            view(22, &probes.array_view),
            wgpu::BindGroupEntry {
                binding: 23,
                resource: wgpu::BindingResource::Sampler(&probes.sampler),
            },
            view(24, &probes.irradiance_view),
        ];
        let [probe_set, probe_cubes, probe_sampler, probe_irradiance] = &probe_entries;
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt reflections"),
            layout: &r.layout,
            entries: &[
                params.clone(),
                view(1, depth),
                view(2, gbuf),
                view(3, scene_copy),
                levels[0].clone(),
                levels[1].clone(),
                view(6, &rt.sharp[write]),
                lamps.clone(),
                view(8, motion),
                view(9, &rt.base),
                probe_set.clone(),
                probe_cubes.clone(),
                probe_sampler.clone(),
                probe_irradiance.clone(),
                view(25, light.snow_memory),
                view(26, &rt.sharp[read]),
                view(27, &rt.hit),
            ],
        });
        let gloss_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt reflections glossy"),
            layout: &r.gloss_layout,
            entries: &[
                params.clone(),
                view(1, depth),
                view(2, gbuf),
                view(3, scene_copy),
                levels[0].clone(),
                levels[1].clone(),
                lamps,
                view(8, motion),
                view(10, &rt.color[read]),
                view(11, &rt.guide[read]),
                view(12, &rt.color[write]),
                view(13, &rt.guide[write]),
                view(14, &rt.fed),
                view(15, &rt.cover[read]),
                view(16, &rt.cover[write]),
                probe_set.clone(),
                probe_cubes.clone(),
                probe_sampler.clone(),
                probe_irradiance.clone(),
                view(25, light.snow_memory),
                view(28, &rt.reach[read]),
                view(29, &rt.reach[write]),
                view(31, &rt.fast[read]),
                view(32, &rt.fast[write]),
            ],
        });
        let timer = r.timer.as_ref();
        let snowing = crate::rt_hit_light::snowing(&light.snow);
        {
            // the mirror rays then the glossy ones: the timestamp between
            // the two is the second pass's first
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt reflections"),
                timestamp_writes: timer.map(|timer| wgpu::ComputePassTimestampWrites {
                    query_set: &timer.queries,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: None,
                }),
            });
            pass.set_pipeline(r.snow.pick(&r.pipeline, snowing));
            pass.set_bind_group(0, &group, &[]);
            pass.set_bind_group(1, &scene_group, &[]);
            pass.set_bind_group(2, &scene.textures, &[]);
            pass.set_bind_group(3, gi_group, &[]);
            pass.dispatch_workgroups(t.size.0.div_ceil(8), t.size.1.div_ceil(8), 1);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt reflections glossy"),
                timestamp_writes: timer.map(|timer| wgpu::ComputePassTimestampWrites {
                    query_set: &timer.queries,
                    beginning_of_pass_write_index: Some(1),
                    end_of_pass_write_index: None,
                }),
            });
            pass.set_pipeline(r.snow_gloss.pick(&r.gloss, snowing));
            pass.set_bind_group(0, &gloss_group, &[]);
            pass.set_bind_group(1, &scene_group, &[]);
            pass.set_bind_group(2, &scene.textures, &[]);
            pass.set_bind_group(3, gi_group, &[]);
            pass.dispatch_workgroups(rt.half.0.div_ceil(8), rt.half.1.div_ceil(8), 1);
        }
        let seen = DenoiseSeen::new(light.clip_from_world, light.camera, rt.half);
        r.denoise
            .prepare(device, queue, encoder, rt.half, &seen, false, Some(r.frame), Round::Live);
        let denoised = {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt reflections denoise"),
                timestamp_writes: timer.map(|timer| wgpu::ComputePassTimestampWrites {
                    query_set: &timer.queries,
                    beginning_of_pass_write_index: Some(2),
                    end_of_pass_write_index: None,
                }),
            });
            r.denoise
                .encode(
                    device,
                    &mut pass,
                    rt.half,
                    &rt.color[write],
                    &rt.guide[write],
                    &rt.ping,
                    Some(&rt.fed),
                    None,
                )
                .0
        };
        let filter_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt reflections filter"),
            layout: &r.filter_layout,
            entries: &[
                params,
                view(1, depth),
                view(2, gbuf),
                view(8, motion),
                view(17, denoised),
                view(18, &rt.guide[write]),
                view(19, &rt.cover[write]),
                view(20, &rt.gloss),
                view(27, &rt.hit),
                view(30, &rt.reach[write]),
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rt reflections filter"),
                timestamp_writes: timer.map(|timer| wgpu::ComputePassTimestampWrites {
                    query_set: &timer.queries,
                    beginning_of_pass_write_index: Some(3),
                    end_of_pass_write_index: Some(4),
                }),
            });
            pass.set_pipeline(&r.filter);
            pass.set_bind_group(0, &filter_group, &[]);
            pass.dispatch_workgroups(t.size.0.div_ceil(8), t.size.1.div_ceil(8), 1);
        }
        if let Some(timer) = &mut r.timer {
            timer.resolve(encoder);
        }
        r.last = write;
        r.history_for = Some(t.serial);
        r.prev_clip_from_world = light.clip_from_world;
        r.prev_camera = light.camera;
        r.prev_jitter = light.jitter;
        r.frame = r.frame.wrapping_add(1);
    }
}

impl RtShadows {
    /// The texture animations' time of this frame (renderer.rs `anim_now`
    /// zw, the shading's): the rays read an animated face's texture at the
    /// frame the eye sees (rt_common.wgsl `diffuse_uv`). (The words after
    /// them are `encode`'s.)
    pub fn write_texture_clock(&self, queue: &wgpu::Queue, clock: [u32; 2]) {
        queue.write_buffer(&self.tex_clock, 0, bytemuck::cast_slice(&clock));
    }

    /// The scene's tables for the ray-traced passes (rt_common.wgsl group
    /// 1), each bound up to the device's limit.
    fn scene_group(&mut self, device: &wgpu::Device, scene: &crate::packet::SceneGpu) -> wgpu::BindGroup {
        let max = device.limits().max_storage_buffer_binding_size;
        let buffers = [
            &scene.records,
            &scene.palettes,
            &scene.skin_binds,
            &scene.vertices,
            &scene.skin,
            &scene.indices,
            &scene.faces,
            &self.poser.records,
            &self.merged_records,
            &self.tex_clock,
            &scene.prev_palettes,
        ];
        if !self.warned && buffers.iter().any(|b| b.size() > max) {
            log::warn!("ray tracing: a scene buffer is larger than the device binds; what lies past it is not traced right");
            self.warned = true;
        }
        let entries: Vec<wgpu::BindGroupEntry<'_>> = buffers
            .iter()
            .enumerate()
            .map(|(binding, b)| wgpu::BindGroupEntry {
                binding: binding as u32,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: b,
                    offset: 0,
                    size: wgpu::BufferSize::new(b.size().min(max)),
                }),
            })
            .collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rt scene"),
            layout: &self.scene_layout,
            entries: &entries,
        })
    }
}

/// Whether a top level of `slots` suits `wanted` instances (a power of
/// two): large enough, and less than four times too large. wgpu walks every
/// slot of a level at each build and sizes the build by them: the level
/// built each frame, left at the 65,536 slots of an arrival (when a
/// region's faces all count as moving for a few frames), cost over a
/// millisecond a frame on the render thread and one more on the GPU for
/// the rest of the session.
fn fits(slots: usize, wanted: usize) -> bool {
    slots >= wanted && slots < 4 * wanted
}

/// The transform of a top level's instance whose level is in world space.
const IDENTITY: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// A column-major model matrix as the top level's 3×4 row-major transform.
fn row_major(m: &[[f32; 4]; 4]) -> [f32; 12] {
    std::array::from_fn(|i| m[i % 4][i / 4])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where rt_history.wgsl `prev_pixel` puts a world point on last frame's
    /// screen, in pixels, through `projection`.
    fn history_place(projection: glam::Mat4, world: glam::Vec3, size: glam::Vec2) -> glam::Vec2 {
        let c = projection * world.extend(1.0);
        let ndc = c.truncate() / c.w;
        glam::Vec2::new(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * size
    }

    /// A projection under an anti-aliasing jitter of `pixels` (y down).
    fn jittered_by(projection: glam::Mat4, pixels: glam::Vec2, size: glam::Vec2) -> glam::Mat4 {
        let mut jitter = glam::Mat4::IDENTITY;
        jitter.w_axis.x = 2.0 * pixels.x / size.x;
        jitter.w_axis.y = -2.0 * pixels.y / size.y;
        jitter * projection
    }

    #[test]
    fn a_still_view_reads_its_own_pixel_of_the_history_whatever_the_jitter() {
        let size = glam::Vec2::new(1600.0, 1000.0);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1);
        let view = glam::camera::rh::view::look_at_mat4(
            glam::Vec3::new(80.0, 100.0, 24.0),
            glam::Vec3::new(92.0, 106.0, 21.0),
            glam::Vec3::Z,
        );
        let unjittered = proj * view;
        let jitters = [(0.0, 0.0), (0.25, -0.17), (-0.5, 0.33), (0.37, 0.44)].map(|(x, y)| glam::Vec2::new(x, y));
        let pixel = glam::Vec2::new(701.5, 466.5);
        for now in jitters {
            let jittered = jittered_by(unjittered, now, size);
            // the surface the pixel's centre shows this frame, as rt_view.wgsl
            // `unproject` finds it
            let ndc = glam::Vec2::new(pixel.x / size.x * 2.0 - 1.0, 1.0 - pixel.y / size.y * 2.0);
            let w = jittered.inverse() * glam::Vec4::new(ndc.x, ndc.y, 0.004, 1.0);
            let world = w.truncate() / w.w;
            let at = history_place(history_projection(jittered, unjittered, unjittered), world, size);
            assert!((at - pixel).length() < 0.01, "jitter {now}: {at}");
            // through last frame's jittered projection it was one jitter's
            // difference away
            for before in jitters {
                let old = history_place(jittered_by(unjittered, before, size), world, size);
                assert!((old - pixel - (before - now)).length() < 0.01, "jitters {before} then {now}: {old}");
            }
        }
    }

    #[test]
    fn a_moving_view_reads_the_history_where_the_camera_alone_moved_the_surface() {
        let size = glam::Vec2::new(1600.0, 1000.0);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1);
        let eye = glam::Vec3::new(80.0, 100.0, 24.0);
        let look = |at: glam::Vec3| proj * glam::camera::rh::view::look_at_mat4(eye, at, glam::Vec3::Z);
        // a turn of the view between two frames
        let (before, now) = (look(glam::Vec3::new(92.0, 106.0, 21.0)), look(glam::Vec3::new(92.0, 106.3, 21.0)));
        let world = glam::Vec3::new(90.0, 105.0, 21.5);
        let moved = history_place(before, world, size) - history_place(now, world, size);
        assert!(moved.length() > 2.0, "the turn moves the point by pixels: {moved}");
        for jitter in [(0.0, 0.0), (0.25, -0.17), (-0.5, 0.33)].map(|(x, y)| glam::Vec2::new(x, y)) {
            let jittered = jittered_by(now, jitter, size);
            // where the point is drawn this frame, and where its history is
            let drawn = history_place(jittered, world, size);
            let at = history_place(history_projection(jittered, now, before), world, size);
            assert!((at - drawn - moved).length() < 0.01, "jitter {jitter}: {at} from {drawn}");
        }
    }

    /// Where rt_history.wgsl `prev_pixel_through` puts a pixel's surface on
    /// last frame's screen, in pixels, in the shader's single precision.
    fn history_place_through(reproj: glam::Mat4, pixel: glam::Vec2, depth: f32, size: glam::Vec2) -> glam::Vec2 {
        let ndc = glam::Vec2::new(pixel.x / size.x * 2.0 - 1.0, 1.0 - pixel.y / size.y * 2.0);
        let c = reproj * glam::Vec4::new(ndc.x, ndc.y, depth, 1.0);
        glam::Vec2::new(c.x / c.w * 0.5 + 0.5, 0.5 - c.y / c.w * 0.5) * size
    }

    /// A view from `eye` towards `at`, without jitter.
    fn view_from(eye: glam::Vec3, at: glam::Vec3) -> glam::Mat4 {
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1);
        proj * glam::camera::rh::view::look_at_mat4(eye, at, glam::Vec3::Z)
    }

    /// The lights' `prev_clip_from_clip`: from this frame's jittered clip
    /// positions to last frame's without its jitter, under this frame's.
    fn lights_reprojection(now: glam::Mat4, eye: glam::Vec3, jitter: glam::Vec2, before: glam::Mat4, eye_before: glam::Vec3) -> glam::Mat4 {
        let jittered = glam::Mat4::from_translation(jitter.extend(0.0)) * now;
        prev_clip_from_clip(jittered, eye, glam::Vec2::ZERO, before, eye_before, -jitter)
    }

    #[test]
    fn a_still_view_high_up_reads_its_own_pixel_of_the_history_from_very_close() {
        let size = glam::Vec2::new(1600.0, 1000.0);
        // a platform at 2,019 m, the eye 30 cm from a skin
        let eye = glam::Vec3::new(186.0, 111.0, 2019.3);
        let unjittered = view_from(eye, eye + glam::Vec3::new(0.25, 0.15, -0.08));
        // (infinite reverse depth: the near plane over the distance)
        let depth = 0.1 / 0.3;
        let (mut worst, mut worst_old) = (0.0f32, 0.0f32);
        for jitter in [(0.0, 0.0), (0.25, -0.17), (-0.5, 0.33)].map(|(x, y)| glam::Vec2::new(x, y)) {
            let clip_jitter = glam::Vec2::new(2.0 * jitter.x / size.x, -2.0 * jitter.y / size.y);
            let reproj = lights_reprojection(unjittered, eye, clip_jitter, unjittered, eye);
            let jittered = jittered_by(unjittered, jitter, size);
            let (world_from_clip, old) = (jittered.inverse(), history_projection(jittered, unjittered, unjittered));
            for i in 0..400 {
                let pixel = glam::Vec2::new(4.5 + (i % 20) as f32 * 83.0, 3.5 + (i / 20) as f32 * 52.0);
                let at = history_place_through(reproj, pixel, depth, size);
                worst = worst.max((at - pixel).length());
                // as it was read: through the pixel's place in the region
                // (rt_view.wgsl `unproject`, rt_history.wgsl `prev_pixel`)
                let ndc = glam::Vec2::new(pixel.x / size.x * 2.0 - 1.0, 1.0 - pixel.y / size.y * 2.0);
                let w = world_from_clip * glam::Vec4::new(ndc.x, ndc.y, depth, 1.0);
                worst_old = worst_old.max((history_place(old, w.truncate() / w.w, size) - pixel).length());
            }
        }
        assert!(worst < 0.01, "a still view's history is {worst} pixels from its own pixel");
        assert!(
            worst_old > 0.5,
            "the fault this guards is gone from the old way: {worst_old} pixels"
        );
    }

    #[test]
    fn a_moving_view_high_up_reads_the_history_where_the_surface_was_drawn() {
        let size = glam::Vec2::new(1600.0, 1000.0);
        let (before, now) = (glam::Vec3::new(186.0, 111.0, 2019.3), glam::Vec3::new(186.004, 110.997, 2019.302));
        let (aim_before, aim_now) = (glam::Vec3::new(186.25, 111.15, 2019.22), glam::Vec3::new(186.25, 111.154, 2019.22));
        let jitter = glam::Vec2::new(0.25, -0.17);
        let clip_jitter = glam::Vec2::new(2.0 * jitter.x / size.x, -2.0 * jitter.y / size.y);
        let reproj = lights_reprojection(view_from(now, aim_now), now, clip_jitter, view_from(before, aim_before), before);
        // the same views from their own eyes, in doubles: as the frames are
        // drawn (renderer.rs `eye_view_proj`)
        let drawn_from = |eye: glam::Vec3, aim: glam::Vec3| {
            let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1);
            crate::renderer::eye_view_proj(proj, glam::camera::rh::view::look_at_mat4(eye, aim, glam::Vec3::Z), eye, true).as_dmat4()
        };
        let jittering = glam::DMat4::from_translation(clip_jitter.extend(0.0).as_dvec3());
        let place = |c: glam::DVec4| glam::DVec2::new(c.x / c.w * 0.5 + 0.5, 0.5 - c.y / c.w * 0.5) * size.as_dvec2();
        for from_now in [(0.26, 0.14, -0.07), (0.2, 0.2, -0.02), (0.31, 0.1, -0.15)].map(|(x, y, z)| glam::DVec3::new(x, y, z)) {
            // where the surface is drawn this frame, its depth, and where it
            // was drawn last frame (under this frame's jitter)
            let clip = jittering * drawn_from(now, aim_now) * from_now.extend(1.0);
            let from_before = from_now + now.as_dvec3() - before.as_dvec3();
            let was = place(jittering * drawn_from(before, aim_before) * from_before.extend(1.0));
            let at = history_place_through(reproj, place(clip).as_vec2(), (clip.z / clip.w) as f32, size);
            assert!((place(clip) - was).length() > 2.0, "the move takes the surface pixels away");
            assert!((at.as_dvec2() - was).length() < 0.05, "{at} for {was}");
        }
    }

    #[test]
    fn a_view_that_turns_fast_sends_no_rays_from_what_it_uncovers() {
        let eye = glam::Vec3::new(80.0, 100.0, 24.0);
        let turned = |by: f32| {
            let before = view_from(eye, eye + glam::Vec3::new(1.0, 0.0, 0.0));
            let now = view_from(eye, eye + glam::Vec3::new(by.cos(), by.sin(), 0.0));
            uncovered_rays(lights_reprojection(now, eye, glam::Vec2::ZERO, before, eye))
        };
        // a still view and a slow orbit: every ray; half the screen new: none
        assert_eq!(turned(0.0), UNCOVERED_RAYS);
        assert_eq!(turned(0.02), UNCOVERED_RAYS);
        assert_eq!(turned(0.8), 0);
        // and fewer in between, never more for a faster turn
        let between = [0.05, 0.1, 0.2, 0.4].map(turned);
        assert!(between.windows(2).all(|w| w[0] >= w[1]), "{between:?}");
        assert!(between[0] > between[3], "{between:?}");
    }

    /// Ray Reconstruction, unforced, takes no traced pass without its own
    /// à-trous filter: the lights' (the sun's soft shadow's) unfiltered
    /// crawled as grain on shadowed skin (`set_raw`). The variables still
    /// force it either way.
    #[test]
    fn ray_reconstruction_keeps_every_traced_passs_own_filter() {
        let rr = RawChoice::new(true, None, false, false);
        // (GI's keep is its sky pass's shares' pooling's too, `Denoise::shares`)
        for (pass, keep) in [("gi", rr.keep_gi), ("reflections", rr.keep_reflections), ("lights", rr.keep_lights)] {
            assert!(!rr.skips(keep), "{pass} filter skipped under RR");
        }
        assert!(!rr.temporal);
        // AURORA_RT_GI_RAW=1 hands GI alone to RR unfiltered
        let gi_raw = RawChoice::new(true, None, true, false);
        assert!(gi_raw.skips(gi_raw.keep_gi));
        assert!(!gi_raw.skips(gi_raw.keep_lights) && !gi_raw.skips(gi_raw.keep_reflections));
        // and AURORA_RT_REFLECT_RAW=1 the reflections alone
        let reflect_raw = RawChoice::new(true, None, false, true);
        assert!(reflect_raw.skips(reflect_raw.keep_reflections));
        assert!(!reflect_raw.skips(reflect_raw.keep_lights) && !reflect_raw.skips(reflect_raw.keep_gi));
        // AURORA_RT_RAW=1 and spatial skip every filter, with or without RR;
        // 0 none, even under RR
        for rr_on in [false, true] {
            for (forced, temporal) in [((true, true), true), ((true, false), false)] {
                let c = RawChoice::new(rr_on, Some(forced), false, false);
                assert!(c.skips(c.keep_gi) && c.skips(c.keep_reflections) && c.skips(c.keep_lights));
                assert_eq!(c.temporal, temporal);
            }
            let none = RawChoice::new(rr_on, Some((false, false)), false, false);
            assert!(!none.skips(none.keep_gi) && !none.skips(none.keep_lights) && !none.temporal);
        }
        // without RR nothing is skipped
        let off = RawChoice::new(false, None, true, true);
        assert!(!off.skips(off.keep_gi) && !off.skips(off.keep_lights) && !off.skips(off.keep_reflections) && !off.temporal);
    }

    /// A photo's first round reads no history, whatever the passes kept,
    /// and each of the others reads the round before; the view's frame
    /// reads what it kept. The first round alone does a frame's own work.
    #[test]
    fn a_photos_rounds_start_afresh_then_follow_one_another() {
        assert!(!Round::Still(0).history(true));
        assert!(Round::Still(1).history(false));
        assert!(Round::Still(STILL_ROUNDS - 1).history(false));
        assert!(Round::Live.history(true));
        assert!(!Round::Live.history(false));
        assert!(Round::Live.first() && Round::Still(0).first());
        assert!(!Round::Still(1).first());
        assert!(Round::Still(0).still() && Round::Still(1).still() && !Round::Live.still());
    }

    /// A photo is planned by the rounds the view's frame did not run.
    #[test]
    fn a_photo_is_planned_with_its_rounds() {
        // a frame that traces nothing over frames, or a photo's own
        assert_eq!(still_gpu_ms(4.0, 1.5, 0), 4.0);
        // the view's frame: 4 ms, 1.5 ms of them traced
        assert_eq!(still_gpu_ms(4.0, 1.5, STILL_ROUNDS - 1), 4.0 + 31.0 * 1.5);
    }

    /// The indirect light's history lasts as long at every frame rate,
    /// between its bounds.
    #[test]
    fn gi_history_lasts_half_a_second() {
        assert_eq!(gi_history_frames(1.0 / 60.0), 32.0);
        assert!((gi_history_frames(1.0 / 120.0) - 64.0).abs() < 1e-3);
        assert!((gi_history_frames(1.0 / 240.0) - 128.0).abs() < 1e-3);
        // no shorter under 60 frames a second, no longer over 240
        assert_eq!(gi_history_frames(1.0 / 20.0), 32.0);
        assert_eq!(gi_history_frames(1.0 / 500.0), 128.0);
        assert_eq!(gi_history_frames(0.0), 128.0);
    }

    /// `prev_clip_from_clip` high in a region, a floor 30 cm from the eye:
    /// a view that did not move gives each pixel its own place, and one
    /// that moved a centimetre the place double precision gives, where
    /// the matrices of region coordinates land more than a pixel away.
    /// Each frame's jitter changes neither.
    #[test]
    fn the_last_frame_is_found_close_to_the_eye_high_up() {
        use glam::{DMat4, DVec3, DVec4, Mat4, Vec2, Vec3, Vec4};
        let (w, h) = (3840.0f64, 2160.0f64);
        // (an infinite reversed projection, and a view along `look`)
        let f = 1.0 / 0.5f64.tan();
        let proj = DMat4::from_cols(
            DVec4::new(f * h / w, 0.0, 0.0, 0.0),
            DVec4::new(0.0, f, 0.0, 0.0),
            DVec4::new(0.0, 0.0, 0.0, -1.0),
            DVec4::new(0.0, 0.0, 0.05, 0.0),
        )
        .as_mat4();
        let look = Vec3::new(0.8, 0.5, -0.33).normalize();
        let exact = |eye: Vec3| {
            let (to, eye) = (look.as_dvec3(), eye.as_dvec3());
            let side = to.cross(DVec3::Z).normalize();
            let up = side.cross(to);
            proj.as_dmat4()
                * DMat4::from_cols(
                    DVec4::new(side.x, up.x, -to.x, 0.0),
                    DVec4::new(side.y, up.y, -to.y, 0.0),
                    DVec4::new(side.z, up.z, -to.z, 0.0),
                    DVec4::new(-side.dot(eye), -up.dot(eye), to.dot(eye), 1.0),
                )
        };
        // the renderer's, in single precision
        let clip = |eye: Vec3| exact(eye).as_mat4();
        let pixel = |clip: DVec4| glam::DVec2::new((clip.x / clip.w * 0.5 + 0.5) * w, (0.5 - clip.y / clip.w * 0.5) * h);
        let eye = Vec3::new(137.3, 156.7, 2019.11);
        let still = prev_clip_from_clip(clip(eye), eye, Vec2::ZERO, clip(eye), eye, Vec2::ZERO);
        assert!(still.abs_diff_eq(Mat4::IDENTITY, 1e-6), "{still:?}");
        // (the renderer's jitter, a part of a pixel each way: in clip
        // units, of a pixel's place moved right and down, then left and up)
        let size = (w as f32, h as f32);
        let clip_units = |pixels: Vec2| pixels * Vec2::new(2.0 / size.0, -2.0 / size.1);
        let (jitter, prev_jitter) = (clip_units(Vec2::new(0.31, 0.44)), clip_units(Vec2::new(-0.17, -0.39)));
        let shaken = |eye: Vec3, by: Vec2| Mat4::from_translation(by.extend(0.0)) * clip(eye);
        let still = prev_clip_from_clip(shaken(eye, jitter), eye, jitter, shaken(eye, prev_jitter), eye, prev_jitter);
        assert!(still.abs_diff_eq(Mat4::IDENTITY, 1e-6), "{still:?}");
        // (taken for the eye's move, the jitter is most of a pixel: where
        // last frame's pixels showed the place, `jitter_back`)
        let followed = prev_clip_from_clip(shaken(eye, jitter), eye, Vec2::ZERO, shaken(eye, prev_jitter), eye, Vec2::ZERO);
        let off = jitter_pixels(Vec2::new(followed.w_axis.x, followed.w_axis.y), size);
        assert!(off.abs_diff_eq(Vec2::new(-0.48, -0.83), 1e-2), "{off:?}");
        assert!(jitter_pixels(prev_jitter - jitter, size).abs_diff_eq(Vec2::new(-0.48, -0.83), 1e-4));

        let prev_eye = eye - Vec3::new(0.01, -0.004, 0.002);
        let back = prev_clip_from_clip(clip(eye), eye, Vec2::ZERO, clip(prev_eye), prev_eye, Vec2::ZERO);
        let shaken_back = prev_clip_from_clip(
            shaken(eye, jitter),
            eye,
            jitter,
            shaken(prev_eye, prev_jitter),
            prev_eye,
            prev_jitter,
        );
        let mut worst = (0.0f64, 0.0f64);
        for i in 0..40 {
            let place = eye.as_dvec3()
                + look.as_dvec3() * (0.2 + 0.01 * i as f64)
                + DVec3::new(0.03 - 0.002 * i as f64, 0.011 * i as f64 - 0.2, -0.05);
            let now = exact(eye) * place.extend(1.0);
            let was = pixel(exact(prev_eye) * place.extend(1.0));
            let ndc = Vec4::new((now.x / now.w) as f32, (now.y / now.w) as f32, (now.z / now.w) as f32, 1.0);
            let found = pixel((back * ndc).as_dvec4());
            worst.0 = worst.0.max(found.distance(was));
            worst.0 = worst.0.max(pixel((shaken_back * ndc).as_dvec4()).distance(was));
            // rt_history.wgsl `prev_pixel` of rt_view.wgsl `unproject`
            let world = clip(eye).inverse() * ndc;
            let coarse = pixel((clip(prev_eye) * (world / world.w)).as_dvec4());
            worst.1 = worst.1.max(coarse.distance(was));
        }
        assert!(worst.0 < 0.05, "{worst:?}");
        assert!(worst.1 > 1.0, "{worst:?}");
    }

    /// `AURORA_RT_GI_DIAG`: its names, and `cycle` takes every variant in
    /// turn, then starts again.
    #[test]
    fn gi_diag_names_and_turns() {
        assert_eq!(gi_diag_named(" Cycle "), Some(GI_DIAG_CYCLE));
        assert_eq!(gi_diag_named("count"), Some(GI_DIAG_COUNT));
        assert_eq!(gi_diag_named("novis"), Some(4));
        assert_eq!(gi_diag_named("opaque"), Some(1));
        assert_eq!(gi_diag_named("1"), None);
        let turn = std::time::Duration::from_secs(20);
        let at = |s: u64| gi_diag_turn(std::time::Duration::from_secs(s), turn);
        assert_eq!([at(0), at(19), at(20), at(45), at(80), at(99), at(100)], [0, 0, 1, 2, 4, 4, 0]);
        assert_eq!(gi_diag_named("views"), Some(GI_DIAG_VIEWS));
        assert_eq!(
            [gi_diag_named("shares"), gi_diag_named("sky"), gi_diag_named("light")],
            [Some(5), Some(6), Some(7)]
        );
        assert_eq!([gi_diag_named("skyreference"), gi_diag_named("skysplit")], [Some(10), Some(11)]);
        assert_eq!(gi_diag_named("skyfresh"), Some(14));
        assert!(include_str!("shaders/rt_gi.wgsl").contains("const DIAG_SKY_FRESH: u32 = 14u;"));
        assert_eq!(gi_diag_name(14), "the sky's share of each pixel's own rays, of the frame alone");
        assert_eq!(gi_diag_named("openprobes"), Some(12));
        let view = |s: u64| gi_view_turn(std::time::Duration::from_secs(s), std::time::Duration::from_secs(6));
        assert_eq!([view(0), view(5), view(6), view(12), view(18)], [5, 5, 6, 7, 5]);
        assert_eq!(
            [gi_diag_name(4), gi_diag_name(5), gi_diag_name(7)],
            ["no probe rays", GI_VIEW_NAMES[0], GI_VIEW_NAMES[2]]
        );
    }

    /// The ray tracing quality's knobs of the indirect light: High (the
    /// default) is the image before the qualities, and each stays within
    /// what its passes handle.
    #[test]
    fn gi_quality_knobs_stay_in_their_bounds() {
        let high = crate::RtTuning::default();
        assert_eq!(
            (high.gi_step, high.gi_probe_updates, high.gi_neighbours),
            (2, crate::gi::BUDGET, GI_NEIGHBOURS)
        );
        // one ray for each 2x2 to each 4x4
        for (asked, step) in [(0, 2), (1, 2), (2, 2), (3, 3), (4, 4), (9, 4)] {
            assert_eq!(gi_grid_step(asked), step);
        }
        // the quality's grid up to 1.4 times 1440p, coarser past it, never
        // past 4, and never more rays than that size traces
        assert!(gi_grid_kept_named(Some(" Quality ")));
        assert!(!gi_grid_kept_named(Some("auto")) && !gi_grid_kept_named(None));
        for (asked, (w, h), step) in [
            (2, (1920, 1080), 2),
            (2, (2560, 1440), 2),
            (2, (3440, 1440), 2),
            (2, (3187, 1704), 3),
            (2, (3840, 2160), 3),
            (3, (3840, 2160), 4),
            (4, (3840, 2160), 4),
            (2, (7680, 4320), 4),
            (3, (1920, 1080), 3),
        ] {
            assert_eq!(gi_grid_step_at(asked, w, h), step, "quality {asked} at {w}x{h}");
        }
        for asked in 2..=4u32 {
            let base = gi_grid_step(asked);
            for (w, h) in [(2560u32, 1440u32), (3187, 1704), (3840, 2160), (5120, 2880)] {
                let step = gi_grid_step_at(asked, w, h);
                if step < 4 {
                    assert!((w as u64 * h as u64) / (step * step) as u64 <= GI_GRID_PIXELS / (base * base) as u64);
                }
            }
        }
        // the log names a coarser grid once: not at each size of a window
        // being resized, again when the grid or the quality changes, never
        // for the quality's own
        let logged = std::sync::atomic::AtomicU32::new(0);
        for (step, base, news) in [
            (2, 2, false),
            (3, 2, true),
            (3, 2, false),
            (4, 2, true),
            (4, 3, true),
            (4, 4, false),
            (4, 3, true),
        ] {
            assert_eq!(gi_grid_news(&logged, step, base), news, "grid {step} for a quality of {base}");
        }
        // the traced pixels cover the screen, each the first of its block
        for step in 2..=4u32 {
            let (w, h) = (2561u32, 1369u32);
            let half = (w.div_ceil(step), h.div_ceil(step));
            assert!((half.0 - 1) * step < w && half.0 * step >= w);
            assert!((half.1 - 1) * step < h && half.1 * step >= h);
        }
        // one neighbour at least, the shader's arrays' at most
        for (asked, n) in [(0, 1), (1, 1), (2, 2), (5, 2)] {
            assert_eq!(gi_neighbours(asked), n);
        }
        // one probe a frame at least, the volume's budget at most
        let budget = crate::gi::BUDGET;
        for (asked, n) in [(0, 1), (512, 512), (1024, 1024), (budget, budget), (100_000, budget)] {
            assert_eq!(crate::rt_gi_probes::probe_updates(asked, budget), n);
        }
    }

    /// rt_probes.wgsl reads the probes' buffer the shading fills: its
    /// structs are common.wgsl's.
    #[test]
    fn rt_probes_structs_are_the_shadings() {
        // (a checkout with Windows line endings: compared as Unix ones)
        let block = |src: &str, from: &str, to: &str| {
            let src = src.replace("\r\n", "\n");
            let start = src.find(from).expect("the block's first line");
            let end = start + src[start..].find(to).expect("the block's last line") + to.len();
            src[start..end].to_string()
        };
        let (from, to) = ("const MAX_PROBES: u32", "    probes: array<Probe, MAX_PROBES>,\n};");
        assert_eq!(block(RT_PROBES, from, to), block(crate::common_wgsl(), from, to));
    }

    /// The traced copy of a face with live morphs (the system avatar's lip
    /// sync, expressions, hand poses and body physics) is posed as the
    /// vertex shaders pose it: rt_common.wgsl `live_delta` reads the bank
    /// and the weights as object.wgsl `lip_delta` does, and the pose pass
    /// moves each vertex by it before placing it. Left at rest, such a face
    /// stood through the drawn one where it moves, by more than a ray
    /// starts off its surface.
    #[test]
    fn rt_shadows_the_posed_faces_take_their_live_morphs() {
        let rt = include_str!("shaders/rt_common.wgsl");
        let object = crate::object_wgsl();
        let line = "fn palette_vector(i: u32) -> vec4<f32> { return palettes[i >> 2u][i & 3u]; }";
        assert!(rt.contains(line) && object.contains(line));
        assert!(rt.contains(&format!("const FLAG_LIP_SYNC: u32 = {}u;", flags::LIP_SYNC)));
        assert!(rt.contains(&format!("const LIVE_MORPH_WEIGHTS: u32 = {}u;", crate::types::LIVE_MORPH_WEIGHTS)));
        // the same entries, weighed the same
        for read in [
            "palette_vector(first + 2u * i)",
            "min(u32(head.y), 64u)",
            "[(k >> 2u) & 3u][k & 3u]",
        ] {
            assert!(rt.contains(read) && object.contains(read), "{read}");
        }
        assert!(include_str!("shaders/rt_pose.wgsl").contains("vertex_pos(v) + live_delta(face.record, v)"));
    }

    /// The rays read a face's texture where the shading draws it:
    /// rt_common.wgsl holds object.wgsl's planar mapping and texture
    /// animation as they are, and reads the draw record's parts they take
    /// where `types::DrawRecord` has them.
    #[test]
    fn rt_texture_coordinates_are_the_shadings() {
        let block = |src: &str, from: &str, to: &str| {
            let src = src.replace("\r\n", "\n");
            let start = src.find(from).expect("the block's first line");
            let end = start + src[start..].find(to).expect("the block's last line") + to.len();
            src[start..end].to_string()
        };
        let rt = include_str!("shaders/rt_common.wgsl");
        let object = crate::object_wgsl();
        for (from, to) in [
            ("fn planar_st(", "\n}"),
            ("fn ll_xform(", "\n}"),
            ("const TA_LOOP: u32 = 2u;", "    return ll_xform(st, sto, rot);\n}"),
        ] {
            assert_eq!(block(rt, from, to), block(object, from, to), "{from}");
        }
        let common = crate::common_wgsl();
        for flag in ["FLAG_PBR", "FLAG_PLANAR", "FLAG_TEX_ANIM", "FLAG_ALPHA_BLEND"] {
            let line = format!("const {flag}: u32 = ");
            assert_eq!(block(rt, &line, ";"), block(common, &line, ";"), "{flag}");
        }
        let vec4 = |name: &str| -> usize {
            let line = block(rt, &format!("const {name}: u32 = "), "u;");
            line.trim_end_matches("u;")
                .rsplit(' ')
                .next()
                .and_then(|n| n.parse().ok())
                .expect("a number")
        };
        assert_eq!(vec4("RECORD_ANIM") * 16, std::mem::offset_of!(crate::types::DrawRecord, anim));
        assert_eq!(vec4("RECORD_ANIM_XF") * 16, std::mem::offset_of!(crate::types::DrawRecord, anim_xf));
        assert_eq!(vec4("RECORD_FLAGS") * 16, std::mem::offset_of!(crate::types::DrawRecord, flags));
    }

    /// The traced light tells a face drawn on both sides as the culling's
    /// passes and the records' flags do (`sides_of`): rt_common.wgsl
    /// `two_sided` reads them with its own copies of their constants.
    #[test]
    fn rt_two_sided_faces_are_the_cullings() {
        let rt = include_str!("shaders/rt_common.wgsl");
        for (name, value) in [
            ("PASS_BITS", pass::BITS),
            ("PASS_OPAQUE_2S", pass::OPAQUE_2S),
            ("PASS_MASK_2S", pass::MASK_2S),
            ("FLAG_DOUBLE_SIDED", flags::DOUBLE_SIDED),
        ] {
            assert!(rt.contains(&format!("const {name}: u32 = {value}u;")), "{name}");
        }
    }

    // The parts' bits are rt_gi.wgsl's, a launch runs with all six, and a
    // name of `AURORA_RT_AB` keeps its parts then takes them out.
    #[test]
    fn rt_gi_parts_follow_the_alternation() {
        let gi = include_str!("shaders/rt_gi.wgsl");
        for (name, value) in [
            ("PART_STILL", PART_STILL),
            ("PART_FACING", PART_FACING),
            ("PART_TWIN", PART_TWIN),
            ("PART_CREASE", PART_CREASE),
            ("PART_STRETCH", PART_STRETCH),
            ("PART_TURN", PART_TURN),
            ("PART_SETTLE", PART_SETTLE),
            ("PART_START", PART_START),
            ("PART_WAKE", PART_WAKE),
            ("PART_LAMP", PART_LAMP),
            ("PART_SKIN", PART_SKIN),
        ] {
            assert!(gi.contains(&format!("const {name}: u32 = {value}u;")), "{name}");
        }
        let launch = PART_STILL
            | PART_FACING
            | PART_TWIN
            | PART_CREASE
            | PART_STRETCH
            | PART_TURN
            | PART_SETTLE
            | PART_START
            | PART_WAKE
            | PART_LAMP
            | PART_SKIN;
        assert_eq!(gi_parts_of(0, true), launch);
        assert_eq!(gi_parts_of(0, false), launch);
        fn parts(names: &str) -> Result<u32, &str> {
            ab_of(names).map(|ab| ab.parts)
        }
        // a launch has every part: a name keeps its part, then takes it out
        for (name, part) in [
            ("still", PART_STILL),
            ("facing", PART_FACING),
            ("twin", PART_TWIN),
            ("crease", PART_CREASE),
            ("stretch", PART_STRETCH),
            ("turn", PART_TURN),
            ("settle", PART_SETTLE),
            ("start", PART_START),
            ("wake", PART_WAKE),
            ("lamp", PART_LAMP),
            ("skin", PART_SKIN),
        ] {
            assert_eq!(parts(name), Ok(part), "{name}");
            assert_eq!(gi_parts_of(part, true), launch, "{name}");
            assert_eq!(gi_parts_of(part, false), launch & !part, "{name}");
        }
        assert_eq!(
            parts("glow").map(|named| gi_parts_of(named, false)),
            Ok(PART_CREASE | PART_STRETCH | PART_TURN | PART_SETTLE | PART_START | PART_WAKE | PART_LAMP | PART_SKIN)
        );
        assert_eq!(parts("twin + crease").map(|named| gi_parts_of(named, true)), Ok(launch));
        assert_eq!(
            parts("twin + crease").map(|named| gi_parts_of(named, false)),
            Ok(PART_STILL | PART_FACING | PART_STRETCH | PART_TURN | PART_SETTLE | PART_START | PART_WAKE | PART_LAMP | PART_SKIN)
        );
        // (the shadows' own names switch none of them)
        assert_eq!(parts("both+turned+own+lift"), Ok(0));
    }

    // A share of the sky is what a face sees about its normal. A face that
    // turns on its own (a body that dances) kept the rays of half a second
    // of the ways it had faced: its history remembers the mean normal of its
    // rays, and counts for the part of it cast within `SKY_TURN` of the
    // face's own (rt_gi.wgsl `gi_sky_start`, `turn_worth`).
    #[test]
    fn a_turning_faces_share_keeps_the_rays_cast_its_way() {
        const SKY_TURN: f32 = 0.03;
        const TURN_BEND: f32 = 0.5;
        const SKY_FRAMES: f32 = 32.0;
        fn turn_worth(lag: f32, most: f32) -> f32 {
            (most / lag.max(1e-6)).min(1.0)
        }
        const RESET_RAYS: f32 = 16.0;
        // (The frames kept, how far the mean normal of their rays is from
        // the face's, the rays a frame of the last second) after four
        // seconds of a face that turns `turn` radians a frame, whose normal
        // the jitter shows `wobble` to either side on a face that may be
        // `most` from its rays' mean: as `gi_sky_start` thins them and
        // `gi_sky_pixel` traces again what that took of a reset's rays,
        // counts and mixes them (`again` without: the history thinned
        // alone).
        fn history_after(turn: f32, wobble: f32, most: f32, rule: bool, again: bool) -> (f32, f32, f32) {
            let (mut count, mut mean, mut lag, mut traced) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for frame in 0..240 {
                let seen = turn * frame as f32 + if frame % 2 == 0 { wobble } else { -wobble };
                lag = (seen - mean).abs().sin().abs();
                let mut rays = 1.0;
                if rule && count >= 0.5 && lag > SKY_TURN {
                    let kept = (count * turn_worth(lag, most)).max(count.min(1.0));
                    if again {
                        rays += (RESET_RAYS - kept).clamp(0.0, count - kept).ceil();
                    }
                    count = kept;
                }
                count = (count + rays).min(SKY_FRAMES.max(rays));
                mean += (seen - mean) * rays / count;
                if frame >= 180 {
                    traced += rays;
                }
            }
            (count, lag, traced / 60.0)
        }
        // 40 degrees a second at 60 frames a second: the whole history is
        // a third of a radian behind, the rule's a frame's turn past its limit
        let turn = 40f32.to_radians() / 60.0;
        let (frames, lag, rays) = history_after(turn, 0.0, SKY_TURN, false, true);
        assert!(frames == SKY_FRAMES && lag > 0.3 && rays == 1.0, "{frames} {lag} {rays}");
        // Thinned alone it is three to five rays long: under a sky half
        // hidden, blotches as large as the pooling reaches (a dance on the
        // grid, 2026-12-20). With a reset's rays of what it lost traced
        // again it is as long as that of a pixel the view just uncovered,
        // of rays cast the way the face faces, four or five a frame.
        let (frames, lag, rays) = history_after(turn, 0.0, SKY_TURN, true, false);
        assert!(
            lag <= SKY_TURN + 1.5 * turn && (3.0..5.0).contains(&frames) && rays == 1.0,
            "{frames} {lag} {rays}"
        );
        let (frames, lag, rays) = history_after(turn, 0.0, SKY_TURN, true, true);
        assert!(
            lag <= SKY_TURN + 1.5 * turn && (RESET_RAYS..RESET_RAYS + 2.0).contains(&frames) && (4.0..6.0).contains(&rays),
            "{frames} {lag} {rays}"
        );
        // a turn slow enough for the whole history keeps it whole, of a
        // ray a frame; one of 5 degrees a second keeps more than a reset's
        // rays, of a ray a frame as well
        let (frames, lag, rays) = history_after(0.02 / SKY_FRAMES, 0.0, SKY_TURN, true, true);
        assert!(frames == SKY_FRAMES && lag < SKY_TURN && rays == 1.0, "{frames} {lag} {rays}");
        let (frames, _, rays) = history_after(5f32.to_radians() / 60.0, 0.0, SKY_TURN, true, true);
        assert!(frames > RESET_RAYS && rays == 1.0, "{frames} {rays}");
        // a turn however fast leaves a ray's worth (the pixel is not one
        // without history, which traces `RESET_RAYS` of its own) and
        // traces no more again than brings it to such a pixel's rays
        let (frames, _, rays) = history_after(1.0, 0.0, SKY_TURN, true, true);
        assert!(frames == RESET_RAYS + 1.0 && rays == RESET_RAYS, "{frames} {rays}");
        // A still face that bends keeps its whole history at every size of
        // the traced pixels: the jitter shows it half a screen pixel to
        // either side along each axis, of bends measured over a traced
        // pixel and summed (`bend_beside`).
        for step in [2.0f32, 3.0, 4.0] {
            for (across, down) in [(0.05f32, 0.0f32), (0.4, 0.4), (0.0, 1.2)] {
                let wobble = 0.5 / step * (across + down);
                let most = SKY_TURN + TURN_BEND / step * (across + down);
                let (frames, _, rays) = history_after(0.0, wobble, most, true, true);
                assert_eq!((frames, rays), (SKY_FRAMES, 1.0), "{step} {across} {down}");
                // Where its bend is not even (a rim, a fold) the jitter
                // shows it a little further than the bends beside tell:
                // the history is thinned by as little, and no ray is traced
                // again while it holds a reset's.
                let (frames, _, rays) = history_after(0.0, wobble * 1.05, most, true, true);
                assert!(frames >= RESET_RAYS && rays == 1.0, "{step} {across} {down}: {frames} {rays}");
                // (further yet at every frame, it holds a reset's rays for
                // a ray more a frame at most)
                let (frames, _, rays) = history_after(0.0, wobble * 1.2, most, true, true);
                assert!(frames >= RESET_RAYS && rays <= 2.0, "{step} {across} {down}: {frames} {rays}");
            }
        }

        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        assert!(gi.contains(&format!("const SKY_TURN: f32 = {SKY_TURN:?};")));
        assert!(gi.contains(&format!("const TURN_BEND: f32 = {TURN_BEND:?};")));
        assert!(gi.contains(&format!("const SKY_FRAMES: f32 = {SKY_FRAMES:?};")));
        assert!(gi.contains("fn turn_worth(lag: f32, most: f32) -> f32 {\n    return min(most / max(lag, 1e-6), 1.0);\n}"));
        // the history holds its rays' mean normal beside its two shares
        assert_eq!(GI_SKY_KEPT_FORMAT, wgpu::TextureFormat::Rgba32Float);
        assert!(gi.contains("var out_sky_kept: texture_storage_2d<rgba32float, write>;"));
        assert!(gi.contains("textureStore(out_sky_kept, hp, vec4<f32>(kept_now, pack_normal(kept_normal)));"));
        assert!(gi.contains("kept_normal = mean_normal(mix(past.normal, n, f32(rays) / count), n);"));
        // (a part of its own, which `AURORA_RT_AB=turn` takes out again; the
        // reference keeps every ray)
        assert!(gi.contains("if (part(PART_TURN) && !sky_start.truth && sky_start.past.count >= 0.5) {"));
        assert!(gi.contains("let most = SKY_TURN + TURN_BEND * params.grid.y * bend_beside(hp, guide, n);"));
        assert!(gi.contains(&format!("const RESET_RAYS: u32 = {RESET_RAYS:?}u;").replace(".0u", "u")));
        // (both shares thinned as far, a ray's worth left of each, and what
        // that took of a reset's rays added to what a turn of the view
        // took: `gi_sky_pixel` traces again what is `lost`, `RESET_RAYS` at
        // most)
        assert!(gi.contains("let had = vec2<f32>(sky_start.past.count, sky_start.past.open_count);"));
        assert!(gi.contains("let kept = max(had * turn_worth(lag, most), min(had, vec2<f32>(1.0)));"));
        assert!(gi.contains("sky_start.turned = ceil(clamp(vec2<f32>(f32(RESET_RAYS)) - kept, vec2<f32>(0.0), had - kept));"));
        // (a history lent by the traced pixel beside, `sky_kept_beside`, is
        // of that pixel's face, held there to its own normal: the two
        // differ by where they are and not by a turn. Taken for one, the
        // rim of a still thing lost its lent rays again at each frame.)
        assert!(gi.contains("fract(kept_there.y) / SKY_PACK, rays_there.y, n);"));
        assert!(gi.contains(
            "        bend += along * select(1.0, 2.0, sides == 1u);
    }
    return bend;"
        ));
        // (params.grid.y is one over the traced pixels' step)
        assert!(gi.contains("each the first pixel of its block), y one over x,"));
        assert_eq!(ab_of("turn").map(|ab| ab.parts), Ok(PART_TURN));
        assert_eq!(gi_parts_of(0, true) & PART_TURN, PART_TURN);
        assert_eq!(gi_parts_of(PART_TURN, false) & PART_TURN, 0);
    }

    // The rays a face's turn took are traced again where the turn comes in
    // a patch, as the rays of a pixel without history are (rt_gi.wgsl
    // `SKY_ALONE_PART`): a turned pixel alone among pixels that kept their
    // rays is no face that turns. It is the rim of a thing that moves over
    // a still one (the drops of a fountain, a leaf in the wind), where the
    // pixel shows another face than a frame ago: its whole group waited on
    // its rays, 0.010 ms of the sky pass's 0.047 in the still demo, for the
    // fountain alone. Its thinned share is pooled with its surface's around.
    #[test]
    fn a_turned_pixel_alone_in_its_group_traces_no_rays_again() {
        const SKY_ALONE_PART: u32 = 2;
        const RESET_RAYS: f32 = 16.0;
        // what `gi_sky_pixel` traces again of (the rays a turn of the view
        // took, those a turn of the face took), in a group of `own` pixels
        // with their own rays, `turned` of them turned
        fn again(lost: f32, turned_rays: f32, own: u32, turned: u32) -> f32 {
            let wide = turned * SKY_ALONE_PART >= own;
            (lost + if wide { turned_rays } else { 0.0 }).min(RESET_RAYS)
        }
        // a body that fills its group: every pixel turned
        assert_eq!(again(0.0, 5.0, 64, 64), 5.0);
        // half the group on the body
        assert_eq!(again(0.0, 5.0, 64, 32), 5.0);
        // the rim of a drop over a still floor: no ray
        assert_eq!(again(0.0, 15.0, 64, 9), 0.0);
        // (what a turn of the view took is traced as before)
        assert_eq!(again(3.0, 15.0, 64, 9), 3.0);
        assert_eq!(again(3.0, 15.0, 64, 40), RESET_RAYS);

        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        assert!(gi.contains(&format!("const SKY_ALONE_PART: u32 = {SKY_ALONE_PART}u;")));
        assert!(gi.contains(&format!("const RESET_RAYS: u32 = {RESET_RAYS}u;")));
        assert!(gi.contains("var<workgroup> sky_group_turned: atomic<u32>;"));
        assert!(gi.contains("atomicStore(&sky_group_turned, 0u);"));
        assert!(gi.contains("    if (start.z != 0u) {\n        atomicAdd(&sky_group_turned, 1u);\n    }"));
        assert!(
            gi.contains(
                "let counted = vec3<u32>(atomicLoad(&sky_group_own), atomicLoad(&sky_group_fresh), atomicLoad(&sky_group_turned));"
            )
        );
        assert!(gi.contains(
            "return vec3<u32>(1u, select(0u, 1u, sky_start.fresh), select(0u, 1u, sky_start.turned.x + sky_start.turned.y > 0.0));"
        ));
        assert!(gi.contains("let wide = group.z * SKY_ALONE_PART >= group.x;"));
        assert!(gi.contains(
            "let again = vec2<u32>(min(sky_start.lost + select(vec2<f32>(0.0), sky_start.turned, wide), vec2<f32>(f32(RESET_RAYS))));"
        ));
    }

    /// A surface that moves kept a few frames of light whatever the light
    /// did; it keeps a still surface's while its last few frames agree with
    /// them (rt_history.wgsl `settled_frames`).
    #[test]
    fn a_moving_surface_keeps_a_long_history_while_its_last_frames_agree_with_it() {
        // rt_history.wgsl `settled_frames`
        fn settled(slow: f32, fast: f32, sigma: f32, long: f32, short: f32) -> f32 {
            let lag = (slow - fast).abs() / sigma.max(1e-4 + 0.02 * slow.max(fast));
            let t = ((lag - 1.0) / (2.0 - 1.0)).clamp(0.0, 1.0);
            let s = t * t * (3.0 - 2.0 * t);
            long + (short.min(long) - long) * s
        }
        // the last frames agree with the long history within their own
        // noise: a still surface's frames
        assert_eq!(settled(0.50, 0.52, 0.05, 32.0, 8.0), 32.0);
        // they are two of it apart: the light changed, the few frames as before
        assert_eq!(settled(0.50, 0.60, 0.05, 32.0, 8.0), 8.0);
        assert_eq!(settled(0.50, 0.10, 0.05, 32.0, 8.0), 8.0);
        // between the two, fewer the further apart
        let (near, far) = (settled(0.50, 0.56, 0.05, 32.0, 8.0), settled(0.50, 0.59, 0.05, 32.0, 8.0));
        assert!(8.0 < far && far < near && near < 32.0, "{near} {far}");
        // light without noise: a hundredth's difference is no lag, a tenth's is
        assert_eq!(settled(0.50, 0.505, 0.0, 32.0, 8.0), 32.0);
        assert_eq!(settled(0.50, 0.55, 0.0, 32.0, 8.0), 8.0);
        // (AURORA_RT_RAW's cap of one frame stays one)
        assert_eq!(settled(0.5, 0.9, 0.05, 1.0, 8.0), 1.0);

        let history = include_str!("shaders/rt_history.wgsl").replace("\r\n", "\n");
        assert!(history.contains("fn settled_frames(slow: f32, fast: f32, sigma: f32, long: f32, short: f32) -> f32 {"));
        assert!(history.contains("    let lag = abs(slow - fast) / max(sigma, 1e-4 + 0.02 * max(slow, fast));"));
        assert!(history.contains("    return mix(long, min(short, long), smoothstep(1.0, 2.0, lag));"));
        // the bounced light: the last frames' mean beside the history
        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        assert!(gi.contains("const PART_SETTLE: u32 = 64u;"));
        assert!(gi.contains("@group(0) @binding(31) var prev_fast: texture_2d<f32>;"));
        assert!(gi.contains("@group(0) @binding(32) var out_fast: texture_storage_2d<rg32float, write>;"));
        assert!(gi.contains("        if ((back.moving || part(PART_SKIN)) && part(PART_SETTLE)) {"));
        assert!(gi.contains("                most = settled_frames(slow, fast, sigma, params.half.w, short);"));
        // the glossy reflections
        let reflect = include_str!("shaders/rt_reflect.wgsl").replace("\r\n", "\n");
        assert!(reflect.contains("@group(0) @binding(31) var prev_fast: texture_2d<f32>;"));
        assert!(reflect.contains("    var short = select(most, GLOSS_HISTORY_MOVING, back.moving);"));
        assert!(reflect.contains("        most = min(most, settled_frames(slow, fast, sigma, most, short));"));
        assert_eq!(PART_SETTLE, 64);
        assert_eq!(PARTS_DEFAULT & PART_SETTLE, PART_SETTLE);
        assert_eq!(ab_of("settle").map(|ab| ab.parts), Ok(PART_SETTLE));
    }

    /// The long history of a surface that moves is brought to its last few
    /// frames where a patch of the surface agrees that its light changed
    /// (rt_gi.wgsl `caught_up`).
    #[test]
    fn a_moving_surfaces_light_catches_up_where_a_patch_of_it_changed() {
        // rt_gi.wgsl `caught_up`, the patch's means over `count` pixels
        fn up(fast: f32, slow: f32, sigma: f32, count: f32) -> f32 {
            let noise = sigma / (0.5 * count).max(1.0).sqrt() + 0.04 * slow + 1e-5;
            let t = (((fast - slow).abs() / noise - 1.0) / 1.5).clamp(0.0, 1.0);
            let sure = t * t * (3.0 - 2.0 * t);
            1.0 + ((fast / slow.max(1e-6)).clamp(0.25, 4.0) - 1.0) * sure
        }
        // a fifth darker: within one pixel's noise, some of it over the patch
        assert_eq!(up(0.40, 0.50, 0.10, 1.0), 1.0);
        let some = up(0.40, 0.50, 0.10, 13.0);
        assert!(0.8 < some && some < 1.0, "{some}");
        // two fifths: sure over the patch
        assert!((up(0.30, 0.50, 0.10, 13.0) - 0.6).abs() < 1e-6);
        // the same light: nothing to catch up with
        assert_eq!(up(0.51, 0.50, 0.10, 13.0), 1.0);
        // no further than four times, and black stays a number
        assert_eq!(up(9.0, 0.50, 0.10, 13.0), 4.0);
        assert!(up(0.0, 0.0, 0.0, 13.0).is_finite());

        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        assert!(gi.contains("    let noise = sigma / sqrt(max(0.5 * count, 1.0)) + 0.04 * slow / count + 1e-5;"));
        assert!(gi.contains("    let sure = smoothstep(1.0, 2.5, abs(fast - slow) / count / noise);"));
        assert!(gi.contains("    return mix(1.0, clamp(fast / max(slow, 1e-6), 0.25, 4.0), sure);"));
        // a body that sways less than half a pixel's jitter reads its own
        // history too
        let history = include_str!("shaders/rt_history.wgsl").replace("\r\n", "\n");
        assert!(history.contains("        } else if (distance(at, still) > SURFACE_STANDS + motion_coarse(dist)) {"));
    }

    /// The sun's further rays go in whichever pass the GPU's clock finds the
    /// faster: the choice is timed, then the other, then the choice again.
    #[test]
    fn the_suns_further_rays_go_where_the_clock_says() {
        // a comparison under a choice of `own`, the choice at `ours` and
        // the other pass at `theirs` (any unit): what it decides
        fn run(own: bool, ours: f32, theirs: f32) -> Option<(bool, f32)> {
            let mut trial = SunTrial::new();
            for _ in 0..SunTrial::FIRST {
                assert!(trial.wants(own) == own, "no comparison yet");
                assert_eq!(trial.sample(own, own, ours), None, "nor a time taken");
                trial.frame();
            }
            let mut flipped = 0;
            for _ in 0..4 * SunTrial::WINDOW {
                let ran = trial.wants(own);
                flipped += u32::from(ran != own);
                // (a frame late, as the times come back: one of before the
                // switch is not counted for the pass after it)
                if let Some(end) = trial.sample(ran, own, if ran == own { ours } else { theirs }) {
                    assert_eq!(flipped as usize, SunTrial::WINDOW, "a window in the other pass");
                    assert!(trial.wants(end.0) == end.0, "then the choice alone");
                    return Some(end);
                }
                trial.frame();
            }
            None
        }
        // the other pass a fifth faster: it takes the rays
        let end = run(false, 1.0, 0.8).expect("a comparison");
        assert!(end.0 && (end.1 - 0.8).abs() < 1e-6, "{end:?}");
        assert_eq!(run(true, 1.0, 0.8).map(|end| end.0), Some(false));
        // slower, or faster by less than the margin: they stay
        assert_eq!(run(false, 1.0, 1.2).map(|end| end.0), Some(false));
        assert_eq!(run(true, 1.0, 0.98).map(|end| end.0), Some(true));

        // a time of the pass that is not wanted counts for nothing
        let mut trial = SunTrial::new();
        (0..SunTrial::FIRST).for_each(|_| trial.frame());
        for _ in 0..10 * SunTrial::WINDOW {
            assert_eq!(trial.sample(true, false, 0.1), None);
        }
        assert!(!trial.wants(false), "still the first window");
        // and a comparison that gets no time is given up
        (0..=SunTrial::GIVE_UP).for_each(|_| trial.frame());
        assert_eq!(trial.wait, SunTrial::WAIT);

        // the view changed under it (the choice's two windows a fifth
        // apart): nothing decided, and another one soon
        let mut trial = SunTrial::new();
        (0..SunTrial::FIRST).for_each(|_| trial.frame());
        let mut decided = None;
        for i in 0..3 * SunTrial::WINDOW {
            let ran = trial.wants(false);
            let time = if ran {
                0.5
            } else if i < SunTrial::WINDOW {
                1.0
            } else {
                1.25
            };
            decided = decided.or(trial.sample(ran, false, time));
        }
        assert_eq!(decided, None);
        assert_eq!(trial.wait, SunTrial::SOON);
        // a change of what the rays meet brings the next one forward
        let mut trial = SunTrial::new();
        trial.wait = SunTrial::WAIT;
        trial.sooner();
        assert_eq!(trial.wait, SunTrial::SOON);
    }

    /// The lamps' and the sun's shadows on a surface that moves keep a still
    /// surface's frames while their last few agree with them, as the bounced
    /// light does (`settled_frames`): a share of light between 0 and 1,
    /// whose few frames' mean strays by what that share's rays would.
    #[test]
    fn a_moving_surfaces_shadows_keep_a_long_history_while_their_last_frames_agree() {
        // rt_lights.wgsl `calm_frames`
        fn calm(slow: f32, fast: f32, long: f32, short: f32) -> f32 {
            let sigma = (slow * (1.0 - slow)).max(0.0).sqrt() / short.sqrt();
            let lag = (slow - fast).abs() / sigma.max(1e-4 + 0.02 * slow.max(fast));
            let t = (lag - 1.0).clamp(0.0, 1.0);
            long + (short.min(long) - long) * t * t * (3.0 - 2.0 * t)
        }
        // in full light, in full shadow, and in a penumbra whose few frames
        // stray as its rays do: a still surface's frames
        assert_eq!(calm(1.0, 1.0, 32.0, 4.0), 32.0);
        assert_eq!(calm(0.0, 0.0, 12.0, 4.0), 12.0);
        assert_eq!(calm(0.5, 0.7, 12.0, 4.0), 12.0);
        // a shadow comes over full light: the few frames at its first ray
        assert_eq!(calm(1.0, 0.75, 32.0, 4.0), 4.0);
        // and leaves: the same
        assert_eq!(calm(0.0, 0.25, 12.0, 4.0), 4.0);
        // a penumbra that goes dark: the few frames once they say so
        assert_eq!(calm(0.5, 0.0, 12.0, 4.0), 4.0);

        let lights = include_str!("shaders/rt_lights.wgsl").replace("\r\n", "\n");
        assert!(lights.contains("fn calm_frames(slow: f32, fast: f32, long: f32) -> f32 {"));
        assert!(lights.contains("    let sigma = sqrt(max(slow * (1.0 - slow), 0.0) / HISTORY_MOVING);"));
        assert!(lights.contains("    return settled_frames(slow, fast, sigma, long, HISTORY_MOVING);"));
        assert!(lights.contains("@group(0) @binding(33) var prev_fast: texture_2d<f32>;"));
        assert!(lights.contains("@group(0) @binding(34) var out_fast: texture_storage_2d<r32float, write>;"));
        // (two shares of twelve bits each in the one float, read back whole)
        fn pack(a: f32, b: f32) -> f32 {
            (a.clamp(0.0, 1.0) * 4095.0).round() * 4096.0 + (b.clamp(0.0, 1.0) * 4095.0).round()
        }
        fn unpack(p: f32) -> (f32, f32) {
            let a = (p / 4096.0).floor();
            (a / 4095.0, (p - a * 4096.0) / 4095.0)
        }
        for (a, b) in [(0.0, 0.0), (1.0, 1.0), (0.25, 0.75), (1.0, 0.0), (0.0, 1.0), (0.3337, 0.9991)] {
            let (x, y) = unpack(pack(a, b));
            assert!((x - a).abs() < 2e-4 && (y - b).abs() < 2e-4, "{a} {b}: {x} {y}");
        }
        assert!(lights.contains("    let q = round(clamp(v, vec2<f32>(0.0), vec2<f32>(1.0)) * 4095.0);"));
        assert!(lights.contains("    return q.x * 4096.0 + q.y;"));
        assert!(lights.contains("            longest = calm_frames(h.r, fast.x, HISTORY);"));
        assert!(lights.contains("            sun_longest = calm_frames(h.g, fast.y, HISTORY_SUN);"));
        assert_eq!(ab_of("calm").map(|ab| ab.calm), Ok(true));
    }

    /// What a glossy face reflects does not move across it as the face does
    /// when the eye moves: it moves as its image does, behind the face. The
    /// history read where the surface was is that of another part of the
    /// reflection, and was cut to the few frames it stays within the
    /// roughness's spread (`GLOSS_DRIFT`): grain on a polished floor while
    /// the view moves. It is read where the image was instead
    /// (rt_reflect.wgsl `image_back`): the wave the eye receives from the
    /// reflected point has the curvatures of the mirror's law along the
    /// plane the ray turns in and across it (Coddington's equations), with
    /// the face's twist between the two, and the eye's move turns the
    /// reflection by that wave's curvature where the eye is. The model is
    /// checked against the reflection point found by Fermat's principle.
    #[test]
    fn a_glossy_reflections_history_is_read_where_its_image_was() {
        use glam::{DMat2, DVec2, DVec3};
        type Face = fn(DVec2) -> f64;
        let at = |h: Face, u: DVec2| DVec3::new(u.x, u.y, h(u));
        let normal = |h: Face, u: DVec2| {
            let e = 1e-6;
            let dx = (at(h, u + DVec2::X * e) - at(h, u - DVec2::X * e)) / (2.0 * e);
            let dy = (at(h, u + DVec2::Y * e) - at(h, u - DVec2::Y * e)) / (2.0 * e);
            dx.cross(dy).normalize()
        };
        // where the face shows `p` to an eye at `eye`: the path's length is
        // stationary there (Newton's steps from `guess`)
        let shows = |h: Face, eye: DVec3, p: DVec3, guess: DVec2| {
            let path = |u: DVec2| (eye - at(h, u)).length() + (p - at(h, u)).length();
            let slope = |u: DVec2| {
                let e = 1e-6;
                DVec2::new(
                    (path(u + DVec2::X * e) - path(u - DVec2::X * e)) / (2.0 * e),
                    (path(u + DVec2::Y * e) - path(u - DVec2::Y * e)) / (2.0 * e),
                )
            };
            let mut u = guess;
            for _ in 0..80 {
                let e = 1e-5;
                let turn = DMat2::from_cols(
                    (slope(u + DVec2::X * e) - slope(u - DVec2::X * e)) / (2.0 * e),
                    (slope(u + DVec2::Y * e) - slope(u - DVec2::Y * e)) / (2.0 * e),
                );
                let step = turn.inverse() * slope(u);
                u -= step;
                if step.length() < 1e-12 {
                    break;
                }
            }
            u
        };
        // rt_reflect.wgsl `image_back`: a point last frame's eye, `moved`
        // from this one's, saw the reflection through, from the surface's
        // point. `shape`: how the normal turns along `t`, along `b`, and
        // from one to the other (`face_shape`).
        fn image_off(face: DVec3, v: DVec3, dist: f64, reach: f64, shape: DVec3, moved: DVec3) -> Option<DVec3> {
            let c = face.dot(v);
            let along = v - face * c;
            let sine = along.length();
            let t = along / sine;
            let b = face.cross(t);
            let k11 = 1.0 / reach + 2.0 * shape.x / c;
            let k22 = 1.0 / reach + 2.0 * shape.y * c;
            let k12 = 2.0 * shape.z;
            if k11 < 0.0 || k22 < 0.0 || k11 * k22 - k12 * k12 < 0.0 {
                return None;
            }
            let across = (t - v * sine) / c;
            let far = dist + moved.dot(v);
            let m = DVec2::new(moved.dot(across), moved.dot(b));
            let (a11, a12, a22) = (1.0 + far * k11, far * k12, 1.0 + far * k22);
            let y = DVec2::new(a22 * m.x - a12 * m.y, a11 * m.y - a12 * m.x) / (a11 * a22 - a12 * a12);
            let w = DVec2::new(k11 * y.x + k12 * y.y, k12 * y.x + k22 * y.y);
            Some(across * (m.x - far * w.x) + b * (m.y - far * w.y))
        }
        // How far the rule leaves the reflection from where it really was,
        // over how far the surface's own place does, at worst over eye
        // moves every way; and the same for the image taken as far behind
        // the face as the ray went, whatever the face's shape.
        let off = |h: Face, eye: DVec3, p: DVec3| -> Option<(f64, f64)> {
            let u = shows(h, eye, p, DVec2::ZERO);
            let (x, face) = (at(h, u), normal(h, u));
            let (v, dist, reach) = ((eye - x).normalize(), (eye - x).length(), (p - x).length());
            let c = face.dot(v);
            let t = (v - face * c).normalize();
            let b = face.cross(t);
            // the shape as the shader takes it: two steps on the face, the
            // normals at their ends
            let step = |du: DVec2| (at(h, u + du) - at(h, u - du), normal(h, u + du) - normal(h, u - du));
            let ((d1, n1), (d2, n2)) = (step(DVec2::X * 3e-3), step(DVec2::Y * 3e-3));
            let turns = |w: DVec3| {
                let a = DMat2::from_cols(DVec2::new(d1.dot(d1), d1.dot(d2)), DVec2::new(d1.dot(d2), d2.dot(d2))).inverse()
                    * DVec2::new(d1.dot(w), d2.dot(w));
                n1 * a.x + n2 * a.y
            };
            let shape = DVec3::new(t.dot(turns(t)), b.dot(turns(b)), 0.5 * (b.dot(turns(t)) + t.dot(turns(b))));
            let mut worst = (0.0f64, 0.0f64);
            for i in 0..12 {
                let a = f64::from(i) * 2.4;
                let moved = DVec3::new(
                    a.cos() * (0.3 + 0.1 * a).sin(),
                    a.sin() * (0.3 + 0.1 * a).sin(),
                    (0.3 + 0.1 * a).cos(),
                ) * 0.03;
                let before = eye + moved;
                let real = (at(h, shows(h, before, p, u)) - before).normalize();
                let angle = |q: DVec3| real.dot((q - before).normalize()).clamp(-1.0, 1.0).acos();
                let surface = angle(x);
                worst.0 = worst.0.max(angle(x + image_off(face, v, dist, reach, shape, moved)?) / surface);
                worst.1 = worst.1.max(angle(x - v * reach) / surface);
            }
            Some(worst)
        };
        let floor: Face = |_| 0.0;
        let ball: Face = |u| (0.09 - u.length_squared()).max(1e-9).sqrt() - 0.3;
        let bowl: Face = |u| 6.0 - (36.0 - u.length_squared()).max(1e-9).sqrt();
        let column: Face = |u| (0.25 - u.x * u.x).max(1e-9).sqrt() - 0.5;
        // a flat face: the image is exactly as far behind it as the ray went
        let (rule, plain) = off(floor, DVec3::new(0.5, -3.0, 0.4), DVec3::new(-0.2, 2.0, 2.5)).expect("a floor's image");
        assert!(rule < 1e-3 && plain < 1e-3, "{rule} {plain}");
        // a ball, a bowl seen from inside its focus, a column seen along it
        // and askew: within a twentieth of what the surface's place is off
        for (name, face, eye, p) in [
            ("ball", ball, DVec3::new(0.1, -1.0, 0.8), DVec3::new(0.3, 3.0, 1.2)),
            ("bowl", bowl, DVec3::new(0.0, -1.0, 1.2), DVec3::new(0.2, 0.8, 1.0)),
            ("column", column, DVec3::new(0.3, -2.0, 1.5), DVec3::new(0.4, 2.5, 1.3)),
            ("column askew", column, DVec3::new(-1.5, -0.4, 1.2), DVec3::new(2.0, 0.5, 1.4)),
        ] {
            let (rule, plain) = off(face, eye, p).expect(name);
            assert!(rule < 0.05, "{name}: {rule}");
            // the image as far behind the face as the ray went is further
            // off than the surface's own place on what bulges: the face's
            // shape is no refinement
            assert!(name == "bowl" || plain > 1.0, "{name}: {plain}");
        }
        // past a bowl's focus the image is before the face, upside down:
        // none behind it to read
        assert!(off(bowl, DVec3::new(0.0, -1.0, 1.2), DVec3::new(0.2, 3.0, 9.0)).is_none());

        let reflect = include_str!("shaders/rt_reflect.wgsl").replace("\r\n", "\n");
        for line in [
            "    let k11 = inverse_reach + 2.0 * shape.x / c;",
            "    let k22 = inverse_reach + 2.0 * shape.y * c;",
            "    let k12 = 2.0 * shape.z;",
            "    if (k11 < 0.0 || k22 < 0.0 || k11 * k22 - k12 * k12 < 0.0) {\n        return false;",
            "    let across = (t - v * sine) / c;",
            "    let far = dist + dot(moved, v);",
            "    let y = vec2<f32>(a22 * m.x - a12 * m.y, a11 * m.y - a12 * m.x) / (a11 * a22 - a12 * a12);",
            "    let w = vec2<f32>(k11 * y.x + k12 * y.y, k12 * y.x + k22 * y.y);",
            "    let off = across * (m.x - far * w.x) + b * (m.y - far * w.y);",
            "    *shape = vec3<f32>(dot(t, turn_t), dot(b, turn_b), 0.5 * (dot(b, turn_t) + dot(t, turn_b)));",
        ] {
            assert!(reflect.contains(line), "{line}");
        }
        let from = reflect.find("fn cs_gloss(").expect("the glossy pass");
        let gloss = &reflect[from..reflect.find("fn cs_gloss_filter(").expect("its filter")];
        // read only where the surface's history is cut short by the eye's
        // move, on a surface that stands still, and kept where it stands
        // for more frames than the surface's
        assert!(gloss.contains(
            "    if (params.indirect.z > 0.5 && !back.moving && params.camera.w > 0.5 && params.gloss.x > 0.5 && drift < most) {"
        ));
        assert!(gloss.contains("            if (min(there.count, longer) > min(k.count, held)) {"));
        assert!(gloss.contains("                let longer = drift / max(IMAGE_DOUBT, doubt + lever * abs(there.reach - near) * sure);"));
        assert_eq!(ab_of("image").map(|ab| ab.image), Ok(true));
        // a place told from this frame's eye lands where the region's own
        // coordinates put it on last frame's screen
        let prev = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.5, 0.1)
            * glam::camera::rh::view::look_at_mat4(glam::Vec3::new(10.0, 20.0, 30.0), glam::Vec3::new(12.0, 24.0, 29.0), glam::Vec3::Z);
        let (eye, before) = (glam::Vec3::new(10.2, 20.1, 30.0), glam::Vec3::new(10.0, 20.0, 30.0));
        let place = glam::Vec3::new(1.5, 3.0, -0.8);
        let through = clip_from_eye(prev, before, glam::Vec2::ZERO, (eye - before).as_dvec3()).as_mat4() * place.extend(1.0);
        let direct = prev * (eye + place).extend(1.0);
        assert!(
            (through.truncate() / through.w - direct.truncate() / direct.w).abs().max_element() < 1e-4,
            "{through} {direct}"
        );
    }

    /// A glossy pixel that lost its history in a frame that has one (a face
    /// something moved away from, the edge a turn brings in) sends the rays
    /// of a frame without any, where the frame's one ray left it a speck
    /// until its history grew: fewer as the view's own turn uncovers more,
    /// as the sun's further rays (`uncovered_rays`).
    #[test]
    fn a_glossy_pixel_that_lost_its_history_sends_a_first_frames_rays() {
        let eye = glam::Vec3::new(80.0, 100.0, 24.0);
        let turned = |by: f32| {
            let before = view_from(eye, eye + glam::Vec3::new(1.0, 0.0, 0.0));
            let now = view_from(eye, eye + glam::Vec3::new(by.cos(), by.sin(), 0.0));
            gloss_fill_rays(lights_reprojection(now, eye, glam::Vec2::ZERO, before, eye))
        };
        assert_eq!(turned(0.0), GLOSS_FIRST_RAYS);
        assert_eq!(turned(0.02), GLOSS_FIRST_RAYS);
        // half the screen new: the frame's ray alone
        assert_eq!(turned(0.8), 1);
        let between = [0.05, 0.1, 0.2, 0.4].map(turned);
        assert!(between.windows(2).all(|w| w[0] >= w[1]), "{between:?}");

        let reflect = include_str!("shaders/rt_reflect.wgsl").replace("\r\n", "\n");
        let from = reflect.find("fn cs_gloss(").expect("the glossy pass");
        let gloss = &reflect[from..reflect.find("fn cs_gloss_filter(").expect("its filter")];
        // the history is read before the rays are sent
        let read = gloss.find("    var k = gloss_kept(back, face);").expect("the history's read");
        let sent = gloss
            .find("        let seen = traced(origin, dir, dist, 1u, &first);")
            .expect("the rays");
        assert!(read < sent);
        assert!(gloss.contains(
            "    let lost = k.count <= 0.0 && params.gloss.x > 0.5;\n    if (lost) {\n        rays = max(rays, u32(params.indirect.y));\n    }"
        ));
        // its rays are those of the frames before, which it has not got:
        // the next frames' would bring it the same again
        assert!(gloss.contains("disc_point(id.xy, select(frame + i, frame - i, lost))"));
        assert_eq!(ab_of("fill").map(|ab| ab.fill), Ok(true));
    }

    /// Ray Reconstruction keeps a reflection through a move of the view by
    /// how far its ray went (Streamline's guide, 4.1.9); told nothing, it
    /// keeps it as a print on its surface.
    #[test]
    fn a_reflections_ray_tells_ray_reconstruction_how_far_it_went() {
        const HIT_FAR: f32 = 65504.0;
        // what a mirror pixel tells: nothing where it sends no ray, its
        // first hit's distance, and the furthest a half float holds for a
        // ray that meets nothing (NVIDIA's Vulkan sample, `DLSS_INF_DISTANCE`)
        fn mirror(sent: bool, t: f32) -> f32 {
            match (sent, t < 0.0) {
                (false, _) => 0.0,
                (true, true) => HIT_FAR,
                (true, false) => t,
            }
        }
        assert_eq!(mirror(false, 3.0), 0.0);
        assert_eq!(mirror(true, 3.0), 3.0);
        assert_eq!(mirror(true, -1.0), HIT_FAR);
        // a glossy pixel's rays go many ways: the mean of one over how far
        // each went, one that met nothing counting for the rays' reach. The
        // image stands that far behind the face (`image_back`), and one ray
        // that meets nothing does not send the others' image away.
        fn glossy(ts: &[f32], reach: f32) -> f32 {
            ts.len() as f32 / ts.iter().map(|t| 1.0 / mirror(true, *t).clamp(0.01, reach)).sum::<f32>()
        }
        assert!((glossy(&[2.0, 4.0], 64.0) - 8.0 / 3.0).abs() < 1e-5);
        assert!((glossy(&[2.0, 2.0, 2.0, -1.0], 512.0) - 2.66).abs() < 0.01);

        let reflect = include_str!("shaders/rt_reflect.wgsl").replace("\r\n", "\n");
        assert!(reflect.contains(&format!("const HIT_FAR: f32 = {HIT_FAR:.1};")));
        assert!(reflect.contains("@group(0) @binding(27) var out_hit: texture_storage_2d<r32float, write>;"));
        assert!(
            reflect.contains(
                "fn traced(start: vec3<f32>, toward: vec3<f32>, dist: f32, bounces: u32, first: ptr<function, f32>) -> vec4<f32> {"
            )
        );
        assert!(
            reflect.contains("            if (bounce == 0u) {\n                *first = HIT_FAR;\n                return vec4<f32>(0.0);")
        );
        assert!(reflect.contains("        if (bounce == 0u) {\n            *first = t;\n        }"));
        assert!(reflect.contains("const REACH_NEAR: f32 = 0.01;"));
        assert!(reflect.contains("        reached += 1.0 / clamp(first, REACH_NEAR, params.mode.x);"));
        // only where Ray Reconstruction reads them (`ReflectTargets::told`)
        assert!(reflect.contains("fn tell(pixel: vec2<i32>, far: f32) {\n    if (params.ab.z > 0.5) {\n        textureStore(out_hit, pixel, vec4<f32>(far, 0.0, 0.0, 0.0));"));
        // a pixel both passes shade keeps the mirror ray's own distance
        assert!(reflect.contains("    if (g.z >= TRACED_ROUGH_MAX) {\n        tell(pixel, weight / max(reach, 1e-9));\n    }"));
        let source = include_str!("rt_shadows.rs").replace("\r\n", "\n");
        assert!(source.contains("if rt.told && !ab_guide_off() { 1.0 } else { 0.0 },"));
        assert_eq!(ab_of("guide").map(|ab| ab.guide), Ok(true));
        assert_eq!(ab_of("turn").map(|ab| ab.guide), Ok(false));

        let guides = include_str!("shaders/dlss_guides.wgsl").replace("\r\n", "\n");
        assert!(guides.contains("@group(0) @binding(7) var hit_tex: texture_2d<f32>;"));
        assert!(guides.contains("    @location(3) hit: vec4<f32>,"));
    }

    // A ray from a face turned from the light meets the faces from both
    // sides (rt_common.wgsl `shadows_at`). A one-sided face met from the side
    // the other rays' culling leaves out casts nothing by itself, as for
    // them (#3895): the wall of a sky dome seen from inside, whose turned
    // facets came out dark whole. It is the way into something, though, and
    // makes a caster of the rounding met behind it (the arm beside a
    // crease). The sun's and the lamps' rays both start that count, and
    // `AURORA_RT_AB`'s `facet` takes the rule out.
    #[test]
    fn a_turned_faces_ray_passes_what_the_culling_leaves_out() {
        let common = include_str!("shaders/rt_common.wgsl").replace("\r\n", "\n");
        let sun = include_str!("shaders/rt_sun_ray.wgsl");
        let lamps = include_str!("shaders/rt_lights.wgsl");
        // (a rounding the culling leaves out goes by, another is a way out;
        // a one-sided face it leaves out goes by where its smooth normal
        // looks at the light, and is a way in where it does not)
        assert!(common.contains("kind = select(3u, 1u, left_out || !facet_rule());"));
        assert!(common.contains("} else if (left_out && facet_rule() && !two_sided(h.record)) {"));
        assert!(common.contains("kind = select(2u, 1u, s.back);"));
        assert!(common.contains("way.x = min(way.x, c.t);"));
        assert!(common.contains("way.y = max(way.y, c.t);"));
        assert!(common.contains("return way.x < way.y;"));
        // (the mask is read in one place: what the rule adds is paid by
        // the rays that do not take it)
        assert_eq!(common.matches("if (kind == 1u || masked_out(h.record, s.uv)) {").count(), 1);
        // (no such face stops the ray by its smooth normal, the pixel's
        // own included: the shading darkens a pixel turned from the light,
        // and the face met first may be a shell's beside the pixel's own)
        assert!(!common.contains("c.t <= way.z"));
        // (nor does the pixel's own face end the ray, however far turned:
        // the mask is also read by what lies on the pixel with a normal of
        // its own, a layer of clouds before a dome's backdrop, and says
        // what is cast, not how the pixel is turned)
        assert!(
            common
                .contains("    if (kind == 3u) {\n        way.y = max(way.y, c.t);\n    } else {\n        way.x = min(way.x, c.t);\n    }")
        );
        assert!(!common.contains("way.z &&"));
        assert_eq!(ab_of("lying").map(|ab| (ab.lying, ab.facet)), Ok((true, false)));
        // (the sun's rays alone, and each hands the rule back as it ends)
        assert_eq!(sun.matches("turned_ray_starts();").count(), 1);
        assert_eq!(sun.matches("turned_ray_ends();").count(), 1);
        assert!(common.contains("return way.z > 0.0 && (tex_clock.w & 2u) == 0u;"));
        assert!(!lamps.contains("turned_ray_starts"));
        assert_eq!(ab_of("facet").map(|ab| (ab.facet, ab.own)), Ok((true, false)));
    }

    // A hit's normal is placed as the view places a vertex's (object.wgsl
    // `cofactor`). By the matrix itself, the normal of a face scaled
    // unevenly leans along its longer sides: a hit on a flattened dome or a
    // stretched mesh was shaded, and sorted front from back, by a normal the
    // picture does not have. `AURORA_RT_AB`'s `normal` puts the matrix back.
    #[test]
    fn a_hits_normal_is_placed_as_the_views() {
        let common = include_str!("shaders/rt_common.wgsl");
        assert!(common.contains("fn placed_normal(m: mat4x4<f32>, n: vec3<f32>) -> vec3<f32> {"));
        assert!(common.contains("return cross(b, c) * n.x + cross(c, a) * n.y + cross(a, b) * n.z;"));
        assert!(include_str!("shaders/object.wgsl").contains("return mat3x3<f32>(cross(b, c), cross(c, a), cross(a, b));"));
        assert!(
            common
                .contains("let world_n = select(placed_normal(m, local_n), (m * vec4<f32>(local_n, 0.0)).xyz, (tex_clock.w & 4u) != 0u);")
        );
        assert_eq!(ab_of("normal").map(|ab| (ab.normal, ab.facet)), Ok((true, false)));
    }

    // A pane of glass lying near a surface casts a share of its shadow on it,
    // growing with how far off it lies and how much it is turned from it: none
    // within the shadow maps' biases, all from twice as far. A yes or a no at
    // that distance drew the facets of a sky dome whose layer of clouds hangs
    // about that far before its backdrop: dark lines along their edges, and
    // blocks that came and went (2026-12-13, grid). `AURORA_RT_AB`'s `layer`
    // puts the yes or no back.
    #[test]
    fn a_pane_near_a_surface_casts_a_share_of_its_shadow() {
        let view = include_str!("shaders/rt_view.wgsl");
        assert!(
            view.contains("fn layer_passes(c: RayIntersection, posed: bool, dir: vec3<f32>, flat: vec3<f32>, lying: f32) -> vec4<f32> {")
        );
        // how far off the pane lies is measured from the pane's own smooth
        // face, which no facet of the surface under it breaks
        assert!(view.contains("let off = c.t * abs(dot(s.normal, dir));"));
        assert!(view.contains("near = 1.0 - smoothstep(height, 2.0 * height, off);"));
        assert!(view.contains("along = smoothstep(LAYER_TURN_CLEAR, LAYER_TURN, abs(dot(s.normal, flat)));"));
        assert!(view.contains("casts = 1.0 - near * along;"));
        assert!(view.contains("return vec4<f32>(mix(vec3<f32>(1.0), leaves, casts), casts);"));
        assert!(include_str!("shaders/rt_common.wgsl").contains("fn pane_leaves(record: u32, uv: vec2<f32>) -> vec3<f32> {"));
        let sun = include_str!("shaders/rt_sun_ray.wgsl");
        // the ray's own panes and the two levels of the glass's own ray
        assert_eq!(sun.matches("layer_passes(c, ").count(), 3);
        assert_eq!(sun.matches("glass_passes(c").count(), 0);
        assert_eq!(ab_of("layer").map(|ab| (ab.layer, ab.facet)), Ok((true, false)));
    }

    // A layer lying on a surface is met from behind by the ray that leaves
    // the surface: a sheet of foam on the sand, a stocking on a leg. A face
    // drawn from one side and met from its front is a way into what it
    // closes, and casts. Taken for a layer from either side, the skin of a
    // worn mesh body (alpha-masked under its bakes, and met from both sides)
    // let a grazing ray through the low swell of skin it crossed, as far as
    // that skin was turned like the facet the ray left: a saw-toothed edge
    // to the shadow down the body's side (the demo's mesh body, its skin
    // masked).
    // `AURORA_RT_AB`'s `fold` puts either side back.
    #[test]
    fn a_masked_face_met_from_its_front_is_no_layer_lying_on_the_surface() {
        let view = include_str!("shaders/rt_view.wgsl").replace("\r\n", "\n");
        // (a face drawn from both sides has no front to enter by, and the
        // rule is asked before the face's surface is read)
        assert!(view.contains(
            "    if (c.front_face && !two_sided(h.record) && (tex_clock.w & 16u) == 0u) {\n        return false;\n    }\n    let s = surface_at("
        ));
        assert!(view.contains("return abs(dot(s.normal, flat)) > LAYER_TURN;"));
        // (the sun's rays alone weigh the masked faces by it)
        assert_eq!(
            include_str!("shaders/rt_sun_ray.wgsl")
                .matches("lies_on(c, posed, dir, flat, lying)")
                .count(),
            1
        );
        assert_eq!(ab_of("fold").map(|ab| (ab.fold, ab.layer)), Ok((true, false)));
        assert_eq!(ab_of("fold+layer").map(|ab| (ab.fold, ab.layer)), Ok((true, true)));
        assert_eq!(ab_of("pane").map(|ab| (ab.pane, ab.layer)), Ok((true, false)));
        assert_eq!(ab_of("steep").map(|ab| (ab.steep, ab.gap)), Ok((true, false)));
    }

    /// rt_view.wgsl's normal and ray start (`normal_at`, `ray_origin`) at a
    /// pixel of what `scene` draws, as a rule for `blend_tests::evaluate`:
    /// v.xy the pixel, v.zw `scene`'s own. `scene` is the body of a function
    /// of the pixel `q`, `way` from the eye through it and `along` that way's
    /// part of the view's axis, giving the depth (0: the sky). `gives` is
    /// what the rule returns, of `here` the pixel's place from the eye, `n`
    /// its normal, `start` its rays' and `lift`; `before`: with `gap` out.
    fn depths_rule(scene: &str, gives: &str, before: bool) -> String {
        let view = include_str!("shaders/rt_view.wgsl").replace("\r\n", "\n");
        let from = view.find("fn from_eye(").expect("from_eye");
        let to = view
            .find("// How far along a ray from a pixel the layers")
            .expect("the layers' reach");
        let read = "textureLoad(depth_tex, clamp(pixel, vec2<i32>(0), size - vec2<i32>(1)), 0)";
        assert_eq!(view[from..to].matches(read).count(), 1, "depth_at reads the depth once");
        let look = glam::Vec3::new(0.97, 0.0, -0.24);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, GAP_SCREEN[0] / GAP_SCREEN[1], 0.1);
        let view_at = glam::camera::rh::view::look_at_mat4(GAP_EYE, GAP_EYE + look, glam::Vec3::Z);
        let world_from_clip = (proj * view_at).inverse();
        let columns: Vec<String> = world_from_clip.to_cols_array().iter().map(|v| format!("{v:?}")).collect();
        format!(
            "struct Params {{ world_from_clip: mat4x4<f32>, camera: vec4<f32>, screen: vec4<f32> }}
var<private> params: Params;
var<private> tex_clock: vec4<u32>;
var<private> given: vec4<i32>;
fn scene_depth(q: vec2<i32>) -> f32 {{
    let way = from_eye(q, 0.05);
    let along = dot(way, normalize(vec3<f32>(0.97, 0.0, -0.24)));
    {scene}
}}
{}
fn rule(v: vec4<f32>) -> f32 {{
    params.world_from_clip = mat4x4<f32>({});
    params.camera = vec4<f32>({:?}, {:?}, {:?}, {:?});
    params.screen = vec4<f32>({:?}, {:?}, {:?}, {:?});
    given = vec4<i32>(v);
    let depth = scene_depth(given.xy);
    if (depth <= 0.0) {{ return -9.0; }}
    let here = from_eye(given.xy, depth);
    let n = normal_at(given.xy, depth);
    let lift = ray_lift(length(here));
    let start = ray_origin(params.camera.xyz + here, n, length(here));
    {gives}
}}",
            view[from..to].replace(read, "scene_depth(pixel)"),
            columns.join(", "),
            GAP_EYE.x,
            GAP_EYE.y,
            GAP_EYE.z,
            if before { 1.0 + GAP_OUT } else { 1.0 },
            GAP_SCREEN[0],
            GAP_SCREEN[1],
            1.0 / GAP_SCREEN[0],
            1.0 / GAP_SCREEN[1],
        )
    }

    /// For [`depths_rule`]: a level floor seen between leaves close to the
    /// eye. v.z is how many more pixels show the floor to the pixel's left
    /// and right, v.w above and below it (a + 3 b, each 0 to 2); a leaf hides
    /// it everywhere else, 2 m from the eye and up to half as far again.
    const LEAVES: &str = "let o = q - given.xy;
    let floor_there = o.x >= -(given.z % 3) && o.x <= given.z / 3 && o.y >= -(given.w % 3) && o.y <= given.w / 3;
    var h = u32(q.x / 2) * 73856093u ^ u32(q.y / 2) * 19349663u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    let leaf = 2.0 + f32((h ^ (h >> 16u)) % 1000u) / 1000.0;
    return 0.1 / select(leaf, params.camera.z / -way.z * along, floor_there && way.z < 0.0);";

    /// For [`depths_rule`]: a ball v.z cm wide, 3 m from the eye in the
    /// middle of the view, before the sky.
    const BALL: &str = "let axis = normalize(vec3<f32>(0.97, 0.0, -0.24));
    let dir = normalize(way);
    let r = f32(given.z) * 0.005;
    let b = dot(dir, axis) * 3.0;
    let inside = r * r - (9.0 - b * b);
    if (inside <= 0.0) { return 0.0; }
    return 0.1 / ((b - sqrt(inside)) * dot(dir, axis));";

    /// [`depths_rule`]'s eye over the floor (m) and its screen (pixels).
    const GAP_EYE: glam::Vec3 = glam::Vec3::new(0.0, 0.0, 1.9);
    const GAP_SCREEN: [f32; 2] = [1067.0, 667.0];

    // A pixel's normal is read from the depths beside it. Where the view
    // goes past a tree close to the eye, the ground shows in the gaps
    // between its needles a pixel or two at a time, and what stands beside
    // such a pixel is a leaf metres nearer. The normal then came from the
    // leaf's place and the ground's, and the pixel's rays started under the
    // ground, where every one is stopped: no sky, no sun, no moon. The
    // pixel kept that for as long as its history lasts, and once the tree
    // was past, the ground showed a dark dot in the place of each gap
    // (2026-12-21, grid).
    #[test]
    fn a_floor_seen_between_leaves_starts_its_rays_over_itself() {
        let sides = |least: i32| {
            (0..9).flat_map(move |x| (0..9).map(move |y| (x, y))).filter(move |(x, y)| {
                let told = |s: i32| s % 3 >= least || s / 3 >= least || (least == 1 && s % 3 >= 1 && s / 3 >= 1);
                least == 0 || (told(*x) && told(*y))
            })
        };
        let pixels = |least: i32| -> Vec<[f32; 4]> {
            (0..12)
                .flat_map(|x| (0..12).map(move |y| (40 + x * 89, 330 + y * 27)))
                .flat_map(|(x, y)| sides(least).map(move |(a, b)| [x as f32, y as f32, a as f32, b as f32]))
                .collect()
        };
        let every = pixels(0);
        let Some(starts) = crate::blend_tests::evaluate(&depths_rule(LEAVES, "return start.z / lift;", false), &every) else {
            return;
        };
        let under = starts.iter().filter(|start| **start <= 0.0).count();
        // (a leaf's two pixels line up with the floor by chance now and then)
        assert!(
            under * 1000 <= every.len(),
            "of {} pixels, {under} start their rays under the floor",
            every.len()
        );
        // two pixels of the floor on a side of each axis tell its normal
        let told = pixels(2);
        let normals = crate::blend_tests::evaluate(&depths_rule(LEAVES, "return n.z;", false), &told).expect("a GPU, as above");
        let off = normals.iter().filter(|up| **up < 0.999).count();
        assert_eq!(off, 0, "of {} pixels, these lost the floor's normal", told.len());
    }

    // The outline of a round thing turns from the eye by more from one pixel
    // to the next the nearer it is: its neighbours are the same surface
    // still, and its normal stays read from them (`STEP_BEND`), no further
    // from the ball's own than before `gap`.
    #[test]
    fn a_balls_outline_keeps_its_normal() {
        for wide in [8, 30, 70] {
            let pixels: Vec<[f32; 4]> = (0..160)
                .flat_map(|x| (0..160).map(move |y| [(453 + x) as f32, (253 + y) as f32, wide as f32, 0.0]))
                .collect();
            let lean = "let own = normalize(here - 3.0 * normalize(vec3<f32>(0.97, 0.0, -0.24)));
    return degrees(acos(clamp(dot(n, own), -1.0, 1.0)));";
            let Some(now) = crate::blend_tests::evaluate(&depths_rule(BALL, lean, false), &pixels) else {
                return;
            };
            let before = crate::blend_tests::evaluate(&depths_rule(BALL, lean, true), &pixels).expect("a GPU, as above");
            let ball: Vec<(f32, f32)> = now.iter().copied().zip(before).filter(|(now, _)| *now >= 0.0).collect();
            assert!(ball.len() > 100, "{wide} cm: {} pixels", ball.len());
            let worse = ball.iter().filter(|(now, before)| *now > before + 3.0).count();
            assert!(
                worse * 200 <= ball.len(),
                "{wide} cm: of {} pixels, {worse} lean further from the ball's normal",
                ball.len()
            );
        }
    }

    /// The light of a lit road on the back of a vehicle that drives `step` a
    /// frame away from it (0.5: half of what the back faces is road), as
    /// rt_gi.wgsl's trace passes its picks from frame to frame, the mean of
    /// many pixels; the view goes along, 8 m behind.
    /// With `stops`, it drives 24 frames and rolls out as it is drawn to
    /// (world/motion.rs `drawable_step`), and each pixel gives the most light
    /// it had from then on.
    fn road_on_a_back(step: f32, front: bool, ends: f32) -> Option<Vec<f32>> {
        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        let history = include_str!("shaders/rt_history.wgsl").replace("\r\n", "\n");
        let own = |name: &str| crate::blend_tests::shader_function(&gi, name, &[]);
        for line in [
            "seat = seat_then(q, guide.z, seat_n);",
            "let stood = select(origin, seat, reseated);",
            "if (part(PART_WAKE) && (back.moving || any(step_of(world) != vec3<f32>(0.0)))) {",
            "w *= f32(there) * moved_share(was.hit, was.normal, f32(rays), old, stood + rides, seat_n, origin, n).y;",
            "sum *= moved_share(pick.hit, pick.normal, f32(rays), young, stood + goes, seat_n, origin, n).x;",
            // (the numbers the rule below copies)
            "const JACOBIAN_MAX: f32 = 4.0;",
            "const MOVED_AGES: vec4<f32> = vec4<f32>(0.0, 3.0, 7.0, 15.0);",
        ] {
            assert_eq!(gi.matches(line).count(), 1, "{line}");
        }
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1);
        let look = if front { glam::Vec3::NEG_X } else { glam::Vec3::X };
        let from_clip = (proj * glam::camera::rh::view::look_at_mat4(glam::Vec3::ZERO, look, glam::Vec3::Z)).inverse();
        let columns: Vec<String> = from_clip.to_cols_array().iter().map(|v| format!("{v:?}")).collect();
        let rule = format!(
            "const PI: f32 = 3.14159265;
const JACOBIAN_MAX: f32 = 4.0;
const WEIGHT_MAX: f32 = 1.0e4;
const MOVED_AGES: vec4<f32> = vec4<f32>(0.0, 3.0, 7.0, 15.0);
fn luma(c: vec3<f32>) -> f32 {{ return c.x; }}
struct Params {{ mode: vec4<f32>, screen: vec4<f32>, prev_camera: vec4<f32>, prev_eye_from_clip: mat4x4<f32> }}
struct Pick {{ hit: vec3<f32>, normal: vec3<f32>, light: vec3<f32>, weight: f32, rays: f32 }}
var<private> params: Params;
var<private> guide: vec4<f32>;
var<private> seed: u32;
fn grid_step() -> i32 {{ return 2; }}
fn ray_lift(dist: f32) -> f32 {{ return 0.001 + 0.0005 * dist; }}
fn toss() -> f32 {{
    seed = seed * 747796405u + 2891336453u;
    let w = ((seed >> ((seed >> 28u) + 4u)) ^ seed) * 277803737u;
    return f32(((w >> 22u) ^ w) >> 8u) / 16777216.0;
}}
{}{}{}{}{}
fn rule(v: vec4<f32>) -> f32 {{
    seed = u32(v.x) * 7919u + u32(v.y) * 104729u + 17u;
    params.mode = vec4<f32>(64.0, 0.0, 0.0, 1.0);
    params.screen = vec4<f32>(1600.0, 1000.0, 1.0 / 1600.0, 1.0 / 1000.0);
    params.prev_eye_from_clip = mat4x4<f32>({});
    let n = vec3<f32>({:?}, 0.0, 0.0);
    guide = vec4<f32>(pack_normal(n), 8.0, 0.0);
    var was = Pick(vec3<f32>(0.0), vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0), 0.0, 0.0);
    var light = 0.0;
    var most = 0.0;
    var gone = 0.0;
    var step = v.z;
    for (var frame = 0u; frame < 64u; frame++) {{
        if (v.w > 1.5 && frame >= 24u) {{ step *= 0.825; }}
        gone += step;
        let moved = step >= 2.0e-4;
        let here = vec3<f32>(100.0 + gone, 50.0, 21.0);
        params.prev_camera = vec4<f32>(here - vec3<f32>(step, 0.0, 0.0) + n * 8.0, 1.0);
        let origin = here + n * ray_lift(8.0);
        let dir = cosine_dir(n, vec2<f32>(toss(), toss()));
        var pick = Pick(vec3<f32>(0.0), vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0), 0.0, 1.0);
        let seat = seat_then(vec2<i32>(400, 250), guide.z, unpack_normal(guide.xy));
        var sum = 0.0;
        if (dir.z < 0.0 && dir.z * 64.0 < -1.0) {{
            pick.hit = origin - dir * (origin.z - 20.0) / dir.z;
            sum = 1.0;
        }}
        if (was.rays > 0.0) {{
            was.rays = min(was.rays, select(20.0, 8.0, step > 0.014));
            var w = worth(was.light, was.hit, origin, n) * was.weight * was.rays;
            if (moved) {{
                w *= moved_share(was.hit, was.normal, 1.0, was.rays, seat, n, origin, n).y;
                if (sum > 0.0) {{ sum *= moved_share(pick.hit, pick.normal, 1.0, was.rays, seat, n, origin, n).x; }}
            }}
            sum += w;
            pick.rays += was.rays;
            if (w > 0.0 && toss() * sum < w) {{ pick.hit = was.hit; }}
        }}
        let p = worth(pick.light, pick.hit, origin, n);
        pick.weight = select(0.0, sum / (pick.rays * p), p > 0.0);
        if (frame >= 16u) {{ light += p * pick.weight / 48.0; }}
        if (frame >= 24u) {{ most = max(most, p * pick.weight); }}
        was = pick;
    }}
    return select(light, most, v.w > 0.5);
}}",
            own("carried"),
            own("seat_then"),
            own("worth") + &own("moved_share") + &own("drawn_from"),
            own("cosine_dir"),
            [("pack_normal", history.as_str()), ("unpack_normal", gi.as_str())]
                .map(|(name, source)| crate::blend_tests::shader_function(source, name, &[]))
                .concat(),
            columns.join(", "),
            if front { 1.0 } else { -1.0 },
        );
        let pixels: Vec<[f32; 4]> = (0..16384).map(|i| [(i % 128) as f32, (i / 128) as f32, step, ends]).collect();
        crate::blend_tests::evaluate(&rule, &pixels)
    }

    /// A vehicle's back is lit by the road behind it as at rest, whatever
    /// its speed, and so is its front by the road ahead: the hits of the
    /// frames before stay where they were, further from the one and nearer
    /// to the other.
    #[test]
    fn a_body_that_drives_keeps_the_light_of_its_road_gpu() {
        let mean = |lit: Vec<f32>| lit.iter().sum::<f32>() / lit.len() as f32;
        let Some(still) = road_on_a_back(0.0, false, 0.0).map(mean) else {
            return;
        };
        assert!((still - 0.5).abs() < 0.02, "{still}");
        for step in [0.05, 0.25, 0.5, 1.0] {
            for front in [false, true] {
                let lit = road_on_a_back(step, front, 0.0).map(mean).expect("a GPU, as above");
                assert!((lit - 0.5).abs() < 0.025, "{step} m a frame, front {front}: {lit}");
            }
        }
    }

    /// A vehicle lights the road it leaves behind as it does at rest: the
    /// hits on it go along with it. The road 4 m behind a back 2.5 m wide
    /// and high that drives `v.z` a frame, all it sees as bright: what it
    /// receives over what it would at rest, the mean of 24 frames.
    #[test]
    fn a_body_that_drives_lights_the_road_behind_it_gpu() {
        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        let own = |name: &str| crate::blend_tests::shader_function(&gi, name, &[]);
        let constant = |name: &str| {
            gi.lines()
                .find(|l| l.starts_with(&format!("const {name}: ")))
                .unwrap_or_else(|| panic!("{name}"))
        };
        let constants = ["FOLLOW", "MOVERS", "ON_MOVER", "JACOBIAN_MAX", "MOVED_AGES"]
            .map(constant)
            .join("\n");
        let rule = format!(
            "const PI: f32 = 3.14159265;
{constants}
struct Params {{ mode: vec4<f32>, changes: vec4<f32>, movers: array<vec4<f32>, 24> }}
var<private> params: Params;
var<private> seed: u32;
fn toss() -> f32 {{
    seed = seed * 747796405u + 2891336453u;
    let w = ((seed >> ((seed >> 28u) + 4u)) ^ seed) * 277803737u;
    return f32(((w >> 22u) ^ w) >> 8u) / 16777216.0;
}}
{}
// how far along `dir` from the road the back at `back` stands, or -1
fn meets(dir: vec3<f32>, back: f32) -> f32 {{
    if (dir.x <= 1e-4) {{ return -1.0; }}
    let t = back / dir.x;
    let at = dir * t;
    return select(-1.0, t, abs(at.y) < 1.25 && at.z > 0.5 && at.z < 3.0);
}}
fn rule(v: vec4<f32>) -> f32 {{
    seed = u32(v.x) * 7919u + u32(v.y) * 104729u + 17u;
    let up = vec3<f32>(0.0, 0.0, 1.0);
    let facing = vec3<f32>(-1.0, 0.0, 0.0);
    params.mode = vec4<f32>(200.0, 0.0, 0.0, 1.0);
    params.changes = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    params.movers[1] = vec4<f32>(3.0, 1.25, 1.25, 2.5);
    params.movers[2] = vec4<f32>(1.0, 0.0, 0.0, 0.0);
    var hit = vec3<f32>(0.0);
    var on_back = false;
    var weight = 0.0;
    var rays = 0.0;
    var light = 0.0;
    for (var frame = 0u; frame < 88u; frame++) {{
        // (it stands 4 m away until the history is whole)
        let step = select(0.0, v.z, frame >= 64u);
        let back = 4.0 + step * f32(max(frame, 63u) - 63u);
        params.movers[0] = vec4<f32>(back + 3.0, 0.0, 1.75, step);
        let dir = cosine_dir(up, vec2<f32>(toss(), toss()));
        let t = meets(dir, back);
        var sum = 1.0;
        var count = 1.0;
        var chosen = dir * select(30.0, t, t > 0.0);
        var chosen_back = t > 0.0;
        if (rays > 0.0) {{
            rays = min(rays, 20.0);
            var there = true;
            var shares = vec2<f32>(1.0);
            if (on_back) {{
                let rides = step_since(hit);
                let to = hit + rides;
                let at = meets(normalize(to), back);
                there = at > 0.0 && abs(at - length(to)) < FOLLOW;
                hit = to;
                if (any(rides != vec3<f32>(0.0))) {{ shares.y = moved_share(hit, facing, 1.0, rays, rides, up, vec3<f32>(0.0), up).y; }}
            }}
            let goes = step_of(chosen);
            if (chosen_back && any(goes != vec3<f32>(0.0))) {{
                shares.x = moved_share(chosen, facing, 1.0, rays, goes, up, vec3<f32>(0.0), up).x;
            }}
            {{
                let w = max(normalize(hit).z, 0.0) / PI * weight * rays * f32(there) * shares.y;
                sum *= shares.x;
                sum += w;
                count += rays;
                if (toss() * sum < w) {{ chosen = hit; chosen_back = on_back; }}
            }}
        }}
        hit = chosen;
        on_back = chosen_back;
        rays = count;
        let p = max(normalize(hit).z, 0.0) / PI;
        weight = select(0.0, sum / (count * p), p > 0.0);
        // (what comes off the back alone)
        if (frame >= 64u && on_back) {{ light += p * weight / 24.0; }}
        if (frame >= 64u) {{
            var held = 0.0;
            for (var i = 0u; i < 8u; i++) {{ if (meets(cosine_dir(up, vec2<f32>(toss(), toss())), back) > 0.0) {{ held += 0.125; }} }}
            light -= v.w * held / 24.0;
        }}
    }}
    return light;
}}",
            ["cosine_dir", "step_of", "step_since", "moved_share", "drawn_from", "carried"]
                .map(own)
                .concat(),
        );
        let lit = |step: f32, less: f32| {
            let pixels: Vec<[f32; 4]> = (0..16384).map(|i| [(i % 128) as f32, (i / 128) as f32, step, less]).collect();
            let lit = crate::blend_tests::evaluate(&rule, &pixels)?;
            Some(lit.iter().sum::<f32>() / lit.len() as f32)
        };
        for step in [0.0, 0.05, 0.25, 0.5, 1.0] {
            let Some(comes) = lit(step, 0.0) else {
                return;
            };
            // (what it should: as many rays as see the back)
            let due = comes - lit(step, 1.0).expect("a GPU, as above");
            assert!((comes / due - 1.0).abs() < 0.1, "{step} m a frame: {comes} of {due}");
        }
    }

    /// The road under and behind a vehicle takes the light of the place it
    /// shows it now: its underside is dark but near its rear, 0.5 m over the
    /// road, and drives over it. A hit kept its way, and slid towards the
    /// rear with the light of where it had been: the road behind a bus was a
    /// twentieth darker than at rest from 15 m/s on. What it receives over
    /// what as many rays bring by themselves, while the rear goes from 1.5 m
    /// before it to where nothing comes from it.
    #[test]
    fn the_road_takes_the_light_of_the_place_a_vehicle_shows_it_gpu() {
        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        let own = |name: &str| crate::blend_tests::shader_function(&gi, name, &[]);
        for line in [
            "rides = step_since(was.hit);",
            "at = follows(origin, was.hit + rides, any(rides != vec3<f32>(0.0)));",
            "w *= f32(there) * moved_share(was.hit, was.normal, f32(rays), old, stood + rides, seat_n, origin, n).y;",
            "sum *= moved_share(pick.hit, pick.normal, f32(rays), young, stood + goes, seat_n, origin, n).x;",
        ] {
            assert_eq!(gi.matches(line).count(), 1, "{line}");
        }
        let constant = |name: &str| {
            gi.lines()
                .find(|l| l.starts_with(&format!("const {name}: ")))
                .unwrap_or_else(|| panic!("{name}"))
        };
        let rule = format!(
            "const PI: f32 = 3.14159265;
{}
struct Params {{ mode: vec4<f32>, changes: vec4<f32>, movers: array<vec4<f32>, 24> }}
var<private> params: Params;
var<private> seed: u32;
fn toss() -> f32 {{
    seed = seed * 747796405u + 2891336453u;
    let w = ((seed >> ((seed >> 28u) + 4u)) ^ seed) * 277803737u;
    return f32(((w >> 22u) ^ w) >> 8u) / 16777216.0;
}}
{}
// how far along `dir` the underside is, its rear at `rear`, or -1
fn under(dir: vec3<f32>, rear: f32) -> f32 {{
    if (dir.z <= 1e-3) {{ return -1.0; }}
    let at = dir * (0.5 / dir.z);
    return select(-1.0, 0.5 / dir.z, abs(at.y) < 1.25 && at.x > rear && at.x < rear + 6.0);
}}
fn glow(hit: vec3<f32>, rear: f32) -> f32 {{ return exp(-2.0 * max(hit.x - rear, 0.0)); }}
fn rule(v: vec4<f32>) -> f32 {{
    seed = u32(v.x) * 7919u + u32(v.y) * 104729u + 17u;
    let up = vec3<f32>(0.0, 0.0, 1.0);
    let down = -up;
    params.mode = vec4<f32>(200.0, 0.0, 0.0, 1.0);
    params.changes = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    params.movers[1] = vec4<f32>(3.0, 1.25, 1.25, 3.3);
    params.movers[2] = vec4<f32>(1.0, 0.0, 0.0, 0.0);
    var hit = vec3<f32>(0.0);
    var on_it = false;
    var weight = 0.0;
    var rays = 0.0;
    var light = 0.0;
    var got = 0.0;
    let frames = u32(4.0 / v.z);
    for (var frame = 0u; frame < 32u + frames; frame++) {{
        // (it drives before it is looked at, as long as a history is)
        let rear = -1.5 + v.z * (f32(frame) - 32.0);
        params.movers[0] = vec4<f32>(rear + 3.0, 0.0, 1.75, v.z);
        let dir = cosine_dir(up, vec2<f32>(toss(), toss()));
        let t = under(dir, rear);
        var chosen = dir * max(t, 0.0);
        let bright = select(0.0, glow(chosen, rear), t > 0.0);
        if (v.w > 0.5) {{
            if (frame >= 32u) {{ got += bright; }}
            continue;
        }}
        var sum = bright;
        var count = 1.0;
        if (rays > 0.0) {{
            var there = true;
            var stood = vec3<f32>(0.0);
            if (on_it) {{
                let ride = step_since(hit);
                hit += ride;
                there = under(normalize(hit), rear) > 0.0;
                stood = ride;
            }}
            if (there || on_it) {{
                rays = min(rays, 20.0);
                var w = max(normalize(hit).z, 0.0) / PI * light * weight * rays;
                if (on_it) {{ w *= f32(there) * moved_share(hit, down, 1.0, rays, stood, up, vec3<f32>(0.0), up).y; }}
                if (t > 0.0) {{ sum *= moved_share(chosen, down, 1.0, rays, step_of(chosen), up, vec3<f32>(0.0), up).x; }}
                sum += w;
                count += rays;
                if (toss() * sum < w) {{ chosen = hit; }} else {{ light = bright; on_it = t > 0.0; }}
            }} else {{
                light = bright;
                on_it = t > 0.0;
            }}
        }} else {{
            light = bright;
            on_it = t > 0.0;
        }}
        hit = chosen;
        rays = count;
        let p = select(0.0, max(normalize(hit).z, 0.0) / PI * light, on_it);
        weight = select(0.0, sum / (count * p), p > 0.0);
        if (frame >= 32u) {{ got += p * weight; }}
    }}
    return got * v.z;
}}",
            ["MOVERS", "ON_MOVER", "JACOBIAN_MAX", "MOVED_AGES"].map(constant).join("\n"),
            ["cosine_dir", "step_of", "step_since", "moved_share", "drawn_from", "carried"]
                .map(own)
                .concat(),
        );
        let received = |step: f32, plain: f32| {
            let pixels: Vec<[f32; 4]> = (0..49152).map(|i| [(i % 256) as f32, (i / 256) as f32, step, plain]).collect();
            let got = crate::blend_tests::evaluate(&rule, &pixels)?;
            Some(got.iter().sum::<f32>() / got.len() as f32)
        };
        for step in [0.05, 0.25, 0.5, 1.0] {
            let Some(comes) = received(step, 0.0) else {
                return;
            };
            let due = received(step, 1.0).expect("a GPU, as above");
            assert!((comes / due - 1.0).abs() < 0.03, "{step} m a frame: {comes} of {due}");
        }
    }

    /// Beside a lamp that moves a surface receives what it does with no
    /// memory, however bright the lamp's own light is among what its rays
    /// meet: a hit whose light changed is left to this frame's rays
    /// (rt_gi.wgsl `rays_for`), and the others are shared with those kept.
    /// Let go with all the rays it stood for, the bright hits went and the
    /// dark ones stayed, and each pixel kept the dark: the back of a
    /// vehicle that drove at night under its own lamps lost a third of the
    /// light the road sends it.
    #[test]
    fn rt_gi_the_hits_a_moving_lamp_lights_count_as_much_as_the_others_gpu() {
        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        for line in [
            "old = rays_for(was.hit, was.rays, longest);",
            "young = rays_for(pick.hit, was.rays, longest);",
            "w *= counted(f32(rays), was.rays, old);",
            "sum *= counted(f32(rays), was.rays, young);",
        ] {
            assert_eq!(gi.matches(line).count(), 1, "{line}");
        }
        let own = |name: &str| {
            let from = gi.find(&format!("\nfn {name}(")).unwrap_or_else(|| panic!("{name}"));
            let to = from + gi[from..].find("\n}\n").expect("its end") + 3;
            gi[from..to].to_string()
        };
        // x of a hit: 1 where the light changed, 2 where it changes slowly,
        // 0 elsewhere; its light 6, 2 and a half; met by 2, 3 and 5 rays in ten.
        // (v.z: 1 the rule, 0 each frame's own ray, -1 the hits let go with
        // their rays)
        let rule = format!(
            "fn light_changed(p: vec3<f32>) -> bool {{ return p.x == 1.0; }}
fn lamps_fresh(p: vec3<f32>, slowest: f32) -> f32 {{ return select(slowest, 0.5, p.x == 2.0); }}
{}{}
var<private> seed: u32;
fn toss() -> f32 {{
    seed = seed * 747796405u + 2891336453u;
    let word = ((seed >> ((seed >> 28u) + 4u)) ^ seed) * 277803737u;
    return f32(((word >> 22u) ^ word) >> 8u) / 16777216.0;
}}
fn glow(kind: f32) -> f32 {{ return select(select(0.5, 2.0, kind == 2.0), 6.0, kind == 1.0); }}
fn rule(v: vec4<f32>) -> f32 {{
    seed = u32(v.x) * 1973u + u32(v.y) * 9277u + 26699u;
    var hit = 0.0;
    var weight = 0.0;
    var rays = 0.0;
    var got = 0.0;
    for (var frame = 0u; frame < 64u; frame++) {{
        let u = toss();
        var chosen = select(select(0.0, 2.0, u < 0.5), 1.0, u < 0.2);
        var sum = glow(chosen);
        var count = 1.0;
        let most = min(rays, 8.0);
        if (v.z > 0.5 && most > 0.0) {{
            let old = rays_for(vec3<f32>(hit), most, 8.0);
            let young = rays_for(vec3<f32>(chosen), most, 8.0);
            sum *= counted(1.0, most, young);
            let w = glow(hit) * weight * old * counted(1.0, most, old);
            sum += w;
            count += most;
            if (toss() * sum < w) {{ chosen = hit; }}
        }} else if (v.z < -0.5 && most > 0.0 && hit != 1.0) {{
            let old = min(most, select(8.0, 2.0, hit == 2.0));
            let w = glow(hit) * weight * old;
            sum += w;
            count += old;
            if (toss() * sum < w) {{ chosen = hit; }}
        }}
        hit = chosen;
        rays = count;
        weight = sum / (count * glow(hit));
        if (frame >= 32u) {{ got += glow(hit) * weight / 32.0; }}
    }}
    return got;
}}",
            own("rays_for"),
            own("counted"),
        );
        let received = |how: f32| {
            let pixels: Vec<[f32; 4]> = (0..49152).map(|i| [(i % 256) as f32, (i / 256) as f32, how, 0.0]).collect();
            let got = crate::blend_tests::evaluate(&rule, &pixels)?;
            Some(got.iter().sum::<f32>() / got.len() as f32)
        };
        let Some(due) = received(0.0) else {
            return;
        };
        assert!((due - 2.05).abs() < 0.02, "{due}");
        let comes = received(1.0).expect("a GPU, as above");
        assert!((comes / due - 1.0).abs() < 0.01, "{comes} of {due}");
        let let_go = received(-1.0).expect("a GPU, as above");
        assert!(let_go / due < 0.85, "the model shows the loss: {let_go} of {due}");
    }

    /// A hit on what drives takes the light last frame's picture has of it,
    /// where it was then: its back 7 m before the eye, which stands or goes
    /// along with it, met by rays from the road 4 m behind. Looked for where
    /// it is now, it was not found from 16 m/s on, and lit by the probes
    /// alone.
    /// And the road beside it is as lit as it is now: read where it is, it had
    /// the light of a place a frame's drive nearer to the vehicle.
    #[test]
    fn a_hit_on_what_drives_is_found_in_last_frames_picture_gpu() {
        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        assert_eq!(
            gi.matches("var before = seen_before(at, way, on_posed && part(PART_WAKE));")
                .count(),
            1
        );
        let own = |name: &str| crate::blend_tests::shader_function(&gi, name, &[]);
        let mut seen = own("shown_then") + &own("seen_before");
        for (read, given) in [
            ("textureLoad(depth_tex, px, 0)", "shown(px, 0.0).w"),
            ("textureLoad(scene_depth_tex, px, 0)", "shown(px, 0.0).w"),
            ("textureLoad(prev_guide, q, 0)", "guide_then(q)"),
            ("textureLoad(scene_tex, shown_at, 0).rgb", "vec3<f32>(shown(shown_at, 1.0).x)"),
            ("textureLoad(scene_tex, px, 0).rgb", "vec3<f32>(0.0)"),
        ] {
            assert!(seen.contains(read), "{read}");
            seen = seen.replace(read, given);
        }
        let rule = format!(
            "const MOVERS: u32 = 8u;
const ON_MOVER: f32 = 0.02;
const PART_FACING: u32 = 2u;
const PART_WAKE: u32 = 256u;
struct Params {{
    clip_from_world: mat4x4<f32>, scene_clip_from_world: mat4x4<f32>, scene_world_from_clip: mat4x4<f32>,
    camera: vec4<f32>, prev_camera: vec4<f32>, screen: vec4<f32>, half: vec4<f32>, scene: vec4<f32>,
    mode: vec4<f32>, grid: vec4<f32>, changes: vec4<f32>, movers: array<vec4<f32>, 24>,
}}
struct Seen {{ light: vec3<f32>, normal: vec3<f32>, seen: bool }}
var<private> params: Params;
var<private> step: f32;
fn part(p: u32) -> bool {{ return true; }}
fn grid_step() -> i32 {{ return 2; }}
fn eye(ago: f32) -> vec3<f32> {{ return select(params.camera.xyz, params.prev_camera.xyz, ago > 0.5); }}
fn along(px: vec2<i32>) -> vec3<f32> {{
    let ndc = (vec2<f32>(px) + vec2<f32>(0.5)) / params.screen.xy * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    return vec3<f32>(1.0, -ndc.x, ndc.y);
}}
// the road's light: a tenth at the back, twice that from 2.5 m behind it on
fn road(x: f32, ago: f32) -> f32 {{
    return 0.1 + 0.04 * clamp(100.0 - step * ago - x, 0.0, 2.5);
}}
// what a pixel showed `ago` frames ago: its light (the back's 1, or the
// road's), how far on, and its depth
fn at_road(px: vec2<i32>, ago: f32, down: f32) -> f32 {{ return eye(ago).x + along(px).x * down; }}
fn shown(px: vec2<i32>, ago: f32) -> vec4<f32> {{
    let to = along(px);
    let far = 100.0 - step * ago - eye(ago).x;
    let at = eye(ago) + to * far;
    if (abs(at.y) < 1.25 && at.z > 0.5 && at.z < 3.0) {{ return vec4<f32>(1.0, far, 0.0, 0.1 / far); }}
    if (to.z > -1e-3) {{ return vec4<f32>(0.0); }}
    let down = eye(ago).z / -to.z;
    return vec4<f32>(road(at_road(px, ago, down), ago), down, 0.0, 0.1 / down);
}}
fn guide_then(q: vec2<i32>) -> vec4<f32> {{
    let was = shown(q * 2, 1.0);
    return vec4<f32>(select(vec2<f32>(0.0), vec2<f32>(-1.0, 0.0), was.x > 0.5), length(along(q * 2)) * was.y, 0.0);
}}
fn unproject(px: vec2<i32>, depth: f32) -> vec3<f32> {{ return params.camera.xyz + along(px) * (0.1 / depth); }}
fn normal_at(px: vec2<i32>, depth: f32) -> vec3<f32> {{
    return select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(-1.0, 0.0, 0.0), shown(px, 0.0).x > 0.5);
}}
fn view(from_eye: vec3<f32>) -> mat4x4<f32> {{
    return mat4x4<f32>(vec4<f32>(0.0, 0.0, 0.0, 1.0), vec4<f32>(-1.0, 0.0, 0.0, 0.0), vec4<f32>(0.0, 1.0, 0.0, 0.0),
        vec4<f32>(0.0, -from_eye.z, 0.1, -from_eye.x));
}}
{}
fn rule(v: vec4<f32>) -> f32 {{
    step = v.z;
    params.camera = vec4<f32>(93.0, 0.0, 1.75, 0.0);
    params.prev_camera = vec4<f32>(93.0 - step * v.w, 0.0, 1.75, 0.0);
    params.clip_from_world = view(params.camera.xyz);
    params.scene_clip_from_world = view(params.prev_camera.xyz);
    params.screen = vec4<f32>(1024.0, 1024.0, 1.0 / 1024.0, 1.0 / 1024.0);
    params.half = vec4<f32>(512.0, 512.0, 0.0, 0.0);
    params.scene = vec4<f32>(1024.0, 1024.0, 1.0, 0.0);
    params.mode = vec4<f32>(100.0, 0.0, 0.0, 1.0);
    params.grid = vec4<f32>(2.0, 0.5, 0.0, 0.0);
    params.changes = vec4<f32>(0.0, 0.0, 0.0, select(0.0, 1.0, step > 0.0));
    params.movers[0] = vec4<f32>(103.0, 0.0, 1.75, step);
    params.movers[1] = vec4<f32>(3.0, 1.25, 1.25, 2.5);
    params.movers[2] = vec4<f32>(1.0, 0.0, 0.0, 0.0);
    // (`v.y` below the ground: the road as far behind the back, met from above;
    // how far its light is from this frame's)
    if (v.y < 0.0) {{
        let on = vec3<f32>(100.0 + v.y, v.x, 0.0);
        let met = seen_before(on, normalize(vec3<f32>(0.3, 0.0, -1.0)), false);
        return select(-1.0, abs(met.light.x - road(on.x, 0.0)), met.seen);
    }}
    let hit = vec3<f32>(100.0, v.xy);
    let met = seen_before(hit, normalize(hit - vec3<f32>(96.0, 0.0, 0.0)), true);
    return select(-1.0, met.light.x, met.seen);
}}",
            [own("unpack_normal"), own("scene_pixel"), own("step_of"), own("step_beside"), seen].concat(),
        );
        for along in [0.0, 1.0] {
            for step in [0.0, 0.05, 0.25, 0.5, 1.0] {
                // (a hand's width off its outline)
                let hits: Vec<[f32; 4]> = (0..1024)
                    .map(|i| [(i % 32) as f32 / 31.0 * 2.2 - 1.1, (i / 32) as f32 / 31.0 * 2.2 + 0.65, step, along])
                    .collect();
                let Some(found) = crate::blend_tests::evaluate(&rule, &hits) else {
                    return;
                };
                let lost = found.iter().filter(|l| **l < 0.0).count();
                let other = found.iter().filter(|l| **l >= 0.0 && **l < 0.99).count();
                assert!(
                    lost + other == 0,
                    "{step} m a frame, the eye along {along}: {lost} lost, {other} of the road"
                );
                // the road behind it, to 5 m: found, and within the
                // vehicle's own reach as lit as it is now, where it was
                // darker the nearer the vehicle was
                let road: Vec<[f32; 4]> = (0..1024)
                    .map(|i| [(i % 32) as f32 / 31.0 * 2.2 - 1.1, (i / 32) as f32 / 31.0 * -4.8 - 0.1, step, along])
                    .collect();
                let off = crate::blend_tests::evaluate(&rule, &road).expect("a GPU, as above");
                let lost = off.iter().filter(|o| **o < 0.0).count();
                let most = road
                    .iter()
                    .zip(&off)
                    .filter(|(r, _)| r[1] > -2.4)
                    .map(|(_, o)| *o)
                    .fold(0.0, f32::max);
                assert!(
                    lost == 0 && most < 0.006,
                    "{step} m a frame, the eye along {along}: {lost} of the road lost, its light {most} off"
                );
            }
        }
    }

    /// A face over a gap too low for a probe takes its bounced light from a
    /// ray of its own, never from the probes beside it (the road under a
    /// vehicle pulsed as it drove past them, and changed once it stood), and
    /// nothing else pays for that ray.
    #[test]
    fn a_face_over_a_low_gap_sends_a_ray_of_its_own() {
        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        let own = crate::blend_tests::shader_function(&gi, "gi_trace_pixel", &[]);
        let once = |line: &str| assert_eq!(own.matches(line).count(), 1, "{line}");
        once("for (var leg = 0u; leg < 2u; leg++) {");
        once("let waits = leg == 0u && part(PART_WAKE) && in_a_gap(at - origin, s.normal, n);");
        once("if (gi.frame.y != 0u && !waits) {");
        once("if (!hidden || leg == 1u) {\n                break;");
        once("hidden = true;");
        // the underside of a vehicle half a metre up, met straight or far
        // along; not a ceiling, a wall by the floor or the floor's own steps
        let rule = format!(
            "struct Cascade {{ spacing: vec4<f32> }}
struct Gi {{ cascades: array<Cascade, 1> }}
var<private> gi: Gi;
{}
fn rule(v: vec4<f32>) -> f32 {{
    gi.cascades[0].spacing = vec4<f32>(1.5, 0.0, 0.0, 0.0);
    return select(0.0, 1.0, in_a_gap(vec3<f32>(v.x, 0.0, v.y), vec3<f32>(v.z, 0.0, v.w), vec3<f32>(0.0, 0.0, 1.0)));
}}",
            crate::blend_tests::shader_function(&gi, "in_a_gap", &[]),
        );
        let hits = [
            [0.1, 0.5, 0.0, -1.0],
            [6.0, 0.5, 0.0, -1.0],
            [0.1, 2.5, 0.0, -1.0],
            [0.5, 0.5, -1.0, 0.0],
            [0.5, 0.3, 0.0, 1.0],
        ];
        if let Some(gaps) = crate::blend_tests::evaluate(&rule, &hits) {
            assert_eq!(gaps, [1.0, 1.0, 0.0, 0.0, 0.0]);
        }
        // what the ray brings goes through the first hit's own shade
        once("gathered, brought.a, ambient, first.direct), 0.0);");
        // the sky's share of the pixel is its own ray's, not the second's
        once("} else if (!on_avatar && ray == 0u && leg == 0u) {");
        // one query for the whole path (naga's null ray query)
        once("var rq: ray_query;");
    }

    /// No pixel of a vehicle that comes to a stop flashes: the road it has
    /// just uncovered is found by one ray of this frame's, which counted for
    /// the nine of the pick, and what it found at a grazing angle grew as
    /// the vehicle rolled out, uncounted (bright specks on a bus's back for
    /// half a second after each stop).
    #[test]
    fn a_body_that_stops_does_not_sparkle_gpu() {
        let brightest = |lit: Vec<f32>| {
            let over = lit.iter().filter(|l| **l > 1.75).count();
            (lit.iter().copied().fold(0.0, f32::max), over)
        };
        let Some((rest, _)) = road_on_a_back(0.0, false, 2.0).map(brightest) else {
            return;
        };
        assert!(rest < 1.0, "{rest}");
        for step in [0.05, 0.25, 0.5, 1.0] {
            for front in [false, true] {
                for ends in [1.0, 2.0] {
                    let (most, over) = road_on_a_back(step, front, ends).map(brightest).expect("a GPU, as above");
                    assert!(most < 12.0, "{step} m a frame, front {front}, ends {ends}: {most}, {over} pixels");
                }
            }
        }
    }

    /// `name` of `shader` (rt_history.wgsl `smooth_normal`, rt_reflect.wgsl
    /// `face_normal`) as a rule for `blend_tests::evaluate`, in a pass whose
    /// normal mode is `mode`: v.xy what the normals target holds at the
    /// pixel, v.zw the triangle's normal packed the same way. 1 where the
    /// rule gives the stored normal, 0 the triangle's, -1 neither.
    fn normal_rule(shader: &str, name: &str, mode: f32) -> String {
        let history = include_str!("shaders/rt_history.wgsl").replace("\r\n", "\n");
        let view = include_str!("shaders/rt_view.wgsl").replace("\r\n", "\n");
        let rule = crate::blend_tests::shader_function(&shader.replace("\r\n", "\n"), name, &[]);
        let read = "textureLoad(motion_tex, pixel, 0).xy";
        assert_eq!(rule.matches(read).count(), 1, "{name} reads the normals target once");
        format!(
            "struct Params {{ camera: vec4<f32> }}
var<private> params: Params;
var<private> stored: vec2<f32>;
{}{}{}
fn rule(v: vec4<f32>) -> f32 {{
    params.camera = vec4<f32>(0.0, 0.0, 0.0, {mode:?});
    stored = v.xy;
    let flat = mesh_normal(v.zw);
    let n = {name}(vec2<i32>(0), flat);
    if (any(v.xy != vec2<f32>(0.0)) && distance(n, mesh_normal(v.xy)) < 0.001) {{ return 1.0; }}
    if (distance(n, flat) < 0.001) {{ return 0.0; }}
    return -1.0;
}}",
            crate::blend_tests::shader_function(&view, "mesh_normal", &[]),
            crate::blend_tests::shader_function(&history, "drawn_normal", &[]),
            rule.replace(read, "stored"),
        )
    }

    /// A pixel for [`normal_rule`]: the smooth normal the prepass stored
    /// there (none: the target's clear), with the mark of a face whose
    /// texture is animated (object.wgsl `NORMAL_COMPOSITION`), and its
    /// triangle's normal.
    fn normal_pixel(stored: Option<glam::Vec3>, animated: bool, flat: glam::Vec3) -> [f32; 4] {
        // (object.wgsl `oct_encode`)
        let pack = |n: glam::Vec3| crate::gi::oct_encode(n.normalize()) * 0.5 + glam::Vec2::splat(0.5);
        let stored = stored.map_or(glam::Vec2::ZERO, |n| {
            pack(n) + glam::Vec2::new(if animated { 2.0 } else { 0.0 }, 0.0)
        });
        let flat = pack(flat);
        [stored.x, stored.y, flat.x, flat.y]
    }

    /// The normal `degrees` from straight up, towards x.
    fn leaning(degrees: f32) -> glam::Vec3 {
        let (sin, cos) = degrees.to_radians().sin_cos();
        glam::Vec3::new(sin, 0.0, cos)
    }

    // In a fold a mesh's vertex normals lean more than 45° from their
    // triangles' (the creases of a body, the demo's under
    // `AURORA_DEMO_MESH_BODY=1,creased`). The lamps' and the indirect
    // light's passes took a smooth normal that far from the triangle's for
    // another surface's and the triangle's in its place: on one side of a
    // straight line inside the triangle the smooth normal, on the other the
    // flat one. With two lights
    // or more the lamps' share then counted the wrong light's shadow there,
    // and the indirect light was gathered about another normal: pale,
    // saw-toothed slivers along the creases (a store event and a platform
    // high above the ground, 2026-12-18 to 20). The two passes read the
    // normals target as the prepass and their own depth's receivers left it,
    // so a normal drawn there is the surface's however far it leans, and the
    // triangle's stands only where none was drawn.
    #[test]
    fn a_folds_smooth_normal_is_the_surfaces_however_far_it_leans_gpu() {
        let history = include_str!("shaders/rt_history.wgsl");
        let up = glam::Vec3::Z;
        let pixels = [
            normal_pixel(Some(leaning(20.0)), false, up),
            // a fold's
            normal_pixel(Some(leaning(60.0)), false, up),
            normal_pixel(Some(leaning(85.0)), false, up),
            normal_pixel(Some(leaning(60.0)), true, up),
            // one turned straight down packs to (1, 1), not to the clear
            normal_pixel(Some(-up), false, leaning(120.0)),
            // not drawn, whatever the clear would read as (straight down)
            normal_pixel(None, false, leaning(150.0)),
            normal_pixel(None, false, up),
        ];
        let rule = |mode| crate::blend_tests::evaluate(&normal_rule(history, "smooth_normal", mode), &pixels);
        let Some(live) = rule(1.0) else {
            return;
        };
        assert_eq!(live, [1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0]);
        // a photo's round
        assert_eq!(rule(2.0).as_deref(), Some(live.as_slice()));
        // no normals target
        assert_eq!(rule(0.0), Some(vec![0.0; 7]));
        // `AURORA_RT_AB=smooth` taken out, a frame's and a photo's round:
        // the test of before
        let before = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        assert_eq!(rule(Round::Live.normal_mode(true, true)).as_deref(), Some(before.as_slice()));
        assert_eq!(rule(Round::Still(1).normal_mode(true, true)).as_deref(), Some(before.as_slice()));
        assert_eq!(
            (Round::Live.normal_mode(true, false), Round::Still(1).normal_mode(true, false)),
            (1.0, 2.0)
        );
        assert_eq!(
            (Round::Live.normal_mode(false, true), Round::Still(1).normal_mode(false, false)),
            (0.0, 0.0)
        );
        // the prepass's motion is read on a frame's round alone, either way
        // (rt_history.wgsl `back_from`)
        assert!(Round::Live.normal_mode(true, true) < 1.5 && Round::Still(1).normal_mode(true, true) > 1.5);
        assert_eq!(ab_of("smooth").map(|ab| (ab.smooth, ab.fold)), Ok((true, false)));
    }

    // The reflections read the opaque surfaces' depth and the normals
    // target once the blended faces in front of them drew into it: there a
    // normal far from the triangle's is another face's (a pane's before a
    // floor), and the triangle's stands for it, as it did in every pass.
    #[test]
    fn the_reflections_take_a_normal_far_from_the_triangles_for_another_faces_gpu() {
        let reflect = include_str!("shaders/rt_reflect.wgsl");
        assert!(!reflect.contains("smooth_normal(pixel"));
        assert_eq!(reflect.matches("face_normal(pixel, normal_at(pixel, depth))").count(), 2);
        for pass in [include_str!("shaders/rt_lights.wgsl"), include_str!("shaders/rt_gi.wgsl")] {
            assert!(!pass.contains("face_normal("));
        }
        let up = glam::Vec3::Z;
        let pixels = [
            normal_pixel(Some(leaning(20.0)), false, up),
            normal_pixel(Some(leaning(60.0)), false, up),
            normal_pixel(Some(leaning(90.0)), true, up),
            normal_pixel(None, false, up),
        ];
        let rule = |mode| crate::blend_tests::evaluate(&normal_rule(reflect, "face_normal", mode), &pixels);
        let Some(drawn) = rule(1.0) else {
            return;
        };
        assert_eq!(drawn, [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(rule(0.0), Some(vec![0.0; 4]));
    }

    // The level whose faces turned from the sun are culled never shows a ray
    // the front it entered by, only the far side it leaves by, and that side
    // of a masked swell passed for a layer lying on the pixel: the same pale
    // wedges on a masked mesh standing in the world (the demo's rezzed body).
    // Where such a ray let a layer by and nothing stopped it, it asks for the
    // fronts the culling left out, up to that layer.
    #[test]
    fn a_culled_ray_that_let_a_layer_by_asks_for_the_front_it_entered_by() {
        let sun = include_str!("shaders/rt_sun_ray.wgsl").replace("\r\n", "\n");
        assert!(sun.contains("var<private> lain: f32;"));
        assert!(sun.contains("    lain = 0.0;\n"));
        assert!(
            sun.contains("if (!posed && cull_leaves_out(true) && !two_sided(h.record) && (tex_clock.w & 16u) == 0u) {\n            lain = max(lain, c.t);")
        );
        // (the same query again, as the posed level's: a pass pays for each
        // query it holds; only the masked faces drawn from one side, which
        // the posed level stops at by itself)
        assert!(sun.contains("if (met.kind == RAY_QUERY_INTERSECTION_NONE && lain > 0.0) {"));
        assert!(sun.contains(
            "RayDesc(RAY_FLAG_CULL_BACK_FACING | RAY_FLAG_FORCE_NO_OPAQUE | RAY_FLAG_TERMINATE_ON_FIRST_HIT, SOLID, 0.0, lain, origin, dir)"
        ));
        assert!(sun.contains("fn way_in(c: RayIntersection, dir: vec3<f32>) -> bool {"));
        // (its alpha test is one of those the further rays count to choose
        // their pass: rt_lights.wgsl `sun_more_tally`)
        assert!(
            crate::blend_tests::shader_function(&sun, "way_in", &[])
                .contains("    sun_met_mask = true;\n    return !masked_out(h.record, s.uv);")
        );
        assert!(sun.contains("if ((flags & FLAG_ALPHA_MASK) == 0u || (flags & FLAG_ALPHA_BLEND) != 0u || two_sided(h.record)) {"));
        assert_eq!(sun.matches("var rq: ray_query;").count(), 1);
    }

    // `AURORA_RT_AB`'s value: every name, the seconds of each half, and a
    // name that is none of them, which stops the whole alternation.
    #[test]
    fn rt_ab_reads_its_names_and_its_seconds() {
        let none = Ab {
            height: false,
            new: false,
            lift: false,
            turned: false,
            own: false,
            beside: false,
            march: false,
            facet: false,
            fold: false,
            gap: false,
            normal: false,
            layer: false,
            pane: false,
            steep: false,
            width: false,
            few: false,
            lone: false,
            spread: false,
            lying: false,
            strands: false,
            hair: false,
            glow_map: false,
            grain: false,
            steady: false,
            mask: false,
            records: false,
            motion: false,
            smooth: false,
            around: false,
            guide: false,
            calm: false,
            edge: false,
            contact: false,
            trail: false,
            follow: false,
            body: false,
            card: false,
            point: false,
            fill: false,
            image: false,
            level: false,
            parts: 0,
            seconds: 5.0,
        };
        assert_eq!(ab_of("height"), Ok(Ab { height: true, ..none }));
        assert_eq!(ab_of("contact"), Ok(Ab { contact: true, ..none }));
        assert_eq!(ab_of("new"), Ok(Ab { new: true, ..none }));
        assert_eq!(
            ab_of("both"),
            Ok(Ab {
                height: true,
                new: true,
                ..none
            })
        );
        assert_eq!(ab_of("lift"), Ok(Ab { lift: true, ..none }));
        assert_eq!(ab_of("turned"), Ok(Ab { turned: true, ..none }));
        assert_eq!(ab_of("own"), Ok(Ab { own: true, ..none }));
        assert_eq!(ab_of("beside"), Ok(Ab { beside: true, ..none }));
        assert_eq!(ab_of("march"), Ok(Ab { march: true, ..none }));
        assert_eq!(ab_of("facet"), Ok(Ab { facet: true, ..none }));
        assert_eq!(ab_of("fold"), Ok(Ab { fold: true, ..none }));
        assert_eq!(ab_of("gap"), Ok(Ab { gap: true, ..none }));
        // (`gap` rides in the normal mode's word and moves none of its own
        // tests: rt_view.wgsl `gaps_as_before`, rt_history.wgsl)
        for mode in [0.0, 1.0, 1.25, 2.0, 2.25f32] {
            let word = mode + GAP_OUT;
            assert!((mode * 8.0).fract() <= 0.25 && (word * 8.0).fract() > 0.25, "{mode}");
            assert_eq!(
                (word < 0.5, word < 1.5, word.fract() > 0.125),
                (mode < 0.5, mode < 1.5, mode.fract() > 0.125)
            );
        }
        assert_eq!(ab_of("strands"), Ok(Ab { strands: true, ..none }));
        assert_eq!(ab_of("hair"), Ok(Ab { hair: true, ..none }));
        assert_eq!(ab_of("glowmap"), Ok(Ab { glow_map: true, ..none }));
        assert_eq!(ab_of("grain"), Ok(Ab { grain: true, ..none }));
        assert_eq!(ab_of("steady"), Ok(Ab { steady: true, ..none }));
        assert_eq!(ab_of("mask"), Ok(Ab { mask: true, ..none }));
        assert_eq!(ab_of("records"), Ok(Ab { records: true, ..none }));
        assert_eq!(ab_of("motion"), Ok(Ab { motion: true, ..none }));
        assert_eq!(ab_of("smooth"), Ok(Ab { smooth: true, ..none }));
        assert_eq!(ab_of("around"), Ok(Ab { around: true, ..none }));
        assert_eq!(ab_of("width"), Ok(Ab { width: true, ..none }));
        assert_eq!(ab_of("few"), Ok(Ab { few: true, ..none }));
        assert_eq!(ab_of("lone"), Ok(Ab { lone: true, ..none }));
        assert_eq!(ab_of("spread"), Ok(Ab { spread: true, ..none }));
        assert_eq!(
            ab_of("both+turned+own+beside+glow+crease+stretch+turn+settle+start+wake+lamp+skin,8"),
            Ok(Ab {
                height: true,
                new: true,
                lift: false,
                turned: true,
                own: true,
                beside: true,
                march: false,
                facet: false,
                fold: false,
                gap: false,
                normal: false,
                layer: false,
                pane: false,
                steep: false,
                width: false,
                few: false,
                lone: false,
                spread: false,
                lying: false,
                strands: false,
                hair: false,
                glow_map: false,
                grain: false,
                steady: false,
                mask: false,
                records: false,
                motion: false,
                smooth: false,
                around: false,
                guide: false,
                calm: false,
                edge: false,
                contact: false,
                trail: false,
                follow: false,
                body: false,
                card: false,
                point: false,
                fill: false,
                image: false,
                level: false,
                parts: PARTS_DEFAULT,
                seconds: 8.0,
            })
        );
        assert_eq!(
            ab_of(" own + turned , 2.5 ").map(|ab| (ab.own, ab.turned, ab.seconds)),
            Ok((true, true, 2.5))
        );
        assert_eq!(ab_of("own,on").map(|ab| ab.seconds), Ok(f32::INFINITY));
        assert_eq!(ab_of("own,off").map(|ab| ab.seconds), Ok(f32::NEG_INFINITY));
        for seconds in ["own", "own,", "own,0", "own,-3", "own,soon", "own,inf", "own,NaN"] {
            assert_eq!(ab_of(seconds).map(|ab| ab.seconds), Ok(5.0), "{seconds}");
        }
        assert_eq!(ab_of(""), Err(""));
        assert_eq!(ab_of("glows"), Err("glows"));
        assert_eq!(ab_of("own+shade,8"), Err("shade"));
        assert_eq!(ab_of("own+,8"), Err(""));
    }

    // The halves of the alternation: the first state first, each for its
    // seconds, `on` the first for good and `off` the second.
    #[test]
    fn rt_ab_alternates_by_its_seconds() {
        for (elapsed, second) in [
            (0.0, false),
            (4.9, false),
            (5.0, true),
            (9.9, true),
            (10.0, false),
            (3600.0, false),
            (3605.0, true),
        ] {
            assert_eq!(ab_second_half(5.0, elapsed), second, "{elapsed}");
        }
        for elapsed in [0.0, 1.0, 86_400.0] {
            assert!(!ab_second_half(f32::INFINITY, elapsed), "{elapsed}");
            assert!(ab_second_half(f32::NEG_INFINITY, elapsed), "{elapsed}");
        }
    }

    /// A kept pick that is let go (rt_gi.wgsl `follows`) takes nothing with
    /// it: the reuse is told nothing of it, so the pixel's history is not
    /// begun again, and a pick on what moves is held for as many rays as any
    /// other. #5720 did both, and the bounced light around whatever moved
    /// was twice as noisy (#5972; measured again on 2026-12-07, each alone
    /// doubled a part of it). The kept pick is looked for over a stretch of
    /// its direction, not at its hit alone.
    #[test]
    fn rt_gi_a_pick_let_go_leaves_the_history_alone() {
        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        assert!(gi.contains("textureStore(out_pick, hp, vec4<f32>(pick.light, pick.weight));"));
        assert!(gi.contains("let longest = select(PICK_RAYS, PICK_RAYS_MOVING, back.moving);"));
        assert!(gi.contains("let least = max(far - FOLLOW, 0.0);"));
        assert!(gi.contains("RayDesc(0u, SOLID, select(least, 0.0, whole), far + FOLLOW, origin, to / max(far, 1e-6))"));
        let reuse = gi.split("fn cs_gi_reuse(").nth(1).expect("cs_gi_reuse");
        let reuse = reuse.split("\n}\n").next().expect("its body");
        // (the history's length: the frame's, a moving surface's and what
        // its own last frames make of it (`settled_frames`), a lamp's that
        // moves, what goes by a still surface (`movers_fresh`: its step over
        // its distance, no sample's word for it), a light's that changed,
        // and no other)
        assert_eq!(reuse.matches("most = ").count(), 5, "the history's length follows something more");
        assert!(reuse.contains("if (!back.moving && part(PART_WAKE)) {"));
        assert!(reuse.contains("most = settled_frames(slow, fast, sigma, params.half.w, short);"));
        assert!(!reuse.contains("pick_moves"), "the history's length follows what the pick met");
    }

    /// Of a cap on the traced passes' history, the sun's shadow keeps to it
    /// as the lamps' does.
    #[test]
    fn rt_shadows_no_memory_is_no_memory_of_the_sun_either() {
        // `AURORA_RT_RAW=1` (`history_cap`) is what a shadow is compared
        // with: with the sun's memory still in it, what moved left a trail
        // in the very picture that should have shown it
        let lights = include_str!("shaders/rt_lights.wgsl").replace("\r\n", "\n");
        let capped = "if (params.history.x > 0.0) {\n            sun_frames = min(sun_frames, params.history.x);\n        }\n        sun = mix(was, sun_now, 1.0 / sun_frames);";
        assert_eq!(lights.matches(capped).count(), 1);
    }

    /// A pixel nothing is kept for begins with the probes' light at the
    /// scale of the settled light beside it (rt_gi.wgsl `started`), not with
    /// one ray's. Never in a frame that starts over whole (it sends
    /// `RESET_RAYS`), nor under a cap shorter than what it is given
    /// (`AURORA_RT_RAW` shows this frame's rays alone).
    #[test]
    fn rt_gi_a_new_pixel_starts_from_the_probes() {
        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        let number = |name: &str| -> f32 {
            let line = gi.split(&format!("const {name}: ")).nth(1).unwrap_or_else(|| panic!("{name}"));
            let value = line.split(" = ").nth(1).and_then(|rest| rest.split(';').next());
            value
                .and_then(|v| v.trim_end_matches('u').parse().ok())
                .unwrap_or_else(|| panic!("{name}"))
        };
        // unsure of its level, it gives way to the rays sooner
        assert!(number("START_BLIND") < number("START_FRAMES"));
        assert!(number("START_FOUND") <= number("START_TRIES"));
        // a still surface's shortest history holds it (rt_shadows.rs
        // `history_cap`)
        assert!(number("START_FRAMES") <= 32.0);
        let body = |name: &str| {
            let from = gi.split(&format!("fn {name}(")).nth(1).unwrap_or_else(|| panic!("{name}"));
            from.split("\n}\n").next().expect("its body").to_owned()
        };
        let reuse = body("cs_gi_reuse");
        let begins = "if (past.count <= 0.0 && params.mode.w > 0.5 && params.half.w >= START_FRAMES && part(PART_START)) {";
        let at = reuse.find(begins).expect("a new pixel's start");
        let kept = reuse.find("past.count *= spread(world, n, back);").expect("the kept light");
        let held = reuse
            .find("let level = around(back);")
            .expect("the few rays held to the light around");
        assert!(kept < at && at < held);
        assert_eq!(reuse.matches("started(").count(), 1);
        // the settled light is taken on the pixel's own face only, and the
        // scale it gives is bounded
        let started = body("started");
        assert!(started.contains("abs(dot(flat, s.world - world)) > 0.01 + 0.01 * dist"));
        assert!(started.contains("held_at(gi_back("));
        assert!(started.contains("clamp(scale, vec3<f32>(1.0 / START_SCALE), vec3<f32>(START_SCALE))"));
    }

    /// FLAG_PBR still selects the glTF colour space and texture coordinates
    /// when the viewer turns PBR lighting off. Reflections, bounced light
    /// and the lamp weights shared by both must use the same lighting test.
    #[test]
    fn rt_base_colour_only_hits_use_diffuse_lighting() {
        for (name, src) in [
            ("lamps", include_str!("shaders/rt_hit_plan.wgsl")),
            ("reflections", include_str!("shaders/rt_reflect.wgsl")),
            ("indirect light", include_str!("shaders/gi_hit.wgsl")),
        ] {
            assert!(src.contains("hit_uses_pbr(s.record,"), "{name}");
            assert!(!src.contains("& FLAG_PBR"), "{name} bypasses the lighting test");
        }
    }

    /// A hit sends its emissive colour times its emissive map, as the view
    /// draws the face (object.wgsl `eval_material`): by the colour alone, a
    /// material whose emissive colour is white and whose map is black (many
    /// are exported so, for no glow) lit what stands around it as a white
    /// lamp wherever the view did not show it (`AURORA_DEMO_DECK=map`).
    #[test]
    fn a_hits_emission_reads_its_emissive_map() {
        let common = include_str!("shaders/rt_common.wgsl").replace("\r\n", "\n");
        let body = common
            .split("\nfn emissive_color(")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .expect("rt_common.wgsl has emissive_color");
        assert!(
            body.starts_with("record: u32, uv: vec2<f32>, lod: f32, plain: bool) -> vec3<f32> {"),
            "{body}"
        );
        // the map's slot and its own transform, as object.wgsl `vs_main` gives `uv_e`
        assert!(body.contains("record_vec(record, RECORD_TEX).w"), "{body}");
        assert!(
            body.contains("pbr_uv(st, record_vecf(record, RECORD_SPEC_COLOR), record_vecf(record, RECORD_LEGACY).z)"),
            "{body}"
        );
        // an animated PBR face: the animation first, then the map's own
        // transform, as object.wgsl `vs_main`
        assert!(body.contains("st = tex_anim_st(uv, anim_record(record), tex_clock.xy);"), "{body}");
        for (name, source) in [
            ("gi_hit.wgsl", include_str!("shaders/gi_hit.wgsl")),
            ("rt_reflect.wgsl", include_str!("shaders/rt_reflect.wgsl")),
        ] {
            assert!(
                source.contains("emissive_color(s.record, s.uv, lod, "),
                "{name} gives the hit's coordinates"
            );
            assert!(
                !source.contains("emissive_color(s.record)"),
                "{name} takes no emission without its map"
            );
        }
    }

    /// No traced pass's SPIR-V gives a ray query a null value. naga 30
    /// writes a store of its zero value for a variable declared in a loop's
    /// body, an `OpConstantNull` of `OpTypeRayQueryKHR` for a ray query:
    /// SPIR-V forbids it (an opaque type has no null), and AMD's compiler
    /// (LLPC) crashed on it in vkCreateComputePipelines (#4596, rt_gi.wgsl
    /// `cs_gi`). Each entry point is written as wgpu-hal writes it for a
    /// Vulkan 1.4 device with ray queries (`spirv_fix::writer_options`).
    #[test]
    fn rt_shaders_have_no_null_ray_query() {
        const OP_TYPE_POINTER: u32 = 32;
        const OP_CONSTANT_NULL: u32 = 46;
        const OP_VARIABLE: u32 = 59;
        const OP_TYPE_RAY_QUERY: u32 = 4472;
        let vulkan_1_4 = (1 << 22) | (4 << 12);
        let facts = crate::spirv_fix::VulkanFacts {
            device_api_version: vulkan_1_4,
            instance_api_version: vulkan_1_4,
            vendor_id: 0x1002,
            instance_flags: wgpu::InstanceFlags::empty(),
            features: wgpu::Features::EXPERIMENTAL_RAY_QUERY
                | wgpu::Features::TEXTURE_BINDING_ARRAY
                | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING,
            downlevel: wgpu::DownlevelFlags::all(),
            max_mesh_workgroups_per_dimension: 0,
            max_mesh_workgroup_total_count: 0,
            non_semantic_info: false,
            robust_buffer_access2: true,
            robust_image_access: true,
            zero_initialize_workgroup_memory: true,
            storage_input_output_16: false,
            shader_integer_dot_product: false,
            shader_int8: false,
        };
        for (name, src) in [
            ("rt_shadows", source(&[RT_VIEW, RT_SUN, include_str!("shaders/rt_shadows.wgsl")])),
            ("rt_pose", source(&[include_str!("shaders/rt_pose.wgsl")])),
            ("rt_lights", lights_source(false)),
            ("rt_lights noted", lights_source(true)),
            ("rt_reflect", reflect_source()),
            ("rt_gi", gi_source(false)),
            ("rt_gi counted", gi_source(true)),
            ("gi_trace", crate::rt_gi_probes::trace_source(false)),
            ("gi_trace counted", crate::rt_gi_probes::trace_source(true)),
        ] {
            let module = naga::front::wgsl::parse_str(&src).expect("the traced passes parse");
            let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
            let info = v.validate(&module).expect("the traced passes are valid");
            // every resource at its own number, the texture pages' array at
            // a size (the writer refuses a resource the map does not have)
            let mut map = naga::back::spv::BindingMap::default();
            for (_, g) in module.global_variables.iter() {
                if let Some(b) = g.binding {
                    let array = matches!(module.types[g.ty].inner, naga::TypeInner::BindingArray { .. });
                    map.insert(
                        b,
                        naga::back::spv::BindingInfo {
                            descriptor_set: b.group,
                            binding: b.binding,
                            binding_array_size: array.then_some(16384),
                        },
                    );
                }
            }
            for entry in &module.entry_points {
                // as the device compiles it: without the snow and with it
                // (rt_snow.wgsl `RT_SNOW`, rt_hit_light.rs `SnowPipeline`)
                for snow in [0.0, 1.0] {
                    let constants: naga::back::PipelineConstants = [("RT_SNOW".to_owned(), snow)]
                        .into_iter()
                        .filter(|_| src.contains("override RT_SNOW"))
                        .collect();
                    let (module, info) = naga::back::pipeline_constants::process_overrides(
                        &module,
                        &info,
                        Some((entry.stage, entry.name.as_str())),
                        &constants,
                    )
                    .unwrap_or_else(|e| panic!("{name} {}: {e}", entry.name));
                    let options = crate::spirv_fix::writer_options(&facts, map.clone(), None);
                    let pipeline = naga::back::spv::PipelineOptions {
                        shader_stage: entry.stage,
                        entry_point: entry.name.clone(),
                    };
                    let words = naga::back::spv::write_vec(&module, &info, &options, Some(&pipeline))
                        .unwrap_or_else(|e| panic!("{name} {}: {e}", entry.name));
                    // the instructions after the 5-word header: word count in the
                    // high half of their first word, opcode in the low half
                    let (mut ray_query, mut at) = (None, 5);
                    let mut query_pointer = None;
                    let mut queries = 0;
                    while at < words.len() {
                        let (count, op) = ((words[at] >> 16) as usize, words[at] & 0xffff);
                        assert!(count > 0, "{name} {}: a broken instruction", entry.name);
                        if op == OP_TYPE_RAY_QUERY {
                            ray_query = Some(words[at + 1]);
                        } else if op == OP_TYPE_POINTER && Some(words[at + 3]) == ray_query {
                            query_pointer = Some(words[at + 1]);
                        } else if op == OP_VARIABLE && Some(words[at + 1]) == query_pointer {
                            queries += 1;
                        }
                        assert!(
                            !(op == OP_CONSTANT_NULL && Some(words[at + 1]) == ray_query),
                            "{name} {}: a null ray query (a `var` of type ray_query in a loop's body)",
                            entry.name
                        );
                        at += count;
                    }
                    // The compiled pass has one query for the entire bounce and
                    // one in follows for a previous hit on a moving surface.
                    if entry.name == "cs_gi" {
                        assert_eq!(queries, 2, "{name}: screen bounce with snow={snow}");
                    }
                }
            }
        }
    }

    /// Each ray-traced shader as the device compiles it: its name and its
    /// whole source.
    #[test]
    fn the_lights_diagnosis_reads_its_view_and_its_blink() {
        use crate::rt_lights_debug::{LAMPS, SUN};
        assert_eq!(lights_diag_of(None), None);
        assert_eq!(lights_diag_of(Some("0")), None);
        assert_eq!(lights_diag_of(Some("1")), Some((SUN, 0.0)));
        assert_eq!(lights_diag_of(Some("sun")), Some((SUN, 0.0)));
        assert_eq!(lights_diag_of(Some("lamps, 2")), Some((LAMPS, 2.0)));
        assert_eq!(lights_diag_of(Some("sun,-1")), Some((SUN, 0.0)));
        assert_eq!(lights_diag_of(Some("sun,x")), Some((SUN, 0.0)));
    }

    fn rt_sources() -> Vec<(&'static str, String)> {
        vec![
            ("rt_shadows", source(&[RT_VIEW, RT_SUN, include_str!("shaders/rt_shadows.wgsl")])),
            ("rt_pose", source(&[include_str!("shaders/rt_pose.wgsl")])),
            ("rt_reflect", reflect_source()),
            ("rt_gi", gi_source(false)),
            ("rt_gi counted", gi_source(true)),
            ("gi_trace", crate::rt_gi_probes::trace_source(false)),
            ("gi_trace counted", crate::rt_gi_probes::trace_source(true)),
            // standalone: no scene, no ray queries
            ("rt_denoise", include_str!("shaders/rt_denoise.wgsl").to_owned()),
            ("rt_lights", lights_source(false)),
            ("rt_lights noted", lights_source(true)),
        ]
    }

    fn parsed(name: &str, src: &str) -> naga::Module {
        match naga::front::wgsl::parse_str(src) {
            Ok(m) => m,
            Err(e) => panic!("{name}: {}", e.emit_to_string(src)),
        }
    }

    /// Where the normal turns fast from one pixel to the next, the frame's
    /// sub-pixel offset sends the mirror ray another way at each frame: such
    /// a pixel keeps last frame's reflection of its surface and takes a
    /// share of this frame's. A mirror whose normal holds still keeps
    /// nothing; `AURORA_RT_AB`'s `steady` takes the memory out again.
    #[test]
    fn a_mirror_ray_keeps_its_reflection_where_the_normal_turns() {
        let shader = include_str!("shaders/rt_reflect.wgsl").replace("\r\n", "\n");
        for line in [
            "@group(0) @binding(26) var kept_tex: texture_2d<f32>;",
            "const MIRROR_TURN_FROM: f32 = 0.01;",
            "fn mirror_turn(pixel: vec2<i32>, depth: f32, n: vec3<f32>) -> f32 {",
            "fn mirror_frames(turn: f32, v: vec3<f32>, world: vec3<f32>, moving: bool) -> f32 {",
            "fn mirror_kept(back: Back) -> vec4<f32> {",
            // read at the pixel's own place while the view is still: a
            // fraction of a pixel aside it spreads over the neighbours
            "let back = back_from(pixel, prev_pixel_through(params.still_clip_from_clip, pixel, depth), world, dist);",
            // a history of another surface is no history: the distance kept
            // beside the colour tells them apart
            "if (w < 1e-3 || !mirror_held(corner + o, back, &was)) {",
            "return held.a >= 1.0 && abs(held.a - 1.0 - back.expected) < back.tolerance;",
            // no memory without a turn, nor with the switch
            "let turn = select(mirror_turn(pixel, depth, n), 0.0, params.ab.y > 0.5);",
            "if (turn > MIRROR_TURN_FROM) {",
            // a thing a pixel wide, the background on both sides of it,
            // counts as turning; a flat mirror's edge, with the background
            // on one side, does not, and shows what moves in it at once
            "if ((behind & 3u) == 3u || (behind & 12u) == 12u) {",
            "textureStore(out_tex, pixel, vec4<f32>(now.rgb, select(0.0, 1.0 + dist, now.a > 0.0)));",
        ] {
            assert!(shader.contains(line), "{line}");
        }
        // the composite's cover is the hit, not the distance kept with it
        let ssr = include_str!("shaders/ssr.wgsl").replace("\r\n", "\n");
        assert!(ssr.contains("let k_sharp = traced_share(roughness) * smooth_k * smooth_k * min(sharp.a, 1.0);"));
        let rust = include_str!("rt_shadows.rs");
        for line in [
            "texture_entry(26, unfiltered),",
            "view(6, &rt.sharp[write]),",
            "view(26, &rt.sharp[read]),",
            "if ab_steady_off() { 1.0 } else { 0.0 },",
        ] {
            assert!(rust.contains(line), "{line}");
        }
        // the view reads the image this frame wrote
        let renderer = include_str!("renderer.rs");
        assert!(renderer.contains("traced.map_or(black, |t| &t.sharp[which]),"));
        assert!(renderer.contains("self.rt.as_ref().map_or(0, |rt| rt.mirror_written())"));
    }

    // The traced shaders read a draw record as plain vec4s, each part by its
    // place: a field added to it or moved would shift them all unseen.
    #[test]
    fn the_traced_shaders_read_a_draw_record_at_its_fields() {
        let src = source(&[include_str!("shaders/rt_reflect.wgsl")]);
        let place = |name: &str| -> usize {
            let declared = format!("const {name}: u32 = ");
            src.lines()
                .find_map(|line| line.strip_prefix(&declared)?.strip_suffix("u;")?.parse().ok())
                .unwrap_or_else(|| panic!("{name} is not declared"))
        };
        let vec4 = std::mem::size_of::<[f32; 4]>();
        assert_eq!(place("RECORD_VEC4S") * vec4, std::mem::size_of::<DrawRecord>());
        for (name, offset) in [
            ("RECORD_BASE_COLOR", std::mem::offset_of!(DrawRecord, base_color)),
            ("RECORD_EMISSIVE", std::mem::offset_of!(DrawRecord, emissive)),
            ("RECORD_UV_ST", std::mem::offset_of!(DrawRecord, uv_st)),
            ("RECORD_PARAMS", std::mem::offset_of!(DrawRecord, params)),
            ("RECORD_TEX", std::mem::offset_of!(DrawRecord, tex)),
            ("RECORD_FLAGS", std::mem::offset_of!(DrawRecord, flags)),
            ("RECORD_SPEC_UV", std::mem::offset_of!(DrawRecord, spec_uv)),
            ("RECORD_LEGACY", std::mem::offset_of!(DrawRecord, legacy)),
            ("RECORD_SPEC_COLOR", std::mem::offset_of!(DrawRecord, spec_color)),
        ] {
            assert_eq!(place(name) * vec4, offset, "{name}");
        }
    }

    #[test]
    fn rt_shadows_shaders_are_valid() {
        for (name, src) in rt_sources() {
            let module = parsed(name, &src);
            let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
            if let Err(e) = v.validate(&module) {
                panic!("{name}: {}", e.emit_to_string(&src));
            }
        }
    }

    #[test]
    fn the_rays_read_the_culling_faces_at_their_stride() {
        // rt_common.wgsl `cull_face`: these words of each face, the faces
        // CullFace's size apart, whatever the culling adds after them
        assert_eq!(std::mem::offset_of!(CullFace, index_count), 0);
        assert_eq!(std::mem::offset_of!(CullFace, first_index), 4);
        assert_eq!(std::mem::offset_of!(CullFace, base_vertex), 8);
        assert_eq!(std::mem::offset_of!(CullFace, object), 12);
        assert_eq!(std::mem::offset_of!(CullFace, bits), 16);
        assert_eq!(std::mem::size_of::<CullFace>() % 4, 0);
        let words = std::mem::size_of::<CullFace>() / 4;
        assert!(source(&[]).contains(&format!("const CULL_FACE_WORDS: u32 = {words}u;")));
        let common = include_str!("shaders/rt_common.wgsl");
        assert!(common.contains("var<storage, read> cull_faces: array<u32>;"));
        // no shader indexes the faces but through `cull_face`
        for (name, src) in [
            ("rt_common", common),
            ("rt_lights", include_str!("shaders/rt_lights.wgsl")),
            ("rt_light", RT_LIGHT),
            ("rt_hit_plan", include_str!("shaders/rt_hit_plan.wgsl")),
            ("rt_view", RT_VIEW),
            ("rt_gi", include_str!("shaders/rt_gi.wgsl")),
            ("rt_reflect", include_str!("shaders/rt_reflect.wgsl")),
            ("rt_shadows", include_str!("shaders/rt_shadows.wgsl")),
        ] {
            let direct = src.matches("cull_faces[").count();
            let allowed = if name == "rt_common" { 5 } else { 0 };
            assert_eq!(direct, allowed, "{name} indexes cull_faces itself");
        }
    }

    /// The ray queries a block's statements store into, by their names.
    fn ray_query_stores(module: &naga::Module, function: &naga::Function, block: &naga::Block, found: &mut Vec<String>) {
        for statement in block.iter() {
            match statement {
                naga::Statement::Store { pointer, .. } => {
                    if let naga::Expression::LocalVariable(local) = function.expressions[*pointer] {
                        let local = &function.local_variables[local];
                        if matches!(module.types[local.ty].inner, naga::TypeInner::RayQuery { .. }) {
                            found.push(local.name.clone().unwrap_or_default());
                        }
                    }
                }
                naga::Statement::Block(inner) => ray_query_stores(module, function, inner, found),
                naga::Statement::If { accept, reject, .. } => {
                    ray_query_stores(module, function, accept, found);
                    ray_query_stores(module, function, reject, found);
                }
                naga::Statement::Switch { cases, .. } => {
                    for case in cases {
                        ray_query_stores(module, function, &case.body, found);
                    }
                }
                naga::Statement::Loop { body, continuing, .. } => {
                    ray_query_stores(module, function, body, found);
                    ray_query_stores(module, function, continuing, found);
                }
                _ => {}
            }
        }
    }

    // A `var` declared in a loop is set to zero again at each pass, and for a
    // ray query that is an assignment, which Metal's compiler refuses
    // (`intersection_query` has no `operator=`): the pipeline is not made and
    // every frame that binds it is dropped. Vulkan and Direct3D take it.
    #[test]
    fn no_ray_query_is_declared_in_a_loop() {
        for (name, src) in rt_sources() {
            let module = parsed(name, &src);
            let functions = module
                .functions
                .iter()
                .map(|(_, f)| f)
                .chain(module.entry_points.iter().map(|e| &e.function));
            for function in functions {
                let mut found = Vec::new();
                ray_query_stores(&module, function, &function.body, &mut found);
                assert!(
                    found.is_empty(),
                    "{name}: `{}` declares the ray queries {found:?} in a loop",
                    function.name.as_deref().unwrap_or("?")
                );
            }
        }
    }

    /// Reads skeleton `key`'s faces: one of `indices` indices per record,
    /// at `x`.
    fn read(t: &mut BTreeMap<u32, Skeleton>, key: u32, records: &[u32], indices: u32, x: f32) {
        let mut model = glam::Mat4::IDENTITY.to_cols_array_2d();
        model[3][0] = x;
        t.entry(key).or_default().read(records.iter().map(|&record| {
            let face = Posed {
                record,
                base_vertex: 0,
                first_index: 0,
                index_count: indices,
                opaque: true,
                strands: false,
            };
            (face, model, 0)
        }));
    }

    fn choose(t: &mut BTreeMap<u32, Skeleton>) -> Vec<(u32, bool)> {
        let mut out = Faces::default();
        choose_rebuilds(&[], &[], glam::Vec3::ZERO, None, NEAREST_VERTICES, POSED_VERTICES, t, &mut out);
        out.groups.iter().map(|g| (g.key, g.rebuild)).collect()
    }

    #[test]
    fn rt_shadows_a_still_skeleton_keeps_its_level() {
        let mut t = BTreeMap::new();
        read(&mut t, 0, &[1], 300, 5.0);
        assert_eq!(choose(&mut t), vec![(0, true)]);
        // its faces are not read again while none changes
        assert_eq!(choose(&mut t), vec![(0, false)]);
        // less than a pixel shows at 5 m (`drift_allowed`: 4.2 mm): kept
        read(&mut t, 0, &[1], 300, 5.003);
        assert_eq!(choose(&mut t), vec![(0, false)]);
        // further: built again
        read(&mut t, 0, &[1], 300, 5.05);
        assert_eq!(choose(&mut t), vec![(0, true)]);
        assert_eq!(choose(&mut t), vec![(0, false)]);
        // another face set: built again even when still
        read(&mut t, 0, &[1, 2], 300, 5.05);
        assert_eq!(choose(&mut t), vec![(0, true)]);
        // its last face gone: no skeleton
        read(&mut t, 0, &[], 300, 5.05);
        assert_eq!(choose(&mut t), vec![]);
    }

    /// The motions of the groups of one round of [`choose_rebuilds`], with
    /// `palettes` on the GPU.
    fn motions(t: &mut BTreeMap<u32, Skeleton>, palettes: &[[[f32; 4]; 4]]) -> Vec<(bool, Motion)> {
        let mut out = Faces::default();
        let written = std::iter::once(0..palettes.len()).collect::<Vec<_>>();
        choose_rebuilds(
            palettes,
            &written,
            glam::Vec3::ZERO,
            None,
            NEAREST_VERTICES,
            POSED_VERTICES,
            t,
            &mut out,
        );
        out.groups.iter().map(|g| (g.rebuild, g.motion)).collect()
    }

    /// A skinned skeleton of one face, placed by its own anchor.
    fn skinned(t: &mut BTreeMap<u32, Skeleton>, rf: u32) {
        let face = Posed {
            record: 1,
            base_vertex: 0,
            first_index: 0,
            index_count: 300,
            opaque: true,
            strands: false,
        };
        let model = glam::Mat4::IDENTITY.to_cols_array_2d();
        t.entry(0)
            .or_default()
            .read(std::iter::once((face, model, flags::SKINNED | flags::ANCHORED | rf)));
    }

    fn palette_at(anchor: glam::Mat4) -> Vec<[[f32; 4]; 4]> {
        let mut palettes = vec![glam::Mat4::IDENTITY.to_cols_array_2d(); crate::types::PALETTE_STRIDE as usize];
        palettes[crate::types::SKELETON_ANCHOR as usize] = anchor.to_cols_array_2d();
        palettes
    }

    #[test]
    fn rt_shadows_motion_tells_how_far_each_point_of_an_instance_came() {
        let wgsl = include_str!("shaders/rt_common.wgsl");
        assert!(wgsl.contains(&format!("const MOTION_WORDS: u32 = {MOTION_WORDS}u;")));
        // far from the region's corner, as places are
        let stood = glam::Mat4::from_translation(glam::Vec3::new(210.0, 97.0, 31.0));
        let at = glam::Vec3::new(210.3, 97.1, 32.0);
        // one that kept its place: nothing, to the bit
        let still = Motion::between(&stood, &stood);
        assert_eq!(still, Motion::default());
        assert_eq!(still.shift(at), 0.0);
        // a step of a tenth of a millimetre shows
        let step = glam::Vec3::new(0.0, 1e-4, 0.0);
        let stepped = Motion::between(&stood, &(glam::Mat4::from_translation(step) * stood));
        assert!((stepped.shift(at) - 1e-4).abs() < 2e-5, "{}", stepped.shift(at));
        // a turn about its own place moves its points by how far they are
        // from it: none where it turns, the angle a metre away
        let turned = stood * glam::Mat4::from_rotation_z(0.01);
        let turn = Motion::between(&stood, &turned);
        assert!(turn.shift(glam::Vec3::new(210.0, 97.0, 31.0)) < 1e-5);
        let out = turn.shift(glam::Vec3::new(211.0, 97.0, 31.0));
        assert!((out - 0.01).abs() < 1e-4, "{out}");
        // a place that cannot be turned back, or one not known: past what
        // any shadow keeps
        assert_eq!(Motion::between(&stood, &glam::Mat4::ZERO), Motion::UNKNOWN);
        assert_eq!(Motion::UNKNOWN.shift(at), PACE_UNKNOWN);
    }

    /// How far a point of a posed body moved is that point's own step
    /// (rt_common.wgsl `caster_shift`): none on a leg that stands while a
    /// forearm swings, as far as the forearm turns out on it, and the walk
    /// besides where the body walks. Read as its fastest joint's, the shadow
    /// of a whole avatar whose hands moved kept a frame or two of history:
    /// its edges flickered on the ground, and were spread wide to hide it.
    #[test]
    fn rt_shadows_a_posed_point_moves_by_its_own_step_gpu() {
        let common = include_str!("shaders/rt_common.wgsl").replace("\r\n", "\n");
        let function = |name: &str| {
            let from = common.find(&format!("\nfn {name}(")).unwrap_or_else(|| panic!("{name}"));
            let to = from + common[from..].find("\n}\n").expect("its end") + 3;
            common[from..to].to_string()
        };
        let constant = |name: &str| {
            let from = common.find(&format!("const {name}: u32 = ")).unwrap_or_else(|| panic!("{name}"));
            common[from..from + common[from..].find('\n').expect("its end")].to_string()
        };
        let functions: String = [
            "record_vec",
            "vertex_pos",
            "index_at",
            "cull_face",
            "skin_of",
            "motion_row",
            "pose_step",
            "caster_step",
            "caster_shift",
        ]
        .map(function)
        .concat();
        let constants = [
            "FLAG_SKINNED",
            "FLAG_ANCHORED",
            "SKELETON_ANCHOR",
            "RECORD_FLAGS",
            "RECORD_VEC4S",
            "VERTEX_WORDS",
            "SKIN_WORDS",
            "MOTION_WORDS",
        ]
        .map(constant)
        .join("\n");
        let matrix = |m: glam::Mat4| {
            let columns: Vec<String> = m.to_cols_array().iter().map(|v| format!("{v:?}")).collect();
            format!("mat4x4<f32>({})", columns.join(", "))
        };
        // high above the ground, where a place is told to half a millimetre
        let stood = glam::Mat4::from_translation(glam::Vec3::new(210.3, 97.1, 4001.7));
        let elbow = glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.3, 1.1));
        let turned = elbow * glam::Mat4::from_rotation_x(0.05);
        let walked = glam::Mat4::from_translation(glam::Vec3::new(0.03, 0.0, 0.0)) * stood;
        let run = |known: bool, walks: bool| -> Option<Vec<f32>> {
            let motion = Motion {
                pace: 0.02,
                ..if walks {
                    Motion::between(&stood, &walked)
                } else {
                    Motion::default()
                }
            };
            let words: Vec<String> = motion.words(known).iter().chain(&[0, 0]).map(|w| format!("{w}u")).collect();
            let source = format!(
                "struct SkinBind {{ inverse_bind: mat4x4<f32>, joint: vec4<u32> }}
struct CullFace {{ index_count: u32, first_index: u32, base_vertex: i32, a: u32, b: u32 }}
struct Skin {{ joints: vec4<u32>, weights: vec4<f32> }}
const CULL_FACE_WORDS: u32 = 5u;
{constants}
var<private> records: array<vec4<u32>, 16>;
var<private> palettes: array<mat4x4<f32>, 212>;
var<private> prev_palettes: array<mat4x4<f32>, 212>;
var<private> skin_binds: array<SkinBind, 2>;
var<private> vertices: array<u32, 64>;
var<private> skin: array<u32, 27>;
var<private> indices: array<u32, 5>;
var<private> cull_faces: array<u32, 5>;
var<private> posed_records: array<u32, 15> = array<u32, 15>({});
{functions}
fn rule(v: vec4<f32>) -> f32 {{
    records[RECORD_FLAGS] = vec4<u32>(FLAG_SKINNED | FLAG_ANCHORED, 0u, 0u, 0u);
    palettes[0] = {identity};
    prev_palettes[0] = palettes[0];
    palettes[1] = {};
    prev_palettes[1] = {};
    palettes[SKELETON_ANCHOR] = {};
    prev_palettes[SKELETON_ANCHOR] = {};
    skin_binds[0] = SkinBind({identity}, vec4<u32>(0u));
    skin_binds[1] = SkinBind({}, vec4<u32>(1u));
    cull_faces = array<u32, 5>(9u, 0u, 0u, 0u, 0u);
    indices = array<u32, 5>(0x00010000u, 0x00030002u, 0x00050004u, 0x00070006u, 8u);
    for (var k = 0u; k < 9u; k++) {{
        // three triangles a quarter of a metre out from the elbow: the
        // still joint's, the turning one's, and one that takes half of each
        vertices[k * VERTEX_WORDS] = bitcast<u32>(0.0);
        vertices[k * VERTEX_WORDS + 1u] = bitcast<u32>(0.55);
        vertices[k * VERTEX_WORDS + 2u] = bitcast<u32>(1.1);
        let turns = array<u32, 3>(0u, 65535u, 32768u)[k / 3u];
        skin[k * SKIN_WORDS] = 0x00000100u;
        skin[k * SKIN_WORDS + 1u] = (65535u - turns) | (turns << 16u);
    }}
    return caster_shift(MOTION_WORDS, 0u, u32(v.x), vec2<f32>(0.3, 0.3), vec3<f32>(210.3, 97.6, 4002.8));
}}",
                words.join(", "),
                matrix(turned),
                matrix(elbow),
                matrix(if walks { walked } else { stood }),
                matrix(stood),
                matrix(elbow.inverse()),
                identity = matrix(glam::Mat4::IDENTITY),
            );
            crate::blend_tests::evaluate(&source, &[0.0, 1.0, 2.0].map(|k| [k, 0.0, 0.0, 0.0]))
        };
        let Some(own) = run(true, false) else {
            return;
        };
        let swing = 0.25 * 0.05;
        for (got, wanted) in own.iter().zip([0.0, swing, 0.5 * swing]) {
            assert!((got - wanted).abs() < 1e-4, "{own:?}: {wanted} m expected");
        }
        // the walk is every point's
        let walks = run(true, true).expect("the same GPU");
        for (got, wanted) in walks.iter().zip([0.03, 0.03f32.hypot(swing), 0.03f32.hypot(0.5 * swing)]) {
            assert!((got - wanted).abs() < 2e-4, "{walks:?}: {wanted} m expected");
        }
        // last frame's joints not kept: its fastest joint's, as before
        let before = run(false, false).expect("the same GPU");
        assert!(before.iter().all(|got| (got - 0.02).abs() < 1e-6), "{before:?}");
    }

    #[test]
    fn rt_shadows_the_posed_records_keep_each_instance_s_motion_before_its_own() {
        let moved = Motion {
            came: std::array::from_fn(|k| k as f32),
            pace: 0.25,
        };
        let mut list = Vec::new();
        let starts = motion_records(&mut list, false, [(Motion::default(), &[7, 8][..]), (moved, &[9][..])].into_iter());
        let more = motion_records(&mut list, true, std::iter::once((Motion::UNKNOWN, &[10][..])));
        // an instance's custom index: its records, its motion just before
        assert_eq!((starts, more), (vec![13, 28], vec![42]));
        assert_eq!(list.len(), 43);
        assert_eq!((&list[..13], &list[13..15]), (&[0u32; 13][..], &[7, 8][..]));
        let words: Vec<f32> = list[15..28].iter().map(|w| f32::from_bits(*w)).collect();
        assert_eq!(words[..12], moved.came);
        assert_eq!((words[12], list[28]), (0.25, 9));
        assert_eq!((f32::from_bits(list[41]), list[42]), (PACE_UNKNOWN, 10));
        // with last frame's joints on the GPU, a pace is told below zero, and
        // one not known, or none, as it was
        assert_eq!(f32::from_bits(moved.words(true)[12]), -0.25);
        assert_eq!(Motion::default().words(true), [0; 13]);
    }

    #[test]
    fn rt_shadows_a_skeleton_that_holds_its_pose_casts_a_still_shadow() {
        let mut t = BTreeMap::new();
        skinned(&mut t, 0);
        let stood = glam::Mat4::from_translation(glam::Vec3::new(100.0, 50.0, 20.0));
        let mut palettes = palette_at(stood);
        let at = glam::Vec3::new(100.2, 50.0, 21.0);
        // its first pose: nothing is known of the one before
        let first = motions(&mut t, &palettes);
        assert_eq!((first[0].0, first[0].1.shift(at)), (true, PACE_UNKNOWN));
        // it holds its pose: its pace falls away, to none
        let mut last = PACE_UNKNOWN;
        for frame in 0..90 {
            let m = motions(&mut t, &palettes)[0];
            assert!(!m.0 && (m.1.shift(at) < last || last == 0.0), "frame {frame}");
            last = m.1.shift(at);
        }
        assert_eq!(motions(&mut t, &palettes)[0].1, Motion::default());
        // it walks, its pose held: its level follows, and its shadow goes
        // as far as it does at each frame
        for frame in 1..4 {
            palettes[crate::types::SKELETON_ANCHOR as usize] =
                (glam::Mat4::from_translation(glam::Vec3::new(0.05 * frame as f32, 0.0, 0.0)) * stood).to_cols_array_2d();
            let (rebuilt, motion) = motions(&mut t, &palettes)[0];
            assert!(
                !rebuilt && (motion.shift(at) - 0.05).abs() < 1e-4,
                "frame {frame}: {}",
                motion.shift(at)
            );
        }
        // it stops: still again at once
        assert_eq!(motions(&mut t, &palettes)[0].1, Motion::default());
    }

    #[test]
    fn rt_shadows_a_pose_built_again_counts_in_its_skeleton_s_pace() {
        let mut t = BTreeMap::new();
        skinned(&mut t, 0);
        let mut palettes = palette_at(glam::Mat4::IDENTITY);
        motions(&mut t, &palettes);
        for _ in 0..90 {
            motions(&mut t, &palettes);
        }
        // a joint turns where it is (an eye): past what a shadow shows a
        // metre from it, its level is built again, and no shadow moves
        palettes[5] = glam::Mat4::from_rotation_x(0.5).to_cols_array_2d();
        assert_eq!(motions(&mut t, &palettes)[0], (true, Motion::default()));
        // a joint goes two centimetres from its place (a hand that sways):
        // its level is built again, and its shadow jumps by as much
        let jump = 0.02;
        let hand = |at: f32| glam::Mat4::from_translation(glam::Vec3::new(0.0, at, 0.0)).to_cols_array_2d();
        palettes[3] = hand(jump);
        let (rebuilt, motion) = motions(&mut t, &palettes)[0];
        assert!(rebuilt && (motion.pace - jump).abs() < 1e-6, "{}", motion.pace);
        // then its pace is that jump over the frames it counts for, less
        // at each frame its pose holds
        let (rebuilt, after) = motions(&mut t, &palettes)[0];
        assert!(
            !rebuilt && after.pace < jump / PACE_FRAMES && after.pace > jump / PACE_FRAMES / 2.0,
            "{}",
            after.pace
        );
        // an idle animation: such a jump every ten frames is a pace of a
        // tenth of it a frame, between two of them
        for frame in 0..200 {
            if frame % 10 == 0 {
                palettes[3] = hand(if frame % 20 == 0 { 0.0 } else { jump });
            }
            motions(&mut t, &palettes);
        }
        let idle = t[&0].pace;
        assert!(idle > jump / 20.0 && idle < jump / 5.0, "{idle}");
    }

    #[test]
    fn rt_shadows_live_morphs_move_the_faces_that_have_them_only() {
        let weights = crate::types::LIVE_MORPH_WEIGHTS as usize;
        for (rf, expected) in [(0, 0.0), (flags::LIP_SYNC, MORPH_REACH)] {
            let mut t = BTreeMap::new();
            skinned(&mut t, rf);
            let mut palettes = palette_at(glam::Mat4::IDENTITY);
            palettes[weights] = [[0.0; 4]; 4];
            for _ in 0..92 {
                motions(&mut t, &palettes);
            }
            // a blink: one weight goes to its full
            palettes[weights][1][3] = 1.0;
            palettes[weights][0][0] = 1.0;
            let (rebuilt, motion) = motions(&mut t, &palettes)[0];
            assert!(rebuilt && (motion.pace - expected).abs() < 1e-6, "{rf}: {}", motion.pace);
        }
    }

    #[test]
    fn rt_shadows_rebuilds_go_nearest_first_within_the_budget() {
        let mut t = BTreeMap::new();
        let big = (REBUILD_TRIANGLES * 3 / 2) as u32;
        let [a, b, c, d] = [1, 2, 3, 4].map(|k| k * crate::types::PALETTE_STRIDE);
        for (key, x) in [(a, 30.0), (b, 3.0), (c, 10.0), (d, 20.0)] {
            read(&mut t, key, &[key], big, x);
        }
        // the nearest, then the next two fill the budget: the farthest
        // waits for a later frame
        assert_eq!(choose(&mut t), vec![(a, false), (b, true), (c, true), (d, true)]);
        assert_eq!(choose(&mut t), vec![(a, true), (b, false), (c, false), (d, false)]);
    }

    /// An avatar of more triangles than a frame's budget walks, in the hat
    /// it wears (nearer the eye than its body), behind a light one that
    /// walks too: its levels follow it at every frame, the hat's with the
    /// body's.
    #[test]
    fn rt_shadows_a_heavy_skeleton_that_walks_is_not_left_behind_a_light_one() {
        let mut t = BTreeMap::new();
        let heavy = (REBUILD_TRIANGLES * 4) as u32;
        let stride = crate::types::PALETTE_STRIDE;
        let (light, body, hat) = (stride, 2 * stride, 2 * stride + crate::types::SKELETON_ANCHOR + 2);
        for step in 0..6 {
            let walked = step as f32 * 0.05;
            read(&mut t, light, &[1], 300, 3.0 + walked);
            read(&mut t, body, &[2], heavy, 5.0 + walked);
            read(&mut t, hat, &[3], 300, 4.6 + walked);
            assert_eq!(choose(&mut t), vec![(light, true), (body, true), (hat, true)], "frame {step}");
        }
        // alone, it is the nearest: its hat does not take its turn
        read(&mut t, light, &[], 300, 3.0);
        for step in 6..12 {
            let walked = step as f32 * 0.05;
            read(&mut t, body, &[2], heavy, 5.0 + walked);
            read(&mut t, hat, &[3], 300, 4.6 + walked);
            assert_eq!(choose(&mut t), vec![(body, true), (hat, true)], "frame {step}");
        }
    }

    /// Two avatars that walk hold more triangles together than a frame
    /// poses: the farther one waits, and is counted as waiting, rather
    /// than be sent to a frame that would leave its level out. It is built
    /// when the nearer one stands.
    #[test]
    fn rt_shadows_no_more_is_built_than_a_frame_poses() {
        let mut t = BTreeMap::new();
        let stride = crate::types::PALETTE_STRIDE;
        let (near, far) = (stride, 2 * stride);
        let (large, larger) = ((POSED_VERTICES / 2) as u32, (POSED_VERTICES * 3 / 4) as u32);
        let choose_waiting = |t: &mut BTreeMap<u32, Skeleton>| {
            let mut out = Faces::default();
            choose_rebuilds(&[], &[], glam::Vec3::ZERO, None, NEAREST_VERTICES, POSED_VERTICES, t, &mut out);
            let posed: u64 = out.groups.iter().filter(|g| g.rebuild).map(|g| g.vertices as u64).sum();
            assert!(posed <= POSED_VERTICES, "{posed} vertices to pose");
            (out.groups.iter().map(|g| (g.key, g.rebuild)).collect::<Vec<_>>(), out.waiting)
        };
        for step in 0..4 {
            let walked = step as f32 * 0.5;
            read(&mut t, near, &[1], larger, 3.0 + walked);
            read(&mut t, far, &[2], large, 9.0 + walked);
            assert_eq!(choose_waiting(&mut t), (vec![(near, true), (far, false)], 1), "frame {step}");
        }
        read(&mut t, far, &[2], large, 11.0);
        assert_eq!(choose_waiting(&mut t), (vec![(near, false), (far, true)], 0));
    }

    /// Six detailed avatars that all move: at the least budget two are
    /// built at a frame and four wait, each in turn; with the budget of a
    /// card that has the time, all six are built at every frame and none
    /// waits (their skin took the shadow of their own stale level).
    #[test]
    fn rt_shadows_a_budget_past_the_least_builds_the_whole_group() {
        let stride = crate::types::PALETTE_STRIDE;
        let each = (POSED_VERTICES * 3 / 8) as u32;
        let run = |budget: u64| {
            let mut t = BTreeMap::new();
            let mut built = [0u32; 6];
            let (mut waiting, mut waited) = (0, 0);
            for step in 0..12 {
                for k in 0..6u32 {
                    read(&mut t, (k + 1) * stride, &[k + 1], each, 3.0 * (k + 1) as f32 + step as f32 * 0.5);
                }
                let mut out = Faces::default();
                choose_rebuilds(&[], &[], glam::Vec3::ZERO, None, NEAREST_VERTICES, budget, &mut t, &mut out);
                let posed: u64 = out.groups.iter().filter(|g| g.rebuild).map(|g| g.vertices as u64).sum();
                assert!(posed <= budget, "{posed} vertices to pose in {budget}");
                for g in out.groups.iter().filter(|g| g.rebuild) {
                    built[(g.key / stride - 1) as usize] += 1;
                }
                waiting = waiting.max(out.waiting);
                waited = waited.max(out.waited);
            }
            (built, waiting, waited)
        };
        let (built, waiting, waited) = run(POSED_VERTICES);
        assert_eq!(waiting, 4);
        assert!(waited >= 2, "the longest wait: {waited} frames");
        assert!(built.iter().all(|&n| n >= 1), "each has its turn: {built:?}");
        assert_eq!(built.iter().sum::<u32>(), 24);
        assert_eq!(run(POSED_VERTICES * 4), ([12; 6], 0, 0));
    }

    /// The budget follows what the card is measured to pose and build in
    /// its share of a frame, between the least and the device's ceiling.
    #[test]
    fn rt_shadows_the_pose_budget_follows_the_cards_time() {
        let (least, ceiling) = (POSED_VERTICES, NEAREST_VERTICES);
        // within its share (3.2 million vertices in 1.06 ms of a 13.3 ms
        // frame): what fits in the share at that pace
        let fits = next_budget(least, 3.2e6, 1.06, 13.3, POSE_SHARE, ceiling);
        assert!((5_900_000..6_100_000).contains(&fits), "{fits}");
        // ... four times as much at most, and no more than the device holds
        assert_eq!(next_budget(least, 3.2e6, 0.1, 13.3, POSE_SHARE, ceiling), least * 4);
        assert_eq!(next_budget(least * 2, 3.2e6, 0.1, 13.3, POSE_SHARE, ceiling), ceiling);
        assert_eq!(next_budget(least, 3.2e6, 0.1, 13.3, POSE_SHARE, least * 2), least * 2);
        // past its share: down to what fits, by half at most, never under
        // the least
        let down = next_budget(ceiling, 10.5e6, 2.25, 13.3, POSE_SHARE, ceiling);
        assert!((9_200_000..9_400_000).contains(&down), "{down}");
        assert_eq!(next_budget(ceiling, 10.5e6, 12.0, 13.3, POSE_SHARE, ceiling), ceiling / 2);
        assert_eq!(next_budget(least, 3.2e6, 12.0, 13.3, POSE_SHARE, ceiling), least);
        // a card slower than the least needs keeps the least
        assert_eq!(next_budget(least, 4.0e6, 9.0, 33.3, POSE_SHARE, ceiling), least);
        // within its share a budget is never taken back, however little
        // was posed
        assert_eq!(next_budget(ceiling, 3000.0, 0.3, 13.3, POSE_SHARE, ceiling), ceiling);
        // a frame that stood still gives the share of POSE_FRAME_MS
        assert_eq!(next_budget(least, 4.0e6, 12.0, 5000.0, POSE_SHARE, ceiling), least);
        let slow = next_budget(least, 4.0e6, 6.0, 5000.0, POSE_SHARE, ceiling);
        assert!((4_900_000..5_100_000).contains(&slow), "{slow}");
        // half the share of a frame twice as long: as much
        let half = next_budget(least, 3.2e6, 1.06, 26.6, POSE_SHARE / 2.0, ceiling);
        assert!((5_900_000..6_100_000).contains(&half), "{half}");
        // nothing posed, or no measure: as it was
        for (posed, ms, frame) in [(0.0, 1.0, 13.3), (3.2e6, 0.0, 13.3), (3.2e6, f64::NAN, 13.3), (3.2e6, 1.0, 0.0)] {
            assert_eq!(next_budget(least * 2, posed, ms, frame, POSE_SHARE, ceiling), least * 2);
        }
    }

    #[test]
    fn rt_shadows_what_a_timer_weighs_is_of_the_frames_whose_times_it_took() {
        let mut weighed = Weighed::default();
        // read and accepted
        weighed.frame(100);
        weighed.stamped(0);
        weighed.taken(0, true);
        // its timestamps are refused
        weighed.frame(900);
        weighed.stamped(1);
        weighed.taken(1, false);
        // not timed
        weighed.frame(500);
        // still in flight at the report: the next one's
        weighed.frame(300);
        weighed.stamped(2);
        assert_eq!(weighed.report(), 100);
        weighed.taken(2, true);
        assert_eq!(weighed.report(), 300);
        assert_eq!(weighed.report(), 0);
    }

    /// The budget's measure is of the frames whose GPU times are read. A
    /// timer that reads one frame in eight (Metal, [`Later`]), with the
    /// levels built again one frame in eight (`AURORA_RT_POSE_EVERY=8`),
    /// reads every build's frame or none: the vertices of the frames it
    /// did not read are in no time it has.
    #[test]
    fn rt_shadows_the_pose_budget_measures_the_frames_whose_times_are_read() {
        let (least, ceiling) = (POSED_VERTICES, NEAREST_VERTICES);
        let frame_ms = 13.3;
        // a build's frame poses the least in half its share of the frame:
        // the card has the time for twice as much; a frame between poses
        // nothing, and its marks and its top level take 0.05 ms
        let (built, between) = (frame_ms * POSE_SHARE / 2.0, 0.05);
        let budget_after = |read: u64| {
            let mut paced = Paced::new(std::time::Instant::now());
            let mut weighed = Weighed::default();
            let (mut gpu_ms, mut samples) = (0.0, 0u32);
            for frame in 0..Timer::REPORT as u64 {
                paced.frames += 1;
                paced.ms += frame_ms;
                let builds = ceiling_at(frame, 8, ceiling) > 0;
                weighed.frame(if builds { least } else { 0 });
                if frame % u64::from(Later::EVERY) == read {
                    let slot = samples as usize % RING;
                    weighed.stamped(slot);
                    weighed.taken(slot, true);
                    gpu_ms += if builds { built } else { between };
                    samples += 1;
                }
            }
            let frame_ms = paced.ms / f64::from(paced.frames);
            next_budget(
                least,
                weighed.report() as f64 / f64::from(samples),
                gpu_ms / f64::from(samples),
                frame_ms,
                POSE_SHARE,
                ceiling,
            )
        };
        // the frames read posed nothing: no measure, the budget as it was
        assert_eq!(budget_after(4), least);
        // the frames read are the builds': twice what they posed fits
        let fits = budget_after(0);
        assert!((least * 2 - 16..=least * 2 + 16).contains(&fits), "{fits} of {least}");
    }

    /// The budget stays at the least while the video memory is short: from
    /// a reading with nothing free past the margin until one with room for
    /// what the budget adds, and so at the first reading (the budget gave
    /// its buffer back, and the next reading found that room).
    #[test]
    fn rt_shadows_the_pose_budget_waits_for_video_memory() {
        // (12.6 million vertices of 16 bytes, twice)
        assert_eq!(POSE_MEMORY >> 20, 384);
        for (held, allowance, holds) in [
            (None, 0, true),
            (None, POSE_MEMORY - 1, true),
            (None, POSE_MEMORY, false),
            (Some(false), 1, false),
            (Some(false), 0, true),
            (Some(true), POSE_MEMORY - 1, true),
            (Some(true), POSE_MEMORY, false),
        ] {
            assert_eq!(memory_holds(held, allowance), holds, "{held:?} {allowance}");
        }
    }

    /// The nearest avatar holds more vertices than a frame poses: it is
    /// built all the same, with what it wears, and the pose pass places
    /// every skeleton chosen. Left out there, it cast no shadow at all (the
    /// traced shadows stand in for the shadow maps). The others wait.
    #[test]
    fn rt_shadows_the_nearest_avatar_is_posed_whatever_its_size() {
        let mut t = BTreeMap::new();
        let stride = crate::types::PALETTE_STRIDE;
        let (body, hat, other) = (stride, stride + crate::types::SKELETON_ANCHOR + 2, 2 * stride);
        let huge = (POSED_VERTICES * 3 / 2) as u32;
        for step in 0..3 {
            let walked = step as f32 * 0.5;
            read(&mut t, body, &[1], huge, 3.0 + walked);
            read(&mut t, hat, &[2], 300, 3.0 + walked);
            read(&mut t, other, &[3], 300, 9.0 + walked);
            let mut out = Faces::default();
            choose_rebuilds(&[], &[], glam::Vec3::ZERO, None, NEAREST_VERTICES, POSED_VERTICES, &mut t, &mut out);
            let chosen: Vec<_> = out.groups.iter().map(|g| (g.key, g.rebuild)).collect();
            assert_eq!(chosen, vec![(body, true), (hat, true), (other, false)], "frame {step}");
            assert_eq!(out.waiting, 1, "frame {step}");
            let (mut offsets, mut table) = (Vec::new(), Vec::new());
            let posed = place_groups(&out, NEAREST_VERTICES, &mut offsets, &mut table);
            assert_eq!(offsets, vec![(0, 0), (1, huge)], "frame {step}");
            assert_eq!(posed, huge as u64 + 300);
        }
        // it stands: the other one's turn
        read(&mut t, other, &[3], 300, 12.0);
        assert_eq!(choose(&mut t), vec![(body, false), (hat, false), (other, true)]);
    }

    /// An avatar of more vertices than the device poses at once is never
    /// built, and is counted as waiting: the next nearest is built in its
    /// place at every frame, the others within what a frame poses.
    #[test]
    fn rt_shadows_an_avatar_past_the_ceiling_waits_and_the_next_is_the_nearest() {
        let mut t = BTreeMap::new();
        let stride = crate::types::PALETTE_STRIDE;
        let (giant, next, far) = (stride, 2 * stride, 3 * stride);
        let ceiling = POSED_VERTICES;
        let (past, heavy) = ((ceiling + 2) as u32, (REBUILD_TRIANGLES * 4) as u32);
        for step in 0..3 {
            let walked = step as f32 * 0.5;
            read(&mut t, giant, &[1], past, 3.0 + walked);
            read(&mut t, next, &[2], heavy, 6.0 + walked);
            read(&mut t, far, &[3], 300, 9.0 + walked);
            let mut out = Faces::default();
            choose_rebuilds(&[], &[], glam::Vec3::ZERO, None, ceiling, POSED_VERTICES, &mut t, &mut out);
            let chosen: Vec<_> = out.groups.iter().map(|g| (g.key, g.rebuild)).collect();
            assert_eq!(chosen, vec![(giant, false), (next, true), (far, true)], "frame {step}");
            assert_eq!(out.waiting, 1, "frame {step}");
            let (mut offsets, mut table) = (Vec::new(), Vec::new());
            let posed = place_groups(&out, ceiling, &mut offsets, &mut table);
            assert_eq!(offsets, vec![(1, 0), (2, heavy)], "frame {step}");
            assert!(posed <= ceiling, "{posed} vertices to pose");
        }
    }

    #[test]
    fn rt_shadows_the_nearest_avatars_ceiling_follows_the_device() {
        let ceiling = |buffer: u64, binding: u64| {
            let limits = wgpu::Limits {
                max_buffer_size: buffer,
                max_storage_buffer_binding_size: binding,
                ..Default::default()
            };
            posed_ceiling(&limits)
        };
        // a card that holds gigabytes: the constant
        assert_eq!(ceiling(4 << 30, 4 << 30), NEAREST_VERTICES);
        // wgpu's default limits (256 MiB a buffer, 128 MiB bound): 8 million
        assert_eq!(ceiling(256 << 20, 128 << 20), 1 << 23);
        // a power of two within the device's: 200 MB hold 12.5 million
        assert_eq!(ceiling(200_000_000, 200_000_000), 1 << 23);
        // (the floor is what a frame poses, the 64 MiB the pass took before)
        assert_eq!(ceiling(48 << 20, 48 << 20), POSED_VERTICES);
    }

    /// The nearest walks at every frame and fills the budget alone: the
    /// others that move are still built again in turn, the near ones more
    /// often than the far ones, and none waits for ever.
    #[test]
    fn rt_shadows_no_skeleton_that_moves_waits_for_ever() {
        let mut t = BTreeMap::new();
        let heavy = (REBUILD_TRIANGLES * 4) as u32;
        let stride = crate::types::PALETTE_STRIDE;
        let places = [(1u32, 3.0f32), (2, 6.0), (3, 12.0), (4, 24.0), (5, 48.0)];
        let mut built = [0u32; 6];
        let mut waited = [0u32; 6];
        let mut longest = [0u32; 6];
        for step in 0..240 {
            for (k, x) in places {
                read(&mut t, k * stride, &[k], heavy, x + step as f32 * 0.5);
            }
            for (key, rebuilt) in choose(&mut t) {
                let k = (key / stride) as usize;
                if rebuilt {
                    built[k] += 1;
                    waited[k] = 0;
                } else {
                    waited[k] += 1;
                    longest[k] = longest[k].max(waited[k]);
                }
            }
        }
        assert_eq!(built[1], 240, "the nearest at every frame");
        assert!(built[2] > built[3] && built[3] > built[4] && built[4] > built[5], "{built:?}");
        assert!(built[5] >= 8, "{built:?}");
        assert!(longest.iter().all(|&w| w <= 60), "{longest:?}");
    }

    #[test]
    fn rt_shadows_a_skeleton_s_joints_are_read_when_written() {
        let stride = crate::types::PALETTE_STRIDE as usize;
        let mut palettes = vec![glam::Mat4::IDENTITY.to_cols_array_2d(); 2 * stride];
        let mut t = BTreeMap::new();
        read(&mut t, 0, &[1], 300, 5.0);
        read(&mut t, stride as u32, &[2], 300, 5.0);
        let mut choose = |palettes: &[[[f32; 4]; 4]], written: &[std::ops::Range<usize>]| {
            let mut out = Faces::default();
            choose_rebuilds(
                palettes,
                written,
                glam::Vec3::ZERO,
                None,
                NEAREST_VERTICES,
                POSED_VERTICES,
                &mut t,
                &mut out,
            );
            out.groups.iter().map(|g| g.rebuild).collect::<Vec<_>>()
        };
        assert_eq!(choose(&palettes, &[]), [true, true]);
        assert_eq!(choose(&palettes, &[]), [false, false]);
        // the second one's joint moves, and is written: built again
        palettes[stride + 7][3][0] = 1.0;
        assert_eq!(choose(&palettes, std::slice::from_ref(&(stride + 7..stride + 8))), [false, true]);
        assert_eq!(choose(&palettes, std::slice::from_ref(&(0..2 * stride))), [false, false]);
        // a little: kept, even written
        palettes[3][3][0] = 0.003;
        assert_eq!(choose(&palettes, std::slice::from_ref(&(0..stride))), [false, false]);
        // only what was written is read: the first one's anchor alone,
        // then the joint that moved, in a range that starts before it
        palettes[5][3][0] = 1.0;
        let anchor = crate::types::SKELETON_ANCHOR as usize;
        assert_eq!(
            choose(&palettes, &[anchor..anchor + 1, stride + anchor..stride + anchor + 1]),
            [false, false]
        );
        assert_eq!(choose(&palettes, &[2..6, stride - 1..stride + 1]), [true, false]);
        assert_eq!(choose(&palettes, &[]), [false, false]);
        let mut ranges = vec![40..50, 0..10, 10..12, 45..60, 70..71];
        merge(&mut ranges);
        assert_eq!(ranges, [0..12, 40..60, 70..71]);
        merge(&mut Vec::new());
    }

    /// A level follows its skeleton to about a pixel ([`drift_allowed`]):
    /// one the eye is close to is built again as soon as it moves, one far
    /// away keeps its level through what no pixel shows.
    #[test]
    fn rt_shadows_a_level_follows_its_skeleton_to_a_pixel() {
        assert_eq!(drift_allowed(0.3), DRIFT_LEAST);
        assert_eq!(drift_allowed(JOINT_REACH), DRIFT_LEAST);
        // the lift of a ray's start, whose part along the normal is at
        // least cos 45° of it (the start leans to the eye by half)
        let (lift_least, lift_far) = (lift("LIFT_LEAST"), lift("LIFT_FAR"));
        assert!(RT_VIEW.contains("var lift = LIFT_LEAST + LIFT_FAR * dist;") && RT_VIEW.contains("return world + off * lift;"));
        // and no more than it takes: a shadow begins that far from what
        // casts it
        assert!(lift_least < 2.0 * DRIFT_LEAST && lift_far < 2.0 * DRIFT_FAR);
        for distance in [0.0f32, 1.0, 2.0, 5.0, 20.0, 100.0, 400.0] {
            let near = (distance - JOINT_REACH).max(0.0);
            let allowed = drift_allowed(distance);
            // a pixel of a view 1,000 high and 60° from top to bottom
            assert!(
                allowed <= DRIFT_LEAST + near * 2.0 * 30f32.to_radians().tan() / 1000.0,
                "{distance}"
            );
            assert!(
                allowed < std::f32::consts::FRAC_1_SQRT_2 * (lift_least + lift_far * near),
                "{distance}"
            );
        }
        let stride = crate::types::PALETTE_STRIDE as usize;
        let mut palettes = vec![glam::Mat4::IDENTITY.to_cols_array_2d(); 2 * stride];
        let mut t = BTreeMap::new();
        read(&mut t, 0, &[1], 300, 0.5);
        read(&mut t, stride as u32, &[2], 300, 30.0);
        let mut choose = |palettes: &[[[f32; 4]; 4]]| {
            let mut out = Faces::default();
            let written = 0..2 * stride;
            choose_rebuilds(
                palettes,
                std::slice::from_ref(&written),
                glam::Vec3::ZERO,
                None,
                NEAREST_VERTICES,
                POSED_VERTICES,
                &mut t,
                &mut out,
            );
            out.groups.iter().map(|g| g.rebuild).collect::<Vec<_>>()
        };
        assert_eq!(choose(&palettes), [true, true]);
        assert_eq!(choose(&palettes), [false, false]);
        // a joint of each goes 2 mm: 10 pixels on a face seen close, a
        // tenth of one at 30 m
        palettes[3][3][0] = 0.002;
        palettes[stride + 3][3][0] = 0.002;
        assert_eq!(choose(&palettes), [true, false]);
        // then 4 cm more: the far one too
        palettes[stride + 3][3][0] = 0.042;
        assert_eq!(choose(&palettes), [false, true]);
    }

    /// A constant of the lift of a ray's start (rt_view.wgsl).
    fn lift(name: &str) -> f32 {
        let line = format!("const {name}: f32 = ");
        let from = RT_VIEW.find(&line).expect("the lift's constant") + line.len();
        RT_VIEW[from..].split(';').next().and_then(|n| n.parse().ok()).expect("a number")
    }

    /// A level that waits its turn is traced in an older pose than its
    /// skeleton is drawn in, and a ray that starts at the skin takes its
    /// shadow: while one waits, a ray starts as far off as it did before
    /// the skin was its start, and comes back slowly ([`ray_late`]). A
    /// skeleton with no level yet has no old pose to hide.
    #[test]
    fn rt_shadows_a_ray_starts_further_off_while_a_level_is_late() {
        // `AURORA_RT_POSE_EVERY=4`: the frames between leave every
        // skeleton waiting, the nearest with the others
        assert_eq!(ceiling_at(8, 4, NEAREST_VERTICES), NEAREST_VERTICES);
        assert_eq!(ceiling_at(9, 4, NEAREST_VERTICES), 0);
        assert_eq!(ceiling_at(9, 1, NEAREST_VERTICES), NEAREST_VERTICES);
        assert_eq!(ceiling_at(9, 0, NEAREST_VERTICES), NEAREST_VERTICES);
        let mut t = BTreeMap::new();
        let mut choose = |x: f32, frame: u64| {
            read(&mut t, 0, &[1], 300, x);
            let mut out = Faces::default();
            let ceiling = ceiling_at(frame, 4, NEAREST_VERTICES);
            choose_rebuilds(&[], &[], glam::Vec3::ZERO, None, ceiling, POSED_VERTICES, &mut t, &mut out);
            (out.groups[0].rebuild, out.waiting, out.late)
        };
        // never built: it waits, with nothing to hide
        assert_eq!(choose(3.0, 1), (false, 1, None));
        assert_eq!(choose(3.0, 4), (true, 0, None));
        // it walks on: late until its turn, that far from the eye
        assert_eq!(choose(3.5, 5), (false, 1, Some(3.5)));
        assert_eq!(choose(4.0, 7), (false, 1, Some(4.0)));
        assert_eq!(choose(4.0, 8), (true, 0, None));
        // it stands: nothing to build again, nothing late
        assert_eq!(choose(4.0, 9), (false, 0, None));

        // the start goes out at once, from where the late skeleton's faces
        // begin, and nearer when a nearer one is late
        let mut late = ray_late([0.0; 2], Some(6.0));
        assert_eq!(late, [1.0, 6.0 - JOINT_REACH]);
        late = ray_late(late, Some(3.0));
        assert_eq!(late, [1.0, 3.0 - JOINT_REACH]);
        // it comes back over `LATE_FRAMES`, no further out meanwhile
        late = ray_late(late, Some(9.0));
        assert_eq!(late, [1.0, 3.0 - JOINT_REACH]);
        for _ in 0..LATE_FRAMES as usize / 2 {
            late = ray_late(late, None);
        }
        assert!((late[0] - 0.5).abs() < 1e-3 && late[1] == 3.0 - JOINT_REACH, "{late:?}");
        for _ in 0..=LATE_FRAMES as usize / 2 {
            late = ray_late(late, None);
        }
        assert_eq!(late[0], 0.0);
        // then starts from the next one that is late, wherever it stands
        late = ray_late(late, Some(9.0));
        assert_eq!(late, [1.0, 9.0 - JOINT_REACH]);
        // (one within reach of the eye: everywhere)
        assert_eq!(ray_late([0.0; 2], Some(0.4)), [1.0, 0.0]);
        // a level late one frame in six keeps it out
        for frame in 0..60 {
            late = ray_late(late, (frame % 6 == 0).then_some(9.0));
            assert!(late[0] > 0.95, "frame {frame}: {late:?}");
        }

        // out there a ray starts where it did before the skin was its
        // start: what a card that leaves levels waiting showed then
        assert_eq!((lift("LIFT_LATE"), lift("LIFT_LATE_FAR")), (0.01, 0.002));
        assert!(RT_VIEW.contains("let late = bitcast<f32>(tex_clock.z) * smoothstep(-LATE_EDGE, 0.0, dist - bitcast<f32>(tex_clock.w));"));
        assert!(RT_VIEW.contains("lift = mix(lift, LIFT_LATE + LIFT_LATE_FAR * dist, late);"));
    }

    #[test]
    fn rt_shadows_drift_counts_a_turn_at_the_joint_reach() {
        let a = glam::Mat4::IDENTITY.to_cols_array_2d();
        let b = glam::Mat4::from_rotation_z(0.01).to_cols_array_2d();
        let d = drift(&a, &b);
        assert!((d - 0.01 * JOINT_REACH).abs() < 1e-3, "{d}");
        assert_eq!(drift(&a, &a), 0.0);
    }

    /// Reads skeleton `key`'s one face, of `record`, placed by `model` and
    /// as the record flags `rf` say.
    fn read_placed(t: &mut BTreeMap<u32, Skeleton>, key: u32, record: u32, model: glam::Mat4, rf: u32) {
        let face = Posed {
            record,
            base_vertex: 0,
            first_index: 0,
            index_count: 300,
            opaque: true,
            strands: false,
        };
        t.entry(key)
            .or_default()
            .read(std::iter::once((face, model.to_cols_array_2d(), rf)));
    }

    fn choose_placed(
        t: &mut BTreeMap<u32, Skeleton>,
        palettes: &[[[f32; 4]; 4]],
        written: Option<std::ops::Range<usize>>,
    ) -> Vec<(u32, bool, [f32; 12])> {
        let mut out = Faces::default();
        let written: Vec<_> = written.into_iter().collect();
        choose_rebuilds(
            palettes,
            &written,
            glam::Vec3::ZERO,
            None,
            NEAREST_VERTICES,
            POSED_VERTICES,
            t,
            &mut out,
        );
        out.groups.iter().map(|g| (g.key, g.rebuild, g.place)).collect()
    }

    /// A skinned avatar that walks and turns, its pose unchanged: its level
    /// is not built again but follows its anchor, and its shadow stands
    /// where it does. A change of its pose builds it again.
    #[test]
    fn rt_shadows_an_avatar_s_level_follows_its_anchor() {
        let stride = crate::types::PALETTE_STRIDE as usize;
        let anchor = crate::types::SKELETON_ANCHOR as usize;
        let mut palettes = vec![glam::Mat4::IDENTITY.to_cols_array_2d(); 2 * stride];
        let key = stride as u32;
        let rf = flags::SKINNED | flags::ANCHORED;
        let then = glam::Mat4::from_translation(glam::Vec3::new(5.0, 0.0, 0.0));
        palettes[stride + anchor] = then.to_cols_array_2d();
        let mut t = BTreeMap::new();
        read_placed(&mut t, key, 1, glam::Mat4::IDENTITY, rf);
        assert_eq!(choose_placed(&mut t, &palettes, None), [(key, true, IDENTITY)]);
        // it walks a metre and turns: followed, not built
        let now = glam::Mat4::from_rotation_translation(glam::Quat::from_rotation_z(1.0), glam::Vec3::new(6.0, 0.5, 0.0));
        palettes[stride + anchor] = now.to_cols_array_2d();
        let written = Some(stride + anchor..stride + anchor + 1);
        let follow = row_major(&(now * then.inverse()).to_cols_array_2d());
        assert_eq!(choose_placed(&mut t, &palettes, written.clone()), [(key, false, follow)]);
        assert!(t[&key].lag(key, &palettes) < 1e-4);
        // its attachment points move with it, and place none of its faces
        palettes[stride + anchor + 5][3][0] = 7.0;
        let written = Some(stride + anchor + 5..stride + anchor + 6);
        assert_eq!(choose_placed(&mut t, &palettes, written.clone()), [(key, false, follow)]);
        // a joint moves in its own space: built again, where it stands
        palettes[stride + 7][3][0] = 0.3;
        let written = Some(stride + 7..stride + 8);
        assert_eq!(choose_placed(&mut t, &palettes, written.clone()), [(key, true, IDENTITY)]);
        // (built where its anchor is: it follows from there)
        assert!(!choose_placed(&mut t, &palettes, None)[0].1);
    }

    /// A worn rigid object follows its attachment point and is built again
    /// only when its own model changes; the next avatar's joints, after its
    /// point in the palettes, are not its own.
    #[test]
    fn rt_shadows_a_worn_object_follows_its_attachment_point() {
        let stride = crate::types::PALETTE_STRIDE as usize;
        let point = stride + crate::types::SKELETON_ANCHOR as usize + 3;
        let mut palettes = vec![glam::Mat4::IDENTITY.to_cols_array_2d(); 3 * stride];
        let then = glam::Mat4::from_translation(glam::Vec3::new(4.0, 0.0, 1.5));
        palettes[point] = then.to_cols_array_2d();
        let model = glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, 0.1));
        let key = point as u32;
        let mut t = BTreeMap::new();
        read_placed(&mut t, key, 1, model, flags::ANCHORED);
        assert_eq!(choose_placed(&mut t, &palettes, None), [(key, true, IDENTITY)]);
        let now = glam::Mat4::from_translation(glam::Vec3::new(4.0, 2.0, 1.5));
        palettes[point] = now.to_cols_array_2d();
        let follow = row_major(&(now * then.inverse()).to_cols_array_2d());
        assert_eq!(choose_placed(&mut t, &palettes, Some(point..point + 1)), [(key, false, follow)]);
        // the next avatar walks
        palettes[2 * stride + 9][3][0] = 3.0;
        let written = Some(2 * stride + 9..2 * stride + 10);
        assert_eq!(choose_placed(&mut t, &palettes, written.clone()), [(key, false, follow)]);
        // its own model moves on the point: built again
        read_placed(
            &mut t,
            key,
            1,
            glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.3, 0.1)),
            flags::ANCHORED,
        );
        assert_eq!(choose_placed(&mut t, &palettes, None), [(key, true, IDENTITY)]);
    }

    /// Two heavy avatars walk, each over what a frame builds beside
    /// another: ours is built at every frame, though the other stands
    /// nearer the eye.
    #[test]
    fn rt_shadows_our_avatar_is_built_first() {
        let stride = crate::types::PALETTE_STRIDE;
        let heavy = (REBUILD_TRIANGLES * 6) as u32;
        let (other, ours) = (stride, 2 * stride);
        let mut t = BTreeMap::new();
        for step in 0..4 {
            let walked = step as f32 * 0.5;
            read(&mut t, other, &[1], heavy, 3.0 + walked);
            read(&mut t, ours, &[2], heavy, 5.0 + walked);
            let mut out = Faces::default();
            choose_rebuilds(
                &[],
                &[],
                glam::Vec3::ZERO,
                Some(ours),
                NEAREST_VERTICES,
                POSED_VERTICES,
                &mut t,
                &mut out,
            );
            let built: Vec<_> = out.groups.iter().map(|g| (g.key, g.rebuild)).collect();
            assert_eq!(built, [(other, false), (ours, true)], "frame {step}");
        }
        // without it, the nearest
        read(&mut t, other, &[1], heavy, 6.0);
        read(&mut t, ours, &[2], heavy, 8.0);
        assert_eq!(choose(&mut t), [(other, true), (ours, false)]);
    }

    /// A face of a test frame: its id, place, shape, traced or not, near
    /// or not.
    #[derive(Clone, Copy)]
    struct F(usize, u64, u32, bool, bool);

    /// A near, traced face at `place`.
    fn near(id: usize, place: u64) -> F {
        F(id, place, 0, true, true)
    }

    /// A far one.
    fn far(id: usize, place: u64) -> F {
        F(id, place, 0, true, false)
    }

    /// The tracker's next frame, with a look at every face: those of
    /// `faces` are there, the others are not. Whether a new still set was
    /// made, and the moving faces.
    fn frame(t: &mut StillTracker, n: &mut u64, faces: &[F]) -> (bool, Vec<usize>) {
        *n += 1;
        t.begin(t.tracks.len().max(8));
        for id in 0..t.tracks.len() {
            match faces.iter().find(|f| f.0 == id) {
                Some(&F(id, place, shape, kept, near)) => t.visit(id, *n, place, shape, 0, kept, near, true, 0),
                None if t.tracks[id].present => t.absent(id, *n, SLOT_FREED),
                None => {}
            }
        }
        quiet_end(t, *n)
    }

    /// The tracker's next frame, with no look at any face.
    fn quiet(t: &mut StillTracker, n: &mut u64) -> (bool, Vec<usize>) {
        *n += 1;
        t.begin(t.tracks.len().max(8));
        quiet_end(t, *n)
    }

    fn quiet_end(t: &mut StillTracker, n: u64) -> (bool, Vec<usize>) {
        let set = t.decide(n);
        let mut moving: Vec<usize> = t.moving().iter().map(|&id| id as usize).collect();
        moving.sort_unstable();
        (set, moving)
    }

    /// Repeats `faces` until a still set is made: the frames it took, with
    /// the moving faces of each frame before it checked by `meanwhile`.
    fn until_set(t: &mut StillTracker, n: &mut u64, faces: &[F], meanwhile: &[usize]) -> u64 {
        for frames in 1..=40 * STILL_FRAMES as u64 {
            let (set, moving) = frame(t, n, faces);
            if set {
                return frames;
            }
            assert_eq!(moving, meanwhile, "frame {frames}");
        }
        panic!("no still set");
    }

    /// The tracker's next frame while an object changes its level of
    /// detail: `leaving` are the faces of the level it leaves, `coming` those
    /// of the level it goes to (as [`PoseTracker::look`] tells them).
    fn fading(t: &mut StillTracker, n: &mut u64, leaving: &[F], coming: &[F]) -> (bool, Vec<usize>) {
        *n += 1;
        t.begin(t.tracks.len().max(8));
        for id in 0..t.tracks.len() {
            if let Some(&F(id, place, shape, ..)) = leaving.iter().find(|f| f.0 == id) {
                t.leaves(id, *n, place, shape);
            } else if let Some(&F(id, place, shape, kept, near)) = coming.iter().find(|f| f.0 == id) {
                t.visit(id, *n, place, shape, 0, kept, near, true, 0);
                t.follows(id, *n, leaving.iter().map(|f| f.0));
            } else if t.tracks[id].present {
                t.absent(id, *n, SLOT_FREED);
            }
        }
        quiet_end(t, *n)
    }

    /// How many of `levels` (a face of each) the rays meet, `moving` being
    /// the frame's.
    fn met(t: &StillTracker, moving: &[usize], levels: &[usize]) -> usize {
        levels.iter().filter(|&&id| t.in_still(id) || moving.contains(&id)).count()
    }

    #[test]
    fn rt_shadows_a_fade_changes_no_faces_geometry() {
        let face = |bits| CullFace {
            index_count: 60,
            bits,
            ..CullFace::NONE
        };
        for (own, masked) in [(pass::OPAQUE, pass::MASK), (pass::OPAQUE_2S, pass::MASK_2S)] {
            assert_eq!(shape_of(&face(own), true), shape_of(&face(masked), true));
            assert_ne!(shape_of(&face(own), false), shape_of(&face(masked), false));
        }
        assert_ne!(shape_of(&face(pass::OPAQUE), true), shape_of(&face(pass::OPAQUE_2S), true));
        assert_ne!(shape_of(&face(pass::OPAQUE), true), shape_of(&face(pass::BLEND), true));
        // the fade's start, a time, leaves the record's two low bits
        let mut record = DrawRecord::default();
        assert_eq!(fade_of(&record), 0);
        for mode in [DrawRecord::LOD_FADE_IN, DrawRecord::LOD_FADE_OUT] {
            record.identity[3] = crate::types::lod_fade_value(mode, 123_457);
            assert_eq!(fade_of(&record), mode);
        }
    }

    // An object going to another level of detail is drawn as both for a
    // quarter of a second, each pixel showing one of them, and its old level
    // goes at the end. The rays met both, and the old one alone until the
    // next set after it went: a plant's shadow was that of the two, and dark
    // spots of the old one stayed at its edges.
    #[test]
    fn rt_shadows_the_rays_meet_one_level_of_an_object_that_changes_it() {
        for face in [near, far] {
            let (mut t, mut n) = (StillTracker::default(), 0);
            for _ in 0..2 * STILL_EVERY {
                frame(&mut t, &mut n, &[face(0, 1)]);
            }
            // a fade of 15 frames, then the old level is gone
            let mut swapped = None;
            for age in 0..4 * SOON {
                let old = [face(0, 1)];
                let (set, moving) = fading(&mut t, &mut n, if age < 15 { &old } else { &[] }, &[face(1, 1)]);
                assert_eq!(met(&t, &moving, &[0, 1]), 1, "frame {age} of the change");
                if t.in_still(1) && swapped.is_none() {
                    assert!(set && !t.in_still(0), "one set swaps them");
                    swapped = Some(age);
                }
            }
            assert!(swapped.is_some_and(|age| age <= SOON), "{swapped:?}");
        }
    }

    #[test]
    fn rt_shadows_a_level_left_before_it_was_traced_hands_its_wait_on() {
        // 0 is in the set; it goes to 1, and before a set was made to 2
        let (mut t, mut n) = (StillTracker::default(), 0);
        for _ in 0..2 * STILL_EVERY {
            frame(&mut t, &mut n, &[far(0, 1)]);
        }
        for _ in 0..4 {
            fading(&mut t, &mut n, &[far(0, 1)], &[far(1, 1)]);
        }
        for age in 0..2 * SOON {
            let (_, moving) = fading(
                &mut t,
                &mut n,
                if age < 15 { &[F(1, 1, 0, true, false)] } else { &[] },
                &[far(2, 1)],
            );
            assert_eq!(met(&t, &moving, &[0, 1, 2]), 1, "frame {age} of the second change");
        }
        assert!(t.in_still(2));
        // and back to the first, in the slot it had: no wait for having gone
        for age in 0..2 * SOON {
            let (_, moving) = fading(
                &mut t,
                &mut n,
                if age < 15 { &[F(2, 1, 0, true, false)] } else { &[] },
                &[far(0, 1)],
            );
            assert_eq!(met(&t, &moving, &[0, 1, 2]), 1, "frame {age} of the way back");
        }
        assert!(t.in_still(0));
    }

    #[test]
    fn rt_shadows_a_moving_object_changes_its_level_at_once() {
        // its old level is traced with the moving faces: the new one takes
        // its place on the frame it comes
        let (mut t, mut n) = (StillTracker::default(), 0);
        for step in 0..2 * STILL_EVERY {
            frame(&mut t, &mut n, &[near(0, 1 + step)]);
        }
        assert!(!t.in_still(0));
        let place = 2 * STILL_EVERY;
        for age in 0..15 {
            let (_, moving) = fading(&mut t, &mut n, &[near(0, place + age)], &[near(1, place + age)]);
            assert_eq!(moving, [1], "frame {age}");
        }
        // one that starts to move while it waits is traced where it goes,
        // and the set drops the old one at once
        let (mut t, mut n) = (StillTracker::default(), 0);
        for _ in 0..2 * STILL_EVERY {
            frame(&mut t, &mut n, &[near(0, 1)]);
        }
        fading(&mut t, &mut n, &[near(0, 1)], &[near(1, 1)]);
        let (set, moving) = fading(&mut t, &mut n, &[near(0, 2)], &[near(1, 2)]);
        assert!(set && moving == [1] && !t.in_still(0));
    }

    #[test]
    fn rt_shadows_a_new_face_is_still_at_once() {
        let (mut t, mut n) = (StillTracker::default(), 0);
        // the first frame makes the set, with every face in it
        assert_eq!(frame(&mut t, &mut n, &[near(0, 1), far(1, 2)]), (true, vec![]));
        assert!(t.in_still(0) && t.in_still(1));
        // nothing changes: the set stands, looked at or not
        for _ in 0..3 * LATER {
            assert_eq!(frame(&mut t, &mut n, &[near(0, 1), far(1, 2)]), (false, vec![]));
        }
        for _ in 0..3 * LATER {
            assert_eq!(quiet(&mut t, &mut n), (false, vec![]));
        }
        assert!(t.in_still(0) && t.in_still(1));
    }

    #[test]
    fn rt_shadows_a_face_that_moved_comes_to_rest_with_no_look() {
        let (mut t, mut n) = (StillTracker::default(), 0);
        frame(&mut t, &mut n, &[near(0, 1), near(1, 2)]);
        assert_eq!(frame(&mut t, &mut n, &[near(0, 1), near(1, 3)]), (true, vec![1]));
        // nothing looks at it again: it is traced as moving, then a set
        // takes it back
        let mut frames = 0;
        loop {
            frames += 1;
            let (set, moving) = quiet(&mut t, &mut n);
            if set {
                assert!(moving.is_empty());
                break;
            }
            assert_eq!(moving, vec![1], "frame {frames}");
            assert!(frames < 40 * STILL_FRAMES as u64);
        }
        assert!(frames >= 2 * STILL_FRAMES as u64, "back after {frames} frames");
        assert!(t.in_still(0) && t.in_still(1));
        assert_eq!(quiet(&mut t, &mut n), (false, vec![]));
    }

    #[test]
    fn rt_shadows_a_near_face_that_moves_leaves_the_still_set_at_once() {
        let (mut t, mut n) = (StillTracker::default(), 0);
        frame(&mut t, &mut n, &[near(0, 1), near(1, 2)]);
        // face 1 moves: a new set without it, and it is traced as moving
        assert_eq!(frame(&mut t, &mut n, &[near(0, 1), near(1, 3)]), (true, vec![1]));
        assert!(t.in_still(0) && !t.in_still(1));
        // it keeps moving: no set for that
        assert_eq!(frame(&mut t, &mut n, &[near(0, 1), near(1, 4)]), (false, vec![1]));
        // it rests: among the moving ones until a set takes it back, after
        // twice STILL_FRAMES at least (it left one)
        let back = until_set(&mut t, &mut n, &[near(0, 1), near(1, 4)], &[1]);
        assert!(back >= 2 * STILL_FRAMES as u64, "back after {back} frames");
        assert!(t.in_still(1));
    }

    #[test]
    fn rt_shadows_a_far_face_that_moves_is_in_both_until_the_next_set() {
        let (mut t, mut n) = (StillTracker::default(), 0);
        frame(&mut t, &mut n, &[near(0, 1), far(1, 2)]);
        // face 1 moves once: no set for it at once, the level keeps it
        // where it was and it is traced where it is
        assert_eq!(frame(&mut t, &mut n, &[near(0, 1), far(1, 3)]), (false, vec![1]));
        assert!(t.in_still(1));
        assert_eq!(until_set(&mut t, &mut n, &[near(0, 1), far(1, 3)], &[1]), SOON);
        assert!(t.in_still(0) && !t.in_still(1));
        assert_eq!(frame(&mut t, &mut n, &[near(0, 1), far(1, 3)]), (false, vec![1]));
    }

    #[test]
    fn rt_shadows_a_face_that_goes_leaves_the_still_set() {
        // a near one quickly: its shadow stays a few frames (its slot may
        // only have been handed out again)
        let (mut t, mut n) = (StillTracker::default(), 0);
        for _ in 0..2 * STILL_EVERY {
            frame(&mut t, &mut n, &[near(0, 1), near(1, 2)]);
        }
        assert_eq!(until_set(&mut t, &mut n, &[near(0, 1)], &[]), QUICK + 1);
        assert!(t.in_still(0) && !t.in_still(1));
        // and no more often than the sets may follow each other
        assert_eq!(until_set(&mut t, &mut n, &[], &[]), STILL_EVERY);
        assert!(!t.in_still(0));
        // a far one soon
        let (mut t, mut n) = (StillTracker::default(), 0);
        frame(&mut t, &mut n, &[near(0, 1), far(1, 2)]);
        assert_eq!(until_set(&mut t, &mut n, &[near(0, 1)], &[]), SOON + 1);
        assert!(t.in_still(0) && !t.in_still(1));
    }

    #[test]
    fn rt_shadows_a_gone_face_is_counted_once_by_its_cause() {
        let (mut t, mut n) = (StillTracker::default(), 0);
        frame(&mut t, &mut n, &[far(0, 1), far(1, 2)]);
        // not found by two looks: one count; a face no set holds: none
        t.absent(1, n + 1, SLOT_FREED);
        t.absent(1, n + 2, SLOT_FREED);
        t.absent(5, n + 1, NO_GEOMETRY);
        t.other(0, n + 1, 1, 0, NOT_TRACED, 0);
        t.other(0, n + 2, 1, 0, NOT_TRACED, 0);
        assert_eq!(t.why[SLOT_FREED..], [1, 0, 1, 0]);
        // face 1 is back as it was: it never left. The next set (made
        // without face 0) forgets them: gone again later counts again
        until_set(&mut t, &mut n, &[far(1, 2)], &[]);
        t.missing(1, NO_GEOMETRY);
        assert_eq!(t.why[SLOT_FREED..], [1, 1, 1, 0]);
    }

    #[test]
    fn rt_shadows_arrivals_wait_for_the_next_set_among_the_moving() {
        let (mut t, mut n) = (StillTracker::default(), 0);
        frame(&mut t, &mut n, &[near(0, 1)]);
        // face 1 arrives: traced at once, as a moving face, and in a set
        // later (nothing is wrong meanwhile)
        assert_eq!(until_set(&mut t, &mut n, &[near(0, 1), near(1, 2)], &[1]), LATER + 1);
        assert!(t.in_still(1));
        // many arrive: a set as soon as one may be made
        let many: Vec<F> = (0..MANY + 2).map(|id| near(id, 1 + id as u64)).collect();
        let (mut t, mut n) = (StillTracker::default(), 0);
        t.tracks.resize(many.len(), Track::default());
        frame(&mut t, &mut n, &many[..2]);
        let moving: Vec<usize> = (2..many.len()).collect();
        assert_eq!(until_set(&mut t, &mut n, &many, &moving), STILL_EVERY);
        assert!(t.in_still(MANY + 1));
    }

    #[test]
    fn rt_shadows_a_face_left_behind_leaves_the_set_without_being_traced() {
        let (mut t, mut n) = (StillTracker::default(), 0);
        frame(&mut t, &mut n, &[near(0, 1), far(1, 2)]);
        // face 1 is now too far: never among the moving ones, and out of
        // the set later
        assert_eq!(until_set(&mut t, &mut n, &[near(0, 1), F(1, 2, 0, false, false)], &[]), LATER + 1);
        assert!(t.in_still(0) && !t.in_still(1));
        // the same when the eye left it behind and nothing looked at it
        let (mut t, mut n) = (StillTracker::default(), 0);
        frame(&mut t, &mut n, &[near(0, 1), far(1, 2)]);
        n += 1;
        t.begin(8);
        t.weigh(1, n, false, false);
        assert!(!t.decide(n));
        for _ in 1..LATER {
            assert_eq!(quiet(&mut t, &mut n), (false, vec![]));
        }
        assert_eq!(quiet(&mut t, &mut n), (true, vec![]));
        assert!(t.in_still(0) && !t.in_still(1));
        // and it comes back as a moving face until a set takes it
        n += 1;
        t.begin(8);
        t.weigh(1, n, true, false);
        assert!(!t.decide(n));
        assert_eq!(t.moving(), [1]);
        // and after a shift of the world's origin every face is new
        t.rebase(n + 1);
        assert_eq!(frame(&mut t, &mut n, &[near(0, 9), near(1, 8)]), (true, vec![]));
    }

    #[test]
    fn rt_shadows_another_level_of_detail_keeps_the_face_in_the_still_set() {
        let (mut t, mut n) = (StillTracker::default(), 0);
        frame(&mut t, &mut n, &[near(0, 1), near(1, 2)]);
        // face 1 has another geometry at the same place: the level keeps
        // the one it has, the face is not traced twice, and a set comes soon
        assert_eq!(frame(&mut t, &mut n, &[near(0, 1), F(1, 2, 7, true, true)]), (false, vec![]));
        assert!(t.in_still(1));
        assert_eq!(until_set(&mut t, &mut n, &[near(0, 1), F(1, 2, 7, true, true)], &[]), SOON);
        // it never left: it need not rest again
        assert!(t.in_still(1));
        assert_eq!(t.tracks[1].relapses, 0);
    }

    #[test]
    fn rt_shadows_a_face_that_stops_being_traced_leaves_the_still_set() {
        let (mut t, mut n) = (StillTracker::default(), 0);
        frame(&mut t, &mut n, &[near(0, 1), near(1, 2)]);
        // face 1 turns into a face that is not traced (a blended one):
        // the next set, which comes quickly, is without it
        n += 1;
        t.begin(8);
        t.other(1, n, 2, 0, NOT_TRACED, 0);
        assert!(!t.decide(n));
        let mut frames = 1;
        while !quiet(&mut t, &mut n).0 {
            frames += 1;
            assert!(t.in_still(1) && frames < STILL_EVERY);
        }
        assert!(t.in_still(0) && !t.in_still(1));
        assert_eq!(quiet(&mut t, &mut n), (false, vec![]));
        // a skeleton's face is known by its skeleton, a placed one is not
        t.other(1, n, 2, 0, POSED, 7);
        assert_eq!((t.skeleton(1), t.skeleton(0)), (Some(7), None));
        assert!(t.is(1, 2, 0) && !t.is(1, 3, 0));
    }

    #[test]
    fn rt_shadows_a_face_that_blinks_makes_one_set() {
        let (mut t, mut n) = (StillTracker::default(), 0);
        frame(&mut t, &mut n, &[near(0, 1), near(1, 2)]);
        // face 1 is gone a few frames and back as it was, before any set
        // was made without it: it never left, and no set is made
        for _ in 0..QUICK - 1 {
            assert_eq!(frame(&mut t, &mut n, &[near(0, 1)]), (false, vec![]));
        }
        for _ in 0..2 * LATER {
            assert_eq!(frame(&mut t, &mut n, &[near(0, 1), near(1, 2)]), (false, vec![]));
        }
        assert!(t.in_still(1) && t.tracks[1].relapses == 0);
        // gone for longer: a set drops it
        until_set(&mut t, &mut n, &[near(0, 1)], &[]);
        assert!(!t.in_still(1));
        // it then blinks, a second there and a second not: traced with
        // the moving ones when there, and no set for it
        for _ in 0..8 {
            for _ in 0..60 {
                assert_eq!(frame(&mut t, &mut n, &[near(0, 1), near(1, 2)]), (false, vec![1]));
            }
            for _ in 0..60 {
                assert_eq!(frame(&mut t, &mut n, &[near(0, 1)]), (false, vec![]));
            }
        }
        // it stays: a set takes it back, after twice STILL_FRAMES at least
        let back = until_set(&mut t, &mut n, &[near(0, 1), near(1, 2)], &[1]);
        assert!(back >= 2 * STILL_FRAMES as u64, "back after {back} frames");
        assert!(t.in_still(1));
        // the same for one that is no longer traced (a blended face) and
        // then is again
        let (mut t, mut n) = (StillTracker::default(), 0);
        frame(&mut t, &mut n, &[near(0, 1), near(1, 2)]);
        n += 1;
        t.begin(8);
        t.other(1, n, 2, 9, NOT_TRACED, 0);
        assert!(!t.decide(n));
        while !quiet(&mut t, &mut n).0 {}
        assert_eq!(t.tracks[1].relapses, 1);
        assert_eq!(frame(&mut t, &mut n, &[near(0, 1), near(1, 2)]), (false, vec![1]));
        assert!(!t.tracks[1].rests(n + STILL_FRAMES as u64));
        // another face in its slot is a new one, still from the start
        let (mut t, mut n) = (StillTracker::default(), 0);
        frame(&mut t, &mut n, &[near(0, 1), near(1, 2)]);
        until_set(&mut t, &mut n, &[near(0, 1)], &[]);
        frame(&mut t, &mut n, &[near(0, 1), near(1, 5)]);
        assert!(t.tracks[1].relapses == 0 && t.tracks[1].rests(n));
    }

    #[test]
    fn rt_shadows_a_crowd_of_small_arrivals_waits_for_its_set() {
        let many: Vec<F> = (0..MANY + 2).map(|id| near(id, 1 + id as u64)).collect();
        let (mut t, mut n) = (StillTracker::default(), 0);
        t.tracks.resize(many.len(), Track::default());
        frame(&mut t, &mut n, &many[..2]);
        // one arrives: traced at once, small or not
        assert_eq!(frame(&mut t, &mut n, &many[..3]), (false, vec![2]));
        assert!(t.emits(2, true));
        // the others arrive: the small ones are not traced before their
        // set, the large ones are, and so is the one that already was
        assert!(!frame(&mut t, &mut n, &many).0);
        assert!(t.emits(2, true) && !t.emits(3, true) && t.emits(4, false));
        assert!(!t.emits(3, true) && t.emits(4, true));
        assert_eq!(
            until_set(&mut t, &mut n, &many, &(2..many.len()).collect::<Vec<_>>()),
            STILL_EVERY - 2
        );
        assert!(t.in_still(3) && !t.tracks[3].new);
        // one that moves is traced, whatever waits
        let mut moved = many.clone();
        moved[3] = far(3, 999);
        frame(&mut t, &mut n, &moved);
        assert!(t.emits(3, true));
    }

    /// rt_common.wgsl `hit_of`, for a merged cell whose table starts at
    /// `head`: the record of the face of triangle `primitive` of
    /// `geometry`, and the triangle's number in that face.
    fn table_hit(list: &[u32], head: usize, geometry: u32, primitive: u32) -> (u32, u32) {
        let opaque = list[head];
        let masked = geometry == 1 || opaque == 0;
        let base = head + 2 + if masked { 2 * opaque as usize } else { 0 };
        if masked {
            let triangles = base + 2 * list[head + 1] as usize;
            let face = (list[triangles + primitive as usize / 2] >> (16 * (primitive & 1)) & 0xFFFF) as usize;
            return (list[base + 2 * face + 1], primitive - list[base + 2 * face]);
        }
        let (mut lo, mut hi) = (0, opaque as usize);
        while hi > lo + 1 {
            let mid = (lo + hi) / 2;
            if list[base + 2 * mid] <= primitive {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (list[base + 2 * lo + 1], primitive - list[base + 2 * lo])
    }

    #[test]
    fn rt_shadows_a_cell_s_level_has_two_geometries_and_finds_its_faces() {
        let face = |record: u32, triangles: u32, opaque: bool| Posed {
            record,
            base_vertex: 0,
            first_index: 0,
            index_count: triangles * 3,
            opaque,
            strands: false,
        };
        // the cells' faces come opaque first, in their records' order
        let mut smalls: Vec<Small> = [(7, 2, false), (3, 5, true), (9, 1, true), (4, 4, false), (8, 3, true)]
            .into_iter()
            .map(|(record, triangles, opaque)| Small {
                cell: 1,
                mark: record as u64,
                double: false,
                face: face(record, triangles, opaque),
            })
            .collect();
        let cells = cells_of(&mut smalls, &[]);
        let faces = &cells[0].faces;
        assert_eq!(faces.iter().map(|f| f.record).collect::<Vec<_>>(), [3, 8, 9, 4, 7]);
        // the opaque ones' geometry, then the masked ones'
        assert_eq!(cell_geometries(faces).collect::<Vec<_>>(), [(27, true), (18, false)]);
        let table = cell_table(faces);
        // (then the masked geometry's six triangles: four of face 0, two
        // of face 1)
        assert_eq!(table, [3, 2, 0, 3, 5, 8, 8, 9, 0, 4, 4, 7, 0, 0, 0x0001_0001]);
        // every triangle finds its face, behind another cell's table
        let mut list = vec![1, 0, 0, 99];
        let head = list.len();
        list.extend(&table);
        let mut found = Vec::new();
        for (geometry, triangles) in [(0, 9), (1, 6)] {
            for primitive in 0..triangles {
                found.push(table_hit(&list, head, geometry, primitive));
            }
        }
        let expected: Vec<(u32, u32)> = faces.iter().flat_map(|f| (0..f.index_count / 3).map(|t| (f.record, t))).collect();
        assert_eq!(found, expected);
        assert_eq!(table_hit(&list, 0, 0, 0), (99, 0));
        // a cell of masked faces alone has one geometry, and of opaque
        // faces alone
        let masked = [face(5, 2, false), face(6, 1, false)];
        assert_eq!(cell_geometries(&masked).collect::<Vec<_>>(), [(9, false)]);
        let table = cell_table(&masked);
        assert_eq!((table_hit(&table, 0, 0, 1), table_hit(&table, 0, 0, 2)), ((5, 1), (6, 0)));
        let opaque = [face(5, 2, true), face(6, 1, true)];
        assert_eq!(cell_geometries(&opaque).collect::<Vec<_>>(), [(9, true)]);
        assert_eq!(table_hit(&cell_table(&opaque), 0, 0, 2), (6, 0));
    }

    #[test]
    fn rt_shadows_a_new_origin_moves_no_face() {
        let all = [near(0, 1), near(1, 2), near(2, 3)];
        let (mut t, mut n) = (StillTracker::default(), 0);
        frame(&mut t, &mut n, &all);
        // the origin changes: a set of the faces where they are
        t.rebase(n + 1);
        assert_eq!(frame(&mut t, &mut n, &all), (true, vec![]));
        // the scene writes face 0 at its new place, then face 1: arrivals,
        // still at once, that the next set takes; neither moved
        let first = [near(0, 11), near(1, 2), near(2, 3)];
        assert_eq!(frame(&mut t, &mut n, &first), (false, vec![0]));
        assert!(t.tracks[0].rests(n) && t.tracks[0].new && t.tracks[0].relapses == 0);
        let both = [near(0, 11), near(1, 12), near(2, 3)];
        assert_eq!(frame(&mut t, &mut n, &both), (false, vec![0, 1]));
        assert!(until_set(&mut t, &mut n, &both, &[0, 1]) <= STILL_EVERY);
        assert!(t.in_still(0) && t.in_still(1) && t.why[2] == 0);
        // a second change of place is a move
        let moved = [near(0, 21), near(1, 12), near(2, 3)];
        frame(&mut t, &mut n, &moved);
        assert!(!t.tracks[0].rests(n) && t.tracks[0].relapses == 1);
        // and so is the first, once the scene has had its time (face 2
        // stood where the new origin left it)
        for _ in 0..REBASE_FRAMES {
            quiet(&mut t, &mut n);
        }
        frame(&mut t, &mut n, &[near(0, 21), near(1, 12), near(2, 13)]);
        assert!(!t.tracks[2].rests(n) && t.tracks[2].relapses == 1);
        // a face that came after the origin changed moves at its first
        let (mut t, mut n) = (StillTracker::default(), 0);
        t.rebase(1);
        frame(&mut t, &mut n, &all[..2]);
        frame(&mut t, &mut n, &all);
        until_set(&mut t, &mut n, &all, &[2]);
        frame(&mut t, &mut n, &[near(0, 1), near(1, 2), near(2, 13)]);
        assert!(!t.tracks[2].rests(n));
    }

    #[test]
    fn rt_shadows_a_frame_builds_so_many_bottom_levels() {
        // the first always, however large
        assert!(build_room(0, 0, 4 * BUILD_TRIANGLES));
        // then within the triangles
        assert!(build_room(1, 100, BUILD_TRIANGLES - 100));
        assert!(!build_room(1, 100, BUILD_TRIANGLES));
        // and within the count, however small
        assert!(build_room(BUILD_LEVELS - 1, 1000, 12));
        assert!(!build_room(BUILD_LEVELS, 1000, 12));
    }

    #[test]
    fn rt_shadows_the_levels_a_frame_had_no_time_for_wait_in_their_order() {
        let key = |n: u32| Key {
            base_vertex: 0,
            first_index: n,
            index_count: 3 * n,
            opaque: true,
        };
        // two moving faces' levels, then three the still set's queue gave
        // (5 was the next, 8 is now)
        let mut queue = vec![key(9), key(8)];
        let mut new = vec![
            (key(1), (), false),
            (key(2), (), false),
            (key(5), (), true),
            (key(6), (), true),
            (key(7), (), true),
        ];
        let mut index: HashMap<Key, usize> = new.iter().enumerate().map(|(n, e)| (e.0, n)).collect();
        // the time for three: the two others are the next again, in order
        assert_eq!(unmade(&mut new, 3, &mut queue, &mut index), (13, 0));
        assert_eq!(queue, [key(9), key(8), key(7), key(6)]);
        assert_eq!(new.iter().map(|e| e.0).collect::<Vec<_>>(), [key(1), key(2), key(5)]);
        assert!(index.len() == 3 && index[&key(5)] == 2);
        // for one: a moving face's own waits for its face to ask again
        assert_eq!(unmade(&mut new, 1, &mut queue, &mut index), (7, 1));
        assert_eq!(queue, [key(9), key(8), key(7), key(6), key(5)]);
        assert!(index.len() == 1 && index[&key(1)] == 0);
        // for all: none
        assert_eq!(unmade(&mut new, 1, &mut queue, &mut index), (0, 0));
        assert_eq!((new.len(), queue.len()), (1, 5));
    }

    #[test]
    fn rt_shadows_an_object_finds_its_faces() {
        let mut by = ByObject::default();
        let of = |by: &ByObject, object: u32| by.faces(object).collect::<Vec<_>>();
        for (face, object) in [(0, 4), (1, 9), (2, 4), (5, 4)] {
            by.set(face, object);
        }
        assert_eq!(
            (of(&by, 4), of(&by, 9), of(&by, 3), of(&by, 99)),
            (vec![5, 2, 0], vec![1], vec![], vec![])
        );
        // the middle one, the first one, then the last one go
        by.set(2, 9);
        assert_eq!((of(&by, 4), of(&by, 9)), (vec![5, 0], vec![2, 1]));
        by.set(5, NO_OBJECT);
        by.set(0, NO_OBJECT);
        by.set(0, NO_OBJECT);
        assert_eq!((of(&by, 4), of(&by, 9)), (vec![], vec![2, 1]));
        by.set(0, 4);
        assert_eq!(of(&by, 4), vec![0]);
    }

    #[test]
    fn rt_shadows_an_object_s_change_is_followed_when_its_faces_read_it() {
        let placed = CullObject {
            sphere: [1.0, 2.0, 3.0, 4.0],
            flags: object_flags::ACTIVE,
            ..CullObject::NONE
        };
        let differs = |change: fn(&mut CullObject)| {
            let mut b = placed;
            change(&mut b);
            object_differs(&placed, &b)
        };
        assert!(differs(|o| o.flags |= object_flags::HIDDEN));
        assert!(differs(|o| o.flags = 0));
        assert!(differs(|o| o.sphere[0] = 9.0));
        assert!(differs(|o| o.anchor = 3));
        // what no look reads
        assert!(!differs(|o| o.flags |= object_flags::NO_PROBE | object_flags::PHYSICAL));
        assert!(!differs(|o| o.state = 5));
        // a posed object's sphere moves each frame
        let avatar = CullObject {
            flags: object_flags::ACTIVE | object_flags::AVATAR,
            ..placed
        };
        let mut moved = avatar;
        moved.sphere[0] = 9.0;
        assert!(!object_differs(&avatar, &moved));
    }

    #[test]
    fn rt_shadows_place_and_shape_tell_a_move_from_a_level_of_detail() {
        let mut m = [[0.0f32; 4]; 4];
        for (i, c) in m.iter_mut().enumerate() {
            c[i] = 1.0;
        }
        let mut face = CullFace::NONE;
        face.index_count = 36;
        let (place, shape) = (place_of(&m), shape_of(&face, true));
        assert_eq!((place, shape), (place_of(&m), shape_of(&face, true)));
        face.index_count = 72;
        assert_ne!(shape, shape_of(&face, true));
        m[3][2] = 0.001;
        assert_ne!(place, place_of(&m));
    }

    /// A small face of a set: its record, where its model's origin is, and
    /// its mark.
    fn small(record: u32, at: [f32; 3], mark: u64) -> Small {
        let mut model = glam::Mat4::IDENTITY.to_cols_array_2d();
        model[3] = [at[0], at[1], at[2], 1.0];
        Small {
            cell: cell_of(&model),
            mark,
            double: false,
            face: Posed {
                record,
                base_vertex: 0,
                first_index: record * 6,
                index_count: 6,
                opaque: true,
                strands: false,
            },
        }
    }

    #[test]
    fn rt_shadows_small_faces_are_merged_by_cell() {
        // two cells, whatever the faces' order; one across the origin
        let mut faces = [
            small(4, [40.0, 3.0, 20.0], 1),
            small(1, [1.0, 2.0, 3.0], 1),
            small(7, [-1.0, 2.0, 3.0], 1),
            small(2, [15.0, 15.0, 15.0], 1),
        ];
        let cells = cells_of(&mut faces, &[]);
        let records = |c: &Cell| c.faces.iter().map(|f| f.record).collect::<Vec<_>>();
        assert_eq!(cells.len(), 3);
        assert!(cells.windows(2).all(|w| w[0].key < w[1].key), "by key");
        let of = |record: u32| cells.iter().find(|c| records(c).contains(&record)).expect("in a cell");
        assert_eq!(records(of(1)), [1, 2]);
        assert_eq!(of(1).vertices, 12);
        assert_eq!(records(of(4)), [4]);
        assert_eq!(records(of(7)), [7]);
        assert_eq!(cell_centre(of(1).key >> 16), glam::Vec3::splat(8.0));
        assert_eq!(cell_centre(of(7).key >> 16), glam::Vec3::new(-8.0, 8.0, 8.0));
        assert_eq!(cell_centre(of(4).key >> 16), glam::Vec3::new(40.0, 8.0, 24.0));
    }

    #[test]
    fn rt_shadows_double_sided_faces_have_parts_of_their_own() {
        // one cell: two one-sided faces and a double-sided one between them
        let mut faces = [small(1, [1.0; 3], 1), small(2, [2.0; 3], 1), small(3, [3.0; 3], 1)];
        faces[1].double = true;
        let cells = cells_of(&mut faces, &[]);
        let records = |c: &Cell| c.faces.iter().map(|f| f.record).collect::<Vec<_>>();
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[0].key >> 16, cells[1].key >> 16, "the same cell");
        assert_ne!(cells[0].key, cells[1].key, "two parts");
        assert_eq!((records(&cells[0]), cells[0].double), (vec![1, 3], false));
        assert_eq!((records(&cells[1]), cells[1].double), (vec![2], true));
        // the same faces one-sided: another version of the part
        let mut again = [small(1, [1.0; 3], 1), small(2, [2.0; 3], 1), small(3, [3.0; 3], 1)];
        let one = cells_of(&mut again, &cells);
        assert_eq!(one.len(), 1);
        assert_ne!(one[0].version, cells[0].version);
    }

    #[test]
    fn rt_shadows_faces_keep_their_sides() {
        let one_sided = CullFace {
            bits: pass::OPAQUE,
            ..CullFace::NONE
        };
        let two_sided = CullFace {
            bits: pass::MASK_2S,
            ..CullFace::NONE
        };
        let plain = DrawRecord::default();
        assert_eq!(sides_of(&one_sided, &plain), 0);
        assert_eq!(sides_of(&two_sided, &plain), SIDE_DOUBLE);
        // a glTF material drawn on both sides
        let mut gltf = DrawRecord::default();
        gltf.flags[0] |= flags::DOUBLE_SIDED;
        assert_eq!(sides_of(&one_sided, &gltf), SIDE_DOUBLE);
        // a model that mirrors the face (one axis scaled by -1), and one
        // that turns it half round (no mirror)
        let mirrored = DrawRecord {
            model: glam::Mat4::from_scale(glam::Vec3::new(-1.0, 1.0, 1.0)).to_cols_array_2d(),
            ..DrawRecord::default()
        };
        assert_eq!(sides_of(&one_sided, &mirrored), SIDE_MIRRORED);
        assert_eq!(sides_of(&two_sided, &mirrored), SIDE_DOUBLE | SIDE_MIRRORED);
        let turned = DrawRecord {
            model: glam::Mat4::from_scale(glam::Vec3::new(-1.0, -1.0, 1.0)).to_cols_array_2d(),
            ..DrawRecord::default()
        };
        assert_eq!(sides_of(&one_sided, &turned), 0);
        // the instance flags
        use wgpu::TlasInstanceFlags as F;
        assert_eq!(facing(0), F::empty());
        assert_eq!(facing(SIDE_DOUBLE), F::TRIANGLE_FACING_CULL_DISABLE);
        assert_eq!(facing(SIDE_MIRRORED), F::TRIANGLE_FLIP_FACING);
        assert_eq!(
            instance_of(5, &two_sided, &mirrored).flags,
            F::TRIANGLE_FACING_CULL_DISABLE | F::TRIANGLE_FLIP_FACING
        );
        // the shadow rays cull the faces met from their front: the ray goes
        // from the surface to the light (Vulkan's gl_RayFlagsCullFrontFacingTrianglesEXT)
        assert_eq!(Cull::default().ray_flags(), 0x20);
    }

    #[test]
    fn rt_shadows_a_blended_face_is_glass_in_an_instance_of_its_own() {
        let face = CullFace {
            bits: pass::BLEND,
            ..CullFace::NONE
        };
        let mut blended = DrawRecord::default();
        blended.flags[0] |= flags::ALPHA_BLEND;
        // glass: never opaque (each pane is a candidate), its own mask, and
        // a side bit that keeps it out of the merged cells but no flag
        let glass = instance_of(3, &face, &blended);
        assert!(glass.glass && !glass.opaque);
        assert_eq!(mask_of(&glass), GLASS as u8);
        assert_eq!(sides_of(&face, &blended), SIDE_GLASS);
        assert_eq!(glass.flags, wgpu::TlasInstanceFlags::empty());
        // an opaque face and an alpha-masked one stop the rays
        let solid = CullFace {
            bits: pass::OPAQUE,
            ..CullFace::NONE
        };
        let opaque = instance_of(1, &solid, &DrawRecord::default());
        assert!(!opaque.glass && opaque.opaque);
        assert_eq!(mask_of(&opaque), SOLID as u8);
        let mut masked = DrawRecord::default();
        masked.flags[0] |= flags::ALPHA_MASK;
        let masked = instance_of(2, &solid, &masked);
        assert!(!masked.glass && !masked.opaque);
        assert_eq!(mask_of(&masked), SOLID as u8);
    }

    /// What an avatar wears blended (hair, a sheer top) is traced apart from
    /// its solid faces, in whatever order they come: met by the rays that
    /// look for it alone. It cast no traced shadow.
    #[test]
    fn rt_shadows_worn_strands_are_a_level_of_their_own() {
        let face = |record: u32, strands: bool| Posed {
            record,
            base_vertex: 0,
            first_index: 0,
            index_count: 3,
            opaque: !strands,
            strands,
        };
        let model = |x: f32| glam::Mat4::from_translation(glam::Vec3::X * x).to_cols_array_2d();
        let parts = |worn: &[(u32, bool)]| {
            let mut skeleton = Skeleton::default();
            skeleton.read(
                worn.iter()
                    .map(|&(record, strands)| (face(record, strands), model(record as f32), 0)),
            );
            // each face keeps its own place
            for (face, at) in skeleton.faces.iter().zip(&skeleton.models) {
                assert_eq!(at[3][0], face.record as f32);
            }
            posed_parts(&skeleton.faces)
                .map(|(run, mask)| (mask, run.iter().map(|f| f.record).collect::<Vec<_>>()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            parts(&[(1, true), (2, false), (3, true), (4, false)]),
            [(SOLID, vec![2, 4]), (STRANDS, vec![1, 3])]
        );
        assert_eq!(parts(&[(1, false)]), [(SOLID, vec![1])]);
        assert_eq!(parts(&[(1, true)]), [(STRANDS, vec![1])]);
        // each mask a bit of its own, the shaders' own
        let common = include_str!("shaders/rt_common.wgsl");
        for (name, mask) in [("SOLID", SOLID), ("GLASS", GLASS), ("STRANDS", STRANDS)] {
            assert!(common.contains(&format!("const {name}: u32 = {mask}u;")), "{name}");
        }
    }

    /// The glass has a traversal of its own where the rays weigh many
    /// panes for each of them that passes (`GlassRays`), each kind of rays
    /// by its own counts.
    #[test]
    fn rt_shadows_glass_has_a_traversal_of_its_own_where_rays_weigh_much_of_it() {
        // between the two thresholds the choice stays where it is
        assert!(!glass_apart(false, 0.0, 0.0) && !glass_apart(true, 0.0, 0.0));
        assert!(!glass_apart(false, 100.0, 100.0) && glass_apart(false, 101.0, 100.0));
        assert!(glass_apart(true, 41.0, 100.0) && !glass_apart(true, 40.0, 100.0));
        // (every ray stopped behind glass: nothing to pay for)
        assert!(glass_apart(false, 1.0, 0.0));
        let reading = |rays: u32, passed: u32, weighed: u32| {
            let mut words = [0u32; GlassRays::WORDS as usize];
            words[..3].copy_from_slice(&[rays, passed, weighed]);
            // (the slots add up)
            words[21..].copy_from_slice(&[rays, passed, weighed]);
            words
        };
        // too few rays say nothing
        let mut met = GlassMet::NEW;
        assert!(!met.add(&reading(400, 0, 1600)) && !met.apart);
        // enough of them, stopped behind glass: apart, and held
        assert!(met.add(&reading(1000, 100, 4000)) && met.apart && met.since == 0);
        for _ in 0..GlassMet::HOLD - 1 {
            met.since += 1;
            assert!(!met.add(&reading(1000, 1000, 0)) && met.apart);
        }
        // (by then the panes of the first readings weigh little)
        assert!(met.weighed < GLASS_ALONG_UNDER * met.passed);
        met.since += 1;
        assert!(met.add(&reading(1000, 1000, 0)) && !met.apart);
        // no glass met: it rides along for good
        let mut met = GlassMet::NEW;
        for _ in 0..200 {
            met.since += 1;
            assert!(!met.add(&reading(4000, 1000, 0)));
        }
        assert!(met.rays.is_finite() && met.rays < 50.0 * 8000.0 + 1.0);
        assert_eq!(glass_named(None), GlassForced::Chosen);
        assert_eq!(glass_named(Some(" along ")), GlassForced::Along);
        assert_eq!(glass_named(Some("apart")), GlassForced::Apart);
        assert_eq!(glass_named(Some("sun")), GlassForced::Sun);
        assert_eq!(glass_named(Some("lamps")), GlassForced::Lamps);
        assert_eq!(glass_named(Some("alt")), GlassForced::Alternate);
        assert_eq!(glass_named(Some("on")), GlassForced::Chosen);
        // the shaders count in the words the read back takes, the lamps'
        // after the sun's
        let sun = include_str!("shaders/rt_sun_ray.wgsl");
        let shadows = include_str!("shaders/rt_shadows.wgsl");
        let lamps = include_str!("shaders/rt_lights.wgsl");
        for shader in [shadows, lamps] {
            assert!(shader.contains(&format!("const GLASS_SLOTS: u32 = {}u;", GlassRays::SLOTS)));
        }
        assert!(lamps.contains(&format!("const GLASS_LAMPS_AT: u32 = {}u;", GlassRays::WORDS)));
        assert!(lamps.contains(&format!("const GLASS_MORE_AT: u32 = {}u;", 2 * GlassRays::WORDS)));
        assert_eq!(GlassRays::BYTES, 3 * GlassRays::WORDS * 4);
        // both take the choice but on a counted pixel, and trace the
        // glass's own ray only where nothing stopped the first
        assert!(sun.contains("let own_ray = curved || apart;"));
        assert!(sun.contains("select(SOLID | GLASS, SOLID, own_ray)"));
        assert!(sun.contains("if (shadow < 0.5 && own_ray) {"));
        assert!(shadows.contains("params.soft.z > 0.5 && !counted, &far, &shift)"));
        assert!(shadows.contains("let counted = glass_tile_counts(id.xy, u32(params.soft.w));"));
        assert!(lamps.contains("glass_counts = glass_tile_counts(id, u32(params.mode.z));"));
        assert!(lamps.contains("let own_ray = curved || (glass_apart_lamps() && !glass_counts);"));
        assert!(lamps.contains("if (own_ray && far > 0.0) {"));
        assert_eq!(
            lamps
                .matches("params.mode.y > 0.5, glass_apart_sun() && !glass_counts, &far, &shift)")
                .count(),
            2
        );
        assert!(lamps.contains("let apart = glass_apart_sun() && !glass_counts;"));
        assert!(lamps.contains("params.mode.y > 0.5, apart, &far, &shift);"));
        assert_eq!(lamps.matches("glass_tally_sun(").count(), 4);
        // every way out of a lamp's ray counts it: the two stops, the end
        assert_eq!(lamps.matches("glass_tally(false);").count(), 2);
        assert_eq!(lamps.matches("glass_tally(true);").count(), 1);
    }

    #[test]
    fn rt_shadows_a_cell_whose_faces_stand_keeps_its_level() {
        let mut first = [small(1, [1.0; 3], 1), small(2, [2.0; 3], 1), small(3, [40.0; 3], 1)];
        let before = cells_of(&mut first, &[]);
        // the same faces: the same lists, and versions
        let same = cells_of(&mut first, &before);
        assert_eq!(same, before);
        assert!(same.iter().zip(&before).all(|(a, b)| Arc::ptr_eq(&a.faces, &b.faces)));
        // a face of one cell moved within it, and one came into it: that
        // cell's version changes, the other's stands
        for mut changed in [
            vec![small(1, [1.0; 3], 1), small(2, [3.0; 3], 9), small(3, [40.0; 3], 1)],
            vec![
                small(1, [1.0; 3], 1),
                small(2, [2.0; 3], 1),
                small(5, [4.0; 3], 1),
                small(3, [40.0; 3], 1),
            ],
            vec![small(1, [1.0; 3], 1), small(3, [40.0; 3], 1)],
        ] {
            let after = cells_of(&mut changed, &before);
            assert_eq!(after.len(), 2);
            assert_eq!(after[0].key, before[0].key);
            assert_ne!(after[0].version, before[0].version);
            assert_eq!(after[1], before[1]);
            assert!(Arc::ptr_eq(&after[1].faces, &before[1].faces));
        }
    }

    #[test]
    fn rt_shadows_a_full_cell_is_split_into_parts() {
        let mut faces: Vec<Small> = (0..PART_FACES as u32 + 10).map(|r| small(r, [1.0; 3], 1)).collect();
        faces.push(small(1 << 20, [40.0; 3], 1));
        let cells = cells_of(&mut faces, &[]);
        assert_eq!(cells.iter().map(|c| c.faces.len()).collect::<Vec<_>>(), [PART_FACES, 10, 1]);
        assert_eq!(cells[0].key + 1, cells[1].key, "the next part of the same cell");
        assert_eq!(cells[2].key & 0xffff, 0, "another cell starts at its first part");
        // by vertices too
        let mut large: Vec<Small> = (0..3)
            .map(|r| {
                let mut s = small(r, [1.0; 3], 1);
                s.face.index_count = PART_VERTICES / 2 + 3;
                s
            })
            .collect();
        assert_eq!(cells_of(&mut large, &[]).len(), 3);
    }

    #[test]
    fn rt_shadows_a_merged_face_is_weighed_in_steps() {
        assert_eq!(size_step(CELL - 0.1), 0.0);
        assert_eq!(size_step(16.0), 16.0);
        assert_eq!(size_step(31.9), 16.0);
        assert_eq!(size_step(32.0), 32.0);
        assert_eq!(size_step(200.0), 128.0);
        assert_eq!(size_step(-5.0), 0.0);
    }

    #[test]
    fn rt_shadows_a_top_level_far_too_large_is_made_again() {
        assert!(fits(64, 64) && fits(128, 64));
        // too small, and four times too large (after an arrival's burst)
        assert!(!fits(64, 128));
        assert!(!fits(256, 64) && !fits(65536, 1024));
    }

    #[test]
    fn rt_shadows_the_variables_force_the_options_and_leave_the_others_to_the_settings() {
        use crate::RayTracing;
        let all = RayTracing {
            shadows: true,
            lights: true,
            indirect: true,
            reflections: true,
        };
        let sun = RayTracing {
            shadows: true,
            ..Default::default()
        };
        // no variable: the settings, and nothing without the sun's shadows
        let none = Override::parse(None, None, None, None, None);
        assert_eq!(none, Override::default());
        assert_eq!(none.applied(all), all);
        assert_eq!(none.applied(sun), sun);
        assert_eq!(none.applied(RayTracing { shadows: false, ..all }), RayTracing::default());
        // empty is unset
        assert_eq!(Override::parse(Some(""), Some(" "), None, None, None), none);
        // the device has its ray queries from the start, the settings on or
        // off, but in a launch that forces the sun's shadows off
        assert!(none.opens_with_ray_queries());
        assert!(Override::parse(Some("1"), None, None, None, None).opens_with_ray_queries());
        assert!(Override::parse(None, Some("0"), Some("0"), Some("0"), None).opens_with_ray_queries());
        assert!(!Override::parse(Some("0"), None, None, None, None).opens_with_ray_queries());
        assert!(!Override::parse(Some("off"), Some("1"), None, None, None).opens_with_ray_queries());
        // forced on, over settings that are off; the others stay theirs
        let on = Override::parse(Some("1"), Some("1"), None, None, None);
        assert_eq!(on.applied(RayTracing::default()), RayTracing { lights: true, ..sun });
        assert_eq!(on.applied(all), all);
        // forced off, over settings that are on
        assert_eq!(
            Override::parse(Some("0"), None, None, None, None).applied(all),
            RayTracing::default()
        );
        assert_eq!(
            Override::parse(Some("off"), Some("1"), Some("1"), Some("1"), None).applied(all),
            RayTracing::default()
        );
        assert_eq!(Override::parse(None, Some("0"), Some("off"), Some("0"), None).applied(all), sun);
        // the culling comes with the sun's shadows: #3895's rule unless
        // asked otherwise
        assert_eq!(Override::parse(None, None, None, None, None).cull, Cull::Front);
        assert_eq!(Override::parse(Some("1"), None, None, None, None).cull, Cull::Front);
        let both = Override::parse(Some("both"), None, None, None, None);
        assert_eq!((both.cull, both.applied(RayTracing::default())), (Cull::None, sun));
        assert_eq!(Override::parse(Some(" back "), None, None, None, None).cull, Cull::Back);
        // a lamp's rays pass its prim alone unless asked otherwise
        assert!(!none.emitter_sphere);
        assert!(Override::parse(None, None, None, None, Some(" sphere ")).emitter_sphere);
        assert!(!Override::parse(None, None, None, None, Some("prim")).emitter_sphere);
    }

    /// rt_denoise.wgsl `variance_pair_at` at the middle of a floor that
    /// faces the eye, as a rule for `blend_tests::evaluate`: the sun's light
    /// the filter's passes start from there. v.x the light its history holds
    /// and v.y its frames as the history keeps them (below zero: a sharp
    /// shadow's), v.z the width (pixels) of the penumbrae of the rays stopped
    /// around it, v.w the light of every pixel around, each of one frame.
    /// `out`: with `AURORA_RT_AB`'s `few` taken out.
    fn sun_start_rule(out: bool) -> String {
        let denoise = include_str!("shaders/rt_denoise.wgsl").replace("\r\n", "\n");
        let place = &denoise[denoise.find("struct Place {").expect("the edge stops' place")..];
        let place = &place[..place.find("\n};").expect("its end") + 3];
        let constants = ["SHORT_HISTORY", "NORMAL_POWER", "ALONE", "PENUMBRA_SPAN", "VARIANCE_LEAST"];
        let mut functions = crate::blend_tests::shader_function(&denoise, "variance_pair_at", &constants);
        for name in [
            "sun_own",
            "unpack_normal",
            "inside",
            "depth_slope",
            "place_at",
            "place_of",
            "apart",
            "geometry_stops",
            "alone",
            "lone",
            "sun_passes",
            "penumbra_about",
            "pack_variances",
            "noise_floor",
            "sun_floor",
        ] {
            functions += &crate::blend_tests::shader_function(&denoise, name, &[]);
        }
        for (read, rigged) in [
            ("textureLoad(guide, ", "guide_at("),
            ("textureLoad(input, ", "input_at("),
            ("textureLoad(sun_rays, ", "ray_at("),
            ("textureStore(output, ", "store("),
        ] {
            assert!(functions.contains(read), "{read}");
            functions = functions.replace(read, rigged);
        }
        assert!(!functions.contains("texture"), "every image is the rule's own");
        format!(
            "struct Params {{ size: vec4<f32>, mode: vec4<f32> }}
struct Seen {{ first: vec4<f32>, right: vec4<f32>, down: vec4<f32> }}
var<private> params: Params;
var<private> seen: Seen;
var<private> scene: vec4<f32>;
var<private> stored: vec4<f32>;
const MIDDLE: vec2<i32> = vec2<i32>(8, 8);
fn guide_at(q: vec2<i32>, level: i32) -> vec4<f32> {{ return vec4<f32>(0.0, 0.0, 10.0, 0.25); }}
fn input_at(q: vec2<i32>, level: i32) -> vec4<f32> {{
    if (all(q == MIDDLE)) {{ return vec4<f32>(0.5, scene.x, scene.y, 16.0); }}
    return vec4<f32>(0.5, scene.w, 1.0, 16.0);
}}
fn ray_at(q: vec2<i32>, level: i32) -> vec4<f32> {{ return vec4<f32>(0.0, 1.0, scene.z / PENUMBRA_SPAN, 0.0); }}
fn store(p: vec2<i32>, c: vec4<f32>) {{ stored = c; }}
{place}
{functions}
fn rule(v: vec4<f32>) -> f32 {{
    scene = v;
    params.size = vec4<f32>(17.0, 17.0, 1.0, {SHARE_NOISE_FLOOR:?});
    seen.first = vec4<f32>(-8e-4, 8e-4, -1.0, 0.0);
    seen.right = vec4<f32>(1e-4, 0.0, 0.0, 0.0);
    seen.down = vec4<f32>(0.0, -1e-4, 0.0, {out:?});
    _ = variance_pair_at(MIDDLE);
    return stored.g;
}}",
            out = if out { 1.0 } else { 0.0 },
        )
    }

    // The shadow of something that moves keeps a frame or two of history
    // (rt_lights.wgsl `sun_behind`), and a pixel of it holds what its one ray
    // found: all the sun's light or none. The filter took that for the
    // pixel's light and stopped at it as at an edge: a ray that passed
    // through the dark end of a penumbra stayed a bright dot, and the faint
    // shadow of an arm or a leg that swings was a band of dots for as long as
    // it moved (2026-12-22, grid report). With fewer frames than tell its
    // light, a pixel starts from the mean of those around it.
    #[test]
    fn a_shadow_of_a_frame_or_two_is_filtered_from_the_mean_around_it_gpu() {
        let wide = 32.0;
        let moving = 31.0 / 32.0;
        let cases = [
            // one ray that passed, in the dark end of a wide penumbra
            [1.0, 1.0, wide, 0.0],
            [1.0, 1.0 + moving, wide, 0.0],
            // and one that was stopped, in its light end
            [0.0, 1.0, wide, 1.0],
            // two and three frames, and the frames that tell a pixel's light
            [1.0, 2.0 + moving, wide, 0.0],
            [1.0, 3.0 + moving, wide, 0.0],
            [1.0, 4.0, wide, 0.0],
            [1.0, 32.0, wide, 0.0],
            // a sharp shadow's pixel is no noise
            [1.0, -1.0, wide, 0.0],
            // no wider than the shadow's own softness (`sun_passes`): not at
            // all under two pixels, the pixels beside it under six
            [1.0, 1.0, 1.0, 0.0],
            [1.0, 1.0, 4.0, 0.0],
            [1.0, 1.0, 8.0, 0.0],
            // a pixel like those around it
            [0.0, 1.0, wide, 0.0],
            [1.0, 1.0, wide, 1.0],
        ];
        let Some(start) = crate::blend_tests::evaluate(&sun_start_rule(false), &cases) else {
            return;
        };
        let near = |value: f32, wanted: f32| (value - wanted).abs() < 2e-3;
        let (all, beside) = (1.0 / 49.0, 1.0 / 9.0);
        assert!(near(start[0], all) && near(start[1], all), "{start:?}");
        assert!(near(start[2], 1.0 - all), "{start:?}");
        assert!(start[0] < start[3] && start[3] < start[4] && start[4] < 1.0, "{start:?}");
        assert_eq!(start[5..9], [1.0; 4], "{start:?}");
        assert!(near(start[9], beside) && near(start[10], all), "{start:?}");
        assert_eq!(start[11..], [0.0, 1.0], "{start:?}");
        // `few` taken out: each from its own ray
        let own = cases.map(|case| case[0]);
        assert_eq!(
            crate::blend_tests::evaluate(&sun_start_rule(true), &cases).as_deref(),
            Some(own.as_slice())
        );
    }

    /// rt_denoise.wgsl's filter of the lamps' share and of the sun's, at the
    /// middle of what is 10 m from the eye and faces it, as a rule for
    /// `blend_tests::evaluate`. v.x what the pixel holds and v.y what each
    /// pixel around it does; v.z how those face (0: as it does, 1: 60° to
    /// the side, 2: so but for the two above and below it, 3: but for the
    /// one above) and v.w how far they are (m). `what` tells the stage and
    /// what the rule gives:
    /// - `"variance"`: `variance_pair_at`, the pixel new that frame: the
    ///   variance of its share;
    /// - `"sun"`: `variance_pair_at`, the sun's shadow of one frame in a
    ///   wide penumbra: the sun's light the passes start from;
    /// - `"share"` and `"tint"`: `cs_atrous_pair`'s first pass, each pixel's
    ///   variance 0.16 and its history of one frame: the share, and the red of
    ///   the lamps' tint; `"young"` and `"settled"`: the share, the history of
    ///   two frames and of twelve;
    /// - `"sun pass"`: that pass, the sun's variance 0.16: the sun's light.
    ///
    /// `out`: with `AURORA_RT_AB`'s `lone` taken out.
    fn lone_rule(what: &str, out: bool) -> String {
        let denoise = include_str!("shaders/rt_denoise.wgsl").replace("\r\n", "\n");
        let place = &denoise[denoise.find("struct Place {").expect("the edge stops' place")..];
        let place = &place[..place.find("\n};").expect("its end") + 3];
        let constants = [
            "SHORT_HISTORY",
            "SIGMA_LUMA",
            "NORMAL_POWER",
            "ALONE",
            "PENUMBRA_SPAN",
            "VARIANCE_LEAST",
        ];
        let mut functions = crate::blend_tests::shader_function(&denoise, "variance_pair_at", &constants);
        for name in [
            "cs_atrous_pair",
            "store_pair",
            "sun_own",
            "unpack_normal",
            "inside",
            "depth_slope",
            "place_at",
            "place_of",
            "apart",
            "geometry_stops",
            "alone",
            "lone",
            "sun_passes",
            "penumbra_about",
            "pack_variances",
            "passes_of",
            "noise_floor",
            "sun_floor",
        ] {
            functions += &crate::blend_tests::shader_function(&denoise, name, &[]);
        }
        for (read, rigged) in [
            ("@builtin(global_invocation_id) ", ""),
            ("@builtin(workgroup_id) ", ""),
            ("textureLoad(guide, ", "guide_at("),
            ("textureLoad(input, ", "input_at("),
            ("textureLoad(input_tint, ", "tint_at("),
            ("textureLoad(sun_rays, ", "ray_at("),
            ("textureStore(output, ", "store("),
            ("textureStore(output_tint, ", "store_tint("),
        ] {
            assert!(functions.contains(read), "{read}");
            functions = functions.replace(read, rigged);
        }
        assert!(!functions.contains("texture"), "every image is the rule's own");
        let frames = match what {
            "young" => 2.0,
            "settled" => 12.0,
            _ => 1.0,
        };
        let (moment, input, run) = match what {
            "variance" => (
                "held * held",
                "vec4<f32>(held, 0.0, 16.0, select(16.0, 1.0, middle))",
                "_ = variance_pair_at(MIDDLE); return abs(stored.b);",
            ),
            "sun" => (
                "0.25",
                "vec4<f32>(0.5, held, 1.0, 16.0)",
                "_ = variance_pair_at(MIDDLE); return stored.g;",
            ),
            "share" | "young" | "settled" => (
                "held * held",
                "vec4<f32>(held, 0.0, 0.16, 0.0)",
                "cs_atrous_pair(vec3<u32>(8u, 8u, 0u), vec3<u32>(1u, 1u, 0u)); return stored.r;",
            ),
            "tint" => (
                "held * held",
                "vec4<f32>(held, 0.0, 0.16, 0.0)",
                "cs_atrous_pair(vec3<u32>(8u, 8u, 0u), vec3<u32>(1u, 1u, 0u)); return stored_tint.r;",
            ),
            "sun pass" => (
                "0.25",
                "vec4<f32>(0.5, held, 0.0, 0.16)",
                "cs_atrous_pair(vec3<u32>(8u, 8u, 0u), vec3<u32>(1u, 1u, 0u)); return stored.g;",
            ),
            _ => unreachable!("{what}"),
        };
        format!(
            "struct Params {{ size: vec4<f32>, mode: vec4<f32> }}
struct Seen {{ first: vec4<f32>, right: vec4<f32>, down: vec4<f32> }}
var<private> params: Params;
var<private> seen: Seen;
var<private> scene: vec4<f32>;
var<private> stored: vec4<f32>;
var<private> stored_tint: vec4<f32>;
const MIDDLE: vec2<i32> = vec2<i32>(8, 8);
fn faces_alike(q: vec2<i32>) -> bool {{
    let o = q - MIDDLE;
    if (all(o == vec2<i32>(0)) || scene.z < 0.5) {{ return true; }}
    if (scene.z < 1.5) {{ return false; }}
    if (scene.z < 2.5) {{ return o.x == 0 && abs(o.y) == 1; }}
    return o.x == 0 && o.y == -1;
}}
fn guide_at(q: vec2<i32>, level: i32) -> vec4<f32> {{
    let middle = all(q == MIDDLE);
    let held = select(scene.y, scene.x, middle);
    // (0.634: 60° to the side, rt_history.wgsl `pack_normal`)
    return vec4<f32>(select(0.634, 0.0, faces_alike(q)), 0.0, select(scene.w, 10.0, middle), {moment});
}}
fn input_at(q: vec2<i32>, level: i32) -> vec4<f32> {{
    let middle = all(q == MIDDLE);
    let held = select(scene.y, scene.x, middle);
    return {input};
}}
fn tint_at(q: vec2<i32>, level: i32) -> vec4<f32> {{
    return vec4<f32>(select(scene.y, scene.x, all(q == MIDDLE)), 0.0, 0.0, {frames:?});
}}
fn ray_at(q: vec2<i32>, level: i32) -> vec4<f32> {{ return vec4<f32>(0.0, 1.0, 1.0, 0.0); }}
fn store(p: vec2<i32>, c: vec4<f32>) {{ stored = c; }}
fn store_tint(p: vec2<i32>, c: vec4<f32>) {{ stored_tint = c; }}
fn calm(t: vec2<i32>) -> bool {{ return false; }}
{place}
{functions}
fn rule(v: vec4<f32>) -> f32 {{
    scene = v;
    params.size = vec4<f32>(17.0, 17.0, 1.0, {SHARE_NOISE_FLOOR:?});
    params.mode = vec4<f32>(1.0, 0.0, 0.0, 0.0);
    seen.first = vec4<f32>(-8e-4, 8e-4, -1.0, 0.0);
    seen.right = vec4<f32>(1e-4, 0.0, 0.0, 0.0);
    seen.down = vec4<f32>(0.0, -1e-4, 0.0, {out:?});
    {run}
}}",
            out = if out { 2.0 } else { 0.0 },
        )
    }

    // On a wrist, a hand, the fold of a sleeve and an outline seen edge-on, a
    // pixel faces as none of those around it does, and the normals' stop
    // left the lamps' share nothing to be filtered with. Where
    // something moves, its shadow keeps a frame or two of history
    // (rt_lights.wgsl `lamp_frames`), and such a pixel showed what its few
    // rays found: under the lamps of a room the forearms and the hands of an
    // avatar that moves its arms were dotted, and Ray Reconstruction made
    // crawling blotches of the dots (2026-12-22, grid report). In a hidden
    // run of that scene 68 % of the dots were pixels of one frame and 56 % of
    // them had found less than half their weight around. Such a pixel takes
    // the pixels at its depth whatever they face, by as much as it lacks its
    // own, as the bounced light does (`alone`), while its history is shorter
    // than tells its light.
    #[test]
    fn a_pixel_alone_on_its_surface_is_filtered_with_those_at_its_depth_gpu() {
        let cases = [
            // a bright dot among the pixels of its surface
            [1.0, 0.2, 0.0, 10.0],
            // and where none of them faces as it does
            [1.0, 0.2, 1.0, 10.0],
            // those above and below it are friends enough: no others
            [1.0, 0.2, 2.0, 10.0],
            // one friend: half its lack from the others
            [1.0, 0.2, 3.0, 10.0],
            // what lies behind it is no part of it
            [1.0, 0.2, 1.0, 12.0],
            // a dark dot
            [0.0, 0.8, 1.0, 10.0],
        ];
        let Some(share) = crate::blend_tests::evaluate(&lone_rule("share", false), &cases) else {
            return;
        };
        let near = |value: f32, wanted: f32| (value - wanted).abs() < 2e-3;
        // (a neighbour's weight: e^-0.5, its light 0.8 from the pixel's and
        // the deviation 0.4, four of which are one surface's noise)
        let e = (-0.5_f32).exp();
        let with = |own: f32, others: f32, weight: f32| (own + others * weight * e) / (1.0 + weight * e);
        assert!(
            near(share[0], with(1.0, 0.2, 3.0)) && near(share[1], with(1.0, 0.2, 3.0)),
            "{share:?}"
        );
        assert!(near(share[2], with(1.0, 0.2, 1.0)), "{share:?}");
        assert!(near(share[3], with(1.0, 0.2, 0.5 + 0.5 * 2.5)), "{share:?}");
        assert!(near(share[4], 1.0) && near(share[5], with(0.0, 0.8, 3.0)), "{share:?}");
        // the lamps' tint, which the shading reads, goes with the share
        let tint = crate::blend_tests::evaluate(&lone_rule("tint", false), &cases).expect("the same GPU");
        assert!(
            share.iter().zip(&tint).all(|(&share, &tint)| near(share, tint)),
            "{share:?} {tint:?}"
        );
        // A history that tells the pixel's light keeps to its surface: the
        // narrow shade a lamp leaves between an arm and the body is a few
        // such pixels wide, and the others at their depth are in the light.
        // With them a standing body's own shadows were 4 of 255 too light
        // there, against 48 frames of its rays (hidden run, 2026-12-23).
        let alone = [cases[1], cases[5]];
        let settled = crate::blend_tests::evaluate(&lone_rule("settled", false), &alone).expect("the same GPU");
        assert!(near(settled[0], 1.0) && near(settled[1], 0.0), "{settled:?}");
        // (two frames of `SHORT_HISTORY`: two thirds of what it lacks)
        let young = crate::blend_tests::evaluate(&lone_rule("young", false), &alone).expect("the same GPU");
        assert!(
            near(young[0], with(1.0, 0.2, 2.0)) && near(young[1], with(0.0, 0.8, 2.0)),
            "{young:?}"
        );
        // a pixel new that frame has no variance of its own: it has that of
        // the pixels it is filtered with, or it is taken for a quiet one and
        // left as it is (four times over: `SHORT_HISTORY` frames tell it)
        let fresh = [cases[0], cases[1], cases[4]];
        let variance = crate::blend_tests::evaluate(&lone_rule("variance", false), &fresh).expect("the same GPU");
        let spread = ((1.0 + 48.0 * 0.04) / 49.0 - ((1.0 + 48.0 * 0.2) / 49.0_f32).powi(2)) * 4.0;
        assert!(near(variance[0], spread) && near(variance[1], spread), "{variance:?}");
        assert!(variance[2] < SHARE_NOISE_FLOOR, "{variance:?}");
        // The sun's shadow keeps to the pixels of its surface. The line of
        // shade between two fingers is such a pixel too, with full light on
        // the fingers beside it, and no ray of it is noise: with the others
        // at their depth, the creases of a hand that moves in the sun went
        // from 124 of 255 to the 148 of the skin beside them, and came back
        // dark when it stood (115; hidden run, 2026-12-23).
        let sun = crate::blend_tests::evaluate(&lone_rule("sun", false), &fresh).expect("the same GPU");
        let around = (1.0 + 48.0 * 0.2) / 49.0;
        assert!(near(sun[0], around), "{sun:?}");
        assert_eq!(sun[1..], [1.0, 1.0], "{sun:?}");
        let sun_pass = crate::blend_tests::evaluate(&lone_rule("sun pass", false), &fresh).expect("the same GPU");
        assert!(
            near(sun_pass[0], with(1.0, 0.2, 3.0)) && near(sun_pass[1], 1.0) && near(sun_pass[2], 1.0),
            "{sun_pass:?}"
        );
        // `lone` taken out: such a pixel keeps what it holds
        let out = |what: &str, cases: &[[f32; 4]]| crate::blend_tests::evaluate(&lone_rule(what, true), cases).expect("the same GPU");
        let (share, tint) = (out("share", &cases), out("tint", &cases));
        assert!(
            near(share[0], with(1.0, 0.2, 3.0)) && near(share[2], with(1.0, 0.2, 1.0)),
            "{share:?}"
        );
        assert!(near(share[3], with(1.0, 0.2, 0.5)), "{share:?}");
        assert!(near(share[1], 1.0) && near(share[4], 1.0) && near(share[5], 0.0), "{share:?}");
        assert!(near(tint[1], 1.0) && near(tint[4], 1.0) && near(tint[5], 0.0), "{tint:?}");
        let (variance, sun) = (out("variance", &fresh), out("sun", &fresh));
        assert!(near(variance[0], spread) && near(sun[0], around), "{variance:?} {sun:?}");
        assert!(variance[1] < SHARE_NOISE_FLOOR && sun[1] == 1.0, "{variance:?} {sun:?}");
    }

    // Where the rays about a pixel all disagree with its history, the lamps'
    // share is brought to them at once (`cs_lights_reuse`: the shadow of
    // something going by). Its second moment stayed that of the share it
    // had: brought from 0.2 to 0.9, the history held a mean of 0.9 with a
    // mean square of 0.05, a variance below zero, which reads as no noise at
    // all. rt_denoise.wgsl left such a pixel as it was and gave the pixels
    // new beside it, whose variance is their neighbours', none either: in
    // the wake of an arm that swings under the lamps of a room, 16 % of the
    // pixels of a skirt had a variance below zero and 95 % of its dots lay
    // within three pixels of one (2026-12-22, grid report; hidden run).
    #[test]
    fn a_history_brought_to_the_rays_keeps_its_spread_gpu() {
        let lights = include_str!("shaders/rt_lights.wgsl").replace("\r\n", "\n");
        let rule = |out: bool| {
            format!(
                "struct Params {{ tuning: vec4<f32> }}
var<private> params: Params;
{}
fn rule(v: vec4<f32>) -> f32 {{
    params.tuning = vec4<f32>(0.0, 0.0, 0.0, {:?});
    return moment_brought(v.x, v.y, v.z) - v.z * v.z;
}}",
                crate::blend_tests::shader_function(&lights, "moment_brought", &[]),
                if out { 1024.0 + 3.0 } else { 3.0 },
            )
        };
        // the moment and the share a history held, and the share it is
        // brought to
        let cases = [
            [0.05, 0.2, 0.9, 0.0],
            [0.82, 0.9, 0.1, 0.0],
            // left where it was
            [0.05, 0.2, 0.2, 0.0],
            // one light all along, and a moment that had lost its share
            [0.04, 0.2, 0.9, 0.0],
            [0.03, 0.2, 0.5, 0.0],
        ];
        let Some(spread) = crate::blend_tests::evaluate(&rule(false), &cases) else {
            return;
        };
        let near = |value: f32, wanted: f32| (value - wanted).abs() < 1e-5;
        assert!(
            near(spread[0], 0.01) && near(spread[1], 0.01) && near(spread[2], 0.01),
            "{spread:?}"
        );
        assert!(near(spread[3], 0.0) && near(spread[4], 0.0), "{spread:?}");
        // `spread` taken out: the moment it had, about another share
        let was = crate::blend_tests::evaluate(&rule(true), &cases).expect("the same GPU");
        assert!(
            near(was[0], 0.05 - 0.81) && near(was[1], 0.82 - 0.01) && near(was[2], 0.01),
            "{was:?}"
        );
    }

    #[test]
    fn rt_shadows_denoiser_copies_a_calm_tile_once_to_each_image() {
        // two images in turn: the variance pass and the first filter pass
        // fill one each, the others find the tiles there
        let passes = |kept: bool| (0..=ATROUS_PASSES).map(|k| calm_held(k, kept).0).collect::<Vec<_>>();
        assert_eq!(passes(false), [false, false, true, true, true]);
        // the first filter pass's image is kept apart: the second of the
        // two is filled a pass later
        assert_eq!(passes(true), [false, false, true, false, true]);
        // the tint is not written by the variance pass
        let tint = (0..=ATROUS_PASSES).map(|k| calm_held(k, false).1).collect::<Vec<_>>();
        assert_eq!(tint, [false, false, false, true, true]);
        // the shares' passes, however many: the first of their two images
        // is the sky pass's own, whole
        assert!(!calm_held(1, false).0 && (2..=SHARE_PASSES).all(|k| calm_held(k, false).0));
    }

    /// The table of the places the see-through rigged layers take their
    /// light at is laid out as rt_gi.wgsl writes it and common.wgsl reads
    /// it: the same slots, rows and first slot of a skeleton, and a
    /// palette entry that comes back whole from two 16-bit floats.
    #[test]
    fn rt_shadows_the_fiber_table_is_the_shaders() {
        let gi = include_str!("shaders/rt_gi.wgsl");
        let common = crate::common_wgsl();
        let slots = format!("const FIBER_SLOTS: u32 = {FIBER_SLOTS}u;");
        assert!(gi.contains(&slots) && common.contains(&slots));
        assert!(common.contains(&format!("const FIBER_PROBES: u32 = {FIBER_PROBES}u;")));
        assert!(common.contains(&format!("const FIBER_ROWS: i32 = {FIBER_ROWS};")));
        assert!(gi.contains("fibers: array<vec4<f32>, FIBER_SLOTS>,"));
        // the rows: under the two images of the layers' light, the first
        // a slot's skeleton, the six after its axes
        assert!(gi.contains("let at = vec2<i32>(i32(slot), 2 * i32(params.half.y));"));
        assert!(gi.contains("at + vec2<i32>(0, 1 + i32(a))"));
        assert!(gi.contains("at + vec2<i32>(0, 7 + i32(a))"));
        assert!(gi.contains("if (id.y < 6u && id.x < FIBER_SLOTS) {"));
        assert!(common.contains("top + 6 + rows.x"));
        assert!(common.contains("let top = size.y - FIBER_ROWS;"));
        assert!(common.contains("- vec2<i32>(0, FIBER_ROWS)) / vec2<i32>(1, 2);"));
        assert_eq!(FIBER_ROWS, 1 + 6 + 6);
        // a skeleton's first slot
        assert!(common.contains("let first = (base * 0x9E3779B1u) >> 26u;"));
        assert_eq!(1usize << (32 - 26), FIBER_SLOTS);
        assert!((0..100_000).all(|base| fiber_slot(base) < FIBER_SLOTS));
        // its palette entry, in two numbers a 16-bit float holds whole
        assert!(gi.contains("vec4<f32>(f32(base & 2047u), f32(base >> 11u), 0.0, 1.0)"));
        assert!(common.contains("u32(head.r) + (u32(head.g) << 11u) != base"));
        assert_eq!((FIBER_BASES - 1) >> 11, 2047);
        // (the palette entry plus one is whole in the constants' float)
        const { assert!(FIBER_BASES < 1 << 24) };
    }

    /// Each skeleton has a slot the shader finds: its own or one of the
    /// next few, the nearest to the eye served first, and one whose slots
    /// are all taken is left out.
    #[test]
    fn rt_shadows_each_skeleton_s_place_is_where_the_shader_looks_for_it() {
        // what common.wgsl `read_fiber_place` finds for a palette entry
        let found = |table: &[[f32; 4]], base: u32| {
            (0..FIBER_PROBES)
                .map(|k| table[(fiber_slot(base) + k) % FIBER_SLOTS])
                .take_while(|slot| slot[3] > 0.0)
                .find(|slot| slot[3] as u32 - 1 == base)
                .map(|slot| glam::Vec3::new(slot[0], slot[1], slot[2]))
        };
        let eye = glam::Vec3::new(100.0, 100.0, 25.0);
        assert!(fiber_table(std::iter::empty(), eye).is_empty());
        // a crowd, each palette a skeleton's stride after the last
        let stride = crate::types::PALETTE_STRIDE;
        let crowd: Vec<(u32, glam::Vec3)> = (0..40)
            .map(|k| (1 + k * stride, eye + glam::Vec3::new(k as f32, 0.0, 0.0)))
            .collect();
        let table = fiber_table(crowd.iter().copied(), eye);
        assert_eq!(table.len(), FIBER_SLOTS);
        for &(base, at) in &crowd {
            assert_eq!(found(&table, base), Some(at), "{base}");
        }
        assert_eq!(found(&table, 1 + 40 * stride), None);
        // skeletons that share a first slot: the nearest ones keep it and
        // the next few, the farthest is left out, whatever their order
        let first = fiber_slot(7);
        let same: Vec<u32> = (0..FIBER_BASES)
            .filter(|&base| fiber_slot(base) == first)
            .take(FIBER_PROBES + 1)
            .collect();
        let places: Vec<(u32, glam::Vec3)> = same
            .iter()
            .enumerate()
            .map(|(k, &base)| (base, eye + glam::Vec3::new(0.0, (FIBER_PROBES + 1 - k) as f32, 0.0)))
            .collect();
        let table = fiber_table(places.iter().copied(), eye);
        assert_eq!(found(&table, same[0]), None);
        for &(base, at) in &places[1..] {
            assert_eq!(found(&table, base), Some(at), "{base}");
        }
        // a palette entry the table cannot name, a place that is no number
        let odd = [(FIBER_BASES, eye), (5, glam::Vec3::NAN)];
        assert!(fiber_table(odd.into_iter(), eye).is_empty());
    }

    #[test]
    fn the_shares_lack_the_same_rays_in_both_shaders() {
        // rt_gi.wgsl's sky pass marks the tiles whose pixels rt_denoise.wgsl
        // `cs_atrous_shares` pools: one rule for both
        let gi = include_str!("shaders/rt_gi.wgsl").replace("\r\n", "\n");
        let denoise = include_str!("shaders/rt_denoise.wgsl").replace("\r\n", "\n");
        let function = |src: &str| {
            let start = src.find("fn share_lack(").expect("share_lack");
            src[start..start + src[start..].find("\n}\n").expect("the function's end")].to_owned()
        };
        assert_eq!(function(&gi), function(&denoise));
        for constant in ["const SHARE_SURE: f32 =", "const SHARE_LEAST: f32 ="] {
            let line = |src: &str| src.lines().find(|l| l.starts_with(constant)).expect(constant).to_owned();
            assert_eq!(line(&gi), line(&denoise));
        }
    }

    #[test]
    fn the_shares_passes_count_the_rays_they_bring() {
        // the first pass's pixels hold rays of their own alone
        assert!((pooled_rays_brought(1) - 1.0).abs() < 1e-6);
        // What the passes leave of an even image, by its weights themselves:
        // the kernel (1/2, 1, 1/2 an axis) at each step, one over the other.
        let mut kernel = vec![1.0f64];
        let mut counted = 1.0f64;
        for pass in 0..SHARE_PASSES {
            let step = 1usize << pass;
            let mut wider = vec![0.0; kernel.len() + 2 * step];
            for (i, w) in kernel.iter().enumerate() {
                wider[i] += 0.5 * w;
                wider[i + step] += w;
                wider[i + 2 * step] += 0.5 * w;
            }
            kernel = wider;
            // (the rays of as many pixels, along an axis; squared for both)
            let pixels = kernel.iter().sum::<f64>().powi(2) / kernel.iter().map(|w| w * w).sum::<f64>();
            counted *= 1.0 + (64.0 / 9.0 - 1.0) * pooled_rays_brought(step as u32) as f64;
            assert!(
                (counted - pixels * pixels).abs() < 1e-4 * counted,
                "pass {pass}: {counted} counted, {} pooled",
                pixels * pixels
            );
        }
        // (a tent as wide a side as the steps together: 31 pixels of five)
        assert_eq!(kernel.len(), (2 << SHARE_PASSES) - 1);
    }

    /// The shares' pooling on a GPU (`Denoise::shares`, rt_denoise.wgsl
    /// `cs_atrous_shares`): a floor whose left half sees three tenths of
    /// the sky and whose right half a hundredth, each pixel the mean of 32
    /// rays that passed or did not. In the shadow a pixel is nothing or a
    /// dot three times too bright at least: pooled, the dots are gone, and
    /// the lit half has not spread into the shadow beside it. The tiles
    /// marked calm, and the share that is no ray's mean, come out as they
    /// went in.
    #[test]
    #[ignore = "requires a GPU"]
    fn the_shares_pooling_takes_the_dots_and_keeps_an_edge() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("device");
        let (w, h) = (160u32, 96u32);
        let (lit, shadow, rays) = (0.3f32, 0.01f32, 32u32);
        let extent = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        // (16-bit floats of the values the test holds: none under their
        // least normal one but 0)
        let half = |v: f32| -> u16 {
            if v == 0.0 {
                return 0;
            }
            let bits = v.to_bits();
            let exponent = ((bits >> 23) & 0xff) as i32 - 112;
            assert!(v > 0.0 && (1..31).contains(&exponent), "{v}");
            ((exponent as u32) << 10 | (bits >> 13) & 0x3ff) as u16
        };
        let whole = |bits: u16| -> f32 {
            let mantissa = f32::from(bits & 0x3ff);
            match (bits >> 10) & 0x1f {
                0 => mantissa * 2f32.powi(-24),
                e => (1.0 + mantissa / 1024.0) * 2f32.powi(i32::from(e) - 15),
            }
        };
        let texture = |usage: wgpu::TextureUsages, texels: &[[f32; 4]]| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("test shares"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DENOISE_FORMAT,
                usage: usage | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let data: Vec<u16> = texels.iter().flatten().map(|v| half(*v)).collect();
            queue.write_texture(
                texture.as_image_copy(),
                bytemuck::cast_slice(&data),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 8),
                    rows_per_image: Some(h),
                },
                extent,
            );
            texture
        };
        // each pixel's rays (xorshift), the reflection's share no ray's mean
        let mut state = 0x9e37_79b9u32;
        let mut chance = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32
        };
        let own: Vec<[f32; 4]> = (0..w * h)
            .map(|i| {
                let share = if i % w < w / 2 { lit } else { shadow };
                let passed = (0..rays).filter(|_| chance() < share).count();
                [passed as f32 / rays as f32, 1.0, rays as f32, 0.0]
            })
            .collect();
        // a floor facing the eye, 5 m away
        let guide = texture(wgpu::TextureUsages::empty(), &vec![[0.0, 0.0, 5.0, 0.0]; own.len()]);
        let images = [
            texture(wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC, &own),
            texture(
                wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
                &vec![[0.0; 4]; own.len()],
            ),
        ];
        let views = [0, 1].map(|i: usize| images[i].create_view(&Default::default()));
        let guide_view = guide.create_view(&Default::default());
        // every tile marked but the bottom right ones: those from 120 x 72
        // on have none marked around them
        let tiles_wide = w.div_ceil(8);
        let calm = |x: u32, y: u32| x >= 120 && y >= 72;
        let marks: Vec<u32> = (0..tiles_wide * h.div_ceil(8))
            .map(|t| u32::from(t % tiles_wide < 14 || t / tiles_wide < 8))
            .collect();
        let mut shares = Denoise::shares(&device, "test shares");
        // kept under Ray Reconstruction as GI's own filter is
        assert!(shares.kept_under_rr.is_some_and(|keep| std::ptr::eq(keep, &KEEP_GI)));
        let mut encoder = device.create_command_encoder(&Default::default());
        let clip = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1)
            * glam::camera::rh::view::look_at_mat4(glam::Vec3::Z, glam::Vec3::ZERO, glam::Vec3::Y);
        let seen = DenoiseSeen::new(clip, glam::Vec3::Z, (w, h));
        shares.prepare(&device, &queue, &mut encoder, (w, h), &seen, false, None, Round::Live);
        queue.write_buffer(shares.tiles.as_ref().expect("tiles"), 0, bytemuck::cast_slice(&marks));
        let result = {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            let (image, _) = shares.encode(&device, &mut pass, (w, h), &views[0], &guide_view, &views, None, None);
            usize::from(std::ptr::eq(image, &views[1]))
        };
        assert_eq!(result, SHARE_PASSES % 2);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(u64::from(w * 8 * h)),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            images[result].as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 8),
                    rows_per_image: Some(h),
                },
            },
            extent,
        );
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let pooled: Vec<[f32; 4]> = buffer.slice(..).get_mapped_range().expect("mapped")[..(w * 8 * h) as usize]
            .as_chunks::<8>()
            .0
            .iter()
            .map(|texel| std::array::from_fn(|c| whole(u16::from_le_bytes([texel[2 * c], texel[2 * c + 1]]))))
            .collect();

        // a region's mean share over `truth`, and its deviation from the
        // truth as a part of it
        let over = |image: &[[f32; 4]], xs: std::ops::Range<u32>, ys: std::ops::Range<u32>, truth: f32| -> (f32, f32) {
            let shares: Vec<f32> = ys
                .flat_map(|y| xs.clone().map(move |x| (y * w + x) as usize))
                .map(|i| image[i][0] / truth)
                .collect();
            let count = shares.len() as f32;
            (
                shares.iter().sum::<f32>() / count,
                (shares.iter().map(|s| (s - 1.0) * (s - 1.0)).sum::<f32>() / count).sqrt(),
            )
        };
        // the shadow, away from the edge and from the calm tiles
        let (before, after) = (over(&own, 100..156, 8..56, shadow), over(&pooled, 100..156, 8..56, shadow));
        assert!(before.1 > 1.5, "{before:?}");
        assert!(after.1 < 0.1, "{after:?}");
        assert!((after.0 - before.0).abs() < 0.1, "{before:?} {after:?}");
        // three to six pixels into the shadow, and the lit half beside it
        let (beside, lit_side) = (over(&pooled, 83..87, 8..88, shadow), over(&pooled, 70..78, 8..88, lit));
        assert!(beside.0 < 1.3, "{beside:?}");
        assert!((lit_side.0 - 1.0).abs() < 0.08 && lit_side.1 < 0.08, "{lit_side:?}");
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                // (pooled, a share is counted for more rays, a 16-bit float's at most)
                let counted = pooled[i][2];
                assert!((rays as f32..=40000.0).contains(&counted), "{x} {y}: {counted}");
                assert_eq!([pooled[i][1], pooled[i][3]], [1.0, 0.0], "{x} {y}");
                if calm(x, y) {
                    assert_eq!(pooled[i], own[i], "{x} {y}");
                }
            }
        }
        assert!(pooled[(20 * w + 130) as usize][2] > 10.0 * rays as f32);
    }

    /// The ground seen in the gaps of a bush keeps its own light (rt_denoise.wgsl
    /// `apart`), with the indirect light's denoiser on a GPU. A dark floor
    /// seen slantwise and, over its left half, leaves 0.4 m above it, twenty
    /// times as lit, with a hole a pixel wide in every fifth of each row and
    /// column. All that is beside such a pixel is a leaf: the step to them
    /// passed for the floor's own slope, they for its surface, and the
    /// floor there took their light. As the view turned, the ground it
    /// uncovered started from those pixels, and had bright dots (2026-12-22,
    /// grid report). The open floor beside it, up to 40 m away and as steep
    /// as it is there, still loses its grain.
    #[test]
    #[ignore = "requires a GPU"]
    fn the_ground_in_a_gap_keeps_its_own_light() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("device");
        let (w, h) = (640u32, 400u32);
        let extent = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let eye = glam::Vec3::new(120.0, 80.0, 23.0);
        let clip_from_world = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1)
            * glam::camera::rh::view::look_at_mat4(eye, eye + glam::Vec3::new(5.0, 0.0, -2.6), glam::Vec3::Z);
        let seen = DenoiseSeen::new(clip_from_world, eye, (w, h));
        let [first, right, down] = [seen.first, seen.right, seen.down].map(|v| glam::Vec4::from_array(v).truncate());
        // how far the plane `below` the eye is, seen by a pixel
        let away = |x: u32, y: u32, below: f32| {
            let dir = (first + right * x as f32 + down * y as f32).normalize();
            below / -dir.z
        };
        let (floor, leaf) = (0.05f32, 1.0f32);
        let gap = |x: u32, y: u32| x % 5 == 2 && y % 5 == 2;
        let mut state = 0x9e37_79b9u32;
        let mut chance = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32
        };
        let (mut light, mut guide) = (Vec::new(), Vec::new());
        for y in 0..h {
            for x in 0..w {
                let leaves = x < w / 2 && !gap(x, y);
                // a leaf leans, as the ones of a bush do
                let n = if leaves {
                    glam::Vec3::new(-0.5, 0.2, 0.9).normalize()
                } else {
                    glam::Vec3::Z
                };
                let mean = if leaves { leaf } else { floor };
                let l = mean * (0.5 + chance());
                light.push([l, l, l, 16.0]);
                // (the octahedron's place of a normal that points up)
                let packed = n / (n.x.abs() + n.y.abs() + n.z.abs());
                // (as noisy as a gap's few rays are)
                guide.push([packed.x, packed.y, away(x, y, if leaves { 2.6 } else { 3.0 }), l * l + 0.1]);
            }
        }
        let texture = |format: wgpu::TextureFormat, texels: Option<&[[f32; 4]]>| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("test gaps"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | if texels.is_some() {
                        wgpu::TextureUsages::COPY_DST
                    } else {
                        wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC
                    },
                view_formats: &[],
            });
            if let Some(texels) = texels {
                queue.write_texture(
                    texture.as_image_copy(),
                    bytemuck::cast_slice(texels),
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(w * 16),
                        rows_per_image: Some(h),
                    },
                    extent,
                );
            }
            texture
        };
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let history = view(&texture(wgpu::TextureFormat::Rgba32Float, Some(&light)));
        let guide = view(&texture(wgpu::TextureFormat::Rgba32Float, Some(&guide)));
        let images = [texture(DENOISE_FORMAT, None), texture(DENOISE_FORMAT, None)];
        let ping = [view(&images[0]), view(&images[1])];
        let mut denoise = Denoise::new(&device, "test gaps", GI_NOISE_FLOOR, false);
        let mut encoder = device.create_command_encoder(&Default::default());
        denoise.prepare(&device, &queue, &mut encoder, (w, h), &seen, false, None, Round::Live);
        let result = {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            let (image, _) = denoise.encode(&device, &mut pass, (w, h), &history, &guide, &ping, None, None);
            usize::from(std::ptr::eq(image, &ping[1]))
        };
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(u64::from(w * 8 * h)),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            images[result].as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 8),
                    rows_per_image: Some(h),
                },
            },
            extent,
        );
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        // (the light is a positive 16-bit float)
        let came: Vec<f32> = buffer.slice(..).get_mapped_range().expect("mapped")[..(w * 8 * h) as usize]
            .as_chunks::<8>()
            .0
            .iter()
            .map(|texel| {
                let bits = u16::from_le_bytes([texel[0], texel[1]]);
                (1.0 + f32::from(bits & 0x3ff) / 1024.0) * 2f32.powi(i32::from(bits >> 10) - 15)
            })
            .collect();
        // the mean over the floor's light, and the grain as a part of it
        let of = |kept: &dyn Fn(u32, u32) -> bool| -> (f32, f32) {
            let all: Vec<f32> = (0..w * h)
                .filter(|i| kept(i % w, i / w) && away(i % w, i / w, 3.0) < 40.0)
                .map(|i| came[i as usize] / floor)
                .collect();
            let mean = all.iter().sum::<f32>() / all.len() as f32;
            let spread = all.iter().map(|l| (l - mean) * (l - mean)).sum::<f32>() / all.len() as f32;
            (mean, spread.sqrt() / mean)
        };
        // (further off, a pixel of this image is as wide as the leaves are high
        // over the floor within a few of them)
        let gaps = of(&|x, y| x < w / 2 - 40 && gap(x, y) && away(x, y, 3.0) < 15.0);
        let near = of(&|x, y| x > w / 2 + 40 && y >= h / 2);
        let far = of(&|x, y| x > w / 2 + 40 && y < h / 2);
        eprintln!("gaps {gaps:?}, open floor near {near:?}, far {far:?}");
        assert!((gaps.0 - 1.0).abs() < 0.15, "{gaps:?}");
        // (the rays' own grain is 0.29, and 0.017 and 0.073 were left of it)
        for (open, grain) in [(near, 0.018), (far, 0.075)] {
            assert!((open.0 - 1.0).abs() < 0.03 && open.1 < grain, "{open:?}");
        }
    }

    #[test]
    fn rt_shadows_a_light_says_how_far_it_moved() {
        let lamp = |id: u32, x: f32| crate::types::PointLight {
            position: glam::Vec3::new(x, 0.0, 2.0),
            radius: 10.0,
            color: glam::Vec3::ONE,
            falloff: 0.5,
            projector: None,
            source_radius: 0.2,
            source_id: id,
        };
        let mut places = HashMap::new();
        // a light seen for the first time has not moved
        let first = traced_lights(&[lamp(7, 1.0), lamp(0, 5.0)], &mut places, crate::RtTuning::default());
        assert_eq!([first[0].source[2], first[1].source[2]], [0.0, 0.0]);
        // the list's order changes with the camera: a light is known by
        // what it shines from, and one of no prim never moves
        let next = traced_lights(&[lamp(0, 6.0), lamp(7, 1.25)], &mut places, crate::RtTuning::default());
        assert_eq!([next[0].source[2], next[1].source[2]], [0.0, 0.25]);
        // a light that left the list starts again when it comes back
        traced_lights(&[lamp(0, 6.0)], &mut places, crate::RtTuning::default());
        let back = traced_lights(&[lamp(7, 4.0)], &mut places, crate::RtTuning::default());
        assert_eq!(back[0].source[2], 0.0);
        // and its object, whose faces its rays pass (none of no prim)
        assert_eq!([first[0].source[3], first[1].source[3]], [7.0, 0.0]);
        assert_eq!(emitter_key((1 << 24) - 1), 16_777_215.0);
        assert_eq!(emitter_key(1 << 24), 0.0);
    }

    #[test]
    fn rt_shadows_a_projector_gives_its_beam_and_apex_to_its_rays() {
        use crate::types::{PointLight, Projector};
        let at = glam::Vec3::new(3.0, 4.0, 5.0);
        let beam = Projector::new(
            at,
            glam::Quat::IDENTITY,
            glam::Vec3::splat(0.5),
            10.0,
            glam::Vec3::new(1.0, 0.0, 0.0),
            0,
        );
        let light = |projector: Option<Projector>| PointLight {
            position: at,
            radius: 10.0,
            color: glam::Vec3::ONE,
            falloff: 0.5,
            projector,
            source_radius: 0.4,
            source_id: 3,
        };
        let listed = traced_lights(&[light(Some(beam)), light(None)], &mut HashMap::new(), crate::RtTuning::default());
        // the projector: flagged, its frustum's matrix and apex as the
        // shading's (common.wgsl `projector_at`)
        assert_eq!(listed[0].source[1], 1.0);
        assert_eq!(listed[0].beam, beam.matrix.to_cols_array_2d());
        assert_eq!(listed[0].apex, beam.origin.extend(0.0).to_array());
        // a point below the apex, along the beam, is inside its frustum
        let below = beam.origin + beam.direction * (beam.near + 1.0);
        let tc = beam.matrix * below.extend(1.0);
        let uv = glam::Vec2::new(tc.x, tc.y) / tc.w;
        assert!(
            tc.z >= 0.0 && uv.cmpgt(glam::Vec2::ZERO).all() && uv.cmplt(glam::Vec2::ONE).all(),
            "{tc}"
        );
        // a point light: none of them
        assert_eq!(listed[1].source[1], 0.0);
        assert_eq!((listed[1].beam, listed[1].apex), ([[0.0; 4]; 4], [0.0; 4]));
        // projector shadows off: listed in its place, never drawn
        let off = crate::RtTuning {
            projectors: false,
            ..crate::RtTuning::default()
        };
        let listed = traced_lights(&[light(Some(beam)), light(None)], &mut HashMap::new(), off);
        assert_eq!([listed[0].source[1], listed[1].source[1]], [2.0, 0.0]);
        // as many lights as cast traced shadows, one at least, 64 at most
        let few = crate::RtTuning {
            lamps: 1,
            ..crate::RtTuning::default()
        };
        assert_eq!(traced_lights(&[light(None), light(None)], &mut HashMap::new(), few).len(), 1);
        for (lamps, count) in [(0, 1), (8, 8), (64, MAX_TRACED_LIGHTS), (500, MAX_TRACED_LIGHTS)] {
            assert_eq!(
                traced_count(crate::RtTuning {
                    lamps,
                    ..crate::RtTuning::default()
                }),
                count
            );
        }
    }

    /// `AURORA_RT_POSED_BUILD`: `trace` alone asks the fast trace.
    #[test]
    fn rt_shadows_posed_build_flags_by_name() {
        use wgpu::AccelerationStructureFlags as F;
        assert_eq!(posed_build_named(None), F::PREFER_FAST_BUILD);
        assert_eq!(posed_build_named(Some("build")), F::PREFER_FAST_BUILD);
        assert_eq!(posed_build_named(Some(" Trace ")), F::PREFER_FAST_TRACE);
        assert_eq!(posed_build_named(Some("")), F::PREFER_FAST_BUILD);
        assert_eq!(posed_build_named(Some("fast")), F::PREFER_FAST_BUILD);
    }

    /// `AURORA_RT_POSED_UPDATE`: `0` alone asks a build from scratch.
    #[test]
    fn rt_shadows_posed_levels_are_updated_unless_asked_not_to() {
        assert!(posed_update_named(None));
        assert!(posed_update_named(Some("1")));
        assert!(posed_update_named(Some("")));
        assert!(!posed_update_named(Some("0")));
        assert!(!posed_update_named(Some(" 0 ")));
    }

    /// The pose pass writes a triangle whole, a thread each (rt_pose.wgsl):
    /// every posed face's count of indices is a multiple of three, so that
    /// each face starts on a triangle.
    #[test]
    fn rt_shadows_a_posed_face_starts_on_a_triangle() {
        assert_eq!([0, 2, 3, 7, 9].map(whole_triangles), [0, 0, 3, 6, 9]);
        let face = |index_count: u32| Posed {
            record: 0,
            base_vertex: 0,
            first_index: 0,
            index_count: whole_triangles(index_count),
            opaque: true,
            strands: false,
        };
        let faces = Faces {
            posed: vec![face(7), face(2), face(9), face(5)],
            groups: vec![
                PosedGroup {
                    key: 0,
                    first: 0,
                    count: 3,
                    vertices: 15,
                    faces: 1,
                    rebuild: true,
                    place: IDENTITY,
                    motion: Motion::default(),
                },
                PosedGroup {
                    key: 300,
                    first: 3,
                    count: 1,
                    vertices: 3,
                    faces: 2,
                    rebuild: true,
                    place: IDENTITY,
                    motion: Motion::default(),
                },
            ],
            ..Default::default()
        };
        let (mut offsets, mut table) = (Vec::new(), Vec::new());
        let total = place_groups(&faces, 1 << 20, &mut offsets, &mut table);
        assert_eq!(total, 18);
        assert_eq!(table.iter().map(|f| f.out_offset).collect::<Vec<_>>(), [0, 6, 6, 15]);
        assert!(table.iter().all(|f| f.out_offset % 3 == 0 && f.index_count % 3 == 0));
        // the shader's text: three corners a thread, written together and
        // through its guard
        let shader = include_str!("shaders/rt_pose.wgsl").replace("\r\n", "\n");
        assert!(shader.contains("let n = (id.x + id.y * params.counts.w) * 3u;"));
        assert!(shader.contains("let t = sound(mat3x3<f32>(posed_at(face, i), posed_at(face, i + 1u), posed_at(face, i + 2u)));"));
        for (n, corner) in [
            "posed[n] = vec4<f32>(t[0], 1.0);",
            "posed[n + 1u] = vec4<f32>(t[1], 1.0);",
            "posed[n + 2u] = vec4<f32>(t[2], 1.0);",
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(shader.matches(corner).count(), 1, "corner {n}");
        }
        assert_eq!(shader.matches("posed[").count(), 3, "nothing else writes a posed vertex");
    }

    /// The pose pass's guard on a GPU (rt_pose.wgsl `sound`, `finite`): a
    /// triangle of finite corners comes out as it went in, and one with a
    /// corner that is not a number, or not finite, as a point, so that an
    /// update in place is given the triangles of the build it updates. The
    /// corners are read from a buffer: no compiler can fold the test away.
    #[test]
    #[ignore = "requires a GPU"]
    fn the_pose_pass_writes_no_triangle_that_a_build_leaves_out() {
        use crate::pipeline_cache::CachedPipelines;
        use wgpu::util::DeviceExt;
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("device");
        eprintln!("the pose pass's guard, on {}", adapter.get_info().name);
        // the guard's own text, with an entry point that hands it corners
        let shader = include_str!("shaders/rt_pose.wgsl").replace("\r\n", "\n");
        let (start, end) = (
            shader.find("fn finite(").expect("finite"),
            shader.find("fn posed_at(").expect("posed_at"),
        );
        let source = format!(
            "{}{}",
            r#"
@group(0) @binding(0) var<storage, read> corners: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> written: array<vec4<f32>>;

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = id.x * 3u;
    let t = sound(mat3x3<f32>(corners[n].xyz, corners[n + 1u].xyz, corners[n + 2u].xyz));
    written[n] = vec4<f32>(t[0], 1.0);
    written[n + 1u] = vec4<f32>(t[1], 1.0);
    written[n + 2u] = vec4<f32>(t[2], 1.0);
}
"#,
            &shader[start..end]
        );
        let (nan, inf) = (f32::NAN, f32::INFINITY);
        // (a NaN with its sign and other bits set, as a driver may make one)
        let odd = f32::from_bits(0xffc0_0001);
        let (a, b, c) = ([1.0, 2.0, 3.0], [-4.0, 5.0, f32::MAX], [7.0, f32::MIN_POSITIVE, -9.0]);
        let point = |p: [f32; 3]| [p, p, p];
        let cases: [([[f32; 3]; 3], [[f32; 3]; 3]); 8] = [
            ([a, b, c], [a, b, c]),
            ([[nan, 2.0, 3.0], b, c], point(b)),
            ([a, [-4.0, inf, 0.0], c], point(a)),
            ([[1.0, 2.0, odd], [-inf, 5.0, 6.0], c], point(c)),
            ([a, b, [7.0, 8.0, nan]], point(a)),
            ([[nan, nan, nan], [inf, 0.0, 0.0], [0.0, 0.0, -inf]], point([0.0; 3])),
            ([[odd, 0.0, 0.0], b, [nan, 0.0, 0.0]], point(b)),
            ([c, a, b], [c, a, b]),
        ];
        let input: Vec<[f32; 4]> = cases.iter().flat_map(|(t, _)| t.iter().map(|p| [p[0], p[1], p[2], 0.0])).collect();
        let corners = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("test pose corners"),
            contents: bytemuck::cast_slice(&input),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let bytes = (input.len() * 16) as u64;
        let written = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test pose written"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test pose read"),
            size: crate::readback::readback_size(bytes),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test pose guard"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("test pose guard"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("test pose guard"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: corners.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: written.as_entire_binding(),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(cases.len() as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&written, 0, &read, 0, bytes);
        queue.submit([encoder.finish()]);
        read.slice(..bytes).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let data = read.slice(..bytes).get_mapped_range().expect("mapped");
        let got: &[[f32; 4]] = bytemuck::cast_slice(&data);
        for (n, (_, expected)) in cases.iter().enumerate() {
            for (k, corner) in expected.iter().enumerate() {
                let seen = got[n * 3 + k];
                // (compared as bits: a number that is none equals nothing)
                assert_eq!(
                    [seen[0], seen[1], seen[2]].map(f32::to_bits),
                    corner.map(f32::to_bits),
                    "case {n}, corner {k}: {seen:?} for {corner:?}"
                );
                assert_eq!(seen[3], 1.0, "case {n}, corner {k}");
            }
        }
    }

    /// What rt_lights.wgsl's `glass_of` gives each pixel of a `w` x `h` view
    /// whose glass history is `kept`, on a floor 5 m away; nothing without a
    /// GPU.
    fn glass_seen(w: u32, h: u32, kept: &[[f32; 4]]) -> Option<Vec<[f32; 4]>> {
        use crate::pipeline_cache::CachedPipelines;
        use wgpu::util::DeviceExt;
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("device");
        let lights = include_str!("shaders/rt_lights.wgsl").replace("\r\n", "\n");
        let text = |source: &str, from: &str, to: &str| -> String {
            let start = source.find(from).unwrap_or_else(|| panic!("{from}"));
            let end = source[start..].find(to).unwrap_or_else(|| panic!("{to}"));
            source[start..start + end].to_owned()
        };
        let source = format!(
            "struct Params {{ screen: vec4<f32>, tuning: vec4<f32> }};\nconst params: Params = Params(vec4<f32>({w}.0, {h}.0, 0.0, 0.0), vec4<f32>(0.0));\n{}{}{}",
            r#"
@group(0) @binding(0) var guide_now: texture_2d<f32>;
@group(0) @binding(1) var glass_kept: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> written: array<vec4<f32>>;

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    written[id.y * u32(params.screen.x) + id.x] = vec4<f32>(glass_of(vec2<i32>(id.xy)), 1.0);
}
"#,
            text(&lights, "fn unpack_normal(", "\n}\n") + "\n}\n",
            text(&lights, "// GLASS-COLOUR-BEGIN", "// GLASS-COLOUR-END"),
        );
        let texture = |texels: &[[f32; 4]]| {
            device
                .create_texture_with_data(
                    &queue,
                    &wgpu::TextureDescriptor {
                        label: Some("test glass"),
                        size: wgpu::Extent3d {
                            width: w,
                            height: h,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Rgba32Float,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                    wgpu::util::TextureDataOrder::LayerMajor,
                    bytemuck::cast_slice(texels),
                )
                .create_view(&Default::default())
        };
        let guide = texture(&vec![[0.0, 0.0, 5.0, 0.0]; (w * h) as usize]);
        let kept = texture(kept);
        let bytes = u64::from(w * h * 16);
        let written = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test glass written"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test glass read"),
            size: crate::readback::readback_size(bytes),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test glass"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("test glass"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("test glass"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                entry(0, wgpu::BindingResource::TextureView(&guide)),
                entry(1, wgpu::BindingResource::TextureView(&kept)),
                entry(2, written.as_entire_binding()),
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(w, h, 1);
        }
        encoder.copy_buffer_to_buffer(&written, 0, &read, 0, bytes);
        queue.submit([encoder.finish()]);
        read.slice(..bytes).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let data = read.slice(..bytes).get_mapped_range().expect("mapped");
        Some(bytemuck::cast_slice(&data).to_vec())
    }

    /// The colour of the sunlight that came through glass, in the dark half
    /// of a shadow's soft edge, on a GPU (rt_lights.wgsl `glass_of`): the
    /// filtered mask still lets light in up to 30 pixels past the last pixel
    /// a ray arrived at, and that light came through the same glass as the
    /// light beside it. White there, it drew a bright line along every soft
    /// shadow under a dim pane (2026-12-21, grid report).
    #[test]
    #[ignore = "requires a GPU"]
    fn a_shadows_soft_edge_under_glass_keeps_the_glasss_colour() {
        // under a pane that leaves a twentieth of the light, blue more than
        // red: in full shade up to pixel 47, then an edge of 16 pixels up to
        // the open
        let (w, h) = (96u32, 8u32);
        let pane = [0.03f32, 0.05, 0.08];
        let share = |x: u32| ((x as f32 - 47.0) / 16.0).clamp(0.0, 1.0);
        let kept: Vec<[f32; 4]> = (0..w * h)
            .map(|i| {
                let s = share(i % w);
                [pane[0] * s, pane[1] * s, pane[2] * s, s]
            })
            .collect();
        let Some(got) = glass_seen(w, h, &kept) else {
            return;
        };
        // (the mask's passes reach 2 x (1 + 2 + 4 + 8) pixels)
        let reach = 2 * ((1usize << ATROUS_PASSES) - 1);
        assert_eq!(ab_of("edge").map(|ab| ab.edge), Ok(true));
        assert!(include_str!("shaders/rt_lights.wgsl").contains(&format!("(4, 8, 16, {reach}")));
        for (x, seen) in got[4 * w as usize..][..w as usize].iter().enumerate().skip(48 - reach) {
            for (c, leaves) in pane.iter().enumerate() {
                assert!((seen[c] - leaves).abs() < 0.005, "pixel {x}: {seen:?} for {pane:?}");
            }
        }
    }

    /// Ground the view has just uncovered, in the faint part of a soft
    /// shadow under a dim pane: one ray in a hundred arrives there and no
    /// pixel has a history, so that the pixels looked at around one often
    /// all have none of the light. The pane's colour then comes from further
    /// off, where the ground was seen before: white, those pixels were dots
    /// brighter than the ground (2026-12-22, grid report).
    #[test]
    #[ignore = "requires a GPU"]
    fn ground_just_uncovered_under_glass_keeps_the_glasss_colour() {
        let (w, h) = (256u32, 256u32);
        let pane = [0.03f32, 0.05, 0.08];
        let kept: Vec<[f32; 4]> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let (dx, dy) = (x as f32 - 128.0, y as f32 - 128.0);
                let s = if dx * dx + dy * dy > 55.0 * 55.0 {
                    1.0 / 128.0
                } else {
                    let mut ray = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
                    ray = (ray ^ (ray >> 15)).wrapping_mul(0xC2B2_AE3D);
                    if (ray ^ (ray >> 13)) % 100 == 0 { 1.0 } else { 0.0 }
                };
                [pane[0] * s, pane[1] * s, pane[2] * s, s]
            })
            .collect();
        let Some(got) = glass_seen(w, h, &kept) else {
            return;
        };
        let off = got.iter().filter(|seen| (0..3).any(|c| (seen[c] - pane[c]).abs() > 0.005)).count();
        assert_eq!(off, 0, "of {} pixels, that many are not the pane's colour", got.len());
    }

    /// Where a shadow was on the ground last frame (rt_sun_ray.wgsl
    /// `shadow_came`): the point the light then drew of what casts it, on
    /// ground that slopes as on level ground, however it moved. The history
    /// of the sun's soft shadow is read there (rt_lights.wgsl `followed`):
    /// read where the ground stands, an avatar that danced had a shadow that
    /// smeared or an edge of loose dots (2026-12-22, grid report).
    #[test]
    fn a_moving_shadows_history_is_where_the_shadow_was() {
        use glam::Vec3;
        let rays = include_str!("shaders/rt_sun_ray.wgsl").replace("\r\n", "\n");
        let text = |from: &str, to: &str| -> String {
            let start = rays.find(from).unwrap_or_else(|| panic!("{from}"));
            let end = rays[start..].find(to).unwrap_or_else(|| panic!("{to}"));
            rays[start..start + end].to_owned() + to
        };
        let vec3 = |v: Vec3| format!("vec3<f32>({:?}, {:?}, {:?})", v.x, v.y, v.z);
        // (the ground's normal, the way to the sun, how what casts moved)
        for (n, to_sun, moved) in [
            (Vec3::Z, Vec3::new(0.3, 0.2, 0.5), Vec3::new(0.05, 0.0, 0.0)),
            (Vec3::Z, Vec3::new(0.9, -0.3, 0.25), Vec3::new(0.01, -0.03, 0.04)),
            (Vec3::new(0.3, 0.1, 0.9), Vec3::new(-0.4, 0.6, 0.5), Vec3::new(-0.02, 0.05, -0.03)),
            (Vec3::X, Vec3::new(0.7, 0.1, 0.6), Vec3::new(0.0, 0.02, 0.06)),
        ] {
            let (n, dir) = (n.normalize(), to_sun.normalize());
            let source = format!(
                "{}{}fn rule(v: vec4<f32>) -> f32 {{\n    return shadow_came({}, {}, {})[u32(v.x)];\n}}",
                text("const CAME_GRAZING", ";\n"),
                text("fn shadow_came(", "\n}\n"),
                vec3(-moved),
                vec3(n),
                vec3(dir),
            );
            let Some(got) = crate::blend_tests::evaluate(&source, &[0.0, 1.0, 2.0].map(|k| [k, 0.0, 0.0, 0.0])) else {
                return;
            };
            // what casts stands 3 m up the light from the ground's point 0
            let was = dir * 3.0 - moved;
            let drawn = was - dir * (was.dot(n) / dir.dot(n));
            let came = Vec3::from_slice(&got);
            assert!(came.distance(drawn) < 1e-4, "{n} {dir} {moved}: {came} for {drawn}");
        }
    }

    /// A shade that falls on ground lit through a dim pane: this frame's
    /// rays are all stopped there, the mask still lets some of the light in
    /// for a few frames, and the pane's colour must go with it, however far
    /// the nearest light is. White, it showed as flecks brighter than the
    /// ground (2026-12-22, grid report).
    #[test]
    #[ignore = "requires a GPU"]
    fn a_shade_that_falls_keeps_the_glasss_colour() {
        use crate::pipeline_cache::CachedPipelines;
        use wgpu::util::DeviceExt;
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("device");
        let lights = include_str!("shaders/rt_lights.wgsl").replace("\r\n", "\n");
        let text = |from: &str, to: &str| -> String {
            let start = lights.find(from).unwrap_or_else(|| panic!("{from}"));
            let end = lights[start..].find(to).unwrap_or_else(|| panic!("{to}"));
            lights[start..start + end].to_owned() + to
        };
        let source = format!(
            "{}{}{}{}",
            r#"
struct Params { screen: vec4<f32>, tuning: vec4<f32> };
const params: Params = Params(vec4<f32>(8.0, 8.0, 0.0, 0.0), vec4<f32>(0.0));
@group(0) @binding(0) var sun_glass_now: texture_2d<f32>;
@group(0) @binding(1) var sun_tex: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> written: array<vec4<f32>>;

@compute @workgroup_size(1)
fn main() {
    let pane = vec4<f32>(0.03, 0.02, 0.01, 1.0);
    let stopped = vec4<f32>(0.0);
    var kept = pane;
    for (var i = 0; i < 200; i++) {
        kept = glass_history(vec2<i32>(4, 4), vec2<i32>(8, 8), kept, stopped, 32.0);
        written[i] = kept;
    }
    // light through another pane, then its shade
    let other = vec4<f32>(0.0, 0.04, 0.08, 1.0);
    for (var i = 200; i < 260; i++) {
        kept = glass_history(vec2<i32>(4, 4), vec2<i32>(8, 8), kept, select(stopped, other, i < 240), 4.0);
        written[i] = kept;
    }
}
"#,
            text("const SUN_RANGE", ";\n"),
            text("const GLASS_KEPT", ";\n"),
            text("fn sun_glass_ray(", "\n}\n") + &text("fn glass_history(", "\n}\n"),
        );
        let texture = |texel: [f32; 4]| {
            device
                .create_texture_with_data(
                    &queue,
                    &wgpu::TextureDescriptor {
                        label: Some("test shade"),
                        size: wgpu::Extent3d {
                            width: 8,
                            height: 8,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Rgba32Float,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                    wgpu::util::TextureDataOrder::LayerMajor,
                    bytemuck::cast_slice(&[texel; 64]),
                )
                .create_view(&Default::default())
        };
        // every ray of the frame stopped: no colour, all shadow
        let (rays, shadow) = (texture([0.0; 4]), texture([1.0; 4]));
        let bytes = 260 * 16u64;
        let written = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test shade written"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test shade read"),
            size: crate::readback::readback_size(bytes),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test shade"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("test shade"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("test shade"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                entry(0, wgpu::BindingResource::TextureView(&rays)),
                entry(1, wgpu::BindingResource::TextureView(&shadow)),
                entry(2, written.as_entire_binding()),
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&written, 0, &read, 0, bytes);
        queue.submit([encoder.finish()]);
        read.slice(..bytes).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let data = read.slice(..bytes).get_mapped_range().expect("mapped");
        let got: &[[f32; 4]] = bytemuck::cast_slice(&data);
        let colour = |kept: [f32; 4]| [0, 1, 2].map(|c| kept[c] / kept[3].max(1e-9));
        let near = |kept: [f32; 4], pane: [f32; 3]| kept[3] > 0.0 && (0..3).all(|c| (colour(kept)[c] - pane[c]).abs() < 0.002);
        // (the shade's first frame, and long after)
        for i in [0, 1, 40, 199] {
            assert!(near(got[i], [0.03, 0.02, 0.01]), "frame {i}: {:?}", got[i]);
            assert!(got[i][3] < 0.05, "no light is left in frame {i}: {:?}", got[i]);
        }
        // the light that comes next has its own colour at once, and so has
        // its shade
        for i in [203, 239, 259] {
            assert!(near(got[i], [0.0, 0.04, 0.08]), "frame {i}: {:?}", got[i]);
        }
    }

    /// High is the lamps' pass as it was: the defaults, and the shader's
    /// most; Medium and Low trace fewer lamps and reuse fewer neighbours,
    /// filter with High's passes (fewer let the lamps' noise crawl), and
    /// keep a ray a pixel; each sends the sun fewer further rays; what a
    /// setting asks is kept within what the passes do.
    #[test]
    fn rt_shadows_the_lamps_quality_tiers() {
        let default = crate::RtTuning::default();
        assert_eq!(LampQuality::of(default), LampQuality::HIGH);
        assert_eq!(LampQuality::HIGH.apply(default), default);
        let lights = include_str!("shaders/rt_lights.wgsl");
        assert!(lights.contains(&format!("const NEIGHBOURS: u32 = {}u;", LampQuality::HIGH.reuse)));
        assert_eq!(LampQuality::HIGH.denoise as usize, ATROUS_PASSES);
        assert_eq!(LampQuality::HIGH.lamps as usize, MAX_TRACED_LIGHTS);
        for (better, worse) in [(LampQuality::HIGH, LampQuality::MEDIUM), (LampQuality::MEDIUM, LampQuality::LOW)] {
            assert!(worse.lamps < better.lamps, "{worse:?}");
            assert!(worse.reuse < better.reuse, "{worse:?}");
            assert!(worse.sun_more < better.sun_more && worse.sun_more > 0, "{worse:?}");
            assert_eq!(worse.denoise, LampQuality::HIGH.denoise, "{worse:?}");
            assert_eq!(LampQuality::of(worse.apply(default)), worse);
        }
        // AURORA_RT_LAMPS's names
        assert_eq!(LampQuality::named("low"), Some(LampQuality::LOW));
        assert_eq!(LampQuality::named(" Medium "), Some(LampQuality::MEDIUM));
        assert_eq!(LampQuality::named("HIGH"), Some(LampQuality::HIGH));
        assert_eq!(LampQuality::named(""), None);
        assert_eq!(LampQuality::named("ultra"), None);
        let asked = crate::RtTuning {
            lamps: 0,
            lamp_reuse: 9,
            lamp_denoise: 0,
            sun_more: 1 << 20,
            ..default
        };
        let kept = LampQuality::of(asked);
        assert_eq!((kept.lamps, kept.reuse, kept.denoise, kept.sun_more), (1, 4, 1, SUN_MORE_MOST));
    }

    /// The sun's further rays at sharp shadows' edges keep to the frame's
    /// (rt_lights.wgsl `sun_more_count`): every pixel that asks has its
    /// three where few ask, they share the frame's where many do, and a
    /// view that suddenly asks everywhere spends twice the frame's at most.
    #[test]
    fn rt_shadows_the_suns_further_rays_keep_to_the_frames() {
        let lights = include_str!("shaders/rt_lights.wgsl");
        // the shader's own numbers and arithmetic, mirrored below
        assert!(lights.contains(&format!("const SHARP_RAYS: u32 = {SHARP_RAYS}u;")));
        assert!(lights.contains(&format!("const SUN_ASK_SLOTS: u32 = {SUN_ASK_SLOTS}u;")));
        assert!(lights.contains(&format!("const SUN_ASK_WORDS: u32 = {}u;", 2 * SUN_ASK_SLOTS)));
        assert!(lights.contains("let rays = params.tuning.y;"));
        assert!(lights.contains("if (rays <= 0.0) {"));
        // the half `encode_lights` empties is the one the frame adds to
        assert!(lights.contains("let frame = u32(params.mode.z);"));
        assert!(lights.contains("let half = (frame & 1u) * SUN_ASK_SLOTS;"));
        assert!(lights.contains("let asked = f32(atomicLoad(&sun_asks[SUN_ASK_SLOTS - half + slot]));"));
        assert!(lights.contains("let nth = f32(atomicAdd(&sun_asks[half + slot], 1u));"));
        assert!(lights.contains("if (nth >= 2.0 * max(asked, rays / f32(SHARP_RAYS))) {"));
        assert!(lights.contains("let each = min(rays / max(asked, 1.0), f32(SHARP_RAYS));"));
        assert!(lights.contains("return u32(each + turn);"));
        // a pixel the view uncovered takes its rays out of the same count,
        // as the pixels its rays would be the three of (`sun_uncovered_count`)
        assert!(lights.contains("let asks = (most + SHARP_RAYS - 1u) / SHARP_RAYS;"));
        assert!(lights.contains("let nth = f32(atomicAdd(&sun_asks[half + slot], asks));"));
        assert!(lights.contains("let share = min(rays / max(asked, 1.0), f32(SHARP_RAYS)) * f32(asks);"));
        assert!(lights.contains("return min(u32(share + turn), most);"));
        assert!(lights.contains("count = sun_uncovered_count(id.xy, min(uncovered_asked(), UNCOVERED_RAYS));"));
        // what a share's pixels send over many frames, `asked` of them
        // having asked last frame and `now` asking this one
        let sent = |rays: f32, asked: u32, now: u32| {
            let most = SHARP_RAYS as f32;
            let served = (now as f32).min((2.0 * (asked as f32).max(rays / most)).ceil());
            served * (rays / (asked as f32).max(1.0)).min(most)
        };
        // a 1600 x 1000 view at High: a ray for each 16 pixels, over the shares
        let rays = sun_more_budget((1600, 1000), LampQuality::HIGH.sun_more);
        assert_eq!(rays, 1_600_000.0 / 16.0 / SUN_ASK_SLOTS as f32);
        // few ask: their three each
        assert_eq!(sent(rays, 100, 100), 300.0);
        assert_eq!(sent(rays, 520, 520), 1560.0);
        // as many as the frame has rays for, then four times as many: the
        // frame's rays, shared
        assert!((sent(rays, 1562, 1562) - rays).abs() < 1.0);
        assert!((sent(rays, 6250, 6250) - rays).abs() < 1.0);
        // none asked last frame and the whole share asks now: twice the
        // frame's (to a pixel's rays, where the bound falls between two),
        // and never more whatever asked and asks
        let slack = SHARP_RAYS as f32;
        assert!((sent(rays, 0, 25_000) - 2.0 * rays).abs() <= slack);
        for asked in [0, 1, 7, 300, 521, 1562, 6250, 25_000] {
            for now in [0, 1, 300, 1562, 6250, 25_000] {
                assert!(sent(rays, asked, now) <= 2.0 * rays + slack, "{asked} {now}");
            }
        }
        // uncovered pixels: `now` of them each asking for `UNCOVERED_RAYS`,
        // counted as three pixels each, among `asked` asks of last frame
        let uncovered = |rays: f32, asked: u32, now: u32| {
            let most = SHARP_RAYS as f32;
            let asks = UNCOVERED_RAYS.div_ceil(SHARP_RAYS) as f32;
            let served = (now as f32).min((2.0 * (asked as f32).max(rays / most) / asks).ceil());
            served * ((rays / (asked as f32).max(1.0)).min(most) * asks).min(UNCOVERED_RAYS as f32)
        };
        // few uncovered: their seven each; many: the frame's rays, shared
        assert_eq!(uncovered(rays, 30, 10), 70.0);
        assert!((uncovered(rays, 6249, 2083) - rays).abs() < 1.0);
        for asked in [0, 1, 7, 300, 521, 1562, 6250, 25_000] {
            for now in [0, 1, 300, 1562, 6250, 25_000] {
                assert!(uncovered(rays, asked, now) <= 2.0 * rays + UNCOVERED_RAYS as f32, "{asked} {now}");
            }
        }
        // the frame's rays follow the view's pixels and the quality's count
        assert_eq!(sun_more_budget((3200, 1000), 64), 2.0 * rays);
        assert_eq!(sun_more_budget((1600, 1000), 32), 0.5 * rays);
        assert_eq!(sun_more_budget((1600, 1000), 0), 0.0);
        assert_eq!(sun_more_budget((1600, 1000), 1 << 20), sun_more_budget((1600, 1000), SUN_MORE_MOST));
        // AURORA_RT_SUN_MORE: a count, within every pixel's three
        assert_eq!(sun_more_named(None), None);
        assert_eq!(sun_more_named(Some(" 64 ")), Some(64));
        assert_eq!(sun_more_named(Some("0")), Some(0));
        assert_eq!(sun_more_named(Some("99999")), Some(SUN_MORE_MOST));
        for none in ["", "high", "-1", "1.5"] {
            assert_eq!(sun_more_named(Some(none)), None, "{none}");
        }
    }

    /// The sun's further rays go in a pass of their own where they test
    /// alpha-masked faces (`SunMorePass`): the choice holds between four
    /// and six tenths, a few counted rays say nothing, the list has room
    /// for twice the frame's rays, and the shader reads the buffer as
    /// `SunList` lays it out.
    #[test]
    fn rt_lights_sun_more_rays_have_a_pass_of_their_own_where_they_meet_masks() {
        assert!(!sun_more_own(false, 0.5) && sun_more_own(true, 0.5));
        assert!(sun_more_own(false, 0.61) && !sun_more_own(true, 0.39));
        assert!(!sun_more_own(false, 0.6) && sun_more_own(true, 0.41));
        // a share over the last readings, once enough rays are counted
        let mut share = MaskedShare::default();
        assert_eq!(share.add(100, 100), None);
        assert_eq!(share.add(0, 0), None);
        let all = share.add(200, 200).expect("enough rays");
        assert!((all - 1.0).abs() < 1e-9);
        // one reading the other way does not swing it past the middle
        let after = share.add(100, 0).expect("enough rays");
        assert!(after > 0.6 && after < 1.0, "{after}");
        let mut later = after;
        for _ in 0..40 {
            later = share.add(100, 0).expect("enough rays");
        }
        assert!(later < 0.05, "{later}");
        // the list: twice the frame's rays and a margin, a word a pixel
        let rays = sun_more_budget((2560, 1440), 64);
        let list = SunList::of((2560, 1440), rays).expect("a list");
        assert_eq!(list.pixels, 2560 * 1440);
        assert_eq!(list.room % 64, 0);
        let frame = (rays * SUN_ASK_SLOTS as f32) as u32;
        assert!(list.room >= 2 * frame + 4096 && list.room < 2 * frame + 4096 + 64, "{}", list.room);
        assert_eq!(list.bytes(), (256 + 7 * u64::from(list.room) + list.pixels) * 4);
        assert_eq!(SunList::default().bytes(), 1024);
        assert!(list.holds(SunList::of((1280, 720), sun_more_budget((1280, 720), 64)).expect("a list")));
        assert!(!SunList::default().holds(list));
        // none for no ray, for every pixel's three (too many to list) or
        // for a view wider than a ray's word says
        assert_eq!(SunList::of((2560, 1440), 0.0), None);
        assert_eq!(SunList::of((2560, 1440), sun_more_budget((2560, 1440), SUN_MORE_MOST)), None);
        assert_eq!(SunList::of((8192, 100), 1.0), None);
        assert!(SunList::of((3840, 2160), sun_more_budget((3840, 2160), 64)).is_some());
        // AURORA_RT_SUN_MORE_PASS
        assert_eq!(sun_more_pass_named(None), SunMoreForced::Chosen);
        assert_eq!(sun_more_pass_named(Some(" reuse ")), SunMoreForced::Reuse);
        assert_eq!(sun_more_pass_named(Some("own")), SunMoreForced::Own);
        assert_eq!(sun_more_pass_named(Some("alt")), SunMoreForced::Alternate);
        assert_eq!(sun_more_pass_named(Some("on")), SunMoreForced::Chosen);
        // the shader's side of the layout, and of the choice
        let lights = include_str!("shaders/rt_lights.wgsl");
        assert!(lights.contains(&format!("const MORE_COUNT: u32 = {}u;", SunList::COUNT)));
        assert!(lights.contains(&format!("const MORE_ROOM: u32 = {}u;", SunList::ROOM)));
        assert!(lights.contains(&format!("const TALLY_AT: u32 = {}u;", SunList::TALLY)));
        assert!(lights.contains(&format!("const TALLY_SLOTS: u32 = {}u;", SunList::TALLY_SLOTS)));
        assert!(lights.contains(&format!("const MORE_LIST_AT: u32 = {}u;", SunList::HEAD)));
        assert!(2 * u64::from(SUN_ASK_SLOTS) <= SunList::COUNT && SunList::TALLY + 2 * SunList::TALLY_SLOTS <= SunList::HEAD);
        assert!(lights.contains("atomicStore(&sun_asks[MORE_LIST_AT + first + k], id.x | (id.y << 13u) | (k << 26u));"));
        assert!(
            lights.contains("atomicStore(&sun_asks[MORE_LIST_AT + 7u * room + id.y * u32(params.screen.x) + id.x], (first << 3u) | n);")
        );
        // (a pixel's count on three bits, a ray's pixel on thirteen each way)
        assert!(UNCOVERED_RAYS.max(SHARP_RAYS) < 8 && SunList::WIDEST < 1 << 13);
        // the three phases of the one reuse: only the full one sends rays
        // (line by line: a checkout may end the shader's lines otherwise)
        assert!(lights.contains("fn cs_lights_reuse(@builtin(global_invocation_id) id: vec3<u32>) {"));
        assert!(lights.contains("    lights_reuse(id, PHASE_FULL);"));
        assert!(lights.contains("fn cs_lights_reuse_list(@builtin(global_invocation_id) id: vec3<u32>) {"));
        assert!(lights.contains("    lights_reuse(id, PHASE_LIST);"));
        assert!(lights.contains("    lights_reuse(id, PHASE_ASK);"));
        assert!(include_str!("shaders/rt_sun_ray.wgsl").contains("        sun_met_mask = true;"));
    }

    /// A lamp's sample says how many frames the share may average of the
    /// shadow it found (rt_lights.wgsl `lamp_frames`, `MID_FRAMES`): beside
    /// its other bits, few for a shadow that walks, none said for one that
    /// stands.
    #[test]
    fn rt_shadows_a_lamp_sample_keeps_the_frames_of_the_shadow_it_found() {
        let lights = include_str!("shaders/rt_lights.wgsl");
        // the shader's own numbers and arithmetic, mirrored below
        for line in [
            "const HISTORY: f32 = 12.0;",
            "const MID_SEEN: u32 = 0x100u;",
            "const MID_DRAWN: u32 = 0x200u;",
            "const MID_MOVING: u32 = 0x400u;",
            "const MID_FRAMES: u32 = 11u;",
            "const LAMP_BEHIND: f32 = 0.5;",
            "const LAMP_FAST: f32 = 4.0;",
            "return LAMP_BEHIND / max(shadow_haste(shift, penumbra, pixel), 1e-6);",
            "word |= MID_MOVING | (u32(clamp(ceil(most), 1.0, 15.0)) << MID_FRAMES);",
            "f32((m.x >> MID_FRAMES) & 15u)",
            // the shadow goes further than what casts it
            "*shift = max(*shift, shadow_shift(came, span / max(span - t, 0.05), rode, origin - params.camera.xyz));",
            "frames = min(frames, lamp_most);",
        ] {
            assert!(lights.contains(line), "{line}");
        }
        let ray = include_str!("shaders/rt_sun_ray.wgsl");
        assert!(ray.contains("const HASTE_MOST: f32 = 64.0;"));
        assert!(ray.contains("return min(shift / max(max(penumbra, pixel), 1e-6), HASTE_MOST);"));
        const HISTORY: f32 = 12.0;
        let frames = |shift: f32, penumbra: f32, pixel: f32| 0.5 / (shift / penumbra.max(pixel).max(1e-6)).clamp(1e-6, 64.0);
        // (the word's bits for one that moves, `None` for a still shadow's)
        let word = |most: f32| (most < HISTORY).then(|| 0x400 | ((most.ceil().clamp(1.0, 15.0) as u32) << 11));
        let read = |word: u32| ((word >> 11) & 15) as f32;
        // the frames sit clear of the light's index and the other bits,
        // and hold every length under the history's
        assert_eq!((15u32 << 11) & (0xFF | 0x100 | 0x200 | 0x400), 0);
        const { assert!(HISTORY <= 15.0) };
        // a walk, 3 cm a frame under a 12 cm penumbra: two frames, fast
        // (`LAMP_FAST`)
        let pixel = 1.0 / 256.0;
        assert_eq!(word(frames(1.0 / 32.0, 0.125, pixel)).map(read), Some(2.0));
        // a sharp shadow that crosses a pixel a frame: this frame's rays
        assert_eq!(word(frames(pixel, 0.0, pixel)).map(read), Some(1.0));
        // a slow gesture, 8 mm a frame under a 6 cm penumbra: held to its
        // four frames, and not fast
        assert_eq!(word(frames(1.0 / 128.0, 0.0625, pixel)).map(read), Some(4.0));
        // an avatar that breathes, half a millimetre a frame: a still
        // shadow's, as one that does not move
        assert_eq!(word(frames(0.0005, 0.04, pixel)), None);
        assert_eq!(word(frames(0.0, 0.04, pixel)), None);
    }

    /// The sun's soft shadow of something that walks keeps up with it
    /// (rt_lights.wgsl `sun_glides`, `sun_behind`): dark as soon as every ray
    /// around says so, and gone as soon as none does. Its history was held
    /// against those rays as a still shadow's is, over up to thirty-two
    /// frames: a pale smear in front and a dark one left behind (2026-12-21,
    /// grid report).
    #[test]
    fn rt_shadows_the_suns_soft_shadow_keeps_up_with_what_casts_it() {
        let lights = include_str!("shaders/rt_lights.wgsl").replace("\r\n", "\n");
        // the shader's own numbers and arithmetic, mirrored below
        for line in [
            "const HISTORY_SUN: f32 = 32.0;",
            "const SHARP_DOUBT: f32 = 1e-6;",
            "const MOVING_KEPT: f32 = 2.0;",
            "const SUN_RANGE: i32 = 2;",
            "const SUN_BEHIND: f32 = 0.25;",
            "    return max(SUN_BEHIND / max(haste, 1e-6), 1.0);",
            "    return smoothstep(1.0 / HISTORY_SUN, 2.0 / HISTORY_SUN, haste);",
            "let keep = smoothstep(0.5 * SHARP_DOUBT, SHARP_DOUBT, pow(likely, 1.0 + past_sun.run)) * (1.0 - glides);",
            "kept_moving = select(max(past.moving - 1.0, 0.0), MOVING_KEPT, moving || followed || glides > 0.5);",
            "const CAME_APART: i32 = 3;",
            "let follows = follow() && (!back.moving || rides);",
            "if (differs || (follows && (past.moving > 0.5 || rides || shadow_moves_by(pixel, size)))) {",
            "let o = vec2<i32>(i32(k & 3u) * 2 - 3, i32(k >> 2u) * 2 - 3) * CAME_APART;",
            "haste *= clamp(sqrt(max(came_far / came.w - far * far, 0.0)) / far, 0.0, 1.0);",
            "glides = select(0.0, sun_glides(haste), near >= SHARP_PENUMBRA && near < PENUMBRA_UNKNOWN && trail());",
        ] {
            assert!(lights.contains(line), "{line}");
        }
        assert_eq!(ab_of("trail").map(|ab| ab.trail), Ok(true));
        assert_eq!(ab_of("follow").map(|ab| ab.follow), Ok(true));
        assert_eq!(ab_of("body").map(|ab| ab.body), Ok(true));
        assert_eq!(ab_of("card").map(|ab| ab.card), Ok(true));
        assert_eq!(ab_of("point").map(|ab| ab.point), Ok(true));
        assert_eq!(ab_of("level").map(|ab| ab.level), Ok(true));

        let step = |a: f32, b: f32, x: f32| {
            let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        // A shadow 40 cm wide with a penumbra of 18 cm goes over a patch of
        // floor, 4 mm a pixel, at 2.25 cm a frame, the view behind it moving
        // by a part of a pixel: the light the history holds in the full
        // shadow and where it has been, on average, and how far from the
        // truth it is within the penumbra, the grain that shows as dots.
        const W: usize = 420;
        const H: usize = 16;
        let sweep = |new: bool, follow: bool| -> (f32, f32, f32) {
            const WIDE: f32 = 0.4;
            const SOFT: f32 = 0.18;
            const WALK: f32 = 0.0225;
            const VIEW: f32 = 0.4;
            let at = |x: usize| x as f32 * 0.004 - 0.64;
            let truth = |x: f32, centre: f32| (((x - centre).abs() - 0.5 * WIDE) / SOFT + 0.5).clamp(0.0, 1.0);
            let mut seed = 7u32;
            let mut random = move || {
                seed = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
                (((seed >> ((seed >> 28) + 4)) ^ seed).wrapping_mul(277_803_737) >> 8) as f32 / 16_777_216.0
            };
            // (the light, its frames, the run it was held for, the frames
            // left to a shadow that moves)
            let mut centre = -0.5 * (WIDE + SOFT);
            // it stood until now
            let mut past: Vec<_> = (0..W * H).map(|i| (truth(at(i % W), centre), 32.0f32, 0.0f32, 0.0f32)).collect();
            let (mut inside, mut behind, mut grain) = ((0.0, 0.0), (0.0, 0.0), (0.0f32, 0.0));
            // (one way, then the other: read between pixels, and no drift)
            let mut view = VIEW;
            while centre < 0.65 {
                centre += WALK;
                view = -view;
                let lit: Vec<f32> = (0..W * H)
                    .map(|i| f32::from(random() < ((at(i % W) - centre).abs() - 0.5 * WIDE) / SOFT + 0.5))
                    .collect();
                let before = |past: &[(f32, f32, f32, f32)], i: usize, back: f32| {
                    let x = ((i % W) as f32 - back).clamp(0.0, (W - 1) as f32);
                    let row = i - i % W;
                    let (a, b) = (past[row + x.floor() as usize], past[row + x.ceil() as usize]);
                    let mix = |a: f32, b: f32| a + (b - a) * x.fract();
                    (mix(a.0, b.0), mix(a.1, b.1).floor(), mix(a.2, b.2), a.3.max(b.3))
                };
                let last = past;
                past = (0..W * H).map(|i| before(&last, i, view)).collect();
                past = (0..W * H)
                    .map(|i| {
                        let (mut was, mut frames, mut run, mut moving) = past[i];
                        let now = lit[i];
                        let around: Vec<usize> = (-2i32..=2)
                            .flat_map(|y| (-2i32..=2).map(move |x| (x, y)))
                            .filter(|(x, y)| (x + y) % 2 == 0)
                            .map(|(x, y)| {
                                let x = ((i % W) as i32 + x).clamp(0, W as i32 - 1);
                                let y = ((i / W) as i32 + y).clamp(0, H as i32 - 1);
                                y as usize * W + x as usize
                            })
                            .collect();
                        let left = moving;
                        frames = (frames + 1.0).min(32.0);
                        let lo = around.iter().map(|&q| lit[q]).fold(1.0, f32::min);
                        let hi = around.iter().map(|&q| lit[q]).fold(0.0, f32::max);
                        let mut haste = if lo < 0.5 { WALK / SOFT } else { 0.0 };
                        let further = || {
                            (0..16).any(|k| {
                                let x = ((i % W) as i32 + (k % 4 * 2 - 3) * 3).clamp(0, W as i32 - 1);
                                let y = ((i / W) as i32 + (k / 4 * 2 - 3) * 3).clamp(0, H as i32 - 1);
                                lit[y as usize * W + x as usize] < 0.5
                            })
                        };
                        let moves_by = || {
                            [(-2, -2), (2, -2), (-2, 2), (2, 2)].iter().any(|&(x, y)| {
                                let x = ((i % W) as i32 + x).clamp(0, W as i32 - 1);
                                let y = ((i / W) as i32 + y).clamp(0, H as i32 - 1);
                                lit[y as usize * W + x as usize] < 0.5
                            })
                        };
                        let asks = (was - now).abs() > 0.002 || moving > 0.5 || moves_by();
                        let followed = follow && asks && (lo < 0.5 || (moving > 0.5 && further()));
                        if followed {
                            // (every ray that is stopped tells the same step)
                            (was, frames, run, _) = before(&last, i, view + WALK / 0.004);
                            frames = (frames + 1.0).min(32.0);
                            (haste, moving) = (0.0, 0.0);
                        }
                        if (was - now).abs() <= 0.002 {
                            let moving = if followed { 2.0 } else { (left - 1.0).max(0.0) };
                            return (was + (now - was) / frames, frames, 0.0, moving);
                        }
                        let glides = if new { step(1.0 / 32.0, 2.0 / 32.0, haste) } else { 0.0 };
                        let mut within = was.clamp(lo, hi);
                        let (mut held, mut longer) = (false, 0.0);
                        if within != was && moving < 0.5 {
                            // (where the history was read, the shadow's own if followed)
                            let held_at = |q: usize| {
                                if followed {
                                    before(&last, q, view + WALK / 0.004).0
                                } else {
                                    past[q].0
                                }
                            };
                            let likely = around.iter().map(|&q| 1.0 - (lit[q] - held_at(q)).abs()).product::<f32>();
                            let keep = step(0.5e-6, 1e-6, likely.powf(1.0 + run)) * (1.0 - glides);
                            within += (was - within) * keep;
                            held = keep > 0.0;
                            longer = if keep > 0.5 { (run + 1.0).min(29.0) } else { 0.0 };
                        }
                        frames = (frames * (1.0 - (within - was).abs())).max(1.0);
                        let moving = if followed || glides > 0.5 { 2.0 } else { (left - 1.0).max(0.0) };
                        if haste > 0.0 && held {
                            frames = frames.min((1.0 / haste).max(1.0));
                        } else if haste > 0.0 && new {
                            frames = frames.min((0.25 / haste).max(1.0));
                        }
                        (within + (now - within) / frames, frames, longer, moving)
                    })
                    .collect();
                for (i, pixel) in past.iter().enumerate() {
                    let x = at(i % W);
                    if x > 0.3 && x < centre - 0.5 * (WIDE + SOFT) - 0.02 {
                        behind = (behind.0 + pixel.0, behind.1 + 1.0);
                    } else if x > 0.3 && (x - centre).abs() < 0.5 * (WIDE - SOFT) {
                        inside = (inside.0 + pixel.0, inside.1 + 1.0);
                    }
                    let truth = truth(x, centre);
                    if x > 0.3 && x < 0.9 && truth > 0.0 && truth < 1.0 {
                        grain = (grain.0 + (pixel.0 - truth).powi(2), grain.1 + 1.0);
                    }
                }
            }
            (inside.0 / inside.1, behind.0 / behind.1, (grain.0 / grain.1).sqrt())
        };
        let (inside, behind, grain) = sweep(true, true);
        assert!(inside < 0.02 && behind > 0.98, "{inside} in the shadow, {behind} behind it");
        // read where the ground was, over the few frames it is true for
        // there, the history held its rays' grain (2026-12-22, grid report)
        let (_, _, loose) = sweep(true, false);
        println!("grain {grain}, {loose} without following");
        assert!(
            grain < 0.1 && loose > 2.0 * grain,
            "{grain} off the truth, {loose} without following"
        );
        // (what it was)
        let (inside, behind, _) = sweep(false, false);
        assert!(inside > 0.05 && behind < 0.9, "{inside} in the shadow, {behind} behind it");
        // an avatar that stands and breathes: a still shadow's history
        assert_eq!(step(1.0 / 32.0, 2.0 / 32.0, 0.0005 / 0.04), 0.0);
    }

    /// The share's history keeps, with its frames, the frames left to the
    /// shadow of something that moves (rt_lights.wgsl `share_frames_kept`,
    /// `share_history`): both come back from a 16-bit float as they went
    /// in, and what rt_denoise.wgsl reads as the frames stays the frames.
    #[test]
    fn rt_shadows_the_share_keeps_its_frames_and_the_moving_shadows() {
        let lights = include_str!("shaders/rt_lights.wgsl");
        // the shader's own numbers and arithmetic, mirrored below
        assert!(lights.contains("const HISTORY: f32 = 12.0;"));
        assert!(lights.contains("const LAMP_MOVING_KEPT: f32 = 6.0;"));
        assert!(lights.contains("floor(clamp(frames, 1.0, 15.0) * 8.0) / 8.0 + clamp(round(moving), 0.0, LAMP_MOVING_KEPT) / 64.0"));
        assert!(lights.contains("let eighths = was.a * 8.0 + 1.0 / 64.0;"));
        assert!(lights.contains("round(fract(eighths) * 8.0 - 0.125)"));
        assert!(lights.contains("floor(eighths) / 8.0"));
        // a 16-bit float's eleven bits
        let half = |v: f32| {
            let step = 2f32.powi(v.log2().floor() as i32 - 10);
            (v / step).round() * step
        };
        let kept = |frames: f32, moving: f32| (frames.clamp(1.0, 15.0) * 8.0).floor() / 8.0 + moving.round().clamp(0.0, 6.0) / 64.0;
        let read = |stored: f32| {
            let eighths = stored * 8.0 + 1.0 / 64.0;
            (eighths.floor() / 8.0, (eighths.fract() * 8.0 - 0.125).round())
        };
        for eighth in 8..=120 {
            let frames = eighth as f32 / 8.0;
            for moving in 0..=6 {
                let stored = half(kept(frames, moving as f32));
                assert_eq!(read(stored), (frames, moving as f32), "{frames} frames, {moving} moving");
                assert!((stored - frames).abs() < 0.1, "{frames} frames, {moving} moving");
            }
        }
        // between two eighths the frames go down to the lower, and never under one
        assert_eq!(read(half(kept(3.3, 2.0))), (3.25, 2.0));
        assert_eq!(read(half(kept(0.2, 0.0))), (1.0, 0.0));
        assert_eq!(read(half(kept(40.0, 9.0))), (15.0, 6.0));
    }

    #[test]
    fn rt_shadows_row_major_keeps_the_translation_last() {
        let m = glam::Mat4::from_scale_rotation_translation(
            glam::Vec3::new(2.0, 3.0, 4.0),
            glam::Quat::from_rotation_z(0.5),
            glam::Vec3::new(10.0, 20.0, 30.0),
        );
        let r = row_major(&m.to_cols_array_2d());
        let p = glam::Vec3::new(0.3, -1.2, 2.5);
        let want = m.transform_point3(p);
        let got = glam::Vec3::new(
            r[0] * p.x + r[1] * p.y + r[2] * p.z + r[3],
            r[4] * p.x + r[5] * p.y + r[6] * p.z + r[7],
            r[8] * p.x + r[9] * p.y + r[10] * p.z + r[11],
        );
        assert!(got.distance(want) < 1e-4, "{got} != {want}");
    }

    #[test]
    fn a_frames_timestamps_are_all_written_and_in_order() {
        assert!(one_frame(&[10, 10, 25, 40]));
        // a mark the GPU never wrote
        assert!(!one_frame(&[0, 0, 25, 40]));
        assert!(!one_frame(&[0, 0, 0, 0]));
        // a pass that did not run this frame keeps an earlier frame's time
        assert!(!one_frame(&[50, 60, 25, 40]));
        assert!(!one_frame(&[10, 20, 0, 0]));
    }

    /// A device with timestamps, for [`Timer`]'s test: none (skipped)
    /// without a GPU, or on one that has no timestamps.
    fn timed_device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return None;
        };
        if !adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            eprintln!("no timestamps on this GPU: skipped");
            return None;
        }
        Some(
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                required_features: wgpu::Features::TIMESTAMP_QUERY,
                required_limits: adapter.limits(),
                ..Default::default()
            }))
            .expect("GPU device"),
        )
    }

    /// Frames of a mark then a pass, as the shadows time their pose and
    /// their trace: the steps come out as times a frame can take. On Metal
    /// a frame's own commands do not read its timestamps: an Apple GPU has
    /// not written them yet.
    #[test]
    fn the_timer_reads_the_marks_and_the_passes_of_a_frame_gpu() {
        use std::sync::atomic::Ordering;
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = timed_device() else { return };
        let metal = device.adapter_info().backend == wgpu::Backend::Metal;
        let mut timer = Timer::pacing(&device, &queue, 3).expect("a device with timestamps");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(
                "@group(0) @binding(0) var<storage, read_write> cells: array<u32>;
                 @compute @workgroup_size(64) fn work(@builtin(global_invocation_id) at: vec3<u32>) {
                     cells[at.x] = cells[at.x] * 1664525u + 1013904223u;
                 }"
                .into(),
            ),
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: Some("work"),
            compilation_options: Default::default(),
            cache: None,
        });
        let cells = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 4 << 16,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: cells.as_entire_binding(),
            }],
        });
        let mut timed = 0;
        for frame in 0..8 * Later::EVERY {
            timer.harvest();
            timed += u32::from(timer.timed());
            timer.weigh(1);
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            timer.mark(&mut encoder, "mark", 0);
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: None,
                    timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                        query_set: &timer.queries,
                        beginning_of_pass_write_index: Some(1),
                        end_of_pass_write_index: Some(2),
                    }),
                });
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.dispatch_workgroups(1 << 10, 1, 1);
            }
            timer.resolve(&mut encoder);
            if metal && frame == 0 {
                let read = timer.ring.iter().any(|(_, state)| state.load(Ordering::Acquire) == WRITTEN);
                assert!(!read, "the frame's own commands read its timestamps");
            }
            timer.read(&mut encoder);
            queue.submit([encoder.finish()]);
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        }
        assert!(timer.samples > 0, "no frame's timestamps were read");
        // (the frames it says it reads, whose vertices the pose budget
        // counts: one in `Later::EVERY` on Metal, and no time but theirs)
        assert_eq!(timed, if metal { 8 } else { 8 * Later::EVERY });
        assert!(timer.samples <= timed, "{} frames read of {timed} timed", timer.samples);
        // (each frame weighed 1: what the timer weighs is its samples')
        assert_eq!(timer.weighed.sum, u64::from(timer.samples));
        for (step, sum) in timer.sums.iter().enumerate() {
            let ms = sum / f64::from(timer.samples);
            assert!((0.0..1000.0).contains(&ms), "step {step} took {ms} ms");
        }
    }
}
