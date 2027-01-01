// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/deferred/deferredUtil.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     Copyright (c) 2018 Sascha Willems
//     originally LGPL 2.1 only, with parts under the MIT licence
//   llmath/llvolume.cpp, newview/lldrawable.cpp, newview/lldrawable.h,
//   newview/lldrawpoolalpha.cpp, newview/lldrawpoolalpha.h,
//   newview/llvoavatar.cpp, newview/llvoavatar.h, newview/llvovolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Order of the blended faces of a frame.
//!
//! The Legacy Viewer draws the blended faces of rigged meshes (worn rigged
//! meshes, animesh) in a pass of their own before the other blended faces,
//! writing depth from 1/255 of alpha as they are drawn
//! (LLDrawPoolAlpha::render: forwardRender(true), then forwardRender();
//! write_depth = rigged). It does not sort them by distance: the rigged
//! meshes of one avatar come in its attachment order, the last attachment
//! point first and, on one point, the last object attached first
//! (LLVOAvatar::idleUpdateMisc gives each linkset a `draw_order`, sorted by
//! LLSpatialGroup::CompareRenderOrder), and the faces of a linkset keep
//! their order ("maintaining original draw order",
//! LLVolumeGeometryManager::genDrawInfo). Mesh hair is made for it: its
//! inner layers come before the outer ones, and each strand hides behind it
//! what is drawn after it, eyelashes as well as the layers under it.
//!
//! Here the rigged faces come first, skeleton by skeleton back to front (the
//! Legacy Viewer orders the avatars by the address of their object), each
//! skeleton's in the Legacy Viewer's order (`RigOrder`: the attachment
//! point, then the root's local id for the order of attachment, the
//! simulator giving them in turn, then the prims of the linkset by local
//! id), the faces of a prim in their own order; then the other blended
//! faces back to front. The renderer draws the first group writing depth
//! (`DrawLists::blend_depth`), not quite as the Legacy Viewer does
//! (`RiggedBlendDepth::Layers`, see there): its 1/255 makes
//! - the nearly transparent fringe of fur, feathers or hair hide the glass,
//!   water and particles behind it, a halo around the avatar (#556);
//! - a soft strand edge hide the strands drawn after it behind it. The
//!   Legacy Viewer does not keep the triangle order of a face either: it
//!   reorders them for the vertex cache (LLVolumeFace::cacheOptimize,
//!   meshopt_optimizeVertexCache), so the cards of one face overlap in no
//!   particular order, and drawn that way (#948) they left shards where the
//!   scene behind shows through the hair (#935).
//!
//! With the depth of every layer written before any colour where at least
//! half covered (#556 to #948), a layer drawn first was hidden behind each
//! strand of the layers over it from 50 % on, which then showed what lies
//! behind the hair through them (#935). With only what is nearly opaque
//! written before the colour (`Runs`, #966), a strand between 50 and 95 %
//! hid nothing: an inner layer drawn after the outer one showed over it.
//! In the drawing order and with the triangles of a mesh in the Legacy
//! Viewer's order, what is at least half covered then wrote its depth as it
//! was drawn, as the Legacy Viewer's 1/255 but without its soft edges, and
//! the fainter texels came after, writing nothing (`Split`): a mesh drawn
//! after a sheer dress and under it (a body add-on) showed through the
//! dress wherever its alpha fell under one half, in speckles (#1300). Now
//! each object's fringes also write their depth from 1/255, after all of
//! its colour, into a copy of the scene depth (`Layers`): a mesh drawn after
//! another and behind it is hidden by any of its texels, as in the Legacy
//! Viewer, while one object's soft edges still hide none of its own strands.
//!
//! One departure from the Legacy Viewer's order: the details of the face
//! (eyelashes, brows: `face_detail`) come first in their skeleton, writing
//! their depth only where nearly opaque (`quiet_runs`), so that a mesh hair
//! worn before them no longer hides them where the two meet (#2121).

use std::cmp::Ordering;

use glam::{Mat3, Mat4, Vec3};

use aurora_render::{DrawCmd, RiggedBlendDepth};

use crate::world::World;

/// Local face bounds, computed on the geometry worker alongside the pick copy.
#[derive(Clone, Copy, Debug, Default)]
pub struct FaceBounds {
    pub center: Vec3,
    pub half: Vec3,
}

impl FaceBounds {
    pub fn of(positions: &[[f32; 3]]) -> Self {
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for p in positions.iter().copied().map(Vec3::from_array).filter(|p| p.is_finite()) {
            min = min.min(p);
            max = max.max(p);
        }
        if min.is_finite() && max.is_finite() {
            Self {
                center: (min + max) * 0.5,
                half: (max - min) * 0.5,
            }
        } else {
            Self::default()
        }
    }
}

/// LLDrawable::updateDistance (indra/newview/lldrawable.cpp): projected face
/// centre, biased toward the front of its world AABB by a quarter of its size.
/// Factor the placement once per object; each face then needs two dot products.
pub struct FaceDepth {
    axis: Vec3,
    front: Vec3,
    offset: f32,
}

impl FaceDepth {
    pub fn new(model: Mat4, eye: Vec3, forward: Vec3) -> Self {
        let linear = Mat3::from_mat4(model);
        let absolute = Mat3::from_cols(linear.x_axis.abs(), linear.y_axis.abs(), linear.z_axis.abs());
        Self {
            axis: linear.transpose() * forward,
            front: absolute.transpose() * (forward * forward) * 0.5,
            offset: (model.w_axis.truncate() - eye).dot(forward),
        }
    }

    pub fn of(&self, bounds: FaceBounds) -> f32 {
        self.offset + bounds.center.dot(self.axis) - bounds.half.dot(self.front)
    }
}

/// The depth a blended face is filed at for [`sort`] (`BlendEntry::distance`),
/// seen from `eye` along `forward`: the main view's, or that of an impostor's
/// picture. The faces of a rigged mesh, and every face while face sorting is
/// off ([`face_sort_enabled`]), share `whole`, the distance of their
/// skeleton's centre or of their object's. Any other face has its own depth:
/// `own` ([`FaceDepth::of`]) where its bounds are known, its object's centre
/// projected on the view otherwise.
pub fn filed_at(eye: Vec3, forward: Vec3, shared: bool, whole: f32, own: impl FnOnce() -> Option<f32>, center: Vec3) -> f32 {
    if shared {
        whole
    } else {
        own().unwrap_or_else(|| (center - eye).dot(forward))
    }
}

/// The height a face spans in the world, `(centre, half extent)` of its
/// world AABB along Z, from its local bounds and the placement written to the
/// GPU. Factored once per object, like [`FaceDepth`].
pub struct FaceHeight {
    axis: Vec3,
    spread: Vec3,
    offset: f32,
}

impl FaceHeight {
    pub fn new(model: Mat4) -> Self {
        let axis = Vec3::new(model.x_axis.z, model.y_axis.z, model.z_axis.z);
        Self {
            axis,
            spread: axis.abs(),
            offset: model.w_axis.z,
        }
    }

    pub fn of(&self, bounds: FaceBounds) -> (f32, f32) {
        (self.offset + bounds.center.dot(self.axis), bounds.half.dot(self.spread))
    }
}

/// Keep the previous object-centre ordering for a controlled A/B launch.
pub fn face_sort_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("AURORA_ALPHA_FACE_SORT").as_deref() != Ok("0"))
}

/// Where the blended faces of a rigged mesh come among those of its
/// skeleton, as the Legacy Viewer draws them (see the module).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RigOrder {
    /// Its skeleton: the index of the avatar wearing it, or of the root of
    /// its animesh.
    pub skeleton: u32,
    /// The attachment point of its linkset's root (0 for an animesh).
    pub point: u8,
    /// The local id of its linkset's root: the simulator gives them in
    /// turn, so a later attachment has a greater one.
    pub root: u32,
    /// Its own local id: the prims of a linkset in that order.
    pub local: u32,
    /// Its mesh moves with the face only (`face_detail`): eyelashes,
    /// brows. Drawn before the other rigged meshes of its skeleton, writing
    /// no depth for them (`quiet_runs`), see `draw_cmp`.
    pub face_detail: bool,
}

/// Whether a rigged mesh, by the joints that move its vertices (those of a
/// nonzero weight), is a detail of the face: eyelashes, brows. Every joint
/// is the head's or one of the face's (`mHead`, `mSkull`, `mEye…`,
/// `mFace…`), and at least one is of the face or the eyes: a mesh on the
/// head alone (a short hair, a hat) is not one, nor is anything that also
/// follows the neck (a mesh head) or a hair bone (a long hair).
pub fn face_detail<'a>(joints: impl IntoIterator<Item = &'a str>) -> bool {
    let mut face = false;
    for name in joints {
        let of_face = name.starts_with("mFace") || name.starts_with("mEye");
        if !(of_face || name == "mHead" || name == "mSkull") {
            return false;
        }
        face |= of_face;
    }
    face
}

impl RigOrder {
    pub fn of(world: &World, idx: usize, skeleton: usize, face_detail: bool) -> Self {
        let objects = &world.objects;
        let mut root = idx;
        for _ in 0..64 {
            let Some(o) = objects.get(root) else {
                break;
            };
            if o.parent_id == 0 {
                break;
            }
            match objects.parent_of(o) {
                Some(p) if !objects.get(p).is_some_and(|p| p.is_avatar()) => root = p,
                _ => break,
            }
        }
        let (point, root_id) = objects.get(root).map_or((0, 0), |r| (r.attachment_point(), r.key.local_id));
        RigOrder {
            skeleton: skeleton as u32,
            point,
            root: root_id,
            local: objects.get(idx).map_or(0, |o| o.key.local_id),
            face_detail,
        }
    }

    /// Drawing order of two rigged meshes of one skeleton: the details of
    /// the face first, then the last attachment point first, on one point
    /// the last attached first, the prims of a linkset in turn.
    ///
    /// The details of the face first is a deliberate difference from the
    /// Legacy Viewer (attachment order, LLVOAvatar::idleUpdateMisc
    /// `draw_order`, then LLDrawPoolAlpha::forwardRender(true) writing
    /// depth): blended eyelashes worn after a mesh hair were drawn after it
    /// and behind its strands, and every strand from 1/255 hid them, so
    /// that they vanished wherever they met the hair, the skin showing
    /// through its soft strands instead (#2121; with the lashes in Masking
    /// they were drawn before it and looked right, but jagged). Drawn
    /// first and writing their depth for the hair only where nearly opaque
    /// (`quiet_runs`), the hair blends over them as over the skin.
    fn draw_cmp(&self, other: &RigOrder) -> Ordering {
        other
            .face_detail
            .cmp(&self.face_detail)
            .then(other.point.cmp(&self.point))
            .then(other.root.cmp(&self.root))
            .then(self.local.cmp(&other.local))
    }
}

/// Rigged faces of one skeleton in its order, the skeletons apart.
fn rig_cmp(a: Option<RigOrder>, b: Option<RigOrder>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => a.skeleton.cmp(&b.skeleton).then(a.draw_cmp(&b)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// One blended face of the frame.
#[derive(Clone, Copy, Debug)]
pub struct BlendEntry {
    /// Nonrigged: projected face depth, with the Legacy bounds bias. Rigged:
    /// distance to its skeleton, retaining attachment order. The comparison
    /// switch keeps object-centre distances for all nonrigged entries.
    pub distance: f32,
    pub cmd: DrawCmd,
    /// The face has glow (drawn into the glow right after it).
    pub glow: bool,
    /// glTF doubleSided, retained alongside the face through sorting.
    pub double_sided: bool,
    /// The face belongs to a rigged mesh.
    pub rigged: bool,
    /// Its object (index in the scene's slab), used to break equal-depth
    /// ties and retain a rigged object's face order.
    pub object: u32,
    /// Its face (texture entry) in the object.
    pub face: u8,
    /// A rigged mesh: its place among those of its skeleton.
    pub rig: Option<RigOrder>,
}

/// The order of the blended faces is the user's setting
/// (`Settings::blend_order`, `set_user`): the exact one, or the sorted one
/// (`Layers`). AURORA_RIGGED_BLEND, when set, names it instead: `layers`
/// (or any other word), the rigged faces apart, object by object
/// in their order what is at least half covered writing its depth as it is
/// drawn, then the fainter texels, then their depth from 1/255, into a copy
/// of the scene depth (`RiggedBlendDepth::Layers`, #1300); `split`, as
/// #1024: the fainter texels writing no depth (`RiggedBlendDepth::Split`);
/// `runs`, as #966: their depth
/// where nearly opaque before their colour, then run by run (`rig_runs`)
/// their colour and their depth where half covered;
/// `copy`, as #948: from 1/255 as they are drawn into a copy of the scene
/// depth, into the scene depth where half covered; `depth05`, as before
/// #948: their depth where half covered before their colour (#556);
/// `write`, from 1/255 into the scene depth as the Legacy Viewer (#499);
/// `sorted`, sorted with the others and drawn without depth, as before
/// #499; `alt`, `split` one second in three (`xmode=old` on the profile
/// lines), `layers` the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Layers,
    Split,
    Runs,
    Copy,
    Depth05,
    Write,
    Sorted,
    Alternate,
    /// `exact`: every blended face, rigged or not, composed in the true
    /// order of its fragments at each pixel (`RiggedBlendDepth::Exact`).
    Exact,
    /// `exact-alt`: `layers` one second in three, `exact` the others.
    ExactAlternate,
}

pub fn mode() -> Mode {
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("AURORA_RIGGED_BLEND").as_deref().map(str::trim) {
        Ok("exact") => Mode::Exact,
        Ok("exact-alt") => Mode::ExactAlternate,
        Ok("split") => Mode::Split,
        Ok("runs") => Mode::Runs,
        Ok("copy") => Mode::Copy,
        Ok("depth05") => Mode::Depth05,
        Ok("write") => Mode::Write,
        Ok("sorted") => Mode::Sorted,
        Ok("alt") => Mode::Alternate,
        _ => Mode::Layers,
    })
}

/// Whether AURORA_RIGGED_BLEND names an order: the user's setting then
/// gives way to it.
fn mode_named() -> bool {
    static NAMED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *NAMED.get_or_init(|| std::env::var("AURORA_RIGGED_BLEND").is_ok_and(|v| !v.trim().is_empty()))
}

/// The user's order of the blended faces (`Settings::blend_order`): 0
/// sorted, 1 to 4 the exact order from its lightest precision to its finest,
/// 5 the stochastic transparency (aurora-render oit_stochastic.rs), which
/// draws the faces of the sorted order's lists.
static USER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Whether the renderer can draw the exact order now: not under MSAA, nor
/// on a device without the depth test before the shader. The faces are then
/// sorted, as the Standard choice of the setting.
static EXACT_AVAILABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether the device can draw the exact order at all, whatever the
/// anti-aliasing (not Metal: `Renderer::blend_exact_supported`).
static EXACT_SUPPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// The device can draw the exact order, the anti-aliasing allowing.
pub fn exact_supported() -> bool {
    EXACT_SUPPORTED.load(std::sync::atomic::Ordering::Relaxed)
}

/// The video memory has no room for the exact order: the faces are sorted
/// until it has ([`exact_held`]).
static EXACT_REFUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Every frame, with [`set_user`]: `RenderStats::blend_exact_refused`.
pub fn set_exact_refused(refused: bool) {
    EXACT_REFUSED.store(refused, std::sync::atomic::Ordering::Relaxed);
}

/// Every frame, before the lists are made: the user's setting (the photo
/// window's while it is open, `snapshot::light::drawn_order`), whether the
/// device can draw the exact order, and whether MSAA, which cannot, is on.
pub fn set_user(level: u8, exact_supported: bool, msaa: bool) {
    let exact_available = exact_supported && !msaa;
    EXACT_SUPPORTED.store(exact_supported, std::sync::atomic::Ordering::Relaxed);
    USER.store(level, std::sync::atomic::Ordering::Relaxed);
    EXACT_AVAILABLE.store(exact_available, std::sync::atomic::Ordering::Relaxed);
}

/// From which alpha the exact order composes a fragment in its exact place
/// (`BlendPrecision`): the level of the user's setting, every layer from
/// 3 % of alpha when the setting asks for the sorted order and
/// AURORA_RIGGED_BLEND for the exact one.
pub fn precision() -> aurora_render::BlendPrecision {
    precision_at(USER.load(std::sync::atomic::Ordering::Relaxed))
}

/// The precision of a level of the user's setting.
fn precision_at(level: u8) -> aurora_render::BlendPrecision {
    match level {
        1 => aurora_render::BlendPrecision::Fast,
        2 => aurora_render::BlendPrecision::Balanced,
        3 => aurora_render::BlendPrecision::High,
        _ => aurora_render::BlendPrecision::Full,
    }
}

/// With `alt`: the current second draws as `split`.
static OLD_NOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_old_now(old: bool) {
    OLD_NOW.store(old, std::sync::atomic::Ordering::Relaxed);
}

/// Whether this frame draws the rigged faces apart, writing depth.
pub fn rigged_apart() -> bool {
    mode() != Mode::Sorted
}

/// How the rigged faces write their depth this frame (see the module).
pub fn depth_mode() -> RiggedBlendDepth {
    drawable(asked_mode(), !EXACT_REFUSED.load(std::sync::atomic::Ordering::Relaxed))
}

/// The exact order is the one to draw, but for the video memory
/// (`DrawLists::blend_exact_held`).
pub fn exact_held() -> bool {
    asked_mode() == RiggedBlendDepth::Exact && depth_mode() != RiggedBlendDepth::Exact
}

/// The order asked, where the renderer can draw it.
fn asked_mode() -> RiggedBlendDepth {
    use std::sync::atomic::Ordering::Relaxed;
    let mode = chosen_mode(mode(), mode_named(), USER.load(Relaxed));
    drawable(depth_mode_in(mode, OLD_NOW.load(Relaxed)), EXACT_AVAILABLE.load(Relaxed))
}

/// The order of this run: the one AURORA_RIGGED_BLEND names, else the exact
/// order when the user's setting asks for it.
fn chosen_mode(mode: Mode, named: bool, user: u8) -> Mode {
    if !named && (1..=4).contains(&user) { Mode::Exact } else { mode }
}

/// The exact order where it cannot be drawn: the sorted one.
fn drawable(depth: RiggedBlendDepth, exact_available: bool) -> RiggedBlendDepth {
    match depth {
        RiggedBlendDepth::Exact if !exact_available => RiggedBlendDepth::Layers,
        depth => depth,
    }
}

fn depth_mode_in(mode: Mode, old_now: bool) -> RiggedBlendDepth {
    match mode {
        Mode::Layers => RiggedBlendDepth::Layers,
        Mode::Split => RiggedBlendDepth::Split,
        Mode::Runs => RiggedBlendDepth::Runs,
        Mode::Copy => RiggedBlendDepth::Layered,
        Mode::Depth05 => RiggedBlendDepth::HalfCovered,
        Mode::Write | Mode::Sorted => RiggedBlendDepth::Write,
        Mode::Alternate if old_now => RiggedBlendDepth::Split,
        Mode::Alternate => RiggedBlendDepth::Layers,
        Mode::ExactAlternate if old_now => RiggedBlendDepth::Layers,
        Mode::Exact | Mode::ExactAlternate => RiggedBlendDepth::Exact,
    }
}

fn draw_order(a: &BlendEntry, b: &BlendEntry, rigged_apart: bool) -> Ordering {
    let group = |e: &BlendEntry| !(rigged_apart && e.rigged);
    group(a)
        .cmp(&group(b))
        .then(b.distance.total_cmp(&a.distance))
        .then(rig_cmp(a.rig, b.rig))
        .then(a.object.cmp(&b.object))
        .then(a.face.cmp(&b.face))
        .then(a.cmd.first_index.cmp(&b.cmd.first_index))
        .then(a.cmd.record.cmp(&b.cmd.record))
}

// Sort the leading fields of each entry as one integer. Its low 21 bits
// carry the original index, so the entries themselves need only move
// once. Larger lists keep the comparison sort.
const INDEX_BITS: usize = 21;

/// In order: the group, descending distance, then either a rig's
/// skeleton, face detail, attachment point and root, or an ordinary
/// face's object, face number and first index. A missing rig comes last
/// at equal distance. The rest of the comparison is only needed on ties.
fn order_key(entry: &BlendEntry, index: usize, rigged_apart: bool) -> u128 {
    let group = !(rigged_apart && entry.rigged);
    // Descending f32::total_cmp, including signed zeros and NaNs.
    let bits = entry.distance.to_bits();
    let depth = if entry.distance.is_sign_negative() {
        bits
    } else {
        bits ^ 0x7fff_ffff
    };
    // The high 33 bits hold the group and distance. Bit 94 marks a
    // missing rig. Each branch uses at most 73 further bits.
    let head = (u128::from(group) << 127) | (u128::from(depth) << 95);
    let tail = match entry.rig {
        Some(r) => {
            (u128::from(r.skeleton) << 62)
                | (u128::from(!r.face_detail) << 61)
                | (u128::from(!r.point) << 53)
                | (u128::from(!r.root) << INDEX_BITS)
        }
        None => {
            (1u128 << 94) | (u128::from(entry.object) << 62) | (u128::from(entry.face) << 54) | (u128::from(entry.cmd.first_index) << 22)
        }
    };
    head | tail | index as u128
}

/// False leaves the input in its original order, for the regular sort.
fn sort_keys(entries: &mut [BlendEntry], rigged_apart: bool) -> bool {
    if !(128..=1 << INDEX_BITS).contains(&entries.len()) {
        return false;
    }
    let compare = |a: &BlendEntry, b: &BlendEntry| draw_order(a, b, rigged_apart);
    // A single linkset can share one prefix throughout. Use the plain
    // comparison sort when both ends already have that prefix.
    if order_key(&entries[0], 0, rigged_apart) == order_key(&entries[entries.len() - 1], 0, rigged_apart) {
        return false;
    }
    if entries.is_sorted_by(|a, b| compare(a, b).is_lt()) {
        return true;
    }
    if entries.is_sorted_by(|a, b| compare(a, b).is_gt()) {
        entries.reverse();
        return true;
    }
    let mut keys = Vec::new();
    if keys.try_reserve_exact(entries.len()).is_err() {
        return false;
    }
    keys.extend(entries.iter().enumerate().map(|(i, e)| order_key(e, i, rigged_apart)));
    keys.sort_unstable();

    let same = |a: &u128, b: &u128| a >> INDEX_BITS == b >> INDEX_BITS;
    let source = |key: u128| key as usize & ((1 << INDEX_BITS) - 1);
    let by_entry = |a: &u128, b: &u128| compare(&entries[source(*a)], &entries[source(*b)]);
    for run in keys.chunk_by_mut(same) {
        if run.len() > 1 && !run.is_sorted_by(|a, b| by_entry(a, b).is_lt()) {
            run.sort_unstable_by(by_entry);
            // Equal even down to the record: preserve the old unstable
            // sort's tie order by giving it exactly the original input.
            if !run.is_sorted_by(|a, b| by_entry(a, b).is_lt()) {
                return false;
            }
        }
    }
    // The source indices are a permutation. Follow each cycle, marking
    // positions already filled as their own source.
    for i in 0..keys.len() {
        if source(keys[i]) == i {
            continue;
        }
        let first = entries[i];
        let mut at = i;
        loop {
            let from = source(keys[at]);
            keys[at] = at as u128;
            if from == i {
                entries[at] = first;
                break;
            }
            entries[at] = entries[from];
            at = from;
        }
    }
    true
}

/// Sort `entries` into drawing order and return how many of them, at the
/// start, are drawn writing depth: the rigged faces, skeleton by skeleton
/// back to front, each in its `RigOrder`, then the others back to front
/// (all of them back to front, none apart, when `rigged_apart` is false).
/// Rigged faces of one object keep their own order, by face then first index;
/// objects at the same distance keep one order from frame to frame (by
/// object): the lists are gathered in parallel, in no fixed order, and an
/// unstable tie would flicker.
pub fn sort(entries: &mut [BlendEntry], rigged_apart: bool) -> usize {
    if !sort_keys(entries, rigged_apart) {
        entries.sort_unstable_by(|a, b| draw_order(a, b, rigged_apart));
    }
    if rigged_apart {
        entries.iter().take_while(|e| e.rigged).count()
    } else {
        0
    }
}

/// The entries `sort` put in order, `rigged` of them first, turned nearest
/// first in each of the two groups, for `RiggedBlendDepth::Exact`: its
/// result needs no order, but a fragment the nearer ones hide leaves as soon
/// as it finds them filed (the cut, aurora-render blend_exact.rs), as an
/// opaque face drawn after a nearer one leaves on the depth test.
pub fn nearest_first(entries: &mut [BlendEntry], rigged: usize) {
    let (first, others) = entries.split_at_mut(rigged.min(entries.len()));
    first.reverse();
    others.reverse();
}

/// The runs of the first `n` sorted entries worn on one attachment point
/// of one skeleton (an object without `rig`, alone), as their end indices
/// (`DrawLists::blend_depth_runs`). Drawn run by run, each sees the depth
/// of those drawn before it, never its own: the layers of a hair worn on
/// one point compose as the faces of one object, without hiding each other
/// by a faint edge, while a body and the hair over it, on two points, still
/// hide each other where half covered. One run per object costs a pair of
/// pipeline changes per worn mesh: about 0.3 ms more for 40 avatars of
/// 8 meshes, against 0.05 ms with one run per skeleton.
pub fn rig_runs(entries: &[BlendEntry], n: usize, out: &mut Vec<u32>) {
    out.clear();
    let entries = &entries[..n.min(entries.len())];
    let key = |e: &BlendEntry| match e.rig {
        Some(r) => (r.skeleton, r.point, u32::MAX),
        None => (u32::MAX, 0, e.object),
    };
    for (i, pair) in entries.windows(2).enumerate() {
        if key(&pair[0]) != key(&pair[1]) {
            out.push(i as u32 + 1);
        }
    }
    if !entries.is_empty() {
        out.push(entries.len() as u32);
    }
}

/// `RiggedBlendDepth::Split`: the runs of the first `n` sorted entries, as
/// their end indices (`DrawLists::blend_depth_runs`), cut between two
/// objects worn on one attachment point of one skeleton. Each run draws what
/// is half covered then its fringes before the next one, so the fringes of
/// a layer drawn first still show under the strands of the layers worn over
/// it on that point, as with the Legacy Viewer's 1/255 (#948). The objects
/// of different points share a run: a pair of pipeline changes per worn
/// mesh costs about 0.3 ms for 40 avatars of 8 layers each, and the fringes
/// of the hair then also blend over a body drawn after it. Within one run
/// the fringes come after all of its strands.
pub fn rig_objects(entries: &[BlendEntry], n: usize, out: &mut Vec<u32>) {
    out.clear();
    let entries = &entries[..n.min(entries.len())];
    let point = |e: &BlendEntry| e.rig.map(|r| (r.skeleton, r.point));
    let mut seen: Vec<(u32, u8)> = Vec::new();
    for (i, pair) in entries.windows(2).enumerate() {
        if pair[0].object == pair[1].object {
            continue;
        }
        // a new object: a cut when its point already has one in this run
        if let Some(p) = point(&pair[0]) {
            seen.push(p);
        }
        if point(&pair[1]).is_none_or(|p| seen.contains(&p)) {
            out.push(i as u32 + 1);
            seen.clear();
        }
    }
    if !entries.is_empty() {
        out.push(entries.len() as u32);
    }
}

/// `RiggedBlendDepth::Layers`: the runs of the first `n` sorted entries, one
/// per object, as their end indices (`DrawLists::blend_depth_runs`). Each
/// object's fringes write their depth after all of its colour, so that they
/// hide the objects drawn after them, whatever their point, as the Legacy
/// Viewer's 1/255 (#1300), but none of its own strands (#935).
pub fn each_object(entries: &[BlendEntry], n: usize, out: &mut Vec<u32>) {
    out.clear();
    let entries = &entries[..n.min(entries.len())];
    for (i, pair) in entries.windows(2).enumerate() {
        if pair[0].object != pair[1].object {
            out.push(i as u32 + 1);
        }
    }
    if !entries.is_empty() {
        out.push(entries.len() as u32);
    }
}

/// `RiggedBlendDepth::Layers`: of the runs `runs` (`each_object`) of the
/// sorted entries, the ends of those of a detail of the face
/// (`RigOrder::face_detail`), drawn then writing their depth on the copy
/// only where nearly opaque, before their colour
/// (`DrawLists::blend_depth_quiet`). Drawn before the hair, an eyelash card
/// would otherwise hide the strands behind it, from 1/255 its nearly empty
/// part and from one half its dense lashes, blurred into a band by the
/// mipmaps: holes and straight edges the shape of the card in the hair
/// (#2121). A lash itself, nearly opaque, still hides a strand behind it,
/// so that a lash tip in front of the hair stays crisp over it. The scene
/// depth still takes them where half covered, for what comes after.
pub fn quiet_runs(entries: &[BlendEntry], runs: &[u32], out: &mut Vec<u32>) {
    out.clear();
    out.extend(runs.iter().copied().filter(|&end| {
        end.checked_sub(1)
            .and_then(|i| entries.get(i as usize))
            .is_some_and(|e| e.rig.is_some_and(|r| r.face_detail))
    }));
}

/// Which side of the water a blended object is drawn on, by its bounding
/// sphere (centre height, radius) against `plane`, the agent region's water
/// height, given only while the camera is above it: `(after, before)` the
/// water. A group reaching above the plane goes after it
/// (POOL_ALPHA_POST_WATER), one reaching below it before
/// (POOL_ALPHA_PRE_WATER), one crossing it in both, each draw clipped to its
/// side (LLDrawPoolAlpha::renderPostDeferred, lldrawpoolalpha.cpp, and
/// waterClip in deferredUtil.glsl). Without a plane (camera under water, no
/// region) everything goes after, as before.
pub fn water_sides(center_z: f32, radius: f32, plane: Option<f32>) -> (bool, bool) {
    match plane {
        Some(h) => (center_z + radius >= h, center_z - radius < h),
        None => (true, false),
    }
}

/// Slack on a face's own height, for the rounding of its placement: a face
/// within it of the plane is drawn on both sides, each clipped to its own.
const FACE_HEIGHT_SLACK: f32 = 0.01;

/// [`water_sides`] for one face: by the height the face itself spans
/// (`(centre, half extent)`, [`FaceHeight`]) when its vertices are known,
/// within what the object's sphere allows, and by the sphere alone otherwise
/// (rigged meshes, avatars, a geometry without its vertices). An object's
/// sphere reaches under the plane long before its faces do: a wide panel
/// standing above the water was drawn a second time before it, every
/// fragment clipped. The image is the same either way, each draw being
/// clipped to its side of the plane.
pub fn water_sides_of(center_z: f32, radius: f32, face: Option<(f32, f32)>, plane: Option<f32>) -> (bool, bool) {
    let sphere = water_sides(center_z, radius, plane);
    let Some((z, half)) = face.filter(|(z, half)| z.is_finite() && half.is_finite()) else {
        return sphere;
    };
    let own = water_sides(z, half.max(0.0) + FACE_HEIGHT_SLACK, plane);
    match (sphere.0 && own.0, sphere.1 && own.1) {
        (false, false) => sphere,
        sides => sides,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_precision_of_the_exact_order_follows_the_level_of_the_setting() {
        use aurora_render::BlendPrecision::{Balanced, Fast, Full, High};
        assert_eq!([1, 2, 3, 4].map(precision_at), [Fast, Balanced, High, Full]);
        assert_eq!(precision_at(0), Full);
    }

    /// The user's setting asks for the exact order unless the variable
    /// names one; where the exact order cannot be drawn (MSAA, a device
    /// without the early depth test), the default one.
    #[test]
    fn the_users_setting_gives_way_to_the_variable_and_to_what_can_be_drawn() {
        assert_eq!(chosen_mode(Mode::Layers, false, 0), Mode::Layers);
        assert_eq!(chosen_mode(Mode::Layers, false, 1), Mode::Exact);
        assert_eq!(chosen_mode(Mode::Layers, false, 4), Mode::Exact);
        // the stochastic transparency draws the lists of the sorted order
        assert_eq!(chosen_mode(Mode::Layers, false, 5), Mode::Layers);
        assert_eq!(chosen_mode(Mode::Layers, true, 4), Mode::Layers);
        assert_eq!(chosen_mode(Mode::Split, true, 4), Mode::Split);
        assert_eq!(chosen_mode(Mode::ExactAlternate, true, 0), Mode::ExactAlternate);
        assert_eq!(drawable(RiggedBlendDepth::Exact, true), RiggedBlendDepth::Exact);
        assert_eq!(drawable(RiggedBlendDepth::Exact, false), RiggedBlendDepth::Layers);
        assert_eq!(drawable(RiggedBlendDepth::Split, false), RiggedBlendDepth::Split);
    }

    #[test]
    fn nonrigged_faces_reverse_order_when_seen_from_the_other_side() {
        let bounds: Vec<_> = [0.0, 0.3, 0.6]
            .into_iter()
            .map(|y| FaceBounds {
                center: Vec3::new(0.0, y, 0.0),
                half: Vec3::new(1.0, 0.0, 1.0),
            })
            .collect();
        for (eye, forward, expected) in [
            (Vec3::new(0.0, -3.0, 0.0), Vec3::Y, vec![2, 1, 0]),
            (Vec3::new(0.0, 3.0, 0.0), Vec3::NEG_Y, vec![0, 1, 2]),
        ] {
            let depth = FaceDepth::new(Mat4::IDENTITY, eye, forward);
            let mut entries: Vec<_> = bounds
                .iter()
                .enumerate()
                .map(|(i, &b)| BlendEntry {
                    distance: depth.of(b),
                    object: 1,
                    face: i as u8,
                    ..entry(i as u32, 3.0, false)
                })
                .collect();
            sort(&mut entries, true);
            assert_eq!(records(&entries), expected);
        }
    }

    #[test]
    fn a_face_is_filed_at_its_own_depth_unless_its_mesh_is_rigged() {
        // an impostor's picture, taken along +X from 2.4 m before the
        // avatar: a layer centred straight ahead, 2.6 m deep, and one
        // centred a metre aside, 2.5 m deep, which is nearer in the picture
        // though its centre is farther from the eye
        let (eye, forward) = (Vec3::new(-2.4, 0.0, 0.0), Vec3::X);
        let (ahead, aside) = (Vec3::new(0.2, 0.0, 0.0), Vec3::new(0.1, 1.0, 0.0));
        let by_centre = |center: Vec3| filed_at(eye, forward, false, (center - eye).length(), || None, center);
        assert!((by_centre(ahead) - 2.6).abs() < 1e-6);
        assert!((by_centre(aside) - 2.5).abs() < 1e-6);
        assert!(by_centre(aside) < by_centre(ahead), "the nearer layer is drawn last");
        // its own depth where its bounds are known
        assert_eq!(filed_at(eye, forward, false, 9.0, || Some(1.25), ahead), 1.25);
        // a rigged mesh's faces, and every face with face sorting off: the
        // distance of the whole, whatever the face's own
        assert_eq!(filed_at(eye, forward, true, 9.0, || Some(1.25), ahead), 9.0);
    }

    #[test]
    fn face_depth_matches_legacy_world_bounds_after_rotation_scale_and_anchor() {
        let local = FaceBounds::of(&[[-0.3, -0.5, -1.0], [0.7, 0.2, 0.9]]);
        let model = Mat4::from_rotation_z(0.7)
            * Mat4::from_scale_rotation_translation(
                Vec3::new(-2.0, 0.3, 1.5),
                glam::Quat::from_rotation_x(0.4),
                Vec3::new(4.0, -3.0, 2.0),
            );
        let eye = Vec3::new(1.0, -7.0, 5.0);
        let forward = Vec3::new(0.3, 1.0, -0.2).normalize();
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for x in [-1.0, 1.0] {
            for y in [-1.0, 1.0] {
                for z in [-1.0, 1.0] {
                    let p = model.transform_point3(local.center + local.half * Vec3::new(x, y, z));
                    min = min.min(p);
                    max = max.max(p);
                }
            }
        }
        let legacy = ((min + max) * 0.5 - eye - (max - min) * 0.25 * forward).dot(forward);
        assert!((FaceDepth::new(model, eye, forward).of(local) - legacy).abs() < 1e-5);
    }

    #[test]
    fn alpha_sort_uses_view_depth_instead_of_radial_distance() {
        let depth = FaceDepth::new(Mat4::IDENTITY, Vec3::ZERO, Vec3::Y);
        let side = FaceBounds {
            center: Vec3::new(10.0, 2.0, 0.0),
            half: Vec3::ZERO,
        };
        let back = FaceBounds {
            center: Vec3::new(0.0, 3.0, 0.0),
            half: Vec3::ZERO,
        };
        assert!(side.center.length() > back.center.length());
        assert!(depth.of(side) < depth.of(back));
    }

    fn entry(record: u32, distance: f32, rigged: bool) -> BlendEntry {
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
            rigged,
            object: record,
            face: 0,
            rig: None,
        }
    }

    /// A rigged mesh worn by `skeleton`: the root of its linkset, on
    /// `point`, has the local id `root`.
    fn worn(object: u32, distance: f32, skeleton: u32, point: u8, root: u32, local: u32) -> BlendEntry {
        BlendEntry {
            rig: Some(RigOrder {
                skeleton,
                point,
                root,
                local,
                face_detail: false,
            }),
            ..entry(object, distance, true)
        }
    }

    /// `worn`, a detail of the face (eyelashes, brows).
    fn worn_face(object: u32, distance: f32, skeleton: u32, point: u8, root: u32, local: u32) -> BlendEntry {
        let mut e = worn(object, distance, skeleton, point, root, local);
        if let Some(r) = &mut e.rig {
            r.face_detail = true;
        }
        e
    }

    /// A face of `object`, its record given by the allocator in any order.
    fn face(object: u32, face: u8, record: u32, first_index: u32) -> BlendEntry {
        BlendEntry {
            object,
            face,
            cmd: DrawCmd {
                first_index,
                ..entry(record, 3.0, true).cmd
            },
            ..entry(record, 3.0, true)
        }
    }

    fn records(e: &[BlendEntry]) -> Vec<u32> {
        e.iter().map(|e| e.cmd.record).collect()
    }

    #[test]
    fn large_transparent_lists_preserve_rig_and_face_order() {
        let depths = [0.0, -0.0, 3.0, -5.0, f32::INFINITY, f32::NEG_INFINITY, f32::NAN, -f32::NAN];
        let entries: Vec<_> = (0..513u32)
            .map(|i| {
                let k = i.wrapping_mul(0x9e37_79b9);
                let mut e = entry(i, depths[(k % 8) as usize], k & 16 != 0);
                e.object = k % 5;
                e.face = (k % 3) as u8;
                e.cmd.first_index = k % 7;
                if k & 32 != 0 {
                    e.rig = Some(RigOrder {
                        skeleton: if k & 64 != 0 { u32::MAX } else { 0 },
                        point: if k & 128 != 0 { 0 } else { 255 },
                        face_detail: k & 256 != 0,
                        root: k % 2,
                        local: !k,
                    });
                }
                e
            })
            .collect();
        for apart in [false, true] {
            let mut reference = entries.clone();
            reference.sort_unstable_by(|a, b| draw_order(a, b, apart));
            let mut got = entries.clone();
            assert!(sort_keys(&mut got, apart));
            assert_eq!(records(&got), records(&reference));
            got.reverse();
            let rigged = sort(&mut got, apart);
            assert_eq!(records(&got), records(&reference));
            assert_eq!(rigged, reference.iter().take_while(|e| apart && e.rigged).count());

            // A tie even on the last field must return the original input
            // untouched for the comparison sort.
            let mut tied = entries.clone();
            tied[0].cmd.base_vertex = 1;
            tied[511] = tied[0];
            tied[511].cmd.base_vertex = 2;
            let order = |e: &[BlendEntry]| e.iter().map(|f| (f.cmd.record, f.cmd.base_vertex)).collect::<Vec<_>>();
            let before = order(&tied);
            assert!(!sort_keys(&mut tied, apart));
            assert_eq!(order(&tied), before);
        }
    }

    #[test]
    fn blended_material_sidedness_follows_faces_without_changing_sort_order() {
        let mut faces = [entry(1, 2.0, false), entry(2, 3.0, false), entry(3, 1.0, false)];
        faces[1].double_sided = true;
        faces[2].double_sided = true;
        sort(&mut faces, false);
        assert_eq!(records(&faces), [2, 1, 3]);
        assert_eq!(faces.map(|face| face.double_sided), [true, false, true]);
    }

    /// Mesh hair centred on the head (farther) and eyelashes in front of the
    /// face (nearer), both rigged, with a window and a particle-like card of
    /// the scene: the rigged faces first, back to front, then the others.
    #[test]
    fn rigged_faces_come_first_back_to_front_then_the_others() {
        let mut e = [
            entry(1, 5.0, false), // window
            entry(2, 3.10, true), // eyelashes
            entry(3, 9.0, false), // glass far away
            entry(4, 3.20, true), // hair
        ];
        assert_eq!(sort(&mut e, true), 2);
        assert_eq!(records(&e), [4, 2, 3, 1]);
    }

    /// By default the rigged faces draw what is half covered, then their
    /// fringes, then the fringes' depth (#1300); the old seconds of `alt`
    /// draw as `split` (#935, fringes without depth), `depth05`
    /// as #556 did, `write` and `sorted` write from 1/255.
    #[test]
    fn rigged_depth_mode_follows_the_variable() {
        assert_eq!(depth_mode_in(Mode::Layers, false), RiggedBlendDepth::Layers);
        assert_eq!(depth_mode_in(Mode::Split, false), RiggedBlendDepth::Split);
        assert_eq!(depth_mode_in(Mode::Runs, false), RiggedBlendDepth::Runs);
        assert_eq!(depth_mode_in(Mode::Copy, false), RiggedBlendDepth::Layered);
        assert_eq!(depth_mode_in(Mode::Depth05, false), RiggedBlendDepth::HalfCovered);
        assert_eq!(depth_mode_in(Mode::Write, false), RiggedBlendDepth::Write);
        assert_eq!(depth_mode_in(Mode::Sorted, false), RiggedBlendDepth::Write);
        assert_eq!(depth_mode_in(Mode::Alternate, false), RiggedBlendDepth::Layers);
        assert_eq!(depth_mode_in(Mode::Alternate, true), RiggedBlendDepth::Split);
        assert_eq!(depth_mode_in(Mode::Exact, false), RiggedBlendDepth::Exact);
        assert_eq!(depth_mode_in(Mode::Exact, true), RiggedBlendDepth::Exact);
        // against the default, one second in three
        assert_eq!(depth_mode_in(Mode::ExactAlternate, false), RiggedBlendDepth::Exact);
        assert_eq!(depth_mode_in(Mode::ExactAlternate, true), RiggedBlendDepth::Layers);
    }

    #[test]
    fn sorted_mode_keeps_one_back_to_front_list_without_depth() {
        let mut e = [
            entry(1, 5.0, false),
            entry(2, 3.10, true),
            entry(3, 9.0, false),
            entry(4, 3.20, true),
        ];
        assert_eq!(sort(&mut e, false), 0);
        assert_eq!(records(&e), [3, 1, 4, 2]);
    }

    /// Objects at the same distance: their order must not depend on the
    /// order they were gathered in.
    #[test]
    fn faces_at_the_same_distance_keep_a_fixed_order() {
        let mut a = [entry(9, 3.0, true), entry(4, 3.0, true), entry(7, 3.0, true), entry(5, 6.0, false)];
        let mut b = [entry(7, 3.0, true), entry(5, 6.0, false), entry(9, 3.0, true), entry(4, 3.0, true)];
        assert_eq!(sort(&mut a, true), 3);
        assert_eq!(sort(&mut b, true), 3);
        assert_eq!(records(&a), [4, 7, 9, 5]);
        assert_eq!(records(&a), records(&b));
    }

    /// One mesh hair, its inner layer on face 0 and its outer layers on
    /// faces 1 and 2, the outer one split in two draws: drawn in that order
    /// whatever records the allocator gave the faces (a freed slot is
    /// reused), as the Legacy Viewer keeps the faces' order (#935).
    #[test]
    fn the_faces_of_one_object_keep_their_creators_order() {
        let mut e = [
            face(12, 2, 3, 600), // outer layer, second draw
            face(12, 1, 40, 0),  // middle layer
            face(12, 2, 3, 0),   // outer layer, first draw
            face(12, 0, 77, 0),  // inner layer
        ];
        assert_eq!(sort(&mut e, true), 4);
        let order: Vec<(u8, u32)> = e.iter().map(|e| (e.face, e.cmd.first_index)).collect();
        assert_eq!(order, [(0, 0), (1, 0), (2, 0), (2, 600)]);
    }

    /// Two avatars and a window. The nearer avatar wears a mesh body on its
    /// pelvis, a two-prim mesh hair on its skull and eyelashes attached to
    /// the skull after the hair: its rigged meshes keep the Legacy Viewer's
    /// order whatever their own distances (the last point first, on one
    /// point the last attached first, the prims of a linkset in turn),
    /// after the farther avatar's, and before the window.
    #[test]
    fn a_skeletons_rigged_meshes_come_in_the_legacy_viewers_attachment_order() {
        const PELVIS: u8 = 1;
        const SKULL: u8 = 2;
        let mut e = [
            entry(1, 4.0, false),               // window
            worn(10, 3.0, 7, PELVIS, 400, 400), // body
            worn(11, 3.0, 7, SKULL, 500, 501),  // hair, second prim
            worn(12, 3.0, 7, SKULL, 500, 500),  // hair, root prim
            worn(13, 3.0, 7, SKULL, 520, 520),  // eyelashes, attached later
            worn(20, 6.0, 9, SKULL, 300, 300),  // the farther avatar's hair
        ];
        assert_eq!(sort(&mut e, true), 5);
        assert_eq!(records(&e), [20, 13, 12, 11, 10, 1]);
    }

    /// Layers of hair worn as separate meshes on one point: the one
    /// attached last is drawn first, as the Legacy Viewer does, so a hair
    /// made for it (its inner layer attached last) is drawn inside out.
    #[test]
    fn layers_worn_on_one_point_come_last_attached_first() {
        let mut e: Vec<BlendEntry> = (0..4).map(|layer| worn(30 + layer, 2.0, 5, 16, 900 - layer, 900 - layer)).collect();
        e.reverse();
        assert_eq!(sort(&mut e, true), 4);
        assert_eq!(records(&e), [30, 31, 32, 33]);
    }

    /// Without a skeleton order, one run per object (three faces of one,
    /// then two objects), the faces after the rigged ones left out.
    #[test]
    fn rig_runs_split_objects_without_a_skeleton_one_by_one() {
        let mut e = [
            face(12, 0, 1, 0),
            face(12, 1, 2, 0),
            face(12, 2, 3, 0),
            face(13, 0, 4, 0),
            face(14, 0, 5, 0),
            entry(9, 1.0, false),
        ];
        let n = sort(&mut e, true);
        let mut runs = Vec::new();
        rig_runs(&e, n, &mut runs);
        assert_eq!(runs, [3, 4, 5]);
        rig_runs(&e, 0, &mut runs);
        assert!(runs.is_empty());
    }

    /// One avatar: two hair layers and eyelashes on the skull, a body on
    /// the pelvis; a farther avatar's hair. One run per point of each
    /// skeleton: the farther hair, then the skull's three meshes together,
    /// then the body.
    #[test]
    fn rig_runs_group_the_meshes_worn_on_one_point() {
        const PELVIS: u8 = 1;
        const SKULL: u8 = 2;
        let mut e = [
            worn(10, 3.0, 7, PELVIS, 400, 400), // body
            worn(11, 3.0, 7, SKULL, 500, 500),  // hair, outer layer
            worn(12, 3.0, 7, SKULL, 510, 510),  // hair, inner layer
            worn(13, 3.0, 7, SKULL, 520, 520),  // eyelashes
            worn(20, 6.0, 9, SKULL, 300, 300),  // the farther avatar's hair
        ];
        let n = sort(&mut e, true);
        assert_eq!(records(&e), [20, 13, 12, 11, 10]);
        let mut runs = Vec::new();
        rig_runs(&e, n, &mut runs);
        assert_eq!(runs, [1, 4, 5]);
    }

    /// `Split`: a cut before each mesh worn on a point that already has one
    /// in the run (the skull's eyelashes, inner and outer hair layers one by
    /// one), none between points: the farther avatar's hair and the
    /// eyelashes share a run, the outer layer and the body another.
    #[test]
    fn rig_objects_cut_only_between_the_meshes_of_one_point() {
        const PELVIS: u8 = 1;
        const SKULL: u8 = 2;
        let mut e = [
            worn(10, 3.0, 7, PELVIS, 400, 400), // body
            worn(11, 3.0, 7, SKULL, 500, 500),  // hair, outer layer
            worn(12, 3.0, 7, SKULL, 510, 510),  // hair, inner layer
            worn(13, 3.0, 7, SKULL, 520, 520),  // eyelashes
            worn(20, 6.0, 9, SKULL, 300, 300),  // the farther avatar's hair
            entry(9, 1.0, false),
        ];
        let n = sort(&mut e, true);
        assert_eq!(records(&e), [20, 13, 12, 11, 10, 9]);
        let mut runs = Vec::new();
        rig_objects(&e, n, &mut runs);
        assert_eq!(runs, [2, 3, 5]);
        // the faces of one object stay together
        let mut faces = [face(12, 0, 1, 0), face(12, 1, 2, 0), face(13, 0, 3, 0)];
        let n = sort(&mut faces, true);
        rig_objects(&faces, n, &mut runs);
        assert_eq!(runs, [2, 3]);
        rig_objects(&e, 0, &mut runs);
        assert!(runs.is_empty());
    }

    /// `Layers` (#1300): every object its own run, whatever its point, so
    /// that a sheer dress hides a body add-on drawn after it with its
    /// fringes too; the faces of one object stay together.
    #[test]
    fn each_object_cuts_between_every_object() {
        const CHEST: u8 = 1;
        const SKULL: u8 = 2;
        let mut e = [
            worn(10, 3.0, 7, CHEST, 400, 400), // body add-on
            worn(11, 3.0, 7, SKULL, 500, 500), // sheer dress
            worn(20, 6.0, 9, SKULL, 300, 300), // the farther avatar's hair
            entry(9, 1.0, false),
        ];
        let n = sort(&mut e, true);
        assert_eq!(records(&e), [20, 11, 10, 9]);
        let mut runs = Vec::new();
        each_object(&e, n, &mut runs);
        assert_eq!(runs, [1, 2, 3]);
        let mut faces = [face(12, 0, 1, 0), face(12, 1, 2, 0), face(13, 0, 3, 0)];
        let n = sort(&mut faces, true);
        each_object(&faces, n, &mut runs);
        assert_eq!(runs, [2, 3]);
        each_object(&e, 0, &mut runs);
        assert!(runs.is_empty());
    }

    /// #2121: eyelashes and brows, weighted to the face's joints only, are
    /// drawn before the other rigged meshes of their avatar whatever their
    /// point and attachment order; the others keep the Legacy Viewer's
    /// order, and another avatar's meshes stay apart.
    #[test]
    fn face_details_come_first_in_their_skeleton() {
        const CHEST: u8 = 1;
        const SKULL: u8 = 2;
        const NOSE: u8 = 17;
        let mut e = [
            worn(10, 3.0, 7, SKULL, 500, 500),      // hair, attached last
            worn_face(11, 3.0, 7, SKULL, 400, 400), // lashes, attached before it
            worn(12, 3.0, 7, NOSE, 300, 300),       // a nose ring, a later point
            worn_face(13, 3.0, 7, CHEST, 450, 450), // brows on an odd point
            worn(14, 3.0, 7, CHEST, 200, 200),      // a body add-on
            worn(20, 6.0, 9, SKULL, 100, 100),      // the farther avatar's hair
            worn_face(21, 6.0, 9, SKULL, 50, 50),   // and its lashes
        ];
        let n = sort(&mut e, true);
        assert_eq!(n, 7);
        assert_eq!(records(&e), [21, 20, 11, 13, 12, 10, 14]);
        let mut runs = Vec::new();
        each_object(&e, n, &mut runs);
        let mut quiet = Vec::new();
        quiet_runs(&e, &runs, &mut quiet);
        assert_eq!(quiet, [1, 3, 4]);
    }

    #[test]
    fn face_detail_takes_meshes_moved_by_the_face_alone() {
        assert!(face_detail(["mHead", "mFaceEyeLidUpperLeft", "mFaceEyeLidUpperRight"]));
        assert!(face_detail(["mFaceEyebrowInnerLeft"]));
        assert!(face_detail(["mEyeLeft", "mSkull"]));
        assert!(!face_detail(["mHead"]), "a short hair or a hat");
        assert!(!face_detail(["mHead", "mNeck", "mFaceJaw"]), "a mesh head");
        assert!(!face_detail(["mHead", "mHairBack", "mFaceForeheadCenter"]), "a hair");
        assert!(!face_detail(std::iter::empty()));
    }

    #[test]
    fn no_rigged_face_means_nothing_drawn_with_depth() {
        let mut e = [entry(1, 2.0, false), entry(2, 4.0, false)];
        assert_eq!(sort(&mut e, true), 0);
        assert_eq!(records(&e), [2, 1]);
    }

    #[test]
    fn water_sides_follow_the_legacy_pools() {
        let h = Some(20.0);
        assert_eq!(water_sides(30.0, 2.0, h), (true, false), "above: after the water only");
        assert_eq!(water_sides(10.0, 2.0, h), (false, true), "below: before the water only");
        assert_eq!(water_sides(20.5, 2.0, h), (true, true), "crossing: both, clipped");
        assert_eq!(water_sides(10.0, 2.0, None), (true, false), "camera under water: as before");
    }

    /// A face is sorted by its own height where it is known: an object whose
    /// sphere dips under the water does not send its faces above it before
    /// the water.
    #[test]
    fn a_face_above_the_water_is_not_drawn_before_it_for_its_objects_sphere() {
        let h = Some(20.0);
        // a wide panel standing on the shore: sphere of 15 m centred at 30 m
        assert_eq!(water_sides(30.0, 15.0, h), (true, true), "by the sphere: both sides");
        assert_eq!(
            water_sides_of(30.0, 15.0, Some((30.0, 4.0)), h),
            (true, false),
            "by its height: after only"
        );
        assert_eq!(
            water_sides_of(30.0, 15.0, Some((12.0, 2.0)), h),
            (false, true),
            "a face of it under the water"
        );
        assert_eq!(
            water_sides_of(30.0, 15.0, Some((20.5, 2.0)), h),
            (true, true),
            "a face crossing the plane"
        );
        // within the rounding of the placement: both sides, clipped
        assert_eq!(water_sides_of(30.0, 15.0, Some((22.005, 2.0)), h), (true, true));
        assert_eq!(water_sides_of(30.0, 15.0, Some((22.02, 2.0)), h), (true, false));
        // no vertices known, or a height that is not a number: the sphere
        assert_eq!(water_sides_of(30.0, 15.0, None, h), (true, true));
        assert_eq!(water_sides_of(30.0, 15.0, Some((f32::NAN, 1.0)), h), (true, true));
        assert_eq!(water_sides_of(30.0, 15.0, Some((30.0, f32::INFINITY)), h), (true, true));
        // a height that contradicts the sphere never drops the face
        assert_eq!(water_sides_of(30.0, 2.0, Some((10.0, 1.0)), h), (true, false));
        assert_eq!(
            water_sides_of(30.0, 15.0, Some((30.0, 4.0)), None),
            (true, false),
            "camera under water"
        );
    }

    #[test]
    fn a_faces_height_follows_its_placement() {
        let bounds = FaceBounds {
            center: Vec3::new(1.0, 0.0, 0.5),
            half: Vec3::new(2.0, 0.1, 0.25),
        };
        // upright: the local Z extent, scaled and raised
        let upright = Mat4::from_scale_rotation_translation(Vec3::new(1.0, 1.0, 4.0), glam::Quat::IDENTITY, Vec3::new(0.0, 0.0, 30.0));
        let (z, half) = FaceHeight::new(upright).of(bounds);
        assert!((z - 32.0).abs() < 1e-4 && (half - 1.0).abs() < 1e-4, "{z} {half}");
        // laid on its side: the local X extent becomes the height
        let side = Mat4::from_rotation_translation(glam::Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2), Vec3::new(0.0, 0.0, 30.0));
        let (z, half) = FaceHeight::new(side).of(bounds);
        assert!((z - 31.0).abs() < 1e-4 && (half - 2.0).abs() < 1e-3, "{z} {half}");
    }
}
