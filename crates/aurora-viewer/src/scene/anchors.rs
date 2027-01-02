// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/character/avatar_lad.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   newview/llcontrolavatar.cpp, newview/llcontrolavatar.h,
//   newview/llskinningutil.cpp, newview/llskinningutil.h,
//   newview/llviewerjointattachment.cpp, newview/llviewerjointattachment.h,
//   newview/llviewerobject.cpp, newview/llviewerobject.h, llmath/m3math.cpp
//     Copyright (C) 2010-2017, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! What avatars wear, placed by the GPU.
//!
//! What an avatar wears follows it: a prim follows its animated attachment
//! point (LLViewerJointAttachment under its joint), a rigged mesh the
//! skeleton that deforms it. Every one of them moved at each frame, so the
//! sync placed them all again (most of the objects it visited in a busy
//! place) and sent their draw records again when their matrix changed.
//! Yet a worn prim does not move relative to its attachment point, nor a
//! rigged mesh relative to its skeleton.
//!
//! Each palette therefore ends with **anchors** (`anim::ANCHOR_BASE`),
//! rigid world matrices written at each frame: the first places the
//! skeleton itself (skeleton space to world, `skeleton_model`), the others
//! the attachment points of the body as posed in this frame.
//!
//! - The record of a **worn prim** holds its placement relative to the
//!   anchor of its point (`flags::ANCHORED`), which the vertex shaders
//!   compose; the culling composes its bounding sphere the same way
//!   (`CullObject::anchor`).
//! - The record of a **rigged mesh** (worn mesh, bento, animesh worn or on
//!   the ground) reads the anchor of its skeleton instead of holding the
//!   skeleton's matrix; the culling computes its sphere at each frame from
//!   the joint boxes of its geometry as the palette poses them
//!   (`object_flags::POSED`, [`JointBoxes`]), as the sync did.
//!
//! The sync writes the few anchors in use and no longer visits what hangs
//! from them (`SyncState::anchored`): such an object is placed again only
//! when it changes itself, or an object between it and its point, and when
//! the detail level check comes round.
//!
//! An object that moves by itself (a spin, llTargetOmega, or a velocity the
//! simulator reported: `motion.rs` extrapolates it) has an anchor of its
//! own, a **mover**: one matrix in a palette slot of movers (256 each,
//! never a skeleton's), written at each frame with the object's place.
//! The object and what is linked below it are placed relative to it, as
//! a worn prim is to its point: on Agni a busy region had 380 to 450 of
//! them and their prims placed again and their records sent at each
//! frame. The sync still visits what moves by itself below them (a child
//! that spins too has its own mover, a flexible prim, a seated avatar).
//! `AURORA_MOVING_ANCHORS=0` leaves them to the sync, `alt` alternates.
//!
//! Left to the sync as before: HUD attachments, flexible prims, and what
//! only moves for a while (the fading correction of a report, a seat being
//! damped) with what is linked below it.
//!
//! The CPU still wants to know where these objects are (blended faces to
//! sort, hover, lights, impostors): their centre is recomputed from the
//! anchors when their own placement or their anchor changed (the
//! anchors of an impostor that keeps its pose, impostors.rs, do not change
//! while it stands); a rigged mesh's follows its
//! skeleton from where its last visit found it, and the lists the CPU still
//! builds test it with the extent of its skeleton, as LL does. Exact
//! transforms are computed on demand, as for any object
//! (`Scene::object_transform`).
//!
//! `AURORA_CPU_ATTACH=1` leaves all of them to the sync (comparison).

use super::anim::{ANCHOR_BASE, ANCHORS, PALETTE_JOINTS};
use super::animesh::JointBounds;
use super::avatar::{AttachPoint, AvatarLibrary};
use super::draw_limits::Fixup;
use super::meshes::MeshStreamer;
use super::sync_sets::{IndexSet, MAX_DEPTH};
use super::{GeomKey, Scene, hover};
use crate::fast_hash::FastMap;
use crate::world::World;
use crate::world::objects::Object;
use aurora_render::Renderer;
use aurora_render::arena::RangeAllocator;
use aurora_render::gpu_cull::JointBox;
use glam::{Mat4, Quat, Vec3};
use std::collections::HashMap;
use std::time::Instant;
use uuid::Uuid;

/// The anchor an object is placed from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnchorRef {
    /// Owner of the palette (object index): the wearer, or the root of an
    /// animated object; for a mover, the object that moves.
    pub wearer: u32,
    /// Anchor of the palette: 0 the skeleton's, else an attachment point;
    /// [`MOVER`] the mover's own.
    pub slot: u8,
    /// Index of the anchor matrix in the palettes buffer.
    pub matrix: u32,
}

/// `AnchorRef::slot` of an object placed from a mover (an object that
/// moves by itself, or the object itself).
pub const MOVER: u8 = u8::MAX;

/// Movers per palette slot of movers: the matrices before the live morph
/// weights, which `update_anchors` writes into every slot it knows.
const MOVERS_PER_SLOT: usize = super::live_morphs::WEIGHTS;

/// Frames a freed mover matrix waits before another mover takes it: what
/// was placed from it is placed again by the sync in the meantime.
const MOVER_QUARANTINE: u64 = 4;

/// `AURORA_MOVING_ANCHORS`: `0` leaves what moves by itself to the sync,
/// `alt` alternates.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MoverMode {
    On,
    Off,
    Alternate,
}

fn mover_mode() -> MoverMode {
    static MODE: std::sync::OnceLock<MoverMode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("AURORA_MOVING_ANCHORS").as_deref() {
        Ok("0") => MoverMode::Off,
        Ok("alt") => MoverMode::Alternate,
        _ => MoverMode::On,
    })
}

/// The old way this second, with `alt`.
static MOVERS_OLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `AURORA_MOVING_ANCHORS=alt`: the way of second `n` (true: the sync
/// places what moves by itself, one second in three). None without `alt`.
pub fn alternate_movers(n: u64) -> Option<bool> {
    (mover_mode() == MoverMode::Alternate).then(|| {
        let old = n.is_multiple_of(3);
        MOVERS_OLD.store(old, std::sync::atomic::Ordering::Relaxed);
        old
    })
}

/// What moves by itself is placed from movers in this frame.
pub fn movers_now() -> bool {
    enabled()
        && match mover_mode() {
            MoverMode::On => true,
            MoverMode::Off => false,
            MoverMode::Alternate => !MOVERS_OLD.load(std::sync::atomic::Ordering::Relaxed),
        }
}

/// An object that can be a mover: it follows a motion the simulator
/// reported (not only a correction fading or a seat damped, which end in a
/// moment).
pub fn can_move_itself(o: &Object) -> bool {
    o.extrapolates() && !o.is_avatar()
}

/// A rigged mesh the GPU poses for culling (`object_flags::POSED`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Posed {
    /// Joint boxes of its geometry (first, count) and first skin binding
    /// of its mesh; no box: `rest` stands for its bounds.
    pub boxes: u32,
    pub count: u32,
    pub binds: u32,
    /// Sphere of its skeleton, in the space of the skeleton's anchor.
    pub rest: [f32; 4],
}

/// Skeleton space to world for the skeleton of object `owner_idx` placed at
/// (`pos`, `rot`): the matrix rigged meshes are drawn with, and the first
/// anchor of the owner's palette. `scale`: HUD zoom of a rigged HUD.
pub fn skeleton_model(world: &World, meshes: &MeshStreamer, owner_idx: usize, pos: Vec3, mut rot: Quat, scale: f32) -> Mat4 {
    let (mut pos, mut scale) = (pos, scale);
    // an animesh pulled back toward its object or shrunk (draw_limits.rs)
    if let Some(root) = world.objects.get(owner_idx)
        && !root.is_avatar()
        && let Some(fixup) = world.animesh_fixups.get(&root.full_id)
    {
        pos += fixup.offset;
        scale *= fixup.scale;
    }
    // LLControlAvatar::matchVolumeTransform: ground animesh also follow
    // their root mesh's unscaled bind rotation, inverted (#2329).
    if let Some(root) = world.objects.get(owner_idx)
        && !root.is_avatar()
        && Scene::wearer_avatar(world, owner_idx).is_none()
        && let Some(skin) = root.visual_volume().sculpt.and_then(|s| meshes.skin(&s.texture))
    {
        if let Some(bind_rot) = unscaled_bind_rotation(skin.bind_shape) {
            rot = (rot * bind_rot).normalize();
        }
        // LLViewerObject::getRenderPosition: a ground control avatar's
        // pelvis fixup is world vertical. Worn animesh follows its point.
        pos.z += world.avatar_shape_dz.get(&root.full_id).copied().unwrap_or(0.0);
    }
    skeleton_at(&world.avatar_lib, pos, rot, scale)
}

/// Port of LLSkinningUtil::getUnscaledQuaternion (indra/newview/llskinningutil.cpp,
/// originally LGPL 2.1): the bind shape's 3x3 with each axis normalised, then
/// inverted (left as it is when singular, like LLMatrix3::invert), as a
/// rotation. glam's columns are LL's rows: the same matrix, not transposed.
pub fn unscaled_bind_rotation(bind_shape: Mat4) -> Option<Quat> {
    let m = glam::Mat3::from_mat4(bind_shape);
    let unit = |axis: Vec3| {
        let len = axis.length();
        if len > 0.0 { axis / len } else { axis }
    };
    let m = glam::Mat3::from_cols(unit(m.x_axis), unit(m.y_axis), unit(m.z_axis));
    let m = if m.determinant().abs() > 0.000_001 { m.inverse() } else { m };
    let q = legacy_quaternion(&m).normalize();
    q.is_finite().then_some(q)
}

/// Port of LLMatrix3::quaternion (indra/llmath/m3math.cpp, originally LGPL
/// 2.1), `m[i][j]` being glam's column `i`, row `j` (LL's row `i`). For a
/// rotation it gives what `Quat::from_mat3` does; for a mirrored matrix
/// (negative determinant) the two pick different branches, and only LL's
/// keeps a ground animesh with a mirrored bind shape upright and facing
/// forward, as the Legacy Viewer shows it.
fn legacy_quaternion(m: &glam::Mat3) -> Quat {
    let a = |i: usize, j: usize| m.col(i)[j];
    let trace = a(0, 0) + a(1, 1) + a(2, 2);
    if trace > 0.0 {
        let s = (trace + 1.0).sqrt();
        let w = s / 2.0;
        let s = 0.5 / s;
        return Quat::from_xyzw((a(1, 2) - a(2, 1)) * s, (a(2, 0) - a(0, 2)) * s, (a(0, 1) - a(1, 0)) * s, w);
    }
    // the diagonal is negative: start from its largest element
    let mut i = 0;
    if a(1, 1) > a(0, 0) {
        i = 1;
    }
    if a(2, 2) > a(i, i) {
        i = 2;
    }
    let j = [1, 2, 0][i];
    let k = [1, 2, 0][j];
    let mut s = ((a(i, i) - (a(j, j) + a(k, k))) + 1.0).sqrt();
    let mut q = [0.0f32; 4];
    q[i] = s * 0.5;
    if s != 0.0 {
        s = 0.5 / s;
    }
    q[3] = (a(j, k) - a(k, j)) * s;
    q[j] = (a(i, j) + a(j, i)) * s;
    q[k] = (a(i, k) + a(k, i)) * s;
    Quat::from_xyzw(q[0], q[1], q[2], q[3])
}

/// Skeleton space (feet at z = 0) to world for a skeleton whose root, the
/// pelvis, is at (`pos`, `rot`).
fn skeleton_at(lib: &AvatarLibrary, pos: Vec3, rot: Quat, scale: f32) -> Mat4 {
    Mat4::from_scale_rotation_translation(Vec3::splat(scale), rot, pos) * Mat4::from_translation(-lib.pelvis)
}

/// Radius around its owner that holds a skeleton and what it deforms (LL
/// culls rigged attachments with their wearer's extents).
pub fn skeleton_extent(owner: &Object) -> f32 {
    if owner.is_avatar() {
        2.5
    } else {
        (owner.visual_scale().length() * 0.75).max(1.0)
    }
}

/// An attachment point in its wearer's space, as posed.
#[derive(Clone, Copy)]
pub struct AttachFrame {
    pub pos: Vec3,
    pub rot: Quat,
    pub hud: bool,
}

/// Where attachment point `point` of `wearer` is, relative to the avatar's
/// root: on its animated joint when the avatar is posed, at its rest place
/// otherwise; a HUD point in the HUD's own space (screen aspect applied).
pub fn attach_frame(world: &World, wearer: &Object, point: u8) -> AttachFrame {
    let ap = world.avatar_lib.attach_points.get(&point);
    point_frame(world, point, ap, || world.avatar_poses.get(&wearer.full_id).map(Vec::as_slice))
}

#[inline]
fn point_frame<'a>(world: &World, point: u8, ap: Option<&AttachPoint>, pose: impl FnOnce() -> Option<&'a [Mat4]>) -> AttachFrame {
    let hud = ap.is_some_and(|a| a.hud) || (31..=38).contains(&point);
    let (mut pos, mut rot) = ap.map(|a| (a.position, a.rotation)).unwrap_or((Vec3::ZERO, Quat::IDENTITY));
    if hud {
        pos.y *= world.hud_aspect;
        return AttachFrame { pos, rot, hud };
    }
    if let Some(a) = ap {
        let (position, rotation) = a.posed_frame(pose());
        pos = position - world.avatar_lib.pelvis;
        rot = rotation;
    }
    AttachFrame { pos, rot, hud }
}

/// Anchor of a palette that holds attachment point `point`: the skeleton's
/// for a point the library does not know (placed at the wearer's root, as
/// `attach_frame`); None for a HUD point or one past the palette's anchors.
pub fn anchor_slot(lib: &AvatarLibrary, point: u8) -> Option<u8> {
    match lib.attach_points.get(&point) {
        Some(ap) if ap.hud => None,
        Some(ap) => ap.anchor,
        None => (!(31..=38).contains(&point)).then_some(0),
    }
}

/// AURORA_ANCHOR_CENTRES=every: the centre of every anchored object is
/// recomputed at each frame, as before, instead of those whose anchor
/// changed (comparison).
fn every_centre() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_ANCHOR_CENTRES").is_ok_and(|v| v == "every"))
}

/// AURORA_CPU_ATTACH=1: the sync places everything, as before the anchors.
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("AURORA_CPU_ATTACH").is_none_or(|v| v == "0"))
}

/// The anchor object `o` hangs from and its transform relative to it, when
/// that transform is constant: `o` is an attachment or linked below one,
/// on a body point, and nothing from it up to the point moves by itself.
/// `matrix_of` gives the anchor matrix index of a wearer's anchor (None:
/// the wearer has no palette yet).
#[cfg(test)]
pub fn anchored(world: &World, o: &Object, matrix_of: impl Fn(&Object, u8) -> Option<u32>) -> Option<(AnchorRef, Vec3, Quat)> {
    anchored_or_moving(world, usize::MAX, o, matrix_of, |_, _| None)
}

/// [`anchored`], or the mover object `o` (index `idx`) hangs from: itself
/// or the nearest ancestor that moves by itself, when nothing between them
/// moves. `mover_of` gives a mover's matrix index (None: it has none yet,
/// or movers are off in this frame).
pub fn anchored_or_moving(
    world: &World,
    idx: usize,
    o: &Object,
    matrix_of: impl Fn(&Object, u8) -> Option<u32>,
    mover_of: impl Fn(usize, &Object) -> Option<u32>,
) -> Option<(AnchorRef, Vec3, Quat)> {
    let (owner, slot, pos, rot) = local_to_anchor(world, idx, o)?;
    let object = if owner == idx { o } else { world.objects.get(owner)? };
    let matrix = if slot == MOVER {
        mover_of(owner, object)?
    } else {
        matrix_of(object, slot)?
    };
    Some((
        AnchorRef {
            wearer: owner as u32,
            slot,
            matrix,
        },
        pos,
        rot,
    ))
}

fn local_to_anchor(world: &World, idx: usize, o: &Object) -> Option<(usize, u8, Vec3, Quat)> {
    if o.is_flexible() {
        return None;
    }
    // transform of `o` in the space of `cur`, composed as
    // `Scene::object_transform` does it
    let (mut pos, mut rot) = (Vec3::ZERO, Quat::IDENTITY);
    let (mut cur, mut cur_idx) = (o, idx);
    for _ in 0..MAX_DEPTH {
        if cur.is_avatar() {
            return None;
        }
        if cur.has_motion() {
            if !can_move_itself(cur) {
                return None;
            }
            return Some((cur_idx, MOVER, pos, rot));
        }
        let pidx = world.objects.parent_of(cur)?;
        let parent = world.objects.get(pidx)?;
        // an attachment root, at most 3.5 m from its point (draw_limits.rs)
        let local = if parent.is_avatar() {
            super::draw_limits::attachment_offset(cur.position)
        } else {
            cur.position
        };
        pos = local + cur.rotation * pos;
        rot = (cur.rotation * rot).normalize();
        if parent.is_avatar() {
            if cur.state == 0 {
                return None;
            }
            let slot = anchor_slot(&world.avatar_lib, cur.attachment_point())?;
            if slot == 0 {
                // the wearer's root, in the skeleton's space
                pos += world.avatar_lib.pelvis;
            }
            return Some((pidx, slot, pos, rot));
        }
        cur = parent;
        cur_idx = pidx;
    }
    None
}

/// The placement of a rigid prim for the edit tools. The GPU subtracts the
/// eye from the anchor before applying the prim's local offset (eye_model).
/// Keep that offset through projection, even for a millimetre move at 3 km.
pub(crate) fn edit_transform(world: &World, idx: usize, now: Instant) -> Option<(glam::DVec3, Quat, bool)> {
    let o = world.objects.get(idx)?;
    if enabled()
        && o.volume.sculpt.is_none()
        && let Some((owner, slot, pos, rot)) = local_to_anchor(world, idx, o)
        && slot != MOVER
        && let Some(&point) = slot.checked_sub(1).and_then(|i| world.avatar_lib.anchor_points.get(i as usize))
    {
        let parent = world.objects.get(owner)?;
        let (p, r, _) = Scene::object_transform(world, owner, now, 0)?;
        let frame = attach_frame(world, parent, point);
        let anchor = p + r * frame.pos;
        let basis = r * frame.rot;
        return Some((anchor.as_dvec3() + (basis * pos).as_dvec3(), basis * rot, false));
    }
    Scene::object_transform(world, idx, now, 0).map(|(p, r, hud)| (p.as_dvec3(), r, hud))
}

/// An object that moves by itself and the matrix it is written into.
struct Mover {
    id: Uuid,
    matrix: u32,
    /// What it was last written with.
    written: Option<[[f32; 4]; 4]>,
    /// Its matrix changed this frame: what hangs from it moved.
    changed: bool,
    /// An object was placed from it since the last frame: every centre is
    /// brought up to date.
    refresh: bool,
}

/// The owner of a palette (a wearer, the root of an animated object) with
/// anchors in use.
struct Wearer {
    id: Uuid,
    /// Anchors in use (bit per slot): written at each frame.
    used: u64,
    /// Anchors the anchored objects met this frame referred to.
    seen: u64,
    /// Anchors asked for this frame by an object the sync visits anyway
    /// (an avatar's own body).
    kept: u64,
    /// First anchor matrix of its palette this frame; None while the
    /// wearer cannot be placed (gone, no palette, parent unknown): its
    /// anchors and what hangs from them stay where they were.
    base: Option<u32>,
    /// Where it is and the extent of its skeleton (`skeleton_extent`).
    at: Vec3,
    extent: f32,
    /// Anchors whose objects need fresh centres (bit per slot).
    changed: u64,
    /// Where its anchors were last written from: place, rotation, first
    /// anchor matrix, anchors in use and an animesh's fixups
    /// (draw_limits.rs). A wearer that kept its pose and its place (an
    /// impostor standing, impostors.rs) has the same anchors.
    written: Option<(Vec3, Quat, usize, u64, Fixup)>,
}

impl Wearer {
    /// The first frame with a valid palette (including after a missing
    /// parent) or a different palette cannot use comparisons against its
    /// old contents. Rigged CPU bounds also depend on `at` and `extent`
    /// even if an animesh's fixup kept its skeleton matrix unchanged.
    fn locate(&mut self, previous: Option<u32>, base: u32, at: Vec3, extent: f32, every_centre: bool) {
        self.base = Some(base);
        self.changed = if every_centre || previous != self.base || self.at != at || self.extent != extent {
            u64::MAX
        } else {
            0
        };
        self.at = at;
        self.extent = extent;
    }
}

/// The wearer of a run of anchored objects, in `update_anchors`.
#[derive(Clone, Copy)]
struct Run {
    wearer: u32,
    base: Option<u32>,
    at: Vec3,
    extent: f32,
    seen: u64,
    changed: u64,
}

/// A re-placed object needs a fresh centre even if its anchor is unchanged.
fn keep_centre(changed: u64, placed: &[bool], idx: usize, slot: u8) -> bool {
    changed & (1 << slot) == 0 && placed.get(idx) == Some(&false)
}

/// Joint boxes of the rigged geometries on the GPU (`CullTables::boxes`):
/// one range per geometry, given when a posed object first needs it and
/// taken back with the geometry.
#[derive(Default)]
pub struct JointBoxes {
    ranges: HashMap<GeomKey, (u32, u32)>,
    free: Option<RangeAllocator>,
}

impl JointBoxes {
    /// The range of a geometry's joint boxes in the GPU table (first,
    /// count), written through `set` when it is new; None when the
    /// geometry has no box.
    pub fn range(&mut self, key: GeomKey, bounds: &[JointBounds], mut set: impl FnMut(usize, JointBox)) -> Option<(u32, u32)> {
        if bounds.is_empty() {
            return None;
        }
        if let Some(&range) = self.ranges.get(&key) {
            return Some(range);
        }
        let len = bounds.len() as u32;
        let free = self.free.get_or_insert_with(|| RangeAllocator::new(0));
        let base = match free.alloc(len) {
            Some(base) => base,
            None => {
                free.grow(free.capacity() + len);
                // (the new room, with what was free before it: always fits)
                free.alloc(len).unwrap_or(free.capacity() - len)
            }
        };
        for (i, b) in bounds.iter().enumerate() {
            set(
                base as usize + i,
                JointBox {
                    min: b.min.to_array(),
                    joint: b.joint as u32,
                    max: b.max.to_array(),
                    _pad: 0,
                },
            );
        }
        self.ranges.insert(key, (base, len));
        Some((base, len))
    }

    /// The geometry is freed, or replaced (its objects are given the new
    /// range by their next visit; until then the culling reads boxes that
    /// may be another geometry's, or falls back on the skeleton's sphere).
    pub fn release(&mut self, key: &GeomKey) {
        if let Some((base, len)) = self.ranges.remove(key)
            && let Some(free) = &mut self.free
        {
            free.free(base, len);
        }
    }
}

/// The anchors in use and the objects placed from them.
#[derive(Default)]
pub struct Anchors {
    /// Local object indices. The scan visits each wearer once per run
    /// of attachments, in the order of `members`.
    wearers: FastMap<u32, Wearer>,
    /// What moves by itself, by object index.
    movers: HashMap<u32, Mover>,
    /// Mover matrices no mover holds.
    free_movers: Vec<u32>,
    /// Mover matrices freed, with the frame they were: taken again only
    /// once what was placed from them was placed again.
    freed_movers: std::collections::VecDeque<(u64, u32)>,
    /// Frames counted for `freed_movers`.
    frame: u64,
    /// Anchored objects (validated at each frame, removed lazily).
    members: IndexSet,
    /// The anchor of each object's draw records, indexed like the object
    /// slab. A crowd's unchanged attachments need only this compact table
    /// when checking which centres still follow their anchor.
    refs: Vec<Option<AnchorRef>>,
    /// Objects the sync placed this frame, by object index. A detail
    /// check can give a rigged mesh a new local centre even when its
    /// record stays the same. The rest of the outfit keeps its own.
    placed_centres: Vec<bool>,
    /// AURORA_SYNC_CHECK: centres left as they were, and those of them not
    /// where their anchor puts them (must stay 0).
    pub kept_centres: (u64, u64),
    /// AURORA_SYNC_CHECK: anchors left as they were, and those of them not
    /// what the wearer's pose and place give (must stay 0).
    pub kept_anchors: (u64, u64),
    /// AURORA_SYNC_CHECK: objects placed from a mover, and those of them
    /// the GPU puts elsewhere than the sync would (must stay 0).
    pub mover_placed: (u64, u64),
}

impl Anchors {
    pub fn clear(&mut self) {
        *self = Anchors::default();
    }

    /// The placement of the records last bound to object `idx`. A mover
    /// that just stopped still has those records until the next sync,
    /// even after the centre scan takes the object out of `members`.
    pub(super) fn of(&self, idx: usize) -> Option<AnchorRef> {
        self.refs.get(idx).copied().flatten()
    }

    /// Tests without a sync: object `idx` is placed from `anchor`.
    #[cfg(test)]
    pub(super) fn bind(&mut self, idx: usize, anchor: AnchorRef) {
        if self.refs.len() <= idx {
            self.refs.resize(idx + 1, None);
        }
        self.refs[idx] = Some(anchor);
    }

    /// The geometry is unavailable. Leave removal from `members` to the
    /// centre scan to preserve its swap order for detail level checks.
    pub(super) fn unbound(&mut self, idx: usize) {
        if let Some(slot) = self.refs.get_mut(idx) {
            *slot = None;
        }
    }

    /// Object `idx` was placed: from `anchor`, or by the sync.
    pub fn placed(&mut self, world: &World, idx: usize, anchor: Option<AnchorRef>) {
        let Some(a) = anchor else {
            self.forget(idx);
            return;
        };
        // The records were placed even if the wearer or mover went away.
        if self.refs.len() <= idx {
            self.refs.resize(idx + 1, None);
        }
        self.refs[idx] = Some(a);
        if a.slot == MOVER {
            if let Some(m) = self.movers.get_mut(&a.wearer) {
                self.members.insert(idx);
                m.refresh = true;
            }
            return;
        }
        let Some(wearer) = world.objects.get(a.wearer as usize) else {
            return;
        };
        self.members.insert(idx);
        if self.placed_centres.len() <= idx {
            self.placed_centres.resize(idx + 1, false);
        }
        self.placed_centres[idx] = true;
        let w = self.wearer(a.wearer, wearer.full_id);
        w.used |= 1 << a.slot;
        // Still check the anchors themselves, including any newly used
        // point or change of a control skeleton's bind shape.
        w.written = None;
    }

    /// The entry of palette owner `idx`, new when another object took the
    /// slot of one that left.
    fn wearer(&mut self, idx: u32, id: Uuid) -> &mut Wearer {
        let new = || Wearer {
            id,
            used: 0,
            seen: 0,
            kept: 0,
            base: None,
            at: Vec3::ZERO,
            extent: 0.0,
            changed: 0,
            written: None,
        };
        let w = self.wearers.entry(idx).or_insert_with(new);
        if w.id != id {
            *w = new();
        }
        w
    }

    /// Anchor `slot` of palette owner `idx` is used in this frame by an
    /// object the sync visits at each frame: written with the others.
    pub fn keep(&mut self, idx: u32, id: Uuid, slot: u8) {
        let w = self.wearer(idx, id);
        w.used |= 1 << slot;
        w.kept |= 1 << slot;
    }

    /// The object left its slot.
    pub fn forget(&mut self, idx: usize) {
        self.unbound(idx);
        self.members.remove(idx);
    }

    /// The objects placed from an anchor (as the last frame left them).
    pub fn members(&self) -> &[usize] {
        self.members.as_slice()
    }

    /// The matrix index of the mover of object `idx` (`id`), when it has
    /// one and movers are on in this frame.
    pub fn mover_matrix(&self, idx: usize, id: Uuid) -> Option<u32> {
        let m = self.movers.get(&(idx as u32)).filter(|m| m.id == id && m.written.is_some())?;
        movers_now().then_some(m.matrix)
    }

    /// A free mover matrix; `new_slot` gives a palette slot of movers when
    /// none is left.
    fn take_mover_matrix(&mut self, new_slot: impl FnOnce() -> u32) -> u32 {
        while let Some(&(frame, m)) = self.freed_movers.front()
            && frame + MOVER_QUARANTINE <= self.frame
        {
            self.freed_movers.pop_front();
            self.free_movers.push(m);
        }
        if let Some(m) = self.free_movers.pop() {
            return m;
        }
        let base = new_slot() as usize * PALETTE_JOINTS;
        // (taken from the first one on)
        self.free_movers.extend((base + 1..base + MOVERS_PER_SLOT).rev().map(|m| m as u32));
        base as u32
    }
}

/// The slots of movers still to seed once those within `palettes` matrices
/// were: a slot made in this frame is sized by the next `update_poses`.
/// Forgotten, it kept what the GPU's buffer held there (after a relog, the
/// snow of the avatar that had it before). Skeletons are sized immediately.
fn keep_unseeded(fresh: &mut Vec<usize>, palettes: usize) {
    fresh.retain(|&slot| (slot + 1) * PALETTE_JOINTS > palettes);
}

impl Scene {
    /// Anchor matrix index of anchor `slot` of `wearer`, once its palette
    /// exists on the CPU side.
    pub(super) fn anchor_matrix(palette_slots: &FastMap<Uuid, u32>, palettes: usize, wearer: &Object, slot: u8) -> Option<u32> {
        let base = *palette_slots.get(&wearer.full_id)? as usize * PALETTE_JOINTS;
        (base + PALETTE_JOINTS <= palettes && (slot as usize) < ANCHORS).then_some((base + ANCHOR_BASE + slot as usize) as u32)
    }

    /// The movers of this frame: one for each object of the sync's moving
    /// set that can be one, its matrix written with the object's place in
    /// this frame (into `moved`, neighbours in one range); those that
    /// stopped, left or went on a HUD are freed, and what hangs from them
    /// is placed by the sync again (`update_anchors`).
    fn update_movers(&mut self, world: &World, now: Instant, moved: &mut Vec<std::ops::Range<usize>>) {
        self.anchors.frame += 1;
        let on = enabled() && mover_mode() != MoverMode::Off;
        let not_hud = |gpu: &[super::ObjGpu], idx: usize| gpu.get(idx).is_some_and(|g| !g.hud);
        if on {
            for &idx in self.sets.own_moving.as_slice() {
                if self.anchors.movers.contains_key(&(idx as u32)) || !not_hud(&self.gpu, idx) {
                    continue;
                }
                let Some(o) = world.objects.get(idx).filter(|o| can_move_itself(o)) else {
                    continue;
                };
                let (count, free, fresh) = (&mut self.palette_count, &mut self.palette_free, &mut self.palette_fresh);
                let palettes = &mut self.palettes;
                let matrix = self.anchors.take_mover_matrix(|| {
                    let slot = free.pop().unwrap_or_else(|| {
                        *count += 1;
                        *count - 1
                    });
                    // (an avatar's before, perhaps: its snow, or enhanced
                    // water's wet look, would lie on what moves for good, as
                    // only the skeletons' entries are written each frame;
                    // the snow's header and the water's entry cleared, no
                    // mark)
                    for entry in [super::anim::AVATAR_SNOW, super::anim::AVATAR_WATER, super::anim::AVATAR_SOFT_TISSUE] {
                        if let Some(m) = palettes.get_mut(slot as usize * PALETTE_JOINTS + entry) {
                            *m = [[0.0; 4]; 4];
                        }
                    }
                    fresh.push(slot as usize);
                    slot
                });
                self.anchors.movers.insert(
                    idx as u32,
                    Mover {
                        id: o.full_id,
                        matrix,
                        written: None,
                        changed: false,
                        refresh: true,
                    },
                );
            }
        }
        let frame = self.anchors.frame;
        let Anchors { movers, freed_movers, .. } = &mut self.anchors;
        let mut written = Vec::new();
        movers.retain(|&idx, m| {
            m.changed = false;
            let idx = idx as usize;
            let keep = on && not_hud(&self.gpu, idx) && world.objects.get(idx).is_some_and(|o| o.full_id == m.id && can_move_itself(o));
            if !keep {
                freed_movers.push_back((frame, m.matrix));
                return false;
            }
            let Some((p, r, _)) = self
                .xf_cache
                .get(idx)
                .or_else(|| Self::object_transform_in(world, idx, now, 0, Some(&self.xf_cache)))
            else {
                return true;
            };
            let mat = Mat4::from_rotation_translation(r, p).to_cols_array_2d();
            // (a slot of movers made in this frame is sized by the next
            // `update_poses`: written then)
            if m.written != Some(mat)
                && let Some(slot) = self.palettes.get_mut(m.matrix as usize)
            {
                *slot = mat;
                m.written = Some(mat);
                m.changed = true;
                written.push(m.matrix as usize);
            }
            true
        });
        written.sort_unstable();
        for m in written {
            match moved.last_mut() {
                Some(r) if r.end == m => r.end += 1,
                _ => moved.push(m..m + 1),
            }
        }
    }

    fn retired_headers(palettes: &[[[f32; 4]; 4]], slot: u32) -> [Option<usize>; 2] {
        [super::anim::AVATAR_SNOW, super::anim::AVATAR_WATER].map(|entry| {
            let index = slot as usize * PALETTE_JOINTS + entry;
            (palettes.get(index)?[3][3] == aurora_render::AVATAR_SNOW_MARK).then_some(index)
        })
    }

    /// The palette owner can leave before the last draw of its faces.
    /// Keep their weather through a derez and the budgeted removals in
    /// collect_garbage. Recheck the free list when those draws are gone.
    fn take_retired_headers(&mut self, slot_for: impl Fn(u32) -> Option<usize>) -> Vec<usize> {
        if !self.palette_retired || !self.removals.is_empty() {
            return Vec::new();
        }
        self.palette_retired = false;
        let mut headers: Vec<_> = self
            .palette_free
            .iter()
            .flat_map(|&slot| Self::retired_headers(&self.palettes, slot))
            .flatten()
            .collect();
        if headers.is_empty() {
            return headers;
        }
        // A skeleton can also disappear without a derez. The old records
        // can still draw during a fade or while an object waits for its
        // sync budget. Check only on retiring an actual weather marker.
        let mut live = vec![false; self.palette_count as usize];
        let current = self.gpu.iter().flat_map(|object| object.faces.iter().map(|face| face.record));
        for record in current.chain(self.lod_fade.old_records()) {
            if let Some(slot) = slot_for(record).and_then(|slot| live.get_mut(slot)) {
                *slot = true;
            }
        }
        headers.retain(|&index| live.get(index / PALETTE_JOINTS) == Some(&false));
        for &index in &headers {
            self.palettes[index] = [[0.0; 4]; 4];
        }
        headers
    }

    /// A departed skeleton can keep the whole scene on the wet path
    /// indefinitely. Clear marked headers only, on both CPU and GPU.
    pub(super) fn retire_weather(&mut self, renderer: &Renderer) -> Vec<usize> {
        use aurora_render::flags;
        self.take_retired_headers(|id| {
            let [flags, matrix, ..] = renderer.records.get(id)?.flags;
            (flags & (flags::SKINNED | flags::ANCHORED) != 0).then_some(matrix as usize / PALETTE_JOINTS)
        })
    }

    /// After the sync placed this frame's objects (`now`: the time it
    /// placed them at): write the anchors in use, upload them with the
    /// palettes posed in this frame, and bring the centre of every anchored
    /// object up to date for what the CPU does with it (hover index too).
    pub(super) fn update_anchors(&mut self, renderer: &mut Renderer, world: &mut World, now: Instant, verify: bool) {
        let lib = self.avatar_lib.clone();
        let mut posed = std::mem::take(&mut self.posed_slots);
        posed.sort_unstable();
        // anchors of the wearers not posed in this frame
        let mut moved: Vec<std::ops::Range<usize>> = Vec::new();
        self.update_movers(world, now, &mut moved);
        moved.extend(self.retire_weather(renderer).into_iter().map(|i| i..i + 1));
        let (kept_anchors, wrong_anchors) = {
            let k = &mut self.anchors.kept_anchors;
            (&mut k.0, &mut k.1)
        };
        // (the seconds of AURORA_IMPOSTOR_POSES=every or alt that pose every
        // impostor are the old way here too)
        let every_centre = every_centre() || super::impostors::pose_every_frame();
        // The point definitions are shared by all wearers. In the absence
        // of a pose, so is the point's local frame. Both caches last only
        // for this pass, including when checking a kept pose.
        let mut points = [None; ANCHORS];
        let mut rest = [None; ANCHORS];
        for (&widx, w) in &mut self.anchors.wearers {
            w.seen = 0;
            let previous = w.base.take();
            let Some(wearer) = world.objects.get(widx as usize).filter(|o| o.full_id == w.id) else {
                continue;
            };
            let Some(&slot) = self.palette_slots.get(&w.id) else {
                continue;
            };
            let base = slot as usize * PALETTE_JOINTS + ANCHOR_BASE;
            let Some(block) = self.palettes.get_mut(base..base + ANCHORS) else {
                continue;
            };
            let xf = self
                .xf_cache
                .get(widx as usize)
                .or_else(|| Self::object_transform_in(world, widx as usize, now, 0, Some(&self.xf_cache)));
            let Some((pp, pr, _)) = xf else {
                continue;
            };
            w.locate(previous, base as u32, pp, skeleton_extent(wearer), every_centre);
            let fixup = world.animesh_fixups.get(&w.id).copied().unwrap_or_default();
            let written = Some((pp, pr, base, w.used, fixup));
            // not posed in this frame and not moved: its anchors are those
            // already written (computed anyway to check them)
            let kept = w.changed == 0 && w.written == written && posed.binary_search(&(slot as usize)).is_err();
            if kept && !verify {
                continue;
            }
            w.written = written;
            let (mut lo, mut hi) = (ANCHORS, 0);
            let mut bits = w.used;
            let mut pose = None;
            while bits != 0 {
                let s = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let Some(m) = block.get_mut(s) else {
                    continue;
                };
                let anchor = match s.checked_sub(1).and_then(|i| lib.anchor_points.get(i)) {
                    Some(&point) => {
                        let ap = *points[s].get_or_insert_with(|| world.avatar_lib.attach_points.get(&point));
                        let pose = *pose.get_or_insert_with(|| world.avatar_poses.get(&wearer.full_id).map(Vec::as_slice));
                        let f = if pose.is_none() {
                            *rest[s].get_or_insert_with(|| point_frame(world, point, ap, || None))
                        } else {
                            point_frame(world, point, ap, || pose)
                        };
                        Mat4::from_rotation_translation(pr * f.rot, pp + pr * f.pos)
                    }
                    None => skeleton_model(world, &self.meshes, widx as usize, pp, pr, 1.0),
                }
                .to_cols_array_2d();
                if kept {
                    *kept_anchors += 1;
                    if *m != anchor {
                        *wrong_anchors += 1;
                    }
                    continue;
                }
                if *m != anchor {
                    *m = anchor;
                    lo = lo.min(s);
                    hi = hi.max(s + 1);
                    w.changed |= 1 << s;
                }
            }
            if lo < hi && posed.binary_search(&(slot as usize)).is_err() {
                moved.push(base + lo..base + hi);
            }
        }
        if !self.live_morphs.uploaded {
            moved.push(0..self.live_morphs.matrices.len());
            self.live_morphs.uploaded = true;
        }
        let mut driven = Vec::new();
        for (id, slot) in &self.palette_slots {
            let index = *slot as usize * PALETTE_JOINTS + super::live_morphs::WEIGHTS;
            self.physics_driven(id, &mut driven);
            if let Some(motions) = self.motions.get(id) {
                driven.extend_from_slice(motions.live_morphs());
            }
            let mut weights = self.live_morphs.weights(id, now, &driven);
            // (a moment of a strobe's recording has the face it had)
            if let Some(kept) = self.replay.as_ref().and_then(|replay| replay.skeleton(id)) {
                for (weight, kept) in weights.iter_mut().zip(&kept.weights) {
                    *weight = *kept;
                }
            }
            let range = index..index + weights.len();
            if let Some(previous) = self.palettes.get_mut(range.clone())
                && *previous != weights
            {
                previous.copy_from_slice(&weights);
                moved.push(range);
            }
        }
        // enhanced water: the avatars wet where they were in the water,
        // their memory sent as it changes (avatar_wet.rs)
        let wet_settings = self.avatar_wet.settings;
        let wet_on = wet_settings.is_some_and(|s| s.enabled && s.wet_avatars);
        if wet_on || !self.avatar_wet.is_clear() {
            let settings = wet_settings.unwrap_or_default();
            // only the own avatar, when others are not to get wet
            let avatars: Vec<Uuid> = world
                .objects
                .avatars()
                .map(|(_, o)| o.full_id)
                .filter(|id| settings.wet_others || *id == world.agent_id)
                .collect();
            let (sea, ground) = (&self.lists.water_sea, &self.lists.water_ground);
            let mut wet = std::mem::take(&mut self.avatar_wet);
            wet.own = world.agent_id;
            let (clock, eye) = (wet.clock, wet.eye);
            let slots = &self.palette_slots;
            let uploads = wet.update(
                wet_on,
                clock,
                &self.palettes,
                PALETTE_JOINTS,
                |id| slots.get(id).copied(),
                &avatars,
                eye,
                sea.wind[3],
                |q| {
                    let [bed, level] = ground.sample(q)?;
                    let at = ground.sea_point(q, sea, level - bed);
                    Some((
                        aurora_render::water_effects::surface_level(q, clock, settings, sea, level, &at),
                        level,
                    ))
                },
            );
            self.avatar_wet = wet;
            for (block, cells) in uploads {
                renderer.set_avatar_wet(block, &cells);
            }
        }
        // the snow on each skeleton (Aurora Weather, none on animesh), sent
        // whenever it changes: written at the pose, it reached the GPU only
        // with a skeleton posed that frame, and one that was not kept
        // whatever its entry held. None: its header alone is cleared (no
        // mark, the rest is not read)
        for (id, slot) in &self.palette_slots {
            let index = *slot as usize * PALETTE_JOINTS + super::anim::AVATAR_SNOW;
            let block = self.avatar_snow.block(id);
            let entries: &[[[f32; 4]; 4]] = match &block {
                Some(b) => b,
                None => &[[[0.0; 4]; 4]],
            };
            let Some(old) = self.palettes.get_mut(index..index + entries.len()) else {
                continue;
            };
            for (k, (m, new)) in old.iter_mut().zip(entries).enumerate() {
                if m != new {
                    *m = *new;
                    match moved.last_mut() {
                        Some(last) if last.end == index + k => last.end += 1,
                        _ => moved.push(index + k..index + k + 1),
                    }
                }
            }
        }
        // enhanced water on each skeleton (a worn animesh its wearer's, none
        // on one standing free), its entry after the snow's, sent whenever it
        // changes as the snow's. (A worn animesh had none: a tail stayed dry
        // in the water, the human, 2026-11-29.)
        for (id, slot) in &self.palette_slots {
            let index = *slot as usize * PALETTE_JOINTS + super::anim::AVATAR_WATER;
            let wearer = super::animesh::wearer(&world.objects, id).unwrap_or(*id);
            let (line, block) = self.avatar_wet.entry(&wearer);
            let entry = super::avatar_wet::palette_entry(line, block);
            if let Some(m) = self.palettes.get_mut(index)
                && *m != entry
            {
                *m = entry;
                match moved.last_mut() {
                    Some(last) if last.end == index => last.end += 1,
                    _ => moved.push(index..index + 1),
                }
            }
        }
        // Soft-tissue GPU block after AVATAR_WATER (skip per-skeleton work when off, Tier 1, or unsimulated).
        let st_gpu_on = self.soft_tissue.tier == super::soft_tissue::SoftTissueTier::ModalRom && self.soft_tissue.active();
        for (id, slot) in &self.palette_slots {
            let index = *slot as usize * PALETTE_JOINTS + super::anim::AVATAR_SOFT_TISSUE;
            if !st_gpu_on || !self.soft_tissue_states.contains_key(id) {
                if let Some(m) = self.palettes.get_mut(index)
                    && m[3][3] == aurora_render::AVATAR_SNOW_MARK
                {
                    *m = [[0.0; 4]; 4];
                    match moved.last_mut() {
                        Some(last) if last.end == index => last.end += 1,
                        _ => moved.push(index..index + 1),
                    }
                }
                continue;
            }
            let block = self.soft_tissue_gpu_block(id);
            let entries: &[[[f32; 4]; 4]] = if block[0][3][3] == aurora_render::AVATAR_SNOW_MARK {
                &block
            } else {
                &[[[0.0; 4]; 4]]
            };
            for (k, entry) in entries.iter().enumerate() {
                if let Some(m) = self.palettes.get_mut(index + k)
                    && *m != *entry
                {
                    *m = *entry;
                    match moved.last_mut() {
                        Some(last) if last.end == index + k => last.end += 1,
                        _ => moved.push(index + k..index + k + 1),
                    }
                }
            }
        }
        renderer.set_palette_updates(&self.palettes, &posed, &self.palette_fresh, PALETTE_JOINTS, moved);
        renderer.set_rt_avatar_palettes(
            self.palette_slots.get(&world.agent_id).map(|s| *s * PALETTE_JOINTS as u32),
            self.palette_slots.values().copied(),
            self.live_morphs.parts.iter().flatten().count(),
        );
        keep_unseeded(&mut self.palette_fresh, self.palettes.len());
        posed.clear();
        self.posed_slots = posed;

        // (the prims of what an avatar wears are next to each other in the
        // set: its wearer is looked up once for the run)
        let Anchors {
            wearers,
            movers,
            members,
            refs,
            placed_centres,
            kept_centres,
            mover_placed,
            ..
        } = &mut self.anchors;
        let mut run: Option<Run> = None;
        let close = |run: Option<Run>, wearers: &mut FastMap<u32, Wearer>| {
            if let Some(run) = run
                && let Some(w) = wearers.get_mut(&run.wearer)
            {
                w.seen |= run.seen;
            }
        };
        let mut i = 0;
        while i < members.len() {
            let idx = members.as_slice()[i];
            let anchor = refs.get(idx).copied().flatten();
            if let Some(a) = anchor
                && a.slot == MOVER
            {
                let Some(m) = movers.get(&a.wearer).filter(|m| m.matrix == a.matrix) else {
                    // its mover stopped or left: the sync places it again
                    members.remove(idx);
                    self.sets.dirty.insert(idx);
                    continue;
                };
                i += 1;
                if verify {
                    // where the GPU puts its first face (mover × relative),
                    // against where the sync would (a rezzed rigged mesh,
                    // whose bind shape is undone in its model, is left out)
                    let skinned = |g: &super::ObjGpu| matches!(g.geom, Some(GeomKey::Mesh { id, .. }) if self.meshes.skin(&id).is_some());
                    if let Some(g) = self.gpu.get(idx).filter(|g| !skinned(g))
                        && let Some(record) = g.faces.first().and_then(|f| renderer.records.get(f.record))
                        && let Some(mat) = self.palettes.get(a.matrix as usize)
                        && let Some((p, r, _)) = Self::object_transform_in(world, idx, now, 0, Some(&self.xf_cache))
                    {
                        let gpu = Mat4::from_cols_array_2d(mat) * Mat4::from_cols_array_2d(&record.model);
                        let (_, gr, gp) = gpu.to_scale_rotation_translation();
                        mover_placed.0 += 1;
                        // (the angle from the quaternion between them, not
                        // `angle_between`: its acos is blind under 1e-3)
                        let turn = 2.0 * (gr * r.inverse()).xyz().length();
                        if gp.distance(p) > 1e-3 || turn > 1e-4 {
                            mover_placed.1 += 1;
                        }
                    }
                }
                if (m.refresh || m.changed || every_centre)
                    && let (Some(mat), Some(g)) = (self.palettes.get(a.matrix as usize), self.gpu.get_mut(idx))
                {
                    g.center = Mat4::from_cols_array_2d(mat).transform_point3(g.local_center);
                    self.pick.set(idx, hover::PickEntry::with_geometry(g));
                }
                continue;
            }
            if let Some(a) = anchor
                && run.is_none_or(|r| r.wearer != a.wearer)
            {
                close(run.take(), wearers);
                run = wearers.get(&a.wearer).map(|w| Run {
                    wearer: a.wearer,
                    base: w.base,
                    at: w.at,
                    extent: w.extent,
                    seen: 0,
                    changed: w.changed,
                });
            }
            let Some((a, run)) = anchor.zip(run.as_mut()) else {
                // released, or placed by the sync again
                members.remove(idx);
                continue;
            };
            i += 1;
            run.seen |= 1 << a.slot;
            let Some(base) = run.base else {
                continue;
            };
            if base + a.slot as u32 != a.matrix {
                // the wearer's palette changed place: the sync builds its
                // records again (a rigged mesh's hold the palette itself)
                if let Some(o) = world.objects.get_mut_untracked(idx) {
                    o.render.needs_records = true;
                    o.material_dirty = true;
                }
                self.sets.dirty.insert(idx);
                continue;
            }
            if keep_centre(run.changed, placed_centres, idx, a.slot) {
                // (its anchor did not move: its centre is still right)
                if verify && let (Some(m), Some(g)) = (self.palettes.get(a.matrix as usize), self.gpu.get(idx)) {
                    let centre = Mat4::from_cols_array_2d(m).transform_point3(g.local_center);
                    let wide = g.posed.map(|_| (run.at, run.extent));
                    kept_centres.0 += 1;
                    if centre.distance(g.center) > 1e-4
                        || wide.is_some_and(|w| g.wide.is_none_or(|g| g.0.distance(w.0) > 1e-4 || g.1 != w.1))
                    {
                        kept_centres.1 += 1;
                    }
                }
                continue;
            }
            // The moving attachments of one wearer are usually consecutive
            // here, even when their large ObjGpu entries are scattered.
            // Ask for the fields a few visits ahead only when recomputing
            // a centre. This is a hint, not an assumption about the later
            // object's placement (even its membership can still change).
            #[cfg(target_arch = "x86_64")]
            if let Some(&next) = members.as_slice().get(i + 12)
                && let Some(g) = self.gpu.get(next)
            {
                use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
                // SAFETY: SSE is available on x86-64. All addresses are
                // inside the borrowed entry. No values are read or changed.
                unsafe {
                    _mm_prefetch::<_MM_HINT_T0>(std::ptr::from_ref(&g.center).cast());
                    _mm_prefetch::<_MM_HINT_T0>(std::ptr::from_ref(&g.local_center).cast());
                    _mm_prefetch::<_MM_HINT_T0>(std::ptr::from_ref(&g.posed).cast());
                }
            }
            if let (Some(m), Some(g)) = (self.palettes.get(a.matrix as usize), self.gpu.get_mut(idx)) {
                g.center = Mat4::from_cols_array_2d(m).transform_point3(g.local_center);
                // a rigged mesh: the CPU's lists test it with its skeleton
                g.wide = g.posed.map(|_| (run.at, run.extent));
                self.pick.set(idx, hover::PickEntry::with_geometry(g));
            }
        }
        close(run, wearers);
        // A missing base forces every centre on return. A stale matrix
        // index above already queued a new placement.
        placed_centres.fill(false);
        for m in movers.values_mut() {
            m.refresh = false;
        }
        // an anchor nothing hangs from any more is no longer written
        wearers.retain(|_, w| {
            w.used = w.seen | std::mem::take(&mut w.kept);
            w.used != 0
        });
        self.stats.anchored = members.len();
        self.stats.movers = movers.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_detail_check_updates_one_mesh_even_with_a_shared_skeleton_anchor() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        for ev in crate::demo::events() {
            world.apply(ev);
        }
        let wearer = world.objects.index_of_uuid(&crate::demo::DEMO_AGENT).unwrap() as u32;
        let base = ANCHOR_BASE as u32;
        let root = AnchorRef {
            wearer,
            slot: 0,
            matrix: base,
        };
        let hand = AnchorRef {
            wearer,
            slot: 1,
            matrix: base + 1,
        };
        let mut anchors = Anchors::default();
        for (i, anchor) in [root, root, hand, hand].into_iter().enumerate() {
            anchors.placed(&world, i, Some(anchor));
        }
        let w = anchors.wearers.get_mut(&wearer).unwrap();
        w.locate(None, base, Vec3::ZERO, 2.5, false);
        w.written = Some((w.at, Quat::IDENTITY, base as usize, w.used, Fixup::default()));
        anchors.placed_centres.fill(false);

        // The first mesh gets a new posed bound, the hand moves, and the
        // second mesh keeps its local centre and its world matrix.
        anchors.placed(&world, 0, Some(root));
        let w = anchors.wearers.get_mut(&wearer).unwrap();
        assert!(w.written.is_none(), "the anchors still have to be checked");
        let previous = w.base.take();
        w.locate(previous, base, Vec3::ZERO, 2.5, false);
        w.changed |= 1 << hand.slot;
        let keep = |idx, a: AnchorRef| keep_centre(w.changed, &anchors.placed_centres, idx, a.slot);
        assert!(!keep(0, root));
        assert!(keep(1, root));
        assert!(!keep(2, hand));
        assert!(!keep(3, hand));

        // Releasing and reusing a slab index in the same frame.
        anchors.forget(1);
        anchors.placed(&world, 1, Some(root));
        assert!(!keep_centre(0, &anchors.placed_centres, 1, root.slot));
    }

    #[test]
    fn anchor_refs_follow_the_bound_records_and_their_slot() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        for ev in crate::demo::events() {
            world.apply(ev);
        }
        let wearer = world.objects.index_of_uuid(&crate::demo::DEMO_AGENT).unwrap() as u32;
        let root = AnchorRef {
            wearer,
            slot: 0,
            matrix: ANCHOR_BASE as u32,
        };
        let mover = AnchorRef {
            wearer: 17,
            slot: MOVER,
            matrix: PALETTE_JOINTS as u32,
        };
        let mut anchors = Anchors::default();
        assert_eq!(anchors.of(12), None);
        anchors.placed(&world, 12, Some(root));
        anchors.placed(&world, 8, Some(root));
        assert_eq!(anchors.of(12), Some(root));
        assert_eq!(anchors.of(8), Some(root));
        assert_eq!(anchors.members(), &[12, 8]);

        // No geometry yet. The centre scan removes this member lazily.
        anchors.unbound(12);
        assert_eq!(anchors.of(12), None);
        assert_eq!(anchors.members(), &[12, 8]);
        anchors.members.remove(12);
        anchors.forget(8);
        assert_eq!(anchors.of(8), None);
        assert!(anchors.members().is_empty());

        // Reuse before the next frame and replace an anchor even when
        // the mover has gone. A queued rebuild still sees the record.
        anchors.placed(&world, 8, Some(root));
        anchors.placed(&world, 8, Some(mover));
        assert_eq!(anchors.of(8), Some(mover));
        anchors.members.remove(8);
        assert_eq!(anchors.of(8), Some(mover));
        anchors.placed(&world, 8, None);
        assert_eq!(anchors.of(8), None);

        let missing = AnchorRef { wearer: u32::MAX, ..root };
        anchors.placed(&world, 12, Some(missing));
        assert_eq!(anchors.of(12), Some(missing));
        assert!(anchors.members().is_empty());
        anchors.clear();
        assert_eq!(anchors.of(12), None);
    }

    #[test]
    fn centres_refresh_when_a_wearer_returns_moves_or_changes_palette() {
        let mut anchors = Anchors::default();
        let w = anchors.wearer(7, Uuid::from_u128(1));
        let refresh = |w: &mut Wearer, base, at, extent, every| {
            let previous = w.base.take();
            w.locate(previous, base, at, extent, every);
            !keep_centre(w.changed, &[false], 0, 0)
        };
        assert!(refresh(w, 10, Vec3::ZERO, 2.5, false));
        assert!(!refresh(w, 10, Vec3::ZERO, 2.5, false));
        w.base = None; // parent missing for one frame
        assert!(refresh(w, 10, Vec3::ZERO, 2.5, false));
        assert!(refresh(w, 11, Vec3::ZERO, 2.5, false));
        assert!(refresh(w, 11, Vec3::Z, 2.5, false));
        assert!(refresh(w, 11, Vec3::Z, 3.0, false));
        assert!(refresh(w, 11, Vec3::Z, 3.0, true));
        assert!(!refresh(w, 11, Vec3::Z, 3.0, false));
        let other = anchors.wearer(7, Uuid::from_u128(2));
        assert!(refresh(other, 11, Vec3::Z, 3.0, false));
    }

    /// #1694: animation keys can move the attachment point without moving
    /// its bone. Both the GPU anchor and the CPU placement must follow it,
    /// including children, nonzero rest offsets and a shaped parent bone.
    #[test]
    fn bento_attachment_point_animation_moves_rigid_linksets() {
        use super::super::anim::{BoundAnim, Controller, SkeletonBase};
        use aurora_assets::anim::{JointMotion, PosKey, RotKey};
        use std::time::Duration;

        let lib = Arc::new(AvatarLibrary::load());
        let rig = &lib.rig;
        let mut world = World::new(lib.clone());
        for ev in crate::demo::events().into_iter().chain(crate::demo::worn::events()) {
            world.apply(ev);
        }
        let wearer_idx = world.objects.index_of_uuid(&crate::demo::DEMO_AGENT).expect("wearer");
        let root = world
            .objects
            .iter()
            .find(|(_, o)| o.key.local_id == crate::demo::worn::ROOT)
            .unwrap()
            .0;
        let child = world
            .objects
            .iter()
            .find(|(_, o)| o.key.local_id == crate::demo::worn::CHILD)
            .unwrap()
            .0;
        let start = Instant::now();
        for name in ["Right Hand", "Chest", "Left Ring Finger", "Avatar Center"] {
            let point = *lib.attach_names.iter().find(|(_, n)| n.as_str() == name).unwrap().0;
            let joint = rig.names[name];
            let parent = rig.parent[joint];
            world.objects.get_mut(root).unwrap().state = point.rotate_left(4);
            // Asset keys are local to the XML attachment parent, including mRoot.
            let position = lib.attach_points[&point].position + Vec3::new(0.25, -0.3, 0.6);
            let rotation = Quat::from_rotation_y(0.9) * Quat::from_rotation_z(-0.4);
            let mut animation = crate::demo::idle_animation();
            animation.ease_in = 0.0;
            animation.joints = vec![JointMotion {
                joint_name: name.into(),
                priority: 4,
                rot_keys: vec![RotKey { time: 0.0, rotation }],
                pos_keys: vec![PosKey { time: 0.0, position }],
            }];
            let animation = Arc::new(BoundAnim::bind(animation, rig));
            for shaped in [false, true] {
                let mut base = SkeletonBase {
                    local_pos: rig.local_pos.clone(),
                    scale: rig.scale.clone(),
                };
                if shaped && let Some(parent) = parent {
                    base.scale[parent] = Vec3::new(1.4, 0.7, 1.2);
                    base.local_pos[parent] += Vec3::new(0.03, -0.02, 0.05);
                }
                let mut controller = Controller::for_control_avatar();
                let id = Uuid::from_u128(1694);
                controller.sync(&[crate::world::PlayingAnimation::from_signal(id, 1, start, None)], start, |_| {
                    Some(animation.clone())
                });
                let mut palette = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
                let now = start + Duration::from_millis(500);
                controller.evaluate(rig, now, Some(&base), &mut palette);
                let posed: Vec<_> = palette[..rig.len()].iter().map(Mat4::from_cols_array_2d).collect();
                world.avatar_poses.insert(
                    crate::demo::DEMO_AGENT,
                    posed.iter().zip(&rig.default_world_inv).map(|(m, inv)| *m * *inv).collect(),
                );
                let rest = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
                if let Some(parent) = parent {
                    assert!(posed[parent].abs_diff_eq(rest[parent], 1e-5), "the parent bone stays still");
                }
                let (expected_pos, expected_rot) = parent.map_or((rig.local_pos[rig.pelvis] + position, rotation), |p| {
                    let (_, rot, _) = rest[p].to_scale_rotation_translation();
                    (rest[p].transform_point3(position), rot * rotation)
                });
                assert!(
                    posed[joint].w_axis.truncate().abs_diff_eq(expected_pos, 1e-5),
                    "animation reaches {name}"
                );
                let wearer = world.objects.get(wearer_idx).unwrap();
                let (wp, wr, _) = Scene::object_transform(&world, wearer_idx, now, 0).unwrap();
                let expected = Mat4::from_rotation_translation(wr * expected_rot, wp + wr * (expected_pos - lib.pelvis));
                let frame = attach_frame(&world, wearer, point);
                let anchor = Mat4::from_rotation_translation(wr * frame.rot, wp + wr * frame.pos);
                assert!(
                    anchor.abs_diff_eq(expected, 1e-4),
                    "{name}: rigid attachment ignores its animated point (shaped={shaped})"
                );
                for idx in [root, child] {
                    let o = world.objects.get(idx).unwrap();
                    let (a, lp, lr) = anchored(&world, o, |_, slot| Some(slot as u32)).unwrap();
                    assert_eq!(a.slot, lib.attach_points[&point].anchor.unwrap());
                    let local = Mat4::from_scale_rotation_translation(o.scale, lr, lp);
                    let (pos, rot, hud) = Scene::object_transform(&world, idx, now, 0).unwrap();
                    assert!(!hud);
                    assert!((anchor * local).abs_diff_eq(expected * local, 1e-4));
                    assert!(Mat4::from_scale_rotation_translation(o.scale, rot, pos).abs_diff_eq(expected * local, 1e-4));
                }
                // HUDs stay in screen space, independently of all body keys.
                let hud = attach_frame(&world, wearer, 35);
                world.avatar_poses.clear();
                let rest_hud = attach_frame(&world, world.objects.get(wearer_idx).unwrap(), 35);
                assert!(hud.hud && rest_hud.hud);
                assert_eq!((hud.pos, hud.rot), (rest_hud.pos, rest_hud.rot));
            }
        }
    }

    /// getUnscaledQuaternion: scale and translation are dropped, the turn is
    /// inverted; a flattened matrix is not inverted (LLMatrix3::invert).
    #[test]
    fn the_bind_rotation_is_unscaled_and_inverted_like_the_legacy_viewer() {
        let turn = Quat::from_euler(glam::EulerRot::ZYX, 1.2, -0.4, 0.9);
        let bind = Mat4::from_scale_rotation_translation(Vec3::new(0.2, 5.0, 1.5), turn, Vec3::splat(4.0));
        let q = unscaled_bind_rotation(bind).expect("a rotation");
        assert!(q.abs_diff_eq(turn.inverse(), 1e-5) || q.abs_diff_eq(-turn.inverse(), 1e-5), "{q:?}");
        assert!(
            unscaled_bind_rotation(Mat4::IDENTITY)
                .expect("identity")
                .abs_diff_eq(Quat::IDENTITY, 1e-6)
        );
        let flat = Mat4::from_cols(glam::Vec4::X, glam::Vec4::Y, glam::Vec4::ZERO, glam::Vec4::W);
        assert!(unscaled_bind_rotation(flat).is_some_and(|q| q.is_normalized()));
        // A bind shape mirrored on one axis (negative scale at export): the
        // Legacy Viewer keeps the animesh upright and facing forward, where
        // Quat::from_mat3 turned it half a turn about Z (X mirror) or X (Z mirror).
        for mirror in [Vec3::new(-1.0, 1.0, 1.0), Vec3::new(1.0, 1.0, -1.0), Vec3::new(1.0, -1.0, 1.0)] {
            let q = unscaled_bind_rotation(Mat4::from_scale(mirror)).expect("a mirror");
            assert!(
                q.abs_diff_eq(Quat::IDENTITY, 1e-6) || q.abs_diff_eq(-Quat::IDENTITY, 1e-6),
                "{mirror}: {q:?}"
            );
        }
        // Proper rotations: the port agrees with glam on every branch
        // (positive trace, and each axis being the largest of a negative one).
        for turn in [
            turn,
            Quat::from_rotation_x(3.0),
            Quat::from_rotation_y(3.0),
            Quat::from_rotation_z(3.0),
            Quat::from_euler(glam::EulerRot::XYZ, 2.9, -2.8, 1.7),
        ] {
            let m = glam::Mat3::from_quat(turn);
            let (ours, glam) = (legacy_quaternion(&m).normalize(), Quat::from_mat3(&m));
            assert!(
                ours.abs_diff_eq(glam, 1e-5) || ours.abs_diff_eq(-glam, 1e-5),
                "{turn:?}: {ours:?} vs {glam:?}"
            );
        }
    }

    #[test]
    fn attachment_rotations_place_spine_and_chest_linksets_in_rest_and_animated_poses() {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        for ev in crate::demo::events().into_iter().chain(crate::demo::worn::events()) {
            world.apply(ev);
        }
        let wearer = world.objects.index_of_uuid(&crate::demo::DEMO_AGENT).expect("wearer");
        let local = |id| {
            world
                .objects
                .iter()
                .find(|(_, o)| o.key.local_id == id)
                .map(|(i, _)| i)
                .expect("worn prim")
        };
        let root = local(crate::demo::worn::ROOT);
        let child = local(crate::demo::worn::CHILD);
        let now = Instant::now();
        let (wearer_pos, wearer_rot, _) = Scene::object_transform(&world, wearer, now, 0).expect("wearer frame");
        for (point, offset, point_rot) in [
            (1u8, Vec3::new(0.15, 0.0, -0.1), Quat::from_xyzw(0.5, 0.5, 0.5, 0.5)),
            (9u8, Vec3::new(-0.15, 0.0, -0.1), Quat::from_xyzw(-0.5, -0.5, 0.5, 0.5)),
        ] {
            world.objects.get_mut(root).expect("root").state = point.rotate_left(4);
            // Reference attachment frame: a child joint of mChest with
            // the local position and setQuat rotation from avatar_lad.xml.
            let chest = lib.skeleton.as_ref().expect("skeleton").find("mChest").expect("chest");
            let rest_point = lib.skeleton.as_ref().expect("skeleton").joints[chest].world_position() + offset;
            for pose in [
                None,
                Some(Mat4::from_rotation_translation(
                    Quat::from_rotation_y(0.4),
                    Vec3::new(0.1, -0.2, 0.3),
                )),
            ] {
                world.avatar_poses.clear();
                if let Some(pose) = pose {
                    world.avatar_poses.insert(crate::demo::DEMO_AGENT, vec![pose; lib.rig.len()]);
                }
                let pose = pose.unwrap_or(Mat4::IDENTITY);
                let (_, pose_rot, _) = pose.to_scale_rotation_translation();
                let anchor = Mat4::from_rotation_translation(
                    wearer_rot * pose_rot * point_rot,
                    wearer_pos + wearer_rot * (pose.transform_point3(rest_point) - lib.pelvis),
                );
                let root_object = world.objects.get(root).expect("root");
                let root_local = Mat4::from_rotation_translation(root_object.rotation, root_object.position);
                for idx in [root, child] {
                    let object = world.objects.get(idx).expect("prim");
                    let local = Mat4::from_scale_rotation_translation(object.scale, object.rotation, object.position);
                    let expected = anchor * if idx == root { local } else { root_local * local };
                    let (pos, rot, hud) = Scene::object_transform(&world, idx, now, 0).expect("attachment frame");
                    assert!(!hud);
                    let actual = Mat4::from_scale_rotation_translation(object.scale, rot, pos);
                    assert!(
                        actual.abs_diff_eq(expected, 1e-4),
                        "point {point}, prim {idx}: {actual:?} != {expected:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn every_body_point_has_its_anchor() {
        let lib = AvatarLibrary::load();
        assert!(lib.rig.len() <= ANCHOR_BASE, "the joints fit below the anchors");
        let body = lib.attach_points.values().filter(|ap| !ap.hud).count();
        assert!(body > 0 && body < ANCHORS, "{body} body points for {ANCHORS} anchors");
        assert_eq!(lib.anchor_points.len(), body);
        let mut seen = std::collections::HashSet::new();
        for (id, ap) in &lib.attach_points {
            match anchor_slot(&lib, *id) {
                Some(slot) => {
                    assert!(!ap.hud && slot >= 1 && (slot as usize) < ANCHORS);
                    assert_eq!(lib.anchor_points[slot as usize - 1], *id);
                    assert!(seen.insert(slot), "anchor {slot} given twice");
                }
                None => assert!(ap.hud),
            }
        }
        // a point the library does not know hangs from the root; HUD ids never
        assert_eq!(anchor_slot(&lib, 200), Some(0));
        assert_eq!(anchor_slot(&lib, 35), None);
    }

    /// The transform relative to the anchor, composed with the anchor,
    /// gives the transform the CPU computes through the parent chain.
    #[test]
    fn anchored_transform_matches_the_parent_chain() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        for ev in crate::demo::events().into_iter().chain(crate::demo::crowd_events(1, false)) {
            world.apply(ev);
        }
        let now = Instant::now();
        // pose the avatars' joints so the points leave their rest place
        let lib = world.avatar_lib.clone();
        let pose = Mat4::from_rotation_translation(Quat::from_rotation_y(0.4), Vec3::new(0.1, -0.2, 0.3));
        let avatars: Vec<Uuid> = world
            .objects
            .slots
            .iter()
            .flatten()
            .filter(|o| o.is_avatar())
            .map(|o| o.full_id)
            .collect();
        for id in avatars {
            world.avatar_poses.insert(id, vec![pose; lib.rig.len()]);
        }
        // one attachment on a point the library does not know: it hangs
        // from the wearer's root, through the skeleton's anchor
        let unknown = (0..world.objects.slots.len())
            .find(|&i| {
                world.objects.get(i).is_some_and(|o| {
                    o.state != 0
                        && world
                            .objects
                            .parent_of(o)
                            .and_then(|p| world.objects.get(p))
                            .is_some_and(|p| p.is_avatar())
                })
            })
            .expect("an attachment");
        world.objects.get_mut(unknown).expect("attachment").state = 200u8.rotate_right(4);
        let (mut checked, mut slot0) = (0, 0);
        for idx in 0..world.objects.slots.len() {
            let Some(o) = world.objects.get(idx) else {
                continue;
            };
            let Some((a, lp, lr)) = anchored(&world, o, |_, slot| Some(slot as u32)) else {
                continue;
            };
            let wearer = world.objects.get(a.wearer as usize).expect("wearer");
            let (pp, pr, _) = Scene::object_transform(&world, a.wearer as usize, now, 0).expect("wearer placed");
            let anchor = match a.slot.checked_sub(1) {
                Some(i) => {
                    let f = attach_frame(&world, wearer, lib.anchor_points[i as usize]);
                    assert!(!f.hud);
                    Mat4::from_rotation_translation(pr * f.rot, pp + pr * f.pos)
                }
                None => {
                    slot0 += 1;
                    skeleton_at(&lib, pp, pr, 1.0)
                }
            };
            let composed = anchor * Mat4::from_scale_rotation_translation(o.scale, lr, lp);
            let (pos, rot, hud) = Scene::object_transform(&world, idx, now, 0).expect("placed");
            assert!(!hud);
            let direct = Mat4::from_scale_rotation_translation(o.scale, rot, pos);
            assert!(composed.abs_diff_eq(direct, 1e-4), "object {idx}: {composed:?} / {direct:?}");
            checked += 1;
        }
        // 8 linksets of 7 prims on the crowd avatar, at least
        assert!(checked >= 56, "{checked} anchored objects");
        assert!(slot0 >= 1, "the unknown point uses the skeleton's anchor");
    }

    /// A geometry's joint boxes get their range once, give it back with
    /// the geometry, and the next geometries take the room again.
    #[test]
    fn joint_boxes_ranges_are_given_once_and_taken_again() {
        let key = |lod| GeomKey::Mesh {
            id: Uuid::from_u128(7),
            lod,
            alt: 0,
        };
        let bounds = |n: u8| -> Vec<JointBounds> {
            (0..n)
                .map(|j| JointBounds {
                    joint: j,
                    min: Vec3::splat(j as f32),
                    max: Vec3::splat(j as f32 + 1.0),
                })
                .collect()
        };
        let mut table: Vec<JointBox> = Vec::new();
        let mut written = 0;
        let mut boxes = JointBoxes::default();
        let mut range = |boxes: &mut JointBoxes, k: GeomKey, b: &[JointBounds]| {
            boxes.range(k, b, |i, v| {
                if table.len() <= i {
                    table.resize(i + 1, JointBox::NONE);
                }
                table[i] = v;
                written += 1;
            })
        };
        assert_eq!(range(&mut boxes, key(0), &[]), None);
        assert_eq!(range(&mut boxes, key(0), &bounds(3)), Some((0, 3)));
        assert_eq!(range(&mut boxes, key(1), &bounds(5)), Some((3, 5)));
        // asked again: the same range, nothing written
        assert_eq!(range(&mut boxes, key(0), &bounds(3)), Some((0, 3)));
        boxes.release(&key(0));
        boxes.release(&key(0));
        // too large for the freed room, then one that fits it
        assert_eq!(range(&mut boxes, key(2), &bounds(4)), Some((8, 4)));
        assert_eq!(range(&mut boxes, key(3), &bounds(2)), Some((0, 2)));
        drop(range);
        assert_eq!(written, 3 + 5 + 4 + 2);
        assert_eq!((table[3].joint, table[7].joint, table[1].joint), (0, 4, 1));
        assert_eq!(table[8].max, [1.0; 3]);
    }

    /// What moves by itself, and what is linked below it, stays with the
    /// sync; so do HUD attachments and avatars.
    #[test]
    fn moving_and_hud_objects_are_not_anchored() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        for ev in crate::demo::events()
            .into_iter()
            .chain(crate::demo::crowd_events(1, false))
            .chain(crate::demo::hud::events())
        {
            world.apply(ev);
        }
        let any = |_: &Object, slot: u8| Some(slot as u32);
        let n = world.objects.slots.len();
        let anchored_now = |world: &World| -> Vec<usize> {
            (0..n)
                .filter(|&i| world.objects.get(i).is_some_and(|o| anchored(world, o, any).is_some()))
                .collect()
        };
        let before = anchored_now(&world);
        assert!(!before.is_empty());
        for &idx in &before {
            let o = world.objects.get(idx).expect("object");
            assert!(!o.is_avatar() && !o.is_flexible());
            // up to the attachment itself: the object whose parent is the wearer
            let mut root = o;
            while let Some(p) = world
                .objects
                .parent_of(root)
                .and_then(|p| world.objects.get(p))
                .filter(|p| !p.is_avatar())
            {
                root = p;
            }
            let point = root.attachment_point();
            assert!(!(31..=38).contains(&point), "HUD point {point}");
        }
        // a wearer without a palette: nothing is anchored
        assert!((0..n).all(|i| world.objects.get(i).is_none_or(|o| anchored(&world, o, |_, _| None).is_none())));
        // an attachment root starts spinning: it and its prims leave
        let root = before
            .iter()
            .copied()
            .find(|&i| world.objects.get(i).is_some_and(|o| !world.objects.children_of(&o.key).is_empty()))
            .expect("a worn linkset");
        let children = world.objects.children_of(&world.objects.get(root).expect("root").key).to_vec();
        world.objects.get_mut(root).expect("root").angular_velocity = Vec3::Z;
        let after = anchored_now(&world);
        assert!(!after.contains(&root));
        assert!(children.iter().all(|c| !after.contains(c)));
        assert_eq!(after.len(), before.len() - 1 - children.len());
    }

    #[test]
    fn retiring_a_slot_finds_just_its_marked_weather_headers() {
        use super::super::anim::{AVATAR_SNOW, AVATAR_WATER};
        let mut mats = vec![Mat4::IDENTITY.to_cols_array_2d(); 2 * PALETTE_JOINTS];
        let snow = PALETTE_JOINTS + AVATAR_SNOW;
        let water = PALETTE_JOINTS + AVATAR_WATER;
        for i in [AVATAR_WATER, snow, water] {
            mats[i][3][3] = aurora_render::AVATAR_SNOW_MARK;
        }
        assert_eq!(Scene::retired_headers(&mats, 1), [Some(snow), Some(water)]);
        assert_eq!(Scene::retired_headers(&mats, 2), [None, None]);
        assert_eq!(Scene::retired_headers(&mats, 0), [None, Some(AVATAR_WATER)]);
    }

    #[test]
    fn retiring_weather_waits_for_the_last_draw_and_skips_a_reused_palette() {
        use super::super::anim::{AVATAR_SNOW, AVATAR_WATER};
        use super::super::{ObjGpu, Pass, lod_fade::Fade, tests::test_face};
        let mut scene = Scene::new(std::path::PathBuf::new(), Arc::new(AvatarLibrary::load()));
        scene.palette_count = 2;
        scene.palettes = vec![Mat4::IDENTITY.to_cols_array_2d(); 2 * PALETTE_JOINTS];
        let snow = AVATAR_SNOW;
        let water = PALETTE_JOINTS + AVATAR_WATER;
        for i in [snow, water] {
            scene.palettes[i][3][3] = aurora_render::AVATAR_SNOW_MARK;
        }
        scene.palette_free.extend([0, 1]);
        scene.palette_retired = true;
        scene.removals.push_back(4);
        assert!(scene.take_retired_headers(|_| None).is_empty());
        assert_eq!(scene.palettes[snow][3][3], aurora_render::AVATAR_SNOW_MARK);
        assert_eq!(scene.palettes[water][3][3], aurora_render::AVATAR_SNOW_MARK);

        assert_eq!(scene.palette_base(Uuid::from_u128(1)), PALETTE_JOINTS as u32);
        assert_eq!(scene.palettes[water], [[0.0; 4]; 4]);
        // The new owner's own mark must survive the old owner's retirement.
        scene.palettes[water][3][3] = aurora_render::AVATAR_SNOW_MARK;
        scene.removals.clear();
        scene.gpu.push(ObjGpu {
            faces: vec![test_face(Pass::Opaque, false)],
            ..Default::default()
        });
        assert!(scene.take_retired_headers(|_| Some(0)).is_empty());
        assert_eq!(scene.palettes[snow][3][3], aurora_render::AVATAR_SNOW_MARK);
        let fade = Fade {
            old_geom: GeomKey::Tree { species: 3, lod: 1 },
            old_faces: std::mem::take(&mut scene.gpu.last_mut().unwrap().faces),
            old_tex: Vec::new(),
            start_ms: 0,
            end: Instant::now(),
        };
        assert!(scene.lod_fade.start(0, fade).is_none());
        scene.palette_retired = true;
        assert!(scene.take_retired_headers(|_| Some(0)).is_empty());
        assert!(scene.lod_fade.take(0).is_some());
        // Another sweep after the last reference has gone.
        scene.palette_retired = true;
        assert_eq!(scene.take_retired_headers(|_| None), [snow]);
        assert_eq!(scene.palettes[snow], [[0.0; 4]; 4]);
        assert_eq!(scene.palettes[water][3][3], aurora_render::AVATAR_SNOW_MARK);
        assert!(!scene.palette_retired);
    }

    /// A palette slot an avatar left is taken for movers with no snow in
    /// it: they read the slot's snow entry as what is worn does, and the
    /// snow of the avatar before stayed on what moves (a boat turned white
    /// the moment it went physical, the weather off).
    #[test]
    fn a_mover_takes_no_snow_from_the_avatar_before_it() {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        for ev in crate::demo::events() {
            world.apply(ev);
        }
        let idx = (0..world.objects.slots.len())
            .find(|&i| {
                world
                    .objects
                    .get(i)
                    .is_some_and(|o| o.parent_id == 0 && !o.is_avatar() && !o.is_flexible())
            })
            .expect("a prim");
        world.objects.get_mut(idx).expect("prim").velocity = Vec3::X;
        let mut scene = Scene::new(std::path::PathBuf::new(), lib);
        scene.gpu.resize_with(idx + 1, Default::default);
        scene.sets.own_moving.insert(idx);
        // the slot of an avatar snowed on, gone since
        let entry = super::super::anim::AVATAR_SNOW;
        scene.palette_count = 1;
        scene.palettes = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        scene.palettes[entry] = super::super::avatar_snow::header(glam::Mat3::IDENTITY, 1.0);
        assert_eq!(scene.palettes[entry][3][3], aurora_render::AVATAR_SNOW_MARK);
        let water = super::super::anim::AVATAR_WATER;
        scene.palettes[water] = super::super::avatar_wet::palette_entry([1.0, 0.0, 0.0, 0.3], 1.0);
        assert_eq!(scene.palettes[water][3][3], aurora_render::AVATAR_SNOW_MARK);
        scene.palette_free.push(0);

        scene.update_movers(&world, Instant::now(), &mut Vec::new());
        let matrix = scene.anchors.movers.get(&(idx as u32)).expect("a mover").matrix as usize;
        assert!(matrix < PALETTE_JOINTS, "the mover takes the freed slot");
        // (uploaded whole this frame, the entry with it)
        assert_eq!(scene.palette_fresh, [0]);
        assert_ne!(scene.palettes[entry][3][3], aurora_render::AVATAR_SNOW_MARK);
        assert_ne!(scene.palettes[water][3][3], aurora_render::AVATAR_SNOW_MARK);
    }

    /// A slot of movers the palettes do not hold yet waits for its seed, and
    /// goes once they do.
    #[test]
    fn a_mover_slot_made_this_frame_is_seeded_once_it_is_sized() {
        let mut fresh = vec![0, 2, 1];
        keep_unseeded(&mut fresh, 2 * PALETTE_JOINTS);
        assert_eq!(fresh, [2]);
        keep_unseeded(&mut fresh, 3 * PALETTE_JOINTS);
        assert!(fresh.is_empty());
    }

    /// An object that moves by itself, on the ground or worn, and what is
    /// linked below it hang from its mover: their transform relative to
    /// it, composed with its world matrix, gives the parent chain's. An
    /// avatar never gets one, and without a mover matrix nothing does.
    #[test]
    fn mover_transform_matches_the_parent_chain() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        for ev in crate::demo::events()
            .into_iter()
            .chain(crate::demo::crowd_events(2, false))
            .chain(crate::demo::crowd_busy_events(2))
        {
            world.apply(ev);
        }
        let now = Instant::now();
        // a crowd avatar moves too: it stays with the sync
        let avatar = (0..world.objects.slots.len())
            .find(|&i| world.objects.get(i).is_some_and(|o| o.is_avatar()))
            .expect("an avatar");
        world.objects.get_mut(avatar).expect("avatar").velocity = Vec3::X;
        let any = |_: &Object, slot: u8| Some(slot as u32);
        let (mut on_root, mut below, mut worn) = (0, 0, 0);
        for idx in 0..world.objects.slots.len() {
            let Some(o) = world.objects.get(idx) else {
                continue;
            };
            assert!(
                anchored_or_moving(&world, idx, o, any, |_, _| None).is_none_or(|(a, _, _)| a.slot != MOVER),
                "object {idx}: a mover without a matrix"
            );
            let Some((a, lp, lr)) = anchored_or_moving(&world, idx, o, any, |m, _| Some(m as u32)) else {
                continue;
            };
            if a.slot != MOVER {
                continue;
            }
            assert_eq!(a.matrix, a.wearer);
            let mover = world.objects.get(a.wearer as usize).expect("mover");
            assert!(can_move_itself(mover) && !mover.is_avatar());
            let (mp, mr, mover_hud) = Scene::object_transform(&world, a.wearer as usize, now, 0).expect("mover placed");
            if mover_hud {
                // the sync gives a HUD no mover (`update_movers`)
                continue;
            }
            let composed = Mat4::from_rotation_translation(mr, mp) * Mat4::from_scale_rotation_translation(o.scale, lr, lp);
            let (pos, rot, hud) = Scene::object_transform(&world, idx, now, 0).expect("placed");
            assert!(!hud);
            let direct = Mat4::from_scale_rotation_translation(o.scale, rot, pos);
            assert!(composed.abs_diff_eq(direct, 1e-4), "object {idx}: {composed:?} / {direct:?}");
            if a.wearer as usize == idx {
                on_root += 1;
            } else {
                below += 1;
            }
            let attached = world
                .objects
                .parent_of(mover)
                .and_then(|p| world.objects.get(p))
                .is_some_and(|p| p.is_avatar());
            worn += usize::from(attached);
        }
        // 60 spinners on the ground and 2 worn ornaments, each with prims below
        let spinners = crate::demo::BUSY_SPINNERS as usize + 2;
        assert!(on_root >= spinners, "{on_root} movers");
        assert!(below >= spinners, "{below} objects below a mover");
        assert!(worn >= 3, "{worn} worn objects from a mover");
    }

    /// An attachment root sent 5 m from its point is drawn 3.5 m from it,
    /// with what is linked below it, by the CPU's transform and the GPU's
    /// anchor alike (LLViewerJointAttachment::clampObjectPosition); the
    /// offset the simulator sent is kept.
    #[test]
    fn an_attachment_root_is_drawn_at_most_three_and_a_half_metres_from_its_point() {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        for ev in crate::demo::events().into_iter().chain(crate::demo::worn::events()) {
            world.apply(ev);
        }
        let wearer = world.objects.index_of_uuid(&crate::demo::DEMO_AGENT).expect("wearer");
        let local = |id| {
            world
                .objects
                .iter()
                .find(|(_, o)| o.key.local_id == id)
                .map(|(i, _)| i)
                .expect("worn prim")
        };
        let (root, child) = (local(crate::demo::worn::ROOT), local(crate::demo::worn::CHILD));
        let now = Instant::now();
        let (wp, wr, _) = Scene::object_transform(&world, wearer, now, 0).expect("wearer");
        let point = world.objects.get(root).expect("root").attachment_point();
        let frame = attach_frame(&world, world.objects.get(wearer).expect("wearer"), point);
        let anchor = Mat4::from_rotation_translation(wr * frame.rot, wp + wr * frame.pos);
        for (sent, drawn) in [
            (Vec3::new(4.0, 3.0, 0.0), Vec3::new(2.8, 2.1, 0.0)),
            (Vec3::new(0.0, 0.0, -1.5), Vec3::new(0.0, 0.0, -1.5)),
        ] {
            world.objects.get_mut(root).expect("root").position = sent;
            let r = world.objects.get(root).expect("root");
            let root_local = Mat4::from_rotation_translation(r.rotation, drawn);
            for idx in [root, child] {
                let o = world.objects.get(idx).expect("prim");
                let own = Mat4::from_scale_rotation_translation(o.scale, o.rotation, o.position);
                let expected = anchor
                    * if idx == root {
                        Mat4::from_scale_rotation_translation(o.scale, o.rotation, drawn)
                    } else {
                        root_local * own
                    };
                let (pos, rot, _) = Scene::object_transform(&world, idx, now, 0).expect("placed");
                let direct = Mat4::from_scale_rotation_translation(o.scale, rot, pos);
                assert!(direct.abs_diff_eq(expected, 1e-4), "prim {idx} sent at {sent}");
                let (a, lp, lr) = anchored(&world, o, |_, slot| Some(slot as u32)).expect("anchored");
                assert!(a.slot >= 1);
                let composed = anchor * Mat4::from_scale_rotation_translation(o.scale, lr, lp);
                assert!(composed.abs_diff_eq(expected, 1e-4), "anchored prim {idx} sent at {sent}");
            }
            assert_eq!(world.objects.get(root).expect("root").position, sent);
        }
    }

    /// An animesh's fixups move its skeleton in the world and scale it
    /// about its pelvis; without one it is placed as before.
    #[test]
    fn an_animesh_fixup_moves_and_scales_its_skeleton() {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        for ev in crate::demo::events().into_iter().chain(crate::demo::worn::events()) {
            world.apply(ev);
        }
        let scene = Scene::new(std::path::PathBuf::new(), lib.clone());
        let (root, id) = world
            .objects
            .iter()
            .find(|(_, o)| o.key.local_id == crate::demo::worn::ROOT)
            .map(|(i, o)| (i, o.full_id))
            .expect("worn root");
        let (pos, rot) = (Vec3::new(10.0, 20.0, 30.0), Quat::from_rotation_z(0.7));
        let plain = Mat4::from_rotation_translation(rot, pos) * Mat4::from_translation(-lib.pelvis);
        assert!(skeleton_model(&world, &scene.meshes, root, pos, rot, 1.0).abs_diff_eq(plain, 1e-5));
        let offset = Vec3::new(-4.5, 1.0, 0.0);
        world.animesh_fixups.insert(id, Fixup { offset, scale: 0.5 });
        let fixed = skeleton_model(&world, &scene.meshes, root, pos, rot, 1.0);
        let expected = Mat4::from_scale_rotation_translation(Vec3::splat(0.5), rot, pos + offset) * Mat4::from_translation(-lib.pelvis);
        assert!(fixed.abs_diff_eq(expected, 1e-5));
        // the pelvis stays where it was moved to, the rest comes closer
        assert!(fixed.transform_point3(lib.pelvis).abs_diff_eq(pos + offset, 1e-5));
    }
}
