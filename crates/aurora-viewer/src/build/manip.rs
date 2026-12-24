// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   [Firestorm] newview/llmanip.cpp, newview/llmanip.h,
//   newview/llmaniprotate.cpp, newview/llmaniprotate.h,
//   newview/llmanipscale.cpp, newview/llmanipscale.h,
//   newview/llmaniptranslate.cpp, newview/llmaniptranslate.h,
//   newview/llselectmgr.cpp, newview/llselectmgr.h, llui/llui.cpp,
//   llui/llui.h, newview/llviewerobject.cpp, newview/llviewerobject.h,
//   newview/llworld.cpp, newview/llworld.h, llmath/xform.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kadah Coba (FS:KC, pivot point controls), Kitty
//     Barnett (RLVa:KB, duplicate check) and Armin Weatherwax (AW, OpenSim
//     limits)
//   [Alchemy] newview/llselectmgr.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The edit manipulators: move arrows and plane handles (LLManipTranslate),
//! rotation rings (LLManipRotate) and stretch handles (LLManipScale), with
//! their grid snapping, snap rulers and the position readout.
//!
//! Handles keep a constant size on screen, in interface points: like
//! LLUI::getScaleFactor(), the display scale grows them. Aurora uses longer
//! 80 pt move arrows and separated plane handles for easier picking, a 100 pt
//! rotation sphere, thicker strokes and 14 pt stretch boxes. The "Manipulator
//! size" setting (`gizmo_scale`) scales the whole manipulator, pick areas
//! included. Objects follow the mouse locally;
//! MultipleObjectUpdate goes out on release (stretching also every
//! 0.1 s like LLManipScale::sendUpdates).

#[cfg(test)]
use super::bounds_of;
use super::draw::{GRIDLINE, Painter3d, axis_color, fade, manip_grey};
use super::geom::{Cam, nearest_on_line, ray_plane, round_to, seg_distance, subdivision_level};
use super::object_snap::{self, Constraint};
use super::{Bounds, BuildSettings, EditMode, Grid, Mods, PrimLimits, selection_bounds};
use crate::scene::Scene;
use crate::world::World;
use crate::world::objects::ObjKey;
use aurora_net::RegionHandle;
use aurora_net::build::{BuildCmd, TransformUpdate};
use egui::{Pos2, Stroke};
use glam::{Quat, Vec3};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Aurora: 80 pt move arrows instead of LLManipTranslate's 50 pt, with
/// proportionally larger heads. Stretch boxes keep their existing size.
const ARROW_PX: f32 = 80.0;
const SELECTED_ARROW_SCALE: f32 = 1.3;
const HOTSPOT_START: f32 = 0.2;
const HOTSPOT_END: f32 = 1.2;
/// Aurora: paired axis-colored triangles, nominally beyond the arrows
/// (center and half side, in arrow lengths). Screen-space clearance also
/// keeps them outside the arrows at oblique angles. The Legacy Viewer's
/// LLManipTranslate::renderTranslationHandles uses 1.8 arrow lengths.
const PLANE_OFFSET: f32 = 1.50;
const PLANE_HALF: f32 = 0.14;
const PLANE_GAP_PX: f32 = 12.0;
/// Arrow head: height and radius, in arrow lengths.
const ARROW_HEAD: (f32, f32) = (0.26, 0.12);
/// Aurora: thicker than LLManipTranslate's 2 px shafts, with its picking
/// tolerance; shared by the rotation rings.
const STROKE_PX: (f32, f32) = (4.0, 6.0);
const MIN_PLANE_MANIP_DOT: f32 = 0.25;
const SNAP_GUIDE_SCREEN_SIZE: f32 = 0.7;
const SNAP_ARROW_SCALE: f32 = 0.7;
const SCALE_HALF_LIFE: f32 = 0.07;
const DRAG_SLOP_PX: f32 = 2.0;
/// MaxDragDistance (LimitDragDistance on).
/// LLManipRotate constants.
const RING_PX: f32 = 100.0;
const SNAP_ANGLE: f32 = 5.625;
/// LLManipScale: pick radius, box size, streaming interval.
const SCALE_PICK_PX: f32 = 14.0;
const SCALE_BOX_PX: f32 = 14.0;
const SCALE_UPDATE_DELAY: f32 = 0.1;
const SNAP_GUIDE_SCREEN_OFFSET: f32 = 0.05;
/// Tick label spacing in pixels (LLManip::sTickLabelSpacing).
const LABEL_SPACING: (f32, f32) = (60.0, 25.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// Move along a grid axis.
    Arrow(usize),
    /// Move in the plane whose normal is this grid axis (YZ, XZ, XY).
    Plane(usize),
    /// Rotate about a grid axis.
    Ring(usize),
    /// Rotate about the view direction.
    Roll,
    /// Free rotation (inside the sphere).
    Free,
    /// Stretch corner (bit 0 = +x, 1 = +y, 2 = +z).
    Corner(u8),
    /// Stretch face (axis, positive side).
    Face(usize, bool),
}

fn unit(i: usize) -> Vec3 {
    let mut v = Vec3::ZERO;
    v[i] = 1.0;
    v
}

/// Corners of the square handle of the plane whose normal is grid axis `i`,
/// on the side of the pivot that faces the camera (`signs`), `scale` times
/// its size at rest.
fn plane_quad(piv: Vec3, g: Quat, len: f32, signs: Vec3, i: usize, scale: f32) -> [Vec3; 4] {
    let (u, v) = ((i + 1) % 3, (i + 2) % 3);
    let at = |a: f32, b: f32| {
        let mut q = Vec3::ZERO;
        q[u] = (PLANE_OFFSET + a * PLANE_HALF * scale) * len * signs[u];
        q[v] = (PLANE_OFFSET + b * PLANE_HALF * scale) * len * signs[v];
        piv + g * q
    };
    [at(-1.0, -1.0), at(1.0, -1.0), at(1.0, 1.0), at(-1.0, 1.0)]
}

/// The complete arrow envelope, including the maximum hover enlargement
/// and the picking tolerance. Using the hover size keeps the plane anchors
/// still when an arrow grows under the cursor.
fn translate_arrow_bounds(cam: &Cam, f: &Frame, len: f32) -> Option<egui::Rect> {
    let mut bounds = egui::Rect::NOTHING;
    let mut include = |p| {
        bounds.extend_with(cam.project(p)?);
        Some(())
    };
    include(f.pivot)?;
    for i in 0..3 {
        let axis = f.grid.rotation * unit(i);
        let height = len * ARROW_HEAD.0 * SELECTED_ARROW_SCALE;
        let radius = len * ARROW_HEAD.1 * SELECTED_ARROW_SCALE;
        let base = f.pivot + axis * (len - height * 0.5);
        include(f.pivot + axis * len * HOTSPOT_END)?;
        include(f.pivot + axis * (len + height * 0.5))?;
        let u = axis.any_orthonormal_vector() * radius;
        let v = axis.cross(u);
        // A square enclosing the cone's base circle, including all sixteen
        // vertices painted by Painter3d::cone.
        for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            include(base + u * x + v * y)?;
        }
    }
    Some(bounds.expand(10.0 * f.size))
}

fn vr_arrow_length(dist: f32, size: f32) -> f32 {
    (dist * 0.14 * size).clamp(0.20, 4.0)
}

fn vr_ring_radius(dist: f32, size: f32) -> f32 {
    (dist * 0.16 * size).clamp(0.22, 4.5)
}

fn vr_scale_cube_half(dist: f32, size: f32) -> f32 {
    (dist * 0.018 * size).clamp(0.022, 0.28)
}

/// Closest point between ray `(o, d)` (`d` unit) and segment `(a, b)`.
/// Returns `(ray_t, seg_u, distance)` when the hit is in front of the ray (`ray_t > 0.05`).
fn ray_segment_closest(o: Vec3, d: Vec3, a: Vec3, b: Vec3) -> Option<(f32, f32, f32)> {
    let ab = b - a;
    let ab_len2 = ab.length_squared();
    if ab_len2 < 1e-10 {
        let t = (a - o).dot(d);
        return (t > 0.05).then(|| (t, 0.0, (o + d * t).distance(a)));
    }
    let ao = a - o;
    let b_dot = d.dot(ab);
    let denom = ab_len2 - b_dot * b_dot;
    let mut u = if denom.abs() > 1e-8 {
        (ao.dot(d) * b_dot - ao.dot(ab)) / denom
    } else {
        0.0
    };
    u = u.clamp(0.0, 1.0);
    let seg_p = a + ab * u;
    let t = (seg_p - o).dot(d);
    if t <= 0.05 {
        return None;
    }
    Some((t, u, (o + d * t).distance(seg_p)))
}

/// Signed parameter along `(line_p, line_dir)` (`line_dir` unit) closest to ray `(o, d)`.
fn ray_line_closest_t(o: Vec3, d: Vec3, line_p: Vec3, line_dir: Vec3) -> Option<f32> {
    let u = line_dir.try_normalize()?;
    let w = line_p - o;
    let b = d.dot(u);
    let denom = 1.0 - b * b;
    if denom.abs() < 1e-6 {
        return None;
    }
    let t = (w.dot(d) * b - w.dot(u)) / denom;
    t.is_finite().then_some(t)
}

fn push_vr_tri(verts: &mut Vec<aurora_render::VrWorldVert>, a: Vec3, b: Vec3, c: Vec3, color: [f32; 4]) {
    verts.push(aurora_render::VrWorldVert { pos: a.to_array(), color });
    verts.push(aurora_render::VrWorldVert { pos: b.to_array(), color });
    verts.push(aurora_render::VrWorldVert { pos: c.to_array(), color });
}

fn push_vr_line(verts: &mut Vec<aurora_render::VrWorldVert>, eye: Vec3, a: Vec3, b: Vec3, half_w: f32, color: [f32; 4]) {
    let Some(dir) = (b - a).try_normalize() else {
        return;
    };
    let to_eye = (eye - (a + b) * 0.5).normalize_or(Vec3::Z);
    let side = dir.cross(to_eye).try_normalize().unwrap_or_else(|| dir.any_orthonormal_vector()) * half_w;
    push_vr_tri(verts, a - side, a + side, b + side, color);
    push_vr_tri(verts, a - side, b + side, b - side, color);
}

fn push_vr_cone(verts: &mut Vec<aurora_render::VrWorldVert>, base: Vec3, dir: Vec3, r: f32, h: f32, color: [f32; 4]) {
    const SIDES: usize = 12;
    let d = dir.normalize_or(Vec3::X);
    let u = d.any_orthonormal_vector();
    let v = d.cross(u);
    let apex = base + d * h;
    for i in 0..SIDES {
        let a0 = i as f32 / SIDES as f32 * std::f32::consts::TAU;
        let a1 = (i + 1) as f32 / SIDES as f32 * std::f32::consts::TAU;
        let p0 = base + (u * a0.cos() + v * a0.sin()) * r;
        let p1 = base + (u * a1.cos() + v * a1.sin()) * r;
        push_vr_tri(verts, p0, p1, apex, color);
        push_vr_tri(verts, p1, p0, base, color);
    }
}

fn push_vr_cube(verts: &mut Vec<aurora_render::VrWorldVert>, center: Vec3, rot: Quat, half: Vec3, color: [f32; 4]) {
    let c = |x: f32, y: f32, z: f32| center + rot * (half * Vec3::new(x, y, z));
    for axis in 0..3 {
        for s in [-1.0f32, 1.0] {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let corner = |a: f32, b: f32| {
                let mut p = Vec3::ZERO;
                p[axis] = s;
                p[u] = a;
                p[v] = b;
                c(p.x, p.y, p.z)
            };
            let (p0, p1, p2, p3) = (corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0));
            push_vr_tri(verts, p0, p1, p2, color);
            push_vr_tri(verts, p0, p2, p3, color);
        }
    }
}

/// Shared painted/picked plane quads, in interface points. A 3D offset
/// alone cannot prevent a projected overlap with another axis. Push the
/// whole quad outside the arrows' screen envelope, retaining its planar
/// orientation and a gap even around its highlighted outline.
pub(super) fn plane_handles(cam: &Cam, f: &Frame) -> [Option<[Pos2; 4]>; 3] {
    let (cam, f) = f.at_pivot(cam);
    plane_handles_local(&cam, &f)
}

fn plane_handles_local(cam: &Cam, f: &Frame) -> [Option<[Pos2; 4]>; 3] {
    let len = arrow_length(cam, f, f.pivot);
    let (Some(bounds), Some(pivot)) = (translate_arrow_bounds(cam, f, len), cam.project(f.pivot)) else {
        return [None; 3];
    };
    let protected = bounds.expand((PLANE_GAP_PX + 2.0) * f.size);
    let g = f.grid.rotation;
    let signs = (g.inverse() * cam.at).signum();
    let rel = (g.inverse() * cam.direction_to(f.pivot)).abs();
    std::array::from_fn(|i| {
        if rel[i] <= MIN_PLANE_MANIP_DOT {
            return None;
        }
        let [Some(a), Some(b), Some(c), Some(d)] = plane_quad(f.pivot, g, len, signs, i, 1.0).map(|p| cam.project(p)) else {
            return None;
        };
        let mut q = [a, b, c, d];
        let rect = egui::Rect::from_points(&q);
        if rect.intersects(protected) {
            let outward = a.lerp(c, 0.5) - pivot;
            if outward.length_sq() < 1e-6 {
                return None;
            }
            let direction = outward.normalized();
            let exit = |d: f32, low: f32, high: f32, min: f32, max: f32| {
                if d > 1e-6 {
                    (max - low) / d
                } else if d < -1e-6 {
                    (min - high) / d
                } else {
                    f32::INFINITY
                }
            };
            let distance = exit(direction.x, rect.left(), rect.right(), protected.left(), protected.right()).min(exit(
                direction.y,
                rect.top(),
                rect.bottom(),
                protected.top(),
                protected.bottom(),
            ));
            let offset = direction * (distance + f.size);
            q = q.map(|p| p + offset);
        }
        Some(q)
    })
}

/// A displaced screen anchor must not cast its own world ray: on an
/// oblique plane it can sit beyond that plane's horizon. Measure the drag
/// from the pivot's initial projection instead, without moving on press.
fn plane_cursor_offset(camera: &Cam, pivot: Vec3, start_cursor: (f32, f32)) -> (f32, f32) {
    camera
        .project_px(pivot)
        .map(|p| (start_cursor.0 - p.0, start_cursor.1 - p.1))
        .unwrap_or_default()
}

fn paint_plane_handle(painter: &egui::Painter, pal: &crate::theme::Palette, q: [Pos2; 4], i: usize, highlighted: bool, size: f32) {
    let colors = [axis_color(pal, (i + 1) % 3), axis_color(pal, (i + 2) % 3)];
    let mut mesh = egui::Mesh::default();
    for (triangle, color) in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]].into_iter().zip(colors) {
        let start = mesh.vertices.len() as u32;
        for point in triangle {
            mesh.colored_vertex(point, fade(color, if highlighted { 0.85 } else { 0.65 }));
        }
        mesh.add_triangle(start, start + 1, start + 2);
    }
    painter.add(egui::Shape::mesh(mesh));
    for j in 0..4 {
        let color = if highlighted { pal.violet_light } else { colors[j / 2] };
        painter.line_segment(
            [q[j], q[(j + 1) % 4]],
            Stroke::new((if highlighted { 3.5 } else { 2.5 }) * size, color),
        );
    }
    painter.line_segment([q[0], q[2]], Stroke::new(size, fade(pal.navy, 0.65)));
}

/// Is `m` inside the convex screen quad `q` (either winding)?
fn in_quad(m: Pos2, q: [Pos2; 4]) -> bool {
    let side = |a: Pos2, b: Pos2| (b.x - a.x) * (m.y - a.y) - (b.y - a.y) * (m.x - a.x);
    let s: [f32; 4] = std::array::from_fn(|k| side(q[k], q[(k + 1) % 4]));
    s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0)
}

/// One object moved by a drag, as it was when the drag began.
#[derive(Debug, Clone)]
struct Mover {
    idx: usize,
    key: ObjKey,
    root: bool,
    pos: Vec3,
    rot: Quat,
    scale: Vec3,
    region_off: Vec3,
    visual_scale: f32,
    position_scale: f32,
    parent_idx: Option<usize>,
    parent: Option<(Vec3, Quat)>,
    /// Simulator-local starting position for a body attachment move.
    worn_position: Option<Vec3>,
    /// A moved HUD root with a session accessibility offset (its UUID and
    /// that offset): the move saves the visible place, see `HudDrag::update`.
    hud_offset: Option<(uuid::Uuid, Vec3)>,
    /// Children that follow along: kept in place when their root moves alone
    /// ("Edit linked"), or scaled with the linkset.
    children: Vec<Child>,
}

#[derive(Debug, Clone, Copy)]
struct Child {
    idx: usize,
    world_pos: Vec3,
    world_rot: Quat,
    local_pos: Vec3,
    scale: Vec3,
}

#[derive(Debug, Clone)]
pub struct Drag {
    pub part: Part,
    mode: EditMode,
    movers: Vec<Mover>,
    bounds: Bounds,
    pub pivot: Vec3,
    grid: Grid,
    pub start_cursor: (f32, f32),
    /// Stable mouse projection while the camera follows the edited object.
    camera: Cam,
    edge_pan: super::edge_pan::EdgePan,
    edge_pan_blocked: bool,
    started: bool,
    linked: bool,
    /// A shift-drag copy refused for want of copy rights: the first root,
    /// for the build tool's NoCopyPermsNoObject notice (`take_copy_refused`).
    copy_refused: Option<ObjKey>,
    /// The region's prim size limits when the drag began.
    limits: PrimLimits,
    // translate
    axis: Vec3,
    normal: Vec3,
    start_hit_offset: Vec3,
    snap_axis: Vec3,
    snap_offset: f32,
    pub in_snap: bool,
    pub delta: Vec3,
    /// Prims the drag moves: never snap targets.
    moving: HashSet<usize>,
    /// Snap targets and when they were collected (`object_snap`).
    snap_targets: Option<(object_snap::Targets, Instant)>,
    /// Guides of the object snap applied this frame.
    snap_guides: Vec<object_snap::Guide>,
    /// The selection's box for the object snap, from what it shows, where
    /// the drag began (`object_snap::shown_bounds`; `bounds` without a scene).
    snap_box: Option<Bounds>,
    // rotate
    radius: f32,
    down_vec: Vec3,
    edge_on: bool,
    pub rotation: Quat,
    obj_axis: Vec3,
    // scale
    factor: Vec3,
    anchor: Vec3,
    last_send: Option<Instant>,
    changed: bool,
    /// Texture entries to keep in step with the stretch: the "Stretch
    /// Textures" option of the stretch handles (ScaleStretchTextures).
    textures: Vec<TexSave>,
    stretch_textures: bool,
    /// The saved texture entries changed during the drag: they go out on
    /// release (LLManipScale::handleMouseUp, sendTEUpdate).
    te_due: bool,
    /// Ruler info for the scale guide (line start, direction, unit).
    scale_line: Option<(Vec3, Vec3, f32, f32)>,
}

#[derive(Debug, Default)]
pub struct Manip {
    /// Bounds of the reference objects (grid mode "Reference"), set by
    /// the build tool every frame.
    pub grid_ref: Option<Bounds>,
    pub hover: Option<Part>,
    pub drag: Option<Drag>,
    arrow_scale: [f32; 3],
    ring_scale: [f32; 5],
    last: Option<Instant>,
    te_dirty: Vec<usize>,
}

/// What the gizmo is placed on this frame.
#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub(super) bounds: Bounds,
    pub(super) pivot: Vec3,
    /// Low part of the pivot, kept until the camera origin has been removed.
    pivot_offset: Vec3,
    pub(super) grid: Grid,
    prims: usize,
    /// `BuildSettings::gizmo_scale`: factor of every on-screen size.
    pub(super) size: f32,
}

impl Frame {
    /// Build and pick all the vertices of a handle near zero. Adding their
    /// offsets to a pivot at skybox altitude first visibly distorts the cone.
    fn at_pivot(&self, cam: &Cam) -> (Cam, Self) {
        let camera = cam.relative_to(self.pivot.as_dvec3() + self.pivot_offset.as_dvec3());
        let mut frame = *self;
        frame.bounds.center = (frame.bounds.center - self.pivot) - self.pivot_offset;
        frame.grid.origin = (frame.grid.origin - self.pivot) - self.pivot_offset;
        frame.pivot = Vec3::ZERO;
        frame.pivot_offset = Vec3::ZERO;
        (camera, frame)
    }
}

pub(super) fn frame(
    world: &World,
    s: &BuildSettings,
    sel: &[ObjKey],
    linked: bool,
    now: Instant,
    grid_ref: Option<&Bounds>,
) -> Option<Frame> {
    let (bounds, center, prims) = selection_bounds(world, sel, linked, now)?;
    let mut grid = super::grid_of(s, Some(&bounds), grid_ref);
    if grid.world
        && let Some(primary) = sel.first().and_then(|k| world.objects.index_of(k))
    {
        match super::select_type(world, primary) {
            // LLSelectMgr::getGrid caps the HUD world grid to half a screen unit.
            super::SelectType::Hud => grid.scale = grid.scale.min(Vec3::splat(0.5)),
            // ... and gives a worn object the frame of its attachment point
            // for world grid: the arrows follow the limb it is worn on
            super::SelectType::Attachment => {
                if let Some((origin, rotation)) = super::edit_parent(world, super::root_of(world, primary), now) {
                    grid.origin = origin;
                    grid.rotation = rotation;
                }
            }
            super::SelectType::World => {}
        }
    }
    // LLManip::getPivotPoint's actual-root option anchors whole-object selections
    // on the primary linkset's root. Linked editing deliberately follows the primary
    // prim instead, even if another selected prim is a root.
    let pivot = if s.actual_root {
        sel.first()
            .and_then(|k| world.objects.index_of(k))
            .map(|i| if linked { i } else { super::root_of(world, i) })
            .and_then(|r| Scene::object_edit_pivot(world, r, now))
            .unwrap_or(center)
    } else if prims == 1 {
        sel.first()
            .and_then(|k| world.objects.index_of(k))
            .and_then(|i| Scene::object_edit_pivot(world, i, now))
            .unwrap_or(center)
    } else {
        center
    };
    Some(Frame {
        pivot: pivot.as_vec3(),
        pivot_offset: (pivot - pivot.as_vec3().as_dvec3()).as_vec3(),
        bounds,
        grid,
        prims,
        size: s.gizmo_scale(),
    })
}

/// A move of the handles under way, for its hologram
/// (`BuildSettings::move_hologram`).
#[derive(Debug, Clone)]
pub struct MoveGhost {
    /// The prims moved, in a steady order (the hologram's faces are drawn in it).
    pub prims: Vec<usize>,
    /// The selection's box where the move began, and how far it went.
    pub start: Bounds,
    pub delta: Vec3,
}

impl Manip {
    pub fn dragging(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.started)
    }

    /// A drag goes on with an object that crossed into another region: its
    /// updates go to that region under the object's new number, and its
    /// place there is counted from that region's corner (LLSelectMgr::
    /// sendMultipleUpdate and setPositionGlobal read the object's region).
    pub fn follow_rekeyed(&mut self, world: &World, pairs: &[(ObjKey, ObjKey)]) {
        let Some(d) = &mut self.drag else { return };
        for m in &mut d.movers {
            let key = super::rekeyed(m.key, pairs);
            if key != m.key {
                m.key = key;
                if let Some(off) = world.region_offset(key.region) {
                    m.region_off = off;
                }
            }
        }
    }

    /// The move the handles are dragging, once it has started.
    pub fn move_ghost(&self) -> Option<MoveGhost> {
        let d = self.drag.as_ref().filter(|d| d.started && d.mode == EditMode::Move)?;
        let mut prims: Vec<usize> = d.moving.iter().copied().collect();
        prims.sort_unstable();
        Some(MoveGhost {
            prims,
            start: d.bounds,
            delta: d.delta,
        })
    }

    pub fn camera_pan(&mut self, s: &BuildSettings, cam: &Cam, cursor: (f32, f32), dt: f32) -> Vec3 {
        let Some(d) = self.drag.as_mut() else { return Vec3::ZERO };
        let motion = match d.part {
            Part::Arrow(_) => super::edge_pan::Motion::Axis(d.axis),
            Part::Plane(_) => super::edge_pan::Motion::Plane(d.normal),
            _ => return Vec3::ZERO,
        };
        let active = d.started
            && d.mode == EditMode::Move
            && !s.follow_edit_object
            && !d.edge_pan_blocked
            && s.drag_limit().is_none_or(|max| d.delta.length() < max * 0.95);
        let pan = d.edge_pan.update(cam, cursor, d.pivot + d.delta, motion, dt, active);
        // The solver runs with the translated camera in this same frame.
        // Predict its matching object pose when projecting the grab offset.
        d.delta += pan;
        pan
    }

    /// The root a shift-drag copy was refused for (no copy rights), once.
    pub fn take_copy_refused(&mut self) -> Option<ObjKey> {
        self.drag.as_mut().and_then(|d| d.copy_refused.take())
    }

    pub fn cancel(&mut self) {
        self.drag = None;
        self.hover = None;
    }

    fn animate(&mut self, active: Option<Part>) {
        let now = Instant::now();
        let dt = self.last.map(|t| now.duration_since(t).as_secs_f32()).unwrap_or(0.016);
        self.last = Some(now);
        let k = 1.0 - 0.5f32.powf(dt / SCALE_HALF_LIFE);
        for (i, scale) in self.arrow_scale.iter_mut().enumerate() {
            let a = if active == Some(Part::Arrow(i)) {
                SELECTED_ARROW_SCALE
            } else {
                1.0
            };
            *scale += (a - *scale) * k;
            if *scale == 0.0 {
                *scale = 1.0;
            }
        }
        for (i, scale) in self.ring_scale.iter_mut().enumerate() {
            let part = match i {
                0..=2 => Part::Ring(i),
                3 => Part::Roll,
                _ => Part::Free,
            };
            let t = if active == Some(part) { 1.05 } else { 1.0 };
            if *scale == 0.0 {
                *scale = 1.0;
            }
            *scale += (t - *scale) * k;
        }
    }

    // ---- hit testing

    pub(super) fn pick(&self, cam: &Cam, f: &Frame, mode: EditMode, cursor: (f32, f32)) -> Option<Part> {
        let m = Pos2::new(cursor.0 / cam.ppp, cursor.1 / cam.ppp);
        match mode {
            EditMode::Move => pick_translate(cam, f, m),
            EditMode::Rotate => pick_rotate(cam, f, m),
            EditMode::Stretch => pick_scale(cam, f, m),
            EditMode::Face | EditMode::Align => None,
        }
    }

    // ---- per frame

    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        world: &mut World,
        s: &BuildSettings,
        cam: &Cam,
        sel: &[ObjKey],
        linked: bool,
        mode: EditMode,
        cursor: (f32, f32),
        over_ui: bool,
        mods: Mods,
        now: Instant,
        out: &mut Vec<BuildCmd>,
        scene: Option<&Scene>,
    ) {
        if let Some(mut d) = self.drag.take() {
            if !d.movers.iter().all(|m| super::can_transform(world, m.idx, d.linked, d.mode)) {
                self.hover = None;
                return;
            }
            // Following the object must not feed camera motion back into a
            // held cursor, continuously moving/stretching it without input.
            let drag_cam = if s.follow_edit_object && cam.hud.is_none() {
                d.camera
            } else {
                *cam
            };
            drag_update(&mut d, world, scene, s, &drag_cam, cursor, mods, now, out);
            self.animate(Some(d.part));
            self.drag = Some(d);
            return;
        }
        self.hover = if over_ui || !can_transform_selection(world, sel, linked, mode) {
            None
        } else {
            frame(world, s, sel, linked, now, self.grid_ref.as_ref()).and_then(|f| self.pick(cam, &f, mode, cursor))
        };
        let h = self.hover;
        self.animate(h);
    }

    /// Mouse down: start dragging the handle under the cursor.
    #[allow(clippy::too_many_arguments)]
    pub fn try_grab(
        &mut self,
        world: &mut World,
        s: &BuildSettings,
        cam: &Cam,
        sel: &[ObjKey],
        linked: bool,
        mode: EditMode,
        cursor: (f32, f32),
        now: Instant,
    ) -> bool {
        if !can_transform_selection(world, sel, linked, mode) {
            return false;
        }
        let Some(f) = frame(world, s, sel, linked, now, self.grid_ref.as_ref()) else {
            return false;
        };
        let Some(part) = self.pick(cam, &f, mode, cursor) else {
            return false;
        };
        let movers = save_movers(world, sel, linked, mode, now);
        if movers.is_empty() {
            return false;
        }
        let textures = if mode == EditMode::Stretch {
            save_textures(world, &movers)
        } else {
            Vec::new()
        };
        let (o, dir) = cam.ray(cursor.0, cursor.1);
        let mut d = Drag {
            part,
            mode,
            movers,
            bounds: f.bounds,
            pivot: f.pivot,
            grid: f.grid,
            start_cursor: cursor,
            camera: *cam,
            edge_pan: Default::default(),
            edge_pan_blocked: false,
            started: false,
            linked,
            copy_refused: None,
            limits: world.prim_limits(),
            axis: Vec3::X,
            normal: Vec3::Z,
            start_hit_offset: Vec3::ZERO,
            snap_axis: Vec3::Y,
            snap_offset: 0.0,
            in_snap: false,
            delta: Vec3::ZERO,
            moving: super::highlighted_of(world, sel, linked).into_iter().map(|(i, _)| i).collect(),
            snap_targets: None,
            snap_guides: Vec::new(),
            snap_box: None,
            radius: 1.0,
            down_vec: Vec3::X,
            edge_on: false,
            rotation: Quat::IDENTITY,
            obj_axis: Vec3::X,
            factor: Vec3::ONE,
            anchor: f.pivot,
            last_send: None,
            changed: false,
            textures,
            stretch_textures: s.scale_stretch_textures,
            te_due: false,
            scale_line: None,
        };
        let g = f.grid.rotation;
        match part {
            Part::Arrow(i) => {
                d.axis = g * unit(i);
                // the plane containing the axis that faces the camera (getManipNormal)
                d.normal = d.axis.cross(cam.at).cross(d.axis).try_normalize().unwrap_or(cam.at);
                let rel = (g.inverse() * cam.direction_to(f.pivot)).abs();
                d.snap_axis = g * unit(snap_offset_axis(i, rel));
                d.snap_offset = arrow_length(cam, &f, d.movers[0].pos) * 1.5;
            }
            Part::Plane(i) => {
                d.normal = g * unit(i);
            }
            Part::Ring(i) => {
                d.axis = g * unit(i);
                d.radius = ring_radius(cam, &f, f.pivot);
                let cam_dir = cam.direction_to(f.pivot);
                d.edge_on = d.axis.dot(cam_dir).abs() < 85f32.to_radians().cos();
                if let Some(q) = ray_plane(o, dir, f.pivot, d.axis) {
                    d.down_vec = (q - f.pivot).try_normalize().unwrap_or(Vec3::X);
                }
                // object axis nearest the grab point (for absolute snapping)
                let r = d.movers[0].rot;
                let mut best = (f32::MIN, Vec3::X);
                for k in 0..3 {
                    for sgn in [1.0f32, -1.0] {
                        let a = r * unit(k) * sgn;
                        let dd = a.dot(d.down_vec);
                        if dd > best.0 {
                            best = (dd, a);
                        }
                    }
                }
                d.obj_axis = best.1;
            }
            Part::Free => {
                d.radius = ring_radius(cam, &f, f.pivot);
                d.down_vec = sphere_point(o, dir, f.pivot, d.radius, cam);
            }
            Part::Roll => {}
            Part::Corner(_) | Part::Face(_, _) => {}
        }
        // Plane drags start at the pivot, with a screen grab offset. Their
        // displaced two-color anchor need not project onto the world plane.
        if matches!(part, Part::Arrow(_)) {
            match ray_plane(o - f.pivot, dir, Vec3::ZERO, d.normal) {
                Some(h) => d.start_hit_offset = h,
                None => return false,
            }
        }
        if let Part::Corner(c) = part {
            let b = &f.bounds;
            let corner = b.center + b.rotation * (b.half * corner_signs(c));
            let opposite = b.center + b.rotation * (b.half * -corner_signs(c));
            d.anchor = if s.scale_uniform { b.center } else { opposite };
            let _ = corner;
        }
        if let Part::Face(i, pos) = part {
            let b = &f.bounds;
            let sgn = if pos { 1.0 } else { -1.0 };
            d.anchor = if s.scale_uniform {
                b.center
            } else {
                b.center - b.rotation * unit(i) * b.half[i] * sgn
            };
        }
        self.drag = Some(d);
        true
    }

    /// Mouse up: send the final transforms (LLManip*::handleMouseUp).
    pub fn release(&mut self, world: &mut World, s: &BuildSettings, linked: bool, out: &mut Vec<BuildCmd>) {
        let Some(d) = self.drag.take() else {
            return;
        };
        if !d.started || !d.changed || !d.movers.iter().all(|m| super::can_transform(world, m.idx, d.linked, d.mode)) {
            return;
        }
        let _ = s;
        send_updates(world, &d, linked, out);
        if d.te_due {
            self.te_dirty.extend(d.textures.iter().map(|t| t.idx));
        }
    }

    // ---- VR 3D world-space gizmo picking, dragging & stereo mesh generation

    #[allow(clippy::too_many_arguments)]
    pub fn vr_pick_ray(
        &self,
        world: &World,
        s: &BuildSettings,
        sel: &[ObjKey],
        linked: bool,
        mode: EditMode,
        eye: Vec3,
        ray: (Vec3, Vec3),
        now: Instant,
    ) -> Option<(Part, f32)> {
        if !mode.is_manip() || !can_transform_selection(world, sel, linked, mode) {
            return None;
        }
        let dir = ray.1.try_normalize()?;
        let o = ray.0;
        let f = frame(world, s, sel, linked, now, self.grid_ref.as_ref())?;
        if s.select_limit().is_some_and(|max| f.pivot.distance(eye) > max + 64.0) {
            return None;
        }
        let dist_eye = f.pivot.distance(eye).max(0.5);
        let g = f.grid.rotation;
        match mode {
            EditMode::Move => {
                let len = vr_arrow_length(dist_eye, f.size);
                let hit_r = (len * 0.11).max(0.04);
                let mut best: Option<(f32, f32, Part)> = None;
                for i in 0..3 {
                    let a = g * unit(i);
                    let s0 = f.pivot + a * (len * 0.14);
                    let s1 = f.pivot + a * (len * 1.12);
                    if let Some((t, _, d)) = ray_segment_closest(o, dir, s0, s1)
                        && d <= hit_r
                        && best.is_none_or(|(bd, bt, _)| (d, t) < (bd, bt))
                    {
                        best = Some((d, t, Part::Arrow(i)));
                    }
                }
                if let Some((_, t, part)) = best {
                    return Some((part, t));
                }
                let signs = (g.inverse() * (eye - f.pivot)).signum();
                let mut best_plane: Option<(f32, Part)> = None;
                for i in 0..3 {
                    let n = g * unit(i);
                    if let Some(hit) = ray_plane(o, dir, f.pivot, n) {
                        let t = (hit - o).dot(dir);
                        if t <= 0.05 {
                            continue;
                        }
                        let (u, v) = ((i + 1) % 3, (i + 2) % 3);
                        let rel = g.inverse() * (hit - f.pivot);
                        let su = if signs[u] == 0.0 { 1.0 } else { signs[u] };
                        let sv = if signs[v] == 0.0 { 1.0 } else { signs[v] };
                        let lo = len * 0.22;
                        let hi = len * 0.50;
                        let pu = rel[u] * su;
                        let pv = rel[v] * sv;
                        if (lo..=hi).contains(&pu) && (lo..=hi).contains(&pv) && best_plane.is_none_or(|(bt, _)| t < bt) {
                            best_plane = Some((t, Part::Plane(i)));
                        }
                    }
                }
                best_plane.map(|(t, p)| (p, t))
            }
            EditMode::Rotate => {
                let r = vr_ring_radius(dist_eye, f.size);
                let hit_r = (r * 0.11).max(0.045);
                let mut best: Option<(f32, f32, Part)> = None;
                const N: usize = 48;
                for i in 0..3 {
                    let a = g * unit(i);
                    let u = a.any_orthonormal_vector();
                    let v = a.cross(u);
                    for k in 0..N {
                        let t0 = k as f32 / N as f32 * std::f32::consts::TAU;
                        let t1 = (k + 1) as f32 / N as f32 * std::f32::consts::TAU;
                        let q0 = f.pivot + (u * t0.cos() + v * t0.sin()) * r;
                        let q1 = f.pivot + (u * t1.cos() + v * t1.sin()) * r;
                        if let Some((t, _, d)) = ray_segment_closest(o, dir, q0, q1)
                            && d <= hit_r
                            && best.is_none_or(|(bd, bt, _)| (d, t) < (bd, bt))
                        {
                            best = Some((d, t, Part::Ring(i)));
                        }
                    }
                }
                best.map(|(_, t, p)| (p, t))
            }
            EditMode::Stretch => {
                let cube_half = vr_scale_cube_half(dist_eye, f.size);
                let hit_r = (cube_half * 2.2).max(0.055);
                let b = &f.bounds;
                let mut best: Option<(f32, f32, Part)> = None;
                let mut consider = |part: Part| {
                    let p = handle_pos(b, part);
                    let t = (p - o).dot(dir);
                    if t <= 0.05 {
                        return;
                    }
                    let d = (o + dir * t).distance(p);
                    if d <= hit_r && best.is_none_or(|(bd, bt, _)| (d, t) < (bd, bt)) {
                        best = Some((d, t, part));
                    }
                };
                for c in 0..8u8 {
                    consider(Part::Corner(c));
                }
                if f.prims == 1 {
                    for i in 0..3 {
                        consider(Part::Face(i, true));
                        consider(Part::Face(i, false));
                    }
                }
                best.map(|(_, t, p)| (p, t))
            }
            EditMode::Face | EditMode::Align => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn vr_try_grab_ray(
        &mut self,
        world: &mut World,
        s: &BuildSettings,
        cam: &Cam,
        sel: &[ObjKey],
        linked: bool,
        mode: EditMode,
        eye: Vec3,
        ray: (Vec3, Vec3),
        now: Instant,
    ) -> bool {
        let Some(dir) = ray.1.try_normalize() else {
            return false;
        };
        let o = ray.0;
        let Some((part, _)) = self.vr_pick_ray(world, s, sel, linked, mode, eye, (o, dir), now) else {
            return false;
        };
        let Some(f) = frame(world, s, sel, linked, now, self.grid_ref.as_ref()) else {
            return false;
        };
        let movers = save_movers(world, sel, linked, mode, now);
        if movers.is_empty() {
            return false;
        }
        let textures = if mode == EditMode::Stretch {
            save_textures(world, &movers)
        } else {
            Vec::new()
        };
        let dist_eye = f.pivot.distance(eye).max(0.5);
        let mut d = Drag {
            part,
            mode,
            movers,
            bounds: f.bounds,
            pivot: f.pivot,
            grid: f.grid,
            start_cursor: (0.0, 0.0),
            camera: *cam,
            edge_pan: Default::default(),
            edge_pan_blocked: true,
            started: true,
            linked,
            copy_refused: None,
            limits: world.prim_limits(),
            axis: Vec3::X,
            normal: Vec3::Z,
            start_hit_offset: Vec3::ZERO,
            snap_axis: Vec3::Y,
            snap_offset: 0.0,
            in_snap: false,
            delta: Vec3::ZERO,
            moving: super::highlighted_of(world, sel, linked).into_iter().map(|(i, _)| i).collect(),
            snap_targets: None,
            snap_guides: Vec::new(),
            snap_box: None,
            radius: vr_ring_radius(dist_eye, f.size),
            down_vec: Vec3::X,
            edge_on: false,
            rotation: Quat::IDENTITY,
            obj_axis: Vec3::X,
            factor: Vec3::ONE,
            anchor: f.pivot,
            last_send: None,
            changed: false,
            textures,
            stretch_textures: s.scale_stretch_textures,
            te_due: false,
            scale_line: None,
        };
        let g = f.grid.rotation;
        match part {
            Part::Arrow(i) => {
                d.axis = g * unit(i);
                let to_eye = eye - f.pivot;
                d.normal = d
                    .axis
                    .cross(to_eye)
                    .cross(d.axis)
                    .try_normalize()
                    .unwrap_or_else(|| d.axis.any_orthonormal_vector());
                let Some(h) = ray_plane(o - f.pivot, dir, Vec3::ZERO, d.normal) else {
                    return false;
                };
                d.start_hit_offset = h;
            }
            Part::Plane(i) => {
                d.normal = g * unit(i);
                let Some(h) = ray_plane(o - f.pivot, dir, Vec3::ZERO, d.normal) else {
                    return false;
                };
                d.start_hit_offset = h;
            }
            Part::Ring(i) => {
                d.axis = g * unit(i);
                if let Some(q) = ray_plane(o, dir, f.pivot, d.axis) {
                    d.edge_on = false;
                    let v = (q - f.pivot).try_normalize().unwrap_or_else(|| d.axis.any_orthonormal_vector());
                    d.down_vec = (v - d.axis * v.dot(d.axis)).normalize_or(d.axis.any_orthonormal_vector());
                } else {
                    // Edge-on ring: project controller ray onto a view-facing plane through the pivot.
                    d.edge_on = true;
                    let view_n = (eye - f.pivot).try_normalize().unwrap_or(-dir);
                    d.normal = (view_n - d.axis * view_n.dot(d.axis))
                        .try_normalize()
                        .unwrap_or_else(|| d.axis.any_orthonormal_vector());
                    let Some(h) = ray_plane(o - f.pivot, dir, Vec3::ZERO, d.normal) else {
                        return false;
                    };
                    d.start_hit_offset = h;
                }
            }
            Part::Corner(c) => {
                let b = &f.bounds;
                let handle = handle_pos(b, Part::Corner(c));
                let opposite = b.center + b.rotation * (b.half * -corner_signs(c));
                d.anchor = if s.scale_uniform { b.center } else { opposite };
                let offset = handle - d.anchor;
                let sdir = offset.normalize_or(Vec3::X);
                d.start_hit_offset = offset;
                d.snap_offset = ray_line_closest_t(o, dir, d.anchor, sdir).unwrap_or(offset.length()).max(0.01);
            }
            Part::Face(i, pos) => {
                let b = &f.bounds;
                let sgn = if pos { 1.0 } else { -1.0 };
                let handle = handle_pos(b, Part::Face(i, pos));
                d.anchor = if s.scale_uniform {
                    b.center
                } else {
                    b.center - b.rotation * unit(i) * b.half[i] * sgn
                };
                let offset = handle - d.anchor;
                let sdir = offset.normalize_or(b.rotation * unit(i) * sgn);
                d.start_hit_offset = offset;
                d.snap_offset = ray_line_closest_t(o, dir, d.anchor, sdir).unwrap_or(offset.length()).max(0.01);
            }
            Part::Free | Part::Roll => return false,
        }
        self.drag = Some(d);
        self.hover = Some(part);
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub fn vr_update_ray(
        &mut self,
        world: &mut World,
        scene: Option<&Scene>,
        s: &BuildSettings,
        cam: &Cam,
        sel: &[ObjKey],
        linked: bool,
        mode: EditMode,
        eye: Vec3,
        ray: (Vec3, Vec3),
        over_ui: bool,
        now: Instant,
        out: &mut Vec<BuildCmd>,
    ) -> Option<f32> {
        let dir = ray.1.try_normalize()?;
        let o = ray.0;
        if let Some(mut d) = self.drag.take() {
            if !d.movers.iter().all(|m| super::can_transform(world, m.idx, d.linked, d.mode)) {
                self.hover = None;
                return None;
            }
            let mut lock_point = d.pivot + d.delta;
            match d.part {
                Part::Arrow(i) => {
                    if let Some(hit) = ray_plane(o - d.pivot, dir, Vec3::ZERO, d.normal) {
                        let rel = hit - d.start_hit_offset;
                        if s.drag_limit().is_none_or(|max| rel.length() <= max) {
                            let mut mag = rel.dot(d.axis);
                            d.in_snap = false;
                            let prev = d.delta;
                            let axis = d.axis;
                            if let Some(delta) =
                                snap_to_objects(&mut d, world, scene, s, cam, Constraint::Axis(axis), prev, axis * mag, now)
                            {
                                mag = delta.dot(axis);
                            } else if s.snap && d.grid.scale[i] > 1e-4 {
                                let step = d.grid.scale[i];
                                let coord = (d.pivot - d.grid.origin).dot(d.axis) + mag;
                                mag = round_to(coord, step) - (d.pivot - d.grid.origin).dot(d.axis);
                                d.in_snap = true;
                            }
                            d.delta = d.axis * mag;
                            d.changed = true;
                        }
                    }
                    lock_point = d.pivot + d.delta;
                }
                Part::Plane(i) => {
                    if let Some(hit) = ray_plane(o - d.pivot, dir, Vec3::ZERO, d.normal) {
                        let mut rel = hit - d.start_hit_offset;
                        if s.drag_limit().is_none_or(|max| rel.length() <= max) {
                            d.in_snap = false;
                            let prev = d.delta;
                            let normal = d.normal;
                            if let Some(delta) = snap_to_objects(&mut d, world, scene, s, cam, Constraint::Plane(normal), prev, rel, now) {
                                rel = delta;
                            } else if s.snap {
                                let gi = d.grid.rotation.inverse();
                                let mut local = gi * (d.pivot + rel - d.grid.origin);
                                for k in 0..3 {
                                    if k != i && d.grid.scale[k] > 1e-4 {
                                        local[k] = round_to(local[k], d.grid.scale[k]);
                                    }
                                }
                                rel = d.grid.rotation * local + d.grid.origin - d.pivot;
                                d.in_snap = true;
                            }
                            d.delta = rel;
                            d.changed = true;
                        }
                    }
                    lock_point = d.pivot + d.delta;
                }
                Part::Ring(_) => {
                    let a = d.axis;
                    if d.edge_on {
                        if let Some(hit) = ray_plane(o - d.pivot, dir, Vec3::ZERO, d.normal) {
                            let tangent = a.cross(d.normal).normalize_or_zero();
                            if tangent.length_squared() > 0.5 {
                                let along = (hit - d.start_hit_offset).dot(tangent);
                                let mut ang = along / d.radius.max(0.05);
                                let step = s.rotation_step.max(0.01).to_radians();
                                if s.snap {
                                    ang = (ang / step).round() * step;
                                }
                                d.rotation = Quat::from_axis_angle(a, ang);
                                d.changed = true;
                            }
                        }
                    } else if let Some(q) = ray_plane(o, dir, d.pivot, a).or_else(|| ray_plane(o, -dir, d.pivot, a)) {
                        let v = (q - d.pivot - a * (q - d.pivot).dot(a)).normalize_or_zero();
                        if v.length_squared() > 0.5 {
                            let mut ang = d.down_vec.cross(v).dot(a).atan2(d.down_vec.dot(v));
                            let step = s.rotation_step.max(0.01).to_radians();
                            if s.snap {
                                ang = (ang / step).round() * step;
                            }
                            d.rotation = Quat::from_axis_angle(a, ang);
                            d.changed = true;
                        }
                    }
                    lock_point = d.pivot;
                }
                Part::Corner(_) => {
                    let sdir = d.start_hit_offset.normalize_or(Vec3::X);
                    if let Some(t_now) = ray_line_closest_t(o, dir, d.anchor, sdir) {
                        let raw_f = (t_now / d.snap_offset.max(0.01)).clamp(0.01, 100.0);
                        d.in_snap = false;
                        if d.changed || (raw_f - 1.0).abs() > 1e-3 {
                            let mut f = raw_f;
                            if s.snap {
                                let unit = s.grid_resolution.max(0.001) / s.max_subdivision();
                                let b = d.bounds;
                                let k = if b.half.x >= b.half.y && b.half.x >= b.half.z {
                                    0
                                } else if b.half.y >= b.half.z {
                                    1
                                } else {
                                    2
                                };
                                let size = 2.0 * b.half[k] * f;
                                let snapped = round_to(size, unit).max(unit);
                                f = snapped / (2.0 * b.half[k]).max(1e-6);
                                d.in_snap = true;
                            }
                            let (mut lo, mut hi) = (0.0f32, f32::MAX);
                            for m in &d.movers {
                                let mn = m.scale.min_element().max(1e-6);
                                let mx = m.scale.max_element().max(1e-6);
                                lo = lo.max(d.limits.min / mn);
                                hi = hi.min(d.limits.max / mx);
                            }
                            f = f.clamp(lo, hi.max(lo));
                            d.factor = Vec3::splat(f);
                            d.changed = true;
                            lock_point = d.anchor + sdir * (d.snap_offset.max(0.01) * f).max(0.01);
                        } else {
                            d.factor = Vec3::ONE;
                            lock_point = d.anchor + sdir * d.snap_offset.max(0.01);
                        }
                    }
                }
                Part::Face(i, _) => {
                    let sdir = d.start_hit_offset.normalize_or(d.bounds.rotation * unit(i));
                    if let Some(t_now) = ray_line_closest_t(o, dir, d.anchor, sdir) {
                        let size = (2.0 * d.bounds.half[i]).max(1e-6);
                        let raw_f = (t_now / d.snap_offset.max(0.01)).clamp(0.01, 100.0);
                        d.in_snap = false;
                        if d.changed || (raw_f - 1.0).abs() > 1e-3 {
                            let mut new_size = size * raw_f;
                            if s.snap {
                                let unit = s.grid_resolution.max(0.001) / s.max_subdivision();
                                new_size = round_to(new_size, unit).max(unit);
                                d.in_snap = true;
                            }
                            new_size = d.limits.clamp(new_size);
                            let f = new_size / size;
                            let mut fac = Vec3::ONE;
                            fac[i] = f;
                            d.factor = fac;
                            d.changed = true;
                            lock_point = d.anchor + sdir * (d.snap_offset.max(0.01) * f).max(0.01);
                        } else {
                            d.factor = Vec3::ONE;
                            lock_point = d.anchor + sdir * d.snap_offset.max(0.01);
                        }
                    }
                }
                Part::Free | Part::Roll => {}
            }
            if d.changed {
                let targets: Vec<(Vec3, Quat, Vec3)> = d
                    .movers
                    .iter()
                    .map(|m| match d.mode {
                        EditMode::Move | EditMode::Face | EditMode::Align => (m.pos + d.delta, m.rot, m.scale),
                        EditMode::Rotate => (d.pivot + d.rotation * (m.pos - d.pivot), (d.rotation * m.rot).normalize(), m.scale),
                        EditMode::Stretch => scale_target(&d, m),
                    })
                    .collect();
                let targets = if d.mode == EditMode::Move {
                    clamp_world_moves(world, &d.movers, targets)
                } else {
                    targets
                };
                apply(world, &d, &targets);
                if d.mode == EditMode::Stretch && adjust_textures(world, &d.textures, d.stretch_textures) {
                    d.te_due = true;
                }
                if d.mode == EditMode::Stretch
                    && !d.linked
                    && d.last_send
                        .is_none_or(|t| now.duration_since(t).as_secs_f32() >= SCALE_UPDATE_DELAY)
                {
                    d.last_send = Some(now);
                    send_updates(world, &d, d.linked, out);
                }
            }
            let dist = (lock_point - o).dot(dir);
            self.animate(Some(d.part));
            self.drag = Some(d);
            return (dist.is_finite() && dist > 0.05).then_some(dist);
        }

        if over_ui {
            self.hover = None;
            self.animate(None);
            return None;
        }
        let hit = self.vr_pick_ray(world, s, sel, linked, mode, eye, (o, dir), now);
        self.hover = hit.map(|(p, _)| p);
        self.animate(self.hover);
        hit.map(|(_, t)| t)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn vr_build_overlay_verts(
        &self,
        world: &World,
        s: &BuildSettings,
        pal: &crate::theme::Palette,
        sel: &[ObjKey],
        linked: bool,
        mode: EditMode,
        eye: Vec3,
        now: Instant,
    ) -> Vec<aurora_render::VrWorldVert> {
        let drag = self.drag.as_ref().filter(|d| d.started);
        let eff_mode = drag.map_or(mode, |d| d.mode);
        if !eff_mode.is_manip() || !can_transform_selection(world, sel, linked, eff_mode) {
            return Vec::new();
        }
        let Some(mut f) = frame(world, s, sel, linked, now, self.grid_ref.as_ref()) else {
            return Vec::new();
        };
        if s.select_limit().is_some_and(|max| f.pivot.distance(eye) > max + 64.0) {
            return Vec::new();
        }
        if let Some(d) = drag {
            f.grid = d.grid;
        }
        let active = drag.map(|d| d.part);
        let dist_eye = f.pivot.distance(eye).max(0.5);
        let g = f.grid.rotation;
        let piv = f.pivot;
        let mut verts = Vec::with_capacity(1024);

        let to_rgba = |c: egui::Color32, alpha_mul: f32| -> [f32; 4] {
            let [r, gr, b, a] = c.to_srgba_unmultiplied();
            [
                r as f32 / 255.0,
                gr as f32 / 255.0,
                b as f32 / 255.0,
                (a as f32 / 255.0 * alpha_mul).clamp(0.0, 1.0),
            ]
        };

        match eff_mode {
            EditMode::Move => {
                let len = vr_arrow_length(dist_eye, f.size);
                let shaft_r = (len * 0.014).max(0.004);
                let head_h = len * 0.24;
                let head_r = (len * 0.055).max(0.016);
                let signs = (g.inverse() * (eye - piv)).signum();

                for i in 0..3 {
                    if active.is_some() && active != Some(Part::Plane(i)) {
                        continue;
                    }
                    let hl = self.hover == Some(Part::Plane(i)) || active == Some(Part::Plane(i));
                    let (u, v) = ((i + 1) % 3, (i + 2) % 3);
                    let su = if signs[u] == 0.0 { 1.0 } else { signs[u] };
                    let sv = if signs[v] == 0.0 { 1.0 } else { signs[v] };
                    let au = g * unit(u) * su;
                    let av = g * unit(v) * sv;
                    let lo = len * 0.22;
                    let hi = len * 0.50;
                    let q0 = piv + au * lo + av * lo;
                    let q1 = piv + au * hi + av * lo;
                    let q2 = piv + au * hi + av * hi;
                    let q3 = piv + au * lo + av * hi;
                    let c0 = if hl {
                        to_rgba(pal.violet_light, 0.72)
                    } else {
                        to_rgba(axis_color(pal, u), 0.45)
                    };
                    let c1 = if hl {
                        to_rgba(pal.violet_light, 0.72)
                    } else {
                        to_rgba(axis_color(pal, v), 0.45)
                    };
                    push_vr_tri(&mut verts, q0, q1, q2, c0);
                    push_vr_tri(&mut verts, q0, q2, q3, c1);
                }

                for i in 0..3 {
                    let hl = active == Some(Part::Arrow(i)) || self.hover == Some(Part::Arrow(i));
                    if active.is_some() && !hl {
                        continue;
                    }
                    let a = g * unit(i);
                    let sc = self.arrow_scale[i].max(1.0) * if hl { 1.15 } else { 1.0 };
                    let color = if hl {
                        to_rgba(pal.violet_light, 0.98)
                    } else {
                        to_rgba(axis_color(pal, i), 0.95)
                    };
                    let tip_base = piv + a * (len - head_h * 0.4 * sc);
                    push_vr_line(&mut verts, eye, piv, tip_base, shaft_r * sc, color);
                    push_vr_cone(&mut verts, tip_base, a, head_r * sc, head_h * sc, color);
                }
                if active.is_none() {
                    push_vr_cube(
                        &mut verts,
                        piv,
                        g,
                        Vec3::splat((len * 0.045).max(0.012)),
                        to_rgba(pal.violet_light, 0.95),
                    );
                }
            }
            EditMode::Rotate => {
                let r = vr_ring_radius(dist_eye, f.size);
                const N: usize = 48;
                for i in 0..3 {
                    let hl = active == Some(Part::Ring(i)) || self.hover == Some(Part::Ring(i));
                    if active.is_some() && !hl {
                        continue;
                    }
                    let a = g * unit(i);
                    let u = a.any_orthonormal_vector();
                    let v = a.cross(u);
                    let thick = (r * if hl { 0.030 } else { 0.018 }).max(0.005);
                    let color = if hl {
                        to_rgba(pal.violet_light, 0.98)
                    } else {
                        to_rgba(axis_color(pal, i), 0.90)
                    };
                    for k in 0..N {
                        let t0 = k as f32 / N as f32 * std::f32::consts::TAU;
                        let t1 = (k + 1) as f32 / N as f32 * std::f32::consts::TAU;
                        let q0 = piv + (u * t0.cos() + v * t0.sin()) * r;
                        let q1 = piv + (u * t1.cos() + v * t1.sin()) * r;
                        push_vr_line(&mut verts, eye, q0, q1, thick, color);
                    }
                }
            }
            EditMode::Stretch => {
                let b = &f.bounds;
                let corner = |sg: Vec3| b.center + b.rotation * (b.half * sg);
                let edge_r = (dist_eye * 0.004).max(0.003);
                let edge_c = to_rgba(pal.violet_light, 0.72);
                for c in 0..8u8 {
                    for bit in [1u8, 2, 4] {
                        if c & bit == 0 {
                            push_vr_line(
                                &mut verts,
                                eye,
                                corner(corner_signs(c)),
                                corner(corner_signs(c | bit)),
                                edge_r,
                                edge_c,
                            );
                        }
                    }
                }
                let cube_half = vr_scale_cube_half(dist_eye, f.size);
                for c in 0..8u8 {
                    let part = Part::Corner(c);
                    if active.is_some() && active != Some(part) {
                        continue;
                    }
                    let hl = self.hover == Some(part) || active == Some(part);
                    let color = if hl {
                        to_rgba(pal.violet_light, 0.98)
                    } else {
                        to_rgba(GRIDLINE, 0.92)
                    };
                    push_vr_cube(
                        &mut verts,
                        handle_pos(b, part),
                        b.rotation,
                        Vec3::splat(cube_half * if hl { 1.3 } else { 1.0 }),
                        color,
                    );
                }
                if f.prims == 1 {
                    for i in 0..3 {
                        for pos in [true, false] {
                            let part = Part::Face(i, pos);
                            if active.is_some() && active != Some(part) {
                                continue;
                            }
                            let hl = self.hover == Some(part) || active == Some(part);
                            let color = if hl {
                                to_rgba(pal.violet_light, 0.98)
                            } else {
                                to_rgba(axis_color(pal, i), 0.94)
                            };
                            push_vr_cube(
                                &mut verts,
                                handle_pos(b, part),
                                b.rotation,
                                Vec3::splat(cube_half * if hl { 1.3 } else { 1.0 }),
                                color,
                            );
                        }
                    }
                }
            }
            EditMode::Face | EditMode::Align => {}
        }
        verts
    }

    /// Prims whose texture entry the stretch changed and the simulator has
    /// not received yet (LLSelectMgr::adjustTexturesByScale sends them).
    pub fn take_te_dirty(&mut self) -> Vec<usize> {
        let mut v = std::mem::take(&mut self.te_dirty);
        v.sort_unstable();
        v.dedup();
        v
    }

    // ---- drawing

    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, p: &mut Painter3d, world: &World, s: &BuildSettings, sel: &[ObjKey], linked: bool, mode: EditMode, now: Instant) {
        if !mode.is_manip() || !can_transform_selection(world, sel, linked, mode) {
            return;
        }
        let Some(mut f) = frame(world, s, sel, linked, now, self.grid_ref.as_ref()) else {
            return;
        };
        let cam = p.cam;
        // HUD depth bounds place the orthographic eye independently of the
        // avatar. World selection distance must not hide HUD handles (as in
        // LLManipTranslate::render, indra/newview/llmaniptranslate.cpp).
        if cam.hud.is_none() && s.select_limit().is_some_and(|max| f.pivot.distance(cam.eye) > max + 64.0) {
            return;
        }
        let drag = self.drag.as_ref().filter(|d| d.started);
        let mode = drag.map(|d| d.mode).unwrap_or(mode);
        if let Some(d) = drag {
            // the grid stays where it was when the drag began
            f.grid = d.grid;
        }
        match mode {
            EditMode::Move => self.draw_translate(p, s, &f, drag),
            EditMode::Rotate => self.draw_rotate(p, s, &f, drag, world, sel, now),
            EditMode::Stretch | EditMode::Face | EditMode::Align => self.draw_scale(p, s, &f, drag),
        }
        // position / rotation / size readout (LLManip::renderXYZ)
        // what we wear reads relative to its attachment point, body or HUD,
        // as the Object tab does (getPositionEdit / getRotationEdit)
        let primary = sel.first().and_then(|k| world.objects.index_of(k));
        let worn = primary.and_then(|i| super::worn_edit_values(world, i));
        let values = match mode {
            EditMode::Move => match worn {
                // LLManipTranslate::renderText: an attachment shows the
                // first object's getPositionEdit, not the pivot
                Some((position, _)) => position.to_array(),
                None => {
                    let off = sel.first().and_then(|k| world.region_offset(k.region)).unwrap_or(Vec3::ZERO);
                    (f.pivot - off).to_array()
                }
            },
            EditMode::Rotate => {
                let r = match worn {
                    Some((_, rotation)) => Some(rotation),
                    None => primary.and_then(|i| Scene::object_transform(world, i, now, 0)).map(|(_, r, _)| r),
                };
                // LLManipRotate::render: getRotationEdit, then
                // LLQuaternion::getEulerAngles (#4890)
                super::geom::euler_degrees_readout(r.unwrap_or(Quat::IDENTITY))
            }
            EditMode::Stretch | EditMode::Face | EditMode::Align => (f.bounds.half * 2.0).to_array(),
        };
        // at rest too, not only during a drag: LLManipTranslate::render,
        // LLManipRotate::render and LLManipScale::render call renderXYZ
        // whenever the handles are drawn (#4716)
        readout(p, values);
    }

    /// LLManipTranslate::render draws guidelines with depth testing before
    /// its overlay handles. World guides belong in the world-label GPU pass.
    pub(super) fn draw_world_guides(&self, p: &Painter3d, world: &World, s: &BuildSettings, sel: &[ObjKey], linked: bool, mode: EditMode) {
        let mode = self.drag.as_ref().filter(|d| d.started).map_or(mode, |d| d.mode);
        if mode != EditMode::Move || !can_transform_selection(world, sel, linked, mode) {
            return;
        }
        let Some(mut f) = frame(world, s, sel, linked, Instant::now(), self.grid_ref.as_ref()) else {
            return;
        };
        if s.select_limit().is_some_and(|max| f.pivot.distance(p.cam.eye) > max + 64.0) {
            return;
        }
        if let Some(d) = self.drag.as_ref().filter(|d| d.started) {
            f.grid = d.grid;
        }
        let (cam, _) = f.at_pivot(p.cam);
        let local = Painter3d::new(p.painter.clone(), &cam, p.pal);
        for i in 0..3 {
            let axis = f.grid.rotation * unit(i) * 256.0;
            aurora_render::world_line_at(p.painter.ctx(), f.pivot - axis, f.pivot + axis);
            local.line(-axis, axis, fade(axis_color(&p.pal, i), 0.33), 1.5);
        }
        aurora_render::world_label_at(p.painter.ctx(), None);
    }

    /// Aurora look of LLManipTranslate::renderTranslationHandles: pale axes
    /// with one positive arrow per axis and two-color plane handles outside
    /// their envelope. Hover keeps both axis colors and accents the outline.
    fn draw_translate(&self, p: &mut Painter3d, s: &BuildSettings, f: &Frame, drag: Option<&Drag>) {
        let cam = p.cam;
        let pal = p.pal;
        let piv = f.pivot;
        let g = f.grid.rotation;
        let k = f.size;
        // guidelines through the pivot (LLManip::renderGuidelines)
        if cam.hud.is_some() {
            for i in 0..3 {
                let a = g * unit(i);
                p.line(piv - a * 256.0, piv + a * 256.0, fade(axis_color(&pal, i), 0.33), 1.5);
            }
        }
        let active = drag.map(|d| d.part);
        // snap ruler / plane grid while dragging
        if let Some(d) = drag {
            match d.part {
                Part::Arrow(i) if s.snap => self.draw_ruler(p, s, f, d, i),
                Part::Plane(i) => draw_plane_grid(p, s, f, d, i),
                _ => {}
            }
            draw_object_snap(p, &d.snap_guides);
        }
        // Plane anchors use the same screen geometry for painting and picking.
        p.flush();
        let (cam, f) = f.at_pivot(cam);
        let mut local = Painter3d::new(p.painter.clone(), &cam, pal);
        let p = &mut local;
        let piv = f.pivot;
        let len = arrow_length(&cam, &f, piv);
        for (i, q) in plane_handles_local(&cam, &f).into_iter().enumerate() {
            if !(active.is_none() || active == Some(Part::Plane(i))) {
                continue;
            }
            let Some(q) = q else { continue };
            let hl = self.hover == Some(Part::Plane(i)) || active == Some(Part::Plane(i));
            paint_plane_handle(&p.painter, &pal, q, i, hl, k);
        }
        // Only positive ends have handles; guidelines show the full axes.
        let mut arrows: [(f32, usize); 3] = std::array::from_fn(|i| (cam.depth(piv + g * unit(i) * len), i));
        arrows.sort_by(|a, b| b.0.total_cmp(&a.0));
        let (head_h, head_r) = (len * ARROW_HEAD.0, len * ARROW_HEAD.1);
        for (_, i) in arrows {
            let selected = active == Some(Part::Arrow(i)) || self.hover == Some(Part::Arrow(i));
            if active.is_some() && !selected {
                continue;
            }
            let (shaft, head, width) = if selected {
                (pal.violet_light, pal.violet_light, STROKE_PX.1 * k)
            } else {
                (fade(GRIDLINE, 0.85), axis_color(&pal, i), STROKE_PX.0 * k)
            };
            let a = g * unit(i);
            let sc = self.arrow_scale[i].max(1.0);
            let base = piv + a * (len - head_h * 0.5 * sc);
            p.line_cased(piv, base, shaft, width);
            p.cone(base, a, head_r * sc, head_h * sc, head);
            p.flush();
        }
        if active.is_none()
            && let Some(c) = cam.project(piv)
        {
            p.painter
                .circle(c, 5.5 * k, pal.violet_light, Stroke::new(2.0 * k, fade(pal.navy, 0.5)));
        }
    }

    /// Snap ruler along the dragged arrow (LLManipTranslate::renderSnapGuides).
    fn draw_ruler(&self, p: &mut Painter3d, s: &BuildSettings, f: &Frame, d: &Drag, i: usize) {
        let cam = p.cam;
        let axis = d.axis;
        let center = f.pivot;
        let opacity = s.grid_opacity;
        let max_sub = s.max_subdivision();
        let min_scale = d.grid.scale[i];
        let smallest = min_scale / max_sub;
        let range = if cam.hud.is_some() { 1.0 } else { (center - cam.eye).length() };
        let guide = SNAP_GUIDE_SCREEN_SIZE * cam.height * range / cam.pixel_meter_ratio();
        let dist_axis = (center - d.grid.origin).dot(axis);
        let off_unit = dist_axis.rem_euclid(smallest);
        let n = ((0.5 * guide / smallest).floor() as i32).clamp(1, 400);
        let (so, sa) = (d.snap_offset, d.snap_axis);
        let white = GRIDLINE;
        for side in [1.0f32, -1.0] {
            let base = center + sa * so * side;
            let ext = guide * 0.5 + off_unit;
            let (a, b) = (base + axis * ext, base - axis * ext);
            p.line_gradient(base, a, fade(white, opacity), fade(white, opacity * 0.2), 1.0);
            p.line_gradient(base, b, fade(white, opacity), fade(white, opacity * 0.2), 1.0);
        }
        let sub_div_offset = ((dist_axis - off_unit).rem_euclid(min_scale * 32.0) / smallest).round() as i32;
        let screen_axis = egui::vec2(axis.dot(cam.left).abs(), axis.dot(cam.up).abs()).normalized();
        let label_px = (screen_axis.x * LABEL_SPACING.0 + screen_axis.y * LABEL_SPACING.1)
            .round()
            .max(10.0);
        let up_side = if sa.dot(cam.up) > 0.0 { 1.0 } else { -1.0 };
        for k in -n..=n {
            let along = smallest * k as f32 - off_unit;
            let tick_pos = center + axis * along;
            let mut tick_scale = 1.0;
            let mut level = max_sub;
            while level >= 1.0 / 32.0 {
                if ((k + sub_div_offset) as f32).rem_euclid(level) == 0.0 {
                    break;
                }
                tick_scale *= 0.7;
                level /= 2.0;
            }
            for side in [1.0f32, -1.0] {
                let t0 = tick_pos + sa * so * side;
                p.guide_line(t0, t0 + sa * so * tick_scale * side, white, opacity);
            }
            // labels where they do not crowd (getSubdivisionLevel with the label spacing)
            let lvl = subdivision_level(cam, tick_pos, axis, min_scale, label_px, max_sub);
            if ((k + sub_div_offset) as f32).rem_euclid(max_sub / lvl) == 0.0 {
                let alpha = opacity * (1.0 - 0.5 * (k.abs() as f32 / n as f32));
                let snapped = d.in_snap && k - (off_unit / smallest).round() as i32 == 0;
                let label = fade(white, alpha * if snapped { 1.0 } else { 0.8 });
                let text_at = tick_pos + sa * so * up_side * (1.0 + tick_scale);
                let local = d.grid.rotation.inverse() * (tick_pos - d.grid.origin);
                let mut value = 0.5 * local[i] / min_scale;
                if d.grid.world {
                    value *= 2.0 * d.grid.scale[i];
                    p.tick_value(text_at, value, "m", label);
                } else {
                    p.tick_value(text_at, value, "x", label);
                }
            }
        }
        if d.in_snap {
            let (a, b) = (center - sa * so, center + sa * so);
            p.guide_line(a, b, white, opacity);
            // LLManipTranslate's mConeSize: a quarter of the arrow, display
            // scale and manipulator size included.
            let cone = arrow_length(cam, f, center) / 4.0 * SNAP_ARROW_SCALE;
            p.tri(a - sa * cone, a + axis * cone, a - axis * cone, cam.at, fade(white, opacity));
            p.tri(b + sa * cone, b + axis * cone, b - axis * cone, cam.at, fade(white, opacity));
            p.flush();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_rotate(
        &self,
        p: &mut Painter3d,
        s: &BuildSettings,
        f: &Frame,
        drag: Option<&Drag>,
        world: &World,
        sel: &[ObjKey],
        now: Instant,
    ) {
        let cam = p.cam;
        let c = drag.map(|d| d.pivot).unwrap_or(f.pivot);
        if cam.depth(c) <= 0.05 {
            return;
        }
        let pal = p.pal;
        let r = ring_radius(cam, f, c);
        let w = 8.0 * r / RING_PX;
        let stroke = (STROKE_PX.0 * f.size, STROKE_PX.1 * f.size);
        let g = f.grid.rotation;
        let active = drag.map(|d| d.part);
        let to_cam = -cam.direction_to(c);
        let _ = (world, sel, now);
        if active.is_none() {
            // free-rotate sphere and roll ring (screen circles)
            if let (Some(sc), Some(edge)) = (cam.project(c), cam.project(c + cam.up * r)) {
                let rp = sc.distance(edge);
                let free = self.hover == Some(Part::Free);
                // a neutral grey whatever the theme (#5214), Firestorm's 0.7
                // (LLManipRotate::render). An Aurora difference: Firestorm's
                // sphere is a constant 0.3 alpha; here it is fainter at rest
                // and takes 0.3 under the cursor, which shows the pick.
                p.painter.circle_filled(sc, rp, manip_grey(0.7, if free { 0.3 } else { 0.15 }));
                // on the circle the roll is picked on, clear of the three rings
                let wpx = (w / r * rp).max(2.0);
                let (col, width, k) = if self.hover == Some(Part::Roll) {
                    (manip_grey(0.8, 0.8), stroke.1, self.ring_scale[3])
                } else {
                    (manip_grey(0.7, 0.6), stroke.0, 1.0)
                };
                p.painter
                    .circle_stroke(sc, (rp + wpx) * k, Stroke::new(width + 2.0, fade(pal.navy, 0.3)));
                p.painter.circle_stroke(sc, (rp + wpx) * k, Stroke::new(width, col));
            }
        }
        // casings first, then the rings: a ring never cuts the color of another
        for casing in [true, false] {
            for i in 0..3 {
                let part = Part::Ring(i);
                if active.is_some() && active != Some(part) {
                    continue;
                }
                let hl = self.hover == Some(part) || active == Some(part);
                let a = g * unit(i);
                let (u, v) = (a.any_orthonormal_vector(), a.cross(a.any_orthonormal_vector()));
                let rr = r * if hl { self.ring_scale[i] } else { 1.0 };
                const N: usize = 100;
                let pt = |k: usize| {
                    let t = k as f32 / N as f32 * std::f32::consts::TAU;
                    c + (u * t.cos() + v * t.sin()) * rr
                };
                // a ring keeps its axis color when hovered or dragged, as in
                // Firestorm: brighter, wider and larger (#5214)
                let color = if hl { axis_color(&pal, i) } else { fade(axis_color(&pal, i), 0.8) };
                let width = if hl { stroke.1 + 0.5 } else { stroke.0 };
                let back = if active.is_some() { 0.3 } else { 0.35 };
                for k in 0..N {
                    let (q0, q1) = (pt(k), pt(k + 1));
                    let facing = ((q0 + q1) * 0.5 - c).dot(to_cam) >= -0.05 * rr;
                    if casing {
                        if facing {
                            p.line(q0, q1, fade(pal.navy, 0.3), width + 2.0);
                        }
                    } else {
                        p.line(q0, q1, fade(color, if facing { 1.0 } else { back }), width);
                    }
                }
            }
        }
        // snap guides of a constrained drag (LLManipRotate::renderSnapGuides)
        if let Some(d) = drag
            && let (Part::Ring(_), true) = (d.part, s.snap)
        {
            let a = d.axis;
            let (ax1, ax2) = snap_axes(a, d.grid.rotation);
            let opacity = s.grid_opacity;
            let white = GRIDLINE;
            const N: usize = 96;
            for k in 0..N {
                let t0 = k as f32 / N as f32 * std::f32::consts::TAU;
                let t1 = (k + 1) as f32 / N as f32 * std::f32::consts::TAU;
                let q0 = c + (ax2 * t0.cos() + ax1 * t0.sin()) * 2.0 * r;
                let q1 = c + (ax2 * t1.cos() + ax1 * t1.sin()) * 2.0 * r;
                p.guide_line(q0, q1, white, opacity);
            }
            for k in 0..64 {
                let t = (k as f32 * SNAP_ANGLE).to_radians();
                let dir = ax2 * t.cos() + ax1 * t.sin();
                let len = if k % 16 == 0 {
                    2.8
                } else if k % 8 == 0 {
                    2.4
                } else if k % 4 == 0 {
                    2.2
                } else if k % 2 == 0 {
                    2.1
                } else {
                    2.05
                };
                p.guide_line(c + dir * 2.0 * r, c + dir * len * r, white, opacity);
                if k % 16 == 0 {
                    p.text(c + dir * (len + 0.1) * r, direction_name(dir), 12.0, fade(white, opacity));
                }
            }
            if d.in_snap {
                let o = (d.rotation * d.obj_axis - a * (d.rotation * d.obj_axis).dot(a)).normalize_or_zero();
                let tip = c + o * 2.0 * r;
                p.guide_line(c, tip, white, 1.0);
                let side = a.cross(o) * 0.1 * r;
                p.tri(tip + o * 0.1 * r, tip + side, tip - side, a, white);
                p.flush();
            }
        }
    }

    /// Aurora look of LLManipScale::render: the box in the accent of the
    /// theme, flat square handles (pale corners, faces in the color of their
    /// axis), the accent under the cursor.
    fn draw_scale(&self, p: &mut Painter3d, s: &BuildSettings, f: &Frame, drag: Option<&Drag>) {
        let cam = p.cam;
        let pal = p.pal;
        let b = &f.bounds;
        let active = drag.map(|d| d.part);
        if active.is_none() {
            // translucent box faces, then its edges
            let corner = |sg: Vec3| b.center + b.rotation * (b.half * sg);
            for i in 0..3 {
                for sgn in [-1.0f32, 1.0] {
                    let (j, k) = ((i + 1) % 3, (i + 2) % 3);
                    let mk = |a: f32, bb: f32| {
                        let mut v = Vec3::ZERO;
                        v[i] = sgn;
                        v[j] = a;
                        v[k] = bb;
                        corner(v)
                    };
                    let q = [mk(-1.0, -1.0), mk(1.0, -1.0), mk(1.0, 1.0), mk(-1.0, 1.0)];
                    p.tri_plain(q[0], q[1], q[2], fade(GRIDLINE, 0.06));
                    p.tri_plain(q[0], q[2], q[3], fade(GRIDLINE, 0.06));
                }
            }
            p.flush();
            for c in 0..8u8 {
                for bit in [1u8, 2, 4] {
                    if c & bit == 0 {
                        let (from, to) = (corner(corner_signs(c)), corner(corner_signs(c | bit)));
                        p.line(from, to, fade(pal.violet_light, 0.7), 2.0);
                    }
                }
            }
        }
        if let Some(d) = drag {
            // guideline from the fixed point through the handle
            let handle = handle_pos(&d.bounds, d.part);
            let dir = (handle - d.anchor).normalize_or_zero();
            p.line(d.anchor - dir * 256.0, d.anchor + dir * 256.0, fade(GRIDLINE, 0.5), 1.0);
            if s.snap
                && let Some((start, line_dir, unit_m, value_scale)) = d.scale_line
            {
                draw_scale_ruler(p, s, start, line_dir, unit_m, value_scale, d.in_snap);
            }
        }
        let mut handles: Vec<(f32, Part, Vec3)> = Vec::new();
        for c in 0..8u8 {
            handles.push((0.0, Part::Corner(c), handle_pos(b, Part::Corner(c))));
        }
        if f.prims == 1 {
            for i in 0..3 {
                for pos in [true, false] {
                    handles.push((0.0, Part::Face(i, pos), handle_pos(b, Part::Face(i, pos))));
                }
            }
        }
        for h in handles.iter_mut() {
            h.0 = cam.depth(h.2);
        }
        handles.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, part, pos) in handles {
            if active.is_some() && active != Some(part) {
                continue;
            }
            let hl = self.hover == Some(part) || active == Some(part);
            let (fill, outline) = match part {
                Part::Corner(_) | Part::Face(..) if hl => (pal.violet_light, Stroke::new(2.5 * f.size, GRIDLINE)),
                Part::Corner(_) => (fade(GRIDLINE, 0.9), Stroke::new(2.0 * f.size, fade(pal.navy, 0.5))),
                Part::Face(i, _) => (axis_color(&pal, i), Stroke::new(2.0 * f.size, fade(pal.navy, 0.5))),
                _ => continue,
            };
            // Slightly larger than LL's 10 px boxes; resting corners fit the pick radius.
            let size = SCALE_BOX_PX * f.size * if hl { 1.2 } else { 1.0 };
            p.square(pos, size, fill, outline);
        }
    }
}

/// LLManipTranslate::renderSnapGuides: the perpendicular grid axis the snap
/// rulers stand on (the one the camera looks along the least).
fn snap_offset_axis(arrow: usize, at_abs: Vec3) -> usize {
    let (x, y, z) = (at_abs.x, at_abs.y, at_abs.z);
    if x > y && x > z {
        match arrow {
            1 => 2,
            2 => 1,
            _ if y > z => 2,
            _ => 1,
        }
    } else if y > z {
        match arrow {
            0 => 2,
            2 => 0,
            _ if x > z => 2,
            _ => 0,
        }
    } else {
        match arrow {
            0 => 1,
            1 => 0,
            _ if x > y => 1,
            _ => 0,
        }
    }
}

/// Arrow length (m) at `at`: Aurora's 80 pt times the display scale and
/// the manipulator size, using LLManipTranslate's screen-size rule.
pub(super) fn arrow_length(cam: &Cam, f: &Frame, at: Vec3) -> f32 {
    cam.meters_for_points(at, ARROW_PX * f.size)
}

/// Rotation sphere radius (m) at `c`: LLManipRotate's 100 px times the
/// display scale and the manipulator size.
pub(super) fn ring_radius(cam: &Cam, f: &Frame, c: Vec3) -> f32 {
    let px = RING_PX * f.size * cam.ppp;
    if cam.hud.is_some() {
        return cam.meters_for_pixels(c, px);
    }
    cam.depth(c).max(0.01) * (px / cam.height * cam.fov_y).tan()
}

/// Point of the sphere under the mouse (or of its silhouette), as a unit
/// vector from the center.
fn sphere_point(o: Vec3, d: Vec3, c: Vec3, r: f32, cam: &Cam) -> Vec3 {
    let oc = o - c;
    let b = oc.dot(d);
    let disc = b * b - (oc.length_squared() - r * r);
    if disc >= 0.0 {
        let t = -b - disc.sqrt();
        return (o + d * t - c).normalize_or_zero();
    }
    // outside: the closest point on the camera-facing plane, on the silhouette
    let n = -cam.direction_to(c);
    match ray_plane(o, d, c, n) {
        Some(q) => (q - c).normalize_or_zero(),
        None => n,
    }
}

/// LLManipRotate::dragConstrained: the reference axes of the snap circle
/// (the grid axis after the ring axis' dominant component, projected).
fn snap_axes(a: Vec3, grid: Quat) -> (Vec3, Vec3) {
    let local = (grid.inverse() * a).abs();
    let next = if local.x >= local.y && local.x >= local.z {
        1
    } else if local.y >= local.z {
        2
    } else {
        0
    };
    let mut ax1 = grid * unit(next);
    ax1 = (ax1 - a * ax1.dot(a)).try_normalize().unwrap_or(a.any_orthonormal_vector());
    let ax2 = a.cross(ax1);
    (ax1, ax2)
}

fn direction_name(d: Vec3) -> &'static str {
    let a = d.abs();
    if a.z >= a.x && a.z >= a.y {
        if d.z > 0.0 {
            aurora_i18n::tr!("build-manip-top")
        } else {
            aurora_i18n::tr!("build-manip-bottom")
        }
    } else if a.x >= a.y {
        if d.x > 0.0 {
            aurora_i18n::tr!("build-manip-east")
        } else {
            aurora_i18n::tr!("build-manip-west")
        }
    } else if d.y > 0.0 {
        aurora_i18n::tr!("build-manip-north")
    } else {
        aurora_i18n::tr!("build-manip-south")
    }
}

fn corner_signs(c: u8) -> Vec3 {
    Vec3::new(
        if c & 1 != 0 { 1.0 } else { -1.0 },
        if c & 2 != 0 { 1.0 } else { -1.0 },
        if c & 4 != 0 { 1.0 } else { -1.0 },
    )
}

fn handle_pos(b: &Bounds, part: Part) -> Vec3 {
    match part {
        Part::Corner(c) => b.center + b.rotation * (b.half * corner_signs(c)),
        Part::Face(i, pos) => b.center + b.rotation * (unit(i) * b.half[i] * if pos { 1.0 } else { -1.0 }),
        _ => b.center,
    }
}

// ---- hit tests

fn pick_translate(cam: &Cam, f: &Frame, m: Pos2) -> Option<Part> {
    let (cam, f) = f.at_pivot(cam);
    let piv = f.pivot;
    let g = f.grid.rotation;
    let len = arrow_length(&cam, &f, piv);
    // Prefer the axis when a plane projects over its shaft or head. The
    // larger move arrows must remain safe to grab from an oblique view.
    // (depth of the end, part, start, end)
    let mut segs: [(f32, Part, Vec3, Vec3); 3] = std::array::from_fn(|i| {
        let a = g * unit(i);
        let (s0, s1) = (piv + a * len * HOTSPOT_START, piv + a * len * HOTSPOT_END);
        (cam.depth(s1), Part::Arrow(i), s0, s1)
    });
    segs.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, part, s0, s1) in segs {
        let (Some(a), Some(b)) = (cam.project(s0), cam.project(s1)) else {
            continue;
        };
        let (dist, t) = seg_distance(m, a, b);
        if dist < 10.0 * f.size && t > 0.0 && t < 1.0 {
            return Some(part);
        }
    }
    for (i, q) in plane_handles_local(&cam, &f).into_iter().enumerate() {
        if let Some(q) = q
            && in_quad(m, q)
        {
            return Some(Part::Plane(i));
        }
    }
    None
}

fn pick_rotate(cam: &Cam, f: &Frame, m: Pos2) -> Option<Part> {
    let c = f.pivot;
    if cam.depth(c) <= 0.05 {
        return None;
    }
    let r = ring_radius(cam, f, c);
    let w = 8.0 * r / RING_PX;
    let g = f.grid.rotation;
    let to_cam = -cam.direction_to(c);
    let mut best: Option<(f32, Part)> = None;
    for i in 0..3 {
        let a = g * unit(i);
        let (u, v) = (a.any_orthonormal_vector(), a.cross(a.any_orthonormal_vector()));
        const N: usize = 64;
        for k in 0..N {
            let t0 = k as f32 / N as f32 * std::f32::consts::TAU;
            let t1 = (k + 1) as f32 / N as f32 * std::f32::consts::TAU;
            let (q0, q1) = (c + (u * t0.cos() + v * t0.sin()) * r, c + (u * t1.cos() + v * t1.sin()) * r);
            if ((q0 + q1) * 0.5 - c).dot(to_cam) < -0.05 * r {
                continue; // back half of the ring
            }
            let (Some(a2), Some(b2)) = (cam.project(q0), cam.project(q1)) else {
                continue;
            };
            let (dist, _) = seg_distance(m, a2, b2);
            if dist < 8.0 * f.size && best.is_none_or(|(d, _)| dist < d) {
                best = Some((dist, Part::Ring(i)));
            }
        }
    }
    if let Some((_, part)) = best {
        return Some(part);
    }
    let (sc, edge) = (cam.project(c)?, cam.project(c + cam.up * r)?);
    let rp = sc.distance(edge);
    let wpx = (w / r * rp).max(2.0);
    let d = m.distance(sc);
    if (d - (rp + wpx)).abs() < 2.0 * wpx.max(5.0) {
        Some(Part::Roll)
    } else if d < rp {
        Some(Part::Free)
    } else {
        None
    }
}

fn pick_scale(cam: &Cam, f: &Frame, m: Pos2) -> Option<Part> {
    let b = &f.bounds;
    let mut best: Option<(f32, f32, u8, Part)> = None;
    let mut consider = |kind: u8, part: Part| {
        let pos = handle_pos(b, part);
        let Some(s) = cam.project(pos) else { return };
        let distance = s.distance(m);
        if distance < SCALE_PICK_PX * f.size {
            let depth = cam.depth(pos);
            // Thin prims have overlapping pick radii: choose the handle
            // nearest the cursor, so a face center can still be grabbed.
            if best.is_none_or(|(r, d, k, _)| (distance, depth, kind) < (r, d, k)) {
                best = Some((distance, depth, kind, part));
            }
        }
    };
    for c in 0..8u8 {
        consider(0, Part::Corner(c));
    }
    if f.prims == 1 {
        for i in 0..3 {
            consider(1, Part::Face(i, true));
            consider(1, Part::Face(i, false));
        }
    }
    best.map(|(_, _, _, p)| p)
}

// ---- dragging

pub(super) fn can_transform_selection(world: &World, sel: &[ObjKey], linked: bool, mode: EditMode) -> bool {
    !sel.is_empty()
        && sel.iter().all(|key| {
            world
                .objects
                .index_of(key)
                .is_some_and(|idx| super::can_transform(world, idx, linked, mode))
        })
}

fn save_movers(world: &World, sel: &[ObjKey], linked: bool, mode: EditMode, now: Instant) -> Vec<Mover> {
    let prims: Vec<usize> = sel.iter().filter_map(|k| world.objects.index_of(k)).collect();
    let selected: std::collections::HashSet<usize> = prims.iter().copied().collect();
    let mut out = Vec::new();
    for idx in prims {
        let (Some(o), Some((pos, rot, _))) = (world.objects.get(idx), Scene::object_transform(world, idx, now, 0)) else {
            continue;
        };
        if !super::can_transform(world, idx, linked, mode) {
            continue;
        }
        let Some(region_off) = world.region_offset(o.key.region) else {
            continue;
        };
        let parent_idx = world
            .objects
            .parent_of(o)
            .filter(|&p| world.objects.get(p).is_some_and(|o| !o.is_avatar()));
        let parent = super::edit_parent(world, idx, now);
        let root = super::root_of(world, idx) == idx;
        let mut children = Vec::new();
        if root {
            for c in super::family(world, idx).into_iter().skip(1) {
                if linked && selected.contains(&c) {
                    continue;
                }
                if let (Some(co), Some((cp, cr, _))) = (world.objects.get(c), Scene::object_transform(world, c, now, 0)) {
                    children.push(Child {
                        idx: c,
                        world_pos: cp,
                        world_rot: cr,
                        local_pos: co.position,
                        scale: co.scale,
                    });
                }
            }
        }
        out.push(Mover {
            idx,
            key: o.key,
            root,
            pos,
            rot,
            scale: o.scale,
            region_off,
            visual_scale: world.hud_scale(idx),
            position_scale: world.hud_position_scale(idx),
            parent_idx,
            parent,
            worn_position: (mode == EditMode::Move && super::select_type(world, idx) == super::SelectType::Attachment).then(|| {
                if root {
                    crate::scene::draw_limits::attachment_offset(o.position)
                } else {
                    o.position
                }
            }),
            hud_offset: (mode == EditMode::Move && world.hud_root(idx) == Some(idx))
                .then(|| (o.full_id, world.hud_scales.offset(o.full_id)))
                .filter(|(_, offset)| *offset != Vec3::ZERO),
            children,
        });
    }
    out
}

/// The texture scales of a prim before a stretch, with the prim's size.
#[derive(Debug, Clone)]
struct TexSave {
    idx: usize,
    scale: Vec3,
    faces: Vec<(f32, f32)>,
    /// Per face with a glTF material: its override's texture scales and
    /// offsets (mGLTFScales, mGLTFOffsets), the defaults without override.
    gltf: Vec<Option<GltfSave>>,
}

#[derive(Debug, Clone, Copy)]
struct GltfSave {
    scale: [[f32; 2]; 4],
    offset: [[f32; 2]; 4],
}

/// Every prim a stretch can resize (the movers and the linkset they carry
/// along) with its faces' texture scales (LLSelectNode::saveTextureScaleRatios).
fn save_textures(world: &World, movers: &[Mover]) -> Vec<TexSave> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for idx in movers
        .iter()
        .flat_map(|m| std::iter::once(m.idx).chain(m.children.iter().map(|c| c.idx)))
    {
        if !seen.insert(idx) {
            continue;
        }
        let Some(o) = world.objects.get(idx) else { continue };
        let Some(te) = o.te.as_deref() else { continue };
        let gltf = (0..te.faces.len())
            .map(|face| {
                super::BuildTool::gltf_asset(world, idx, face as u8)?;
                let over = super::BuildTool::gltf_override(world, idx, face as u8);
                Some(GltfSave {
                    scale: over.transforms.map(|t| t.scale),
                    offset: over.transforms.map(|t| t.offset),
                })
            })
            .collect();
        out.push(TexSave {
            idx,
            scale: o.scale,
            faces: te.faces.iter().map(|f| (f.scale_s, f.scale_t)).collect(),
            gltf,
        });
    }
    out
}

/// Port of LLSelectMgr::adjustTexturesByScale (indra/newview/llselectmgr.cpp,
/// originally LGPL 2.1): with "Stretch Textures" off the repeats of a default
/// mapped face follow the new size so the texture keeps its size; with it on
/// only planar faces are corrected, the others stretch with the prim.
/// Returns whether a texture entry changed.
fn adjust_textures(world: &mut World, saved: &[TexSave], stretch: bool) -> bool {
    let mut changed = false;
    for save in saved {
        let Some(o) = world.objects.get_mut(save.idx) else { continue };
        let scale = o.scale;
        let key = o.key;
        let Some(te) = o.te.as_deref() else { continue };
        let mut te = te.clone();
        let mut touched = false;
        let mut overrides: Vec<(u8, aurora_assets::material::PbrOverride)> = Vec::new();
        let mut gltf_changed = false;
        for (face, tf) in te.faces.iter_mut().enumerate() {
            let Some(&(s0, t0)) = save.faces.get(face) else { continue };
            let planar = tf.planar();
            if planar != stretch {
                continue;
            }
            let (sa, ta) = super::ui::texture::te_st_axes(face as u8);
            let (s, t) = if planar {
                (s0 * save.scale[sa] / scale[sa], t0 * save.scale[ta] / scale[ta])
            } else {
                (s0 / save.scale[sa] * scale[sa], t0 / save.scale[ta] * scale[ta])
            };
            if s.is_finite() && t.is_finite() && (tf.scale_s != s || tf.scale_t != t) {
                tf.scale_s = s;
                tf.scale_t = t;
                touched = true;
            }
            if let Some(Some(g)) = save.gltf.get(face) {
                let mut over = super::BuildTool::gltf_override(world, save.idx, face as u8);
                for (i, t) in over.transforms.iter_mut().enumerate() {
                    t.scale = [
                        gltf_scale(planar, g.scale[i][0], save.scale[sa], scale[sa]),
                        gltf_scale(planar, g.scale[i][1], save.scale[ta], scale[ta]),
                    ];
                    t.offset = [
                        gltf_offset(g.offset[i][0], g.scale[i][0], t.scale[0]),
                        gltf_offset(g.offset[i][1], g.scale[i][1], t.scale[1]),
                    ];
                }
                overrides.push((face as u8, over));
            }
        }
        if !overrides.is_empty() {
            let mut list: Vec<(u8, aurora_assets::material::PbrOverride)> =
                world.gltf_overrides.get(&key).map(|v| v.to_vec()).unwrap_or_default();
            for (face, over) in overrides {
                match list.iter_mut().find(|(f, _)| *f == face) {
                    Some(slot) if slot.1 == over => {}
                    Some(slot) => {
                        slot.1 = over;
                        gltf_changed = true;
                    }
                    None => {
                        list.push((face, over));
                        gltf_changed = true;
                    }
                }
            }
            world.gltf_overrides.insert(key, std::sync::Arc::from(list));
        }
        let Some(o) = world.objects.get_mut(save.idx) else { continue };
        if gltf_changed {
            o.material_dirty = true;
            o.render.needs_records = true;
            changed = true;
        }
        if touched {
            o.te = Some(std::sync::Arc::new(te));
            o.material_dirty = true;
            o.render.needs_records = true;
            changed = true;
        }
    }
    changed
}

/// New repeat of a glTF texture slot: the ratio captured at the start of the
/// drag (`saved * old size` planar, `saved / old size` otherwise) follows the
/// new size like a diffuse repeat.
fn gltf_scale(planar: bool, saved: f32, old: f32, new: f32) -> f32 {
    if planar { saved * old / new } else { saved / old * new }
}

/// Offset that keeps the texture centred when its repeat changes, wrapped to
/// 0..1 (LLSelectMgr::adjustTexturesByScale).
fn gltf_offset(saved_offset: f32, saved_scale: f32, scale: f32) -> f32 {
    let o = (saved_offset + (saved_scale - scale)) / 2.0 % 1.0;
    if o < 0.0 { o + 1.0 } else { o }
}

/// Write new world transforms to the objects (local echo). `targets` maps
/// mover index -> (world pos, world rot, scale, uniform factor for children).
fn apply(world: &mut World, d: &Drag, targets: &[(Vec3, Quat, Vec3)]) {
    let new_world: HashMap<usize, (Vec3, Quat)> = d.movers.iter().zip(targets).map(|(m, t)| (m.idx, (t.0, t.1))).collect();
    for (m, &(wp, wr, sc)) in d.movers.iter().zip(targets) {
        let mut parent = m.parent_idx.and_then(|p| new_world.get(&p).copied()).or(m.parent);
        if let Some((id, offset)) = m.hud_offset {
            world.hud_scales.set_offset(id, Vec3::ZERO);
            parent = parent.map(|(pp, pr)| (pp - offset, pr));
        }
        let (lp, lr) = match (m.worn_position, parent) {
            (Some(start), Some((_, pr))) => {
                let parent_moves = m.parent_idx.is_some_and(|idx| new_world.contains_key(&idx));
                let delta = if parent_moves { Vec3::ZERO } else { pr.inverse() * d.delta };
                (start + delta, (pr.inverse() * wr).normalize())
            }
            (_, Some((pp, pr))) => (pr.inverse() * (wp - pp) / m.position_scale, (pr.inverse() * wr).normalize()),
            _ => (wp - m.region_off, wr.normalize()),
        };
        if let Some(o) = world.objects.get_mut(m.idx) {
            o.position = lp;
            o.rotation = lr;
            o.scale = sc;
            o.velocity = Vec3::ZERO;
            o.acceleration = Vec3::ZERO;
            o.angular_velocity = Vec3::ZERO;
            o.render.needs_records = true;
        }
        if !m.root {
            continue;
        }
        if d.linked {
            // root moved alone: its other prims stay where they are
            for c in &m.children {
                if let Some(o) = world.objects.get_mut(c.idx) {
                    o.position = wr.inverse() * (c.world_pos - wp) / m.visual_scale;
                    o.rotation = (wr.inverse() * c.world_rot).normalize();
                    o.render.needs_records = true;
                }
            }
        } else if (sc - m.scale).length_squared() > 1e-10 {
            // whole linkset stretched (uniformly, corners only)
            let f = sc / m.scale.max(Vec3::splat(1e-6));
            for c in &m.children {
                if let Some(o) = world.objects.get_mut(c.idx) {
                    o.position = c.local_pos * f;
                    o.scale = d.limits.clamp3(c.scale * f);
                    o.render.needs_records = true;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn drag_update(
    d: &mut Drag,
    world: &mut World,
    scene: Option<&Scene>,
    s: &BuildSettings,
    cam: &Cam,
    cursor: (f32, f32),
    mods: Mods,
    now: Instant,
    out: &mut Vec<BuildCmd>,
) {
    if !d.started {
        let moved = (cursor.0 - d.start_cursor.0).abs() + (cursor.1 - d.start_cursor.1).abs();
        if moved < DRAG_SLOP_PX {
            return;
        }
        d.started = true;
        // Shift-drag leaves a copy behind (LLManipTranslate::handleHover, selectDuplicate)
        if d.mode == EditMode::Move && mods.shift && !mods.ctrl && cam.hud.is_none() {
            if d.linked {
                // Firestorm refuses to copy individual parts, once a drag
                // (mWarningNoDragCopy): UISndInvalidOp
                log::info!("build: shift-drag copy refused in Edit linked");
                world.ui_sounds.push(crate::ui_sound::UiSound::InvalidOp);
            } else if d
                .movers
                .iter()
                .any(|m| super::select_type(world, m.idx) != super::SelectType::World)
            {
                // LLSelectMgr::selectDuplicate: no copy of an attachment,
                // UISndInvalidOp
                log::info!("build: shift-drag copy refused: not an object in the world");
                world.ui_sounds.push(crate::ui_sound::UiSound::InvalidOp);
            } else {
                let group_id = world.group_for_rez(s.rez_under_land_group);
                let duplicates = |copyable_only: bool| -> Vec<BuildCmd> {
                    let mut by_region: HashMap<RegionHandle, Vec<u32>> = HashMap::new();
                    for m in d.movers.iter().filter(|m| !copyable_only || super::copyable_object(world, m.idx)) {
                        by_region.entry(m.key.region).or_default().push(m.key.local_id);
                    }
                    by_region
                        .into_iter()
                        .map(|(handle, local_ids)| BuildCmd::Duplicate {
                            handle,
                            local_ids,
                            offset: Vec3::ZERO,
                            flags: 0,
                            group_id,
                        })
                        .collect()
                };
                let copies = duplicates(true);
                log::info!(
                    "build: shift-drag copy of {} of {} objects",
                    copies
                        .iter()
                        .map(|c| match c {
                            BuildCmd::Duplicate { local_ids, .. } => local_ids.len(),
                            _ => 0,
                        })
                        .sum::<usize>(),
                    d.movers.len(),
                );
                // Firestorm and Alchemy's selectDuplicate: under
                // rlvCanDeleteOrReturn the whole selection is refused
                // before anything is sent (the send boundary's rule),
                // UISndInvalidOp. The move itself goes on, as in the
                // reference viewers.
                if !duplicates(false).iter().all(|c| world.rlva_allows_build(c)) {
                    world.ui_sounds.push(crate::ui_sound::UiSound::InvalidOp);
                } else if copies.is_empty() {
                    // !canDuplicate (no selected root we may copy): the
                    // NoCopyPermsNoObject notice names the first root, and
                    // the move goes on (#5499: the copy was dropped silently)
                    d.copy_refused = d.movers.first().map(|m| m.key);
                } else {
                    for c in copies {
                        if let BuildCmd::Duplicate { handle, local_ids, .. } = &c {
                            world.objects.expect_local_duplicates(*handle, local_ids, Vec3::ZERO, false, None);
                        }
                        out.push(c);
                    }
                }
            }
        }
    }
    // Test the real mouse movement for slop before constraining the ray.
    let plane_offset = if matches!(d.part, Part::Plane(_)) {
        plane_cursor_offset(&d.camera, d.pivot, d.start_cursor)
    } else {
        (0.0, 0.0)
    };
    let cursor = if d.mode == EditMode::Move && !s.follow_edit_object && cam.hud.is_none() {
        // The grab offset in pixels changes when an oblique axis approaches
        // the camera. Bound the pivot rather than just the mouse ray.
        let offset = if matches!(d.part, Part::Plane(_)) {
            plane_offset
        } else {
            let local = cam.relative_to(d.pivot.as_dvec3());
            local
                .project_px(d.start_hit_offset + d.delta)
                .zip(local.project_px(d.delta))
                .map(|(grab, pivot)| (grab.0 - pivot.0, grab.1 - pivot.1))
                .unwrap_or_default()
        };
        super::edge_pan::drag_cursor(cam, cursor, d.start_cursor, offset)
    } else {
        cursor
    };
    let (o, dir) = cam.ray(cursor.0 - plane_offset.0, cursor.1 - plane_offset.1);
    // Stop the edge camera if the translation solver rejects this ray.
    d.edge_pan_blocked = true;
    match d.part {
        Part::Arrow(i) => {
            let Some(hit) = ray_plane(o - d.pivot, dir, Vec3::ZERO, d.normal) else {
                return;
            };
            let rel = hit - d.start_hit_offset;
            if s.drag_limit().is_some_and(|max| rel.length() > max) {
                return;
            }
            d.edge_pan_blocked = false;
            let mut mag = rel.dot(d.axis);
            d.in_snap = false;
            let prev = d.delta;
            if let Some(delta) = snap_to_objects(d, world, scene, s, cam, Constraint::Axis(d.axis), prev, d.axis * mag, now) {
                mag = delta.dot(d.axis);
            } else if s.snap {
                let plane_n = d.snap_axis.cross(d.axis);
                if let Some(p) = ray_plane(o, dir, d.pivot, plane_n) {
                    let off = (p - d.pivot).dot(d.snap_axis).abs();
                    if off > d.snap_offset {
                        d.in_snap = true;
                        let sub = subdivision_level(cam, d.pivot, d.axis, d.grid.scale[i], 3.0, s.max_subdivision());
                        let unit = d.grid.scale[i] / sub;
                        let dd = round_to((p - d.grid.origin).dot(d.axis), unit);
                        mag = dd - (d.pivot - d.grid.origin).dot(d.axis);
                    }
                }
            }
            d.delta = d.axis * mag;
        }
        Part::Plane(i) => {
            let Some(hit) = ray_plane(o - d.pivot, dir, Vec3::ZERO, d.normal) else {
                return;
            };
            let mut rel = hit - d.start_hit_offset;
            if s.drag_limit().is_some_and(|max| rel.length() > max) {
                return;
            }
            d.edge_pan_blocked = false;
            d.in_snap = false;
            let prev = d.delta;
            if let Some(delta) = snap_to_objects(d, world, scene, s, cam, Constraint::Plane(d.normal), prev, rel, now) {
                rel = delta;
            } else if s.snap {
                let gi = d.grid.rotation.inverse();
                let mut local = gi * (d.pivot + rel - d.grid.origin);
                for k in 0..3 {
                    if k == i {
                        continue;
                    }
                    let a = d.grid.rotation * unit(k);
                    let sub = subdivision_level(cam, d.pivot, a, d.grid.scale[k], 3.0, s.max_subdivision());
                    local[k] = round_to(local[k], d.grid.scale[k] / sub);
                }
                rel = d.grid.rotation * local + d.grid.origin - d.pivot;
                d.in_snap = true;
            }
            d.delta = rel;
        }
        Part::Ring(_) => {
            let a = d.axis;
            let r = d.radius;
            let angle = if d.edge_on {
                // edge-on ring: drag across it (LLManipRotate, mCamEdgeOn)
                let up = a.cross(cam.at).normalize_or_zero();
                let (Some(p0), Some(p1)) = (cam.project(d.pivot), cam.project(d.pivot + up * r)) else {
                    return;
                };
                let screen_up = (p1 - p0).normalized();
                let px = (cursor.0 - d.start_cursor.0, cursor.1 - d.start_cursor.1);
                let along = (px.0 * screen_up.x + px.1 * screen_up.y) / cam.ppp;
                let r_px = p0.distance(p1).max(1.0);
                d.in_snap = false;
                let mut ang = along / (2.0 * r_px) * -std::f32::consts::FRAC_PI_2 * 2.0;
                let step = s.rotation_step.max(0.01).to_radians();
                ang -= ang % step;
                ang
            } else {
                let Some(q) = ray_plane(o, dir, d.pivot, a).or_else(|| ray_plane(o, -dir, d.pivot, a)) else {
                    return;
                };
                let v = q - d.pivot;
                if s.snap && v.length() > 2.0 * r {
                    d.in_snap = true;
                    let (ax1, ax2) = snap_axes(a, d.grid.rotation);
                    let mouse_ang = v.dot(ax1).atan2(v.dot(ax2)).to_degrees();
                    let snapped = (mouse_ang / SNAP_ANGLE).round() * SNAP_ANGLE;
                    let oa = (d.obj_axis - a * d.obj_axis.dot(a)).normalize_or_zero();
                    let obj_ang = oa.dot(ax1).atan2(oa.dot(ax2)).to_degrees();
                    (obj_ang - snapped).to_radians()
                } else {
                    d.in_snap = false;
                    let v = (v - a * v.dot(a)).normalize_or_zero();
                    let d0 = d.down_vec;
                    let mut ang = d0.cross(v).dot(a).atan2(d0.dot(v));
                    let step = s.rotation_step.max(0.01).to_radians();
                    ang -= ang % step;
                    ang
                }
            };
            d.rotation = Quat::from_axis_angle(a, angle);
        }
        Part::Free => {
            let cur = sphere_point(o, dir, d.pivot, d.radius, cam);
            d.rotation = Quat::from_rotation_arc(d.down_vec, cur);
        }
        Part::Roll => {
            let Some(c) = cam.project(d.pivot) else { return };
            let c = (c.x * cam.ppp, c.y * cam.ppp);
            let v0 = (d.start_cursor.0 - c.0, d.start_cursor.1 - c.1);
            let v1 = (cursor.0 - c.0, cursor.1 - c.1);
            let ang = (v0.0 * v1.1 - v0.1 * v1.0).atan2(v0.0 * v1.0 + v0.1 * v1.1);
            let mut ang = ang;
            let step = s.rotation_step.max(0.01).to_radians();
            ang -= ang % step;
            d.rotation = Quat::from_axis_angle(cam.at, ang);
        }
        Part::Corner(c) => scale_corner(d, s, cam, o, dir, cursor, c),
        Part::Face(i, pos) => scale_face(d, s, cam, o, dir, cursor, i, pos),
    }
    // new transforms
    let targets: Vec<(Vec3, Quat, Vec3)> = d
        .movers
        .iter()
        .map(|m| match d.mode {
            EditMode::Move | EditMode::Face | EditMode::Align => (m.pos + d.delta, m.rot, m.scale),
            EditMode::Rotate => (d.pivot + d.rotation * (m.pos - d.pivot), (d.rotation * m.rot).normalize(), m.scale),
            EditMode::Stretch => scale_target(d, m),
        })
        .collect();
    let targets = if d.mode == EditMode::Move && cam.hud.is_none() {
        clamp_world_moves(world, &d.movers, targets)
    } else {
        targets
    };
    apply(world, d, &targets);
    if d.mode == EditMode::Stretch && adjust_textures(world, &d.textures, d.stretch_textures) {
        d.te_due = true;
    }
    d.changed = true;
    // stretching streams updates (LLManipScale::sendUpdates, 10 per second)
    if d.mode == EditMode::Stretch
        && !d.linked
        && d.last_send
            .is_none_or(|t| now.duration_since(t).as_secs_f32() >= SCALE_UPDATE_DELAY)
    {
        d.last_send = Some(now);
        send_updates(world, d, d.linked, out);
        // the textures follow locally (adjustTexturesByScale(false) in
        // handleHover); the simulator gets them once, on release
    }
}

/// The bounds of a world move, from LLManipTranslate::handleHover
/// (indra/newview/llmaniptranslate.cpp, originally LGPL 2.1): an object's
/// centre goes no deeper than half its diagonal under the ground
/// (LLWorld::getMinAllowedZ), no higher than `World::max_object_height`, and a root is
/// kept in the regions we see (LLWorld::clipToVisibleRegions), so a drag past
/// the last region stops at its edge instead of sending the object off-world
/// (#4877). The clip starts from where the object is drawn now, as the Legacy
/// Viewer's does, so it slides along the edge. The ground is read under the
/// new place, where the Legacy Viewer reads it under the current one: the
/// same bound one frame sooner. Attachments are left alone.
fn clamp_world_moves(world: &World, movers: &[Mover], mut targets: Vec<(Vec3, Quat, Vec3)>) -> Vec<(Vec3, Quat, Vec3)> {
    for (m, target) in movers.iter().zip(targets.iter_mut()) {
        if super::select_type(world, m.idx) != super::SelectType::World {
            continue;
        }
        let mut to = target.0;
        if let Some(ground) = world.ground_height(to) {
            to.z = to.z.max(ground - 0.5 * m.scale.length());
        }
        to.z = to.z.min(world.max_object_height());
        if m.root && m.parent.is_none() {
            let from = world.objects.get(m.idx).map_or(m.pos, |o| m.region_off + o.position);
            to = world.clip_to_visible_regions(from, to);
        }
        target.0 = to;
    }
    targets
}

/// Snap to objects (`SnapMode::Objects`, an Aurora addition): where the
/// selection goes for the move `want` within `c`, from `prev`, last frame's.
/// It snaps against a nearby prim (its box, or its visible surface) within
/// `object_snap::SNAP_PX`, and stops at the first face it would enter. None when it does neither, in
/// another snap mode or in the HUD: the move is the Legacy Viewer's.
#[allow(clippy::too_many_arguments)]
fn snap_to_objects(
    d: &mut Drag,
    world: &World,
    scene: Option<&Scene>,
    s: &BuildSettings,
    cam: &Cam,
    c: Constraint,
    prev: Vec3,
    want: Vec3,
    now: Instant,
) -> Option<Vec3> {
    d.snap_guides.clear();
    if s.snap_mode() != super::SnapMode::Objects || cam.hud.is_some() {
        return None;
    }
    // what the selection shows, taken once; the world has it moved by `prev`
    let base = *d.snap_box.get_or_insert_with(|| {
        scene
            .and_then(|scene| object_snap::shown_bounds(world, scene, &d.moving, &d.bounds, now))
            .map_or(d.bounds, |b| object_snap::moved(&b, -prev))
    });
    let sel = object_snap::moved(&base, want);
    // collected again as the selection travels, and now and then for the
    // prims rezzed meanwhile (a Shift-drag's copy)
    let stale = d.snap_targets.as_ref().is_none_or(|(t, at)| {
        t.around.distance(sel.center) > object_snap::RADIUS * 0.5 || now.duration_since(*at) > Duration::from_millis(500)
    });
    if stale {
        // (the prims that have not moved keep what was read of them)
        let previous = d.snap_targets.take().map(|(t, _)| t);
        d.snap_targets = Some((object_snap::collect(world, scene, &d.moving, &sel, now, previous), now));
    }
    let targets = &d.snap_targets.as_ref()?.0;
    let px = |from: Vec3, by: Vec3| {
        cam.project(from)
            .zip(cam.project(from + by))
            .map_or(f32::INFINITY, |(a, b)| a.distance(b))
    };
    let snap = object_snap::find(&sel, &targets.boxes, &targets.surfaces, c, &px);
    let goal = want + snap.as_ref().map_or(Vec3::ZERO, |snap| snap.offset);
    let (allowed, blocked) = object_snap::stop(&object_snap::moved(&base, prev), goal - prev, &targets.boxes, &targets.surfaces, c);
    if snap.is_none() && blocked.is_none() {
        return None;
    }
    let delta = prev + allowed;
    let at = object_snap::moved(&base, delta);
    d.snap_guides = match (blocked, snap) {
        (Some(hit), _) => object_snap::guides(
            &at,
            &targets.boxes,
            &object_snap::Snap {
                offset: Vec3::ZERO,
                hits: vec![hit],
            },
        ),
        (None, Some(snap)) => object_snap::guides(&at, &targets.boxes, &snap),
        (None, None) => Vec::new(),
    };
    Some(delta)
}

/// Guides of the object snap: the target's face and the selection's
/// matching face (or corner), joined by a line, in the accent; solid for a
/// contact, amber for centres.
fn draw_object_snap(p: &mut Painter3d, guides: &[object_snap::Guide]) {
    let pal = p.pal;
    for g in guides {
        let (color, opacity) = match g.kind {
            object_snap::Kind::Center => (pal.amber, 0.9),
            _ if g.contact => (pal.violet_light, 1.0),
            _ => (pal.violet_light, 0.7),
        };
        let outline = |p: &Painter3d, pts: &[Vec3], width: f32| {
            for k in 0..pts.len() {
                p.line_cased(pts[k], pts[(k + 1) % pts.len()], fade(color, opacity), width);
            }
        };
        if g.target_face.len() > 1 {
            outline(p, &g.target_face, 2.0);
        }
        if g.sel_face.len() > 1 {
            outline(p, &g.sel_face, 1.5);
        } else if let Some(corner) = g.sel_face.first() {
            p.square(*corner, 7.0, fade(color, opacity), Stroke::new(1.0, fade(pal.navy, 0.5)));
        }
        p.guide_line(g.link.0, g.link.1, color, opacity);
        for end in [g.link.0, g.link.1] {
            p.square(end, 5.0, fade(color, opacity), Stroke::new(1.0, fade(pal.navy, 0.5)));
        }
    }
}

/// Fixed-point stretch of one mover.
fn scale_target(d: &Drag, m: &Mover) -> (Vec3, Quat, Vec3) {
    match d.part {
        Part::Corner(_) => {
            let f = d.factor.x;
            (d.anchor + (m.pos - d.anchor) * f, m.rot, d.limits.clamp3(m.scale * f))
        }
        Part::Face(i, _) => {
            // one prim: its axis nearest to the box axis
            let box_axis = d.bounds.rotation * unit(i);
            let local = m.rot.inverse() * box_axis;
            let k = if local.x.abs() >= local.y.abs() && local.x.abs() >= local.z.abs() {
                0
            } else if local.y.abs() >= local.z.abs() {
                1
            } else {
                2
            };
            let mut sc = m.scale;
            sc[k] = d.limits.clamp(m.scale[k] * d.factor[i]);
            let grown = (sc[k] - m.scale[k]) * m.visual_scale;
            let pos = if (d.anchor - d.bounds.center).length_squared() < 1e-10 {
                m.pos
            } else {
                // the anchored face stays: the center moves half the growth
                let toward = (d.bounds.center - d.anchor).normalize_or_zero();
                m.pos + toward * grown * 0.5
            };
            (pos, m.rot, sc)
        }
        _ => (m.pos, m.rot, m.scale),
    }
}

/// Is the mouse far enough from the stretch line to snap (5% of the screen width)?
fn scale_snap_regime(cam: &Cam, cursor: (f32, f32), a: Vec3, b: Vec3) -> bool {
    let (Some(pa), Some(pb)) = (cam.project(a), cam.project(b)) else {
        return false;
    };
    let m = Pos2::new(cursor.0 / cam.ppp, cursor.1 / cam.ppp);
    let dir = (pb - pa).normalized();
    let rel = m - pa;
    let perp = (rel - dir * rel.dot(dir)).length();
    perp > SNAP_GUIDE_SCREEN_OFFSET * cam.width / cam.ppp
}

#[allow(clippy::too_many_arguments)]
fn scale_corner(d: &mut Drag, s: &BuildSettings, cam: &Cam, o: Vec3, dir: Vec3, cursor: (f32, f32), c: u8) {
    let b = d.bounds;
    let corner = b.center + b.rotation * (b.half * corner_signs(c));
    let Some(t) = nearest_on_line(o, dir, b.center, corner) else {
        return;
    };
    let mut f = if s.scale_uniform { t } else { 0.5 + 0.5 * t };
    let diag = (corner - d.anchor).length().max(1e-6);
    d.in_snap = false;
    let unit = s.grid_resolution.max(0.001) / s.max_subdivision();
    if s.snap && scale_snap_regime(cam, cursor, d.anchor, corner) {
        d.in_snap = true;
        // the largest box side lands on the grid
        let k = if b.half.x >= b.half.y && b.half.x >= b.half.z {
            0
        } else if b.half.y >= b.half.z {
            1
        } else {
            2
        };
        let size = 2.0 * b.half[k] * f;
        let snapped = round_to(size, unit).max(unit);
        f = snapped / (2.0 * b.half[k]).max(1e-6);
    }
    // every prim stays within the size limits
    let (mut lo, mut hi) = (0.0f32, f32::MAX);
    for m in &d.movers {
        let mn = m.scale.min_element().max(1e-6);
        let mx = m.scale.max_element().max(1e-6);
        lo = lo.max(d.limits.min / mn);
        hi = hi.min(d.limits.max / mx);
    }
    f = f.clamp(lo, hi.max(lo));
    d.factor = Vec3::splat(f);
    let k = if b.half.x >= b.half.y && b.half.x >= b.half.z {
        0
    } else if b.half.y >= b.half.z {
        1
    } else {
        2
    };
    d.scale_line = Some((d.anchor, (corner - d.anchor) / diag, unit, 2.0 * b.half[k] / diag));
}

#[allow(clippy::too_many_arguments)]
fn scale_face(d: &mut Drag, s: &BuildSettings, cam: &Cam, o: Vec3, dir: Vec3, cursor: (f32, f32), i: usize, pos: bool) {
    let b = d.bounds;
    let sgn = if pos { 1.0 } else { -1.0 };
    let face = b.center + b.rotation * unit(i) * b.half[i] * sgn;
    let Some(t) = nearest_on_line(o, dir, b.center, face) else { return };
    let size = 2.0 * b.half[i];
    // distance the face moved
    let mut delta = (t - 1.0) * b.half[i];
    if s.scale_uniform {
        delta *= 2.0;
    }
    let mut new_size = size + delta;
    d.in_snap = false;
    let unit = s.grid_resolution.max(0.001) / s.max_subdivision();
    if s.snap && scale_snap_regime(cam, cursor, d.anchor, face) {
        d.in_snap = true;
        new_size = round_to(new_size, unit).max(unit);
    }
    new_size = d.limits.clamp(new_size);
    let mut f = Vec3::ONE;
    f[i] = new_size / size.max(1e-6);
    d.factor = f;
    let axis = (face - d.anchor).normalize_or_zero();
    let value_scale = if s.scale_uniform { 2.0 } else { 1.0 };
    d.scale_line = Some((d.anchor, axis, unit / value_scale, value_scale));
}

/// MultipleObjectUpdate for the movers (LLSelectMgr::sendMultipleUpdate):
/// whole linksets (UPD_LINKED_SETS) unless "Edit linked", roots first.
fn send_updates(world: &World, d: &Drag, linked: bool, out: &mut Vec<BuildCmd>) {
    let (pos, rot, scale, uniform) = match d.mode {
        EditMode::Move | EditMode::Face | EditMode::Align => (true, false, false, false),
        EditMode::Rotate => (true, true, false, false),
        EditMode::Stretch => (true, false, true, matches!(d.part, Part::Corner(_))),
    };
    let mut by_region: HashMap<RegionHandle, Vec<TransformUpdate>> = HashMap::new();
    let mut ordered: Vec<&Mover> = d.movers.iter().collect();
    ordered.sort_by_key(|m| !m.root);
    for m in ordered {
        let Some(o) = world.objects.get(m.idx) else { continue };
        by_region.entry(m.key.region).or_default().push(TransformUpdate {
            local_id: m.key.local_id,
            position: pos.then_some(o.position),
            rotation: rot.then_some(o.rotation),
            scale: scale.then_some(o.scale),
            linked: !linked && m.root,
            uniform,
        });
    }
    for (handle, updates) in by_region {
        out.push(BuildCmd::Transform { handle, updates });
    }
}

// ---- guides

/// LLManip::renderXYZ: the values at the top of the screen, each in the
/// color of its axis on a plate of the theme.
fn readout(p: &Painter3d, v: [f32; 3]) {
    let cam = p.cam;
    let pal = p.pal;
    let cx = cam.width / cam.ppp * 0.5;
    let rect = egui::Rect::from_min_size(Pos2::new(cx - 117.5, 56.0), egui::vec2(235.0, 30.0));
    p.painter.rect(
        rect,
        p.mark_radius(),
        pal.bar.gamma_multiply_u8(pal.panel_alpha),
        Stroke::new(1.0, pal.raised),
        egui::StrokeKind::Inside,
    );
    for (k, x) in [-102.0f32, -27.0, 48.0].into_iter().enumerate() {
        let pos = Pos2::new(cx + x, rect.center().y);
        let text = format!("{:.3}", v[k]);
        let font = egui::FontId::proportional(13.0);
        p.painter.text(pos, egui::Align2::LEFT_CENTER, &text, font, axis_color(&pal, k));
    }
}

/// Grid in the plane being dragged (LLManipTranslate::renderGrid): lines
/// on the grid units around the pivot, fading out radially.
fn draw_plane_grid(p: &mut Painter3d, s: &BuildSettings, f: &Frame, d: &Drag, i: usize) {
    let cam = p.cam;
    let size = s.grid_draw_size.max(1.0);
    let g = d.grid.rotation;
    let (u, v) = ((i + 1) % 3, (i + 2) % 3);
    let au = g * unit(u);
    let av = g * unit(v);
    let piv = f.pivot;
    let local = g.inverse() * (piv - d.grid.origin);
    let opacity = s.grid_opacity;
    for (a, b, ka, kb) in [(au, av, u, v), (av, au, v, u)] {
        // spacing: grid units, coarser when they would be closer than 6 px
        let sub = subdivision_level(cam, piv, b, d.grid.scale[kb], 6.0, 1.0);
        let step = d.grid.scale[kb] / sub;
        let along_step = (size / 12.0).max(step);
        let first = ((local[kb] - size * 1.5) / step).ceil() as i32;
        let last = ((local[kb] + size * 1.5) / step).floor() as i32;
        if last - first > 400 {
            continue;
        }
        for n in first..=last {
            let off_b = n as f32 * step - local[kb];
            let mut t = -size * 1.5;
            while t < size * 1.5 {
                let t1 = t + along_step;
                let mid = ((t + t1) * 0.5).hypot(off_b);
                let alpha = (1.0 - mid / size).max(0.0).sqrt() * opacity;
                if alpha > 0.01 {
                    let p0 = piv + b * off_b + a * t;
                    let p1 = piv + b * off_b + a * t1;
                    p.line(p0, p1, fade(GRIDLINE, alpha * 0.6), 1.0);
                }
                t = t1;
            }
        }
        let _ = ka;
    }
}

/// Ruler along a stretch (LLManipScale::renderSnapGuides): ticks at grid
/// sizes from the fixed point, labeled with the size in meters.
fn draw_scale_ruler(p: &mut Painter3d, s: &BuildSettings, start: Vec3, dir: Vec3, unit_m: f32, value_scale: f32, in_snap: bool) {
    let cam = p.cam;
    let opacity = s.grid_opacity;
    let white = GRIDLINE;
    let side = dir.cross(cam.at).try_normalize().unwrap_or(cam.up);
    let side = if side.dot(cam.up) < 0.0 { -side } else { side };
    let off = cam.meters_for_pixels(start, SNAP_GUIDE_SCREEN_OFFSET * cam.width);
    let range = if cam.hud.is_some() { 1.0 } else { (start - cam.eye).length() };
    let len = SNAP_GUIDE_SCREEN_SIZE * cam.width * range / cam.pixel_meter_ratio();
    let base = start + side * off;
    p.line_gradient(base, base + dir * len, fade(white, opacity), fade(white, opacity * 0.1), 1.0);
    let step = unit_m / value_scale.max(1e-6);
    if step <= 0.0 {
        return;
    }
    let sub = subdivision_level(cam, start, dir, step, 8.0, 1.0);
    let step = step / sub;
    let n = ((len / step) as i32).min(300);
    let label_sub = subdivision_level(cam, start, dir, step, 60.0, 1.0);
    let every = (1.0 / label_sub).round().max(1.0) as i32;
    for k in 1..=n {
        let at = base + dir * step * k as f32;
        let alpha = opacity * (1.0 - k as f32 / n.max(1) as f32);
        p.guide_line(at, at - side * off * 0.5, white, alpha);
        if k % every == 0 {
            let value = step * k as f32 * value_scale;
            p.tick_value(
                at + side * off * 0.4,
                value,
                "m",
                fade(white, alpha.max(0.2) * if in_snap { 1.0 } else { 0.8 }),
            );
        }
    }
}

#[cfg(test)]
#[path = "object_snap_tests.rs"]
mod object_snap_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use glam::EulerRot;

    #[test]
    fn shift_arrow_drag_copies_once_with_the_current_rez_group() {
        use aurora_net::{NetCommand, NetEvent};
        use std::sync::Arc;
        use uuid::Uuid;

        let mut world = hud_world();
        for event in crate::demo::face_selection_events(false) {
            world.apply(event);
        }
        for event in crate::demo::demo_reply(&NetCommand::RequestGroups) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(99622)).unwrap();
        let key = world.objects.get(idx).unwrap().key;
        let local = crate::world::objects::LocalAppearance::Texture(Uuid::new_v4());
        world.objects.get_mut(idx).unwrap().render.local_appearance.insert(Some(1), local);
        let land = world.groups.groups[0].id;
        let active = Uuid::from_u128(8800);
        let nil = Uuid::nil();
        let mut settings = BuildSettings {
            snap: false,
            actual_root: false,
            ..Default::default()
        };
        for (active, parcel, under_land, expected) in [
            (active, Some(land), true, land),
            (active, Some(land), false, active),
            (active, Some(Uuid::from_u128(8899)), true, active),
            (active, Some(nil), true, active),
            (active, None, true, active),
            (nil, Some(land), true, land),
            (nil, Some(land), false, nil),
            (nil, None, true, nil),
        ] {
            world.apply(NetEvent::ActiveGroup {
                id: active,
                name: "Active group".into(),
                title: "Builder".into(),
            });
            world.parcel = parcel.map(|group_id| {
                Arc::new(aurora_net::ParcelInfo {
                    group_id,
                    ..Default::default()
                })
            });
            settings.rez_under_land_group = under_land;
            for axis in 0..3 {
                let now = Instant::now();
                let pivot = bounds_of(&world, &[key], false, now).unwrap().center;
                let eye = pivot + Vec3::new(4.0, -6.0, 3.0);
                let fov = 60f32.to_radians();
                let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, 1280.0 / 720.0, 0.01);
                let cam = Cam::new(
                    eye,
                    pivot,
                    projection * glam::camera::rh::view::look_at_mat4(eye, pivot, Vec3::Z),
                    fov,
                    1280.0,
                    720.0,
                    1.0,
                );
                let start = cam.project_px(pivot + unit(axis) * cam.meters_for_pixels(pivot, 45.0)).unwrap();
                let cursor = cam.project_px(pivot + unit(axis) * cam.meters_for_pixels(pivot, 85.0)).unwrap();
                let before = world.objects.get(idx).unwrap().position;
                let mut manip = Manip::default();
                assert!(manip.try_grab(&mut world, &settings, &cam, &[key], false, EditMode::Move, start, now));
                assert_eq!(manip.drag.as_ref().unwrap().part, Part::Arrow(axis));
                let mut out = Vec::new();
                let shift = Mods {
                    shift: true,
                    ..Default::default()
                };
                manip.update(
                    &mut world,
                    &settings,
                    &cam,
                    &[key],
                    false,
                    EditMode::Move,
                    (start.0 + 0.1, start.1),
                    false,
                    shift,
                    now,
                    &mut out,
                    None,
                );
                assert!(out.is_empty(), "a press within the drag slop must not copy");
                manip.update(
                    &mut world,
                    &settings,
                    &cam,
                    &[key],
                    false,
                    EditMode::Move,
                    cursor,
                    false,
                    shift,
                    now,
                    &mut out,
                    None,
                );
                assert!(
                    matches!(&out[..], [BuildCmd::Duplicate { handle, local_ids, offset, flags, group_id }]
                    if *handle == key.region && local_ids == &[key.local_id] && *offset == Vec3::ZERO && *flags == 0 && *group_id == expected),
                    "axis {axis}, land mode {under_land}: {out:?}"
                );
                let after = world.objects.get(idx).unwrap().position;
                assert!(after.distance(before) > 1e-4, "the original still moves along the arrow");
                let source = world.objects.get(idx).unwrap();
                let mut copy = crate::demo::action_avatar(false);
                copy.local_id = 99980 + axis as u32;
                copy.full_id = Uuid::new_v4();
                copy.parent_id = 0;
                copy.pcode = source.pcode;
                copy.position = before;
                copy.rotation = source.rotation;
                copy.scale = source.scale;
                copy.volume = source.volume;
                copy.texture_entry = source.te.clone();
                copy.extra = source.extra.clone();
                let copy = world.objects.upsert(key.region, copy);
                assert_eq!(world.objects.get(copy).unwrap().local_appearance(1), Some(local));
                manip.update(
                    &mut world,
                    &settings,
                    &cam,
                    &[key],
                    false,
                    EditMode::Move,
                    cursor,
                    false,
                    shift,
                    now,
                    &mut out,
                    None,
                );
                manip.release(&mut world, &settings, false, &mut out);
                assert_eq!(out.iter().filter(|cmd| matches!(cmd, BuildCmd::Duplicate { .. })).count(), 1);
                assert!(matches!(out.last(), Some(BuildCmd::Transform { updates, .. })
                    if updates[0].local_id == key.local_id && updates[0].position.unwrap().abs_diff_eq(after, 1e-5)));
            }
        }
    }

    /// #5499: a shift-drag of an object we may not copy sent nothing and
    /// said nothing. LLSelectMgr::selectDuplicate (!canDuplicate) shows
    /// NoCopyPermsNoObject for the first root, and the move goes on.
    #[test]
    fn shift_arrow_drag_without_copy_rights_reports_the_root_and_still_moves() {
        use crate::ui::context::flags::OBJECT_COPY;

        let mut world = hud_world();
        for event in crate::demo::face_selection_events(false) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(99622)).unwrap();
        let key = world.objects.get(idx).unwrap().key;
        let root = super::super::root_of(&world, idx);
        let settings = BuildSettings {
            snap: false,
            actual_root: false,
            ..Default::default()
        };
        for copyable in [false, true] {
            let flags = &mut world.objects.get_mut(root).unwrap().update_flags;
            *flags = if copyable { *flags | OBJECT_COPY } else { *flags & !OBJECT_COPY };
            let now = Instant::now();
            let pivot = bounds_of(&world, &[key], false, now).unwrap().center;
            let eye = pivot + Vec3::new(4.0, -6.0, 3.0);
            let fov = 60f32.to_radians();
            let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, 1280.0 / 720.0, 0.01);
            let cam = Cam::new(
                eye,
                pivot,
                projection * glam::camera::rh::view::look_at_mat4(eye, pivot, Vec3::Z),
                fov,
                1280.0,
                720.0,
                1.0,
            );
            let start = cam.project_px(pivot + Vec3::X * cam.meters_for_pixels(pivot, 45.0)).unwrap();
            let cursor = cam.project_px(pivot + Vec3::X * cam.meters_for_pixels(pivot, 85.0)).unwrap();
            let before = world.objects.get(idx).unwrap().position;
            world.ui_sounds.clear();
            let mut manip = Manip::default();
            assert!(manip.try_grab(&mut world, &settings, &cam, &[key], false, EditMode::Move, start, now));
            let shift = Mods {
                shift: true,
                ..Default::default()
            };
            let mut out = Vec::new();
            for _ in 0..2 {
                manip.update(
                    &mut world,
                    &settings,
                    &cam,
                    &[key],
                    false,
                    EditMode::Move,
                    cursor,
                    false,
                    shift,
                    now,
                    &mut out,
                    None,
                );
            }
            let copies = out.iter().filter(|c| matches!(c, BuildCmd::Duplicate { .. })).count();
            let refused = manip.take_copy_refused();
            if copyable {
                assert_eq!((copies, refused), (1, None));
            } else {
                assert_eq!((copies, refused), (0, Some(key)), "the root is reported, nothing is sent");
                assert_eq!(manip.take_copy_refused(), None, "the notice is given once a drag");
            }
            assert!(
                !world.ui_sounds.contains(&crate::ui_sound::UiSound::InvalidOp),
                "no copy rights is a notice, not UISndInvalidOp: {:?}",
                world.ui_sounds
            );
            let after = world.objects.get(idx).unwrap().position;
            assert!(after.distance(before) > 1e-4, "the original still moves (copyable: {copyable})");
            manip.release(&mut world, &settings, false, &mut out);
        }
    }

    /// The demo simulator's ObjectDuplicate: the copy is made where the
    /// simulator holds the original, not where the drag has moved it.
    #[test]
    fn demo_duplicate_copies_at_the_simulators_placement_with_new_ids() {
        use aurora_net::NetEvent;
        use uuid::Uuid;

        let mut world = hud_world();
        for event in crate::demo::face_selection_events(false) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(99622)).unwrap();
        let root = world.objects.get(idx).unwrap();
        let (key, full_id, placed) = (root.key, root.full_id, root.position);
        let children = world.objects.children_of(&key).len();
        let mut sim = super::super::demo_sim::DemoSim::default();
        sim.reply(
            &world,
            &BuildCmd::Select {
                handle: key.region,
                local_ids: vec![key.local_id],
            },
        );
        // a Link forgets the root's undo history, not where it stands
        sim.reply(
            &world,
            &BuildCmd::Link {
                handle: key.region,
                local_ids: vec![key.local_id],
            },
        );
        // a prim just made with the Create tool still carries the flag
        let original = world.objects.get_mut(idx).unwrap();
        original.position += Vec3::X * 2.0;
        original.update_flags |= crate::build::FLAGS_CREATE_SELECTED;
        for flags in [0, crate::build::FLAGS_CREATE_SELECTED] {
            let events = sim.reply(
                &world,
                &BuildCmd::Duplicate {
                    handle: key.region,
                    local_ids: vec![key.local_id],
                    offset: Vec3::ZERO,
                    flags,
                    group_id: Uuid::nil(),
                },
            );
            let [NetEvent::ObjectUpdates { handle, objects }] = &events[..] else {
                panic!("one ObjectUpdates: {events:?}");
            };
            assert_eq!(*handle, key.region);
            assert_eq!(objects.len(), 1 + children);
            let copy = &objects[0];
            assert!(copy.local_id != key.local_id && copy.full_id != full_id);
            assert!(copy.position.abs_diff_eq(placed, 1e-5), "{:?} != {placed:?}", copy.position);
            assert!(objects[1..].iter().all(|part| part.parent_id == copy.local_id));
            // a shift-drag's copy (flags 0) arrives unselected, a Ctrl+D one selected
            assert_eq!(copy.update_flags & crate::build::FLAGS_CREATE_SELECTED, flags);
            assert!(
                objects[1..]
                    .iter()
                    .all(|part| part.update_flags & crate::build::FLAGS_CREATE_SELECTED == 0)
            );
        }
    }

    #[test]
    fn seated_linkset_transforms_preserve_occupant_and_attachment_local_transforms() {
        for on_child in [false, true] {
            for linked in [false, true] {
                for edit_child in [false, true] {
                    for mode in [EditMode::Move, EditMode::Rotate, EditMode::Stretch] {
                        let (mut world, mut tool, mut settings) = super::super::selection_tests::seated_fixture(on_child);
                        settings.snap = false;
                        settings.edit_linked = linked;
                        let root = world.objects.iter().find(|(_, o)| o.key.local_id == 950).unwrap().0;
                        let child = world.objects.index_of_uuid(&uuid::Uuid::from_u128(951)).unwrap();
                        tool.click_select(&mut world, &settings, Some(if edit_child { child } else { root }), false);
                        let occupants: Vec<_> = world
                            .objects
                            .iter()
                            .filter(|(i, o)| o.is_avatar() || super::super::select_type(&world, *i) != super::super::SelectType::World)
                            .map(|(i, o)| (i, o.position, o.rotation, o.scale))
                            .collect();
                        let now = Instant::now();
                        let bounds = bounds_of(&world, &tool.selection, linked, now).unwrap();
                        let center = bounds.center;
                        let eye = center + Vec3::new(4.0, -6.0, 3.0);
                        let fov = 60f32.to_radians();
                        let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, 1280.0 / 720.0, 0.01);
                        let cam = Cam::new(
                            eye,
                            center,
                            projection * glam::camera::rh::view::look_at_mat4(eye, center, Vec3::Z),
                            fov,
                            1280.0,
                            720.0,
                            1.0,
                        );
                        let start = cam.project_px(center + Vec3::X * cam.meters_for_pixels(center, 45.0)).unwrap();
                        let mut manip = Manip::default();
                        assert!(manip.try_grab(&mut world, &settings, &cam, &tool.selection, linked, EditMode::Move, start, now));
                        let mut drag = manip.drag.take().unwrap();
                        drag.mode = mode;
                        let mover = &drag.movers[0];
                        let target = match mode {
                            EditMode::Move => (mover.pos + Vec3::X, mover.rot, mover.scale),
                            EditMode::Rotate => (mover.pos, Quat::from_rotation_z(0.4) * mover.rot, mover.scale),
                            _ => (mover.pos, mover.rot, mover.scale * 1.5),
                        };
                        let child_before = Scene::object_transform(&world, child, now, 0).unwrap();
                        apply(&mut world, &drag, &[target]);
                        for (i, pos, rot, scale) in occupants {
                            let o = world.objects.get(i).unwrap();
                            assert_eq!(
                                (o.position, o.rotation, o.scale),
                                (pos, rot, scale),
                                "Occupant changed in {mode:?}, linked={linked}"
                            );
                        }
                        let moved = Scene::object_transform(&world, mover.idx, now, 0).unwrap();
                        assert!(moved.0.abs_diff_eq(target.0, 1e-4));
                        assert!(moved.1.abs_diff_eq(target.1, 1e-4));
                        assert_eq!(world.objects.get(mover.idx).unwrap().scale, target.2);
                        if linked && !edit_child {
                            let after = Scene::object_transform(&world, child, now, 0).unwrap();
                            assert!(after.0.abs_diff_eq(child_before.0, 1e-4));
                            assert!(after.1.abs_diff_eq(child_before.1, 1e-4));
                        }
                        let mut out = Vec::new();
                        send_updates(&world, &drag, linked, &mut out);
                        assert!(matches!(&out[..], [BuildCmd::Transform { updates, .. }]
                            if updates.len() == 1 && updates[0].local_id == mover.key.local_id && updates[0].linked != linked));
                    }
                }
            }
        }
    }

    #[test]
    fn actual_root_pivot_follows_latest_prim_in_linked_editing_and_latest_whole_object_otherwise() {
        let mut world = hud_world();
        for event in crate::demo::face_selection_events(false) {
            world.apply(event);
        }
        let root = world.objects.index_of_uuid(&crate::demo::action_id(99620)).unwrap();
        let child = world.objects.index_of_uuid(&crate::demo::action_id(99621)).unwrap();
        let other = world.objects.index_of_uuid(&crate::demo::action_id(99622)).unwrap();
        let now = Instant::now();
        for (linked, selection, expected) in [
            (false, vec![root, other], other),
            (false, vec![other, child], root),
            (true, vec![child], child),
            (true, vec![root, child], child),
            (true, vec![child, root], root),
            (true, vec![other, child], child),
        ] {
            let mut settings = BuildSettings {
                actual_root: true,
                edit_linked: linked,
                ..Default::default()
            };
            let mut tool = super::super::BuildTool::default();
            for (i, idx) in selection.into_iter().enumerate() {
                tool.click_select(&mut world, &settings, Some(idx), i > 0);
            }
            assert_eq!(tool.selection.first(), Some(&world.objects.get(expected).unwrap().key));
            let pivot = Scene::object_edit_pivot(&world, expected, now).unwrap();
            for grid_mode in 0..=2 {
                settings.grid_mode = grid_mode;
                let f = frame(&world, &settings, &tool.selection, linked, now, None).unwrap();
                assert!(f.pivot.abs_diff_eq(pivot.as_vec3(), 1e-5), "linked={linked}, grid={grid_mode}");
            }
            if tool.selection.len() > 1 {
                settings.actual_root = false;
                let f = frame(&world, &settings, &tool.selection, linked, now, None).unwrap();
                assert!(f.pivot.abs_diff_eq(f.bounds.center, 1e-5));
            }
        }
    }

    #[test]
    fn world_drag_refuses_denied_or_mixed_selection_and_rechecks_revoked_permissions() {
        use crate::ui::context::flags::{OBJECT_MODIFY, OBJECT_MOVE};
        let mut world = hud_world();
        for event in crate::demo::face_selection_events(false) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(99620)).unwrap();
        let other = world.objects.index_of_uuid(&crate::demo::action_id(99622)).unwrap();
        let key = world.objects.get(idx).unwrap().key;
        let other_key = world.objects.get(other).unwrap().key;
        let now = Instant::now();
        let settings = BuildSettings {
            snap: false,
            ..Default::default()
        };
        let bounds = bounds_of(&world, &[key], false, now).unwrap();
        let center = bounds.center;
        let eye = center + Vec3::new(4.0, -6.0, 3.0);
        let fov = 60f32.to_radians();
        let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, 1280.0 / 720.0, 0.01);
        let cam = Cam::new(
            eye,
            center,
            projection * glam::camera::rh::view::look_at_mat4(eye, center, Vec3::Z),
            fov,
            1280.0,
            720.0,
            1.0,
        );
        let start = cam.project_px(center + Vec3::X * cam.meters_for_pixels(center, 45.0)).unwrap();
        let mut manip = Manip::default();
        let mut out = Vec::new();
        let before = world.objects.get(idx).unwrap().position;
        for flags in [0, OBJECT_MODIFY] {
            world.objects.get_mut(idx).unwrap().update_flags = flags;
            manip.update(
                &mut world,
                &settings,
                &cam,
                &[key],
                false,
                EditMode::Move,
                start,
                false,
                Mods::default(),
                now,
                &mut out,
                None,
            );
            assert!(manip.hover.is_none());
            assert!(!manip.try_grab(&mut world, &settings, &cam, &[key], false, EditMode::Move, start, now));
        }
        // Shared editing rights are effective even when the owner is someone else.
        world.objects.get_mut(idx).unwrap().update_flags = OBJECT_MOVE;
        world.objects.get_mut(idx).unwrap().owner_id = uuid::Uuid::new_v4();
        world.objects.get_mut(other).unwrap().update_flags = 0;
        assert!(!manip.try_grab(&mut world, &settings, &cam, &[key, other_key], false, EditMode::Move, start, now));
        assert!(!manip.try_grab(&mut world, &settings, &cam, &[key], true, EditMode::Move, start, now));
        assert!(manip.try_grab(&mut world, &settings, &cam, &[key], false, EditMode::Move, start, now));
        world.objects.get_mut(idx).unwrap().update_flags = 0;
        manip.update(
            &mut world,
            &settings,
            &cam,
            &[key],
            false,
            EditMode::Move,
            (start.0 + 50.0, start.1),
            false,
            Mods::default(),
            now,
            &mut out,
            None,
        );
        manip.release(&mut world, &settings, false, &mut out);
        assert!(manip.drag.is_none());
        assert_eq!(world.objects.get(idx).unwrap().position, before);
        assert!(out.is_empty());
    }

    #[test]
    fn snap_axis_choice_avoids_view_direction() {
        // looking mostly along X while dragging the Y arrow: rulers stand on Z
        assert_eq!(snap_offset_axis(1, Vec3::new(0.9, 0.3, 0.2)), 2);
        // looking down (Z dominant) dragging X: rulers on Y
        assert_eq!(snap_offset_axis(0, Vec3::new(0.1, 0.2, 0.95)), 1);
    }

    #[test]
    fn snap_axes_are_orthonormal() {
        let (a1, a2) = snap_axes(Vec3::Z, Quat::IDENTITY);
        assert!((a1 - Vec3::X).length() < 1e-5);
        assert!((a2 - Vec3::Y).length() < 1e-5);
    }

    #[test]
    fn point_in_quad_takes_either_winding() {
        let q = [
            Pos2::new(0.0, 0.0),
            Pos2::new(10.0, 0.0),
            Pos2::new(10.0, 10.0),
            Pos2::new(0.0, 10.0),
        ];
        let reversed = [q[3], q[2], q[1], q[0]];
        for quad in [q, reversed] {
            assert!(in_quad(Pos2::new(5.0, 5.0), quad));
            assert!(!in_quad(Pos2::new(12.0, 5.0), quad));
            assert!(!in_quad(Pos2::new(5.0, -1.0), quad));
        }
    }

    /// A camera looking at a one-prim selection, with the handles at `size`.
    fn translate_view(size: f32) -> (Vec3, Cam, Frame) {
        let piv = Vec3::new(10.0, 20.0, 30.0);
        let eye = piv + Vec3::new(6.0, -8.0, 5.0);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 16.0 / 9.0, 0.01);
        let cam = Cam::new(
            eye,
            piv,
            proj * glam::camera::rh::view::look_at_mat4(eye, piv, Vec3::Z),
            1.0,
            1280.0,
            720.0,
            1.0,
        );
        let f = Frame {
            bounds: Bounds {
                center: piv,
                rotation: Quat::IDENTITY,
                half: Vec3::splat(0.5),
            },
            pivot: piv,
            pivot_offset: Vec3::ZERO,
            grid: Grid {
                origin: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                scale: Vec3::splat(0.5),
                world: true,
            },
            prims: 1,
            size,
        };
        (piv, cam, f)
    }

    #[test]
    fn plane_handles_are_picked_on_their_square_and_leave_the_arrows() {
        let (piv, cam, f) = translate_view(1.0);
        let len = arrow_length(&cam, &f, piv);
        for (i, q) in plane_handles(&cam, &f).into_iter().enumerate() {
            let q = q.unwrap();
            let middle = q[0].lerp(q[2], 0.5);
            assert_eq!(pick_translate(&cam, &f, middle), Some(Part::Plane(i)));
            let on_arrow = cam.project(piv + unit(i) * len * 0.9).unwrap();
            assert_eq!(pick_translate(&cam, &f, on_arrow), Some(Part::Arrow(i)));
            // The negative guideline must not retain an invisible arrow handle.
            let on_guide = cam.project(piv - unit(i) * len * 0.9).unwrap();
            assert_ne!(pick_translate(&cam, &f, on_guide), Some(Part::Arrow(i)));
        }
    }

    #[test]
    fn plane_handles_have_no_invisible_pick_margin() {
        for size in [0.5, 1.0, 2.0] {
            let (_, cam, f) = translate_view(size);
            for (i, q) in plane_handles(&cam, &f).into_iter().enumerate() {
                let q = q.unwrap();
                let center = q[0].lerp(q[2], 0.5);
                // Outside the visible square, but inside the old 30% halo.
                for corner in q {
                    let outside = center + (corner - center) * 1.15;
                    assert_ne!(pick_translate(&cam, &f, outside), Some(Part::Plane(i)));
                }
            }
        }
    }

    fn assert_plane_anchors_outside_arrows(cam: &Cam, f: &Frame) {
        let len = arrow_length(cam, f, f.pivot);
        let protected = translate_arrow_bounds(cam, f, len).unwrap().expand(PLANE_GAP_PX * f.size);
        let handles = plane_handles(cam, f);
        assert!(handles.iter().any(Option::is_some));
        for (i, q) in handles.into_iter().enumerate() {
            let Some(q) = q else { continue };
            assert!(
                !egui::Rect::from_points(&q).expand(2.0 * f.size).intersects(protected),
                "{i}: {q:?}"
            );
            // Both colored triangles are usable, including their shared diagonal.
            for point in [
                q[0] + ((q[1] - q[0]) + (q[2] - q[0])) / 3.0,
                q[0] + ((q[2] - q[0]) + (q[3] - q[0])) / 3.0,
                q[0].lerp(q[2], 0.5),
            ] {
                assert_eq!(pick_translate(cam, f, point), Some(Part::Plane(i)), "{i}: {point:?}");
            }
        }
        // Sample actual arrow clicks and their tolerance, independently of
        // the envelope calculation: none may ever grab a plane.
        for i in 0..3 {
            for along in [0.2, 0.5, 0.9, 1.13, 1.2] {
                let at = cam.project(f.pivot + f.grid.rotation * unit(i) * len * along).unwrap();
                for offset in [egui::Vec2::ZERO, egui::vec2(9.0, 0.0), egui::vec2(0.0, -9.0)] {
                    assert!(!matches!(pick_translate(cam, f, at + offset * f.size), Some(Part::Plane(_))));
                }
            }
        }
    }

    #[test]
    fn plane_anchors_stay_outside_the_arrow_frame_in_world_local_and_hud_views() {
        for size in [0.5, 1.0, 3.0] {
            for ppp in [1.0, 2.0] {
                for rotation in [Quat::IDENTITY, Quat::from_euler(EulerRot::XYZ, 0.4, 0.7, -0.2)] {
                    let (piv, _, mut f) = translate_view(size);
                    f.grid.rotation = rotation;
                    for direction in [
                        Vec3::new(6.0, -8.0, 5.0),
                        Vec3::new(4.0, -8.0, 8.0),
                        Vec3::new(-7.0, 4.0, -3.0),
                        Vec3::new(0.0, 0.0, 10.0),
                        Vec3::new(10.0, 0.0, 0.0),
                        Vec3::new(4.0, 8.0, 0.1),
                    ] {
                        for distance in [1.0, 3.0] {
                            let eye = piv + rotation * direction * distance;
                            let up = (rotation * direction).normalize().any_orthonormal_vector();
                            let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 16.0 / 9.0, 0.01);
                            let cam = Cam::new(
                                eye,
                                piv,
                                projection * glam::camera::rh::view::look_at_mat4(eye, piv, up),
                                1.0,
                                1280.0 * ppp,
                                720.0 * ppp,
                                ppp,
                            );
                            assert_plane_anchors_outside_arrows(&cam, &f);
                        }
                    }
                }
                for zoom in [0.5, 1.0, 2.0] {
                    let cam = Cam::for_hud(
                        aurora_render::HudView::new([(1280.0 * ppp) as u32, (720.0 * ppp) as u32], zoom, -1.0, 1.0),
                        ppp,
                    );
                    let (_, _, mut f) = translate_view(size);
                    f.pivot = Vec3::ZERO;
                    assert_plane_anchors_outside_arrows(&cam, &f);
                }
            }
        }
    }

    #[test]
    fn plane_triangles_keep_both_axis_colors_even_when_highlighted() {
        let (_, cam, f) = translate_view(1.0);
        let pal = crate::theme::Theme::default().palette();
        for (i, axes) in [(0, [1, 2]), (1, [2, 0]), (2, [0, 1])] {
            for highlighted in [false, true] {
                let ctx = egui::Context::default();
                let q = plane_handles(&cam, &f)[i].unwrap();
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0))),
                        ..Default::default()
                    },
                    |ui| paint_plane_handle(&ui.ctx().layer_painter(egui::LayerId::background()), &pal, q, i, highlighted, 1.0),
                );
                output.textures_delta.clear();
                let mesh = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Mesh(mesh) if mesh.vertices.len() == 6 => Some(mesh),
                        _ => None,
                    })
                    .expect("two plane triangles");
                assert_eq!(mesh.indices.len(), 6);
                for (triangle, axis) in mesh.vertices.as_chunks::<3>().0.iter().zip(axes) {
                    let color = fade(axis_color(&pal, axis), if highlighted { 0.85 } else { 0.65 });
                    assert!(triangle.iter().all(|vertex| vertex.color == color));
                }
                assert_eq!(mesh.vertices[0].pos, mesh.vertices[3].pos);
                assert_eq!(mesh.vertices[2].pos, mesh.vertices[4].pos);
            }
        }
    }

    #[test]
    fn move_arrows_win_when_a_plane_projects_over_the_shaft() {
        for size in [0.5, 1.0, 2.0] {
            for ppp in [1.0, 2.0] {
                for rotation in [Quat::IDENTITY, Quat::from_rotation_z(0.7)] {
                    let (piv, _, mut f) = translate_view(size);
                    f.grid.rotation = rotation;
                    let eye = piv + rotation * Vec3::new(4.0, -8.0, 8.0);
                    let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 16.0 / 9.0, 0.01);
                    let cam = Cam::new(
                        eye,
                        piv,
                        projection * glam::camera::rh::view::look_at_mat4(eye, piv, Vec3::Z),
                        1.0,
                        1280.0 * ppp,
                        720.0 * ppp,
                        ppp,
                    );
                    let len = arrow_length(&cam, &f, piv);
                    let signs = (rotation.inverse() * cam.at).signum();
                    let q = plane_quad(piv, rotation, len, signs, 0, 1.0);
                    let middle = cam.project((q[0] + q[2]) * 0.5).unwrap();
                    assert!(in_quad(middle, q.map(|p| cam.project(p).unwrap())));
                    // The YZ square lies directly over the positive X shaft.
                    assert_eq!(pick_translate(&cam, &f, middle), Some(Part::Arrow(0)));
                }
            }
        }
    }

    #[test]
    fn handle_size_scales_the_handles_and_their_pick_areas() {
        let settings = BuildSettings {
            gizmo_scale: 2.0,
            ..Default::default()
        };
        assert_eq!(settings.gizmo_scale(), 2.0);
        for (wild, sane) in [(f32::NAN, 1.0), (0.1, 0.5), (10.0, 3.0)] {
            let s = BuildSettings {
                gizmo_scale: wild,
                ..Default::default()
            };
            assert_eq!(s.gizmo_scale(), sane);
        }
        let (piv, small, f1) = translate_view(1.0);
        let (_, cam, f2) = translate_view(2.0);
        // Twice the angle on screen; the tangent of LLManip's sizes adds a little.
        assert!((arrow_length(&cam, &f2, piv) / arrow_length(&small, &f1, piv) - 2.0).abs() < 0.05);
        assert!((ring_radius(&cam, &f2, piv) / ring_radius(&small, &f1, piv) - 2.0).abs() < 0.05);
        // Past the end of a 100 % arrow, on a 200 % one.
        let len = arrow_length(&small, &f1, piv);
        for i in 0..3 {
            let beyond = cam.project(piv + unit(i) * len * 1.6).unwrap();
            assert_eq!(pick_translate(&small, &f1, beyond), None);
            assert_eq!(pick_translate(&cam, &f2, beyond), Some(Part::Arrow(i)));
        }
    }

    /// LLUI::getScaleFactor in LLManipTranslate / Rotate: a window at 200 %
    /// display scale has twice the pixels, and the handles cover twice as
    /// many, the same size in interface points as at 100 %.
    #[test]
    fn handles_keep_their_size_in_points_at_any_display_scale() {
        let (piv, at_100, f) = translate_view(1.0);
        let at_200 = Cam::new(
            at_100.eye,
            piv,
            at_100.view_proj,
            at_100.fov_y,
            at_100.width * 2.0,
            at_100.height * 2.0,
            2.0,
        );
        let points = |cam: &Cam, length: f32| {
            let tip = cam.project(piv + Vec3::Z * length).unwrap();
            cam.project(piv).unwrap().distance(tip)
        };
        let (arrow, ring) = (
            points(&at_100, arrow_length(&at_100, &f, piv)),
            points(&at_100, ring_radius(&at_100, &f, piv)),
        );
        assert!((points(&at_200, arrow_length(&at_200, &f, piv)) - arrow).abs() < 0.5, "{arrow}");
        assert!((points(&at_200, ring_radius(&at_200, &f, piv)) - ring).abs() < 0.5, "{ring}");
        // the arrow is picked on the same spot, in points, at both scales
        for i in 0..3 {
            let near_tip = at_100.project(piv + unit(i) * arrow_length(&at_100, &f, piv) * 0.9).unwrap();
            assert_eq!(pick_translate(&at_100, &f, near_tip), Some(Part::Arrow(i)));
            assert_eq!(pick_translate(&at_200, &f, near_tip), Some(Part::Arrow(i)));
        }
    }

    #[test]
    fn world_moves_stop_at_the_visible_regions_edge_and_the_height_limits() {
        let mut world = hud_world();
        let now = Instant::now();
        let movers = world
            .objects
            .iter()
            .filter(|(idx, o)| {
                !o.is_avatar()
                    && super::super::root_of(&world, *idx) == *idx
                    && super::super::select_type(&world, *idx) == super::super::SelectType::World
            })
            .find_map(|(_, o)| Some(save_movers(&world, &[o.key], false, EditMode::Move, now)).filter(|m| !m.is_empty()))
            .expect("a movable demo object");
        let m = &movers[0];
        let clamped = |world: &World, to: Vec3| clamp_world_moves(world, &movers, vec![(to, m.rot, m.scale)])[0].0;
        let at = |to: Vec3| clamped(&world, to);
        let size = world.objects.get(m.idx).and_then(|o| world.region_offset(o.key.region)).unwrap();
        let region = world.regions.values().next().unwrap();
        let edge = size.x + region.heightmap.size_x as f32;
        // Past the last region: held at its edge, like clipToVisibleRegions.
        let held = at(Vec3::new(edge + 40.0, m.pos.y, m.pos.z));
        assert!(held.x < edge && held.x > m.pos.x, "{held}");
        // Too high: Second Life's limit; underground: half the diagonal below the ground.
        assert_eq!(at(Vec3::new(m.pos.x, m.pos.y, 9000.0)).z, 4096.0);
        let ground = world.ground_height(m.pos).unwrap();
        let deep = at(Vec3::new(m.pos.x, m.pos.y, ground - 100.0));
        assert!((deep.z - (ground - 0.5 * m.scale.length())).abs() < 1e-4, "{deep}");
        // Inside the region, the move is left as it is.
        let inside = m.pos + Vec3::new(0.5, 0.5, 1.0);
        assert!(at(inside).abs_diff_eq(inside, 1e-5));
        // An OpenSim grid: up to 10,000 m (#6079).
        world.home_grid = Some("example.invalid:8002".into());
        assert_eq!(clamped(&world, Vec3::new(m.pos.x, m.pos.y, 9000.0)).z, 9000.0);
        assert_eq!(clamped(&world, Vec3::new(m.pos.x, m.pos.y, 12_000.0)).z, 10_000.0);
    }

    fn hud_world() -> World {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for ev in crate::demo::events().into_iter().chain(crate::demo::hud::events()) {
            world.apply(ev);
        }
        world
    }

    #[test]
    fn selection_bounds_match_eight_corners_for_rotated_linksets_and_linked_parts() {
        let mut world = hud_world();
        for event in crate::demo::face_selection_events(false) {
            world.apply(event);
        }
        let now = Instant::now();
        for id in [crate::demo::action_id(99620), crate::demo::hud::object(31, false).full_id] {
            let root = world.objects.index_of_uuid(&id).unwrap();
            let family = super::super::family(&world, root);
            assert_eq!(family.len(), 2);
            let child = family[1];
            world.objects.get_mut(root).unwrap().rotation = Quat::from_euler(EulerRot::ZYX, 0.63, -0.84, 0.21);
            let object = world.objects.get_mut(child).unwrap();
            object.rotation = Quat::from_euler(EulerRot::ZYX, -0.93, 0.42, 0.75);
            object.scale = Vec3::new(0.13, 1.7, 0.4);
            for (primary, linked, prims) in [(root, false, family.as_slice()), (child, true, std::slice::from_ref(&child))] {
                let key = world.objects.get(primary).unwrap().key;
                let (bounds, _, count) = selection_bounds(&world, &[key], linked, now).unwrap();
                let (_, rotation, _) = Scene::object_transform(&world, primary, now, 0).unwrap();
                let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                for &idx in prims {
                    let (p, r, _) = Scene::object_transform(&world, idx, now, 0).unwrap();
                    let half = world.visual_scale(idx) * 0.5;
                    for c in 0..8 {
                        let corner = rotation.inverse() * (p + r * (half * corner_signs(c)));
                        lo = lo.min(corner);
                        hi = hi.max(corner);
                    }
                }
                assert_eq!(count, prims.len());
                assert_eq!(bounds.rotation, rotation);
                assert!(bounds.center.abs_diff_eq(rotation * ((lo + hi) * 0.5), 1e-4));
                assert!(bounds.half.abs_diff_eq((hi - lo) * 0.5, 1e-4));
            }
        }
    }

    #[test]
    fn flexible_move_pivot_and_stretch_handles_use_the_anchor_and_rest_bounds() {
        let mut world = hud_world();
        let root = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
        let idx = super::super::family(&world, root)[1];
        let o = world.objects.get_mut(idx).unwrap();
        o.parent_id = 0;
        o.state = 0;
        o.position = Vec3::new(10.0, 20.0, 30.0);
        o.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        o.scale = Vec3::new(0.3, 0.5, 4.0);
        o.volume.path.curve_type = aurora_prim::params::LL_PCODE_PATH_FLEXIBLE;
        o.extra.flexible = Some(super::super::edits::FLEX_DEFAULT);
        let key = o.key;
        let now = Instant::now();
        let (pos, rot, _) = Scene::object_transform(&world, idx, now, 0).unwrap();
        let anchor = pos - rot * Vec3::Z * 2.0;
        let settings = BuildSettings {
            snap: false,
            scale_uniform: false,
            ..Default::default()
        };
        let f = frame(&world, &settings, &[key], true, now, None).unwrap();
        assert!(f.pivot.abs_diff_eq(anchor, 1e-5));
        assert!(f.bounds.center.abs_diff_eq(pos, 1e-5));
        assert!(handle_pos(&f.bounds, Part::Face(2, false)).abs_diff_eq(anchor, 1e-5));
        assert!(handle_pos(&f.bounds, Part::Face(2, true)).abs_diff_eq(pos + rot * Vec3::Z * 2.0, 1e-5));

        let eye = anchor + Vec3::new(0.0, -10.0, 4.0);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 16.0 / 9.0, 0.01);
        let cam = Cam::new(
            eye,
            anchor,
            proj * glam::camera::rh::view::look_at_mat4(eye, anchor, Vec3::Z),
            1.0,
            1280.0,
            720.0,
            1.0,
        );
        let mut manip = Manip::default();
        let start = cam.project_px(anchor + Vec3::X * cam.meters_for_pixels(anchor, 40.0)).unwrap();
        assert!(manip.try_grab(&mut world, &settings, &cam, &[key], true, EditMode::Move, start, now));
        assert_eq!(manip.drag.as_ref().unwrap().part, Part::Arrow(0));
        assert!(manip.drag.as_ref().unwrap().pivot.abs_diff_eq(anchor, 1e-5));
        manip.cancel();

        // A positive local-Z resize grows from the unchanged negative-Z base.
        let start = cam.project_px(handle_pos(&f.bounds, Part::Face(2, true))).unwrap();
        assert!(manip.try_grab(&mut world, &settings, &cam, &[key], true, EditMode::Stretch, start, now));
        let d = manip.drag.as_mut().unwrap();
        assert_eq!(d.part, Part::Face(2, true));
        assert!(d.anchor.abs_diff_eq(anchor, 1e-5));
        d.factor[2] = 1.5;
        let (new_pos, new_rot, new_scale) = scale_target(d, &d.movers[0]);
        assert!(new_scale.abs_diff_eq(Vec3::new(0.3, 0.5, 6.0), 1e-5));
        assert!((new_pos - new_rot * Vec3::Z * (new_scale.z * 0.5)).abs_diff_eq(anchor, 1e-5));

        // Disabling flexibility restores the ordinary centered edit pivot.
        let object = world.objects.get_mut(idx).unwrap();
        object.extra.flexible = None;
        object.volume.path.curve_type = aurora_prim::params::LL_PCODE_PATH_LINE;
        assert!(
            frame(&world, &settings, &[key], true, now, None)
                .unwrap()
                .pivot
                .abs_diff_eq(pos, 1e-5)
        );
    }

    #[test]
    fn stretch_restores_local_size_after_server_echo_without_waiting_for_next_send() {
        let mut world = hud_world();
        let mut update = crate::demo::hud::object(31, false);
        update.parent_id = 0;
        update.state = 0;
        update.position = Vec3::new(128.0, 128.0, 32.0);
        update.rotation = Quat::IDENTITY;
        update.scale = Vec3::ONE;
        let handle = world.main_region.unwrap();
        world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![update.clone()],
        });
        let idx = world.objects.index_of_uuid(&update.full_id).unwrap();
        let key = world.objects.get(idx).unwrap().key;
        let now = Instant::now();
        let settings = BuildSettings {
            snap: false,
            follow_edit_object: true,
            ..Default::default()
        };
        let center = Scene::object_transform(&world, idx, now, 0).unwrap().0;
        let eye = center + Vec3::new(4.0, -6.0, 3.0);
        let fov = 60f32.to_radians();
        let mut camera = crate::camera::Camera::default();
        camera.position = eye;
        camera.target = center;
        camera.fov_y = fov;
        let vp = camera.proj(1280.0 / 720.0) * camera.view();
        let cam = Cam::new(eye, center, vp, fov, 1280.0, 720.0, 1.0);
        let bounds = bounds_of(&world, &[key], false, now).unwrap();
        let start = cam.project_px(bounds.center + bounds.rotation * bounds.half).unwrap();
        let mid = cam.project_px(bounds.center).unwrap();
        let cursor = (start.0 + (start.0 - mid.0) * 0.5, start.1 + (start.1 - mid.1) * 0.5);
        let mut manip = Manip::default();
        assert!(manip.try_grab(&mut world, &settings, &cam, &[key], false, EditMode::Stretch, start, now));
        assert_eq!(manip.drag.as_ref().unwrap().part, Part::Corner(7));
        let mut out = Vec::new();
        let step = |world: &mut World, manip: &mut Manip, projection: &Cam, at, out: &mut Vec<BuildCmd>| {
            manip.update(
                world,
                &settings,
                projection,
                &[key],
                false,
                EditMode::Stretch,
                cursor,
                false,
                Mods::default(),
                at,
                out,
                None,
            );
        };
        step(&mut world, &mut manip, &cam, now, &mut out);
        let grown = world.objects.get(idx).unwrap();
        let expected = (grown.position, grown.scale);
        assert!(expected.1.min_element() > 1.0);
        assert_eq!(out.len(), 1);
        // A late full update overwrites the local preview even with a still
        // cursor. The next frame must restore it before the scene consumes it.
        world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![update],
        });
        step(&mut world, &mut manip, &cam, now + std::time::Duration::from_millis(20), &mut out);
        let restored = world.objects.get(idx).unwrap();
        assert!(restored.position.abs_diff_eq(expected.0, 1e-5));
        assert!(restored.scale.abs_diff_eq(expected.1, 1e-5));
        assert_eq!(out.len(), 1);
        camera.position += Vec3::Y;
        camera.target += Vec3::Y;
        let moved_cam = Cam::new(
            camera.position,
            camera.target,
            camera.proj(1280.0 / 720.0) * camera.view(),
            fov,
            1280.0,
            720.0,
            1.0,
        );
        step(
            &mut world,
            &mut manip,
            &moved_cam,
            now + std::time::Duration::from_millis(120),
            &mut out,
        );
        let held = world.objects.get(idx).unwrap();
        assert!(held.position.abs_diff_eq(expected.0, 1e-5));
        assert!(held.scale.abs_diff_eq(expected.1, 1e-5));
        assert_eq!(out.len(), 2);
        manip.release(&mut world, &settings, false, &mut out);
        assert!(matches!(out.last(), Some(BuildCmd::Transform { updates, .. })
            if updates[0].scale.unwrap().abs_diff_eq(expected.1, 1e-5)
                && updates[0].position.unwrap().abs_diff_eq(expected.0, 1e-5)));
    }

    #[test]
    fn hud_drag_preserves_anchor_and_child_offsets_and_sends_local_linkset_position() {
        let mut world = hud_world();
        let now = Instant::now();
        let s = BuildSettings {
            snap: false,
            ..Default::default()
        };
        for size in [[1280, 720], [720, 1280]] {
            world.hud_aspect = size[0] as f32 / size[1] as f32;
            for zoom in [1.0, 0.5] {
                for point in 31..=38 {
                    let idx = world
                        .objects
                        .index_of_uuid(&crate::demo::hud::object(point, false).full_id)
                        .unwrap();
                    let o = world.objects.get(idx).unwrap();
                    let (key, before, state) = (o.key, o.position, o.state);
                    let children: Vec<_> = super::super::family(&world, idx)
                        .into_iter()
                        .skip(1)
                        .map(|i| (i, world.objects.get(i).unwrap().position))
                        .collect();
                    let cam = Cam::for_hud(aurora_render::HudView::new(size, zoom, -1.0, 1.0), 1.5);
                    let bounds = bounds_of(&world, &[key], false, now).unwrap();
                    let start = cam
                        .project_px(bounds.center + Vec3::Y * cam.meters_for_pixels(bounds.center, 45.0))
                        .unwrap();
                    let mut manip = Manip::default();
                    assert!(manip.try_grab(&mut world, &s, &cam, &[key], false, EditMode::Move, start, now));
                    assert_eq!(manip.drag.as_ref().unwrap().part, Part::Arrow(1));
                    let mut out = Vec::new();
                    manip.update(
                        &mut world,
                        &s,
                        &cam,
                        &[key],
                        false,
                        EditMode::Move,
                        (start.0 + 40.0, start.1),
                        false,
                        Mods {
                            shift: true,
                            ..Default::default()
                        },
                        now,
                        &mut out,
                        None,
                    );
                    let expected = before - Vec3::Y * (40.0 / (size[1] as f32 * zoom));
                    let moved = world.objects.get(idx).unwrap();
                    assert!(moved.position.abs_diff_eq(expected, 1e-5));
                    assert_eq!(moved.state, state);
                    for (i, old) in children {
                        assert_eq!(world.objects.get(i).unwrap().position, old);
                    }
                    manip.release(&mut world, &s, false, &mut out);
                    assert!(matches!(&out[..], [BuildCmd::Transform { updates, .. }]
                        if updates.len() == 1 && updates[0].local_id == key.local_id && updates[0].linked
                            && updates[0].position.unwrap().abs_diff_eq(expected, 1e-5)));
                }
            }
        }
    }

    #[test]
    fn moving_a_zoomed_hud_saves_where_it_is_shown_and_drops_the_session_offset() {
        let mut world = hud_world();
        let now = Instant::now();
        let s = BuildSettings {
            snap: false,
            ..Default::default()
        };
        let idx = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
        let o = world.objects.get(idx).unwrap();
        let (key, id) = (o.key, o.full_id);
        world.hud_scales.set(id, 0.68);
        world.hud_scales.set_offset(id, Vec3::new(0.0, 0.1, 0.05));
        let shown = Scene::object_transform(&world, idx, now, 0).unwrap().0;
        let cam = Cam::for_hud(aurora_render::HudView::new([1280, 720], 1.0, -1.0, 1.0), 1.5);
        let bounds = bounds_of(&world, &[key], false, now).unwrap();
        let start = cam
            .project_px(bounds.center + Vec3::Y * cam.meters_for_pixels(bounds.center, 45.0))
            .unwrap();
        let mut manip = Manip::default();
        assert!(manip.try_grab(&mut world, &s, &cam, &[key], false, EditMode::Move, start, now));
        let mut out = Vec::new();
        manip.update(
            &mut world,
            &s,
            &cam,
            &[key],
            false,
            EditMode::Move,
            (start.0 + 40.0, start.1),
            false,
            Mods {
                shift: true,
                ..Default::default()
            },
            now,
            &mut out,
            None,
        );
        // No jump, and a relog (no session offset) shows it at the same place.
        assert_eq!(world.hud_scales.offset(id), Vec3::ZERO);
        let moved = Scene::object_transform(&world, idx, now, 0).unwrap().0;
        assert!(moved.abs_diff_eq(shown - Vec3::Y * (40.0 / 720.0), 1e-5));
        let saved = world.objects.get(idx).unwrap().position;
        manip.release(&mut world, &s, false, &mut out);
        assert!(matches!(&out[..], [BuildCmd::Transform { updates, .. }]
            if updates[0].position.unwrap().abs_diff_eq(saved, 1e-6)));
    }

    #[test]
    fn hud_child_edit_stays_relative_to_rotated_root_and_is_not_a_linkset_update() {
        let mut world = hud_world();
        let root = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
        world.objects.get_mut(root).unwrap().rotation = Quat::from_rotation_x(0.6);
        let child = super::super::family(&world, root)[1];
        let key = world.objects.get(child).unwrap().key;
        let root_pos = world.objects.get(root).unwrap().position;
        let now = Instant::now();
        let before = Scene::object_transform(&world, child, now, 0).unwrap().0;
        let cam = Cam::for_hud(aurora_render::HudView::new([1280, 720], 0.5, -1.0, 1.0), 1.0);
        let s = BuildSettings {
            snap: false,
            ..Default::default()
        };
        let start = cam.project_px(before + Vec3::Y * cam.meters_for_pixels(before, 45.0)).unwrap();
        let mut manip = Manip::default();
        assert!(manip.try_grab(&mut world, &s, &cam, &[key], true, EditMode::Move, start, now));
        let mut out = Vec::new();
        manip.update(
            &mut world,
            &s,
            &cam,
            &[key],
            true,
            EditMode::Move,
            (start.0 + 30.0, start.1),
            false,
            Mods::default(),
            now,
            &mut out,
            None,
        );
        let after = Scene::object_transform(&world, child, now, 0).unwrap().0;
        assert!((after - before).abs_diff_eq(-Vec3::Y * (30.0 / 360.0), 1e-5));
        assert_eq!(world.objects.get(root).unwrap().position, root_pos);
        manip.release(&mut world, &s, true, &mut out);
        assert!(matches!(&out[..], [BuildCmd::Transform { updates, .. }]
            if updates.len() == 1 && !updates[0].linked && updates[0].local_id == key.local_id));
    }

    #[test]
    fn hud_move_permission_is_independent_of_modify_permission() {
        let mut world = hud_world();
        let idx = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
        let key = world.objects.get(idx).unwrap().key;
        world.objects.get_mut(idx).unwrap().update_flags &= !crate::ui::context::flags::OBJECT_MODIFY;
        assert_eq!(save_movers(&world, &[key], false, EditMode::Move, Instant::now()).len(), 1);
        assert!(save_movers(&world, &[key], false, EditMode::Stretch, Instant::now()).is_empty());
        world.objects.get_mut(idx).unwrap().update_flags &= !crate::ui::context::flags::OBJECT_MOVE;
        assert!(save_movers(&world, &[key], false, EditMode::Move, Instant::now()).is_empty());
    }

    #[test]
    fn hud_no_modify_gizmos_draw_beyond_world_selection_distance_and_keep_edit_restrictions() {
        let mut world = hud_world();
        for event in crate::demo::hud::no_modify_events() {
            world.apply(event);
        }
        let root = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
        let key = world.objects.get(root).unwrap().key;
        let settings = BuildSettings {
            limit_select_distance: true,
            max_select_distance: 128.0,
            ..Default::default()
        };
        let cam = Cam::for_hud(aurora_render::HudView::new([1280, 720], 1.0, -513.0, 1.0), 1.0);
        let now = Instant::now();
        let paint = |world: &World, cam: &Cam, mode, linked| {
            let ctx = egui::Context::default();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0))),
                    ..Default::default()
                },
                |ui| {
                    let painter = ui.ctx().layer_painter(egui::LayerId::background());
                    let mut p = Painter3d::new(painter, cam, crate::theme::Theme::default().palette());
                    Manip::default().draw(&mut p, world, &settings, &[key], linked, mode, now);
                    p.flush();
                },
            );
            // This paint-only test has no GPU to apply texture deltas.
            output.textures_delta.clear();
            output.shapes.iter().any(|s| !matches!(s.shape, egui::Shape::Noop))
        };
        for mode in [EditMode::Move, EditMode::Rotate] {
            assert!(paint(&world, &cam, mode, false), "No-modify HUD {mode:?} handles must be visible");
            assert!(!paint(&world, &cam, mode, true), "No linked-part edits without Modify");
            let world_cam = Cam { hud: None, ..cam };
            assert!(!paint(&world, &world_cam, mode, false), "Keep the world distance limit");
        }
        assert!(!paint(&world, &cam, EditMode::Stretch, false));
        world.objects.get_mut(root).unwrap().update_flags &= !crate::ui::context::flags::OBJECT_MOVE;
        for mode in [EditMode::Move, EditMode::Rotate] {
            assert!(!paint(&world, &cam, mode, false), "The simulator's Move flag still applies");
        }
    }

    #[test]
    fn hud_no_modify_move_and_rotation_handles_update_only_the_whole_linkset() {
        for mode in [EditMode::Move, EditMode::Rotate] {
            let mut world = hud_world();
            for event in crate::demo::hud::no_modify_events() {
                world.apply(event);
            }
            let root = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
            let o = world.objects.get(root).unwrap();
            let (key, position, rotation, scale, state) = (o.key, o.position, o.rotation, o.scale, o.state);
            let children: Vec<_> = super::super::family(&world, root)
                .into_iter()
                .skip(1)
                .map(|i| {
                    let o = world.objects.get(i).unwrap();
                    (i, o.position, o.rotation, o.scale)
                })
                .collect();
            let settings = BuildSettings {
                snap: false,
                ..Default::default()
            };
            let now = Instant::now();
            let cam = Cam::for_hud(
                aurora_render::HudView::new([1280, 720], 1.0, -513.0, 1.0).in_area([0.0, 19.0, 1280.0, 720.0]),
                1.0,
            );
            let f = frame(&world, &settings, &[key], false, now, None).unwrap();
            let (start, end, part) = if mode == EditMode::Move {
                let start = cam.project_px(f.pivot + Vec3::Y * arrow_length(&cam, &f, f.pivot) * 0.9).unwrap();
                (start, (start.0 + 40.0, start.1), Part::Arrow(1))
            } else {
                let radius = ring_radius(&cam, &f, f.pivot);
                let start = cam.project_px(f.pivot + Vec3::new(0.0, 0.6, 0.8) * radius).unwrap();
                let end = cam.project_px(f.pivot + Vec3::new(0.0, 0.8, 0.6) * radius).unwrap();
                (start, end, Part::Ring(0))
            };
            let mut manip = Manip::default();
            assert!(manip.try_grab(&mut world, &settings, &cam, &[key], false, mode, start, now));
            assert_eq!(manip.drag.as_ref().unwrap().part, part);
            let mut out = Vec::new();
            manip.update(
                &mut world,
                &settings,
                &cam,
                &[key],
                false,
                mode,
                end,
                false,
                Mods::default(),
                now,
                &mut out,
                None,
            );
            manip.release(&mut world, &settings, false, &mut out);
            let o = world.objects.get(root).unwrap();
            if mode == EditMode::Move {
                assert!(o.position.abs_diff_eq(position - Vec3::Y * (40.0 / 701.0), 1e-5));
                assert_eq!(o.rotation, rotation);
            } else {
                assert!(!o.rotation.abs_diff_eq(rotation, 1e-3));
            }
            assert_eq!((o.scale, o.state), (scale, state));
            for (idx, pos, rot, scale) in children {
                let child = world.objects.get(idx).unwrap();
                assert_eq!((child.position, child.rotation, child.scale), (pos, rot, scale));
            }
            assert!(matches!(&out[..], [BuildCmd::Transform { updates, .. }]
                if updates.len() == 1 && updates[0].local_id == key.local_id && updates[0].linked && updates[0].scale.is_none()));
        }
    }

    #[test]
    fn local_hud_zoom_keeps_child_gizmo_motion_and_typed_positions_in_server_units() {
        let mut world = hud_world();
        let root = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
        let id = world.objects.get(root).unwrap().full_id;
        world.hud_scales.set(id, 2.0);
        let child = super::super::family(&world, root)[1];
        let o = world.objects.get(child).unwrap();
        let (key, local) = (o.key, o.position);
        let now = Instant::now();
        let before = Scene::object_transform(&world, child, now, 0).unwrap().0;
        let cam = Cam::for_hud(aurora_render::HudView::new([1280, 720], 1.0, -1.0, 1.0), 1.0);
        let settings = BuildSettings {
            snap: false,
            edit_linked: true,
            ..Default::default()
        };
        let start = cam.project_px(before + Vec3::Y * cam.meters_for_pixels(before, 45.0)).unwrap();
        let mut manip = Manip::default();
        assert!(manip.try_grab(&mut world, &settings, &cam, &[key], true, EditMode::Move, start, now));
        let mut out = Vec::new();
        manip.update(
            &mut world,
            &settings,
            &cam,
            &[key],
            true,
            EditMode::Move,
            (start.0 + 72.0, start.1),
            false,
            Mods::default(),
            now,
            &mut out,
            None,
        );
        assert!(
            Scene::object_transform(&world, child, now, 0)
                .unwrap()
                .0
                .abs_diff_eq(before - Vec3::Y * 0.1, 1e-5)
        );
        assert!(world.objects.get(child).unwrap().position.abs_diff_eq(local - Vec3::Y * 0.05, 1e-5));
        manip.release(&mut world, &settings, true, &mut out);
        let mut build = super::super::BuildTool::default();
        build.click_select(&mut world, &settings, Some(child), false);
        // typed relative to the HUD point, as its root is (getPositionEdit)
        let typed = Vec3::new(0.0, 0.1, 0.1);
        build.set_transform(&mut world, &settings, Some(typed), None, None, true);
        assert!(super::super::worn_edit_values(&world, child).unwrap().0.abs_diff_eq(typed, 1e-5));
    }

    #[test]
    fn stretching_keeps_texture_size_unless_stretch_textures_is_on() {
        let mut world = hud_world();
        for event in crate::demo::face_selection_events(false) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(99622)).unwrap();
        let o = world.objects.get_mut(idx).unwrap();
        o.scale = Vec3::new(1.0, 2.0, 4.0);
        let mut te = aurora_prim::te::TextureEntry::default();
        te.faces[0].scale_s = 1.0;
        te.faces[0].scale_t = 1.0;
        te.faces[1].scale_s = 1.0;
        te.faces[1].scale_t = 1.0;
        te.faces[1].media_flags = 0x02;
        o.te = Some(std::sync::Arc::new(te));
        let saved = [TexSave {
            idx,
            scale: Vec3::new(1.0, 2.0, 4.0),
            faces: vec![(1.0, 1.0); 8],
            gltf: vec![None, None, None, None, None, None, None, None],
        }];
        world.objects.get_mut(idx).unwrap().scale = Vec3::new(2.0, 4.0, 8.0);
        let face = |world: &World, n: usize| {
            let f = world.objects.get(idx).unwrap().te.as_deref().unwrap().faces[n];
            (f.scale_s, f.scale_t)
        };
        // off: the default-mapped face repeats more so the texture keeps its size
        assert!(adjust_textures(&mut world, &saved, false));
        assert_eq!(face(&world, 0), (2.0, 2.0));
        assert_eq!(face(&world, 1), (1.0, 1.0));
        // on: only the planar face is corrected
        world.objects.get_mut(idx).unwrap().te = Some(std::sync::Arc::new({
            let mut te = aurora_prim::te::TextureEntry::default();
            te.faces[1].media_flags = 0x02;
            te
        }));
        assert!(adjust_textures(&mut world, &saved, true));
        assert_eq!(face(&world, 0), (1.0, 1.0));
        assert_eq!(face(&world, 1), (0.5, 0.5));
    }

    #[test]
    fn stretching_follows_gltf_overrides_and_legacy_material_repeats() {
        let mut world = hud_world();
        for event in crate::demo::face_selection_events(false) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(99622)).unwrap();
        let key = world.objects.get(idx).unwrap().key;
        let o = world.objects.get_mut(idx).unwrap();
        o.scale = Vec3::new(1.0, 2.0, 4.0);
        let mut te = aurora_prim::te::TextureEntry::default();
        te.faces[1].material_id = uuid::Uuid::from_u128(7);
        o.te = Some(std::sync::Arc::new(te));
        o.extra.render_materials.push((0, uuid::Uuid::from_u128(9)));
        let g = GltfSave {
            scale: [[1.0, 1.0]; 4],
            offset: [[0.0, 0.0]; 4],
        };
        let saved = [TexSave {
            idx,
            scale: Vec3::new(1.0, 2.0, 4.0),
            faces: vec![(1.0, 1.0); 8],
            gltf: vec![Some(g), None, None, None, None, None, None, None],
        }];
        world.objects.get_mut(idx).unwrap().scale = Vec3::new(2.0, 4.0, 8.0);
        assert!(adjust_textures(&mut world, &saved, false));
        let over = super::super::BuildTool::gltf_override(&world, idx, 0);
        assert_eq!(over.transforms[0].scale, [2.0, 2.0]);
        assert_eq!(over.transforms[3].scale, [2.0, 2.0]);
        assert!(world.gltf_overrides.contains_key(&key));
        // the Blinn-Phong maps track the diffuse repeats
        let mut tool = super::super::BuildTool::default();
        let id = world.objects.get(idx).unwrap().full_id;
        tool.ui.legacy_pending.insert(
            (id, 1),
            (uuid::Uuid::from_u128(7), Some(crate::scene::legacy_mat::LegacyMaterial::default())),
        );
        tool.send_stretch_materials(&mut world, None, idx, false);
        let m = tool.ui.legacy_pending[&(id, 1)].1.clone().unwrap();
        assert_eq!(m.normal_st[..2], [2.0, 2.0]);
        assert_eq!(m.specular_st[..2], [2.0, 2.0]);
    }

    #[test]
    fn a_drag_follows_its_object_into_the_next_region() {
        // #4483: the updates go to the object's new region under its new
        // number, and its place there counts from that region's corner
        let mut world = hud_world();
        let events = crate::demo::face_selection_events(false);
        let update = events
            .iter()
            .find_map(|event| match event {
                aurora_net::NetEvent::ObjectUpdates { objects, .. } => objects.iter().find(|o| o.local_id == 99622).cloned(),
                _ => None,
            })
            .expect("demo object");
        for event in events {
            world.apply(event);
        }
        let settings = BuildSettings {
            snap: false,
            actual_root: false,
            ..Default::default()
        };
        let idx = world.objects.index_of_uuid(&update.full_id).unwrap();
        let key = world.objects.get(idx).unwrap().key;
        let now = Instant::now();
        let pivot = bounds_of(&world, &[key], false, now).unwrap().center;
        let eye = pivot + Vec3::new(4.0, -6.0, 3.0);
        let fov = 60f32.to_radians();
        let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, 1280.0 / 720.0, 0.01);
        let cam = Cam::new(
            eye,
            pivot,
            projection * glam::camera::rh::view::look_at_mat4(eye, pivot, Vec3::Z),
            fov,
            1280.0,
            720.0,
            1.0,
        );
        let start = cam.project_px(pivot + Vec3::X * cam.meters_for_pixels(pivot, 45.0)).unwrap();
        let mut manip = Manip::default();
        assert!(manip.try_grab(&mut world, &settings, &cam, &[key], false, EditMode::Move, start, now));
        let new = super::super::selection_tests::cross_east(&mut world, update, 7622);
        let rekeys = world.take_rekeyed();
        manip.follow_rekeyed(&world, &rekeys);
        let drag = manip.drag.take().unwrap();
        let mover = &drag.movers[0];
        assert_eq!(mover.key, new);
        let target = (mover.pos + Vec3::X, mover.rot, mover.scale);
        apply(&mut world, &drag, &[target]);
        let off = world.region_offset(new.region).unwrap();
        assert!(world.objects.get(idx).unwrap().position.abs_diff_eq(target.0 - off, 1e-4));
        let mut out = Vec::new();
        send_updates(&world, &drag, false, &mut out);
        assert!(matches!(&out[..], [BuildCmd::Transform { handle, updates }]
            if *handle == new.region && updates.len() == 1 && updates[0].local_id == new.local_id));
    }

    #[test]
    fn vr_ray_picks_and_drags_move_arrow_and_emits_3d_verts() {
        let mut world = hud_world();
        let events = crate::demo::face_selection_events(false);
        let update = events
            .iter()
            .find_map(|event| match event {
                aurora_net::NetEvent::ObjectUpdates { objects, .. } => objects.iter().find(|o| o.local_id == 99622).cloned(),
                _ => None,
            })
            .expect("demo object");
        for event in events {
            world.apply(event);
        }
        let settings = BuildSettings {
            snap: false,
            actual_root: false,
            ..Default::default()
        };
        let idx = world.objects.index_of_uuid(&update.full_id).unwrap();
        let key = world.objects.get(idx).unwrap().key;
        let now = Instant::now();
        let pivot = bounds_of(&world, &[key], false, now).unwrap().center;
        let eye = pivot + Vec3::new(0.0, -4.0, 1.0);
        let cam = Cam::new(
            eye,
            pivot,
            glam::camera::rh::proj::directx::perspective_infinite_reverse(60f32.to_radians(), 1.6, 0.01)
                * glam::camera::rh::view::look_at_mat4(eye, pivot, Vec3::Z),
            60f32.to_radians(),
            1280.0,
            800.0,
            1.0,
        );
        let len = vr_arrow_length(pivot.distance(eye), settings.gizmo_scale());
        let arrow_mid = pivot + Vec3::X * (len * 0.6);
        let ray_dir = (arrow_mid - eye).normalize();
        let mut manip = Manip::default();
        let picked = manip.vr_pick_ray(&world, &settings, &[key], false, EditMode::Move, eye, (eye, ray_dir), now);
        assert_eq!(picked.map(|(p, _)| p), Some(Part::Arrow(0)), "3D ray should hit +X arrow");

        assert!(manip.vr_try_grab_ray(&mut world, &settings, &cam, &[key], false, EditMode::Move, eye, (eye, ray_dir), now));
        let shifted_dir = (arrow_mid + Vec3::X * 0.8 - eye).normalize();
        let mut cmds = Vec::new();
        let lock = manip.vr_update_ray(
            &mut world,
            None,
            &settings,
            &cam,
            &[key],
            false,
            EditMode::Move,
            eye,
            (eye, shifted_dir),
            false,
            now,
            &mut cmds,
        );
        assert!(lock.is_some());
        let moved = bounds_of(&world, &[key], false, now).unwrap().center;
        assert!(
            moved.x > pivot.x + 0.5,
            "dragging +X arrow should move object along +X: {pivot:?} -> {moved:?}"
        );

        let verts = manip.vr_build_overlay_verts(
            &world,
            &settings,
            &crate::theme::Theme::default().palette(),
            &[key],
            false,
            EditMode::Move,
            eye,
            now,
        );
        assert!(!verts.is_empty());
        assert_eq!(verts.len() % 3, 0);
        assert!(verts.iter().all(|v| v.pos.iter().all(|c| c.is_finite())));
    }
}
