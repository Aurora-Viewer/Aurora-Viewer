//! Aurora Weather: snow gathering on avatars. Out in falling snow, what
//! faces the sky on an avatar slowly whitens (shoulders, a hood, hair, a
//! hat); what stops facing it, or goes under cover, melts again, and what
//! turns past the vertical slides off.
//!
//! The snow is remembered on the body, not painted on whatever faces up in
//! this frame: the skeleton is cut into regions (`REGION_JOINTS`: pelvis,
//! chest, head, upper arm, forearm…, every joint taking the region of its
//! nearest ancestor that leads one), and each region keeps six amounts, one
//! per side of its leading joint's frame (+X front, -X back, +Y left, -Y
//! right, +Z top, -Z bottom at rest). Each frame a side gathers while it
//! faces within 60° of straight up out in the open, melts while it is
//! covered or turned further away, and slides off past 80°. Bending over a
//! moment therefore leaves the back clean, and standing up after lying in
//! the snow lets it fall off the back over a few seconds, where the old
//! amount per avatar whitened and cleaned whatever faced up at once.
//!
//! Under cover means something solid above the region (a roof, an umbrella
//! held up): rays straight up through the picking's triangles, from above
//! the avatar's highest joint (so that a hat does not cover its own head),
//! every two seconds per avatar, one per column of regions (`look_up`:
//! standing, one or two). Only the 16 nearest avatars drawn in full gather
//! (`GATHERING`): not an impostor's picture nor a jellydoll; the others keep
//! what they have while it snows, and it melts once it stops.
//!
//! The face takes none (`takes_no_snow`: every joint of a Bento head's
//! face, `mFace…` but the ears, and the eyeballs): warm skin melts it as it lands, and
//! the tops of the nose, the lips and the cheeks, the tongue and the teeth
//! looked up in the head's frame and whitened oddly. The top of the head
//! and the hair, on `mHead` and `mSkull`, still gather it. A head that is
//! all on `mHead` (the system head, an old mesh head) still takes it on
//! what faces up.
//!
//! A worn animesh (ears, a tail, wings on a skeleton of their own) keeps
//! its own memory the same way, by its own skeleton's pose, under the
//! cover over its wearer's head; one on the ground takes none.
//!
//! The amounts go to the renderer in the avatar's joint palette, in a block
//! of `ENTRIES` matrices after its live morph weights (`anim::AVATAR_SNOW`,
//! read by `vs_main`'s `avatar_snow`): a header with the mark and the
//! skeleton's rotation, the leading joint of each region, the region of each
//! palette entry (joints, then anchors: what an avatar wears takes the snow
//! of its point's region), then the amounts. The vertex shader takes each
//! vertex's normal into the frame of each joint it is skinned to and reads
//! the region's sides there, weighted as its skinning.

use super::anim::{ANCHOR_BASE, ANCHORS, PALETTE_JOINTS};
use super::avatar::AvatarLibrary;
use super::{Scene, anchors};
use crate::world::World;
use glam::{Mat3, Mat4, Vec2, Vec3};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Regions, the first (0) being none: what takes no snow.
pub const REGIONS: usize = aurora_render::AVATAR_SNOW_REGIONS as usize;
/// Matrices of the snow block of a palette (`aurora_render::AVATAR_SNOW_ENTRIES`).
pub const ENTRIES: usize = aurora_render::AVATAR_SNOW_ENTRIES as usize;
const SIDES: usize = 6;
/// The block's parts, in matrices from its start (common.wgsl reads them
/// at the same places).
const FRAMES_AT: usize = 1;
const REGION_OF_AT: usize = 2;
const SIDES_AT: usize = 6;
/// Palette entries of a skeleton the region table covers: its joints, then
/// its anchors (the root and the attachment points).
const INDEXED: usize = ANCHOR_BASE + ANCHORS;
// the parts fit the block and their packing (five bits a region, eight a
// leading joint)
const _: () = assert!(SIDES_AT * 16 + REGIONS * SIDES <= ENTRIES * 16);
const _: () = assert!(REGION_OF_AT * 16 + INDEXED / 4 <= SIDES_AT * 16);
const _: () = assert!(FRAMES_AT * 16 + REGIONS / 2 <= REGION_OF_AT * 16);
const _: () = assert!(REGIONS <= 32 && INDEXED <= 256);

/// The joint leading each region from 1 on: the region's sides are those
/// of its frame. A joint takes the region of the nearest of these above it
/// (itself included): the collision volumes and the Bento spine, face,
/// fingers and toes that of their bone.
const REGION_JOINTS: [&str; REGIONS - 1] = [
    "mPelvis",
    "mTorso",
    "mChest",
    "mNeck",
    "mHead",
    "mCollarLeft",
    "mShoulderLeft",
    "mElbowLeft",
    "mWristLeft",
    "mCollarRight",
    "mShoulderRight",
    "mElbowRight",
    "mWristRight",
    "mHipLeft",
    "mKneeLeft",
    "mAnkleLeft",
    "mHipRight",
    "mKneeRight",
    "mAnkleRight",
    "mTail1",
    "mTail4",
    "mWing1Left",
    "mWing1Right",
    "mHindLimb1Left",
    "mHindLimb1Right",
];

/// Joints that take no snow whatever they face: the face's (nose, lips,
/// cheeks, brows, lids, jaw, tongue, teeth, eyes) and the eyeballs. Not the
/// ears (`mFaceEar…`): what a pair of cat ears is rigged to, as often as
/// not, and their tops hold snow.
fn takes_no_snow(name: &str) -> bool {
    (name.starts_with("mFace") && !name.starts_with("mFaceEar")) || name == "mEyeLeft" || name == "mEyeRight"
}

/// The head's region (a worn animesh takes the cover over it).
const HEAD: usize = 5;

/// The sides of a region's frame, in the order the shader reads them.
const AXES: [Vec3; SIDES] = [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z];

/// Only avatars this near the camera gather snow (m).
const REACH: f32 = 64.0;
/// Cover counts within this far above the avatar (m).
const COVER: f32 = 60.0;
/// The rays up start this far above the avatar's highest joint (m): above
/// a hat, below most roofs.
const ABOVE: f32 = 0.35;
/// Each avatar looks up for cover this often, every region at once (cover
/// rarely comes and goes faster; the avatars' looks are spread over it).
const LOOK: Duration = Duration::from_secs(2);
/// Regions within this of each other across (m) share one ray up: standing,
/// most of a body is one or two columns.
const SHARE: f32 = 0.3;
/// At most this many avatars gather snow, the nearest drawn in full (not
/// an impostor's picture nor a jellydoll's silhouette); the others keep
/// what they have, unchanged, as those out of reach.
const GATHERING: usize = 16;
/// A side gathers snow while it faces within 60° of straight up (the
/// cosine), the more the straighter...
const GATHER_UP: f32 = 0.5;
const GATHER_FULL: f32 = 0.9;
/// ...and slides off once it turns past about 80°.
const SLIDE_UP: f32 = 0.17;
/// Seconds to slide off entirely: turned just past 80°, and facing the
/// ground (a cosine of -0.5 and below).
const SLIDE_SLOW: f32 = 20.0;
const SLIDE_FAST: f32 = 1.5;

/// `AURORA_AVATAR_SNOW_RATE=<x>`: the snow on avatars gathers, melts and
/// slides x times as fast (tests: a full cover in seconds).
fn rate() -> f32 {
    static RATE: OnceLock<f32> = OnceLock::new();
    *RATE.get_or_init(|| {
        std::env::var("AURORA_AVATAR_SNOW_RATE")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|x| x.is_finite() && *x > 0.0)
            .unwrap_or(1.0)
    })
}

/// How a side's snow changes over `dt` s: `up` how much it faces the sky
/// (the cosine of its angle from straight up), `snow` how hard it snows,
/// `rain` how hard it rains, `open` nothing above it. It gathers facing up
/// out in falling snow, fully in about a minute when it falls hard (three
/// in the lightest);
/// past 80° it slides off (in 20 s, down to a second and a half facing the
/// ground); otherwise it melts in rain in about a minute, covered or turned
/// away in two, and out in the open once it stops in five.
fn step(amount: f32, dt: f32, up: f32, snow: f32, rain: f32, open: bool) -> f32 {
    let next = if up < SLIDE_UP {
        // (eased: a side just past it holds a while, one facing down not)
        let t = ((SLIDE_UP - up) / (SLIDE_UP + 0.5)).clamp(0.0, 1.0);
        amount - dt * (1.0 / SLIDE_SLOW + t * t * (1.0 / SLIDE_FAST - 1.0 / SLIDE_SLOW))
    } else if snow > 0.0 && open && up > GATHER_UP {
        let w = ((up - GATHER_UP) / (GATHER_FULL - GATHER_UP)).clamp(0.0, 1.0);
        amount + dt * w * (0.2 + snow) / 72.0
    } else if rain > 0.0 {
        amount - dt / 60.0
    } else if open && up > GATHER_UP {
        amount - dt / 300.0
    } else {
        amount - dt / 120.0
    };
    next.clamp(0.0, 1.0)
}

/// The regions of the skeleton and of the palette entries, the same for
/// every avatar (one rig), and the block's matrices that hold them.
pub struct Layout {
    /// Leading joint of each region (0 for none).
    frame: [usize; REGIONS],
    /// The block's matrices from `FRAMES_AT` to `SIDES_AT`.
    tables: [[[f32; 4]; 4]; SIDES_AT - FRAMES_AT],
}

impl Layout {
    pub fn new(lib: &AvatarLibrary) -> Layout {
        let rig = &lib.rig;
        let mut frame = [0usize; REGIONS];
        let mut leads = HashMap::new();
        for (k, name) in REGION_JOINTS.iter().enumerate() {
            if let Some(&j) = rig.names.get(*name) {
                frame[k + 1] = j;
                leads.insert(j, (k + 1) as u8);
            }
        }
        let pelvis = leads.get(&rig.pelvis).copied().unwrap_or(1);
        let region_of_joint = |joint: usize| -> u8 {
            if rig.canonical_names.get(joint).is_some_and(|n| takes_no_snow(n)) {
                return 0;
            }
            let mut at = Some(joint);
            // (bounded: a broken parent chain must not hang the viewer)
            for _ in 0..rig.parent.len() {
                let Some(j) = at else {
                    break;
                };
                if let Some(&r) = leads.get(&j) {
                    return r;
                }
                at = rig.parent.get(j).copied().flatten();
            }
            pelvis
        };
        let mut region_of = vec![0u8; INDEXED];
        for (j, r) in region_of.iter_mut().enumerate().take(rig.len().min(ANCHOR_BASE)) {
            *r = region_of_joint(j);
        }
        // the anchors: the root, then each attachment point by its joint
        region_of[ANCHOR_BASE] = pelvis;
        for (k, id) in lib.anchor_points.iter().enumerate() {
            let Some(r) = region_of.get_mut(ANCHOR_BASE + 1 + k) else {
                break;
            };
            *r = lib
                .attach_points
                .get(id)
                .and_then(|ap| ap.animated_joint.map(|(j, _)| j).or(ap.joint))
                .map_or(pelvis, region_of_joint);
        }
        let mut block = [[[0.0f32; 4]; 4]; SIDES_AT];
        // the leading joints, two to a float (8 bits each)
        for (r, &j) in frame.iter().enumerate() {
            put(&mut block, FRAMES_AT * 16 + r / 2, (j as u32) << (8 * (r % 2)));
        }
        // the regions, four to a float (5 bits each)
        for (j, &r) in region_of.iter().enumerate() {
            put(&mut block, REGION_OF_AT * 16 + j / 4, u32::from(r) << (5 * (j % 4)));
        }
        let mut tables = [[[0.0f32; 4]; 4]; SIDES_AT - FRAMES_AT];
        tables.copy_from_slice(&block[FRAMES_AT..SIDES_AT]);
        Layout { frame, tables }
    }

    /// The region of palette entry `j`, unpacked from the tables as the
    /// shader's `snow_region` does.
    #[cfg(test)]
    fn region_of(&self, j: usize) -> u8 {
        let f = (REGION_OF_AT - FRAMES_AT) * 16 + j / 4;
        let packed = self.tables[f / 16][(f % 16) / 4][f % 4] as u32;
        ((packed >> (5 * (j % 4))) & 31) as u8
    }
}

/// Add `bits` to float `f` of a block (counted through its matrices,
/// columns first, as the shader's `snow_float`): the packed tables hold
/// integers below 2^24, exact in a float.
fn put(block: &mut [[[f32; 4]; 4]], f: usize, bits: u32) {
    let v = &mut block[f / 16][(f % 16) / 4][f % 4];
    *v = (*v as u32 | bits) as f32;
}

/// The block's header: the mark the shader needs to read it as snow
/// (`aurora_render::AVATAR_SNOW_MARK`), the skeleton's rotation (skeleton
/// space to the world) in its first three columns and the most snow on any
/// side (w of the first), which lets the shader skip the rest. No snow (none
/// gathered, or "Snow on avatars" off) is an empty entry without the mark:
/// the shader leaves the mesh as it is.
pub fn header(root: Mat3, most: f32) -> [[f32; 4]; 4] {
    if most <= 0.0 {
        return [[0.0; 4]; 4];
    }
    [
        root.x_axis.extend(most).to_array(),
        root.y_axis.extend(0.0).to_array(),
        root.z_axis.extend(0.0).to_array(),
        [0.0, 0.0, 0.0, aurora_render::AVATAR_SNOW_MARK],
    ]
}

#[derive(Clone, Debug)]
struct Snowed {
    sides: [[f32; SIDES]; REGIONS],
    /// Nothing above the region at its last look.
    open: [bool; REGIONS],
    /// When the next look is due.
    next_look: Instant,
    /// Skeleton space to the world, as of the last update.
    root: Mat3,
}

impl Snowed {
    fn new(now: Instant, id: &Uuid) -> Snowed {
        Snowed {
            sides: [[0.0; SIDES]; REGIONS],
            // (none gathers before its first look)
            open: [false; REGIONS],
            // (the avatars' looks spread over the period, not all in one
            // frame: a crowd arriving together)
            next_look: now + Duration::from_millis((id.as_u128() % LOOK.as_millis()) as u64),
            root: Mat3::IDENTITY,
        }
    }

    fn most(&self) -> f32 {
        self.sides.iter().flatten().fold(0.0, |a, &b| a.max(b))
    }
}

#[derive(Default)]
pub struct AvatarSnow {
    avatars: HashMap<Uuid, Snowed>,
    layout: Option<Arc<Layout>>,
    last: Option<Instant>,
}

/// Whether the sky is open above each region (its place across, `columns`;
/// none for a region its skeleton lacks), asking `open_at` as few times as
/// the columns need: a region within `SHARE` of one already asked takes
/// its answer.
fn look_up(columns: &[Option<Vec2>; REGIONS], mut open_at: impl FnMut(Vec2) -> bool) -> [bool; REGIONS] {
    let mut asked: Vec<(Vec2, bool)> = Vec::new();
    let mut open = [false; REGIONS];
    for (r, column) in columns.iter().enumerate().skip(1) {
        let Some(xy) = *column else {
            continue;
        };
        open[r] = match asked.iter().find(|(at, _)| at.distance(xy) <= SHARE) {
            Some(&(_, o)) => o,
            None => {
                let o = open_at(xy);
                asked.push((xy, o));
                o
            }
        };
    }
    open
}

/// The rotation part of `m` without its scale (the shape's bone lengths).
fn rotation(m: &Mat4) -> Mat3 {
    let a = Mat3::from_mat4(*m);
    Mat3::from_cols(
        a.x_axis.normalize_or_zero(),
        a.y_axis.normalize_or_zero(),
        a.z_axis.normalize_or_zero(),
    )
}

impl AvatarSnow {
    /// One frame: `snow` how hard it snows (0 when it does not), `rain` how
    /// hard it rains, near `eye`.
    pub fn update(&mut self, scene: &Scene, world: &World, now: Instant, snow: f32, rain: f32, eye: Vec3) {
        let dt = self.last.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32().min(1.0)) * rate();
        self.last = Some(now);
        let layout = self.layout.get_or_insert_with(|| Arc::new(Layout::new(&scene.avatar_lib))).clone();
        let mut seen = HashSet::new();
        // every skeleton an avatar has: its own, and those of the animesh it
        // wears (ears, a tail, wings on a skeleton of their own), after it,
        // which take its cover; none on the ground (pets, vehicles)
        let mut owners: Vec<(Uuid, usize, u32, Option<Uuid>)> = scene
            .palette_slots
            .iter()
            .filter_map(|(id, &slot)| {
                let idx = world.objects.index_of_uuid(id)?;
                if world.objects.get(idx)?.is_avatar() {
                    return Some((*id, idx, slot, None));
                }
                let (wearer, _) = Scene::wearer_avatar(world, idx)?;
                Some((*id, idx, slot, Some(wearer)))
            })
            .collect();
        owners.sort_by_key(|o| o.3.is_some());
        // the nearest avatars within reach drawn in full gather it
        let paperdolled = |idx: usize| scene.too_complex.contains(&idx) || scene.far_avatars.contains_key(&idx);
        let mut near: Vec<(f32, Uuid)> = owners
            .iter()
            .filter(|o| o.3.is_none() && !paperdolled(o.1))
            .filter_map(|o| {
                let (p, _, _) = Scene::object_transform(world, o.1, now, 0)?;
                let d = (p - eye).length();
                (d <= REACH).then_some((d, o.0))
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let gathering: HashSet<Uuid> = near.iter().take(GATHERING).map(|n| n.1).collect();
        for (id, idx, slot, wearer) in owners {
            let Some((p, r, false)) = Scene::object_transform(world, idx, now, 0) else {
                continue;
            };
            let model = anchors::skeleton_model(world, &scene.meshes, idx, p, r, 1.0);
            let root = rotation(&model);
            if !gathering.contains(&wearer.unwrap_or(id)) {
                // what it has keeps following it, held while it snows, and
                // melts once it stops (no look up, no slide): a crowd beyond
                // the nearest, a jellydoll, white in the rain until it came
                // near
                if let Some(s) = self.avatars.get_mut(&id) {
                    s.root = root;
                    if snow <= 0.0 {
                        let melt = dt / if rain > 0.0 { 60.0 } else { 120.0 };
                        for side in s.sides.iter_mut().flatten() {
                            *side = (*side - melt).max(0.0);
                        }
                    }
                }
                continue;
            }
            // a worn animesh's joints are its own skeleton's, which may stand
            // far from where its mesh is (a pair of ears on a whole body
            // hanging from the head): no rays from them, the cover over its
            // wearer's head instead
            let wearer_open = wearer.map(|w| self.avatars.get(&w).is_some_and(|a| a.open[HEAD]));
            seen.insert(id);
            let s = self.avatars.entry(id).or_insert_with(|| Snowed::new(now, &id));
            s.root = root;
            // nothing to do while none falls and none lies
            if snow <= 0.0 && s.most() <= 0.0 {
                continue;
            }
            let base = slot as usize * PALETTE_JOINTS;
            let mut frames = [None; REGIONS];
            for (r, f) in frames.iter_mut().enumerate().skip(1) {
                *f = scene
                    .palettes
                    .get(base + layout.frame[r])
                    .map(|m| model * Mat4::from_cols_array_2d(m))
                    .filter(|m| m.is_finite());
            }
            if let Some(open) = wearer_open {
                s.open = [open; REGIONS];
            } else if snow > 0.0 && now >= s.next_look {
                s.next_look = now + LOOK;
                let top = frames.iter().flatten().map(|m| m.w_axis.z).fold(f32::MIN, f32::max);
                let columns = frames.map(|f| f.map(|m| m.w_axis.truncate().truncate()));
                s.open = look_up(&columns, |xy| !scene.covered_above(world, xy.extend(top + ABOVE), COVER, true));
            }
            for (r, f) in frames.iter().enumerate().skip(1) {
                let Some(m) = f else {
                    continue;
                };
                let axes = rotation(m);
                for (side, axis) in AXES.iter().enumerate() {
                    let up = (axes * *axis).z;
                    s.sides[r][side] = step(s.sides[r][side], dt, up, snow, rain, s.open[r]);
                }
            }
        }
        // (what has left, its skeleton gone, goes with it: kept, it was
        // never clear, and the update ran on in clear weather)
        self.avatars
            .retain(|id, s| scene.palette_slots.contains_key(id) && (seen.contains(id) || s.most() > 0.0));
    }

    /// No avatar has snow left on it: with none falling, nothing to update.
    pub fn is_clear(&self) -> bool {
        self.avatars.values().all(|s| s.most() <= 0.0)
    }

    /// The snow block of an avatar's palette (`ENTRIES` matrices), None
    /// when it has none: then only its header is cleared (no mark).
    pub fn block(&self, id: &Uuid) -> Option<[[[f32; 4]; 4]; ENTRIES]> {
        let s = self.avatars.get(id)?;
        let layout = self.layout.as_ref()?;
        let most = s.most();
        if most <= 0.0 {
            return None;
        }
        let mut block = [[[0.0f32; 4]; 4]; ENTRIES];
        block[0] = header(s.root, most);
        block[FRAMES_AT..SIDES_AT].copy_from_slice(&layout.tables);
        for (r, sides) in s.sides.iter().enumerate() {
            for (side, &v) in sides.iter().enumerate() {
                let f = SIDES_AT * 16 + r * SIDES + side;
                block[f / 16][(f % 16) / 4][f % 4] = v;
            }
        }
        Some(block)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> AvatarLibrary {
        AvatarLibrary::load()
    }

    /// Float `f` of a block as an integer, as the shader unpacks it.
    fn bits(block: &[[[f32; 4]; 4]], f: usize) -> u32 {
        block[f / 16][(f % 16) / 4][f % 4] as u32
    }

    #[test]
    fn the_block_fits_the_palette() {
        assert_eq!(ENTRIES, super::super::anim::AVATAR_WATER - super::super::anim::AVATAR_SNOW);
        // object.wgsl reads the parts at these floats
        let wgsl = include_str!("../../../aurora-render/src/shaders/object.wgsl");
        for read in [
            format!("snow_float(base, {}u + r / 2u)", FRAMES_AT * 16),
            format!("snow_float(base, {}u + j / 4u)", REGION_OF_AT * 16),
            format!("let o = {}u + r * {SIDES}u;", SIDES_AT * 16),
        ] {
            assert!(wgsl.contains(&read), "object.wgsl reads {read}");
        }
    }

    /// The shader reads snow only from a block the viewer marked: the
    /// identity a palette starts with and a joint's matrix are no snow.
    #[test]
    fn only_a_marked_header_is_snow() {
        let identity = Mat4::IDENTITY.to_cols_array_2d();
        assert_ne!(identity[3][3], aurora_render::AVATAR_SNOW_MARK);
        let h = header(Mat3::IDENTITY, 0.4);
        assert_eq!(h[3][3], aurora_render::AVATAR_SNOW_MARK);
        assert_eq!(h[0][3], 0.4);
        assert_eq!(h[2][2], 1.0);
        assert_ne!(header(Mat3::IDENTITY, 0.0)[3][3], aurora_render::AVATAR_SNOW_MARK);
    }

    #[test]
    fn regions_follow_the_bones_and_spare_the_face() {
        let lib = library();
        let layout = Layout::new(&lib);
        let rig = &lib.rig;
        let region = |name: &str| {
            let j = *rig.names.get(name).unwrap_or_else(|| panic!("{name} in the rig"));
            layout.region_of(j)
        };
        for name in REGION_JOINTS {
            assert!(rig.names.contains_key(name), "{name} in the rig");
        }
        let head = region("mHead");
        assert_ne!(head, 0);
        assert_eq!(usize::from(head), HEAD);
        // the face, the mouth's inside and the eyes: none
        for name in [
            "mFaceNoseCenter",
            "mFaceLipLowerCenter",
            "mFaceLipUpperCenter",
            "mFaceCheekUpperLeft",
            "mFaceForeheadCenter",
            "mFaceJaw",
            "mFaceTongueTip",
            "mFaceTeethUpper",
            "mFaceEyeAltRight",
            "mFaceRoot",
            "mEyeLeft",
        ] {
            assert_eq!(region(name), 0, "{name} takes no snow");
        }
        // the top of the head and the hair, the ears
        assert_eq!(region("mSkull"), head);
        assert_eq!(region("mFaceEar2Left"), head);
        assert_eq!(region("mHandIndex3Left"), region("mWristLeft"));
        assert_eq!(region("mToeRight"), region("mAnkleRight"));
        assert_eq!(region("BUTT"), region("mPelvis"));
        assert_eq!(region("mSpine4"), region("mTorso"));
        assert_eq!(region("mTail6"), region("mTail4"));
        assert_ne!(region("mWristLeft"), region("mWristRight"));
        // what is worn on the head takes the head's snow
        let skull = lib.attach_names.iter().find(|(_, n)| n.as_str() == "Skull").map(|(id, _)| *id);
        let anchor = skull
            .and_then(|id| lib.anchor_points.iter().position(|p| *p == id))
            .expect("a Skull anchor");
        assert_eq!(layout.region_of(ANCHOR_BASE + 1 + anchor), head);
    }

    /// The tables unpack as the shader does to what the layout holds.
    #[test]
    fn the_tables_unpack_as_written() {
        let layout = Layout::new(&library());
        let mut block = [[[0.0f32; 4]; 4]; ENTRIES];
        block[FRAMES_AT..SIDES_AT].copy_from_slice(&layout.tables);
        for (r, &lead) in layout.frame.iter().enumerate() {
            let f = (bits(&block, FRAMES_AT * 16 + r / 2) >> (8 * (r % 2))) & 255;
            assert_eq!(f as usize, lead);
        }
        for j in 0..INDEXED {
            let got = (bits(&block, REGION_OF_AT * 16 + j / 4) >> (5 * (j % 4))) & 31;
            assert_eq!(got, u32::from(layout.region_of(j)), "palette entry {j}");
            assert!((got as usize) < REGIONS);
        }
        // every region leads somewhere, and some entry is in each
        for r in 1..REGIONS {
            assert!((0..INDEXED).any(|j| usize::from(layout.region_of(j)) == r), "region {r} used");
        }
    }

    #[test]
    fn a_side_gathers_facing_up_in_the_open_and_melts_under_cover_or_in_rain() {
        let mut a = 0.0;
        // three minutes of heavy snow facing up, out in the open
        for _ in 0..180 {
            a = step(a, 1.0, 1.0, 1.0, 0.0, true);
        }
        assert!(a > 0.9, "{a}");
        // under a roof while it snows: none gathers, it melts
        let before = a;
        a = step(a, 10.0, 1.0, 1.0, 0.0, false);
        assert!(a < before);
        // in rain, gone within about a minute
        for _ in 0..70 {
            a = step(a, 1.0, 1.0, 0.0, 0.5, true);
        }
        assert_eq!(a, 0.0);
    }

    #[test]
    fn steep_sides_gather_none_and_slide_off() {
        // facing 70° from up while it snows: none gathers
        let tilted = 70f32.to_radians().cos();
        assert_eq!(step(0.0, 30.0, tilted, 1.0, 0.0, true), 0.0);
        // a full side turned to 70°: it melts slowly, still there after 10 s
        let mut a = 1.0;
        for _ in 0..10 {
            a = step(a, 1.0, tilted, 1.0, 0.0, true);
        }
        assert!(a > 0.85, "{a}");
        // turned face down: gone in two seconds
        let mut a = 1.0;
        for _ in 0..20 {
            a = step(a, 0.1, -1.0, 1.0, 0.0, true);
        }
        assert_eq!(a, 0.0);
        // just past 80°: a slow slide, a few seconds hold some
        let mut a = 1.0;
        for _ in 0..5 {
            a = step(a, 1.0, 0.1, 1.0, 0.0, true);
        }
        assert!(a > 0.5 && a < 1.0, "{a}");
    }

    /// Regions standing in one column share a ray up; spread out (lying),
    /// each column asks its own, and a roof over half of them covers that
    /// half.
    #[test]
    fn regions_in_one_column_share_a_ray() {
        let mut standing = [None; REGIONS];
        for (r, c) in standing.iter_mut().enumerate().skip(1) {
            *c = Some(Vec2::new((r % 3) as f32 * 0.1, 0.0));
        }
        let mut asked = 0;
        let open = look_up(&standing, |_| {
            asked += 1;
            true
        });
        assert_eq!(asked, 1);
        assert!(open[1..].iter().all(|o| *o) && !open[0]);
        let mut lying = [None; REGIONS];
        for (r, c) in lying.iter_mut().enumerate().skip(1) {
            *c = Some(Vec2::new(r as f32 * 0.07, 0.0));
        }
        let mut asked = 0;
        let open = look_up(&lying, |xy| {
            asked += 1;
            xy.x > 0.9
        });
        assert!(asked > 2 && asked < 10, "{asked}");
        assert!(open[25] && !open[1]);
    }

    /// The case that motivated the regions: three minutes standing in the
    /// snow, then bent over for a second. The back (-X) faces up only that
    /// second and takes almost nothing; the top (+Z) is still white.
    #[test]
    fn bending_over_a_moment_leaves_the_back_clean() {
        let mut sides = [0.0f32; SIDES];
        let frame = |sides: &mut [f32; SIDES], axes: Mat3, dt: f32| {
            for (k, axis) in AXES.iter().enumerate() {
                sides[k] = step(sides[k], dt, (axes * *axis).z, 1.0, 0.0, true);
            }
        };
        for _ in 0..180 {
            frame(&mut sides, Mat3::IDENTITY, 1.0);
        }
        assert!(sides[4] > 0.9 && sides[1] == 0.0, "{sides:?}");
        // bent forward 90°: the back faces the sky, the top looks ahead
        let bent = Mat3::from_rotation_y(90f32.to_radians());
        assert!((bent * Vec3::NEG_X).z > 0.99);
        for _ in 0..60 {
            frame(&mut sides, bent, 1.0 / 60.0);
        }
        assert!(sides[1] < 0.02, "the back: {}", sides[1]);
        // the top, now vertical, slides slowly: most of it is still there
        assert!(sides[4] > 0.8, "the top: {}", sides[4]);
    }
}
