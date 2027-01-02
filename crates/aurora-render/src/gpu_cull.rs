// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llvoavatar.cpp, newview/llvoavatar.h, newview/pipeline.cpp,
//   newview/pipeline.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/character/avatar_lad.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! GPU-driven draw lists (shaders/cull.wgsl).
//!
//! The scene keeps two tables on the GPU, updated only when something
//! changes: one entry per drawable face (indexed by its draw record, kept in
//! `RecordStore`) and one per object (bounding sphere, flags, avatar state).
//! Each frame a compute pass tests every face against every view of the
//! frame (main view, shadow cascades, water reflection, mirror, reflection
//! probe face) and writes the indirect draw arguments of each pass, in record
//! order, into fixed-size bins drawn with `multi_draw_indexed_indirect_count`.
//! Blended faces (sorted back to front), glow and the debug lists stay on
//! the CPU (`Scene::build_lists`), which only visits the objects that have
//! some (`ObjGpu::special`).
//!
//! The CPU path (all lists built by `Scene::build_lists`) remains when the
//! device lacks `MULTI_DRAW_INDIRECT_COUNT`, and with AURORA_CPU_CULL=1.
//!
//! Two owners: the tables are the scene's, kept by the main thread
//! ([`GpuTable`], [`CullTables`]) and written through the frame's journal;
//! the compute culling and its bins ([`GpuCull`]) are the render thread's,
//! which gets the tables' buffers and sizes with each frame packet.

use crate::compute_modules::ComputeModules;
use crate::pipeline_cache::CachedPipelines;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec3A, Vec4};

use crate::gpu_alloc::{Backoff, fallback_capacities, grow_upload_buffer, try_buffer};
use crate::shadow_cull::{SHADOW_PLANES, casts_into, merged_from_finer};
use crate::types::{
    AVATAR_SNOW, AVATAR_SNOW_MARK, AVATAR_WATER, AVATAR_WET_JOINTS, DrawIndexedIndirect, PALETTE_STRIDE, SKELETON_ANCHOR, SkinBind,
};
use crate::writes::GpuWrites;

/// `CullFace::object` / `CullObject::avatar` of nothing.
pub const NO_OBJECT: u32 = u32::MAX;

/// Pass of a face (`CullFace::bits` low bits), decided on the CPU by the
/// scene's alpha classification.
pub mod pass {
    pub const HIDDEN: u32 = 0;
    pub const OPAQUE: u32 = 1;
    pub const OPAQUE_2S: u32 = 2;
    pub const MASK: u32 = 3;
    pub const MASK_2S: u32 = 4;
    pub const BLEND: u32 = 5;
    pub const WATER_EXCLUSION: u32 = 6;
    pub const BITS: u32 = 7;
}

/// `CullFace::bits`: the object's first face (counts the visible objects).
pub const FACE_FIRST: u32 = 8;
/// System head, eyes, hair or eyelashes: hidden only in the main first-person view.
pub const FACE_FIRST_PERSON_HIDDEN: u32 = 16;
/// A face of the level an object is fading out of: the object's sphere is
/// that of its new level already.
pub const FACE_OLD_LEVEL: u32 = 32;
/// A masked or blended face whose texture animation moves what its shadow
/// lets through: drawn in a kept projector map with what moves
/// ([`stands_still`]).
pub const FACE_ANIMATED: u32 = 64;

/// `CullObject::flags`.
pub mod object_flags {
    pub const ACTIVE: u32 = 1;
    /// An avatar's own body.
    pub const AVATAR: u32 = 2;
    pub const RIGGED: u32 = 4;
    pub const HUD: u32 = 8;
    /// Avatars, their attachments and animesh: not in reflection probes.
    pub const NO_PROBE: u32 = 16;
    /// Rigged mesh posed by the GPU: its sphere is computed each frame from
    /// its joint boxes (`CullObject::boxes`) and its skeleton's palette.
    pub const POSED: u32 = 32;
    /// Attachment point marked invisible in first person by avatar_lad.xml.
    pub const FIRST_PERSON_HIDDEN: u32 = 64;
    /// Left out by a hidden rendering type (`scene::render_types`), the
    /// avatar studio, or an avatar the photo's isolation leaves out (the
    /// viewer's `snapshot::isolate`): not drawn, casting no shadow, in no
    /// reflection.
    pub const HIDDEN: u32 = 128;
    /// Physical (moves on its own): not in the rain's shelter map.
    pub const PHYSICAL: u32 = 256;
    /// A linkset the photo's isolation leaves out of the picture only
    /// (`snapshot::isolate::View::Unseen`): not in the main view, but still
    /// casting its shadow and in the reflections and probe captures, so
    /// that the subject keeps the scene's light (#2316).
    pub const UNSEEN: u32 = 512;
    /// Its sphere holds every vertex it draws. Not said of what moves its vertices or stands for more
    /// than it measured: an avatar's own body, flexible prims, plants, a mesh
    /// that a skeleton's bind shape shears. A posed mesh's holds them only
    /// while it is posed, not where `world_sphere` fell back on `sphere`.
    /// The sun's cascades leave out no other caster (shadow_occlusion.rs).
    pub const BOUNDED: u32 = 1024;
}

/// `CullObject::state` of an avatar entry, set every frame by the scene.
pub mod avatar_state {
    /// Among the nearest avatars drawn in full (else an impostor).
    pub const FULL: u32 = 1;
    /// Over the complexity limit: silhouette, attachments hidden.
    pub const TOO_COMPLEX: u32 = 2;
    /// Still loading and hidden until complete.
    pub const LOADING: u32 = 4;
}

/// Bins counted: those drawn, each with its region of arguments
/// ([`DRAWN_BINS`]), then the kept cascades' ([`BIN_KEPT`]), which only
/// count.
pub const BINS: usize = 41;
pub const DRAWN_BINS: usize = 35;
pub const BIN_WATER_EXCLUSION: usize = 29;
/// Shadow casters of the probe being captured, drawn with the alpha test.
pub const BIN_PROBE_SHADOW: usize = 30;
pub const MAIN_BINS: usize = 4;
/// Shadow casters of each cascade drawn depth only: opaque faces, which
/// `fs_shadow` never discards.
pub const BIN_SHADOW: usize = 4;
pub const BIN_REFL_WATER: usize = 7;
pub const BIN_REFL_MIRROR: usize = 8;
pub const BIN_PROBE: usize = 9;
/// Shadow casters of each cascade drawn with the alpha test of `fs_shadow`
/// (masked faces, blended rigged faces).
pub const BIN_SHADOW_ALPHA: usize = 10;
/// Shadow casters of the projectors within the configured budget, drawn with the
/// alpha test.
pub const BIN_SPOT: usize = 13;
/// The main bins again, of the faces that show water or snow on an avatar:
/// they alone are drawn with the code for it. In a face's mask, its main bin
/// with `MASK_WEATHER` beside it.
pub const BIN_WEATHER: usize = 31;
pub const MASK_WEATHER: u32 = 1 << 31;
/// What a kept cascade draws again into its layer (held_cascades.rs): the
/// still casters of its bin that touch a part of the layer to make again.
/// They come first in the region of that bin, before what moves, and these
/// bins only count them: depth only, then ([`BIN_KEPT_ALPHA`]) alpha tested.
pub const BIN_KEPT: usize = 35;
pub const BIN_KEPT_ALPHA: usize = 38;
/// Parts of its layer a cascade makes again in a frame
/// (`CullFrame::kept_rects`).
pub const KEPT_RECTS: usize = 8;
/// A part of a layer that holds nothing (`CullFrame::kept_rects`).
pub const KEPT_RECT_NONE: [f32; 4] = [2.0, 2.0, -2.0, -2.0];
/// A layer that holds every share of its casters, none drawn into it this
/// frame (`CullFrame::kept_share`).
pub const KEPT_SHARE_NONE: [u32; 4] = [u32::MAX, 1, 1, 0];
/// Casters drawn as what moves for having just changed
/// (`CullFrame::unsettled`).
pub const UNSETTLED: usize = 64;
/// Still casters that keep changing where they stand, left out of the
/// projectors' kept maps (`CullFrame::restless`).
pub const RESTLESS: usize = 64;
/// Projector shadow maps of a frame.
pub const SPOT_SHADOWS: usize = crate::projector_shadows::MAX_PROJECTOR_SHADOWS;
/// Argument regions: the bins, then the occlusion's phase 1 and phase 2
/// prepass lists of the main bins (depth only, in no particular order).
pub const REGION_PRE1: usize = DRAWN_BINS;
pub const REGION_PRE2: usize = REGION_PRE1 + MAIN_BINS;
const REGIONS: usize = REGION_PRE2 + MAIN_BINS;

const COUNT_VISIBLE: usize = DRAWN_BINS;
pub(crate) const COUNT_TRIANGLES: usize = COUNT_VISIBLE + 1;
const COUNT_HIDDEN: usize = COUNT_VISIBLE + 2;
/// Counts of the phase 1 and phase 2 prepass lists of each main bin.
pub const COUNT_PRE1: usize = COUNT_VISIBLE + 3;
pub const COUNT_PRE2: usize = COUNT_PRE1 + MAIN_BINS;
/// Profile (`frame_flags::SHADOW_STATS`), per cascade: triangles of its
/// casters, then its rigged casters, then their triangles.
const COUNT_SHADOW: usize = COUNT_PRE2 + MAIN_BINS;
/// After the shadow statistics (`COUNT_SHADOW` .. `+ SHADOW_STATS`).
const COUNT_CLAMPED: usize = 55;
/// Profile (`frame_flags::SHADOW_STATS`): triangles drawn into the probe
/// capture.
const COUNT_PROBE_TRIS: usize = 56;
#[cfg(test)]
const SHADOW_STATS: usize = 9;
/// Per cascade: the casters of its bins that the frame did not draw, the
/// light being hidden from them, then their triangles (written by
/// shadow_occlusion.wgsl, after this shader).
pub(crate) const COUNT_SHADOW_LEFT: usize = 57;
/// Triangles of the main draws the occlusion hides.
const COUNT_HIDDEN_TRIS: usize = 63;
/// Triangles of the main draws from `BIN_WEATHER`, those hidden taken off.
const COUNT_WEATHER_TRIS: usize = 64;
// Written after culling by the optional opaque depth pass.
const COUNT_SKIN_KEYS: usize = COUNT_WEATHER_TRIS + 1;
pub(crate) const COUNT_SKIN_JOBS: usize = COUNT_SKIN_KEYS + 1;
pub(crate) const COUNT_SKIN_TRIS: usize = COUNT_SKIN_JOBS + 1;
/// The counts of the bins from [`BIN_KEPT`] ([`count_of`]).
const COUNT_KEPT: usize = COUNT_SKIN_TRIS + 1;
const COUNTS: usize = COUNT_KEPT + BINS - BIN_KEPT;

/// Where the counts hold the count of bin `b` (cull.wgsl `count_of`).
pub const fn count_of(b: usize) -> usize {
    if b >= BIN_KEPT { COUNT_KEPT + b - BIN_KEPT } else { b }
}

/// Keep the whole indirect index range inside the bound u16 index buffer.
/// Invalid face metadata skips the draw rather than exposing an out-of-range
/// GPU index read; the returned first index is always safe, even for an empty
/// buffer.
pub fn bound_index_range(first_index: u32, index_count: u32, index_limit: u32) -> (u32, u32, bool) {
    let safe_first = first_index.min(index_limit);
    let valid = first_index <= index_limit && index_count <= index_limit - safe_first;
    (safe_first, if valid { index_count } else { 0 }, !valid)
}

/// True when `count` clamped faces is more than any count logged before
/// (then remembered): a bad face that goes in and out of view logs once,
/// not at every readback that sees it again.
fn new_clamped_max(logged: &mut u32, count: u32) -> bool {
    if count <= *logged {
        return false;
    }
    *logged = count;
    true
}

/// The same bound for a CPU-built indirect draw (`Backend::render_view`'s
/// lists, drawn with `draw_indexed_indirect` without wgpu's indirect
/// validation). Keep the slot in every pass even when its record could
/// not be uploaded. Occlusion can rewrite instance_count, so zero the
/// index count. True when the draw was clamped.
pub(crate) fn bound_cpu_draw(d: &mut crate::types::DrawIndexedIndirect, index_limit: u32, record_slots: usize) -> bool {
    let (first, count, clamped) = bound_index_range(d.first_index, d.index_count, index_limit);
    let missing = d.first_instance as usize >= record_slots;
    d.first_index = first;
    d.index_count = if missing { 0 } else { count };
    clamped || missing
}

/// `CullFrame::sizes.w`.
pub mod frame_flags {
    pub const SHADOWS: u32 = 1;
    pub const REFLECTIONS: u32 = 2;
    pub const WATER: u32 = 4;
    pub const MIRROR: u32 = 8;
    pub const PROBE: u32 = 16;
    pub const OCCLUSION: u32 = 32;
    /// Count the casters' triangles and the rigged casters of each cascade
    /// (AURORA_PROFILE).
    pub const SHADOW_STATS: u32 = 64;
    /// Every caster drawn with the alpha test, none depth only
    /// (AURORA_SHADOW_LEGACY).
    pub const SHADOW_ALPHA_ALL: u32 = 128;
    /// The shadow map of the probe being captured is drawn this frame.
    pub const PROBE_SHADOW: u32 = 256;
    /// One-sided faces cast from their side turned to the light only
    /// (`shadow_cull::path::SIDES`): the depth-only casters are drawn with
    /// their back faces culled, so a double-sided opaque face goes with the
    /// alpha-tested ones, whose `fs_shadow` keeps both its sides.
    pub const SHADOW_SIDES: u32 = 512;
    /// Projector shadow map 0 is drawn (map 1: the next bit).
    pub const SPOT: u32 = 1 << 16;
    /// Exterior refraction shares the water bin, with a union of frustums.
    pub const WATER_AIR: u32 = 1024;
    /// Blended faces that are not rigged cast too
    /// (`shadow_cull::blend_casts`).
    pub const BLEND_CASTS: u32 = 2048;
    pub const FIRST_PERSON: u32 = 4096;
    pub const SHOW_SELF: u32 = 8192;
    /// Projector map `CullFrame::groups[3]` is the rain's shelter map: what
    /// moves (avatars, rigged meshes, physical objects) is left out of it,
    /// so that it leaves no dry patch following it.
    pub const SPOT_SHELTER: u32 = 16384;
    /// The sun's cascades were drawn without the casters the light does not
    /// reach (shadow_occlusion.rs): for the readback alone, set after the
    /// frame's uniform was written, never read by the shader.
    pub const SHADOWS_TESTED: u32 = 32768;
}

const CLASSIFY_GROUP: u32 = 128;
const SPHERE_GROUP: u32 = 64;

/// Every indirect region shares one storage binding. Its limit applies
/// to the whole buffer, not to each bin, and occlusion dispatches 64 faces
/// per workgroup. A scene that cannot fit uses the existing CPU lists.
fn face_capacity(limits: &wgpu::Limits) -> u32 {
    let bytes = limits.max_buffer_size.min(limits.max_storage_buffer_binding_size);
    let slots = bytes / (REGIONS * std::mem::size_of::<DrawIndexedIndirect>()) as u64;
    let dispatch = u64::from(limits.max_compute_workgroups_per_dimension) * 64;
    (slots.min(dispatch).min(u64::from(u32::MAX)) as u32) / CLASSIFY_GROUP * CLASSIFY_GROUP
}

fn sphere_capacity(limits: &wgpu::Limits) -> u32 {
    let bytes = limits.max_buffer_size.min(limits.max_storage_buffer_binding_size);
    let dispatch = u64::from(limits.max_compute_workgroups_per_dimension) * u64::from(SPHERE_GROUP);
    // Keep a conservative power-of-two slot budget for the source object
    // table's rounded growth. Its whole binding is larger per slot than
    // the generated spheres.
    let slots = bytes / std::mem::size_of::<CullObject>() as u64;
    let source_capacity = slots.checked_ilog2().map_or(0, |shift| 1u64 << shift);
    source_capacity.min(dispatch).min(u64::from(u32::MAX)) as u32
}

/// One drawable face, indexed by its draw record (must match `CullFace` in
/// cull.wgsl).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, PartialEq)]
pub struct CullFace {
    pub index_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    /// Object slot in `GpuCull::objects`, `NO_OBJECT` for records drawn
    /// from the CPU lists only (terrain, water, ban lines...).
    pub object: u32,
    /// `pass` | `FACE_FIRST`.
    pub bits: u32,
    pub _pad: [u32; 3],
}

impl CullFace {
    pub const NONE: CullFace = CullFace {
        index_count: 0,
        first_index: 0,
        base_vertex: 0,
        object: NO_OBJECT,
        bits: 0,
        _pad: [0; 3],
    };
}

/// One object of the scene, indexed like the scene's object slab (must
/// match `CullObject` in cull.wgsl).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, PartialEq)]
pub struct CullObject {
    /// Bounding sphere (center, radius), in the world or in the space of
    /// `anchor`.
    pub sphere: [f32; 4],
    pub flags: u32,
    /// Avatar whose state applies: itself, the wearer of an attachment, or
    /// `NO_OBJECT`.
    pub avatar: u32,
    /// `avatar_state` of an avatar entry.
    pub state: u32,
    /// Worn object placed by the GPU: index + 1 of the anchor matrix its
    /// sphere is relative to (joint palettes buffer, `flags::ANCHORED`
    /// records); 0: the sphere is in the world. A posed object's anchor is
    /// its skeleton's (`SKELETON_ANCHOR` after the palette's first joint).
    pub anchor: u32,
    /// Posed objects: first joint box of its geometry, their count, and
    /// the first skin binding of its mesh. `binds` of an avatar: the first
    /// entry of its palette, plus one (0: not known), for its own body.
    pub boxes: u32,
    pub box_count: u32,
    pub binds: u32,
    /// Just arrived and fading in (scene/edge_fade.rs `Arrivals`): how much
    /// of it is still to come, as `EDGE_GONE` counts it; 0: all of it there.
    pub arrive: u32,
}

/// Bind-space box of the vertices one mesh joint influences (must match
/// `JointBox` in cull.wgsl): the posed boxes of a rigged mesh enclose it.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, PartialEq)]
pub struct JointBox {
    pub min: [f32; 3],
    /// Mesh joint (index into the mesh's skin bindings).
    pub joint: u32,
    pub max: [f32; 3],
    pub _pad: u32,
}

impl JointBox {
    pub const NONE: JointBox = JointBox {
        min: [0.0; 3],
        joint: 0,
        max: [0.0; 3],
        _pad: 0,
    };
}

/// Extrema of a transformed joint box. If the result is ambiguous because
/// of signed zeros or non-finite values, visit all eight corners in the
/// caller's original order and apply its policy for invalid coordinates.
///
/// For one output coordinate the transform is monotone in each of x, y,
/// z separately. Take the smaller and larger products per coordinate,
/// then add them in transform_point3's order. Computing a centre and
/// half-extent first would round differently.
#[inline]
pub fn transformed_box(m: Mat4, a: Vec3, b: Vec3) -> Option<(Vec3, Vec3)> {
    let inf = Vec3A::splat(f32::INFINITY);
    if !(Vec3A::from(a).abs().cmplt(inf) & Vec3A::from(b).abs().cmplt(inf)).all() {
        return None;
    }
    let (x0, x1) = (m.x_axis * a.x, m.x_axis * b.x);
    let (y0, y1) = (m.y_axis * a.y, m.y_axis * b.y);
    let (z0, z1) = (m.z_axis * a.z, m.z_axis * b.z);
    let lo = Mat4::from_cols(x0.min(x1), y0.min(y1), z0.min(z1), m.w_axis).transform_point3a(Vec3A::ONE);
    let hi = Mat4::from_cols(x0.max(x1), y0.max(y1), z0.max(z1), m.w_axis).transform_point3a(Vec3A::ONE);
    // Compare each absolute value with zero before the maximum: a NaN
    // can disappear in max. Signed zeros need the original corner order.
    let (l, h) = (lo.abs(), hi.abs());
    let valid = l.cmpgt(Vec3A::ZERO) & h.cmpgt(Vec3A::ZERO) & l.max(h).cmplt(inf);
    valid.all().then_some((lo.into(), hi.into()))
}

impl CullObject {
    pub const NONE: CullObject = CullObject {
        sphere: [0.0; 4],
        flags: 0,
        avatar: NO_OBJECT,
        state: 0,
        anchor: 0,
        boxes: 0,
        box_count: 0,
        binds: 0,
        arrive: 0,
    };

    /// World bounding sphere (reference of `cs_spheres` in cull.wgsl). An
    /// anchored object's follows its anchor (a rigid matrix: the radius is
    /// kept). A posed object's encloses its joint boxes as its skeleton
    /// poses them (as `LLVOAvatar::calculateSpatialExtents` stretches the
    /// extents by the rigged attachments), or is the anchored sphere when
    /// that gives nothing sane.
    pub fn world_sphere(&self, palettes: &[[[f32; 4]; 4]], binds: &[SkinBind], boxes: &[JointBox]) -> (Vec3, f32) {
        let c = Vec3::new(self.sphere[0], self.sphere[1], self.sphere[2]);
        let Some(anchor) = self.anchor.checked_sub(1).and_then(|a| palettes.get(a as usize)) else {
            return (c, self.sphere[3]);
        };
        let anchor = Mat4::from_cols_array_2d(anchor);
        let rest = (anchor.transform_point3(c), self.sphere[3]);
        let Some(base) = (self.anchor - 1)
            .checked_sub(SKELETON_ANCHOR)
            .filter(|_| self.flags & object_flags::POSED != 0 && self.box_count > 0)
        else {
            return rest;
        };
        let Some(boxes) = boxes
            .get(self.boxes as usize..)
            .and_then(|tail| tail.get(..self.box_count as usize))
        else {
            return rest;
        };
        // Resolve relative indices in the corresponding slices, without
        // wrapping an invalid u32 offset into a different object's data.
        let Some(binds) = binds.get(self.binds as usize..) else {
            return rest;
        };
        let joints = &palettes[base as usize..];
        let (mut min, mut max) = (Vec3A::splat(f32::MAX), Vec3A::splat(f32::MIN));
        let limit = Vec3::splat(POSED_COORD_MAX);
        for b in boxes {
            let Some(bind) = binds.get(b.joint as usize) else {
                return rest;
            };
            let Some(joint) = joints.get(bind.joint[0] as usize) else {
                return rest;
            };
            let m = anchor * Mat4::from_cols_array_2d(joint) * Mat4::from_cols_array_2d(&bind.inverse_bind);
            if let Some((lo, hi)) = transformed_box(m, Vec3::from_array(b.min), Vec3::from_array(b.max)) {
                let (lo, hi) = (Vec3A::from(lo), Vec3A::from(hi));
                if !lo.abs().max(hi.abs()).cmplt(limit.into()).all() {
                    return rest;
                }
                min = min.min(lo);
                max = max.max(hi);
                continue;
            }
            // Keep the original order for signed zeros. Unlike posed_bounds,
            // one invalid corner rejects the entire pose.
            for corner in 0..8u32 {
                let pick = |bit: u32, lo: f32, hi: f32| if corner & bit != 0 { hi } else { lo };
                let p = m.transform_point3(Vec3::new(
                    pick(1, b.min[0], b.max[0]),
                    pick(2, b.min[1], b.max[1]),
                    pick(4, b.min[2], b.max[2]),
                ));
                if !p.abs().cmplt(limit).all() {
                    return rest;
                }
                min = Vec3::from(min).min(p).into();
                max = Vec3::from(max).max(p).into();
            }
        }
        let (min, max) = (Vec3::from(min), Vec3::from(max));
        let center = (min + max) * 0.5;
        let radius = ((max - min) * 0.5).length().max(0.05);
        if radius < POSED_RADIUS_MAX && center.distance(rest.0) < POSED_RADIUS_MAX {
            (center, radius)
        } else {
            rest
        }
    }
}

/// A posed sphere larger than this, or this far from its skeleton, comes
/// from a palette that is not a pose (not sized yet, garbage): the anchored
/// sphere is kept.
pub const POSED_RADIUS_MAX: f32 = 64.0;
/// Posed corners beyond this (or NaN) are no pose either.
pub const POSED_COORD_MAX: f32 = 1.0e6;

/// World sphere of every object (reference of `cs_spheres`).
pub fn world_spheres(objects: &[CullObject], palettes: &[[[f32; 4]; 4]], binds: &[SkinBind], boxes: &[JointBox]) -> Vec<(Vec3, f32)> {
    objects.iter().map(|o| o.world_sphere(palettes, binds, boxes)).collect()
}

/// What a vertex may stand below its object's bounds, then below the sphere
/// of an avatar's own body (m; cull.wgsl).
pub const WATER_MARGIN: f32 = 0.05;
pub const BODY_MARGIN: f32 = 0.25;

/// What `weathered` reads besides the object.
#[derive(Clone, Copy)]
pub struct WeatherTables<'a> {
    pub palettes: &'a [[[f32; 4]; 4]],
    pub binds: &'a [SkinBind],
    pub boxes: &'a [JointBox],
    /// The avatars' wet memory (scene/avatar_wet.rs).
    pub memory: &'a [[u32; 4]],
}

fn snorm16(bits: u32) -> f32 {
    (f32::from(bits as u16 as i16) / 32767.0).max(-1.0)
}

fn above_water(line: Vec4, c: Vec3, r: f32) -> bool {
    let tilt = Vec3::new(line.y, line.z, 0.0);
    c.z - line.x - tilt.dot(c) - r * (1.0 + tilt.length_squared()).sqrt() > line.w + WATER_MARGIN
}

fn cells_wet(d: [u32; 4], lo: f32, hi: f32) -> bool {
    if !(lo.abs() < POSED_COORD_MAX && hi.abs() < POSED_COORD_MAX) {
        return true;
    }
    let reach = (snorm16(d[3] >> 16) * 2.0).max(0.05);
    let cell = |at: f32| ((at / (2.0 * reach) + 0.5).clamp(0.0, 1.0) * 8.0 - 0.5).floor();
    let (first, last) = ((cell(lo) - 1.0).clamp(0.0, 7.0) as u32, (cell(hi) + 2.0).clamp(0.0, 7.0) as u32);
    (first..=last).any(|i| (d[(i / 4) as usize] >> ((i % 4) * 8)) & 0xff != 0)
}

impl WeatherTables<'_> {
    fn joint(&self, block: usize, joint: u32) -> [u32; 4] {
        let i = block * AVATAR_WET_JOINTS + (joint as usize).min(AVATAR_WET_JOINTS - 1);
        self.memory.get(i).copied().unwrap_or_default()
    }

    fn matrix(&self, i: usize) -> Option<Mat4> {
        self.palettes.get(i).map(Mat4::from_cols_array_2d)
    }

    /// Reference of `weathered` in cull.wgsl (`CullFrame::edge` z at 1):
    /// whether `o` may show water or snow. It errs by saying it does.
    pub fn weathered(&self, o: &CullObject) -> bool {
        let is = |bit| o.flags & bit != 0;
        let (body, rigged) = (is(object_flags::AVATAR), is(object_flags::RIGGED));
        if o.anchor == 0 && !body && !rigged {
            return false;
        }
        let Some(entry) = (if body { o.binds } else { o.anchor }).checked_sub(1) else {
            return true;
        };
        let first = (entry - entry % PALETTE_STRIDE) as usize;
        let marked = |m: &Mat4| m.w_axis.w == AVATAR_SNOW_MARK;
        let (Some(snow), Some(water)) = (
            self.matrix(first + AVATAR_SNOW as usize),
            self.matrix(first + AVATAR_WATER as usize),
        ) else {
            return true;
        };
        if marked(&snow) && snow.x_axis.w > 0.0 {
            return true;
        }
        if !marked(&water) {
            return false;
        }
        let line = water.y_axis;
        let block = ((water.z_axis.x.max(0.0) + 0.5) as usize).checked_sub(1);
        let c = Vec3::new(o.sphere[0], o.sphere[1], o.sphere[2]);
        if body {
            return line.w > 0.0 && !above_water(line, c, o.sphere[3] + BODY_MARGIN)
                || block.is_some_and(|b| (0..AVATAR_WET_JOINTS as u32).any(|j| self.joint(b, j)[..2] != [0, 0]));
        }
        let shown = line.w > 0.0 || block.is_some();
        if rigged {
            if !is(object_flags::POSED) || o.box_count == 0 {
                return shown;
            }
            return self.posed_wet(o, first, line, block).unwrap_or(true);
        }
        if !is(object_flags::BOUNDED) {
            return shown;
        }
        let Some(point) = self.matrix(entry as usize) else {
            return true;
        };
        if line.w > 0.0 && !above_water(line, point.transform_point3(c), o.sphere[3]) {
            return true;
        }
        let Some(d) = block.map(|b| self.joint(b, entry % PALETTE_STRIDE)).filter(|d| d[..2] != [0, 0]) else {
            return false;
        };
        let along = cells_along(d, point);
        let at = point.transform_vector3(c).dot(along);
        let r = point.transpose().transform_vector3(along).length() * o.sphere[3] + WATER_MARGIN;
        cells_wet(d, at - r, at + r)
    }

    /// None: what it needs is not in the tables.
    fn posed_wet(&self, o: &CullObject, first: usize, line: Vec4, block: Option<usize>) -> Option<bool> {
        let anchor = self.matrix(o.anchor as usize - 1)?;
        for b in self.boxes.get(o.boxes as usize..)?.get(..o.box_count as usize)? {
            let bind = self.binds.get(o.binds as usize..)?.get(b.joint as usize)?;
            let joint = self.matrix(first + bind.joint[0] as usize)?;
            let memory = block.map_or([0; 4], |k| self.joint(k, bind.joint[0]));
            let along = cells_along(memory, joint);
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for corner in 0..8u32 {
                let pick = |k: usize| if corner & (1 << k) != 0 { b.max[k] } else { b.min[k] };
                let at = Mat4::from_cols_array_2d(&bind.inverse_bind).transform_point3(Vec3::new(pick(0), pick(1), pick(2)));
                if line.w > 0.0 && !above_water(line, (anchor * joint).transform_point3(at), 0.0) {
                    return Some(true);
                }
                let d = joint.transform_vector3(at).dot(along);
                if d.is_nan() || d.abs() >= POSED_COORD_MAX {
                    return Some(true);
                }
                (lo, hi) = (lo.min(d), hi.max(d));
            }
            if memory[..2] != [0, 0] && cells_wet(memory, lo, hi) {
                return Some(true);
            }
        }
        Some(false)
    }
}

fn cells_along(d: [u32; 4], linear: Mat4) -> Vec3 {
    let along = linear.transform_vector3(Vec3::new(snorm16(d[2]), snorm16(d[2] >> 16), snorm16(d[3])));
    along / along.length().max(1e-6)
}

/// The mask of a face (`face_bins`) whose object shows water or snow
/// (`WeatherTables::weathered`), as `face_mask` of cull.wgsl marks it.
pub fn with_weather(m: u32, weathered: bool) -> u32 {
    if weathered && m & ((1 << MAIN_BINS) - 1) != 0 {
        m | MASK_WEATHER
    } else {
        m
    }
}

/// Per-frame culling parameters (must match `CullFrame` in cull.wgsl).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct CullFrame {
    pub planes: [[f32; 4]; 6],
    pub water: [[f32; 4]; 6],
    pub water_air: [[f32; 4]; 6],
    pub mirror: [[f32; 4]; 6],
    pub probe: [[f32; 4]; 6],
    /// The probe capture's origin and how far it draws objects
    /// (`ProbeCapture::reach`).
    pub probe_eye: [f32; 4],
    /// Frustums of the projector shadow maps (`frame_flags::SPOT`).
    pub spots: [[[f32; 4]; 6]; SPOT_SHADOWS],
    pub cascades: [[[f32; 4]; 4]; 3],
    /// Shadow map of the probe being captured (`frame_flags::PROBE_SHADOW`).
    pub probe_shadow: [[f32; 4]; 4],
    /// Per cascade: planes around what can cast a shadow the main view
    /// samples in it (`caster_planes`).
    pub shadow_planes: [[[f32; 4]; SHADOW_PLANES]; 3],
    /// Camera, draw distance.
    pub eye: [f32; 4],
    /// Shadow distance, reflection distance, pixel scale, side of a cascade
    /// in texels when a cascade takes its opaque casters from the map of
    /// the cascade before (0: each draws its own;
    /// `shadow_cull::merged_from_finer`).
    pub dist: [f32; 4],
    /// Faces, objects, slots per bin, `frame_flags`.
    pub sizes: [u32; 4],
    /// x classify workgroups, y first-person avatar index + 1 (0: none),
    /// z bound index-buffer length in u16 indices, w the projector map of
    /// the rain's shelter (`frame_flags::SPOT_SHELTER`).
    pub groups: [u32; 4],
    /// The fade at the draw distance: how far inside it an object starts to
    /// go (m; 0: none fades), how much of one a frame adds or takes. z: 1
    /// when some avatar is marked with water or snow, 2 to take every object
    /// as if it showed some (pipeline_fold.rs `Apart`).
    pub edge: [f32; 4],
    /// Side planes of the widened camera frustum. The receiver check
    /// works relative to the eye, so only their inward normals are used.
    pub shadow_cone: [[f32; 4]; 4],
    /// Minimum receiver distances for cascades 1 and 2, then their lookup
    /// margins in metres. A zero distance disables the extra rejection.
    pub shadow_reach: [f32; 4],
    /// The projectors' kept shadow maps (held_projectors.rs), a bit per
    /// map: x those that take only what stands still this frame
    /// ([`stands_still`]), y those that take only the rest; z: 1 while the
    /// maps can be kept, and what stands still then casts in them whatever
    /// its size on screen (a kept map outlives the camera's place); w: how
    /// many of `restless` count.
    pub held: [u32; 4],
    /// The sun's kept cascades (held_cascades.rs): `[0]` a bit per cascade
    /// whose layer holds its still casters this frame, `[1]` how many of
    /// `unsettled` count.
    pub kept: [u32; 4],
    /// Per cascade: the way the light goes, as its layer was made.
    pub kept_light: [[f32; 4]; 3],
    /// Per cascade: the eye its layer was made for, and how far from it the
    /// eye may be by now ([`kept_near`]).
    pub kept_eye: [[f32; 4]; 3],
    /// Per cascade, what its layer was made with: `[0]` how far a caster may
    /// be, `[1]` the pixel scale (`dist[2]`), `[2]` how far along the light
    /// from that eye its depths reach.
    pub kept_rule: [[f32; 4]; 3],
    /// Per cascade, the parts of its layer to make again, in its clip space
    /// (x0, y0, x1, y1; [`KEPT_RECT_NONE`]: none).
    pub kept_rects: [[[f32; 4]; KEPT_RECTS]; 3],
    /// Per cascade, how its layer is being made (held_cascades.rs: a share
    /// of its still casters a frame, [`kept_share`]): `[0]` the share drawn
    /// into it this frame (`u32::MAX`: none), `[1]` how many shares there
    /// are, `[2]` how many it holds after this frame. A caster of a later
    /// share is drawn by the rules of a frame without layers. `[3]`: 1
    /// while the layer of the cascade serves as it stands and another is
    /// made beside it (`kept_beside`), which takes its place once it holds
    /// every share: `[0]` is then the share drawn into that one, and
    /// `kept_rects` are the parts the serving layer no longer holds, whose
    /// casters are drawn by the rules of a frame without layers.
    pub kept_share: [[u32; 4]; 3],
    /// The matrix of the layer made beside (one at a time).
    pub kept_beside: [[f32; 4]; 4],
    /// `kept_light`, `kept_eye` and `kept_rule` of the layer made beside.
    pub kept_beside_near: [[f32; 4]; 3],
    /// The spheres (`CullObject::sphere`) of the still casters that changed
    /// a moment ago: no layer holds them yet.
    pub unsettled: [[f32; 4]; UNSETTLED],
    /// The spheres of the still casters that keep changing where they
    /// stand (held_projectors.rs `Restless`): in a projector's map they are
    /// binned with what moves.
    pub restless: [[f32; 4]; RESTLESS],
}

/// Whether a caster is one a kept projector map holds from frame to frame
/// (held_projectors.rs): one that keeps its shape and its place until its
/// entry in the tables changes, which the renderer is told
/// (`GpuTable::watch_bounds`). Not an avatar nor what one wears, a rigged or
/// physical object, what an anchor moves (a spin, a velocity the simulator
/// reported: scene/anchors.rs), what moves its own vertices (a flexible
/// prim, `BOUNDED`), nor a face whose texture animation changes what its
/// shadow lets through (`bits`: the face's). `n`: how many objects there are.
pub fn stands_still(o: &CullObject, bits: u32, n: u32) -> bool {
    use object_flags::{AVATAR, BOUNDED, PHYSICAL, POSED, RIGGED};
    o.flags & (AVATAR | RIGGED | PHYSICAL | POSED | BOUNDED) == BOUNDED && o.avatar >= n && o.anchor == 0 && bits & FACE_ANIMATED == 0
}

/// What a change of an object's entry leaves to draw again in the kept
/// projector maps (`GpuTable::watch_bounds`): where it stood and where it
/// stands, when it is of what those maps hold. Nothing when what its
/// shadows depend on is as it was: an object fading in casts from the
/// moment any of it shows (cull.wgsl `arriving`), and its entry changes at
/// each frame of the fade.
pub fn still_bounds(was: &CullObject, is: &CullObject, into: &mut Vec<[f32; 4]>) {
    let casting = |o: &CullObject| (o.sphere, o.flags, o.avatar, o.anchor, o.arrive >= EDGE_GONE);
    if casting(was) == casting(is) {
        return;
    }
    for o in [was, is] {
        if o.flags & object_flags::ACTIVE != 0 && stands_still(o, 0, NO_OBJECT) {
            into.push(o.sphere);
        }
    }
}

impl CullFrame {
    /// Frame parameters from the scene's view, the cascade matrices with
    /// their caster planes and the water reflection, mirror and probe face
    /// view-projections (`flags` says which are drawn); sizes are filled by
    /// `GpuCull::prepare`. `spots`: view-projections of the projector shadow
    /// maps that are drawn. `merge_size`: side of a cascade in texels when
    /// the cascades are merged (`CullFrame::dist`), 0 otherwise.
    pub fn new(
        view: &GpuCullView,
        cascades: &[Mat4; 3],
        shadow_planes: &[[[f32; 4]; SHADOW_PLANES]; 3],
        merge_size: f32,
        [water, mirror, probe]: [Mat4; 3],
        spots: [Option<Mat4>; SPOT_SHADOWS],
        probe_shadow: Option<Mat4>,
        mut flags: u32,
    ) -> CullFrame {
        let planes = |vp: Mat4| view_planes(vp).map(|p| p.to_array());
        if probe_shadow.is_some() {
            flags |= frame_flags::PROBE_SHADOW;
        }
        if let Some((_, show)) = view.first_person {
            flags |= frame_flags::FIRST_PERSON;
            if show {
                flags |= frame_flags::SHOW_SELF;
            }
        }
        for (k, s) in spots.iter().enumerate() {
            if s.is_some() {
                flags |= frame_flags::SPOT << k;
            }
        }
        CullFrame {
            planes: view.planes.map(|p| p.to_array()),
            water: planes(water),
            water_air: planes(Mat4::IDENTITY),
            mirror: planes(mirror),
            probe: planes(probe),
            probe_eye: [0.0; 4],
            // (a depth of 0 to 1: the fifth plane is the far one, and
            // nothing is left out for being before the near one)
            spots: spots.map(|s| planes(s.unwrap_or(Mat4::IDENTITY))),
            cascades: cascades.map(|m| m.to_cols_array_2d()),
            probe_shadow: probe_shadow.unwrap_or(Mat4::IDENTITY).to_cols_array_2d(),
            shadow_planes: *shadow_planes,
            eye: view.eye.extend(view.draw_distance).to_array(),
            dist: [view.shadow_distance, view.reflection_distance, view.pixel_scale, merge_size],
            sizes: [0, 0, 0, flags],
            groups: [0, view.first_person.and_then(|(id, _)| id.checked_add(1)).unwrap_or(0), 0, 0],
            edge: [view.edge[0], view.edge[1], 0.0, 0.0],
            shadow_cone: [[0.0; 4]; 4],
            shadow_reach: [0.0; 4],
            held: [0; 4],
            kept: [0; 4],
            kept_light: [[0.0; 4]; 3],
            kept_eye: [[0.0; 4]; 3],
            kept_rule: [[0.0; 4]; 3],
            kept_rects: [[KEPT_RECT_NONE; KEPT_RECTS]; 3],
            kept_share: [KEPT_SHARE_NONE; 3],
            kept_beside: [[0.0; 4]; 4],
            kept_beside_near: [[0.0; 4]; 3],
            unsettled: [[0.0; 4]; UNSETTLED],
            restless: [[0.0; 4]; RESTLESS],
        }
    }
}

/// What the scene gives the renderer for the GPU culling of a frame (the
/// renderer adds the views it computes itself: cascades, reflections).
#[derive(Debug, Clone, Copy)]
pub struct GpuCullView {
    /// Own avatar slot and FirstPersonAvatarVisible; None outside mouselook.
    pub first_person: Option<(u32, bool)>,
    /// Main view frustum (`CullView` planes; may be the frozen debug view).
    pub planes: [Vec4; 6],
    pub eye: Vec3,
    pub draw_distance: f32,
    /// Objects fade there ([`edge`]); zero: they appear and go at once.
    pub edge: [f32; 2],
    pub shadow_distance: f32,
    pub reflection_distance: f32,
    /// Screen height / tan(fov / 2): projected size of a sphere in pixels
    /// is radius * pixel_scale / distance.
    pub pixel_scale: f32,
    pub shadows: bool,
    pub reflections: bool,
}

/// Side and near planes of a reverse-Z infinite view (the sixth accepts all).
pub fn view_planes(view_proj: Mat4) -> [Vec4; 6] {
    let m = view_proj.transpose();
    let norm = |p: Vec4| p / p.truncate().length().max(1e-6);
    [
        norm(m.w_axis + m.x_axis),
        norm(m.w_axis - m.x_axis),
        norm(m.w_axis + m.y_axis),
        norm(m.w_axis - m.y_axis),
        // reverse-Z: z_clip <= w_clip in front of the near plane
        norm(m.w_axis - m.z_axis),
        Vec4::new(0.0, 0.0, 0.0, 1.0),
    ]
}

pub fn sphere_in(planes: &[[f32; 4]; 6], c: Vec3, r: f32) -> bool {
    planes.iter().all(|p| Vec4::from_array(*p).truncate().dot(c) + p[3] >= -r)
}

/// Renderer cascade test (orthographic, radius in clip units:
/// `shadow_cull::cascade_scale`. The first column of the matrix is that long
/// only under a light with no part along the world's x, and shorter
/// otherwise, which left out of a cascade what reached into it from its
/// sides).
pub fn in_cascade(m: &Mat4, c: Vec3, r: f32) -> bool {
    let p = *m * c.extend(1.0);
    let rr = r * crate::shadow_cull::cascade_scale(m);
    !(p.x + rr < -1.0 || p.x - rr > 1.0 || p.y + rr < -1.0 || p.y - rr > 1.0 || p.z - rr > 1.0)
}

/// Bytes of a face in the masks: its bins, then its fade, kept from frame
/// to frame.
const MASK_BYTES: u64 = 8;

/// The fade of a face at the draw distance (`edge_fade`): how much of it is
/// gone, all of it at this; the mark of a blended face; of one on its way in.
pub const EDGE_GONE: u32 = 0xffff;
pub const EDGE_BLEND: u32 = 0x1_0000;
pub const EDGE_IN: u32 = 0x2_0000;
/// The high bits of a face's fade: the low bits of its object's index, so
/// that a record handed to another face before a cull ran starts afresh
/// (`edge_kept`).
pub const EDGE_TAG_SHIFT: u32 = 18;
pub const EDGE_TAG_MASK: u32 = 0x3fff;

/// Reference of `edge_kept` in cull.wgsl: last frame's fade of a face, if it
/// was `object`'s.
pub fn edge_kept(kept: u32, object: u32) -> u32 {
    if kept >> EDGE_TAG_SHIFT == object & EDGE_TAG_MASK {
        kept
    } else {
        0
    }
}

/// The mark of `object`'s faces in their fade.
pub fn edge_tag(object: u32) -> u32 {
    (object & EDGE_TAG_MASK) << EDGE_TAG_SHIFT
}

/// How long an object takes to come or go (s).
pub const EDGE_SECONDS: f32 = 0.4;

/// How much of an object that arrived `age` seconds ago is still to come
/// (`CullObject::arrive`): all of it at first, none after `EDGE_SECONDS`.
pub fn arrival(age: f32) -> u32 {
    let left = 1.0 - (age / EDGE_SECONDS).clamp(0.0, 1.0);
    (left * EDGE_GONE as f32).round() as u32
}

/// The fade's margin at `draw_distance` (m): an object starts to go one
/// margin inside it and comes back two margins inside it (`edge_fade`).
pub fn edge_margin(draw_distance: f32) -> f32 {
    (draw_distance * 0.03).clamp(1.0, 8.0)
}

/// The fade of a frame of `dt` seconds at `draw_distance`
/// (`GpuCullView::edge`).
pub fn edge(draw_distance: f32, dt: f32) -> [f32; 2] {
    let step = (dt.clamp(0.0, 0.25) / EDGE_SECONDS * EDGE_GONE as f32).max(1.0);
    [edge_margin(draw_distance), if dt.is_finite() { step } else { 1.0 }]
}

/// Reference of `edge_fade` in cull.wgsl (kept line for line).
pub fn edge_fade(frame: &CullFrame, was: u32, reach: f32) -> u32 {
    let out_at = frame.eye[3] - frame.edge[0];
    // nothing known of it (just made, or the fade just turned on)
    if was & (EDGE_GONE | EDGE_IN) == 0 {
        return if reach <= out_at { EDGE_IN } else { EDGE_GONE };
    }
    let inside = reach <= if was & EDGE_IN != 0 { out_at } else { out_at - frame.edge[0] };
    let gone = was & EDGE_GONE;
    let step = frame.edge[1] as u32;
    if inside {
        return (gone - gone.min(step)) | EDGE_IN;
    }
    (gone + step).min(EDGE_GONE)
}

/// Reference of what `face_mask` writes besides the bins of face `i`, from
/// `was`, what it wrote for it the frame before. 0: it does not fade.
pub fn face_edge(frame: &CullFrame, faces: &[CullFace], objects: &[CullObject], spheres: &[(Vec3, f32)], i: usize, was: u32) -> u32 {
    let Some(f) = faces.get(i) else { return 0 };
    let Some(o) = objects.get(f.object as usize) else {
        return 0;
    };
    let shown = o.flags & object_flags::ACTIVE != 0 && o.flags & (object_flags::HUD | object_flags::HIDDEN) == 0;
    let world = o.flags & (object_flags::AVATAR | object_flags::RIGGED) == 0 && o.avatar == NO_OBJECT;
    if !shown || !world || frame.edge[0] <= 0.0 {
        return 0;
    }
    let (c, r) = spheres[f.object as usize];
    let d = (c - Vec3::new(frame.eye[0], frame.eye[1], frame.eye[2])).length();
    let edge = edge_fade(frame, edge_kept(was, f.object), d - r);
    // (one just arrived comes in as one at the edge does)
    let gone = (edge & EDGE_GONE).max(o.arrive.min(EDGE_GONE));
    gone | (edge & EDGE_IN) | if f.bits & pass::BITS == pass::BLEND { EDGE_BLEND } else { 0 } | edge_tag(f.object)
}

/// Reference of `misses_receivers` in cull.wgsl. A caster can miss the
/// entire part of the view that reads a cascade even inside its planes.
fn misses_receivers(frame: &CullFrame, k: usize, c: Vec3, r: f32, depth_only: bool) -> bool {
    if k == 0 || (k == 1 && depth_only && frame.dist[3] > 0.0) {
        return false;
    }
    let radius = r + frame.shadow_reach[k + 1];
    let reach = frame.shadow_reach[k - 1];
    if reach <= radius {
        return false;
    }
    let m = Mat4::from_cols_array_2d(&frame.cascades[k]);
    let axis = m.row(2).truncate().normalize_or_zero();
    let v = c - Vec3::from_slice(&frame.eye);
    let closest = v - axis * v.dot(axis);
    let across = closest.length() + radius;
    let span2 = reach * reach - across * across;
    if span2 <= 0.0 {
        return false;
    }
    let span = span2.sqrt();
    let (mut before, mut after) = (false, false);
    for plane in &frame.shadow_cone {
        let n = Vec3::from_slice(plane);
        let slope = n.dot(axis);
        if n.dot(closest) + radius * (n - axis * slope).length() < slope.abs() * span {
            before |= slope > 0.0001;
            after |= slope < -0.0001;
        }
    }
    before && after
}

/// `kept_kind` of cull.wgsl (kept line for line): whether a caster is of
/// those the sun's kept layers hold from frame to frame. One that stands
/// still, has come in, casts, and did not change a moment ago.
pub fn kept_kind(frame: &CullFrame, o: &CullObject, f: &CullFace) -> bool {
    if !stands_still(o, f.bits, frame.sizes[1]) || o.arrive >= EDGE_GONE {
        return false;
    }
    if f.bits & pass::BITS == pass::BLEND && frame.sizes[3] & frame_flags::BLEND_CASTS == 0 {
        return false;
    }
    !frame.unsettled[..(frame.kept[1] as usize).min(UNSETTLED)].contains(&o.sphere)
}

/// `kept_near` of cull.wgsl (kept line for line): whether the layer of
/// cascade `k` holds such a caster. Near enough the eye the layer was made
/// for to cast and to be large from wherever the eye has gone since, and
/// within the depths of the layer. held_cascades.rs keeps `kept_rule` within
/// this frame's shadow distance, fade and pixel scale, so that a kept caster
/// is one the rules of a caster drawn every frame take. The layer outlives
/// the view's turns: the planes of what the view samples and the merge from
/// the finer cascade are not asked.
pub fn kept_near(frame: &CullFrame, k: usize, c: Vec3, r: f32) -> bool {
    if frame.kept[0] >> k & 1 == 0 {
        return false;
    }
    kept_near_of(frame.kept_eye[k], frame.kept_rule[k], frame.kept_light[k], c, r)
}

pub(crate) fn kept_near_of(eye: [f32; 4], rule: [f32; 4], light: [f32; 4], c: Vec3, r: f32) -> bool {
    let away = c - Vec3::new(eye[0], eye[1], eye[2]);
    let far = away.length() + eye[3];
    far - r < rule[0] && r * rule[1] / far.max(0.1) >= 1.5 && away.dot(Vec3::new(light[0], light[1], light[2])).abs() + r <= rule[2]
}

/// `kept_beside` of cull.wgsl: whether a kept caster whose own sphere is
/// `own` is drawn this frame into the layer made beside the one that serves
/// cascade `k`: of the share drawn into it, and of those that layer holds.
pub fn kept_beside(frame: &CullFrame, k: usize, own: [f32; 4], c: Vec3, r: f32) -> bool {
    let [now, shares, _, beside] = frame.kept_share[k];
    if beside == 0 || kept_share(own, shares) != now {
        return false;
    }
    let [light, eye, rule] = frame.kept_beside_near;
    kept_near_of(eye, rule, light, c, r) && in_cascade(&Mat4::from_cols_array_2d(&frame.kept_beside), c, r)
}

/// `in_kept_rects` of cull.wgsl: the kept caster touches a part of the layer
/// of cascade `k` to make again.
pub fn in_kept_rects(frame: &CullFrame, k: usize, c: Vec3, r: f32) -> bool {
    let m = Mat4::from_cols_array_2d(&frame.cascades[k]);
    let p = m * c.extend(1.0);
    let rr = r * crate::shadow_cull::cascade_scale(&m);
    frame.kept_rects[k]
        .iter()
        .any(|rect| p.x + rr >= rect[0] && p.x - rr <= rect[2] && p.y + rr >= rect[1] && p.y - rr <= rect[3])
}

/// `kept_share` of cull.wgsl: the share of a layer's still casters one
/// stands in, of `shares`, by the bits of its sphere (`CullObject::sphere`),
/// which it keeps while it stands: a caster whose sphere changes is told
/// (`unsettled`). The shares hold about as many casters each wherever these
/// stand, which parts of the tile do not.
pub fn kept_share(sphere: [f32; 4], shares: u32) -> u32 {
    let [x, y, z, w] = sphere.map(f32::to_bits);
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77) ^ z.wrapping_mul(0xC2B2_AE3D) ^ w.wrapping_mul(0x27D4_EB2F);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h % shares.max(1)
}

/// Reference of `face_mask` in cull.wgsl (kept line for line): the bins of
/// face `i`, and whether it counts as a visible object. `spheres`: the
/// world sphere of each object (`world_spheres`).
pub fn face_bins(frame: &CullFrame, faces: &[CullFace], objects: &[CullObject], spheres: &[(Vec3, f32)], i: usize) -> (u32, bool) {
    face_bins_from(frame, faces, objects, spheres, i, 0)
}

/// [`face_bins`] of a face whose fade was `was` the frame before.
pub fn face_bins_from(
    frame: &CullFrame,
    faces: &[CullFace],
    objects: &[CullObject],
    spheres: &[(Vec3, f32)],
    i: usize,
    was: u32,
) -> (u32, bool) {
    let (m, _, visible) = face_bins_all(frame, faces, objects, spheres, i, was);
    (m, visible)
}

/// `face_kept` of cull.wgsl: the cascades whose layer takes face `i` this
/// frame, a bit each (it is in their bins to be drawn into the layer).
pub fn face_kept(frame: &CullFrame, faces: &[CullFace], objects: &[CullObject], spheres: &[(Vec3, f32)], i: usize, was: u32) -> u32 {
    face_bins_all(frame, faces, objects, spheres, i, was).1
}

fn face_bins_all(
    frame: &CullFrame,
    faces: &[CullFace],
    objects: &[CullObject],
    spheres: &[(Vec3, f32)],
    i: usize,
    was: u32,
) -> (u32, u32, bool) {
    let none = (0, 0, false);
    let Some(f) = faces.get(i) else {
        return none;
    };
    let n = frame.sizes[1];
    if f.object >= n {
        return none;
    }
    let o = objects[f.object as usize];
    if o.flags & object_flags::ACTIVE == 0 || o.flags & (object_flags::HUD | object_flags::HIDDEN) != 0 {
        return none;
    }
    let is_avatar = o.flags & object_flags::AVATAR != 0;
    let own_first_person = frame.sizes[3] & frame_flags::FIRST_PERSON != 0 && frame.groups[1] != 0 && o.avatar == frame.groups[1] - 1;
    if own_first_person && frame.sizes[3] & frame_flags::SHOW_SELF == 0 {
        return none;
    }
    if o.avatar != NO_OBJECT {
        if o.avatar >= n {
            return none;
        }
        let st = objects[o.avatar as usize].state;
        if st & avatar_state::FULL == 0 || (st & avatar_state::TOO_COMPLEX != 0 && !is_avatar) || st & avatar_state::LOADING != 0 {
            return none;
        }
    }
    let (c, r) = spheres[f.object as usize];
    let d = (c - Vec3::new(frame.eye[0], frame.eye[1], frame.eye[2])).length();
    let edge = face_edge(frame, faces, objects, spheres, i, was);
    let gone = edge & EDGE_GONE;
    // past the draw distance only what has not faded out yet
    let past = d - r > frame.eye[3] && !is_avatar;
    if past && (edge == 0 || gone == EDGE_GONE) {
        return none;
    }
    let fl = frame.sizes[3];
    // the cascades whose layer holds it (held_cascades.rs): its place in
    // them does not follow the fade at the draw distance, which it is well
    // inside of
    let mut layers = 0u32;
    // the cascades beside whose layer another is made, which takes it this
    // frame
    let mut beside = 0u32;
    if frame.kept[0] != 0 && fl & frame_flags::SHADOWS != 0 && kept_kind(frame, &o, f) {
        for k in 0..3 {
            if kept_near(frame, k, c, r) {
                layers |= 1 << k;
            }
            if kept_beside(frame, k, o.sphere, c, r) {
                beside |= 1 << k;
            }
        }
    }
    let viewed = o.flags & object_flags::UNSEEN == 0
        && sphere_in(&frame.planes, c, r)
        && !(own_first_person && (o.flags & object_flags::FIRST_PERSON_HIDDEN != 0 || f.bits & FACE_FIRST_PERSON_HIDDEN != 0));
    // what has faded out, or not come in yet, is in no other view either
    let hidden = past || gone == EDGE_GONE;
    let shadow_reach = fl & frame_flags::SHADOWS != 0 && !hidden && d - r < frame.dist[0];
    let reflect_reach = fl & frame_flags::REFLECTIONS != 0 && !hidden && d - r < frame.dist[1];
    // a capture measures from its probe, not from the camera
    let captured = !hidden
        && fl & frame_flags::REFLECTIONS != 0
        && fl & frame_flags::PROBE != 0
        && o.flags & object_flags::NO_PROBE == 0
        && (c - Vec3::new(frame.probe_eye[0], frame.probe_eye[1], frame.probe_eye[2])).length() - r < frame.probe_eye[3]
        && sphere_in(&frame.probe, c, r);
    // the capture's shadow map too (cull.wgsl)
    let probe_caster = !hidden
        && fl & frame_flags::REFLECTIONS != 0
        && fl & frame_flags::PROBE_SHADOW != 0
        && o.flags & object_flags::NO_PROBE == 0
        && r >= crate::probes::CASTER_MIN
        && in_cascade(&Mat4::from_cols_array_2d(&frame.probe_shadow), c, r);
    // the rain's shelter map: all of its square, blended faces too, shadows
    // or not (cull.wgsl)
    let shelter_map = (frame.groups[3] as usize).min(SPOT_SHADOWS - 1);
    let shelters = !hidden
        && fl & frame_flags::SPOT_SHELTER != 0
        && fl & (frame_flags::SPOT << shelter_map) != 0
        && sphere_in(&frame.spots[shelter_map], c, r);
    if !viewed && !shadow_reach && !reflect_reach && !captured && !probe_caster && !shelters && (layers | beside) == 0 {
        return none;
    }
    // small object culling is the camera's too
    let large = r * frame.dist[2] / d.max(0.1) >= 1.5 || is_avatar;
    let sized = large || captured || probe_caster;
    // (not in a kept projector map, which outlives the camera's place)
    let still =
        frame.held[2] != 0 && stands_still(&o, f.bits, n) && !frame.restless[..(frame.held[3] as usize).min(RESTLESS)].contains(&o.sphere);
    if !sized && !(still && shadow_reach) && (layers | beside) == 0 {
        return none;
    }
    let (in_view, casts, reflects) = (viewed && large && gone < EDGE_GONE, shadow_reach && large, reflect_reach && large);
    let visible = in_view && f.bits & FACE_FIRST != 0;
    let p = f.bits & pass::BITS;
    if p == pass::HIDDEN {
        return (0, 0, visible);
    }
    if p == pass::WATER_EXCLUSION {
        let allowed = in_view && o.flags & (object_flags::AVATAR | object_flags::RIGGED) == 0 && o.avatar >= n;
        return (if allowed { 1 << BIN_WATER_EXCLUSION } else { 0 }, 0, visible);
    }
    let mut m = 0u32;
    let mut kept = 0u32;
    let rigged = o.flags & (object_flags::RIGGED | object_flags::AVATAR) != 0;
    let caster = casts && (p != pass::BLEND || rigged || fl & frame_flags::BLEND_CASTS != 0);
    if caster || (layers | beside) != 0 {
        let depth_only =
            (p == pass::OPAQUE || (p == pass::OPAQUE_2S && fl & frame_flags::SHADOW_SIDES == 0)) && fl & frame_flags::SHADOW_ALPHA_ALL == 0;
        let bin = if depth_only { BIN_SHADOW } else { BIN_SHADOW_ALPHA };
        // Every fallback in world_sphere keeps the original radius. A
        // matching radius on a valid pose simply keeps that caster too.
        let flags = object_flags::RIGGED | object_flags::POSED;
        let posed = o.flags & flags == flags && r != o.sphere[3];
        let cascades = frame.cascades.map(|m| Mat4::from_cols_array_2d(&m));
        for (k, cm) in cascades.iter().enumerate() {
            // in a layer: drawn where the layer is made again, or with its
            // share of a layer being made, and first in the bin; of a share
            // the layer does not hold yet, as the rest is, by the rules of
            // a frame without layers. While another layer is made beside
            // the cascade's, which serves as it stands: drawn with its share
            // of that one, and as the rest where the serving layer no
            // longer holds its part of the tile
            let layer = layers >> k & 1 != 0;
            let [now, shares, made, other] = frame.kept_share[k];
            let (again, plain) = if other != 0 {
                (beside >> k & 1 != 0, !layer || in_kept_rects(frame, k, c, r))
            } else {
                let share = kept_share(o.sphere, shares);
                let again = layer && in_cascade(cm, c, r) && (in_kept_rects(frame, k, c, r) || share == now);
                (again, !layer || (!again && share >= made))
            };
            kept |= u32::from(again) << k;
            let drawn = again
                || (plain
                    && caster
                    && in_cascade(cm, c, r)
                    && casts_into(&frame.shadow_planes[k], c, r)
                    && !(depth_only && merged_from_finer(&cascades, &frame.shadow_planes, frame.dist[3], k, c, r))
                    && !(posed && misses_receivers(frame, k, c, r, depth_only)));
            if drawn {
                m |= 1 << (bin + k);
            }
        }
    }
    let spot_caster = caster || (still && shadow_reach && (p != pass::BLEND || fl & frame_flags::BLEND_CASTS != 0));
    if spot_caster || shelters {
        let moves = o.flags & (object_flags::AVATAR | object_flags::RIGGED | object_flags::PHYSICAL) != 0 || o.avatar < n;
        for (k, planes) in frame.spots.iter().enumerate() {
            let shelter = k == shelter_map && fl & frame_flags::SPOT_SHELTER != 0;
            // a kept map: what stands still alone while it is drawn to be
            // kept, then the rest alone, over it
            let left_out = !shelter && ((frame.held[0] >> k & 1 != 0 && !still) || (frame.held[1] >> k & 1 != 0 && still));
            // (the shelter map takes what the camera's culling leaves, as
            // it did)
            let takes = if shelter { sized } else { spot_caster };
            if takes && fl & (frame_flags::SPOT << k) != 0 && sphere_in(planes, c, r) && !(shelter && moves) && !left_out {
                m |= 1 << (BIN_SPOT + k);
            }
        }
    }
    if probe_caster && (p != pass::BLEND || fl & frame_flags::BLEND_CASTS != 0) {
        m |= 1 << BIN_PROBE_SHADOW;
    }
    let solid = (pass::OPAQUE..=pass::MASK_2S).contains(&p);
    if reflects && solid {
        if (fl & frame_flags::WATER != 0 && sphere_in(&frame.water, c, r))
            || (fl & frame_flags::WATER_AIR != 0 && sphere_in(&frame.water_air, c, r))
        {
            m |= 1 << BIN_REFL_WATER;
        }
        if fl & frame_flags::MIRROR != 0 && sphere_in(&frame.mirror, c, r) {
            m |= 1 << BIN_REFL_MIRROR;
        }
    }
    if captured && solid {
        m |= 1 << BIN_PROBE;
    }
    if in_view && solid {
        // an opaque face that fades is drawn with the masked ones
        let dithered = gone > 0 && p <= pass::OPAQUE_2S;
        m |= 1 << (p - pass::OPAQUE + if dithered { 2 } else { 0 });
    }
    (m, kept, visible)
}

/// `in_bin` of cull.wgsl: bin `b` holds a face of mask `m`.
pub fn in_bin(m: u32, kept: u32, b: usize) -> bool {
    if b >= BIN_KEPT {
        let (first, k) = if b >= BIN_KEPT_ALPHA {
            (BIN_SHADOW_ALPHA, b - BIN_KEPT_ALPHA)
        } else {
            (BIN_SHADOW, b - BIN_KEPT)
        };
        return (m >> (first + k)) & (kept >> k) & 1 != 0;
    }
    let weather = m & MASK_WEATHER != 0;
    if b >= BIN_WEATHER {
        return weather && (m >> (b - BIN_WEATHER)) & 1 != 0;
    }
    (m >> b) & 1 != 0 && !(weather && b < MAIN_BINS)
}

/// Lanes of `pack_bins`.
const PACK_LANES: usize = BINS.div_ceil(4);

/// `pack_bins` of cull.wgsl: one 8-bit counter per bin, four per lane.
pub fn pack_bins(m: u32, kept: u32) -> [u32; PACK_LANES] {
    let mut v = [0u32; PACK_LANES];
    for b in 0..BINS {
        if in_bin(m, kept, b) {
            v[b >> 2] += 1 << ((b & 3) * 8);
        }
    }
    v
}

/// The bin that counts the kept casters of a cascade's bin (cull.wgsl
/// `kept_bin`), if `b` is one.
pub fn kept_bin(b: usize) -> Option<usize> {
    if (BIN_SHADOW..BIN_SHADOW + 3).contains(&b) {
        Some(BIN_KEPT + b - BIN_SHADOW)
    } else if (BIN_SHADOW_ALPHA..BIN_SHADOW_ALPHA + 3).contains(&b) {
        Some(BIN_KEPT_ALPHA + b - BIN_SHADOW_ALPHA)
    } else {
        None
    }
}

/// The draws of a bin in the order cs_scatter writes them, from its faces in
/// record order (each with its mask and the cascades whose layer takes it):
/// in a cascade's bin what its layer takes comes first, then the rest.
pub fn bin_order(faces: &[(u32, u32, u32)], b: usize) -> Vec<u32> {
    let held = |&&(_, m, kept): &&(u32, u32, u32)| kept_bin(b).is_some_and(|kb| in_bin(m, kept, kb));
    let of = |first: bool| faces.iter().filter(move |f| in_bin(f.1, f.2, b) && held(f) == first).map(|f| f.0);
    of(true).chain(of(false)).collect()
}

/// Rank of each face in each of its bins inside one workgroup of the
/// scatter pass, as cull.wgsl computes it (inclusive prefix sum of the
/// packed counters minus the face's own): reference for the tests.
pub fn workgroup_ranks(masks: &[(u32, u32)]) -> Vec<[u32; BINS]> {
    let mut acc = [0u32; PACK_LANES];
    masks
        .iter()
        .map(|&(m, kept)| {
            let own = pack_bins(m, kept);
            for (a, o) in acc.iter_mut().zip(own) {
                *a += o;
            }
            let mut r = [0u32; BINS];
            for (b, rb) in r.iter_mut().enumerate() {
                let excl = acc[b >> 2] - own[b >> 2];
                *rb = (excl >> ((b & 3) * 8)) & 0xff;
            }
            r
        })
        .collect()
}

/// Elements per dirty chunk of a mirrored table: small enough that
/// scattered updates (worn attachments, avatars) do not drag big untouched
/// ranges along; neighbouring chunks are still uploaded in one write.
pub(crate) const CHUNK: usize = 64;

/// AURORA_SYNC_SLICE: whole chunks are uploaded, as before the uploads
/// were cut to the changed elements (comparison).
static WHOLE_CHUNKS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Upload whole dirty chunks of the mirrored tables (draw records, culling
/// tables) instead of their changed elements only.
pub fn set_whole_chunk_uploads(on: bool) {
    WHOLE_CHUNKS.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Changed elements of a mirrored table, by chunk: the span they cover in
/// each chunk, coalesced into upload ranges.
///
/// A range runs from the first changed element of a run of dirty chunks to
/// the last one: as many writes as with whole chunks, without the untouched
/// elements before and after (one record that moves alone in its chunk was
/// sent with its 63 neighbours, 16 KB for 256 bytes).
#[derive(Default, Debug)]
pub(crate) struct DirtyChunks {
    /// First changed element of each chunk and the one after the last,
    /// within the chunk; equal: nothing changed.
    spans: Vec<(u8, u8)>,
    any: bool,
}

impl DirtyChunks {
    /// Mark all changed entries of a range, including the two partial edge chunks.
    fn mark_range(&mut self, range: std::ops::Range<usize>) {
        if range.is_empty() {
            return;
        }
        self.mark(range.start);
        self.mark(range.end - 1);
        let first = range.start / CHUNK;
        let last = (range.end - 1) / CHUNK;
        if first < last {
            self.spans[first].1 = CHUNK as u8;
            self.spans[last].0 = 0;
            self.spans[first + 1..last].fill((0, CHUNK as u8));
        }
    }

    pub(crate) fn mark(&mut self, i: usize) {
        let (c, at) = (i / CHUNK, (i % CHUNK) as u8);
        if self.spans.len() <= c {
            self.spans.resize(c + 1, (0, 0));
        }
        let s = &mut self.spans[c];
        *s = if s.0 == s.1 { (at, at + 1) } else { (s.0.min(at), s.1.max(at + 1)) };
        self.any = true;
    }

    pub(crate) fn clear(&mut self) {
        self.spans.iter_mut().for_each(|s| *s = (0, 0));
        self.any = false;
    }

    pub(crate) fn any(&self) -> bool {
        self.any
    }

    /// A chunk's span can include unchanged entries between two edits.
    pub(crate) fn may_be_dirty(&self, i: usize) -> bool {
        let at = (i % CHUNK) as u8;
        self.any && self.spans.get(i / CHUNK).is_some_and(|&(lo, hi)| lo <= at && at < hi)
    }

    /// Element ranges to upload (clipped to `len`); clears the marks.
    pub(crate) fn take_ranges(&mut self, len: usize) -> Vec<std::ops::Range<usize>> {
        self.take_ranges_as(len, WHOLE_CHUNKS.load(std::sync::atomic::Ordering::Relaxed))
    }

    fn take_ranges_as(&mut self, len: usize, whole: bool) -> Vec<std::ops::Range<usize>> {
        let mut out = Vec::new();
        if !self.any {
            return out;
        }
        let mut c = 0;
        while c < self.spans.len() {
            if self.spans[c].0 == self.spans[c].1 {
                c += 1;
                continue;
            }
            let start = c;
            let first = self.spans[c].0 as usize;
            let mut last = 0;
            while c < self.spans.len() && self.spans[c].0 != self.spans[c].1 {
                last = self.spans[c].1 as usize;
                self.spans[c] = (0, 0);
                c += 1;
            }
            let (a, b) = if whole {
                (start * CHUNK, c * CHUNK)
            } else {
                (start * CHUNK + first, (c - 1) * CHUNK + last)
            };
            let b = b.min(len);
            if a < b {
                out.push(a..b);
            }
        }
        self.any = false;
        out
    }
}

/// The entries of a mirrored table that changed, for a reader that follows
/// the changes instead of comparing every entry each frame (the ray
/// tracer's faces, rt_shadows.rs `gather`): each entry once, until taken.
/// Off until a reader asks, so that nothing piles up unread.
#[derive(Default, Debug)]
pub(crate) struct Touched {
    on: bool,
    /// The entries in `ids`, a bit each.
    bits: Vec<u64>,
    ids: Vec<u32>,
}

impl Touched {
    /// Starts following the changes: whether it already did (what changed
    /// before is not known).
    pub(crate) fn watch(&mut self) -> bool {
        std::mem::replace(&mut self.on, true)
    }

    /// Stops following: nothing is kept until the next `watch`.
    pub(crate) fn unwatch(&mut self) {
        self.on = false;
        self.bits.clear();
        self.ids.clear();
    }

    pub(crate) fn mark(&mut self, i: usize) {
        if !self.on {
            return;
        }
        let (word, bit) = (i / 64, 1u64 << (i % 64));
        if self.bits.len() <= word {
            self.bits.resize(word + 1, 0);
        }
        if self.bits[word] & bit == 0 {
            self.bits[word] |= bit;
            self.ids.push(i as u32);
        }
    }

    /// Adds the changed entries to `into`, and starts again.
    pub(crate) fn take(&mut self, into: &mut Vec<u32>) {
        for &id in &self.ids {
            self.bits[id as usize / 64] = 0;
        }
        into.append(&mut self.ids);
    }
}

/// Storage buffer mirrored on the CPU; only changed chunks are uploaded.
pub struct GpuTable<T: Pod + PartialEq> {
    label: &'static str,
    buffer: wgpu::Buffer,
    mirror: Vec<T>,
    fill: T,
    dirty: DirtyChunks,
    /// The entries whose change `differs` tells, for `take_touched`.
    touched: Touched,
    differs: Option<fn(&T, &T) -> bool>,
    /// What `bounds` told of the entries that changed, for `take_bounds`.
    bounds: Option<fn(&T, &T, &mut Vec<[f32; 4]>)>,
    changed_bounds: Vec<[f32; 4]>,
    /// Bumped when the buffer is reallocated (bind groups must follow).
    pub generation: u64,
    /// Bytes sent by the last `flush`.
    pub uploaded: u64,
    /// The buffer could not grow (video memory full): when to try again.
    backoff: Backoff,
}

impl<T: Pod + PartialEq> GpuTable<T> {
    pub fn new(device: &wgpu::Device, label: &'static str, cap: usize, fill: T) -> Self {
        GpuTable {
            label,
            buffer: device.create_buffer(&Self::desc(label, cap.max(1))),
            mirror: Vec::with_capacity(cap),
            fill,
            dirty: DirtyChunks::default(),
            touched: Touched::default(),
            differs: None,
            bounds: None,
            changed_bounds: Vec::new(),
            generation: 0,
            uploaded: 0,
            backoff: Backoff::default(),
        }
    }

    /// Follows the entries that change in a way `differs` tells (from what
    /// they were to what they are), for `take_touched`: whether it already
    /// did.
    pub(crate) fn watch(&mut self, differs: fn(&T, &T) -> bool) -> bool {
        self.differs = Some(differs);
        self.touched.watch()
    }

    /// Stops following the changes (`watch`).
    pub(crate) fn unwatch(&mut self) {
        self.differs = None;
        self.touched.unwatch();
    }

    /// Adds the entries that changed since the last call to `into`.
    pub(crate) fn take_touched(&mut self, into: &mut Vec<u32>) {
        self.touched.take(into);
    }

    /// Follows, for `take_bounds`, what `bounds` adds for each entry that
    /// changes (from what it was to what it is): whether it already did. A
    /// second follower beside `watch`, which only one can read.
    pub(crate) fn watch_bounds(&mut self, bounds: fn(&T, &T, &mut Vec<[f32; 4]>)) -> bool {
        self.bounds.replace(bounds).is_some()
    }

    /// Moves what the changes since the last call left to `into`: false
    /// when there were more than `most`, and none is given.
    pub(crate) fn take_bounds(&mut self, into: &mut Vec<[f32; 4]>, most: usize) -> bool {
        let fits = self.changed_bounds.len() <= most;
        if fits {
            into.append(&mut self.changed_bounds);
        }
        self.changed_bounds.clear();
        fits
    }

    fn desc(label: &str, cap: usize) -> wgpu::BufferDescriptor<'_> {
        wgpu::BufferDescriptor {
            label: Some(label),
            size: (cap * std::mem::size_of::<T>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }
    }

    pub fn len(&self) -> usize {
        self.mirror.len()
    }

    /// Prefix available to shaders after flush, even if growth failed.
    pub(crate) fn gpu_len(&self) -> usize {
        self.len().min(self.buffer.size() as usize / std::mem::size_of::<T>())
    }

    pub fn is_empty(&self) -> bool {
        self.mirror.is_empty()
    }

    pub fn get(&self, i: usize) -> Option<&T> {
        self.mirror.get(i)
    }

    /// Every entry, in order.
    pub fn entries(&self) -> &[T] {
        &self.mirror
    }

    pub fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    /// Set entry `i` (the table grows with the fill value); unchanged
    /// entries are not uploaded again.
    pub fn set(&mut self, i: usize, v: T) {
        if i >= self.mirror.len() {
            if v == self.fill {
                return;
            }
            let from = self.mirror.len();
            self.mirror.resize(i + 1, self.fill);
            for k in from..=i {
                self.dirty.mark(k);
            }
        }
        if self.mirror[i] != v {
            if self.differs.is_some_and(|differs| differs(&self.mirror[i], &v)) {
                self.touched.mark(i);
            }
            if let Some(bounds) = self.bounds {
                bounds(&self.mirror[i], &v, &mut self.changed_bounds);
            }
            self.mirror[i] = v;
            self.dirty.mark(i);
        }
    }

    /// Replace every entry of an unwatched range. Used for whole job
    /// allocations whose entries all change together. Watched tables
    /// need the per-entry checks of set instead.
    pub(crate) fn rewrite_unwatched(&mut self, range: std::ops::Range<usize>) -> &mut [T] {
        assert!(self.differs.is_none());
        if range.is_empty() {
            return &mut [];
        }
        let start = range.start.min(self.mirror.len());
        if range.end > self.mirror.len() {
            self.mirror.resize(range.end, self.fill);
        }
        self.dirty.mark_range(start..range.end);
        &mut self.mirror[range]
    }

    /// At least `len` entries (new ones hold the fill value).
    pub fn ensure_len(&mut self, len: usize) {
        let from = self.mirror.len();
        if len > from {
            self.mirror.resize(len, self.fill);
            self.dirty.mark_range(from..len);
        }
    }

    /// Every entry back to the fill value.
    pub fn reset(&mut self) {
        let fill = self.fill;
        for i in 0..self.mirror.len() {
            if self.mirror[i] != fill {
                if self.differs.is_some_and(|differs| differs(&self.mirror[i], &fill)) {
                    self.touched.mark(i);
                }
                if let Some(bounds) = self.bounds {
                    bounds(&self.mirror[i], &fill, &mut self.changed_bounds);
                }
                self.mirror[i] = fill;
                self.dirty.mark(i);
            }
        }
    }

    /// Drop unused trailing entries from a table whose consumer has a
    /// separate length. A later extension through set marks the gap dirty.
    pub(crate) fn trim_fill(&mut self) {
        while self.mirror.last() == Some(&self.fill) {
            self.mirror.pop();
        }
    }

    /// Record the upload of the changed chunks in the frame's journal.
    pub fn flush(&mut self, device: &wgpu::Device, writes: &mut GpuWrites) {
        let size = std::mem::size_of::<T>();
        let needed = (self.mirror.len() * size) as u64;
        if needed > self.buffer.size() && grow_upload_buffer(device, &mut self.buffer, &mut self.backoff, self.label, needed) {
            self.generation += 1;
            writes.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&self.mirror));
            self.uploaded = needed;
            self.dirty.clear();
            return;
        }
        self.flush_existing(writes);
    }

    /// Upload only the part that already fits, without allocating.
    pub(crate) fn flush_existing(&mut self, writes: &mut GpuWrites) {
        let size = std::mem::size_of::<T>();
        self.uploaded = 0;
        // (while the buffer could not grow, what it has no room for waits:
        // the growth writes the whole table)
        let fits = self.buffer.size() as usize / size;
        for r in self.dirty.take_ranges(self.mirror.len()) {
            let r = r.start.min(fits)..r.end.min(fits);
            if r.is_empty() {
                continue;
            }
            writes.write_buffer(&self.buffer, (r.start * size) as u64, bytemuck::cast_slice(&self.mirror[r.clone()]));
            self.uploaded += (r.len() * size) as u64;
        }
    }
}

/// Bin sizes and statistics of a frame, read back a frame or two later.
#[derive(Debug, Clone, Copy, Default)]
pub struct CullCounts {
    pub bins: [u32; BIN_WEATHER],
    /// The bins from `BIN_WEATHER`.
    pub weather: [u32; MAIN_BINS],
    pub visible_objects: u32,
    pub triangles: u32,
    /// Main-bin draws hidden by the occlusion.
    pub hidden: u32,
    /// Their triangles, all in `triangles`.
    pub hidden_triangles: u32,
    /// Triangles with water or snow on them, in view and not hidden, all in
    /// `triangles`.
    pub weather_triangles: u32,
    /// Matrices, draws and input triangles selected by the depth pass.
    pub skin_keys: u32,
    pub skin_jobs: u32,
    pub skin_triangles: u32,
    /// Faces drawn this frame whose index range was past the index buffer
    /// (drawn with no index, each counted once).
    pub clamped_faces: u32,
    /// With `frame_flags::SHADOW_STATS`, per cascade: triangles of its
    /// casters, its rigged casters (avatars and rigged meshes) and their
    /// triangles.
    pub shadow_triangles: [u32; 3],
    pub shadow_rigged: [u32; 3],
    pub shadow_rigged_triangles: [u32; 3],
    /// Per cascade: casters of its bins left out of the map, which the light
    /// does not reach (shadow_occlusion.rs), and their triangles.
    pub shadow_left: [u32; 3],
    pub shadow_left_triangles: [u32; 3],
    /// With `frame_flags::SHADOW_STATS`: triangles drawn into the probe
    /// capture.
    pub probe_triangles: u32,
    /// The `frame_flags` of the frame counted.
    pub flags: u32,
    /// Raised at each readback: a frame that reads the same number reads
    /// the same counts again.
    pub seq: u64,
}

impl CullCounts {
    /// Triangles of the solid faces in view and not hidden, but for those
    /// with water or snow on them, which the shade-once pass does not light.
    pub fn solid_triangles(&self) -> u64 {
        let shown = self.triangles.saturating_sub(self.hidden_triangles);
        u64::from(shown.saturating_sub(self.weather_triangles))
    }

    /// The draws of the main view with water or snow on them.
    pub fn weather_draws(&self) -> u32 {
        self.weather.iter().sum()
    }

    pub fn main_draws(&self) -> u32 {
        self.bins[..MAIN_BINS].iter().sum::<u32>() + self.weather_draws()
    }

    /// Casters drawn in cascade `k`, depth only and alpha tested.
    pub fn cascade_draws(&self, k: usize) -> u32 {
        (self.bins[BIN_SHADOW + k] + self.bins[BIN_SHADOW_ALPHA + k]).saturating_sub(self.shadow_left[k])
    }

    pub fn shadow_draws(&self) -> u32 {
        (0..3).map(|k| self.cascade_draws(k)).sum()
    }
}

fn storage(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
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

fn uniform(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn entry(binding: u32, b: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: b.as_entire_binding(),
    }
}

/// The scene's side of the GPU culling, on the main thread.
pub struct CullTables {
    /// Objects table (indexed like the scene's object slab).
    pub objects: GpuTable<CullObject>,
    /// Joint boxes of the rigged geometries the GPU poses (a range each,
    /// `CullObject::boxes`).
    pub boxes: GpuTable<JointBox>,
    /// Last counts read back by the render thread (a few frames old).
    pub last: CullCounts,
}

impl CullTables {
    pub fn new(device: &wgpu::Device) -> Self {
        CullTables {
            objects: GpuTable::new(device, "cull objects", 4096, CullObject::NONE),
            boxes: GpuTable::new(device, "cull joint boxes", 1024, JointBox::NONE),
            last: CullCounts::default(),
        }
    }
}

/// The scene's buffers the culling reads (handles of the frame's packet).
pub struct CullInputs<'a> {
    pub faces: &'a wgpu::Buffer,
    pub objects: &'a wgpu::Buffer,
    pub palettes: &'a wgpu::Buffer,
    pub skin_binds: &'a wgpu::Buffer,
    pub boxes: &'a wgpu::Buffer,
    /// The avatars' wet memory (`AVATAR_WET_BLOCKS` blocks).
    pub wet_memory: wgpu::BindingResource<'a>,
}

pub struct GpuCull {
    spheres_layout: wgpu::BindGroupLayout,
    lists_layout: wgpu::BindGroupLayout,
    occlude_layout: wgpu::BindGroupLayout,
    sphere_pass: wgpu::ComputePipeline,
    classify: wgpu::ComputePipeline,
    scan: wgpu::ComputePipeline,
    scatter: wgpu::ComputePipeline,
    occlude: wgpu::ComputePipeline,
    frame: wgpu::Buffer,
    args: wgpu::Buffer,
    /// Slots per bin (argument region).
    cap: u32,
    counts: wgpu::Buffer,
    masks: wgpu::Buffer,
    /// Raised each time `masks` is made again.
    masks_made: u64,
    group_data: wgpu::Buffer,
    /// This frame: faces tested and classify workgroups.
    faces: u32,
    groups: u32,
    readback: Vec<(wgpu::Buffer, Arc<AtomicBool>, bool)>,
    /// The `frame_flags` of this frame (`prepare`), and of the frame each
    /// readback slot holds.
    frame_flags: u32,
    slot_flags: [std::cell::Cell<u32>; 3],
    /// Readback slot of this frame's copy (set while the frame's draw
    /// closures borrow the bins).
    copied: std::cell::Cell<Option<usize>>,
    /// Last counts read back.
    pub last: CullCounts,
    /// Largest clamped-face count logged this session (`new_clamped_max`).
    clamped_logged: u32,
    max_groups: u32,
    /// World sphere of each object this frame (`cs_spheres`), and the
    /// objects it has room for.
    spheres: wgpu::Buffer,
    sphere_cap: u32,
    /// This frame: objects of the scene's table.
    objects: u32,
    face_backoff: Backoff,
    sphere_backoff: Backoff,
}

impl GpuCull {
    /// The GPU lists need indirect draw counts and enough storage buffers;
    /// AURORA_CPU_CULL=1 keeps the CPU lists (comparison).
    pub fn supported(device: &wgpu::Device) -> bool {
        static FORCE_CPU: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let force_cpu = *FORCE_CPU.get_or_init(|| std::env::var_os("AURORA_CPU_CULL").is_some_and(|v| v != "0"));
        !force_cpu
            && device.features().contains(wgpu::Features::MULTI_DRAW_INDIRECT_COUNT)
            && device.limits().max_storage_buffers_per_shader_stage >= 8
    }

    /// Whether the complete scene fits the GPU lists. Checked before the
    /// scene chooses which lists to build, so a limit never hides faces.
    pub fn fits(device: &wgpu::Device, faces: usize, objects: usize) -> bool {
        let limits = device.limits();
        faces <= face_capacity(&limits) as usize && objects <= sphere_capacity(&limits) as usize
    }

    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("cull"),
            source: wgpu::ShaderSource::Wgsl(
                format!("{}\n{}", include_str!("shaders/hiz_test.wgsl"), include_str!("shaders/cull.wgsl")).into(),
            ),
        });
        let spheres_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cull spheres"),
            entries: &[
                uniform(0),
                storage(2, true),
                storage(10, true),
                storage(11, true),
                storage(12, true),
                storage(13, false),
                storage(14, true),
            ],
        });
        let lists_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cull lists"),
            entries: &[
                uniform(0),
                storage(1, true),
                storage(2, true),
                storage(3, false),
                storage(4, false),
                storage(5, false),
                storage(6, false),
                storage(7, false),
                storage(13, false),
            ],
        });
        let occlude_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cull occlusion"),
            entries: &[
                uniform(0),
                storage(1, true),
                storage(2, true),
                storage(3, false),
                storage(6, false),
                storage(7, false),
                uniform(8),
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                storage(13, false),
            ],
        });
        let pipeline = |layout: &wgpu::BindGroupLayout, entry: &str| {
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(entry),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pl),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let sphere_pass = pipeline(&spheres_layout, "cs_spheres");
        let classify = pipeline(&lists_layout, "cs_classify");
        let scan = pipeline(&lists_layout, "cs_scan");
        let scatter = pipeline(&lists_layout, "cs_scatter");
        let occlude = pipeline(&occlude_layout, "cs_occlude");
        let frame = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cull frame"),
            size: std::mem::size_of::<CullFrame>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let counts = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cull counts"),
            size: (COUNTS * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cap = 4096.min(face_capacity(&device.limits()));
        let mut s = GpuCull {
            spheres_layout,
            lists_layout,
            occlude_layout,
            sphere_pass,
            classify,
            scan,
            scatter,
            occlude,
            frame,
            args: Self::make_args(device, cap),
            cap,
            counts,
            masks: device.create_buffer(&Self::masks_desc(cap)),
            masks_made: 0,
            group_data: Self::make_storage(device, "cull groups", (cap / CLASSIFY_GROUP) as u64 * BINS as u64 * 4),
            faces: 0,
            groups: 0,
            readback: Vec::new(),
            frame_flags: 0,
            slot_flags: Default::default(),
            copied: std::cell::Cell::new(None),
            last: CullCounts::default(),
            clamped_logged: 0,
            max_groups: device.limits().max_compute_workgroups_per_dimension,
            spheres: Self::make_storage(device, "cull spheres", 4096 * 16),
            sphere_cap: 4096,
            objects: 0,
            face_backoff: Backoff::default(),
            sphere_backoff: Backoff::default(),
        };
        s.readback = (0..3)
            .map(|_| {
                let b = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("cull readback"),
                    size: crate::readback::readback_size((COUNTS * 4) as u64),
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                (b, Arc::new(AtomicBool::new(false)), false)
            })
            .collect();
        s
    }

    fn make_storage(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
        device.create_buffer(&Self::storage_desc(label, size))
    }

    /// (copied out by the tests only)
    fn masks_desc(cap: u32) -> wgpu::BufferDescriptor<'static> {
        wgpu::BufferDescriptor {
            label: Some("cull masks"),
            size: u64::from(cap) * MASK_BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        }
    }

    fn storage_desc(label: &str, size: u64) -> wgpu::BufferDescriptor<'_> {
        wgpu::BufferDescriptor {
            label: Some(label),
            size: size.max(16),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }
    }

    fn make_args(device: &wgpu::Device, cap: u32) -> wgpu::Buffer {
        device.create_buffer(&Self::args_desc(cap))
    }

    fn args_desc(cap: u32) -> wgpu::BufferDescriptor<'static> {
        wgpu::BufferDescriptor {
            label: Some("cull args"),
            size: REGIONS as u64 * cap as u64 * std::mem::size_of::<DrawIndexedIndirect>() as u64,
            // copy source: GPU test read-back
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }
    }

    /// Each face's bins and `edge_fade`, for the fragment shaders, and how
    /// many times the buffer was made.
    pub fn masks(&self) -> (&wgpu::Buffer, u64) {
        (&self.masks, self.masks_made)
    }

    /// Size the buffers for `faces` face slots and upload the frame
    /// parameters (`frame.sizes` and `groups` are filled in here); `objects`:
    /// entries of the scene's object table this frame. `index_count` is the
    /// bound geometry index buffer's length in u16 indices.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        faces: usize,
        objects: usize,
        index_count: u32,
        mut frame: CullFrame,
    ) {
        let limits = device.limits();
        let faces = faces.min(face_capacity(&limits) as usize) as u32;
        let now = std::time::Instant::now();
        if faces > self.cap && self.face_backoff.ready(now) {
            let preferred = faces.next_power_of_two().min(face_capacity(&limits));
            let mut failure = None;
            for cap in fallback_capacities(self.cap, faces - self.cap, preferred, CLASSIFY_GROUP) {
                let buffers = try_buffer(device, &Self::args_desc(cap)).and_then(|args| {
                    let masks = try_buffer(device, &Self::masks_desc(cap))?;
                    let groups = try_buffer(
                        device,
                        &Self::storage_desc("cull groups", u64::from(cap.div_ceil(CLASSIFY_GROUP)) * BINS as u64 * 4),
                    )?;
                    Ok((args, masks, groups))
                });
                match buffers {
                    Ok((args, masks, groups)) => {
                        self.args = args;
                        self.masks = masks;
                        self.masks_made += 1;
                        self.group_data = groups;
                        self.cap = cap;
                        self.face_backoff.succeeded();
                        failure = None;
                        log::info!("GPU culling: {cap} slots per bin");
                        break;
                    }
                    Err(e) => failure = Some(e),
                }
            }
            if let Some(e) = failure {
                if !self.face_backoff.waiting() {
                    log::warn!(
                        "GPU culling buffers not grown ({e}): keeping {} slots until video memory is available",
                        self.cap
                    );
                }
                self.face_backoff.failed(now);
            }
        }
        let objects = objects.min(sphere_capacity(&limits) as usize) as u32;
        if objects > self.sphere_cap && self.sphere_backoff.ready(now) {
            let preferred = objects.next_power_of_two().min(sphere_capacity(&limits));
            let mut failure = None;
            for cap in fallback_capacities(self.sphere_cap, objects - self.sphere_cap, preferred, 1) {
                match try_buffer(device, &Self::storage_desc("cull spheres", u64::from(cap) * 16)) {
                    Ok(spheres) => {
                        self.spheres = spheres;
                        self.sphere_cap = cap;
                        self.sphere_backoff.succeeded();
                        failure = None;
                        break;
                    }
                    Err(e) => failure = Some(e),
                }
            }
            if let Some(e) = failure {
                if !self.sphere_backoff.waiting() {
                    log::warn!(
                        "GPU culling spheres not grown ({e}): keeping {} objects until video memory is available",
                        self.sphere_cap
                    );
                }
                self.sphere_backoff.failed(now);
            }
        }
        let faces = faces.min(self.cap);
        let objects = objects.min(self.sphere_cap);
        self.objects = objects;
        self.faces = faces;
        self.groups = faces.div_ceil(CLASSIFY_GROUP).max(1);
        frame.sizes[0] = faces;
        frame.sizes[1] = objects;
        frame.sizes[2] = self.cap;
        frame.groups[0] = self.groups;
        frame.groups[2] = index_count;
        self.frame_flags = frame.sizes[3];
        queue.write_buffer(&self.frame, 0, bytemuck::bytes_of(&frame));
    }

    /// The objects' world spheres, then classify, scan and scatter: this
    /// frame's bins.
    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        scene: &CullInputs,
        visibility: &wgpu::Buffer,
        timestamps: Option<wgpu::ComputePassTimestampWrites>,
    ) {
        let spheres_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cull spheres"),
            layout: &self.spheres_layout,
            entries: &[
                entry(0, &self.frame),
                entry(2, scene.objects),
                entry(10, scene.palettes),
                entry(11, scene.skin_binds),
                entry(12, scene.boxes),
                entry(13, &self.spheres),
                wgpu::BindGroupEntry {
                    binding: 14,
                    resource: scene.wet_memory.clone(),
                },
            ],
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cull lists"),
            layout: &self.lists_layout,
            entries: &[
                entry(0, &self.frame),
                entry(1, scene.faces),
                entry(2, scene.objects),
                entry(3, visibility),
                entry(4, &self.masks),
                entry(5, &self.group_data),
                entry(6, &self.counts),
                entry(7, &self.args),
                entry(13, &self.spheres),
            ],
        });
        encoder.clear_buffer(&self.counts, 0, None);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gpu culling"),
            timestamp_writes: timestamps,
        });
        pass.set_pipeline(&self.sphere_pass);
        pass.set_bind_group(0, &spheres_bg, &[]);
        pass.dispatch_workgroups(self.objects.div_ceil(SPHERE_GROUP).max(1), 1, 1);
        pass.set_bind_group(0, &bg, &[]);
        pass.set_pipeline(&self.classify);
        pass.dispatch_workgroups(self.groups, 1, 1);
        pass.set_pipeline(&self.scan);
        pass.dispatch_workgroups(BINS as u32, 1, 1);
        pass.set_pipeline(&self.scatter);
        pass.dispatch_workgroups(self.groups, 1, 1);
    }

    /// Occlusion test of the main bins (after the Hi-Z pyramid of the phase
    /// 1 prepass): hidden draws get instance_count 0, phase 2 arguments.
    pub fn encode_occlusion(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        faces: &wgpu::Buffer,
        objects: &wgpu::Buffer,
        visibility: &wgpu::Buffer,
        occl_params: &wgpu::Buffer,
        hiz: &wgpu::TextureView,
    ) {
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cull occlusion"),
            layout: &self.occlude_layout,
            entries: &[
                entry(0, &self.frame),
                entry(1, faces),
                entry(2, objects),
                entry(3, visibility),
                entry(6, &self.counts),
                entry(7, &self.args),
                entry(8, occl_params),
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(hiz),
                },
                entry(13, &self.spheres),
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gpu culling occlusion"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.occlude);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(self.cap.div_ceil(64).min(self.max_groups), 2 * MAIN_BINS as u32, 1);
    }

    /// Copy this frame's counts for the statistics (mapped after the submit).
    pub fn copy_counts(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(slot) = self.readback.iter().position(|r| !r.2) {
            encoder.copy_buffer_to_buffer(&self.counts, 0, &self.readback[slot].0, 0, (COUNTS * 4) as u64);
            if let Some(flags) = self.slot_flags.get(slot) {
                flags.set(self.frame_flags);
            }
            self.copied.set(Some(slot));
        }
    }

    /// The draw was not submitted. Its chosen slot was never mapped and is
    /// still free. Mapping it now would report an older frame a second time.
    pub(crate) fn discard_count(&self) {
        self.copied.set(None);
    }

    pub fn after_submit(&mut self) {
        let Some(slot) = self.copied.take() else {
            return;
        };
        let (buf, ready, pending) = &mut self.readback[slot];
        let ready = ready.clone();
        *pending = true;
        buf.map_async(wgpu::MapMode::Read, .., move |r| {
            if r.is_ok() {
                ready.store(true, Ordering::Release);
            }
        });
    }

    /// Collect the finished count readbacks (never waits).
    pub fn harvest(&mut self) {
        for (slot, (buf, ready, pending)) in self.readback.iter_mut().enumerate() {
            if *pending && ready.load(Ordering::Acquire) {
                if let Ok(view) = buf.get_mapped_range(..) {
                    let n = crate::readback::u32_array::<COUNTS>(&view[..COUNTS * 4]);
                    let mut c = CullCounts::default();
                    c.bins.copy_from_slice(&n[..BIN_WEATHER]);
                    c.weather.copy_from_slice(&n[BIN_WEATHER..DRAWN_BINS]);
                    c.visible_objects = n[COUNT_VISIBLE];
                    c.triangles = n[COUNT_TRIANGLES];
                    c.hidden = n[COUNT_HIDDEN];
                    c.hidden_triangles = n[COUNT_HIDDEN_TRIS];
                    c.weather_triangles = n[COUNT_WEATHER_TRIS];
                    c.skin_keys = n[COUNT_SKIN_KEYS];
                    c.skin_jobs = n[COUNT_SKIN_JOBS];
                    c.skin_triangles = n[COUNT_SKIN_TRIS];
                    c.clamped_faces = n[COUNT_CLAMPED];
                    let stat = |i: usize| std::array::from_fn(|k| n[COUNT_SHADOW + i * 3 + k]);
                    c.shadow_triangles = stat(0);
                    c.shadow_rigged = stat(1);
                    c.shadow_rigged_triangles = stat(2);
                    c.shadow_left = std::array::from_fn(|k| n[COUNT_SHADOW_LEFT + k]);
                    c.shadow_left_triangles = std::array::from_fn(|k| n[COUNT_SHADOW_LEFT + 3 + k]);
                    c.probe_triangles = n[COUNT_PROBE_TRIS];
                    c.flags = self.slot_flags.get(slot).map_or(0, std::cell::Cell::get);
                    c.seq = self.last.seq + 1;
                    if new_clamped_max(&mut self.clamped_logged, c.clamped_faces) {
                        log::warn!(
                            "GPU culling: {} faces had an index range past the index buffer and were skipped (most this session)",
                            c.clamped_faces
                        );
                    }
                    self.last = c;
                }
                buf.unmap();
                *pending = false;
                ready.store(false, Ordering::Release);
            }
        }
    }

    pub fn args(&self) -> &wgpu::Buffer {
        &self.args
    }

    pub fn counts(&self) -> &wgpu::Buffer {
        &self.counts
    }

    /// Slots per bin: the `max_count` of the indirect count draws.
    pub fn cap(&self) -> u32 {
        self.cap
    }

    /// The bins and the spheres of the frame, for the lists of the sun's
    /// casters (shadow_occlusion.rs). `faces`, `table`: the scene's faces and
    /// objects.
    pub(crate) fn casters<'a>(&'a self, faces: &'a wgpu::Buffer, table: &'a wgpu::Buffer) -> crate::shadow_occlusion::Casters<'a> {
        crate::shadow_occlusion::Casters {
            faces,
            table,
            bins: &self.args,
            counts: &self.counts,
            cap: self.cap,
            slots: self.faces,
            spheres: &self.spheres,
            objects: self.objects,
        }
    }

    /// This frame's cascades leave out the casters the light does not reach:
    /// its counts say how many.
    pub(crate) fn shadows_tested(&mut self) {
        self.frame_flags |= frame_flags::SHADOWS_TESTED;
    }

    /// Byte offset of argument region `r` (a bin or a prepass copy).
    pub fn region_offset(&self, r: usize) -> u64 {
        r as u64 * self.cap as u64 * std::mem::size_of::<DrawIndexedIndirect>() as u64
    }

    /// Byte offset of count `c`: a bin, or `COUNT_PRE1` / `COUNT_PRE2` + bin.
    pub fn count_offset(c: usize) -> u64 {
        c as u64 * 4
    }

    /// Byte offset of the count of what the layer of a kept cascade takes of
    /// its bin `b` (`BIN_SHADOW` or `BIN_SHADOW_ALPHA` + cascade): the first
    /// draws of that bin's region.
    pub fn kept_count_offset(b: usize) -> u64 {
        kept_bin(b).map_or(0, count_of) as u64 * 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skin_ranges_match_the_cull_bins_and_the_record_words() {
        use crate::types::{DrawRecord, flags};
        use std::mem::{offset_of, size_of};
        let classify = include_str!("shaders/skin_depth.wgsl");
        let rig = flags::SKINNED | flags::ANCHORED;
        let test = rig | flags::PLANAR | flags::TERRAIN | flags::LIP_SYNC | flags::TEX_ANIM;
        for (name, value) in [
            ("PRE1", REGION_PRE1),
            ("PRE2", REGION_PRE2),
            ("COUNT1", COUNT_PRE1),
            ("REGIONS", REGIONS),
            ("WIDTH", size_of::<DrawIndexedIndirect>() / 4),
            ("RECORD_WORDS", size_of::<DrawRecord>() / 4),
            ("FLAGS", offset_of!(DrawRecord, flags) / 4),
            ("RIG", rig as usize),
            ("TEST", test as usize),
            ("COUNT_KEYS", COUNT_SKIN_KEYS),
            ("COUNT_JOBS", COUNT_SKIN_JOBS),
            ("COUNT_TRIS", COUNT_SKIN_TRIS),
        ] {
            assert!(classify.contains(&format!("const {name}: u32 = {value}u;")), "{name}");
        }
        let normal = offset_of!(DrawRecord, tex) / 4 + 1;
        assert!(classify.contains(&format!("records[base+{normal}u] != 1u")));
        assert_eq!(flags::PBR, 8);
        assert_eq!(flags::LAYER_RANK_MAX << flags::LAYER_RANK_SHIFT, 0x0700_0000);
        assert_eq!(COUNT_SKIN_KEYS, COUNT_WEATHER_TRIS + 1);
        assert_eq!(COUNT_SKIN_TRIS + 1, COUNT_KEPT);
    }

    #[test]
    fn a_face_going_in_and_out_of_view_logs_once() {
        let mut logged = 0;
        let seen: Vec<bool> = [0, 1, 0, 1, 0, 1, 2, 1, 2, 0]
            .iter()
            .map(|&n| new_clamped_max(&mut logged, n))
            .collect();
        assert_eq!(seen, [false, true, false, false, false, false, true, false, false, false]);
        assert_eq!(logged, 2);
    }

    #[test]
    fn hidden_triangles_and_wet_ones_leave_those_lit_once() {
        let counts = |triangles, hidden_triangles, weather_triangles| CullCounts {
            triangles,
            hidden_triangles,
            weather_triangles,
            ..Default::default()
        };
        assert_eq!(counts(500, 200, 0).solid_triangles(), 300);
        assert_eq!(counts(500, 500, 0).solid_triangles(), 0);
        assert_eq!(counts(0, 7, 0).solid_triangles(), 0);
        assert_eq!(counts(500, 200, 100).solid_triangles(), 200);
        assert_eq!(counts(500, 200, 400).solid_triangles(), 0);
    }

    #[test]
    fn cpu_built_draws_are_bounded_like_the_gpu_ones() {
        let mut ok = crate::types::DrawIndexedIndirect {
            index_count: 6,
            instance_count: 1,
            first_index: 4,
            base_vertex: 0,
            first_instance: 7,
        };
        assert!(!bound_cpu_draw(&mut ok, 10, 8));
        assert_eq!((ok.first_index, ok.index_count, ok.first_instance), (4, 6, 7));
        let mut bad = crate::types::DrawIndexedIndirect {
            index_count: 2,
            first_index: 9,
            ..ok
        };
        assert!(bound_cpu_draw(&mut bad, 10, 8));
        assert_eq!((bad.first_index, bad.index_count, bad.first_instance), (9, 0, 7));
        let mut missing = ok;
        assert!(bound_cpu_draw(&mut missing, 10, 7));
        assert_eq!((missing.first_index, missing.index_count, missing.first_instance), (4, 0, 7));
    }

    #[test]
    fn indirect_index_ranges_are_safe_or_zeroed() {
        assert_eq!(bound_index_range(4, 6, 10), (4, 6, false));
        assert_eq!(bound_index_range(10, 0, 10), (10, 0, false));
        assert_eq!(bound_index_range(9, 2, 10), (9, 0, true));
        assert_eq!(bound_index_range(11, 1, 10), (10, 0, true));
        assert_eq!(bound_index_range(u32::MAX, u32::MAX, 10), (10, 0, true));
        assert_eq!(bound_index_range(0, 1, 0), (0, 0, true));
    }

    #[test]
    fn cull_capacity_respects_the_whole_binding_and_occlusion_dispatch() {
        let mut limits = wgpu::Limits {
            max_buffer_size: 2 << 20,
            max_storage_buffer_binding_size: 2 << 20,
            ..Default::default()
        };
        assert_eq!(face_capacity(&limits), 2432);
        assert_eq!(sphere_capacity(&limits), 32768);
        limits.max_storage_buffer_binding_size = 1 << 20;
        assert_eq!(face_capacity(&limits), 1152);
        assert_eq!(sphere_capacity(&limits), 16384);
        limits.max_compute_workgroups_per_dimension = 16;
        assert_eq!(face_capacity(&limits), 1024);
        assert_eq!(sphere_capacity(&limits), 1024);
    }

    fn wgsl_fields(src: &str, name: &str) -> Vec<String> {
        let start = src.find(&format!("struct {name} {{")).expect("struct in cull.wgsl");
        let body = &src[start..start + src[start..].find('}').expect("end of struct")];
        body.lines()
            .skip(1)
            .filter_map(|l| l.trim().split(':').next())
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty() && !n.starts_with("//"))
            .collect()
    }

    #[test]
    fn layouts_match_wgsl() {
        let src = include_str!("shaders/cull.wgsl");
        assert_eq!(std::mem::size_of::<CullFace>(), 32);
        assert_eq!(
            wgsl_fields(src, "CullFace"),
            ["index_count", "first_index", "base_vertex", "object", "bits", "_p0", "_p1", "_p2"]
        );
        assert_eq!(std::mem::size_of::<CullObject>(), 48);
        assert_eq!(
            wgsl_fields(src, "CullObject"),
            [
                "sphere",
                "flags",
                "avatar",
                "state",
                "anchor",
                "boxes",
                "box_count",
                "binds",
                "arrive"
            ]
        );
        assert_eq!(std::mem::size_of::<JointBox>(), 32);
        assert_eq!(wgsl_fields(src, "JointBox"), ["min", "joint", "max", "_p"]);
        assert_eq!(std::mem::size_of::<SkinBind>(), 80);
        assert_eq!(wgsl_fields(src, "SkinBind"), ["inverse_bind", "joint"]);
        assert!(src.contains(&format!("const POSED_RADIUS_MAX: f32 = {POSED_RADIUS_MAX:?};")));
        assert!(src.contains("const POSED_COORD_MAX: f32 = 1.0e6;") && POSED_COORD_MAX == 1.0e6);
        // Main, water reflection/exterior, mirror, probe and spot frusta;
        // the capture's origin; then 4 matrices, 3 x 12 shadow planes, 11
        // vectors and the kept cascades' (one, three per cascade, their
        // parts to make again and the unsettled casters).
        assert_eq!(
            std::mem::size_of::<CullFrame>(),
            (5 + SPOT_SHADOWS) * 6 * 16
                + 16
                + 4 * 64
                + 3 * SHADOW_PLANES * 16
                + 11 * 16
                + (10 + 3 * KEPT_RECTS + 3 + 7 + UNSETTLED + RESTLESS) * 16
        );
        assert_eq!(
            wgsl_fields(src, "CullFrame"),
            [
                "planes",
                "water",
                "water_air",
                "mirror",
                "probe",
                "probe_eye",
                "spots",
                "cascades",
                "probe_shadow",
                "shadow_planes",
                "eye",
                "dist",
                "sizes",
                "groups",
                "edge",
                "shadow_cone",
                "shadow_reach",
                "held",
                "kept",
                "kept_light",
                "kept_eye",
                "kept_rule",
                "kept_rects",
                "kept_share",
                "kept_beside",
                "kept_beside_near",
                "unsettled",
                "restless"
            ]
        );
        assert!(src.contains(&format!("kept_rects: array<vec4<f32>, {}>,", 3 * KEPT_RECTS)));
        assert!(src.contains("kept_share: array<vec4<u32>, 3>,"));
        assert!(src.contains(&format!("unsettled: array<vec4<f32>, {UNSETTLED}>,")));
        assert!(src.contains(&format!("restless: array<vec4<f32>, {RESTLESS}>,")));
        assert!(src.contains(&format!("const RESTLESS: u32 = {RESTLESS}u;")));
        assert!(src.contains(&format!("const PACK_LANES: u32 = {PACK_LANES}u;")));
        assert!(src.contains(&format!("shadow_planes: array<vec4<f32>, {}>,", 3 * SHADOW_PLANES)));
        assert!(src.contains(&format!("counts: array<atomic<u32>, {COUNTS}>;")));
        assert!(src.contains(&format!("const COUNT_CLAMPED: u32 = {COUNT_CLAMPED}u;")));
        const { assert!(COUNT_CLAMPED < COUNT_PROBE_TRIS && COUNT_PROBE_TRIS < COUNTS) };
        const { assert!(COUNT_SHADOW + SHADOW_STATS <= COUNTS && COUNT_PRE2 + MAIN_BINS <= COUNT_SHADOW) };
        const { assert!(COUNT_SHADOW + SHADOW_STATS <= COUNT_CLAMPED && COUNT_CLAMPED < COUNTS) };
        const {
            assert!(
                COUNT_PROBE_TRIS < COUNT_SHADOW_LEFT
                    && COUNT_SHADOW_LEFT + 6 == COUNT_HIDDEN_TRIS
                    && COUNT_HIDDEN_TRIS < COUNT_WEATHER_TRIS
            )
        };
    }

    #[test]
    fn first_person_visibility_hides_own_head_only_in_the_main_view() {
        let mut frame = frame_for_tests();
        frame.sizes[1] = 3;
        frame.sizes[3] = frame_flags::SHADOWS | frame_flags::REFLECTIONS | frame_flags::WATER | frame_flags::MIRROR;
        let mut objects = vec![
            CullObject {
                flags: object_flags::ACTIVE | object_flags::AVATAR,
                avatar: 0,
                state: avatar_state::FULL,
                ..CullObject::NONE
            };
            3
        ];
        objects[1].flags = object_flags::ACTIVE | object_flags::RIGGED | object_flags::FIRST_PERSON_HIDDEN;
        objects[1].avatar = 0;
        objects[2].avatar = 2;
        let spheres = vec![(Vec3::ZERO, 1.0); 3];
        let faces = [
            CullFace {
                object: 0,
                bits: pass::OPAQUE | FACE_FIRST,
                ..CullFace::NONE
            },
            CullFace {
                object: 0,
                bits: pass::OPAQUE | FACE_FIRST_PERSON_HIDDEN,
                ..CullFace::NONE
            },
            CullFace {
                object: 1,
                bits: pass::OPAQUE | FACE_FIRST,
                ..CullFace::NONE
            },
            CullFace {
                object: 2,
                bits: pass::OPAQUE | FACE_FIRST_PERSON_HIDDEN,
                ..CullFace::NONE
            },
        ];
        let original: Vec<_> = (0..faces.len()).map(|i| face_bins(&frame, &faces, &objects, &spheres, i)).collect();
        assert!(original.iter().all(|v| v.0 & 1 != 0));
        frame.groups[1] = 1;
        frame.sizes[3] |= frame_flags::FIRST_PERSON | frame_flags::SHOW_SELF;
        for (i, original_mask) in original.iter().enumerate() {
            let (mask, _) = face_bins(&frame, &faces, &objects, &spheres, i);
            if i == 1 || i == 2 {
                assert_eq!(mask & 15, 0, "own head/attachment must not enter depth or colour bins");
                assert_eq!(
                    mask & !15,
                    original_mask.0 & !15,
                    "the enabled body's secondary views remain complete"
                );
            } else {
                assert_eq!(mask, original_mask.0, "body and other avatars stay visible");
            }
        }
        frame.sizes[3] &= !frame_flags::SHOW_SELF;
        for i in 0..3 {
            assert_eq!(face_bins(&frame, &faces, &objects, &spheres, i), (0, false));
        }
        assert_eq!(face_bins(&frame, &faces, &objects, &spheres, 3), original[3]);
        frame.sizes[3] &= !frame_flags::FIRST_PERSON;
        for (i, expected) in original.into_iter().enumerate() {
            assert_eq!(
                face_bins(&frame, &faces, &objects, &spheres, i),
                expected,
                "leaving mouselook restores immediately"
            );
        }
    }

    /// The constants shared with the shader have the same values.
    #[test]
    fn constants_match_wgsl() {
        let src = include_str!("shaders/cull.wgsl");
        let value = |name: &str| -> u32 {
            let l = src
                .lines()
                .find(|l| l.starts_with(&format!("const {name}:")))
                .unwrap_or_else(|| panic!("const {name}"));
            let v = l
                .split('=')
                .nth(1)
                .expect("value")
                .trim()
                .trim_end_matches(';')
                .trim_end_matches('u');
            v.parse().unwrap_or_else(|_| panic!("{name}: {v}"))
        };
        let pairs: [(&str, u32); 69] = [
            ("COUNT_WEATHER_TRIS", COUNT_WEATHER_TRIS as u32),
            ("BIN_WEATHER", BIN_WEATHER as u32),
            ("OBJ_BOUNDED", object_flags::BOUNDED),
            ("PALETTE_STRIDE", PALETTE_STRIDE),
            ("AVATAR_SNOW", AVATAR_SNOW),
            ("AVATAR_WATER", AVATAR_WATER),
            ("AVATAR_WET_JOINTS", AVATAR_WET_JOINTS as u32),
            ("F_PROBE_SHADOW", frame_flags::PROBE_SHADOW),
            ("F_SHADOW_SIDES", frame_flags::SHADOW_SIDES),
            ("F_FIRST_PERSON", frame_flags::FIRST_PERSON),
            ("F_SHOW_SELF", frame_flags::SHOW_SELF),
            ("OBJ_FIRST_PERSON_HIDDEN", object_flags::FIRST_PERSON_HIDDEN),
            ("FACE_FIRST_PERSON_HIDDEN", FACE_FIRST_PERSON_HIDDEN),
            ("FACE_ANIMATED", FACE_ANIMATED),
            ("PASS_WATER_EXCLUSION", pass::WATER_EXCLUSION),
            ("BIN_WATER_EXCLUSION", BIN_WATER_EXCLUSION as u32),
            ("BIN_SHADOW_ALPHA", BIN_SHADOW_ALPHA as u32),
            ("BIN_SPOT", BIN_SPOT as u32),
            ("F_SPOT", frame_flags::SPOT),
            ("COUNT_SHADOW", COUNT_SHADOW as u32),
            ("SHADOW_STATS", SHADOW_STATS as u32),
            ("SHADOW_PLANES", SHADOW_PLANES as u32),
            ("PASS_OPAQUE_2S", pass::OPAQUE_2S),
            ("F_SHADOW_STATS", frame_flags::SHADOW_STATS),
            ("F_SHADOW_ALPHA_ALL", frame_flags::SHADOW_ALPHA_ALL),
            ("F_BLEND_CASTS", frame_flags::BLEND_CASTS),
            ("BINS", BINS as u32),
            ("DRAWN_BINS", DRAWN_BINS as u32),
            ("BIN_KEPT", BIN_KEPT as u32),
            ("BIN_KEPT_ALPHA", BIN_KEPT_ALPHA as u32),
            ("COUNT_KEPT", COUNT_KEPT as u32),
            ("KEPT_RECTS", KEPT_RECTS as u32),
            ("UNSETTLED", UNSETTLED as u32),
            ("MAIN_BINS", MAIN_BINS as u32),
            ("BIN_SHADOW", BIN_SHADOW as u32),
            ("BIN_REFL_WATER", BIN_REFL_WATER as u32),
            ("BIN_REFL_MIRROR", BIN_REFL_MIRROR as u32),
            ("BIN_PROBE", BIN_PROBE as u32),
            ("BIN_PROBE_SHADOW", BIN_PROBE_SHADOW as u32),
            ("REGION_PRE1", REGION_PRE1 as u32),
            ("REGION_PRE2", REGION_PRE2 as u32),
            ("COUNT_VISIBLE", COUNT_VISIBLE as u32),
            ("COUNT_TRIANGLES", COUNT_TRIANGLES as u32),
            ("COUNT_HIDDEN", COUNT_HIDDEN as u32),
            ("COUNT_PRE1", COUNT_PRE1 as u32),
            ("COUNT_PRE2", COUNT_PRE2 as u32),
            ("PASS_BITS", pass::BITS),
            ("PASS_HIDDEN", pass::HIDDEN),
            ("PASS_OPAQUE", pass::OPAQUE),
            ("PASS_MASK_2S", pass::MASK_2S),
            ("PASS_BLEND", pass::BLEND),
            ("FACE_FIRST", FACE_FIRST),
            ("OBJ_ACTIVE", object_flags::ACTIVE),
            ("OBJ_AVATAR", object_flags::AVATAR),
            ("OBJ_RIGGED", object_flags::RIGGED),
            ("OBJ_HUD", object_flags::HUD),
            ("OBJ_NO_PROBE", object_flags::NO_PROBE),
            ("OBJ_POSED", object_flags::POSED),
            ("OBJ_HIDDEN", object_flags::HIDDEN),
            ("OBJ_PHYSICAL", object_flags::PHYSICAL),
            ("OBJ_UNSEEN", object_flags::UNSEEN),
            ("F_SPOT_SHELTER", frame_flags::SPOT_SHELTER),
            ("SKELETON_ANCHOR", SKELETON_ANCHOR),
            ("AV_FULL", avatar_state::FULL),
            ("AV_TOO_COMPLEX", avatar_state::TOO_COMPLEX),
            ("AV_LOADING", avatar_state::LOADING),
            ("F_OCCLUSION", frame_flags::OCCLUSION),
            ("COUNT_PROBE_TRIS", COUNT_PROBE_TRIS as u32),
            ("COUNT_HIDDEN_TRIS", COUNT_HIDDEN_TRIS as u32),
        ];
        for (name, v) in pairs {
            assert_eq!(value(name), v, "{name}");
        }
        for (name, v) in [
            ("F_SHADOWS", frame_flags::SHADOWS),
            ("F_REFLECTIONS", frame_flags::REFLECTIONS),
            ("F_WATER", frame_flags::WATER),
            ("F_WATER_AIR", frame_flags::WATER_AIR),
            ("F_MIRROR", frame_flags::MIRROR),
            ("F_PROBE", frame_flags::PROBE),
        ] {
            assert_eq!(value(name), v, "{name}");
        }
        assert!(src.contains(&format!("const MASK_WEATHER: u32 = {MASK_WEATHER:#x}u;")));
        for (name, v) in [
            ("AVATAR_SNOW_MARK", AVATAR_SNOW_MARK),
            ("WATER_MARGIN", WATER_MARGIN),
            ("BODY_MARGIN", BODY_MARGIN),
        ] {
            assert!(src.contains(&format!("const {name}: f32 = {v:?};")), "{name}");
        }
        assert!(src.contains(&format!("const PROBE_CASTER_MIN: f32 = {:?};", crate::probes::CASTER_MIN)));
        const { assert!(REGION_PRE2 + MAIN_BINS == REGIONS && REGION_PRE1 == DRAWN_BINS && BIN_KEPT == DRAWN_BINS) };
    }

    #[test]
    fn touched_entries_are_given_once_when_followed() {
        let mut t = Touched::default();
        let mut ids = Vec::new();
        // not followed: nothing is kept
        t.mark(3);
        t.take(&mut ids);
        assert!(ids.is_empty());
        assert!(!t.watch() && t.watch());
        for i in [3, 700, 3, 64, 700] {
            t.mark(i);
        }
        t.take(&mut ids);
        assert_eq!(ids, [3, 700, 64]);
        // taken: the next changes are new
        t.mark(3);
        t.take(&mut ids);
        assert_eq!(ids, [3, 700, 64, 3]);
        // no longer followed: what was marked is dropped, and the next
        // `watch` starts from nothing
        t.mark(9);
        t.unwatch();
        t.mark(10);
        ids.clear();
        t.take(&mut ids);
        assert!(ids.is_empty());
        assert!(!t.watch());
        t.mark(9);
        t.take(&mut ids);
        assert_eq!(ids, [9]);
    }

    #[test]
    fn dirty_range_marks_match_single_marks() {
        for whole in [false, true] {
            for start in [0, 1, 63, 64, 65, 191] {
                for len in [0, 1, 2, 63, 64, 65, 128, 255, 256] {
                    let mut a = DirtyChunks::default();
                    let mut b = DirtyChunks::default();
                    for i in [3, 65, 127, 253, 590] {
                        a.mark(i);
                        b.mark(i);
                    }
                    for i in start..start + len {
                        a.mark(i);
                    }
                    b.mark_range(start..start + len);
                    assert_eq!(a.spans, b.spans);
                    assert_eq!(a.take_ranges_as(400, whole), b.take_ranges_as(400, whole));
                }
            }
        }
    }

    #[test]
    fn dirty_chunks_coalesce_and_clip() {
        let mut d = DirtyChunks::default();
        assert!(d.take_ranges_as(1000, true).is_empty());
        d.mark(3);
        d.mark(70);
        d.mark(300);
        assert_eq!(d.take_ranges_as(310, true), vec![0..128, 256..310]);
        assert!(d.take_ranges_as(310, true).is_empty());
    }

    /// The same writes as with whole chunks, cut to the changed elements.
    #[test]
    fn dirty_ranges_stop_at_the_changed_elements() {
        let mut d = DirtyChunks::default();
        assert!(d.take_ranges_as(1000, false).is_empty() && !d.any());
        // one element alone, the last of a chunk, the first of the table
        d.mark(300);
        assert_eq!(d.take_ranges_as(1000, false), vec![300..301]);
        d.mark(63);
        assert!(!d.may_be_dirty(62));
        d.mark(0);
        assert!(d.may_be_dirty(0) && d.may_be_dirty(63));
        assert!(!d.may_be_dirty(64));
        assert_eq!(d.take_ranges_as(1000, false), vec![0..64]);
        assert!(!d.may_be_dirty(0));
        // neighbouring chunks in one write, from the first changed element
        // of the first to the last changed one of the last; marked in any
        // order, and twice
        for i in [200, 70, 75, 70, 3, 5, 600, 640] {
            d.mark(i);
        }
        assert!(d.any());
        assert_eq!(d.take_ranges_as(1000, false), vec![3..76, 200..201, 600..641]);
        assert!(d.take_ranges_as(1000, false).is_empty());
        // clipped to the table
        d.mark(310);
        d.mark(319);
        assert_eq!(d.take_ranges_as(315, false), vec![310..315]);
        d.mark(400);
        assert!(d.take_ranges_as(315, false).is_empty());
        // forgotten without an upload (the table was sent whole)
        d.mark(9);
        d.clear();
        assert!(d.take_ranges_as(1000, false).is_empty() && !d.any());
        // never more writes, never an element less than the changed ones
        let mut seed = 12345u32;
        let mut rand = |n: u32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) % n
        };
        for _ in 0..200 {
            let (mut exact, mut whole) = (DirtyChunks::default(), DirtyChunks::default());
            let marks: Vec<usize> = (0..rand(40)).map(|_| rand(2000) as usize).collect();
            for &i in &marks {
                exact.mark(i);
                whole.mark(i);
            }
            let (e, w) = (exact.take_ranges_as(2000, false), whole.take_ranges_as(2000, true));
            assert_eq!(e.len(), w.len());
            for (e, w) in e.iter().zip(&w) {
                assert!(w.start <= e.start && e.end <= w.end);
                assert!(marks.contains(&e.start) && marks.contains(&(e.end - 1)));
            }
            assert!(marks.iter().all(|i| e.iter().any(|r| r.contains(i))));
        }
    }

    /// Packed 8-bit counters never carry into the next bin for a full
    /// workgroup, and give each face its rank among the earlier faces.
    #[test]
    fn packed_ranks_match_naive_ranks() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..20 {
            let masks: Vec<(u32, u32)> = (0..CLASSIFY_GROUP)
                .map(|_| {
                    if round == 0 {
                        (u32::MAX, 7)
                    } else {
                        (rand() as u32, rand() as u32 & 7)
                    }
                })
                .collect();
            let ranks = workgroup_ranks(&masks);
            let mut seen = [0u32; BINS];
            for ((m, kept), r) in masks.iter().zip(&ranks) {
                for b in 0..BINS {
                    if in_bin(*m, *kept, b) {
                        assert_eq!(r[b], seen[b]);
                        seen[b] += 1;
                    }
                }
            }
        }
    }

    /// What each kind of object on an avatar shows of the water its wearer
    /// stands in and of the wet it keeps.
    #[test]
    fn only_what_is_in_the_water_wet_or_snowed_on_is_drawn_apart() {
        let stride = PALETTE_STRIDE as usize;
        let joint = 7u32;
        let mut palettes = vec![Mat4::IDENTITY.to_cols_array_2d(); 2 * stride];
        // worn at a joint of the second skeleton, 3 m up
        palettes[stride + joint as usize] = Mat4::from_translation(Vec3::new(5.0, 0.0, 3.0)).to_cols_array_2d();
        let binds = [SkinBind {
            inverse_bind: Mat4::IDENTITY.to_cols_array_2d(),
            joint: [joint, 0, 0, 0],
        }];
        let boxes = [JointBox {
            min: [-0.1; 3],
            joint: 0,
            max: [0.1; 3],
            _pad: 0,
        }];
        let entry = |j: u32| 1 + stride as u32 + j;
        let object = |flags, sphere, anchor, binds, box_count| CullObject {
            sphere,
            flags: object_flags::ACTIVE | flags,
            anchor,
            binds,
            box_count,
            ..CullObject::NONE
        };
        let prim = object(object_flags::BOUNDED, [0.0, 0.0, 0.0, 0.1], entry(joint), 0, 0);
        let unbounded = object(0, prim.sphere, prim.anchor, 0, 0);
        let mesh = object(object_flags::RIGGED | object_flags::POSED, [0.0; 4], entry(SKELETON_ANCHOR), 0, 1);
        let body = object(object_flags::AVATAR, [5.0, 0.0, 3.0, 1.0], 0, entry(0), 0);
        let ground = object(object_flags::BOUNDED, [5.0, 0.0, 3.0, 9.0], 0, 0, 0);
        let all = [prim, unbounded, mesh, body, ground];
        let corner = [0.0, 0.0, 0.0, AVATAR_SNOW_MARK];
        let shown = |snow: f32, line: Option<[f32; 4]>, d: [u32; 4]| -> Vec<bool> {
            let mut palettes = palettes.clone();
            palettes[stride + AVATAR_SNOW as usize] = [[0.0, 0.0, 0.0, snow], [0.0; 4], [0.0; 4], corner];
            if let Some(line) = line {
                let block = if d == [0; 4] { 0.0 } else { 1.0 };
                palettes[stride + AVATAR_WATER as usize] = [[0.0; 4], line, [block, 0.0, 0.0, 0.0], corner];
            }
            let mut memory = vec![[0; 4]; AVATAR_WET_JOINTS];
            memory[joint as usize] = d;
            let tables = WeatherTables {
                palettes: &palettes,
                binds: &binds,
                boxes: &boxes,
                memory: &memory,
            };
            all.iter().map(|o| tables.weathered(o)).collect()
        };
        assert_eq!(shown(0.0, None, [0; 4]), [false; 5]);
        assert_eq!(shown(1.0, None, [0; 4]), [true, true, true, true, false], "snowed on");
        // the water 2 m up: under them all but what says no bounds, then at
        // them, then a slope that reaches them
        let at = |z| Some([z, 0.0, 0.0, 0.1]);
        assert_eq!(shown(0.0, at(1.0), [0; 4]), [false, true, false, false, false]);
        assert_eq!(shown(0.0, at(2.0), [0; 4]), [false, true, false, true, false]);
        assert_eq!(shown(0.0, at(2.8), [0; 4]), [true, true, true, true, false]);
        assert_eq!(shown(0.0, Some([0.0, 0.6, 0.0, 0.1]), [0; 4]), [true, true, true, true, false]);
        // out of the water: the wet kept in cells along the joint's z, half a
        // metre each way; the first is 0.4 m under it, the fifth at it
        let wet = |cell: u32| {
            let mut d = [0, 0, 0, 0x7fff | (8192 << 16)];
            d[(cell / 4) as usize] = 0xff << ((cell % 4) * 8);
            d
        };
        let dry_line = Some([0.0; 4]);
        assert_eq!(shown(0.0, dry_line, wet(4)), [true, true, true, true, false]);
        assert_eq!(shown(0.0, dry_line, wet(0)), [false, true, false, true, false]);
    }

    #[test]
    fn what_stands_still_is_told_by_its_entry() {
        let still = CullObject {
            sphere: [1.0, 2.0, 3.0, 4.0],
            flags: object_flags::ACTIVE | object_flags::BOUNDED,
            ..CullObject::NONE
        };
        assert!(stands_still(&still, pass::MASK | FACE_FIRST, 100));
        // a face whose animated texture moves what its shadow lets through
        assert!(!stands_still(&still, pass::MASK | FACE_ANIMATED, 100));
        for moves in [
            CullObject {
                flags: object_flags::ACTIVE,
                ..still
            },
            CullObject {
                flags: still.flags | object_flags::AVATAR,
                ..still
            },
            CullObject {
                flags: still.flags | object_flags::RIGGED,
                ..still
            },
            CullObject {
                flags: still.flags | object_flags::PHYSICAL,
                ..still
            },
            CullObject {
                flags: still.flags | object_flags::POSED,
                ..still
            },
            // worn, and what an anchor moves
            CullObject { avatar: 7, ..still },
            CullObject { anchor: 1, ..still },
        ] {
            assert!(!stands_still(&moves, pass::OPAQUE, 100), "{moves:?}");
        }
        // its changes: where it was and where it is, when it is of the kept
        let mut told = Vec::new();
        let moved = CullObject {
            sphere: [9.0, 2.0, 3.0, 4.0],
            ..still
        };
        still_bounds(&still, &moved, &mut told);
        assert_eq!(told, [still.sphere, moved.sphere]);
        told.clear();
        still_bounds(&CullObject::NONE, &still, &mut told);
        still_bounds(&still, &CullObject::NONE, &mut told);
        assert_eq!(told, [still.sphere, still.sphere]);
        // it starts to spin: where it stood is drawn again
        told.clear();
        still_bounds(&still, &CullObject { anchor: 1, ..still }, &mut told);
        assert_eq!(told, [still.sphere]);
        told.clear();
        let avatar = CullObject {
            flags: object_flags::ACTIVE | object_flags::AVATAR,
            ..still
        };
        still_bounds(
            &avatar,
            &CullObject {
                sphere: moved.sphere,
                ..avatar
            },
            &mut told,
        );
        assert!(told.is_empty());
        // fading in: told when the first of it shows, not at each step of
        // the fade after it
        let coming = |arrive| CullObject { arrive, ..still };
        still_bounds(&coming(EDGE_GONE), &coming(EDGE_GONE - 900), &mut told);
        assert_eq!(told, [still.sphere, still.sphere]);
        told.clear();
        still_bounds(&coming(EDGE_GONE - 900), &coming(EDGE_GONE - 1800), &mut told);
        still_bounds(&coming(40), &coming(0), &mut told);
        still_bounds(&still, &still, &mut told);
        assert!(told.is_empty());
    }

    #[test]
    fn a_kept_projector_map_takes_what_stands_still_and_what_moves_apart() {
        let mut frame = frame_for_tests();
        for k in 0..SPOT_SHADOWS {
            frame.sizes[3] |= frame_flags::SPOT << k;
        }
        frame.sizes[3] |= frame_flags::BLEND_CASTS;
        let at = |x: f32, r: f32, flags: u32| CullObject {
            sphere: [x, 0.0, 0.0, r],
            flags: object_flags::ACTIVE | flags,
            ..CullObject::NONE
        };
        let objects = [
            at(10.0, 1.0, object_flags::BOUNDED),
            // a flexible prim, which moves its own vertices
            at(12.0, 1.0, 0),
            // too small on screen for the camera's own culling
            at(40.0, 0.01, object_flags::BOUNDED),
            at(40.0, 0.01, 0),
        ];
        let face = |object: u32, bits: u32| CullFace {
            index_count: 30,
            object,
            bits,
            ..CullFace::NONE
        };
        let faces = [
            face(0, pass::OPAQUE | FACE_FIRST),
            face(0, pass::MASK | FACE_ANIMATED),
            face(0, pass::BLEND),
            face(1, pass::OPAQUE | FACE_FIRST),
            face(2, pass::OPAQUE | FACE_FIRST),
            face(3, pass::OPAQUE | FACE_FIRST),
        ];
        let spheres = world_spheres(&objects, &[], &[], &[]);
        let spots = |frame: &CullFrame, i: usize| (face_bins(frame, &faces, &objects, &spheres, i).0 >> BIN_SPOT) & 0xffff;
        // without keeping: every caster the camera's culling leaves
        assert_eq!(
            (0..6).map(|i| spots(&frame, i)).collect::<Vec<_>>(),
            [0xffff, 0xffff, 0xffff, 0xffff, 0, 0]
        );
        // keeping: map 2 is drawn to be kept, map 5 is kept, the others whole
        frame.held = [1 << 2, 1 << 5, 1, 0];
        let (kept_only, moving_only) = (0xffff & !(1 << 5), 0xffff & !(1 << 2));
        assert_eq!(
            (0..6).map(|i| spots(&frame, i)).collect::<Vec<_>>(),
            // (what stands still casts there whatever its size on screen)
            [kept_only, moving_only, kept_only, moving_only, kept_only, 0]
        );
        // a still caster that keeps changing is binned with what moves, in
        // the maps that can be kept; the others' casters as they were
        let mut restless = frame;
        restless.restless[0] = objects[0].sphere;
        restless.held[3] = 1;
        assert_eq!(spots(&restless, 0), moving_only);
        assert_eq!(spots(&restless, 3), spots(&frame, 3));
        restless.held[3] = 0;
        assert_eq!(spots(&restless, 0), kept_only);
        // a map drawn whole holds what the two halves of a kept one hold,
        // and no face is in both
        for i in 0..6 {
            let whole = spots(&frame, i) & 1;
            let mut halves = frame;
            halves.held = [1, 0, 1, 0];
            let still = spots(&halves, i) & 1;
            halves.held = [0, 1, 1, 0];
            let moving = spots(&halves, i) & 1;
            assert_eq!((whole, still & moving), (still | moving, 0), "face {i}");
        }
        // the other bins are the same with and without keeping
        let others = |frame: &CullFrame, i: usize| face_bins(frame, &faces, &objects, &spheres, i).0 & !(0xffff << BIN_SPOT);
        let mut plain = frame;
        plain.held = [0; 4];
        for i in [0, 1, 2, 3, 5] {
            assert_eq!(others(&frame, i), others(&plain, i), "face {i}");
        }
        // the rain's shelter map is never kept: it takes what it took
        frame.sizes[3] |= frame_flags::SPOT_SHELTER;
        frame.groups[3] = 2;
        plain.sizes[3] = frame.sizes[3];
        plain.groups[3] = 2;
        for i in 0..6 {
            assert_eq!(spots(&frame, i) >> 2 & 1, spots(&plain, i) >> 2 & 1, "face {i}");
        }
    }

    #[test]
    fn a_kept_cascade_takes_its_still_casters_only_where_it_is_made_again() {
        let mut frame = frame_for_tests();
        frame.sizes[1] = 6;
        let at = |p: [f32; 3], r: f32, flags: u32| CullObject {
            sphere: [p[0], p[1], p[2], r],
            flags: object_flags::ACTIVE | flags,
            ..CullObject::NONE
        };
        let objects = [
            at([10.0, 0.0, 0.0], 1.0, object_flags::BOUNDED),
            // a flexible prim, which moves its own vertices
            at([12.0, 0.0, 0.0], 1.0, 0),
            // elsewhere in the cascades' square
            at([10.0, 20.0, 0.0], 1.0, object_flags::BOUNDED),
            // changed a moment ago
            at([14.0, 0.0, 0.0], 1.0, object_flags::BOUNDED),
            // large enough from here, not from everywhere the eye may go
            at([50.0, 0.0, 0.0], 0.04, object_flags::BOUNDED),
            // past the depths of the layers
            at([10.0, 0.0, 30.0], 1.0, object_flags::BOUNDED),
        ];
        let face = |object: u32, bits: u32| CullFace {
            index_count: 30,
            object,
            bits,
            ..CullFace::NONE
        };
        let faces = [
            face(0, pass::OPAQUE | FACE_FIRST),
            face(1, pass::OPAQUE | FACE_FIRST),
            face(2, pass::OPAQUE | FACE_FIRST),
            face(3, pass::OPAQUE | FACE_FIRST),
            face(4, pass::OPAQUE | FACE_FIRST),
            face(5, pass::OPAQUE | FACE_FIRST),
            face(0, pass::MASK),
            // (blended faces do not cast here)
            face(0, pass::BLEND),
        ];
        let spheres = world_spheres(&objects, &[], &[], &[]);
        let all = |frame: &CullFrame, i: usize| face_bins(frame, &faces, &objects, &spheres, i).0;
        let sun = |frame: &CullFrame, i: usize| {
            let m = all(frame, i);
            (
                (m >> BIN_SHADOW) & 7,
                (m >> BIN_SHADOW_ALPHA) & 7,
                face_kept(frame, &faces, &objects, &spheres, i, 0),
            )
        };
        let plain = frame;
        assert_eq!(
            (0..8).map(|i| sun(&plain, i)).collect::<Vec<_>>(),
            [
                (7, 0, 0),
                (7, 0, 0),
                (7, 0, 0),
                (7, 0, 0),
                (7, 0, 0),
                (7, 0, 0),
                (0, 7, 0),
                (0, 0, 0)
            ]
        );
        // every cascade kept, with nothing to make again: the layers hold
        // the still casters, the frame draws the others as ever
        frame.kept = [7, 1, 0, 0];
        frame.kept_light = [[0.0, 0.0, -1.0, 0.0]; 3];
        frame.kept_eye = [[0.0, 0.0, 0.0, 8.0]; 3];
        frame.kept_rule = [[64.0, frame.dist[2], 20.0, 0.0]; 3];
        frame.unsettled[0] = objects[3].sphere;
        assert_eq!(
            (0..8).map(|i| sun(&frame, i)).collect::<Vec<_>>(),
            [
                (0, 0, 0),
                (7, 0, 0),
                (0, 0, 0),
                (7, 0, 0),
                (7, 0, 0),
                (7, 0, 0),
                (0, 0, 0),
                (0, 0, 0)
            ]
        );
        // a part of the second cascade's layer around the first object is
        // made again: its faces are drawn there, and first
        frame.kept_rects[1][3] = [0.15, -0.05, 0.25, 0.05];
        assert_eq!(
            (0..8).map(|i| sun(&frame, i)).collect::<Vec<_>>(),
            [
                (2, 0, 2),
                (7, 0, 0),
                (0, 0, 0),
                (7, 0, 0),
                (7, 0, 0),
                (7, 0, 0),
                (0, 2, 2),
                (0, 0, 0)
            ]
        );
        let drawn: Vec<(u32, u32, u32)> = (0..8).map(|i| (i as u32, all(&frame, i), sun(&frame, i).2)).collect();
        assert_eq!(bin_order(&drawn, BIN_SHADOW + 1), [0, 1, 3, 4, 5]);
        assert_eq!(bin_order(&drawn, BIN_KEPT + 1), [0]);
        assert_eq!(bin_order(&drawn, BIN_KEPT_ALPHA + 1), [6]);
        assert!(bin_order(&drawn, BIN_KEPT).is_empty() && bin_order(&drawn, BIN_KEPT + 2).is_empty());
        // the third cascade's layer is being made, a share of its still
        // casters a frame. None of them in it yet: each is drawn as without
        // layers, and not first
        let whole = frame;
        let share = |i: usize| kept_share(objects[faces[i].object as usize].sphere, 2);
        frame.kept_share[2] = [u32::MAX, 2, 0, 0];
        for i in 0..8 {
            let (was, plain) = (sun(&whole, i), sun(&plain, i));
            assert_eq!(sun(&frame, i), (was.0 | plain.0 & 4, was.1 | plain.1 & 4, was.2), "face {i}");
        }
        assert_eq!((sun(&whole, 0), sun(&frame, 0)), ((2, 0, 2), (6, 0, 2)));
        let drawn: Vec<(u32, u32, u32)> = (0..8).map(|i| (i as u32, all(&frame, i), sun(&frame, i).2)).collect();
        assert!(bin_order(&drawn, BIN_SHADOW + 2).contains(&0) && bin_order(&drawn, BIN_KEPT + 2).is_empty());
        // the share of the first object is drawn into the layer this
        // frame, and first; the other share is in it and is not drawn
        frame.kept_share[2] = [share(0), 2, 2, 0];
        assert_eq!(sun(&frame, 0), (6, 0, 6));
        for i in (1..8).filter(|&i| share(i) != share(0)) {
            assert_eq!(sun(&frame, i), sun(&whole, i), "face {i}");
        }
        // the layer holds its first share, none is drawn into it: the
        // second is drawn as without layers
        frame.kept_share[2] = [u32::MAX, 2, 1, 0];
        assert!(
            (0..8).any(|i| share(i) == 0) && (0..8).any(|i| share(i) == 1),
            "the case tells nothing"
        );
        for i in 0..8 {
            let (was, plain) = (sun(&whole, i), sun(&plain, i));
            let expected = if share(i) == 0 {
                was
            } else {
                (was.0 | plain.0 & 4, was.1 | plain.1 & 4, was.2)
            };
            assert_eq!(sun(&frame, i), expected, "face {i}");
        }
        // another layer is made beside the third cascade's, which serves
        // as it stands: the share of the first object is drawn into that
        // one, and first; the rest of what the layer holds is not drawn
        frame = whole;
        frame.kept_share[2] = [share(0), 2, 2, 1];
        frame.kept_beside = frame.cascades[2];
        frame.kept_beside_near = [frame.kept_light[2], frame.kept_eye[2], frame.kept_rule[2]];
        assert_eq!(sun(&frame, 0), (6, 0, 6));
        for i in (1..8).filter(|&i| share(i) != share(0)) {
            assert_eq!(sun(&frame, i), sun(&whole, i), "face {i}");
        }
        let drawn: Vec<(u32, u32, u32)> = (0..8).map(|i| (i as u32, all(&frame, i), sun(&frame, i).2)).collect();
        assert!(bin_order(&drawn, BIN_KEPT + 2).contains(&0));
        // that layer is made for another eye, which the first object is
        // too far from: nothing of it is drawn
        frame.kept_beside_near[1] = [500.0, 0.0, 0.0, 8.0];
        for i in 0..8 {
            assert_eq!(sun(&frame, i), sun(&whole, i), "face {i}");
        }
        // the serving layer no longer holds a part of its tile: what
        // touches it is drawn as without layers, and not first
        frame.kept_rects[2][0] = [-1.0, -1.0, 1.0, 1.0];
        for i in 0..8 {
            let (was, plain) = (sun(&whole, i), sun(&plain, i));
            assert_eq!(sun(&frame, i), (was.0 | plain.0 & 4, was.1 | plain.1 & 4, was.2), "face {i}");
        }
        // both: drawn once, with those that are first
        frame.kept_beside_near[1] = frame.kept_eye[2];
        assert_eq!(sun(&frame, 0), (6, 0, 6));
        frame = whole;
        // one cascade not kept takes every caster, as without layers
        frame.kept[0] = 0b101;
        assert_eq!(sun(&frame, 0), (2, 0, 0));
        assert_eq!(sun(&frame, 2), (2, 0, 0));
        // the other bins are the same with and without layers
        frame.kept[0] = 7;
        let others = !(7 << BIN_SHADOW | 7 << BIN_SHADOW_ALPHA);
        for i in 0..8 {
            assert_eq!(all(&frame, i) & others, all(&plain, i) & others, "face {i}");
        }
    }

    /// A caster whose sphere reaches a cascade's tile is in it, and one
    /// that reaches a part of its layer made again is in that part,
    /// wherever the light comes from; one that stops short of them is not.
    #[test]
    fn a_sphere_that_reaches_a_cascade_is_in_it_wherever_the_light_comes_from() {
        let fit = crate::held_cascades::Fit {
            center: Vec3::new(40.0, -25.0, 30.0),
            radius: 96.0,
        };
        let (side, r) = (2048, 12.0);
        for light in [
            Vec3::new(0.0, 0.0, -1.0),
            Vec3::new(0.0, 0.7, -0.7),
            Vec3::new(0.3, 0.1, -0.9),
            Vec3::new(0.7, 0.0, -0.7),
            Vec3::new(-0.9, 0.2, -0.4),
            Vec3::new(0.99, 0.0, -0.1),
        ] {
            let m = crate::renderer::cascade_matrix(&fit, light.normalize(), side);
            let world = m.inverse();
            let mut frame = frame_for_tests();
            frame.cascades[0] = m.to_cols_array_2d();
            for (x, y) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                // the middle of a side of the tile, and the way out of it
                let edge = world.project_point3(Vec3::new(x, y, 0.5));
                let out = (world.project_point3(Vec3::new(2.0 * x, 2.0 * y, 0.5)) - edge).normalize();
                // the strip of eight texels along that side
                let strip = 16.0 / side as f32;
                frame.kept_rects[0][0] = [
                    if x > 0.0 { 1.0 - strip } else { -1.0 },
                    if y > 0.0 { 1.0 - strip } else { -1.0 },
                    if x < 0.0 { strip - 1.0 } else { 1.0 },
                    if y < 0.0 { strip - 1.0 } else { 1.0 },
                ];
                let (reaches, short) = (edge + out * (r - 0.5), edge + out * (r + 0.5));
                let what = format!("light {light}, side {x} {y}");
                assert!(in_cascade(&m, reaches, r), "{what}: in the cascade");
                assert!(in_kept_rects(&frame, 0, reaches, r), "{what}: in the part");
                assert!(!in_cascade(&m, short, r), "{what}: out of the cascade");
                assert!(!in_kept_rects(&frame, 0, short, r), "{what}: out of the part");
            }
        }
    }

    fn frame_for_tests() -> CullFrame {
        let view = glam::camera::rh::view::look_at_mat4(Vec3::ZERO, Vec3::X, Vec3::Z);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.5, 0.1);
        let planes = view_planes(proj * view).map(|p| p.to_array());
        // orthographic box of 100 m around the origin
        let cascade = Mat4::from_scale(Vec3::new(0.02, 0.02, 0.01));
        CullFrame {
            planes,
            water: planes,
            water_air: planes,
            mirror: planes,
            probe: planes,
            probe_eye: [0.0; 4],
            spots: [planes; SPOT_SHADOWS],
            cascades: [cascade.to_cols_array_2d(); 3],
            probe_shadow: cascade.to_cols_array_2d(),
            shadow_planes: [crate::shadow_cull::CASTER_PLANES_ALL; 3],
            eye: [0.0, 0.0, 0.0, 64.0],
            dist: [64.0, 32.0, 1000.0 / 0.5, 0.0],
            sizes: [0, 4, 0, frame_flags::SHADOWS | frame_flags::REFLECTIONS | frame_flags::WATER],
            groups: [0; 4],
            edge: [0.0; 4],
            shadow_cone: [[0.0; 4]; 4],
            shadow_reach: [0.0; 4],
            held: [0; 4],
            kept: [0; 4],
            kept_light: [[0.0; 4]; 3],
            kept_eye: [[0.0; 4]; 3],
            kept_rule: [[0.0; 4]; 3],
            kept_rects: [[KEPT_RECT_NONE; KEPT_RECTS]; 3],
            kept_share: [KEPT_SHARE_NONE; 3],
            kept_beside: [[0.0; 4]; 4],
            kept_beside_near: [[0.0; 4]; 3],
            unsettled: [[0.0; 4]; UNSETTLED],
            restless: [[0.0; 4]; RESTLESS],
        }
    }

    #[test]
    fn distant_shadow_bins_keep_reachable_receivers_and_merged_depths() {
        // The view looks along X, the light along Z. At X = 7 a caster
        // reaches the near slice but not the 10 m split away from a corner.
        let mut frame = frame_for_tests();
        frame.shadow_cone.copy_from_slice(&frame.planes[..4]);
        let center = Vec3::new(7.0, 0.0, 0.0);
        let mut objects = [CullObject {
            flags: object_flags::ACTIVE | object_flags::RIGGED | object_flags::POSED,
            ..CullObject::NONE
        }];
        let faces = [CullFace {
            object: 0,
            bits: pass::MASK,
            ..CullFace::NONE
        }];
        let bins = |f: &CullFrame, o: &[CullObject]| face_bins(f, &faces, o, &[(center, 0.5)], 0).0;
        let baseline = bins(&frame, &objects);
        let distant = 0b110 << BIN_SHADOW_ALPHA;
        assert_eq!(baseline & distant, distant);
        frame.shadow_reach = [10.0, 30.0, 0.25, 0.5];
        assert_eq!(bins(&frame, &objects), baseline & !distant);
        objects[0].sphere[3] = 0.5;
        assert_eq!(bins(&frame, &objects), baseline);
        objects[0].sphere[3] = 0.0;
        objects[0].flags = object_flags::ACTIVE | object_flags::RIGGED;
        assert_eq!(bins(&frame, &objects), baseline);
        // A caster high over a receiver at the split still casts there.
        assert!(!misses_receivers(&frame, 1, Vec3::new(10.0, 0.0, 40.0), 0.5, false));
        // A lookup margin can also bring a caster into range.
        assert!(!misses_receivers(&frame, 1, Vec3::new(8.1, 0.0, 0.0), 0.5, false));
        frame.dist[3] = 2048.0;
        assert!(!misses_receivers(&frame, 1, center, 0.5, true));
        assert!(misses_receivers(&frame, 1, center, 0.5, false));
        assert!(misses_receivers(&frame, 2, center, 0.5, true));
    }

    #[test]
    fn shadow_cone_keeps_casters_along_oblique_rays_at_the_split() {
        let mut frame = frame_for_tests();
        let eye = Vec3::new(73.0, 124.0, 30.0);
        frame.eye = eye.extend(64.0).to_array();
        let camera = glam::camera::rh::view::look_at_mat4(eye, eye + Vec3::X, Vec3::Z);
        let mut proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.5, 0.1);
        // A headset can have an off-centre projection.
        proj.z_axis.x = 0.3;
        proj.z_axis.y = -0.15;
        let vp = proj * camera;
        (frame.shadow_cone, frame.shadow_reach) = crate::shadow_cull::receiver_cone(vp, [0.0, 10.0, 30.0], [0.01; 3], 0.0);
        let inv = vp.inverse();
        for light in [Vec3::new(0.1, 0.2, 1.0), Vec3::new(1.0, 0.1, 0.05)] {
            let view = glam::camera::rh::view::look_at_mat4(Vec3::ZERO, light, Vec3::Z);
            frame.cascades[1] = view.to_cols_array_2d();
            for x in [-1.0, 0.0, 1.0] {
                for y in [-1.0, 0.0, 1.0] {
                    // A receiver on the split, including at the four corners.
                    // Any point 20 m along its light line can affect it.
                    let ray = inv.project_point3(Vec3::new(x, y, 0.01)) - eye;
                    let receiver = eye + 10.0 * ray.normalize();
                    let caster = receiver - 20.0 * light.normalize();
                    assert!(!misses_receivers(&frame, 1, caster, 0.5, false));
                }
            }
        }
    }

    #[test]
    fn water_exclusion_has_no_scene_shadow_or_reflection_bins() {
        let frame = frame_for_tests();
        let mut objects = [CullObject {
            sphere: [10.0, 0.0, 0.0, 1.0],
            flags: object_flags::ACTIVE,
            ..CullObject::NONE
        }];
        let faces = [CullFace {
            object: 0,
            bits: pass::WATER_EXCLUSION | FACE_FIRST,
            index_count: 6,
            ..CullFace::NONE
        }];
        let spheres = world_spheres(&objects, &[], &[], &[]);
        assert_eq!(face_bins(&frame, &faces, &objects, &spheres, 0), (1 << BIN_WATER_EXCLUSION, true));
        for flag in [object_flags::HUD, object_flags::AVATAR, object_flags::RIGGED] {
            objects[0].flags = object_flags::ACTIVE | flag;
            assert_eq!(face_bins(&frame, &faces, &objects, &spheres, 0).0, 0);
        }
        objects[0].flags = object_flags::ACTIVE;
        objects[0].avatar = 0;
        objects[0].state = avatar_state::FULL;
        assert_eq!(
            face_bins(&frame, &faces, &objects, &spheres, 0).0,
            0,
            "attachments do not exclude water"
        );
    }

    #[test]
    fn water_bin_includes_the_exterior_frustum_without_main_visibility() {
        let mut frame = frame_for_tests();
        let objects = [CullObject {
            sphere: [-10.0, 0.0, 0.0, 1.0],
            flags: object_flags::ACTIVE,
            ..CullObject::NONE
        }];
        let faces = [CullFace {
            index_count: 30,
            object: 0,
            bits: pass::OPAQUE | FACE_FIRST,
            ..CullFace::NONE
        }];
        let spheres = world_spheres(&objects, &[], &[], &[]);
        assert_eq!(face_bins(&frame, &faces, &objects, &spheres, 0).0 & (1 << BIN_REFL_WATER), 0);
        let view = glam::camera::rh::view::look_at_mat4(Vec3::ZERO, -Vec3::X, Vec3::Z);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.5, 0.1);
        frame.water_air = view_planes(proj * view).map(|p| p.to_array());
        frame.sizes[3] |= frame_flags::WATER_AIR;
        let (mask, visible) = face_bins(&frame, &faces, &objects, &spheres, 0);
        assert_ne!(mask & (1 << BIN_REFL_WATER), 0, "offscreen exterior must reach its render pass");
        assert!(!visible, "exterior visibility must not make the object visible in the main view");
    }

    #[test]
    fn an_object_comes_and_goes_little_by_little_at_the_draw_distance() {
        let mut frame = frame_for_tests();
        frame.eye = [0.0, 0.0, 0.0, 100.0];
        // (a view of everything)
        frame.planes = [[0.0, 0.0, 0.0, 1.0]; 6];
        frame.dist[2] = 10_000.0;
        let look = |frame: &CullFrame, reach: f32, flags: u32, bits: u32, was: u32| {
            let objects = [CullObject {
                sphere: [reach + 2.0, 0.0, 0.0, 2.0],
                flags: object_flags::ACTIVE | flags,
                ..CullObject::NONE
            }];
            let faces = [CullFace {
                index_count: 30,
                object: 0,
                bits: bits | FACE_FIRST,
                ..CullFace::NONE
            }];
            let spheres = world_spheres(&objects, &[], &[], &[]);
            let main = face_bins_from(frame, &faces, &objects, &spheres, 0, was).0 & 0xf;
            (main, face_edge(frame, &faces, &objects, &spheres, 0, was))
        };
        // off: whole up to the end, whatever was kept
        assert_eq!(look(&frame, 99.0, 0, pass::OPAQUE, 1234), (1, 0));
        assert_eq!(look(&frame, 101.0, 0, pass::OPAQUE, 0), (0, 0));
        // on: comes in under 94 m, goes past 97
        let [margin, step] = edge(100.0, 0.1);
        assert_eq!(margin, 3.0);
        frame.edge = [margin, step, 0.0, 0.0];
        assert_eq!(look(&frame, 50.0, 0, pass::OPAQUE, EDGE_IN), (1, EDGE_IN), "near: as before");
        // coming nearer from far away
        let mut kept = look(&frame, 130.0, 0, pass::OPAQUE, EDGE_GONE);
        assert_eq!(kept, (0, EDGE_GONE), "far away: not drawn");
        kept = look(&frame, 95.0, 0, pass::OPAQUE, kept.1);
        assert_eq!(kept, (0, EDGE_GONE), "not yet");
        let mut frames = 0;
        while kept.1 != EDGE_IN {
            let last = kept.1 & EDGE_GONE;
            kept = look(&frame, 93.0, 0, pass::OPAQUE, kept.1);
            assert!(kept.1 & EDGE_GONE < last, "more and more of it");
            // with the masked ones, which may leave pixels out, until whole
            assert_eq!(kept.0, if kept.1 == EDGE_IN { 1 } else { 1 << 2 });
            frames += 1;
        }
        assert!((4..=5).contains(&frames), "0.4 s: {frames} frames of 0.1 s");
        // standing at the edge nothing is left half way
        for _ in 0..20 {
            kept = look(&frame, 96.0, 0, pass::OPAQUE, kept.1);
            assert_eq!(kept, (1, EDGE_IN));
        }
        // going away: drawn past the end until it is gone
        frames = 0;
        while kept.1 & EDGE_GONE != EDGE_GONE {
            kept = look(&frame, 104.0, 0, pass::OPAQUE, kept.1);
            frames += 1;
        }
        assert!((4..=5).contains(&frames), "{frames}");
        assert_eq!(kept.0, 0);
        // half way, each kind
        let half = EDGE_IN | 0x8000;
        assert_eq!(look(&frame, 90.0, 0, pass::OPAQUE_2S, half).0, 1 << 3);
        assert_eq!(look(&frame, 90.0, 0, pass::MASK, half).0, 1 << 2);
        let (main, blend) = look(&frame, 90.0, 0, pass::BLEND, half);
        assert!(main == 0 && blend & EDGE_BLEND != 0);
        // an avatar and a rigged mesh stay whole
        for flags in [object_flags::RIGGED, object_flags::AVATAR] {
            assert_eq!(look(&frame, 96.0, flags, pass::OPAQUE, half), (1, 0));
        }
        // one whose fade is not known yet (just made) is whole or not there
        // at once: nothing from beyond the draw distance flashes up
        assert_eq!(look(&frame, 96.0, 0, pass::OPAQUE, 0), (1, EDGE_IN));
        assert_eq!(look(&frame, 101.0, 0, pass::OPAQUE, 0), (0, EDGE_GONE));
        assert_eq!(look(&frame, 101.0, 0, pass::BLEND, 0), (0, EDGE_GONE | EDGE_BLEND));
        assert_eq!(look(&frame, 101.0, 0, pass::BLEND, EDGE_BLEND), (0, EDGE_GONE | EDGE_BLEND));
    }

    #[test]
    fn past_the_draw_distance_a_fading_object_is_in_the_main_view_alone() {
        let mut frame = frame_for_tests();
        frame.planes = [[0.0, 0.0, 0.0, 1.0]; 6];
        frame.dist[2] = 10_000.0;
        frame.edge = [3.0, 1000.0, 0.0, 0.0];
        frame.sizes[3] = frame_flags::SHADOWS | frame_flags::REFLECTIONS | frame_flags::WATER | frame_flags::PROBE;
        (frame.dist[0], frame.dist[1]) = (1.0e6, 1.0e6);
        let reach = frame.eye[3] + 1.0;
        let objects = [CullObject {
            sphere: [frame.eye[0] + reach + 2.0, frame.eye[1], frame.eye[2], 2.0],
            flags: object_flags::ACTIVE,
            ..CullObject::NONE
        }];
        let faces = [CullFace {
            index_count: 30,
            object: 0,
            bits: pass::OPAQUE,
            ..CullFace::NONE
        }];
        let spheres = world_spheres(&objects, &[], &[], &[]);
        assert_eq!(face_bins_from(&frame, &faces, &objects, &spheres, 0, EDGE_IN | 0x4000).0, 1 << 2);
        assert_eq!(face_bins_from(&frame, &faces, &objects, &spheres, 0, EDGE_GONE).0, 0);
    }

    #[test]
    fn a_frame_s_share_of_the_fade_follows_its_length() {
        let frames = |dt: f32| (EDGE_GONE as f32 / edge(128.0, dt)[1]).ceil() as u32;
        assert_eq!(frames(0.1), 4);
        assert_eq!(frames(1.0 / 60.0), 24);
        assert!(frames(0.001) <= 401, "a thousand frames a second");
        // a frame that took for ever, none at all, and no number
        assert!(edge(128.0, 100.0)[1] <= EDGE_GONE as f32);
        assert_eq!(edge(128.0, 0.0)[1], 1.0);
        assert_eq!(edge(128.0, f32::NAN)[1], 1.0);
    }

    #[test]
    fn an_object_just_arrived_comes_in_as_one_at_the_edge() {
        let mut frame = frame_for_tests();
        frame.eye = [0.0, 0.0, 0.0, 100.0];
        frame.planes = [[0.0, 0.0, 0.0, 1.0]; 6];
        frame.dist[2] = 10_000.0;
        let look = |frame: &CullFrame, arrive: u32, was: u32| {
            let objects = [CullObject {
                sphere: [52.0, 0.0, 0.0, 2.0],
                flags: object_flags::ACTIVE,
                arrive,
                ..CullObject::NONE
            }];
            let faces = [CullFace {
                index_count: 30,
                object: 0,
                bits: pass::OPAQUE | FACE_FIRST,
                ..CullFace::NONE
            }];
            let spheres = world_spheres(&objects, &[], &[], &[]);
            let main = face_bins_from(frame, &faces, &objects, &spheres, 0, was).0 & 0xf;
            (main, face_edge(frame, &faces, &objects, &spheres, 0, was))
        };
        // off: whole at once
        assert_eq!(look(&frame, EDGE_GONE, 0), (1, 0));
        let [margin, step] = edge(100.0, 0.1);
        frame.edge = [margin, step, 0.0, 0.0];
        assert_eq!(look(&frame, EDGE_GONE, EDGE_IN), (0, EDGE_GONE | EDGE_IN), "nothing of it yet");
        let half = look(&frame, EDGE_GONE / 2, EDGE_IN);
        assert_eq!(half, (1 << 2, (EDGE_GONE / 2) | EDGE_IN), "half of it, with the masked ones");
        assert_eq!(look(&frame, 0, EDGE_IN), (1, EDGE_IN), "all there");
        assert_eq!(arrival(0.0), EDGE_GONE);
        assert_eq!(arrival(EDGE_SECONDS), 0);
        assert!(arrival(EDGE_SECONDS / 2.0).abs_diff(EDGE_GONE / 2) <= 1);
    }

    /// The shader's copies of what this file and it share.
    #[test]
    fn the_edge_s_mark_is_the_shaders() {
        for shader in [include_str!("shaders/cull.wgsl"), crate::object_wgsl()] {
            assert!(shader.contains(&format!("const EDGE_BLEND: u32 = {EDGE_BLEND:#x}u;")));
            assert!(shader.contains(&format!("const EDGE_GONE: u32 = {EDGE_GONE:#x}u;")));
        }
        let cull = include_str!("shaders/cull.wgsl");
        assert!(cull.contains(&format!("const EDGE_IN: u32 = {EDGE_IN:#x}u;")));
        assert!(cull.contains(&format!("const EDGE_TAG_SHIFT: u32 = {EDGE_TAG_SHIFT}u;")));
        assert!(cull.contains(&format!("const EDGE_TAG_MASK: u32 = {EDGE_TAG_MASK:#x}u;")));
    }

    #[test]
    fn a_record_handed_to_another_object_starts_afresh() {
        // one fading in, half there, as object 3's: object 3 goes on, object
        // 5 given that record knows nothing of it
        let half = EDGE_IN | 0x8000 | edge_tag(3);
        assert_eq!(edge_kept(half, 3), half);
        assert_eq!(edge_kept(half, 5), 0);
        assert_eq!(edge_kept(0, 0), 0);
        // the tag wraps past its bits, the fade's own bits are left alone
        assert_eq!(edge_tag(EDGE_TAG_MASK + 1), 0);
        assert_eq!(edge_tag(u32::MAX) & (EDGE_GONE | EDGE_BLEND | EDGE_IN), 0);
    }

    #[test]
    fn a_probe_capture_measures_from_its_probe() {
        let mut frame = frame_for_tests();
        frame.sizes[3] |= frame_flags::PROBE;
        let bin = 1 << BIN_PROBE;
        let object = |radius: f32| CullObject {
            sphere: [50.0, 0.0, 0.0, radius],
            flags: object_flags::ACTIVE,
            ..CullObject::NONE
        };
        let faces = [CullFace {
            index_count: 30,
            object: 0,
            bits: pass::OPAQUE | FACE_FIRST,
            ..CullFace::NONE
        }];
        let bins = |frame: &CullFrame, radius: f32| {
            let objects = [object(radius)];
            let spheres = world_spheres(&objects, &[], &[], &[]);
            face_bins(frame, &faces, &objects, &spheres, 0)
        };
        // 50 m from the camera, past its reflection distance of 32 m, and in
        // reach of a probe beside it
        frame.probe_eye = [45.0, 0.0, 0.0, 64.0];
        assert_ne!(bins(&frame, 1.0).0 & bin, 0);
        assert_eq!(bins(&frame, 1.0).0 & (1 << BIN_REFL_WATER), 0);
        // out of the probe's reach, near as the camera is
        frame.probe_eye = [45.0, 0.0, 0.0, 2.0];
        assert_eq!(bins(&frame, 1.0).0 & bin, 0);
        frame.dist[1] = 64.0;
        assert_eq!(bins(&frame, 1.0).0 & bin, 0);
        // too small for the camera: in the capture and nowhere else
        frame.probe_eye = [45.0, 0.0, 0.0, 64.0];
        assert_eq!(bins(&frame, 0.01), (bin, false));
        // and no capture this frame: not drawn at all
        frame.sizes[3] &= !frame_flags::PROBE;
        assert_eq!(bins(&frame, 0.01), (0, false));
    }

    /// A wall drawn in a probe's capture casts its shadow there, however far
    /// or small the camera sees it.
    #[test]
    fn what_a_probe_captures_casts_in_its_shadow_map() {
        let mut frame = frame_for_tests();
        frame.sizes[3] |= frame_flags::PROBE | frame_flags::PROBE_SHADOW;
        frame.probe_eye = [45.0, 0.0, 0.0, 64.0];
        frame.probe_shadow = crate::probes::shadow_matrix(Vec3::new(45.0, 0.0, 0.0), Vec3::Z).to_cols_array_2d();
        let bin = 1 << BIN_PROBE_SHADOW;
        let faces = [CullFace {
            index_count: 30,
            object: 0,
            bits: pass::OPAQUE | FACE_FIRST,
            ..CullFace::NONE
        }];
        let casts = |frame: &CullFrame, x: f32, radius: f32, flags: u32| {
            let objects = [CullObject {
                sphere: [x, 0.0, 0.0, radius],
                flags: object_flags::ACTIVE | flags,
                ..CullObject::NONE
            }];
            let spheres = world_spheres(&objects, &[], &[], &[]);
            face_bins(frame, &faces, &objects, &spheres, 0).0 & bin != 0
        };
        // past the camera's reflection distance (32 m)
        assert!(casts(&frame, 50.0, 1.0, 0));
        // too small for the camera, not for the map
        assert!(casts(&frame, 50.0, 0.1, 0));
        assert!(!casts(&frame, 50.0, crate::probes::CASTER_MIN * 0.9, 0), "under half a texel");
        // by the camera, out of the map
        assert!(!casts(&frame, -25.0, 1.0, 0));
        // an avatar is in no capture
        assert!(!casts(&frame, 50.0, 1.0, object_flags::NO_PROBE));
        // the map is not drawn this frame
        frame.sizes[3] &= !frame_flags::PROBE_SHADOW;
        assert!(!casts(&frame, 50.0, 1.0, 0));
    }

    #[test]
    fn reference_bins_follow_the_cpu_rules() {
        let frame = frame_for_tests();
        let obj = |c: [f32; 3], r: f32| CullObject {
            sphere: [c[0], c[1], c[2], r],
            flags: object_flags::ACTIVE,
            ..CullObject::NONE
        };
        let mut objects = vec![
            obj([10.0, 0.0, 0.0], 1.0),  // in view, near
            obj([-10.0, 0.0, 0.0], 1.0), // behind: shadows only
            obj([100.0, 0.0, 0.0], 1.0), // beyond the draw distance
            CullObject {
                flags: object_flags::ACTIVE | object_flags::AVATAR,
                avatar: 3,
                state: 0,
                ..obj([5.0, 0.0, 0.0], 1.0)
            },
        ];
        let face = |object: u32, p: u32| CullFace {
            index_count: 30,
            object,
            bits: p | FACE_FIRST,
            ..CullFace::NONE
        };
        let faces = [
            face(0, pass::OPAQUE),
            face(0, pass::BLEND),
            face(1, pass::MASK),
            face(2, pass::OPAQUE),
            face(3, pass::OPAQUE),
            face(0, pass::HIDDEN),
        ];
        let shadows = 0b111 << BIN_SHADOW;
        let spheres = world_spheres(&objects, &[], &[], &[]);
        assert_eq!(
            face_bins(&frame, &faces, &objects, &spheres, 0),
            (1 | shadows | 1 << BIN_REFL_WATER, true)
        );
        // blended: the CPU draws it; a caster with the alpha test, rigged or
        // not (renderAlphaObjects), unless AURORA_BLEND_SHADOWS=0
        let mut blend = frame;
        blend.sizes[3] |= frame_flags::BLEND_CASTS;
        assert_eq!(face_bins(&blend, &faces, &objects, &spheres, 1), (0b111 << BIN_SHADOW_ALPHA, true));
        assert_eq!(face_bins(&frame, &faces, &objects, &spheres, 1), (0, true));
        objects[0].flags |= object_flags::RIGGED;
        assert_eq!(face_bins(&frame, &faces, &objects, &spheres, 1), (0b111 << BIN_SHADOW_ALPHA, true));
        objects[0].flags &= !object_flags::RIGGED;
        // behind the camera: casts only; masked: with the alpha test
        assert_eq!(face_bins(&frame, &faces, &objects, &spheres, 2).0, 0b111 << BIN_SHADOW_ALPHA);
        // the old path draws every caster with the alpha test
        let mut legacy = frame;
        legacy.sizes[3] |= frame_flags::SHADOW_ALPHA_ALL;
        assert_eq!(
            face_bins(&legacy, &faces, &objects, &spheres, 0).0,
            1 | 0b111 << BIN_SHADOW_ALPHA | 1 << BIN_REFL_WATER
        );
        // a double-sided opaque face is drawn depth only like the others
        // while every face casts from both its sides; once the depth-only
        // casters cull their back faces, it goes with the alpha-tested
        // ones, whose shader keeps both its sides
        let casters = shadows | 0b111 << BIN_SHADOW_ALPHA;
        let two_sided = [face(0, pass::OPAQUE_2S)];
        assert_eq!(face_bins(&frame, &two_sided, &objects, &spheres, 0).0 & casters, shadows);
        let mut sides = frame;
        sides.sizes[3] |= frame_flags::SHADOW_SIDES;
        assert_eq!(
            face_bins(&sides, &two_sided, &objects, &spheres, 0).0 & casters,
            0b111 << BIN_SHADOW_ALPHA
        );
        assert_eq!(face_bins(&sides, &faces, &objects, &spheres, 0).0 & casters, shadows);
        // a cascade whose receivers the caster cannot shadow leaves it out
        let mut tight = frame;
        tight.shadow_planes[1][0] = [-1.0, 0.0, 0.0, 5.0];
        assert_eq!(face_bins(&tight, &faces, &objects, &spheres, 0).0 >> BIN_SHADOW & 7, 0b101);
        assert_eq!(face_bins(&tight, &faces, &objects, &spheres, 2).0, 0b111 << BIN_SHADOW_ALPHA);
        assert_eq!(face_bins(&frame, &faces, &objects, &spheres, 3), (0, false));
        // an avatar not among the nearest: impostor, nothing on the GPU
        assert_eq!(face_bins(&frame, &faces, &objects, &spheres, 4), (0, false));
        objects[3].state = avatar_state::FULL;
        assert_eq!(face_bins(&frame, &faces, &objects, &spheres, 4).0 & 1, 1);
        objects[3].state = avatar_state::FULL | avatar_state::LOADING;
        assert_eq!(face_bins(&frame, &faces, &objects, &spheres, 4).0, 0);
        assert_eq!(face_bins(&frame, &faces, &objects, &spheres, 5), (0, true));

        // A missing wearer must not turn a worn prim into a world object.
        let mut short = frame;
        short.sizes[1] = 3;
        assert_ne!(face_bins(&short, &faces, &objects[..3], &spheres[..3], 0).0, 0);
        objects[0].avatar = 3;
        assert_eq!(face_bins(&short, &faces, &objects[..3], &spheres[..3], 0), (0, false));
        objects[3].state = avatar_state::FULL;
        assert_ne!(face_bins(&frame, &faces, &objects, &spheres, 0).0, 0);
    }

    /// A worn object is tested where its anchor puts it: the sphere of the
    /// table is relative to the anchor matrix.
    #[test]
    fn anchored_spheres_follow_their_anchor() {
        let frame = frame_for_tests();
        let worn = CullObject {
            sphere: [0.0, 1.0, 0.0, 1.0],
            flags: object_flags::ACTIVE,
            anchor: 2,
            ..CullObject::NONE
        };
        let faces = [CullFace {
            index_count: 30,
            object: 0,
            bits: pass::OPAQUE | FACE_FIRST,
            ..CullFace::NONE
        }];
        // a quarter turn about Z, then 10 m ahead of the camera
        let ahead = Mat4::from_rotation_translation(glam::Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), Vec3::new(11.0, 0.0, 0.0));
        let behind = Mat4::from_translation(Vec3::new(-10.0, 0.0, 0.0));
        let (c, r) = worn.world_sphere(&[behind.to_cols_array_2d(), ahead.to_cols_array_2d()], &[], &[]);
        assert!(c.distance(Vec3::new(10.0, 0.0, 0.0)) < 1e-5 && r == 1.0);
        let shadows = 0b111 << BIN_SHADOW;
        let palettes = [behind.to_cols_array_2d(), ahead.to_cols_array_2d()];
        assert_eq!(
            face_bins(&frame, &faces, &[worn], &world_spheres(&[worn], &palettes, &[], &[]), 0),
            (1 | shadows | 1 << BIN_REFL_WATER, true)
        );
        // the wearer turned its back to the camera: casts only
        let palettes = [behind.to_cols_array_2d(), behind.to_cols_array_2d()];
        assert_eq!(
            face_bins(&frame, &faces, &[worn], &world_spheres(&[worn], &palettes, &[], &[]), 0).0,
            shadows
        );
        // an anchor the buffer does not hold: the sphere as it is
        assert_eq!(worn.world_sphere(&[], &[], &[]).0, Vec3::new(0.0, 1.0, 0.0));
    }

    /// A rigged mesh posed by the GPU is enclosed where its skeleton puts
    /// its joint boxes; without a sane pose, its anchored sphere stands.
    #[test]
    fn posed_spheres_enclose_the_joint_boxes() {
        let skeleton = SKELETON_ANCHOR as usize;
        let mut palettes = vec![Mat4::IDENTITY.to_cols_array_2d(); skeleton + 1];
        // the skeleton stands 20 m east; joint 3 raises its box by 2 m and
        // turns it a quarter turn about Z
        palettes[skeleton] = Mat4::from_translation(Vec3::new(20.0, 0.0, 0.0)).to_cols_array_2d();
        palettes[3] = Mat4::from_rotation_translation(glam::Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), Vec3::new(0.0, 0.0, 2.0))
            .to_cols_array_2d();
        let binds = [
            SkinBind {
                inverse_bind: Mat4::IDENTITY.to_cols_array_2d(),
                joint: [0; 4],
            },
            // (bind pose: the joint sits 1 m up)
            SkinBind {
                inverse_bind: Mat4::from_translation(Vec3::new(0.0, 0.0, -1.0)).to_cols_array_2d(),
                joint: [3, 0, 0, 0],
            },
        ];
        let boxes = [
            JointBox::NONE,
            JointBox {
                min: [0.0, -0.1, 1.0],
                joint: 1,
                max: [1.0, 0.1, 1.2],
                _pad: 0,
            },
        ];
        let mesh = CullObject {
            // (rest: around the skeleton's root)
            sphere: [0.0, 0.0, 1.0, 2.5],
            flags: object_flags::ACTIVE | object_flags::RIGGED | object_flags::POSED,
            anchor: skeleton as u32 + 1,
            boxes: 1,
            box_count: 1,
            binds: 0,
            ..CullObject::NONE
        };
        // box x 0..1 turned onto y 0..1, z 1..1.2 lowered by the bind and
        // raised by the joint to 2..2.2, then moved with the skeleton
        let (c, r) = mesh.world_sphere(&palettes, &binds, &boxes);
        assert!(c.distance(Vec3::new(20.0, 0.5, 2.1)) < 1e-4, "{c}");
        assert!((r - Vec3::new(0.1, 0.5, 0.1).length()).abs() < 1e-4, "{r}");
        // not posed: the anchored sphere
        let rest = (Vec3::new(20.0, 0.0, 1.0), 2.5);
        let plain = CullObject {
            flags: object_flags::ACTIVE | object_flags::RIGGED,
            ..mesh
        };
        assert_eq!(plain.world_sphere(&palettes, &binds, &boxes), rest);
        // no box, boxes or bindings out of the tables, a palette of NaN
        assert_eq!(CullObject { box_count: 0, ..mesh }.world_sphere(&palettes, &binds, &boxes), rest);
        assert_eq!(CullObject { boxes: 2, ..mesh }.world_sphere(&palettes, &binds, &boxes), rest);
        assert_eq!(CullObject { binds: 1, ..mesh }.world_sphere(&palettes, &binds, &boxes), rest);
        palettes[3] = [[f32::NAN; 4]; 4];
        assert_eq!(mesh.world_sphere(&palettes, &binds, &boxes), rest);
        // a pose thrown far away is no pose
        palettes[3] = Mat4::from_translation(Vec3::new(0.0, 500.0, 0.0)).to_cols_array_2d();
        assert_eq!(mesh.world_sphere(&palettes, &binds, &boxes), rest);
    }

    #[test]
    fn posed_spheres_match_the_eight_corners_bit_for_bit() {
        let mut palettes = vec![Mat4::IDENTITY.to_cols_array_2d(); SKELETON_ANCHOR as usize + 1];
        let binds = [SkinBind {
            inverse_bind: Mat4::IDENTITY.to_cols_array_2d(),
            joint: [0; 4],
        }];
        let mesh = CullObject {
            sphere: [0.0, 0.0, 0.0, 2.5],
            flags: object_flags::POSED,
            anchor: SKELETON_ANCHOR + 1,
            box_count: 2,
            ..CullObject::NONE
        };
        let a = JointBox {
            min: [-1.25, 0.1, 0.5],
            max: [0.25, 1.0, 2.0],
            ..JointBox::NONE
        };
        let b = JointBox {
            min: [-0.0, 0.0, -0.5],
            max: [0.75, -0.0, 0.0],
            ..JointBox::NONE
        };
        let reflected = Mat4::from_scale_rotation_translation(
            Vec3::new(-1.3, 0.6, 2.0),
            glam::Quat::from_rotation_y(0.7),
            Vec3::new(4.0, 2.0, -1.0),
        );
        assert!(transformed_box(reflected, Vec3::from_array(a.min), Vec3::from_array(a.max)).is_some());
        assert!(transformed_box(Mat4::IDENTITY, Vec3::from_array(b.min), Vec3::from_array(b.max)).is_none());
        for transform in [reflected, Mat4::IDENTITY, Mat4::from_scale(Vec3::new(0.0, -2.0, 0.0))] {
            palettes[0] = transform.to_cols_array_2d();
            let m = Mat4::IDENTITY * transform * Mat4::IDENTITY;
            for boxes in [[a, b], [b, a], [b, b]] {
                let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                for bounds in boxes {
                    for z in [bounds.min[2], bounds.max[2]] {
                        for y in [bounds.min[1], bounds.max[1]] {
                            for x in [bounds.min[0], bounds.max[0]] {
                                let p = m.transform_point3(Vec3::new(x, y, z));
                                min = min.min(p);
                                max = max.max(p);
                            }
                        }
                    }
                }
                let (center, radius) = mesh.world_sphere(&palettes, &binds, &boxes);
                let bits = |v: Vec3| v.to_array().map(f32::to_bits);
                assert_eq!(bits(center), bits((min + max) * 0.5));
                assert_eq!(radius.to_bits(), ((max - min) * 0.5).length().max(0.05).to_bits());
            }
        }
    }

    #[test]
    fn posed_spheres_reject_invalid_corners_offsets_and_strict_limits() {
        let anchor = SKELETON_ANCHOR + 1;
        let mut palettes = vec![Mat4::IDENTITY.to_cols_array_2d(); anchor as usize + 1];
        let mut binds = [SkinBind {
            inverse_bind: Mat4::IDENTITY.to_cols_array_2d(),
            joint: [0; 4],
        }; 2];
        let mut boxes = [JointBox {
            min: [0.25; 3],
            max: [1.0; 3],
            ..JointBox::NONE
        }; 2];
        let mesh = CullObject {
            sphere: [0.0, 0.0, 0.0, 2.5],
            flags: object_flags::POSED,
            anchor: anchor + 1,
            box_count: 2,
            binds: 1,
            ..CullObject::NONE
        };
        let rest = (Vec3::ZERO, 2.5);
        assert_ne!(mesh.world_sphere(&palettes, &binds, &boxes), rest);
        for bad in [
            CullObject {
                boxes: 1,
                box_count: u32::MAX,
                ..mesh
            },
            CullObject { boxes: u32::MAX, ..mesh },
            CullObject { binds: u32::MAX, ..mesh },
            CullObject { box_count: 0, ..mesh },
        ] {
            assert_eq!(bad.world_sphere(&palettes, &binds, &boxes), rest);
        }
        boxes[1].joint = u32::MAX;
        assert_eq!(mesh.world_sphere(&palettes, &binds, &boxes), rest);
        boxes[1].joint = 0;
        binds[1].joint[0] = u32::MAX;
        assert_eq!(mesh.world_sphere(&palettes, &binds, &boxes), rest);
        binds[1].joint[0] = 0;
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX] {
            boxes[1].max[0] = invalid;
            assert_eq!(mesh.world_sphere(&palettes, &binds, &boxes), rest);
        }
        boxes[1] = boxes[0];
        let edge = Vec3::new(POSED_COORD_MAX - 1.0, 0.0, 0.0);
        palettes[anchor as usize] = Mat4::from_translation(edge).to_cols_array_2d();
        assert_eq!(mesh.world_sphere(&palettes, &binds, &boxes), (edge, 2.5));
        palettes[anchor as usize] = Mat4::IDENTITY.to_cols_array_2d();
        boxes.fill(JointBox {
            min: [-POSED_RADIUS_MAX, 0.0, 0.0],
            max: [POSED_RADIUS_MAX, 0.0, 0.0],
            ..JointBox::NONE
        });
        assert_eq!(mesh.world_sphere(&palettes, &binds, &boxes), rest);
    }

    /// A buffer may be valid to allocate but too large to bind in full.
    /// Keep the table usable when its rounded growth crosses that limit.
    #[test]
    #[ignore]
    fn gpu_table_growth_respects_the_whole_storage_binding_limit() {
        let _gpu = crate::test_gpu::lock();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("Vulkan adapter");
        let mut limits = adapter.limits();
        limits.max_buffer_size = 4 << 20;
        limits.max_storage_buffer_binding_size = 1_500_000;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits,
            ..Default::default()
        }))
        .expect("GPU device");
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut table = GpuTable::new(&device, "table binding limit", 16, 0u32);
        let mut writes = GpuWrites::default();
        table.set(275_000, 123);
        table.flush(&device, &mut writes);
        assert_eq!(table.buffer().size(), 1_500_000);
        assert_eq!(table.uploaded, 1_100_004);
        assert_eq!(table.generation, 1);
        writes.replay(&mut crate::writes::QueueSink(&queue));
        queue.submit([]);
        let previous = table.buffer().clone();
        table.set(375_000, 456);
        table.flush(&device, &mut writes);
        assert_eq!(
            table.buffer(),
            &previous,
            "a table beyond the hard limit retains its valid allocation"
        );
        assert_eq!(table.generation, 1);
        writes.replay(&mut crate::writes::QueueSink(&queue));
        queue.submit([]);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[storage(0, true)],
        });
        let _binding = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("table binding limit"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: table.buffer().as_entire_binding(),
            }],
        });
        assert!(pollster::block_on(scope.pop()).is_none());
    }

    /// A growth just past a power of two can still fit the device even
    /// when doubling its indirect buffer cannot. Exercise a real Vulkan
    /// device with a smaller declared limit instead of exhausting VRAM.
    #[test]
    #[ignore]
    fn gpu_cull_growth_respects_buffer_limits() {
        let _gpu = crate::test_gpu::lock();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("Vulkan adapter");
        let mut limits = adapter.limits();
        // Keep 4352 slots available even when the pass count changes.
        // The next power of two (8192) must still exceed both limits.
        let bytes = GpuCull::args_desc(4352).size;
        limits.max_buffer_size = bytes;
        limits.max_storage_buffer_binding_size = bytes;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits,
            ..Default::default()
        }))
        .expect("GPU device");
        let mut cull = GpuCull::new(&device);
        assert!(GpuCull::fits(&device, 4097, 0));
        assert!(GpuCull::fits(&device, 4352, 0));
        assert!(!GpuCull::fits(&device, 4353, 0), "larger scenes must select the CPU lists");
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        cull.prepare(&device, &queue, 4097, 0, u32::MAX, CullFrame::zeroed());
        let error = pollster::block_on(validation.pop());
        assert!(error.is_none(), "growth installed an invalid GPU buffer: {error:?}");
        assert!(cull.cap() >= 4097, "all faces still fit");
        assert!(cull.args().size() <= device.limits().max_buffer_size);
        assert!(cull.args().size() <= device.limits().max_storage_buffer_binding_size);
    }

    /// Run in its own process with AURORA_GPU_OOM=0: only our fallible
    /// growth allocations are refused, after the working buffers exist.
    #[test]
    #[ignore]
    fn gpu_cull_growth_keeps_working_buffers_after_oom() {
        assert_eq!(std::env::var("AURORA_GPU_OOM").as_deref(), Ok("0"), "run with AURORA_GPU_OOM=0");
        let _gpu = crate::test_gpu::lock();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("Vulkan adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .expect("GPU device");
        let mut cull = GpuCull::new(&device);
        let size = cull.args().size();
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        cull.prepare(&device, &queue, 4097, 4097, u32::MAX, CullFrame::zeroed());
        assert_eq!(cull.cap(), 4096);
        assert_eq!(cull.sphere_cap, 4096);
        assert_eq!(cull.args().size(), size);
        assert_eq!((cull.faces, cull.objects), (4096, 4096));
        assert!(cull.face_backoff.waiting() && cull.sphere_backoff.waiting());
        // The source tables can also be the ones whose growth failed.
        let mut writes = GpuWrites::default();
        let mut sources = CullTables::new(&device);
        sources.objects.ensure_len(4097);
        sources.objects.flush(&device, &mut writes);
        assert!(sources.objects.backoff.waiting());
        assert_eq!((sources.objects.len(), sources.objects.gpu_len()), (4097, 4096));
        let mut faces = GpuTable::new(&device, "test faces", 2, CullFace::NONE);
        faces.ensure_len(3);
        faces.flush(&device, &mut writes);
        assert!(faces.backoff.waiting());
        assert_eq!((faces.len(), faces.gpu_len()), (3, 2));
        writes.replay(&mut crate::writes::QueueSink(&queue));
        queue.submit([]);
        // Existing scene entries remain usable while the excess waits.
        cull.prepare(&device, &queue, 1024, 1024, u32::MAX, CullFrame::zeroed());
        assert_eq!((cull.faces, cull.objects), (1024, 1024));
        assert!(pollster::block_on(validation.pop()).is_none());
    }

    /// The compute passes give the reference bins, in record order, for a
    /// random scene larger than one workgroup and one scan chunk. Needs a
    /// GPU: `cargo test -p aurora-render gpu_bins -- --ignored`.
    #[test]
    #[ignore]
    fn gpu_bins_match_the_reference() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .expect("GPU device");
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rand = move |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as u32
        };
        let mut cull = GpuCull::new(&device);
        let mut tables = CullTables::new(&device);
        let n_obj = 3000u32;
        // six skeletons: joints, then anchors. Whole-metre translations,
        // which the GPU and the reference apply to the same bit
        const SKELETONS: u32 = 6;
        let per = PALETTE_STRIDE as usize;
        let mut palettes: Vec<[[f32; 4]; 4]> = (0..SKELETONS as usize * per)
            .map(|k| {
                let range = if k % per < SKELETON_ANCHOR as usize { 3 } else { 60 };
                let mut at = |n: u32| rand(n) as f32 - (n / 2) as f32;
                Mat4::from_translation(Vec3::new(at(range), at(range), at(range.min(10)))).to_cols_array_2d()
            })
            .collect();
        // the first dry, the second snowed on, then: at the water, the same
        // with a wet memory, out of it and still wet, high over it and dried
        let mut mark = |skeleton: usize, entry: u32, m: [[f32; 4]; 4]| palettes[skeleton * per + entry as usize] = m;
        let corner = [0.0, 0.0, 0.0, AVATAR_SNOW_MARK];
        mark(1, AVATAR_SNOW, [[0.0, 0.0, 0.0, 1.0], [0.0; 4], [0.0; 4], corner]);
        for (skeleton, line, block) in [
            (2, [0.0, 0.0, 0.0, 0.5], 0.0),
            (3, [1.0, 0.25, 0.0, 0.5], 1.0),
            (4, [0.0; 4], 1.0),
            (5, [-500.0, 0.0, 0.0, 0.5], 2.0),
        ] {
            mark(skeleton, AVATAR_WATER, [[0.0; 4], line, [block, 0.0, 0.0, 0.0], corner]);
        }
        // (cells along an axis, which both sides turn to the same bit)
        let mut memory = vec![[0u32; 4]; 2 * AVATAR_WET_JOINTS];
        for d in &mut memory[..AVATAR_WET_JOINTS] {
            if rand(3) != 0 {
                let axis = [[0x7fff, 0], [0x7fff_0000, 0], [0, 0x7fff]][rand(3) as usize];
                *d = [0x80 << (rand(4) * 8), 0, axis[0], axis[1] | (4000 + rand(20_000)) << 16];
            }
        }
        let memory_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: std::mem::size_of_val(&memory[..]) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&memory_buffer, 0, bytemuck::cast_slice(&memory));
        let binds: Vec<SkinBind> = (0..200)
            .map(|_| SkinBind {
                inverse_bind: Mat4::from_translation(Vec3::new(rand(3) as f32 - 1.0, rand(3) as f32 - 1.0, rand(3) as f32 - 1.0))
                    .to_cols_array_2d(),
                joint: [rand(SKELETON_ANCHOR), 0, 0, 0],
            })
            .collect();
        let bind_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: std::mem::size_of_val(&binds[..]) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&bind_buffer, 0, bytemuck::cast_slice(&binds));
        let boxes: Vec<JointBox> = (0..300)
            .map(|_| {
                let min = [rand(3) as f32 - 2.0, rand(3) as f32 - 2.0, rand(3) as f32 - 2.0];
                JointBox {
                    min,
                    joint: rand(40),
                    max: [min[0] + 1.0 + rand(2) as f32, min[1] + 1.0, min[2] + rand(3) as f32],
                    _pad: 0,
                }
            })
            .collect();
        for (i, b) in boxes.iter().enumerate() {
            tables.boxes.set(i, *b);
        }
        let palette_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (palettes.len() * 64) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&palette_buffer, 0, bytemuck::cast_slice(&palettes));
        let mut objects = Vec::new();
        for i in 0..n_obj {
            let avatar = rand(10) == 0;
            let o = CullObject {
                sphere: [
                    rand(200) as f32 - 100.0,
                    rand(200) as f32 - 100.0,
                    rand(40) as f32 - 20.0,
                    0.1 + rand(50) as f32 * 0.1,
                ],
                flags: object_flags::ACTIVE
                    | if avatar { object_flags::AVATAR } else { 0 }
                    | if rand(8) == 0 { object_flags::RIGGED } else { 0 }
                    | if rand(30) == 0 { object_flags::HUD } else { 0 }
                    | if rand(5) == 0 { object_flags::NO_PROBE } else { 0 }
                    | if rand(3) != 0 { object_flags::BOUNDED } else { 0 },
                avatar: if avatar {
                    i
                } else if rand(6) == 0 {
                    rand(n_obj)
                } else {
                    NO_OBJECT
                },
                state: rand(8),
                anchor: if !avatar && rand(4) == 0 {
                    1 + rand(SKELETONS) * per as u32 + rand(AVATAR_SNOW)
                } else {
                    0
                },
                binds: if avatar { 1 + rand(SKELETONS) * per as u32 } else { 0 },
                ..CullObject::NONE
            };
            // a rigged mesh posed by one of the skeletons: a few joint
            // boxes (now and then out of the tables: its rest sphere)
            let bind_range = if rand(20) == 0 { 400 } else { 160 };
            let o = if !avatar && rand(5) == 0 {
                CullObject {
                    sphere: [0.0, 0.0, 1.0, 3.0],
                    flags: o.flags | object_flags::RIGGED | object_flags::POSED,
                    anchor: 1 + rand(SKELETONS) * per as u32 + SKELETON_ANCHOR,
                    boxes: rand(290),
                    box_count: rand(7),
                    binds: rand(bind_range),
                    ..o
                }
            } else {
                o
            };
            let o = if i < 32 {
                CullObject {
                    sphere: [0.0, i as f32 * 0.1, 0.0, 2.0],
                    flags: object_flags::ACTIVE
                        | if i == 0 { object_flags::AVATAR } else { object_flags::RIGGED }
                        | if i.is_multiple_of(2) {
                            object_flags::FIRST_PERSON_HIDDEN
                        } else {
                            0
                        },
                    avatar: 0,
                    state: avatar_state::FULL,
                    ..CullObject::NONE
                }
            } else {
                o
            };
            tables.objects.set(i as usize, o);
            objects.push(o);
        }
        assert!(objects.iter().any(|o| o.flags & object_flags::POSED != 0));
        let spheres = world_spheres(&objects, &palettes, &binds, &boxes);
        assert!(
            objects
                .iter()
                .zip(&spheres)
                .any(|(o, s)| o.flags & object_flags::POSED != 0 && s.1 != 3.0),
            "some object is posed"
        );
        let n_faces = 70_000usize;
        let mut faces: Vec<CullFace> = (0..n_faces)
            .map(|_| {
                if rand(20) == 0 {
                    return CullFace::NONE;
                }
                CullFace {
                    index_count: 3 + 3 * rand(100),
                    first_index: rand(100_000),
                    base_vertex: rand(100_000) as i32,
                    object: rand(n_obj),
                    bits: rand(7) | if rand(4) == 0 { FACE_FIRST } else { 0 } | if rand(4) == 0 { FACE_FIRST_PERSON_HIDDEN } else { 0 },
                    _pad: [0; 3],
                }
            })
            .collect();
        // This visible opaque face deliberately points beyond the bound
        // index buffer, while the surrounding draws remain valid.
        faces[1] = CullFace {
            index_count: 3,
            first_index: 200_001,
            object: 1,
            bits: pass::OPAQUE | FACE_FIRST,
            ..CullFace::NONE
        };
        // (some faces whose animated texture keeps them out of what a kept
        // projector map holds)
        for f in faces.iter_mut().step_by(5).filter(|f| f.object != NO_OBJECT) {
            f.bits |= FACE_ANIMATED;
        }
        let mut table = GpuTable::new(&device, "faces", 16, CullFace::NONE);
        for (i, f) in faces.iter().enumerate() {
            table.set(i, *f);
        }
        let mut writes = GpuWrites::default();
        table.flush(&device, &mut writes);
        tables.objects.flush(&device, &mut writes);
        tables.boxes.flush(&device, &mut writes);
        writes.replay(&mut crate::writes::QueueSink(&queue));
        // visible last frame (occlusion phase 1 list)
        let was: Vec<u32> = (0..n_faces).map(|_| rand(2)).collect();
        let visibility = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: n_faces as u64 * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&visibility, 0, bytemuck::cast_slice(&was));
        let mut frame = frame_for_tests();
        // (some of the objects are at the edge of the draw distance)
        frame.edge = [frame.eye[3] * 0.2, 9000.0, 1.0, 0.0];
        frame.groups[1] = 1;
        frame.sizes[3] = frame_flags::FIRST_PERSON
            | frame_flags::SHOW_SELF
            | frame_flags::SHADOWS
            | frame_flags::REFLECTIONS
            | frame_flags::WATER
            | frame_flags::WATER_AIR
            | frame_flags::PROBE
            | frame_flags::PROBE_SHADOW
            | frame_flags::OCCLUSION
            | frame_flags::SHADOW_STATS
            | frame_flags::BLEND_CASTS;
        // Exercise every projector bin, including the upper packed-counter
        // words and the highest frame-flag bit.
        for k in 0..SPOT_SHADOWS {
            frame.sizes[3] |= frame_flags::SPOT << k;
        }
        // kept projector maps: four drawn to be kept, four kept, the rest whole
        frame.held = [0x00f0, 0x0f00, 1, 5];
        for (j, r) in frame.restless.iter_mut().enumerate() {
            *r = objects[(j * 53 + 11) % n_obj as usize].sphere;
        }
        // caster volumes: the east half in the second cascade, a slanted slab in the third
        frame.shadow_planes[1][0] = [-1.0, 0.0, 0.0, 5.0];
        frame.shadow_planes[2][3] = [0.6, 0.0, 0.8, 10.0];
        frame.shadow_planes[2][SHADOW_PLANES - 1] = [-0.6, 0.0, -0.8, 30.0];
        // merged cascades: squares of 8, 32 and 64 m, the opaque casters
        // of a finer one left out of the next. Binary scales keep a sphere
        // exactly on a plane from rounding to opposite sides on CPU/GPU.
        // Their light is tilted from z towards x, as the sun's is: the
        // columns of such a matrix are not as long as its rows
        // (`in_cascade`), and its entries put no sphere exactly on a plane.
        let tilt = Mat4::from_rotation_y(1.0);
        frame.cascades = [0.125, 0.03125, 0.015625].map(|s| (Mat4::from_scale(Vec3::new(s, s, 0.01)) * tilt).to_cols_array_2d());
        frame.dist[3] = 2048.0;
        frame.shadow_cone.copy_from_slice(&frame.planes[..4]);
        frame.shadow_reach = [20.0, 36.0, 0.25, 0.5];
        // kept cascades: the first and the third hold their still casters,
        // each made for an eye of its own; the first makes two parts of its
        // layer again, the third one; some objects changed a moment ago
        frame.kept = [0b101, 40, 0, 0];
        frame.kept_eye = [[3.3, -2.1, 0.7, 4.5], [0.0; 4], [-11.7, 6.3, 1.9, 16.5]];
        // (within the shadow distance and twice the fade inside the draw
        // distance, as held_cascades.rs keeps them)
        frame.kept_light = [[0.36, 0.48, -0.8, 0.0]; 3];
        frame.kept_rule = [[36.3, frame.dist[2] * 0.9, 21.7, 0.0], [0.0; 4], [30.1, frame.dist[2], 400.0, 0.0]];
        frame.kept_rects[0][0] = [-0.913, -0.871, 0.107, 0.643];
        frame.kept_rects[0][5] = [0.351, -0.427, 0.933, 0.911];
        frame.kept_rects[2][KEPT_RECTS - 1] = [-0.357, -1.0, 0.293, 1.0];
        // (a layer that is being made, its second share of four drawn this
        // frame; and one that serves while another, for another eye, is made
        // beside it, its second share of three drawn this frame: the part
        // above is what the serving one no longer holds)
        frame.kept_share[0] = [1, 4, 2, 0];
        frame.kept_share[2] = [1, 3, 3, 1];
        frame.kept_beside = frame.cascades[0];
        frame.kept_beside_near = [[0.36, 0.48, -0.8, 0.0], [1.0, 2.0, 0.5, 12.0], [33.0, frame.dist[2], 300.0, 0.0]];
        for (j, u) in frame.unsettled.iter_mut().enumerate() {
            *u = objects[(j * 37 + 40) % n_obj as usize].sphere;
        }
        // Exterior and reflection share one draw bin but retain independent
        // frusta. Include objects behind the main/reflection camera as well.
        frame.water_air = view_planes(
            glam::camera::rh::proj::directx::perspective_infinite_reverse(1.8, 1.6, 0.01)
                * glam::camera::rh::view::look_at_mat4(Vec3::ZERO, -Vec3::Y, Vec3::Z),
        )
        .map(|p| p.to_array());
        frame.probe = view_planes(
            glam::camera::rh::proj::directx::perspective_infinite_reverse(1.5, 1.0, 0.1)
                * glam::camera::rh::view::look_at_mat4(Vec3::ZERO, Vec3::Y, Vec3::Z),
        )
        .map(|p| p.to_array());
        frame.probe_eye = [0.0, 40.0, 0.0, 40.0];
        cull.prepare(&device, &queue, n_faces, tables.objects.len(), 200_000, frame);
        // the fades of the frame before
        // (most of them this face's own, a few another's)
        let kept: Vec<[u32; 2]> = (0..n_faces)
            .map(|i| {
                let owner = if rand(8) == 0 { rand(n_obj) } else { faces[i].object };
                [0, rand(EDGE_GONE + 1) | if rand(2) == 0 { EDGE_IN } else { 0 } | edge_tag(owner)]
            })
            .collect();
        queue.write_buffer(cull.masks().0, 0, bytemuck::cast_slice(&kept));
        let mut f = frame;
        f.sizes[0] = n_faces as u32;
        f.sizes[1] = n_obj;
        let mut encoder = device.create_command_encoder(&Default::default());
        cull.encode(
            &device,
            &mut encoder,
            &CullInputs {
                faces: table.buffer(),
                objects: tables.objects.buffer(),
                palettes: &palette_buffer,
                skin_binds: &bind_buffer,
                boxes: tables.boxes.buffer(),
                wet_memory: memory_buffer.as_entire_binding(),
            },
            &visibility,
            None,
        );
        let size = cull.args().size();
        let read = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: crate::readback::readback_size(size),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let args_read = read("args");
        let counts_read = read("counts");
        let masks_read = read("masks");
        encoder.copy_buffer_to_buffer(cull.args(), 0, &args_read, 0, size);
        encoder.copy_buffer_to_buffer(cull.counts(), 0, &counts_read, 0, (COUNTS * 4) as u64);
        encoder.copy_buffer_to_buffer(cull.masks().0, 0, &masks_read, 0, n_faces as u64 * MASK_BYTES);
        queue.submit([encoder.finish()]);
        masks_read.map_async(wgpu::MapMode::Read, .., |_| {});
        args_read.map_async(wgpu::MapMode::Read, .., |_| {});
        counts_read.map_async(wgpu::MapMode::Read, .., |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let args = args_read.get_mapped_range(..).expect("args mapped");
        let args = crate::readback::u32s(&args[..size as usize]);
        let counts = counts_read.get_mapped_range(..).expect("counts mapped");
        let counts = crate::readback::u32s(&counts[..COUNTS * 4]);
        // a face past the index buffer is counted once and its triangles left out
        let fits = |i: usize| !bound_index_range(faces[i].first_index, faces[i].index_count, 200_000).2;
        let mut listed = Vec::with_capacity(n_faces);
        let mut wanted = Vec::with_capacity(n_faces);
        let (mut visible, mut tris, mut weather_tris, mut clamped_faces) = (0, 0, 0, 0);
        let mut all_receivers = f;
        all_receivers.shadow_reach = [0.0; 4];
        let mut rejected = false;
        let weather = WeatherTables {
            palettes: &palettes,
            binds: &binds,
            boxes: &boxes,
            memory: &memory,
        };
        let weathered: Vec<bool> = objects.iter().map(|o| weather.weathered(o)).collect();
        for (what, flag) in [
            ("bodies", object_flags::AVATAR),
            ("posed", object_flags::POSED),
            ("worn", object_flags::BOUNDED),
        ] {
            let of = |w: bool| {
                let kind = |o: &CullObject| o.flags & flag != 0 && (o.anchor != 0 || o.flags & object_flags::AVATAR != 0);
                objects.iter().zip(&weathered).filter(|(o, x)| kind(o) && **x == w).count()
            };
            assert!(
                of(true) > 10 && of(false) > 10,
                "{what}: {} with weather, {} without",
                of(true),
                of(false)
            );
        }
        for i in 0..n_faces {
            let (m, v) = face_bins_from(&f, &faces, &objects, &spheres, i, kept[i][1]);
            rejected = rejected || face_bins_from(&all_receivers, &faces, &objects, &spheres, i, kept[i][1]).0 != m;
            let m = with_weather(m, faces[i].object != NO_OBJECT && weathered[faces[i].object as usize]);
            let layers = face_kept(&f, &faces, &objects, &spheres, i, kept[i][1]);
            wanted.push(m);
            listed.push((i as u32, m, layers));
            visible += v as u32;
            clamped_faces += (m != 0 && !fits(i)) as u32;
            for b in (0..MAIN_BINS).chain(BIN_WEATHER..DRAWN_BINS) {
                if in_bin(m, layers, b) && fits(i) {
                    tris += faces[i].index_count / 3;
                    if b >= BIN_WEATHER {
                        weather_tris += faces[i].index_count / 3;
                    }
                }
            }
        }
        // (a kept cascade's bin: what its layer takes, then the rest)
        let expect: Vec<Vec<u32>> = (0..BINS).map(|b| bin_order(&listed, b)).collect();
        for k in [0, 2] {
            for (bin, what) in [(BIN_KEPT, "depth only"), (BIN_KEPT_ALPHA, "alpha tested")] {
                let (held, all) = (expect[bin + k].len(), expect[bin - BIN_KEPT + BIN_SHADOW + k].len());
                assert!(held > 5 && held + 5 < all, "cascade {k}, {what}: {held} of {all} for its layer");
            }
        }
        assert!(expect[BIN_KEPT + 1].is_empty() && expect[BIN_KEPT_ALPHA + 1].is_empty());
        let unsettled = |o: &CullObject| f.unsettled[..f.kept[1] as usize].contains(&o.sphere);
        let held_back = |face: &&CullFace| {
            objects
                .get(face.object as usize)
                .is_some_and(|o| unsettled(o) && stands_still(o, face.bits, n_obj))
        };
        assert!(
            faces.iter().filter(held_back).count() > 20,
            "some still casters changed a moment ago"
        );
        let deep = (0..n_obj as usize)
            .filter(|&o| {
                let from = spheres[o].0 - Vec3::new(3.3, -2.1, 0.7);
                from.length() + 4.5 - spheres[o].1 < 36.3 && !kept_near(&f, 0, spheres[o].0, spheres[o].1)
            })
            .count();
        assert!(deep > 20, "{deep} casters near enough, past the depths of the first layer");
        assert!(rejected, "the receiver check omits some posed casters");
        // what the edge of the draw distance takes of each face
        let masks: Vec<[u32; 2]> = bytemuck::cast_slice(&masks_read.get_mapped_range(..).expect("masks mapped")).to_vec();
        let edges: Vec<u32> = (0..n_faces)
            .map(|i| face_edge(&f, &faces, &objects, &spheres, i, kept[i][1]))
            .collect();
        for (i, edge) in edges.iter().enumerate() {
            assert_eq!(masks[i], [wanted[i], *edge], "bins and edge of face {i}");
        }
        assert!(
            edges.iter().filter(|e| (1..EDGE_GONE).contains(&(**e & EDGE_GONE))).count() > 10,
            "some fade"
        );
        assert!(edges.iter().any(|e| e & EDGE_BLEND != 0 && e & EDGE_GONE > 0), "a blended one too");
        assert!(expect.iter().take(MAIN_BINS + 3).all(|e| !e.is_empty()), "every bin used");
        assert!(
            expect[BIN_WEATHER..DRAWN_BINS].iter().all(|e| !e.is_empty()),
            "every bin of water and snow used"
        );
        assert!(
            expect[BIN_SPOT..BIN_SPOT + SPOT_SHADOWS].iter().all(|e| !e.is_empty()),
            "every projector shadow bin used"
        );
        assert!(
            expect[BIN_SHADOW_ALPHA..BIN_SHADOW_ALPHA + 3].iter().all(|e| !e.is_empty()),
            "alpha tested casters in every cascade"
        );
        let cascades = frame.cascades.map(|m| Mat4::from_cols_array_2d(&m));
        let left_out = (0..n_obj as usize)
            .filter(|&o| merged_from_finer(&cascades, &frame.shadow_planes, frame.dist[3], 2, spheres[o].0, spheres[o].1))
            .count();
        assert!(
            left_out > 50 && left_out < n_obj as usize - 50,
            "{left_out} objects left out of the third cascade"
        );
        // the casters' statistics of each cascade
        for k in 0..3 {
            let casters = || expect[BIN_SHADOW + k].iter().chain(&expect[BIN_SHADOW_ALPHA + k]);
            let rigged =
                |rec: &&u32| objects[faces[**rec as usize].object as usize].flags & (object_flags::RIGGED | object_flags::AVATAR) != 0;
            let tris = |rec: &u32| {
                if fits(*rec as usize) {
                    faces[*rec as usize].index_count / 3
                } else {
                    0
                }
            };
            assert_eq!(counts[COUNT_SHADOW + k], casters().map(tris).sum::<u32>(), "cascade {k} triangles");
            assert_eq!(
                counts[COUNT_SHADOW + 3 + k],
                casters().filter(rigged).count() as u32,
                "cascade {k} rigged"
            );
            assert_eq!(counts[COUNT_SHADOW + 6 + k], casters().filter(rigged).map(tris).sum::<u32>());
        }
        assert_eq!(counts[COUNT_VISIBLE], visible);
        assert_eq!(counts[COUNT_TRIANGLES], tris);
        assert_eq!(counts[COUNT_WEATHER_TRIS], weather_tris);
        let probe_tris: u32 = expect[BIN_PROBE]
            .iter()
            .filter(|&&i| fits(i as usize))
            .map(|&i| faces[i as usize].index_count / 3)
            .sum();
        assert_eq!(counts[COUNT_PROBE_TRIS], probe_tris, "probe capture triangles");
        assert!(clamped_faces > 0, "the invalid face should be drawn somewhere");
        assert_eq!(counts[COUNT_CLAMPED], clamped_faces, "each clamped face counted once");
        let cap = cull.cap() as usize;
        for (b, e) in expect.iter().enumerate() {
            assert_eq!(counts[count_of(b)] as usize, e.len(), "bin {b} size");
            if b >= DRAWN_BINS {
                continue;
            }
            for (j, &rec) in e.iter().enumerate() {
                let a = &args[(b * cap + j) * 5..(b * cap + j) * 5 + 5];
                let fc = &faces[rec as usize];
                let (first_index, index_count, _) = bound_index_range(fc.first_index, fc.index_count, 200_000);
                assert_eq!(a, [index_count, 1, first_index, fc.base_vertex as u32, rec], "bin {b} slot {j}");
            }
            if b < MAIN_BINS {
                // phase 1 prepass list: the bin's draws visible last frame,
                // those with water or snow on them too, any order
                let both = e.iter().chain(&expect[BIN_WEATHER + b]);
                let mut want: Vec<u32> = both.copied().filter(|&r| was[r as usize] != 0).collect();
                let n = counts[COUNT_PRE1 + b] as usize;
                let mut got: Vec<u32> = (0..n).map(|j| args[((REGION_PRE1 + b) * cap + j) * 5 + 4]).collect();
                want.sort_unstable();
                got.sort_unstable();
                assert_eq!(got, want, "phase 1 list of bin {b}");
            }
        }
    }
}
