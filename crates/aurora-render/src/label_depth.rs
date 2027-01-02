// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llhudnametag.cpp, newview/llhudnametag.h, newview/llhudtext.cpp,
//   newview/llhudtext.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The labels of the world (avatar name tags, floating texts) are hidden
//! by what the scene has in front of them: a wall cuts the name of someone
//! standing half behind it, and hides the names of those in the next room.
//!
//! Firestorm draws these labels in the world with the depth test
//! (LLHUDNameTag::render and LLHUDText::render in indra/newview:
//! `LLGLDepthTest gls_depth(GL_TRUE, GL_FALSE)`). Here the interface paints
//! them, as flat shapes on the layer that `ui_world` has drawn under the
//! HUD attachments, and egui's pipeline knows no depth. So the viewer marks
//! where in the world each label stands ([`world_label_at`]), and that part
//! of the interface is drawn by a pipeline of this module instead of
//! egui-wgpu's: the same vertices, textures and colours
//! (shaders/labels.wgsl), each fragment compared with the scene's depth at
//! its pixel. Nothing is read back and nothing is copied: the labels the
//! scene hides entirely cost their vertices, as before.
//!
//! Under temporal anti-aliasing (TAA, FSR, DLSS, MetalFX) the scene's depth
//! is jittered: each frame samples another place in each pixel. A wall,
//! with one edge, barely notices; foliage, where most pixels hold the edge
//! of a leaf, hid and showed a plate behind it from one frame to the next.
//! Firestorm, which does not jitter (FXAA, SMAA), keeps such a plate still.
//! So in a jittered frame the part of each pixel a label shows is kept for
//! the next ([`History`]) and accumulated as the scene's colour is
//! (`steady` in shaders/labels.wgsl). Without jitter the test is the
//! frame's own, as before.
//!
//! Frame generation shows a frame of its own between two real ones, made
//! from the scene before the labels (fg_labels.rs): the labels are drawn
//! on it again, each moved where that frame has it
//! ([`LabelDepth::render_moved`]), so that they move with the heads at the
//! rate frames are shown, not at the rate they are drawn. A label that
//! follows something ([`world_label_of`]: an avatar's tag, an object's
//! floating text) goes half way between where the last frame and this one
//! drew it, or the part of that way its place among several such frames
//! has it at ([`LabelDepth::render_moved_at`]), whatever moved it: the avatar walking, its point pulled toward
//! an eye that moves (our own tag, the camera following us). Any other is
//! moved by the camera alone, its point taken as still.

use crate::gpu_alloc::{Backoff, grow_upload_buffer};
use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};
use egui::epaint::{ClippedPrimitive, Primitive};
use glam::{Mat4, Vec2, Vec3};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

/// Where the shapes that follow stand in the world, None for nowhere; and
/// what they follow from frame to frame, when known ([`world_label_of`]).
struct At {
    at: Option<Vec3>,
    key: Option<u64>,
}

/// A guide segment has a different depth at each endpoint. Depth is linear
/// in screen space; its egui vertices retain that slope across the line.
struct Along(Vec3, Vec3);

/// What is painted for the world after this call (on the layer of
/// `ui::hud::world_painter`, before `end_world_labels`) stands at `at`: the
/// scene hides it wherever it is nearer to the camera than that point. None:
/// what follows is never hidden, like what precedes the first call.
pub fn world_label_at(ctx: &egui::Context, at: Option<Vec3>) {
    ctx.layer_painter(egui::LayerId::background()).add(egui::PaintCallback {
        rect: ctx.content_rect(),
        callback: Arc::new(At { at, key: None }),
    });
}

/// [`world_label_at`] for a label that follows something from frame to
/// frame, `key` telling it from the others (an avatar's name tag, an
/// object's floating text): frame generation's frame shows what is painted
/// after this call half way between where the last frame and this one drew
/// it, whatever moved it (the camera, the avatar, its point pulled toward
/// the eye). A label without a key is moved by the camera alone, its point
/// taken as still.
pub fn world_label_of<K: std::hash::Hash + ?Sized>(ctx: &egui::Context, at: Vec3, key: &K) {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    let key = BuildHasherDefault::<DefaultHasher>::default().hash_one(key);
    ctx.layer_painter(egui::LayerId::background()).add(egui::PaintCallback {
        rect: ctx.content_rect(),
        callback: Arc::new(At {
            at: Some(at),
            key: Some(key),
        }),
    });
}

pub fn world_line_at(ctx: &egui::Context, a: Vec3, b: Vec3) {
    ctx.layer_painter(egui::LayerId::background()).add(egui::PaintCallback {
        rect: ctx.content_rect(),
        callback: Arc::new(Along(a, b)),
    });
}

/// What a mark of [`world_label_at`], [`world_label_of`] or
/// [`world_line_at`] says: for the
/// tests of the overlays that set them, which cannot see the private marks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WorldMark {
    /// `world_label_at` or `world_label_of`: hidden behind the scene at
    /// that point, or never
    Label(Option<Vec3>),
    /// `world_line_at`: hidden along the segment between those ends
    Line(Vec3, Vec3),
}

/// The mark a paint callback carries, if it is one.
pub fn world_mark(callback: &egui::PaintCallback) -> Option<WorldMark> {
    if let Some(At { at, .. }) = callback.callback.downcast_ref::<At>() {
        Some(WorldMark::Label(*at))
    } else {
        callback.callback.downcast_ref::<Along>().map(|Along(a, b)| WorldMark::Line(*a, *b))
    }
}

/// Minimum clip-space W for the world's overlay lines and build handles.
pub const WORLD_OVERLAY_NEAR_W: f32 = 0.02;

/// Clip the stroke and its depth endpoints at the same near plane.
pub fn clip_world_line(a: glam::Vec4, b: glam::Vec4) -> Option<[glam::Vec4; 2]> {
    if !a.is_finite() || !b.is_finite() || (a.w < WORLD_OVERLAY_NEAR_W && b.w < WORLD_OVERLAY_NEAR_W) {
        return None;
    }
    let cut = |p: glam::Vec4, q: glam::Vec4| {
        let (p, q) = (p.as_dvec4(), q.as_dvec4());
        p.lerp(q, (f64::from(WORLD_OVERLAY_NEAR_W) - p.w) / (q.w - p.w)).as_vec4()
    };
    Some(if a.w < WORLD_OVERLAY_NEAR_W {
        [cut(a, b), b]
    } else if b.w < WORLD_OVERLAY_NEAR_W {
        [a, cut(b, a)]
    } else {
        [a, b]
    })
}

fn line_plane(a: Vec3, b: Vec3, view: &LabelView) -> Option<[Vec3; 2]> {
    let ends = clip_world_line(view.view_proj * a.extend(1.0), view.view_proj * b.extend(1.0))?;
    Some(ends.map(|c| {
        Vec3::new(
            (c.x / c.w * 0.5 + 0.5) * view.size[0] as f32 / view.pixels_per_point,
            (0.5 - c.y / c.w * 0.5) * view.size[1] as f32 / view.pixels_per_point,
            c.z / c.w,
        )
    }))
}

fn depth_along(line: [Vec3; 2], at: egui::Pos2) -> f32 {
    // Long move axes can span the camera plane. Keep the screen-space ratio
    // precise until the vertex depth (inverse distance) has been interpolated.
    let [a, b] = line.map(|p| p.as_dvec3());
    let d = b.truncate() - a.truncate();
    let t = if d.length_squared() > 1e-8 {
        ((glam::DVec2::new(at.x.into(), at.y.into()) - a.truncate()).dot(d) / d.length_squared()).clamp(0.0, 1.0)
    } else {
        0.5
    };
    (a.z + (b.z - a.z) * t) as f32
}

#[cfg(test)]
#[test]
fn beacon_line_depth_tracks_both_ends_and_clips_the_near_plane() {
    let view = LabelView {
        view_proj: glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.0, 0.1),
        pixels_per_point: 1.5,
        size: [900, 900],
        jitter: Vec2::ZERO,
        steady: None,
        to_last: Mat4::IDENTITY,
        frame: 1,
        cut: false,
    };
    let a = Vec3::new(-1.0, 0.0, -2.0);
    let b = Vec3::new(1.0, 0.0, -10.0);
    let [pa, pb] = line_plane(a, b, &view).unwrap();
    assert!((depth_along([pa, pb], egui::pos2(pa.x, pa.y)) - 0.05).abs() < 1e-6);
    assert!((depth_along([pa, pb], egui::pos2(pb.x, pb.y)) - 0.01).abs() < 1e-6);
    let mid = (pa + pb) * 0.5;
    assert!((depth_along([pa, pb], egui::pos2(mid.x, mid.y)) - 0.03).abs() < 1e-6);
    assert!(
        line_plane(a, Vec3::new(0.0, 0.0, 1.0), &view)
            .unwrap()
            .into_iter()
            .all(Vec3::is_finite)
    );
    assert!(line_plane(Vec3::Z, Vec3::Z * 2.0, &view).is_none());
}

#[cfg(test)]
#[test]
fn move_guide_depth_stays_accurate_across_the_camera_plane_in_both_directions() {
    let view = LabelView {
        view_proj: glam::camera::rh::proj::directx::perspective_infinite_reverse(std::f32::consts::FRAC_PI_2, 1.0, 0.1),
        pixels_per_point: 1.5,
        size: [900, 900],
        jitter: Vec2::ZERO,
        steady: None,
        to_last: Mat4::IDENTITY,
        frame: 1,
        cut: false,
    };
    let pivot = Vec3::new(1.0, 0.0, -5.0);
    let a = pivot + Vec3::Z * 256.0;
    let b = pivot - Vec3::Z * 256.0;
    for (first, last) in [(a, b), (b, a)] {
        let line = line_plane(first, last, &view).expect("part of the guide is in view");
        for distance in [2.0, 8.0, 32.0, 128.0, 256.0] {
            let world = Vec3::new(1.0, 0.0, -distance);
            let c = view.view_proj * world.extend(1.0);
            let at = egui::pos2(300.0 * (1.0 + c.x / c.w), 300.0);
            let actual = depth_along(line, at);
            let expected = 0.1 / distance;
            assert!((actual - expected).abs() < 1e-7, "at {distance} m: {actual} vs {expected}");
        }
    }
}

/// Depth of what is never hidden: nearer than the near plane (reverse-Z).
const NEVER_HIDDEN: f32 = 2.0;

/// A vertex of egui with the depth its label stands at.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct Vertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [u8; 4],
    depth: f32,
    /// Where it stands on frame generation's frame, from where it is
    /// drawn, in pixels (y down): half its way back ([`Back`]), or the part
    /// of it where that frame stands ([`LabelDepth::render_moved_at`]).
    shift: [f32; 2],
}

/// Where a point drawn this frame at `ndc` (clip space without the
/// jitter, divided) stands on the frame frame generation makes half way
/// between the last frame and this one, the camera alone moving: half its
/// [`way_back`].
pub(crate) fn half_way_back(to_last: Mat4, ndc: Vec3, size: [u32; 2]) -> Vec2 {
    way_back(to_last, ndc, size) * 0.5
}

/// The way back of a point drawn this frame at `ndc` to its place in the
/// last frame, the camera alone moving (`to_last`: this frame's clip space
/// to the last frame's, renderer.rs `camera_reproj`), in pixels of a surface
/// of `size` (y down). Zero where the last frame's camera had it behind it.
fn way_back(to_last: Mat4, ndc: Vec3, size: [u32; 2]) -> Vec2 {
    let was = to_last * ndc.extend(1.0);
    if !was.is_finite() || was.w <= 1e-6 {
        return Vec2::ZERO;
    }
    let back = Vec2::new(was.x, was.y) / was.w - Vec2::new(ndc.x, ndc.y);
    let shift = Vec2::new(back.x * 0.5 * size[0] as f32, -back.y * 0.5 * size[1] as f32);
    if shift.is_finite() { shift } else { Vec2::ZERO }
}

/// The way from where this frame draws a label back to where the last one
/// had it, in pixels (y down).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Back(Vec2);

impl Back {
    /// Where frame generation's frame has it, `part` of the way back, in
    /// whole pixels ([`label_back`]).
    fn at(self, part: f32) -> Vec2 {
        (self.0 * part).round()
    }
}

/// The part of the way back to the last frame at which the `nth` (from 1) of
/// `count` frames generated between the two stands: a half for the only one.
fn part_back((nth, count): (u32, u32)) -> f32 {
    1.0 - nth as f32 / (count + 1) as f32
}

/// The instance `vs_moved` (shaders/labels.wgsl) reads the same from.
fn instance_of((nth, count): (u32, u32)) -> u32 {
    (count - 1) * 8 + nth - 1
}

/// Half the way back of a label that stands at `at` ([`label_back`]).
#[cfg(test)]
fn label_shift(at: Vec3, view: &LabelView) -> Vec2 {
    label_back(at, view).at(0.5)
}

/// [`way_back`] for a label that stands at `at`, the whole label
/// moved by its point's shift in whole pixels: egui lays the text of a
/// label on whole pixels, and a fraction of a pixel more would blur it on
/// the generated frames alone (each frame shown a little sharper or softer
/// than the next). Zero for a point behind the camera (not on screen).
fn label_back(at: Vec3, view: &LabelView) -> Back {
    let clip = view.view_proj * at.extend(1.0);
    let way = if clip.is_finite() && clip.w > 1e-6 {
        way_back(view.to_last, clip.truncate() / clip.w, view.size)
    } else {
        Vec2::ZERO
    };
    Back(way)
}

/// A label that moved farther than this part of the surface's larger side
/// between two frames did not move: it jumped (a teleport within the
/// region, an avatar that sat down far away, another label taking its key).
/// Frame generation's frame then shows it where this frame has it.
const LABEL_JUMP: f32 = 0.125;

/// The way of a keyed label from where this frame draws it (`now`, in
/// pixels, y down) back to where the last frame drew it (`was`), in whole
/// pixels as [`label_back`]. Zero after a jump ([`LABEL_JUMP`]).
fn keyed_back(was: Vec2, now: Vec2, size: [u32; 2]) -> Back {
    let way = was - now;
    let jump = size[0].max(size[1]) as f32 * LABEL_JUMP;
    let jumped = !way.is_finite() || way.length() > jump;
    Back(if jumped { Vec2::ZERO } else { way })
}

/// The keyed labels' places, this frame's and the last frame's: each label
/// known by its key and, for labels sharing one (a speaker's chat bubbles),
/// its rank among them in the frame.
#[derive(Default)]
struct Places {
    last: HashMap<(u64, u32), Vec2>,
    now: HashMap<(u64, u32), Vec2>,
    ranks: HashMap<u64, u32>,
    /// The frame whose places `now` holds.
    frame: Option<u64>,
    /// `last` holds the frame just before this one, with no cut between.
    usable: bool,
    /// The labels collected this frame that move, keyed or not: their
    /// vertices and their way back. `Vertex::shift` is half of it, in whole
    /// pixels; the other places are for several frames generated between two
    /// ([`moved_to`]). One entry a label, not a vertex: this is done at
    /// every frame, with or without frame generation.
    backs: Vec<(Range<usize>, Back)>,
}

impl Places {
    /// Frame `frame` begins: the last frame's places are kept for it, unless
    /// it was not the frame just before or the view was cut (`cut`: a
    /// teleport, a camera jump, the scene moved as a whole).
    fn begin(&mut self, frame: u64, cut: bool) {
        std::mem::swap(&mut self.last, &mut self.now);
        self.now.clear();
        self.ranks.clear();
        self.usable = !cut && self.frame.is_some_and(|last| last.wrapping_add(1) == frame);
        self.frame = Some(frame);
    }

    /// The label of these `vertices` goes this way `back`.
    fn moves(&mut self, vertices: Range<usize>, back: Back) {
        if back != Back::default() && !vertices.is_empty() {
            self.backs.push((vertices, back));
        }
    }

    /// The label keyed `key` is drawn around `now` this frame (pixels, y
    /// down; None: nothing of it): kept for the next, and its way back to
    /// the last frame ([`keyed_back`]); zero when that frame had no such
    /// label or did not count.
    fn back(&mut self, key: u64, now: Option<Vec2>, size: [u32; 2]) -> Back {
        let rank = self.ranks.entry(key).or_insert(0);
        let id = (key, *rank);
        *rank += 1;
        let Some(now) = now.filter(|now| now.is_finite()) else {
            return Back::default();
        };
        self.now.insert(id, now);
        match self.last.get(&id) {
            Some(&was) if self.usable => keyed_back(was, now, size),
            _ => Back::default(),
        }
    }
}

/// A keyed label's `vertices`, all collected: they move together by its
/// [`Places::back`] (returned), from its foot, the middle of the bottom of what they
/// cover on the surface. What the frame drew, not where its point projects:
/// a tag stands on its avatar's root and head
/// (`ui::hud::Projector::project_name_tag`), and its foot is where it stands
/// on screen. A tag, a floating text and a chat bubble grow upward from
/// their foot (a line more, a bubble under the tag): what grows does not
/// move it.
fn move_keyed(key: u64, vertices: &mut [Vertex], view: &LabelView, places: &mut Places) -> Back {
    let (lo, hi) = vertices.iter().fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(lo, hi), v| {
        let p = Vec2::from(v.pos);
        (lo.min(p), hi.max(p))
    });
    let foot = Vec2::new((lo.x + hi.x) * 0.5, hi.y);
    let now = (!vertices.is_empty()).then(|| foot * view.pixels_per_point);
    let back = places.back(key, now, view.size);
    let shift = back.at(0.5).to_array();
    for v in vertices {
        v.shift = shift;
    }
    back
}

/// [`half_way_back`] for a vertex of a line drawn in the world (`depth` at
/// its point, [`Along`]): each end moves by its own point's, unrounded
/// (a line has no text, and its rounded ends would bend its feathering).
fn vertex_shift(pos: egui::Pos2, depth: f32, view: &LabelView) -> Vec2 {
    let [w, h] = view.size.map(|side| side.max(1) as f32);
    let px = Vec2::new(pos.x, pos.y) * view.pixels_per_point;
    let ndc = Vec3::new(px.x / w * 2.0 - 1.0, 1.0 - px.y / h * 2.0, depth);
    half_way_back(view.to_last, ndc, view.size)
}

/// `vertices` as the generated frame that stands `part` of the way back to
/// the last frame has them ([`part_back`]), into `moved`. The labels go by
/// their `backs`; a line's vertices are not in there, and their shift, half
/// their way unrounded, gives it back whole.
fn moved_to(part: f32, vertices: &[Vertex], backs: &[(Range<usize>, Back)], moved: &mut Vec<Vertex>) {
    moved.clear();
    moved.extend(vertices.iter().map(|v| Vertex {
        shift: v.shift.map(|half| half * 2.0 * part),
        ..*v
    }));
    for (label, back) in backs {
        let shift = back.at(part).to_array();
        for v in &mut moved[label.clone()] {
            v.shift = shift;
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Locals {
    screen_size: [f32; 2],
    screen_px: [f32; 2],
    jitter: [f32; 2],
    dithering: u32,
    /// 1 when the history holds the last frame's parts.
    history: u32,
    /// [`LabelView::to_last`].
    reproj: [[f32; 4]; 4],
    /// [`SceneMotion::by_normal`], as 1 or 0.
    motion_by_normal: u32,
    _pad: [u32; 3],
}

/// The scene's motion this frame, for the labels drawn again on frame
/// generation's frame ([`LabelDepth::render_moved`]).
pub(crate) struct SceneMotion<'a> {
    /// The prepass's normals and motion, at the depth's size (renderer.rs
    /// `motion_view`).
    pub view: &'a wgpu::TextureView,
    /// Its readers tell a drawn pixel by its normal (renderer.rs
    /// `drawn_by_normal`).
    pub by_normal: bool,
}

/// What a jittered frame needs to steady the labels over the frames.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Steady {
    /// The renderer's frame number: one more at each frame.
    pub frame: u64,
    /// The last frame showed another view (a teleport, a camera cut, the
    /// temporal history dropped): its parts are not read.
    pub reset: bool,
}

/// The part of each pixel the labels showed over the last frames: two
/// targets of the surface's size, one read while the other is written.
struct History {
    size: [u32; 2],
    views: [wgpu::TextureView; 2],
    /// `reads[i]` reads `views[i]`.
    reads: [wgpu::BindGroup; 2],
    /// The one this frame writes; the other holds the last frame's.
    write: usize,
    /// The frame that wrote the other one.
    written: Option<u64>,
}

const HISTORY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

/// The history takes a label's part over what is there by the fragment's
/// alpha (`history_out` in labels.wgsl): 1 for a label the scene can hide,
/// which replaces it; 0 for one that stands nowhere (the highlighted text,
/// drawn over the plates), which leaves the plate's part under it as it was.
/// The target has no alpha of its own: the alpha factor is not used.
const HISTORY_BLEND: wgpu::BlendState = wgpu::BlendState::ALPHA_BLENDING;

/// Whether the history the frame `frame` reads holds the frame just before
/// it: written by the last frame, and no cut since.
fn history_holds_last_frame(written: Option<u64>, frame: u64, reset: bool) -> bool {
    !reset && written.is_some_and(|w| w.wrapping_add(1) == frame)
}

/// One mesh of the labels: its clip in pixels, texture and indices.
#[derive(Clone, Debug, PartialEq)]
struct Draw {
    /// x, y, width, height.
    scissor: [u32; 4],
    /// The clip on frame generation's frame ([`moved_scissor`]); None:
    /// nothing of it is on that frame.
    moved: Option<[u32; 4]>,
    texture: egui::TextureId,
    indices: Range<u32>,
    base_vertex: i32,
    /// Its vertices, in the collected list.
    vertices: Range<usize>,
    /// The label its first mesh belongs to: one more at each mark.
    label: u32,
}

/// The camera and the surface of a frame.
#[derive(Clone, Copy)]
pub(crate) struct LabelView {
    /// Without the jitter of temporal anti-aliasing: the labels do not shake.
    pub view_proj: Mat4,
    pub pixels_per_point: f32,
    pub size: [u32; 2],
    /// From a pixel of the surface to where the scene's depth has it.
    pub jitter: Vec2,
    /// Some while the scene's depth is jittered.
    pub steady: Option<Steady>,
    /// This frame's clip space, without the jitter, to the last frame's
    /// (renderer.rs `camera_reproj`, the identity after a cut): where frame
    /// generation's frame has each label without a key ([`way_back`]).
    pub to_last: Mat4,
    /// The renderer's frame number: one more at each frame.
    pub frame: u64,
    /// The last frame showed another view (a teleport, a camera jump, the
    /// scene moved as a whole): the keyed labels' last places do not count.
    pub cut: bool,
}

/// `clip` in whole pixels of a surface of `size`, as egui-wgpu's
/// `ScissorRect`; None when nothing of it is on the surface.
fn scissor(clip: egui::Rect, pixels_per_point: f32, size: [u32; 2]) -> Option<[u32; 4]> {
    let px = |v: f32, limit: u32| ((v * pixels_per_point).round().max(0.0) as u32).min(limit);
    let (x0, y0) = (px(clip.min.x, size[0]), px(clip.min.y, size[1]));
    let (x1, y1) = (px(clip.max.x, size[0]), px(clip.max.y, size[1]));
    (x1 > x0 && y1 > y0).then(|| [x0, y0, x1 - x0, y1 - y0])
}

/// `scissor` on frame generation's frame, for a draw whose `vertices` are
/// moved there by their `shift` (pixels of a surface of `size`). A local
/// clip moves with what it clips: a plate changing size cross-fades its two
/// faces inside the plate (`ui::nameplate::paint`), and a clip left where
/// the real frame has it would cut them at the plate's old edge. An edge on
/// the surface's own stays there: egui cuts a painter's clip to its
/// parent's, the screen, so the plate may go on beyond it (a clip over the
/// whole surface stays whole). A draw holds one label when its clip is
/// local (`collect`); one whose vertices still move apart (a line drawn in
/// the world, each end by its own point) has no one place to move its clip
/// to, and keeps it where the real frame has it. None when nothing of it is
/// on the surface.
fn moved_scissor(scissor: [u32; 4], vertices: &[Vertex], size: [u32; 2]) -> Option<[u32; 4]> {
    let Some(first) = vertices.first() else {
        return Some(scissor);
    };
    if vertices.iter().any(|v| v.shift != first.shift) {
        return Some(scissor);
    }
    let [dx, dy] = first.shift.map(|s| s.round() as i64);
    let [x, y, w, h] = scissor.map(i64::from);
    let [sw, sh] = size.map(i64::from);
    // (`edge` on the surface's own `open` edge stays there)
    let moved = |edge: i64, d: i64, side: i64, open: i64| {
        if edge == open { open } else { (edge + d).clamp(0, side) }
    };
    let (x0, y0) = (moved(x, dx, sw, 0), moved(y, dy, sh, 0));
    let (x1, y1) = (moved(x + w, dx, sw, sw), moved(y + h, dy, sh, sh));
    (x1 > x0 && y1 > y0).then(|| [x0, y0, x1 - x0, y1 - y0].map(|v| v as u32))
}

/// The meshes of `primitives` (what the interface painted for the world)
/// with the depth of the mark that precedes each, appended to `vertices`,
/// `indices` and `draws`. The primitives are left empty: egui-wgpu neither
/// uploads nor draws them, and their count does not change.
fn collect(
    primitives: &mut [ClippedPrimitive],
    view: &LabelView,
    places: &mut Places,
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    draws: &mut Vec<Draw>,
) {
    let mut depth = NEVER_HIDDEN;
    // (what stands nowhere is not moved: drawn where it is, as before)
    let mut back = Back::default();
    let mut along = None;
    places.backs.clear();
    // the keyed label being collected: its key and its first vertex, moved
    // once all of it is in (`move_keyed`)
    let mut keyed: Option<(u64, usize)> = None;
    // the label being collected, one more at each mark
    let mut label = 0u32;
    let whole = [0, 0, view.size[0], view.size[1]];
    for p in primitives {
        match &p.primitive {
            Primitive::Callback(c) => {
                let mark = c.callback.downcast_ref::<At>();
                let line = c.callback.downcast_ref::<Along>();
                if mark.is_some() || line.is_some() {
                    label = label.wrapping_add(1);
                }
                if (mark.is_some() || line.is_some())
                    && let Some((key, first)) = keyed.take()
                {
                    let back = move_keyed(key, &mut vertices[first..], view, places);
                    places.moves(first..vertices.len(), back);
                }
                if let Some(&At { at, key }) = mark {
                    along = None;
                    // (behind the camera: its label is not on screen)
                    let clip = at.map(|at| view.view_proj * at.extend(1.0)).filter(|clip| clip.w > 1e-6);
                    depth = clip.map_or(NEVER_HIDDEN, |clip| clip.z / clip.w);
                    back = match (at, key) {
                        (Some(_), Some(key)) if clip.is_some() => {
                            keyed = Some((key, vertices.len()));
                            Back::default()
                        }
                        (Some(at), None) => label_back(at, view),
                        _ => Back::default(),
                    };
                } else if let Some(Along(a, b)) = line {
                    along = line_plane(*a, *b, view);
                }
            }
            Primitive::Mesh(mesh) => {
                if let Some(scissor) = scissor(p.clip_rect, view.pixels_per_point, view.size).filter(|_| !mesh.indices.is_empty()) {
                    let (first_vertex, first_index) = (vertices.len(), indices.len());
                    let label_shift = back.at(0.5);
                    vertices.extend(mesh.vertices.iter().map(|v| {
                        let (depth, shift) = match along {
                            Some(line) => {
                                let depth = depth_along(line, v.pos);
                                (depth, vertex_shift(v.pos, depth, view))
                            }
                            None => (depth, label_shift),
                        };
                        Vertex {
                            pos: [v.pos.x, v.pos.y],
                            uv: [v.uv.x, v.uv.y],
                            color: v.color.to_array(),
                            depth,
                            shift: shift.to_array(),
                        }
                    }));
                    if along.is_none() {
                        places.moves(first_vertex..vertices.len(), back);
                    }
                    // The marks keep the labels in meshes of their own.
                    // Here the depth is in the vertices: what follows a mesh
                    // with the same texture and clip joins its draw (the far
                    // names of a crowd, one after the other). A local clip
                    // joins one label's meshes only: frame generation's frame
                    // moves it with them (`moved_scissor`).
                    let joins =
                        |d: &&mut Draw| d.texture == mesh.texture_id && d.scissor == scissor && (scissor == whole || d.label == label);
                    match draws.last_mut().filter(joins) {
                        Some(draw) => {
                            let offset = (first_vertex as i32 - draw.base_vertex) as u32;
                            indices.extend(mesh.indices.iter().map(|i| i + offset));
                            draw.indices.end = indices.len() as u32;
                            draw.vertices.end = vertices.len();
                        }
                        None => {
                            indices.extend_from_slice(&mesh.indices);
                            draws.push(Draw {
                                scissor,
                                moved: Some(scissor),
                                texture: mesh.texture_id,
                                indices: first_index as u32..indices.len() as u32,
                                base_vertex: first_vertex as i32,
                                vertices: first_vertex..vertices.len(),
                                label,
                            });
                        }
                    }
                }
            }
        }
        // An empty mesh must not reach egui-wgpu's draw (it binds the index
        // range of every mesh inside its clip): an empty clip only advances
        // its buffers.
        p.primitive = Primitive::Mesh(egui::Mesh::default());
        p.clip_rect = egui::Rect::NOTHING;
    }
    if let Some((key, first)) = keyed {
        let back = move_keyed(key, &mut vertices[first..], view, places);
        places.moves(first..vertices.len(), back);
    }
    // (every shift is known once all is in)
    for draw in draws.iter_mut() {
        draw.moved = moved_scissor(draw.scissor, &vertices[draw.vertices.clone()], view.size);
    }
}

pub(crate) struct LabelDepth {
    pipeline: wgpu::RenderPipeline,
    /// The pipeline of a jittered frame (`fs_steady_*`), which also writes
    /// the part shown into the history.
    steady_pipeline: wgpu::RenderPipeline,
    /// The labels again on frame generation's frame, each moved to that
    /// frame's moment ([`Self::render_moved`]): without and with the
    /// history, which they read as this frame's pass did and do not write.
    /// Made at their first use: most sessions never generate a frame.
    moved: Option<Moved>,
    /// What the moved pipelines are made from.
    module: wgpu::ShaderModule,
    texture_layout: wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    /// The history this frame's pass read, for [`Self::render_moved`]: the
    /// index of its view, None when the frame took its own test.
    moved_history: Option<usize>,
    /// Where the keyed labels stood in this frame and the last one.
    places: Places,
    layout: wgpu::BindGroupLayout,
    history_layout: wgpu::BindGroupLayout,
    /// Made while the scene's depth is jittered, let go once it is not.
    history: Option<History>,
    /// A history the card refused is tried again later; meanwhile the
    /// labels take the frame's own test.
    history_backoff: Backoff,
    /// The frame number this frame steadies with its history.
    steady_frame: Option<u64>,
    locals: wgpu::Buffer,
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    vertex_backoff: Backoff,
    index_backoff: Backoff,
    /// This frame's meshes; the vectors keep their memory.
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    draws: Vec<Draw>,
    /// The surface's size, as the last `prepare` had it.
    size: [u32; 2],
    /// Several frames generated between two: each one's vertices, one after
    /// the other ([`Self::render_moved_at`]).
    moved_buffer: wgpu::Buffer,
    moved_backoff: Backoff,
    moved_vertices: Vec<Vertex>,
    /// Locals and the scene's depth: made again when that depth is (a
    /// resize, another anti-aliasing).
    bind_group: Option<(wgpu::TextureView, wgpu::BindGroup)>,
    /// This frame's scene motion ([`SceneMotion::view`]), for
    /// [`Self::render_moved`].
    motion: Option<wgpu::TextureView>,
    /// False with AURORA_LABEL_OCCLUSION=0: egui-wgpu draws the labels over
    /// the scene, as before.
    enabled: bool,
    /// False with AURORA_LABEL_STEADY=0: each frame's own test under
    /// temporal anti-aliasing too, as before (to compare).
    steady_enabled: bool,
}

/// Without this module, egui-wgpu draws the labels itself: the marks of
/// where they stand are not its callbacks, and leave no trace.
pub(crate) fn skip(primitives: &mut [ClippedPrimitive]) {
    for p in primitives {
        if matches!(&p.primitive, Primitive::Callback(c) if c.callback.is::<At>() || c.callback.is::<Along>()) {
            // (an empty mesh must have an empty clip, see `collect`)
            p.primitive = Primitive::Mesh(egui::Mesh::default());
            p.clip_rect = egui::Rect::NOTHING;
        }
    }
}

/// [`LabelDepth::render_moved`]'s pipelines (`fs_moved_*`).
struct Moved {
    pipeline: wgpu::RenderPipeline,
    steady_pipeline: wgpu::RenderPipeline,
    /// [`LabelDepth::layout`]'s entries, then the scene's motion.
    layout: wgpu::BindGroupLayout,
    /// A texel without motion, for a frame that drew none: what hides the
    /// labels then moves with the camera.
    still: wgpu::TextureView,
    /// The locals, the scene's depth and its motion: made again when one of
    /// the two is ([`LabelDepth::prepare`] drops it).
    group: Option<([wgpu::TextureView; 2], wgpu::BindGroup)>,
}

/// The labels' vertices, as [`Vertex`] lays them out.
const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 5] =
    wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Uint32, 3 => Float32, 4 => Float32x2];

/// What every pass of the labels reads of the frame: the locals and the
/// scene's depth.
const FRAME_ENTRIES: [wgpu::BindGroupLayoutEntry; 2] = [
    wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    },
    wgpu::BindGroupLayoutEntry {
        binding: 1,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    },
];

/// The scene's motion, after [`FRAME_ENTRIES`] in the moved pipelines'.
const MOTION_ENTRY: wgpu::BindGroupLayoutEntry = wgpu::BindGroupLayoutEntry {
    binding: 2,
    visibility: wgpu::ShaderStages::FRAGMENT,
    ty: wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: false },
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
    },
    count: None,
};

/// The entry points' name for a surface of `format`: egui's colours are in
/// gamma space, written as they are or turned linear for an sRGB target.
fn framebuffer(format: wgpu::TextureFormat) -> &'static str {
    if format.is_srgb() {
        "linear_framebuffer"
    } else {
        "gamma_framebuffer"
    }
}

/// The surface's target: egui's blend, premultiplied alpha.
fn surface_target(format: wgpu::TextureFormat) -> wgpu::ColorTargetState {
    wgpu::ColorTargetState {
        format,
        blend: Some(wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        }),
        write_mask: wgpu::ColorWrites::ALL,
    }
}

/// A pipeline of the labels' shader: its vertex and fragment `entries`.
fn label_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    label: &str,
    groups: &[Option<&wgpu::BindGroupLayout>],
    entries: (&str, &str),
    targets: &[Option<wgpu::ColorTargetState>],
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: groups,
        immediate_size: 0,
    });
    device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(entries.0),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &VERTEX_ATTRIBUTES,
            })],
            compilation_options: Default::default(),
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entries.1),
            targets,
            compilation_options: Default::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn buffer(device: &wgpu::Device, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl LabelDepth {
    /// `format`: the surface the interface is drawn on.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> LabelDepth {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("labels"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/labels.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("labels"),
            entries: &FRAME_ENTRIES,
        });
        // The textures are egui-wgpu's, with their bind groups
        // (`egui_wgpu::Renderer::texture`): this layout is the one it makes
        // them with, entry for entry, which is what makes them fit here.
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("labels texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // the texture's flags (egui 0.37: filter and wrap mode, read
                // only by egui's own shader when its filtering is predictable)
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(16),
                    },
                    count: None,
                },
            ],
        });
        // the last frame's parts, read by the steady entry points only
        let history_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("labels history"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pipeline = label_pipeline(
            device,
            &module,
            "labels",
            &[Some(&layout), Some(&texture_layout)],
            ("vs_main", &format!("fs_main_{}", framebuffer(format))),
            &[Some(surface_target(format))],
        );
        let steady_pipeline = label_pipeline(
            device,
            &module,
            "labels steady",
            &[Some(&layout), Some(&texture_layout), Some(&history_layout)],
            ("vs_main", &format!("fs_steady_{}", framebuffer(format))),
            &[
                Some(surface_target(format)),
                Some(wgpu::ColorTargetState {
                    format: HISTORY_FORMAT,
                    blend: Some(HISTORY_BLEND),
                    write_mask: wgpu::ColorWrites::ALL,
                }),
            ],
        );
        LabelDepth {
            pipeline,
            steady_pipeline,
            moved: None,
            module,
            texture_layout,
            format,
            moved_history: None,
            places: Places::default(),
            layout,
            history_layout,
            history: None,
            history_backoff: Backoff::default(),
            steady_frame: None,
            locals: buffer(
                device,
                "labels locals",
                std::mem::size_of::<Locals>() as u64,
                wgpu::BufferUsages::UNIFORM,
            ),
            vertex_buffer: buffer(device, "labels vertices", 64 * 1024, wgpu::BufferUsages::VERTEX),
            index_buffer: buffer(device, "labels indices", 16 * 1024, wgpu::BufferUsages::INDEX),
            vertex_backoff: Backoff::default(),
            index_backoff: Backoff::default(),
            vertices: Vec::new(),
            indices: Vec::new(),
            draws: Vec::new(),
            size: [0; 2],
            moved_buffer: buffer(device, "labels moved vertices", 4, wgpu::BufferUsages::VERTEX),
            moved_backoff: Backoff::default(),
            moved_vertices: Vec::new(),
            bind_group: None,
            motion: None,
            enabled: !std::env::var("AURORA_LABEL_OCCLUSION").is_ok_and(|v| v.trim() == "0"),
            steady_enabled: !std::env::var("AURORA_LABEL_STEADY").is_ok_and(|v| v.trim() == "0"),
        }
    }

    /// Whether the labels are this module's to draw ([`Self::prepare`],
    /// [`Self::render`]); otherwise they stay egui-wgpu's, after [`skip`].
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Take `primitives` (what the interface painted for the world, its
    /// glass already turned into meshes) out of egui-wgpu's hands and get
    /// them ready for [`Self::render`], against `depth` (the scene's, of
    /// this frame), and for [`Self::render_moved`], against its `motion`
    /// too. Before `egui_wgpu::Renderer::update_buffers`.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        depth: &wgpu::TextureView,
        motion: Option<SceneMotion>,
        primitives: &mut [ClippedPrimitive],
        view: &LabelView,
    ) {
        self.vertices.clear();
        self.indices.clear();
        self.draws.clear();
        self.steady_frame = None;
        self.moved_history = None;
        let motion_by_normal = motion.as_ref().is_some_and(|m| m.by_normal);
        self.motion = motion.map(|m| m.view.clone());
        if let Some(moved) = &mut self.moved {
            // (let go at once: it would keep the old targets' memory)
            let motion = self.motion.as_ref().unwrap_or(&moved.still);
            moved.group.take_if(|([d, m], _)| d != depth || m != motion);
        }
        let steady = view.steady.filter(|_| self.steady_enabled);
        if steady.is_none() {
            // no jitter (none, FXAA, SMAA, MSAA): the frame's own test
            self.history = None;
        }
        self.size = view.size;
        self.places.begin(view.frame, view.cut);
        collect(
            primitives,
            view,
            &mut self.places,
            &mut self.vertices,
            &mut self.indices,
            &mut self.draws,
        );
        if self.draws.is_empty() {
            return;
        }
        let (vertices, indices): (&[u8], &[u8]) = (bytemuck::cast_slice(&self.vertices), bytemuck::cast_slice(&self.indices));
        if !grow_upload_buffer(
            device,
            &mut self.vertex_buffer,
            &mut self.vertex_backoff,
            "labels vertices",
            vertices.len() as u64,
        ) || !grow_upload_buffer(
            device,
            &mut self.index_buffer,
            &mut self.index_backoff,
            "labels indices",
            indices.len() as u64,
        ) {
            // These meshes have already left egui's list. Omit this
            // frame's labels while their uploads cannot fit, rather than
            // writing or drawing beyond the retained valid buffers.
            self.draws.clear();
            return;
        }
        queue.write_buffer(&self.vertex_buffer, 0, vertices);
        queue.write_buffer(&self.index_buffer, 0, indices);
        let mut history = false;
        if let Some(steady) = steady
            && self.make_history(device, view.size)
            && let Some(made) = &self.history
        {
            history = history_holds_last_frame(made.written, steady.frame, steady.reset);
            self.steady_frame = Some(steady.frame);
        }
        let [w, h] = view.size.map(|side| side.max(1) as f32);
        let locals = Locals {
            screen_size: [w / view.pixels_per_point, h / view.pixels_per_point],
            screen_px: [w, h],
            jitter: view.jitter.to_array(),
            // as `egui_wgpu::RendererOptions::default`
            dithering: 1,
            history: u32::from(history),
            reproj: view.to_last.to_cols_array_2d(),
            motion_by_normal: u32::from(motion_by_normal),
            _pad: [0; 3],
        };
        queue.write_buffer(&self.locals, 0, bytemuck::bytes_of(&locals));
        if !self.bind_group.as_ref().is_some_and(|(of, _)| of == depth) {
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("labels"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.locals.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(depth),
                    },
                ],
            });
            self.bind_group = Some((depth.clone(), bind_group));
        }
    }

    /// The history at the surface's `size`, made if needed: false while the
    /// card refuses it (the frame takes its own test).
    fn make_history(&mut self, device: &wgpu::Device, size: [u32; 2]) -> bool {
        if self.history.as_ref().is_some_and(|h| h.size == size) {
            return true;
        }
        self.history = None;
        let now = std::time::Instant::now();
        if !self.history_backoff.ready(now) {
            return false;
        }
        let [width, height] = size.map(|side| side.max(1));
        let desc = wgpu::TextureDescriptor {
            label: Some("labels history"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HISTORY_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        let bytes = u64::from(width) * u64::from(height);
        let make = || crate::gpu_alloc::try_texture(device, &desc, &Default::default(), bytes, false).map(|(_, view)| view);
        let views = match (make(), make()) {
            (Ok(a), Ok(b)) => [a, b],
            (Err(e), _) | (_, Err(e)) => {
                log::warn!("labels history ({width} x {height}): refused by the card, the labels take each frame's test for now: {e}");
                self.history_backoff.failed_try(now);
                return false;
            }
        };
        self.history_backoff.succeeded();
        let reads = views.each_ref().map(|view| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("labels history"),
                layout: &self.history_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                }],
            })
        });
        self.history = Some(History {
            size,
            views,
            reads,
            write: 0,
            written: None,
        });
        true
    }

    /// Whether the frame prepared has labels to draw.
    pub fn any(&self) -> bool {
        !self.draws.is_empty()
    }

    /// Draw the labels prepared over `surface`, in order, with the textures
    /// of `egui`; in a jittered frame, keep the part each pixel showed for
    /// the next.
    pub fn render(&mut self, encoder: &mut wgpu::CommandEncoder, surface: &wgpu::TextureView, egui: &egui_wgpu::Renderer) {
        let Some((_, bind_group)) = self.bind_group.as_ref().filter(|_| self.any()) else {
            return;
        };
        let steady = self.steady_frame.and(self.history.as_ref());
        let mut attachments = vec![Some(wgpu::RenderPassColorAttachment {
            view: surface,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        })];
        if let Some(history) = steady {
            attachments.push(Some(wgpu::RenderPassColorAttachment {
                view: &history.views[history.write],
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    // (0: no label drawn there)
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            }));
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("world labels"),
            color_attachments: &attachments,
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        match steady {
            Some(history) => {
                pass.set_pipeline(&self.steady_pipeline);
                // (the other one: the last frame's)
                pass.set_bind_group(2, &history.reads[1 - history.write], &[]);
            }
            None => pass.set_pipeline(&self.pipeline),
        }
        self.draw(&mut pass, bind_group, egui, None);
        drop(pass);
        self.moved_history = None;
        if let Some(frame) = self.steady_frame
            && let Some(history) = &mut self.history
        {
            self.moved_history = Some(1 - history.write);
            history.written = Some(frame);
            history.write = 1 - history.write;
        }
    }

    /// The prepared meshes, in order, with `bind_group` and the textures of
    /// `egui`; `moved`: on that generated frame of so many between two, each
    /// clip moved with its labels ([`moved_scissor`]). A missing texture is logged once a frame,
    /// by the frame's own pass.
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, bind_group: &wgpu::BindGroup, egui: &egui_wgpu::Renderer, moved: Option<(u32, u32)>) {
        pass.set_bind_group(0, bind_group, &[]);
        // (several: that frame's vertices, moved for it)
        let own = moved.filter(|(_, count)| *count > 1);
        match own {
            Some((nth, _)) => {
                let bytes = size_of_val(&self.moved_vertices[..]) as u64;
                let from = u64::from(nth - 1) * bytes;
                pass.set_vertex_buffer(0, self.moved_buffer.slice(from..from + bytes));
            }
            None => pass.set_vertex_buffer(0, self.vertex_buffer.slice(..)),
        }
        let instance = moved.map_or(0, instance_of);
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        let (mut scissor, mut bound) = (None, None);
        for draw in &self.draws {
            let clip = match (moved, own) {
                (None, _) => Some(draw.scissor),
                (Some(_), None) => draw.moved,
                (Some(_), Some(_)) => moved_scissor(draw.scissor, &self.moved_vertices[draw.vertices.clone()], self.size),
            };
            let Some(clip) = clip else {
                continue;
            };
            let Some(texture) = egui.texture(&draw.texture) else {
                if moved.is_none() {
                    log::warn!("label texture missing: {:?}", draw.texture);
                }
                continue;
            };
            if scissor.replace(clip) != Some(clip) {
                let [x, y, w, h] = clip;
                pass.set_scissor_rect(x, y, w, h);
            }
            if bound.replace(draw.texture) != Some(draw.texture) {
                pass.set_bind_group(1, &texture.bind_group, &[]);
            }
            pass.draw_indexed(draw.indices.clone(), draw.base_vertex, instance..instance + 1);
        }
    }

    /// The labels [`Self::render`] drew this frame, drawn again over
    /// `target` (frame generation's frame, in the surface's format), each
    /// where that frame has it: moved by the camera half the way back to
    /// the last frame (`Vertex::shift`), the scene's avatars and objects
    /// being moved the same way by the interpolation. Each fragment shows
    /// the part that frame's scene leaves of it: what stands in front of a
    /// label moved by its own motion, not by the label's, so its place in
    /// this frame is looked for from there (`stood` in shaders/labels.wgsl).
    /// A label's glass is read where this frame drew it, and carries the
    /// blurred scene that was under it. The history is read as the frame's
    /// pass read it, never written. False when nothing was drawn (no labels
    /// this frame).
    pub fn render_moved(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        egui: &egui_wgpu::Renderer,
    ) -> bool {
        self.draw_moved(device, encoder, target, egui, (1, 1))
    }

    /// [`Self::render_moved`] on the `nth` (from 1) of `count` frames
    /// generated between the last frame and this one: its labels that far on
    /// the way ([`part_back`]). Their vertices are written for each frame,
    /// before the submission `encoder` goes with.
    pub fn render_moved_at(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        egui: &egui_wgpu::Renderer,
        (nth, count): (u32, u32),
    ) -> bool {
        if count > 1 && self.any() {
            moved_to(
                part_back((nth, count)),
                &self.vertices,
                &self.places.backs,
                &mut self.moved_vertices,
            );
            let bytes: &[u8] = bytemuck::cast_slice(&self.moved_vertices);
            let one = bytes.len() as u64;
            // (room for all of them at the first: a larger buffer made
            // later would leave the first ones' in the old one)
            if !grow_upload_buffer(
                device,
                &mut self.moved_buffer,
                &mut self.moved_backoff,
                "labels moved vertices",
                one * u64::from(count),
            ) {
                return false;
            }
            queue.write_buffer(&self.moved_buffer, u64::from(nth - 1) * one, bytes);
        }
        self.draw_moved(device, encoder, target, egui, (nth, count))
    }

    fn draw_moved(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        egui: &egui_wgpu::Renderer,
        nth: (u32, u32),
    ) -> bool {
        // (its pipelines draw into the surface's format; its view of `target`
        // is the default one)
        if self.bind_group.is_none() || !self.any() || target.texture().format() != self.format {
            return false;
        }
        if self.moved.is_none() {
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("labels moved"),
                entries: &[FRAME_ENTRIES[0], FRAME_ENTRIES[1], MOTION_ENTRY],
            });
            let groups = [Some(&layout), Some(&self.texture_layout)];
            let steady_groups = [Some(&layout), Some(&self.texture_layout), Some(&self.history_layout)];
            let fragment = |kind: &str| format!("fs_moved_{kind}{}", framebuffer(self.format));
            self.moved = Some(Moved {
                pipeline: label_pipeline(
                    device,
                    &self.module,
                    "labels moved",
                    &groups,
                    ("vs_moved", &fragment("")),
                    &[Some(surface_target(self.format))],
                ),
                steady_pipeline: label_pipeline(
                    device,
                    &self.module,
                    "labels moved steady",
                    &steady_groups,
                    ("vs_moved", &fragment("steady_")),
                    &[Some(surface_target(self.format))],
                ),
                // (a new texture reads as zeros)
                still: device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("labels without motion"),
                        size: wgpu::Extent3d {
                            width: 1,
                            height: 1,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: crate::gtao::NORMAL_FORMAT,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default()),
                group: None,
                layout,
            });
        }
        if let (Some(moved), Some((depth, _))) = (&mut self.moved, &self.bind_group) {
            let motion = self.motion.as_ref().unwrap_or(&moved.still);
            if moved.group.is_none() {
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("labels moved"),
                    layout: &moved.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.locals.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(depth),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(motion),
                        },
                    ],
                });
                moved.group = Some(([depth.clone(), motion.clone()], bind_group));
            }
        }
        let Some((moved, (_, bind_group))) = self.moved.as_ref().and_then(|m| m.group.as_ref().map(|g| (m, g))) else {
            return false;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("world labels moved"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        match self.moved_history.zip(self.history.as_ref()) {
            Some((read, history)) => {
                pass.set_pipeline(&moved.steady_pipeline);
                pass.set_bind_group(2, &history.reads[read], &[]);
            }
            None => pass.set_pipeline(&moved.pipeline),
        }
        self.draw(&mut pass, bind_group, egui, Some(nth));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, Rect, pos2, vec2};

    fn gpu_upload_growth(refused: bool) {
        let _gpu = crate::test_gpu::lock();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("Vulkan adapter");
        let mut limits = adapter.limits();
        limits.max_buffer_size = 100_000;
        limits.max_storage_buffer_binding_size = 100_000;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits,
            ..Default::default()
        }))
        .expect("GPU device");
        let mut labels = LabelDepth::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let depth = device
            .create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 8,
                    height: 8,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let view = LabelView {
            view_proj: Mat4::IDENTITY,
            pixels_per_point: 1.0,
            size: [8, 8],
            jitter: Vec2::ZERO,
            steady: None,
            to_last: Mat4::IDENTITY,
            frame: 1,
            cut: false,
        };
        let mesh = |vertices| {
            vec![ClippedPrimitive {
                clip_rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(8.0, 8.0)),
                primitive: Primitive::Mesh(egui::Mesh {
                    indices: vec![0, 1, 2],
                    vertices: vec![
                        egui::epaint::Vertex {
                            pos: pos2(1.0, 1.0),
                            uv: pos2(0.0, 0.0),
                            color: Color32::WHITE
                        };
                        vertices
                    ],
                    texture_id: egui::TextureId::Managed(0),
                }),
            }]
        };
        // the first labels above the 64 KiB the buffer starts with and within
        // the device's 100,000 bytes, the second beyond them, whatever a
        // vertex weighs
        let vertex = std::mem::size_of::<Vertex>();
        let (fits, too_many) = (96_000 / vertex, 200_000 / vertex);
        assert!(fits * vertex > 64 * 1024);
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let original = labels.vertex_buffer.clone();
        labels.prepare(&device, &queue, &depth, None, &mut mesh(fits), &view);
        if refused {
            assert_eq!(labels.vertex_buffer, original);
            assert!(!labels.any());
        } else {
            assert_eq!(labels.vertex_buffer.size(), 100_000);
            assert!(labels.any());
            let valid = labels.vertex_buffer.clone();
            labels.prepare(&device, &queue, &depth, None, &mut mesh(too_many), &view);
            assert_eq!(labels.vertex_buffer, valid);
            assert!(
                !labels.any(),
                "labels exceeding the device limit are not drawn from the retained buffer"
            );
        }
        // The retry delay must not suppress a later frame whose labels
        // already fit the retained buffer.
        labels.prepare(&device, &queue, &depth, None, &mut mesh(4), &view);
        assert!(labels.any());
        queue.submit([]);
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        assert!(pollster::block_on(scope.pop()).is_none());
    }

    #[test]
    #[ignore]
    fn label_upload_growth_respects_limits_and_recovers_with_smaller_labels() {
        gpu_upload_growth(false);
    }

    /// Run in a separate process with AURORA_GPU_OOM=0.
    #[test]
    #[ignore]
    fn refused_label_upload_growth_keeps_valid_buffers() {
        assert_eq!(std::env::var("AURORA_GPU_OOM").as_deref(), Ok("0"));
        gpu_upload_growth(true);
    }

    fn view() -> LabelView {
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 800.0 / 600.0, 0.1);
        let look = glam::camera::rh::view::look_at_mat4(Vec3::ZERO, Vec3::X, Vec3::Z);
        LabelView {
            view_proj: proj * look,
            pixels_per_point: 1.0,
            size: [800, 600],
            jitter: Vec2::ZERO,
            steady: None,
            to_last: Mat4::IDENTITY,
            frame: 1,
            cut: false,
        }
    }

    fn depth_of(at: Vec3) -> f32 {
        let clip = view().view_proj * at.extend(1.0);
        clip.z / clip.w
    }

    /// What the interface painted for the world in a frame, tessellated:
    /// a square, then one at each of `marks`.
    fn labels(marks: &[Option<Vec3>]) -> Vec<ClippedPrimitive> {
        let ctx = egui::Context::default();
        let square = |k: usize| Rect::from_min_size(pos2(40.0 * k as f32, 10.0), vec2(20.0, 20.0));
        let mut output = ctx.run_ui(Default::default(), |_| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            painter.rect_filled(square(0), 0.0, Color32::RED);
            for (k, at) in marks.iter().enumerate() {
                world_label_at(&ctx, *at);
                painter.rect_filled(square(k + 1), 0.0, Color32::GREEN);
            }
            crate::end_world_labels(&ctx);
            painter.rect_filled(square(9), 0.0, Color32::BLUE);
        });
        // no renderer applies the texture changes here
        output.textures_delta.clear();
        let mut primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        let end = crate::ui_world::take_end(&mut primitives);
        primitives.truncate(end);
        primitives
    }

    fn collected(primitives: &mut [ClippedPrimitive]) -> (Vec<Vertex>, Vec<u32>, Vec<Draw>) {
        let (mut vertices, mut indices, mut draws) = (Vec::new(), Vec::new(), Vec::new());
        collect(primitives, &view(), &mut Places::default(), &mut vertices, &mut indices, &mut draws);
        (vertices, indices, draws)
    }

    /// The square of `labels` a vertex belongs to.
    fn square_of(v: &Vertex) -> usize {
        ((v.pos[0] + 10.0) / 40.0) as usize
    }

    /// Depth of each of the first `n` squares of `labels`: that of all its
    /// vertices.
    fn depths(vertices: &[Vertex], n: usize) -> Vec<f32> {
        (0..n)
            .map(|k| {
                let mut of = vertices.iter().filter(|v| square_of(v) == k).map(|v| v.depth);
                let first = of.next().expect("the square is drawn");
                assert!(of.all(|d| d == first), "square {k}");
                first
            })
            .collect()
    }

    /// A square of `texture` at `x`, as a primitive clipped by `clip`.
    fn mesh(texture: u64, x: f32, clip: Rect) -> ClippedPrimitive {
        // (epaint only fills a rectangle in a mesh of its own texture)
        let mut mesh = egui::Mesh::default();
        mesh.add_colored_rect(Rect::from_min_size(pos2(x, 10.0), vec2(20.0, 20.0)), Color32::RED);
        mesh.texture_id = egui::TextureId::User(texture);
        ClippedPrimitive {
            clip_rect: clip,
            primitive: Primitive::Mesh(mesh),
        }
    }

    #[test]
    fn the_shader_is_valid() {
        let src = include_str!("shaders/labels.wgsl");
        let module = match naga::front::wgsl::parse_str(src) {
            Ok(m) => m,
            Err(e) => panic!("{}", e.emit_to_string(src)),
        };
        let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
        if let Err(e) = v.validate(&module) {
            panic!("{}", e.emit_to_string(src));
        }
    }

    /// The uniform as the shader reads it: a field moved on one side only
    /// would hand the steady test another matrix.
    #[test]
    fn the_locals_are_laid_out_as_the_shader_reads_them() {
        let module = naga::front::wgsl::parse_str(include_str!("shaders/labels.wgsl")).expect("the shader parses");
        let (members, span) = module
            .types
            .iter()
            .find_map(|(_, t)| match &t.inner {
                naga::TypeInner::Struct { members, span } if t.name.as_deref() == Some("Locals") => Some((members.clone(), *span)),
                _ => None,
            })
            .expect("the shader's Locals");
        assert_eq!(span as usize, std::mem::size_of::<Locals>());
        let offset = |name: &str| members.iter().find(|m| m.name.as_deref() == Some(name)).map(|m| m.offset as usize);
        assert_eq!(offset("jitter"), Some(std::mem::offset_of!(Locals, jitter)));
        assert_eq!(offset("dithering"), Some(std::mem::offset_of!(Locals, dithering)));
        assert_eq!(offset("history"), Some(std::mem::offset_of!(Locals, history)));
        assert_eq!(offset("reproj"), Some(std::mem::offset_of!(Locals, reproj)));
        assert_eq!(offset("motion_by_normal"), Some(std::mem::offset_of!(Locals, motion_by_normal)));
    }

    /// The history target blends with the source's alpha: the steady entry
    /// points must give one (a pipeline whose blend reads an alpha the
    /// shader does not write is refused at its creation, on the GPU only).
    #[test]
    fn the_history_output_carries_the_alpha_its_blend_reads() {
        assert_eq!(HISTORY_BLEND.color.src_factor, wgpu::BlendFactor::SrcAlpha);
        assert_eq!(HISTORY_BLEND.color.dst_factor, wgpu::BlendFactor::OneMinusSrcAlpha);
        let module = naga::front::wgsl::parse_str(include_str!("shaders/labels.wgsl")).expect("the shader parses");
        let steady: Vec<_> = module.entry_points.iter().filter(|e| e.name.starts_with("fs_steady_")).collect();
        assert_eq!(steady.len(), 2, "one per kind of framebuffer");
        for entry in steady {
            let result = entry.function.result.as_ref().expect("a steady entry point's output");
            let naga::TypeInner::Struct { members, .. } = &module.types[result.ty].inner else {
                panic!("{}: the colour and the history", entry.name);
            };
            let history = members
                .iter()
                .find(|m| matches!(m.binding, Some(naga::Binding::Location { location: 1, .. })))
                .expect("the history at location 1");
            assert!(
                matches!(
                    module.types[history.ty].inner,
                    naga::TypeInner::Vector {
                        size: naga::VectorSize::Quad,
                        ..
                    }
                ),
                "{}: the history output has an alpha",
                entry.name
            );
        }
    }

    /// A frame reads the history only when the frame just before wrote it,
    /// with the same view: a frame without labels between, a new history,
    /// a teleport or a camera cut start from the frame's own test.
    #[test]
    fn the_history_is_read_only_right_after_the_frame_that_wrote_it() {
        assert!(history_holds_last_frame(Some(41), 42, false));
        assert!(!history_holds_last_frame(Some(41), 42, true), "a cut");
        assert!(!history_holds_last_frame(Some(40), 42, false), "a frame without labels");
        assert!(!history_holds_last_frame(None, 42, false), "nothing written yet");
        assert!(!history_holds_last_frame(Some(42), 42, false), "the frame's own");
        assert!(history_holds_last_frame(Some(u64::MAX), 0, false), "the count wraps");
    }

    #[test]
    fn each_mesh_stands_at_the_mark_that_precedes_it() {
        let (near, far) = (Vec3::new(5.0, 0.0, 1.0), Vec3::new(40.0, 3.0, 1.0));
        let mut primitives = labels(&[Some(far), Some(near), None]);
        let count = primitives.len();
        // the marks keep the squares in meshes of their own
        assert_eq!(count, 4 + 3);
        let (vertices, indices, draws) = collected(&mut primitives);
        assert_eq!(
            depths(&vertices, 4),
            vec![NEVER_HIDDEN, depth_of(far), depth_of(near), NEVER_HIDDEN]
        );
        // reverse-Z: the nearer, the larger; all under what is never hidden
        assert!(depth_of(near) > depth_of(far) && depth_of(near) < 1.0);
        // same texture, same clip: one draw, whose triangles each stay in
        // their square
        assert_eq!(draws.len(), 1);
        let d = &draws[0];
        assert_eq!((d.base_vertex, d.indices.clone()), (0, 0..indices.len() as u32));
        assert!(d.scissor[2] > 0 && d.scissor[3] > 0);
        for triangle in indices.as_chunks::<3>().0 {
            let squares: Vec<usize> = triangle.iter().map(|&i| square_of(&vertices[i as usize])).collect();
            assert!(squares.iter().all(|s| *s == squares[0]), "{squares:?}");
        }
        for k in 0..4 {
            assert!(indices.iter().any(|&i| square_of(&vertices[i as usize]) == k), "square {k}");
        }
        // nothing is left for egui-wgpu to upload or draw, and the count
        // the other marks of the interface rely on has not changed
        assert_eq!(primitives.len(), count);
        for p in &primitives {
            assert!(matches!(&p.primitive, Primitive::Mesh(m) if m.indices.is_empty()));
            assert!(!p.clip_rect.is_positive());
        }
    }

    #[test]
    fn a_mark_behind_the_camera_hides_nothing() {
        let mut primitives = labels(&[Some(Vec3::new(-5.0, 0.0, 1.0))]);
        let (vertices, _, _) = collected(&mut primitives);
        assert_eq!(depths(&vertices, 2), vec![NEVER_HIDDEN; 2]);
    }

    /// What the interface painted for one world line, collected: the line's
    /// screen segment marked with its world ends, as `world_line_at` marks
    /// a hitbox edge (a beacon, a build guide).
    fn line(a: Vec3, b: Vec3) -> Vec<Vertex> {
        let ctx = egui::Context::default();
        let view = view();
        let mut output = ctx.run_ui(Default::default(), |_| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            // the screen points of the world ends, as `line_plane` maps them
            let at = |p: Vec3| {
                let c = view.view_proj * p.extend(1.0);
                pos2(400.0 * (1.0 + c.x / c.w), 300.0 * (1.0 - c.y / c.w))
            };
            world_line_at(&ctx, a, b);
            painter.line_segment([at(a), at(b)], egui::Stroke::new(2.0, Color32::WHITE));
            crate::end_world_labels(&ctx);
        });
        output.textures_delta.clear();
        let mut primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        let end = crate::ui_world::take_end(&mut primitives);
        primitives.truncate(end);
        let (vertices, _, _) = collected(&mut primitives);
        vertices
    }

    /// A world line behind a wall gets depths farther than the wall at
    /// every vertex: the scene hides it. One in front keeps nearer depths
    /// and shows. Reverse-Z: the nearer, the larger.
    #[test]
    fn a_line_behind_a_wall_is_hidden_and_one_in_front_shows() {
        // a wall 10 m out reads 0.1/10 everywhere on its plane
        let wall = 0.1 / 10.0;
        // the same screen segment, stood 20 m out, then 5 m out
        let behind = line(Vec3::new(20.0, -1.0, 0.0), Vec3::new(20.0, 1.0, 0.0));
        assert!(!behind.is_empty());
        assert!(
            behind.iter().all(|v| v.depth < wall),
            "hidden: {:?}",
            behind.iter().map(|v| v.depth).collect::<Vec<_>>()
        );
        let front = line(Vec3::new(5.0, -1.0, 0.0), Vec3::new(5.0, 1.0, 0.0));
        assert!(!front.is_empty());
        assert!(
            front.iter().all(|v| v.depth > wall),
            "shown: {:?}",
            front.iter().map(|v| v.depth).collect::<Vec<_>>()
        );
    }

    #[test]
    fn meshes_join_a_draw_only_with_its_texture_and_clip() {
        let (clip, other) = (Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0)), Rect::EVERYTHING);
        let mut primitives = vec![
            mesh(0, 0.0, clip),
            mesh(0, 40.0, clip),
            mesh(1, 80.0, clip),
            mesh(0, 120.0, clip),
            mesh(0, 160.0, other),
        ];
        let (vertices, indices, draws) = collected(&mut primitives);
        let textures: Vec<_> = draws.iter().map(|d| d.texture).collect();
        let user = egui::TextureId::User;
        assert_eq!(textures, vec![user(0), user(1), user(0), user(0)]);
        // two squares, then one each: in order, nothing drawn twice
        let counts: Vec<u32> = draws.iter().map(|d| d.indices.end - d.indices.start).collect();
        assert_eq!(counts, vec![12, 6, 6, 6]);
        assert_eq!(draws[1].indices.start, draws[0].indices.end);
        for d in &draws {
            for &i in &indices[d.indices.start as usize..d.indices.end as usize] {
                assert!(((d.base_vertex as u32 + i) as usize) < vertices.len());
            }
        }
        // the second square's own vertices, not the first's again
        let second: Vec<usize> = indices[6..12].iter().map(|&i| square_of(&vertices[i as usize])).collect();
        assert_eq!(second, vec![1; 6]);
    }

    /// AURORA_LABEL_OCCLUSION=0: egui-wgpu draws the labels, and would warn
    /// about each mark, a callback that is not its own.
    #[test]
    fn switched_off_the_marks_are_gone_and_the_meshes_stay() {
        let mut primitives = labels(&[Some(Vec3::new(5.0, 0.0, 1.0)), None]);
        let count = primitives.len();
        let meshes = |primitives: &[ClippedPrimitive]| {
            primitives
                .iter()
                .filter(|p| matches!(&p.primitive, Primitive::Mesh(m) if !m.indices.is_empty()) && p.clip_rect.is_positive())
                .count()
        };
        assert_eq!(meshes(&primitives), 3);
        skip(&mut primitives);
        assert_eq!((primitives.len(), meshes(&primitives)), (count, 3));
        for p in &primitives {
            let Primitive::Mesh(mesh) = &p.primitive else {
                panic!("no callback is left");
            };
            assert_eq!(mesh.indices.is_empty(), !p.clip_rect.is_positive());
        }
    }

    #[test]
    fn a_mesh_clipped_out_of_the_surface_is_not_drawn() {
        let mut primitives = labels(&[Some(Vec3::new(5.0, 0.0, 1.0))]);
        for p in &mut primitives {
            p.clip_rect = Rect::from_min_size(pos2(900.0, 10.0), vec2(50.0, 50.0));
        }
        let (vertices, indices, draws) = collected(&mut primitives);
        assert!(vertices.is_empty() && indices.is_empty() && draws.is_empty());
    }

    #[test]
    fn the_clip_is_in_whole_pixels_inside_the_surface() {
        let clip = Rect::from_min_max(pos2(-10.0, 20.4), pos2(100.6, 2000.0));
        assert_eq!(scissor(clip, 1.0, [800, 600]), Some([0, 20, 101, 580]));
        assert_eq!(scissor(clip, 1.5, [800, 600]), Some([0, 31, 151, 569]));
        assert_eq!(scissor(Rect::NOTHING, 1.0, [800, 600]), None);
        assert_eq!(scissor(Rect::EVERYTHING, 1.0, [800, 600]), Some([0, 0, 800, 600]));
    }

    #[test]
    fn a_local_clip_moves_with_the_label_it_clips() {
        let moved = |shift: [f32; 2]| Vertex {
            pos: [0.0; 2],
            uv: [0.0; 2],
            color: [255; 4],
            depth: 0.5,
            shift,
        };
        let size = [800, 600];
        // a plate changing size, its faces cross-fading inside it
        let plate = [100, 200, 60, 20];
        assert_eq!(moved_scissor(plate, &[moved([-4.0, 3.0]); 4], size), Some([96, 203, 60, 20]));
        // the whole surface stays the whole surface
        assert_eq!(
            moved_scissor([0, 0, 800, 600], &[moved([-4.0, 3.0]); 4], size),
            Some([0, 0, 800, 600])
        );
        // an edge on the surface's may be its cut: it stays open there
        assert_eq!(moved_scissor([0, 5, 5, 10], &[moved([5.0, 0.0]); 2], size), Some([0, 5, 10, 10]));
        assert_eq!(
            moved_scissor([790, 10, 10, 10], &[moved([6.0, 0.0]); 2], size),
            Some([796, 10, 4, 10])
        );
        assert_eq!(
            moved_scissor([790, 590, 10, 10], &[moved([-6.0, -4.0]); 2], size),
            Some([784, 586, 16, 14])
        );
        // moved off the surface: not drawn
        assert_eq!(moved_scissor([795, 10, 5, 10], &[moved([9.0, 0.0]); 2], size), None);
        // vertices moved apart (a line in the world): no one place to move to
        assert_eq!(moved_scissor(plate, &[moved([-4.0, 3.0]), moved([2.0, 0.0])], size), Some(plate));
    }

    #[test]
    fn labels_sharing_a_local_clip_keep_draws_of_their_own() {
        // two tags clipped alike, at different distances: the camera
        // stepping aside moves them apart
        let (near, far) = (Vec3::new(5.0, 0.0, 1.0), Vec3::new(12.0, 1.0, 1.0));
        let (vp1, vp2) = (view().view_proj, camera(Vec3::new(0.0, 0.3, 0.0), Vec3::X));
        let mut places = Places::default();
        let mut draws_of = |n: u64, vp: Mat4| {
            let view = frame(n, vp);
            places.begin(view.frame, view.cut);
            let mut primitives = keyed_labels(&[(near, "near"), (far, "far")], vp, 0.0);
            let (a, b) = (pixel(vp, near), pixel(vp, far));
            let clip = Rect::from_min_max(pos2(a.x.min(b.x) - 30.0, 100.0), pos2(a.x.max(b.x) + 30.0, 500.0));
            for p in &mut primitives {
                p.clip_rect = clip;
            }
            let (mut vertices, mut indices, mut draws) = (Vec::new(), Vec::new(), Vec::new());
            collect(&mut primitives, &view, &mut places, &mut vertices, &mut indices, &mut draws);
            (vertices, draws)
        };
        draws_of(1, vp1);
        let (vertices, draws) = draws_of(2, vp2);
        assert_eq!(draws.len(), 2, "a local clip joins one label's meshes only");
        let shifts: Vec<Vec2> = draws.iter().map(|d| Vec2::from(vertices[d.vertices.start].shift)).collect();
        assert!(shifts[0].distance(shifts[1]) > 2.0, "the labels move apart: {shifts:?}");
        for (d, shift) in draws.iter().zip(&shifts) {
            let [x, y, w, h] = d.scissor;
            let want = [x as f32 + shift.x, y as f32 + shift.y].map(|v| v.round() as u32);
            assert_eq!(d.moved, Some([want[0], want[1], w, h]));
        }
    }

    #[test]
    fn a_keyed_label_clipped_to_its_plate_takes_its_clip_along() {
        // a tag whose contents are clipped to its plate (a plate changing
        // size), drawn by two frames with the camera turning
        let (vp1, vp2) = (view().view_proj, camera(Vec3::ZERO, Vec3::new(1.0, 0.05, 0.0)));
        let at = Vec3::new(5.0, 0.0, 1.0);
        let mut places = Places::default();
        let mut draws_of = |n: u64, vp: Mat4| {
            let view = frame(n, vp);
            places.begin(view.frame, view.cut);
            let mut primitives = keyed_labels(&[(at, "tag")], vp, 0.0);
            let centre = pixel(vp, at).round();
            for p in &mut primitives {
                p.clip_rect = Rect::from_center_size(pos2(centre.x, centre.y), vec2(16.0, 16.0));
            }
            let (mut vertices, mut indices, mut draws) = (Vec::new(), Vec::new(), Vec::new());
            collect(&mut primitives, &view, &mut places, &mut vertices, &mut indices, &mut draws);
            (vertices, draws)
        };
        draws_of(1, vp1);
        let (vertices, draws) = draws_of(2, vp2);
        assert_eq!(draws.len(), 1);
        let shift = Vec2::from(vertices[0].shift);
        assert!(shift.length() > 2.0, "the camera's turn moves it: {shift}");
        let [x, y, w, h] = draws[0].scissor;
        let want = [x as f32 + shift.x, y as f32 + shift.y].map(|v| v.round() as u32);
        assert_eq!(draws[0].moved, Some([want[0], want[1], w, h]));
    }

    /// `render_moved` makes its pipelines at its first use, from these
    /// names: one missing would only show on a frame generated with labels.
    #[test]
    fn the_moved_entry_points_are_there_for_both_framebuffers() {
        let module = naga::front::wgsl::parse_str(include_str!("shaders/labels.wgsl")).expect("the shader parses");
        let has = |name: &str| module.entry_points.iter().any(|e| e.name == name);
        assert!(has("vs_moved"));
        for format in [wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Bgra8UnormSrgb] {
            for kind in ["", "steady_"] {
                let name = format!("fs_moved_{kind}{}", framebuffer(format));
                assert!(has(&name), "{name}");
            }
        }
        // the vertex buffer's last attribute is the shift `vs_moved` reads
        let moved = module.entry_points.iter().find(|e| e.name == "vs_moved").expect("checked");
        assert_eq!(moved.function.arguments.len(), VERTEX_ATTRIBUTES.len());
        assert_eq!(
            VERTEX_ATTRIBUTES.last().map(|a| (a.offset, a.format)),
            Some((std::mem::offset_of!(Vertex, shift) as u64, wgpu::VertexFormat::Float32x2))
        );
    }

    /// The view of [`view`] after the camera moved from `eye` looking
    /// along `toward`: its view-projection.
    fn camera(eye: Vec3, toward: Vec3) -> Mat4 {
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 800.0 / 600.0, 0.1);
        proj * glam::camera::rh::view::look_at_mat4(eye, eye + toward, Vec3::Z)
    }

    /// Where `vp` draws `at` on the 800 x 600 surface, in pixels (y down).
    fn pixel(vp: Mat4, at: Vec3) -> Vec2 {
        let c = vp * at.extend(1.0);
        Vec2::new((c.x / c.w * 0.5 + 0.5) * 800.0, (0.5 - c.y / c.w * 0.5) * 600.0)
    }

    /// `view` with the last frame's camera at `last` (the renderer's
    /// `camera_reproj`).
    fn after(last: Mat4) -> LabelView {
        let mut v = view();
        v.to_last = (last.as_dmat4() * v.view_proj.as_dmat4().inverse()).as_mat4();
        v
    }

    fn ndc(vp: Mat4, at: Vec3) -> Vec3 {
        let c = vp * at.extend(1.0);
        c.truncate() / c.w
    }

    #[test]
    fn the_generated_frame_has_a_point_half_way_to_its_last_place() {
        // the camera turned, then moved sideways and back: near and far
        // points move apart, each half its own way back
        for last in [
            camera(Vec3::ZERO, Vec3::new(1.0, 0.08, 0.02)),
            camera(Vec3::new(0.0, -0.4, 0.1), Vec3::X),
            camera(Vec3::new(-0.3, 0.2, 0.0), Vec3::new(1.0, -0.05, 0.0)),
        ] {
            let v = after(last);
            for at in [Vec3::new(3.0, 0.5, 0.3), Vec3::new(40.0, -6.0, 2.0), Vec3::new(9.0, 2.0, -1.0)] {
                let (now, was) = (pixel(v.view_proj, at), pixel(last, at));
                let shift = half_way_back(v.to_last, ndc(v.view_proj, at), v.size);
                assert!(
                    (now + shift).distance((now + was) * 0.5) < 1e-2,
                    "{at}: {shift} from {now} toward {was}"
                );
            }
        }
        let still = view();
        assert_eq!(
            half_way_back(still.to_last, ndc(still.view_proj, Vec3::new(3.0, 0.5, 0.3)), still.size),
            Vec2::ZERO
        );
    }

    #[test]
    fn a_point_the_last_camera_had_behind_it_does_not_move() {
        // the camera stepped past the point and turned round
        let v = after(camera(Vec3::new(5.0, 0.0, 0.0), Vec3::X));
        assert_eq!(
            half_way_back(v.to_last, ndc(v.view_proj, Vec3::new(3.0, 0.1, 0.0)), v.size),
            Vec2::ZERO
        );
        let mut broken = view();
        broken.to_last = Mat4::from_cols_array(&[f32::NAN; 16]);
        assert_eq!(half_way_back(broken.to_last, Vec3::new(0.1, 0.2, 0.01), broken.size), Vec2::ZERO);
    }

    #[test]
    fn a_label_moves_whole_by_its_points_shift_in_whole_pixels() {
        let last = camera(Vec3::ZERO, Vec3::new(1.0, 0.1, 0.03));
        let v = after(last);
        let (near, far) = (Vec3::new(5.0, 0.0, 1.0), Vec3::new(40.0, 3.0, 1.0));
        let mut primitives = labels(&[Some(far), Some(near), None]);
        let (mut vertices, mut indices, mut draws) = (Vec::new(), Vec::new(), Vec::new());
        collect(&mut primitives, &v, &mut Places::default(), &mut vertices, &mut indices, &mut draws);
        // the square before any mark and the one after `None` stand
        // nowhere: drawn where they are
        for (square, at) in [(0, None), (1, Some(far)), (2, Some(near)), (3, None)] {
            let shifts: Vec<_> = vertices.iter().filter(|v| square_of(v) == square).map(|v| v.shift).collect();
            assert!(!shifts.is_empty(), "square {square}");
            assert!(shifts.iter().all(|s| *s == shifts[0]), "square {square} moves whole");
            let want = at.map_or(Vec2::ZERO, |at| ((pixel(last, at) - pixel(v.view_proj, at)) * 0.5).round());
            assert_eq!(Vec2::from(shifts[0]), want, "square {square}");
            assert!(shifts[0].iter().all(|c| c.fract() == 0.0), "square {square}: whole pixels");
        }
        // (the camera's turn moves both a fair way: the test means something)
        assert!(Vec2::from(vertices.iter().find(|v| square_of(v) == 2).map(|v| v.shift).unwrap_or_default()).length() > 5.0);
    }

    /// What the interface painted for the world in a frame: after each keyed
    /// mark ([`world_label_of`]) a square where `vp` draws its point on the
    /// 800 x 600 surface, `lift` pixels higher (a tag drawn over its avatar),
    /// or in a corner for a point behind the camera.
    fn keyed_labels(marks: &[(Vec3, &str)], vp: Mat4, lift: f32) -> Vec<ClippedPrimitive> {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |_| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            for (at, key) in marks {
                world_label_of(&ctx, *at, key);
                let centre = if (vp * at.extend(1.0)).w > 1e-6 {
                    pixel(vp, *at).round() - Vec2::new(0.0, lift)
                } else {
                    Vec2::splat(20.0)
                };
                painter.rect_filled(
                    Rect::from_center_size(pos2(centre.x, centre.y), vec2(20.0, 20.0)),
                    0.0,
                    Color32::GREEN,
                );
            }
            crate::end_world_labels(&ctx);
        });
        // no renderer applies the texture changes here
        output.textures_delta.clear();
        let mut primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        let end = crate::ui_world::take_end(&mut primitives);
        primitives.truncate(end);
        primitives
    }

    /// A frame drawn by `view` with `marks` after the frames `places` kept:
    /// each square's shift on frame generation's frame.
    fn keyed_shifts(marks: &[(Vec3, &str)], view: &LabelView, places: &mut Places, lift: f32) -> Vec<Vec2> {
        places.begin(view.frame, view.cut);
        let mut primitives = keyed_labels(marks, view.view_proj, lift);
        let (mut vertices, mut indices, mut draws) = (Vec::new(), Vec::new(), Vec::new());
        collect(&mut primitives, view, places, &mut vertices, &mut indices, &mut draws);
        // the squares, in the order painted, each with as many vertices
        assert_eq!(vertices.len() % marks.len(), 0);
        vertices
            .chunks(vertices.len() / marks.len())
            .map(|square| {
                let shift = Vec2::from(square[0].shift);
                assert!(square.iter().all(|v| Vec2::from(v.shift) == shift), "a label moves whole");
                shift
            })
            .collect()
    }

    fn frame(n: u64, view_proj: Mat4) -> LabelView {
        LabelView {
            view_proj,
            frame: n,
            ..view()
        }
    }

    /// Half the way back from where `now` draws `at_now` to where `was`
    /// drew `at_was`, in whole pixels, as the squares are drawn.
    fn half_back(was: Mat4, at_was: Vec3, now: Mat4, at_now: Vec3) -> Vec2 {
        ((pixel(was, at_was).round() - pixel(now, at_now).round()) * 0.5).round()
    }

    #[test]
    fn a_keyed_label_stands_half_way_between_where_the_two_frames_drew_it() {
        // our own plate, the camera following us as we walk: its point,
        // pulled toward the eye, moves with the camera, and the plate
        // barely moves on screen
        let pulled = |head: Vec3, eye: Vec3| head.lerp(eye, 0.3);
        let (eye1, eye2) = (Vec3::new(0.0, 0.0, 0.5), Vec3::new(0.2, 0.25, 0.5));
        let (head1, head2) = (Vec3::new(4.0, 0.0, 0.8), Vec3::new(4.2, 0.3, 0.8));
        let (vp1, vp2) = (camera(eye1, Vec3::X), camera(eye2, Vec3::new(1.0, 0.02, 0.0)));
        let (at1, at2) = (pulled(head1, eye1), pulled(head2, eye2));
        let mut places = Places::default();
        let first = keyed_shifts(&[(at1, "me")], &frame(1, vp1), &mut places, 0.0);
        assert_eq!(first, [Vec2::ZERO], "no last place yet");
        let now = frame(2, vp2);
        let shift = keyed_shifts(&[(at2, "me")], &now, &mut places, 0.0)[0];
        let want = half_back(vp1, at1, vp2, at2);
        assert_eq!(shift, want);
        assert!(shift.length() < 3.0, "the plate barely moves on screen: {shift}");
        // the camera alone, the point taken as still, puts it far from there
        let mut camera_only = now;
        camera_only.to_last = (vp1.as_dmat4() * vp2.as_dmat4().inverse()).as_mat4();
        assert!(label_shift(at2, &camera_only).distance(want) > 20.0);
    }

    #[test]
    fn a_keyed_label_goes_by_where_it_was_drawn_not_by_its_point() {
        // a still avatar's tag, lifted 12 pixels over a new chat bubble
        let vp = view().view_proj;
        let at = Vec3::new(5.0, 0.0, 1.0);
        let mut places = Places::default();
        keyed_shifts(&[(at, "tag")], &frame(1, vp), &mut places, 0.0);
        let shift = keyed_shifts(&[(at, "tag")], &frame(2, vp), &mut places, 12.0);
        assert_eq!(shift, [Vec2::new(0.0, 6.0)], "half way down to where it was");
        assert_eq!(label_shift(at, &view()), Vec2::ZERO, "the camera alone does not move it");
    }

    #[test]
    fn a_keyed_label_that_grows_upward_does_not_move() {
        // a tag that gains a line (or a bubble under it): its foot stays
        let vertices = |top: f32| -> Vec<Vertex> {
            [(390.0, top), (410.0, top), (410.0, 300.0), (390.0, 300.0)]
                .map(|(x, y)| Vertex {
                    pos: [x, y],
                    uv: [0.0; 2],
                    color: [255; 4],
                    depth: 0.5,
                    shift: [9.0; 2],
                })
                .to_vec()
        };
        let mut places = Places::default();
        places.begin(1, false);
        move_keyed(7, &mut vertices(280.0), &view(), &mut places);
        places.begin(2, false);
        let mut taller = vertices(250.0);
        move_keyed(7, &mut taller, &view(), &mut places);
        assert!(taller.iter().all(|v| v.shift == [0.0; 2]));
        // its foot moving moves it
        places.begin(3, false);
        let mut lower: Vec<Vertex> = vertices(250.0)
            .into_iter()
            .map(|v| Vertex {
                pos: [v.pos[0] + 8.0, v.pos[1] + 4.0],
                ..v
            })
            .collect();
        move_keyed(7, &mut lower, &view(), &mut places);
        assert!(lower.iter().all(|v| v.shift == [-4.0, -2.0]));
    }

    #[test]
    fn a_keyed_label_stays_where_this_frame_draws_it_without_a_last_place() {
        let vp = view().view_proj;
        let (a, b) = (Vec3::new(5.0, 0.0, 1.0), Vec3::new(5.0, 0.3, 1.0));
        let moved = half_back(vp, a, vp, b);
        assert!(moved.length() > 5.0);
        let run = |second: LabelView, key2: &str, to: Vec3| {
            let mut places = Places::default();
            keyed_shifts(&[(a, "tag")], &frame(1, vp), &mut places, 0.0);
            keyed_shifts(&[(to, key2)], &second, &mut places, 0.0)[0]
        };
        assert_eq!(run(frame(2, vp), "tag", b), moved, "the next frame, same key");
        assert_eq!(run(frame(2, vp), "other", b), Vec2::ZERO, "a label new this frame");
        assert_eq!(run(LabelView { cut: true, ..frame(2, vp) }, "tag", b), Vec2::ZERO, "after a cut");
        assert_eq!(run(frame(3, vp), "tag", b), Vec2::ZERO, "a frame without labels between");
        // farther than an eighth of the surface's larger side (100 pixels
        // here) in a frame: a jump, not a motion
        let far = Vec3::new(5.0, 1.5, 1.0);
        assert!(pixel(vp, a).distance(pixel(vp, far)) > 100.0);
        assert_eq!(run(frame(2, vp), "tag", far), Vec2::ZERO, "a jump");
        // behind the camera: not kept, nothing to move
        let mut places = Places::default();
        let behind = keyed_shifts(&[(Vec3::new(-5.0, 0.0, 1.0), "tag")], &frame(1, vp), &mut places, 0.0);
        assert_eq!(behind, [Vec2::ZERO]);
        assert_eq!(keyed_shifts(&[(a, "tag")], &frame(2, vp), &mut places, 0.0), [Vec2::ZERO]);
    }

    #[test]
    fn labels_sharing_a_key_keep_their_own_places() {
        // a speaker's two bubbles, one above the other, both drifting right
        let vp = view().view_proj;
        let (low, high) = (Vec3::new(5.0, 0.0, 1.0), Vec3::new(5.0, 0.0, 1.6));
        let drift = Vec3::new(0.0, -0.2, 0.0);
        let mut places = Places::default();
        keyed_shifts(&[(low, "bubble"), (high, "bubble")], &frame(1, vp), &mut places, 0.0);
        let shifts = keyed_shifts(
            &[(low + drift, "bubble"), (high + drift, "bubble")],
            &frame(2, vp),
            &mut places,
            0.0,
        );
        for (shift, at) in shifts.iter().zip([low, high]) {
            assert_eq!(*shift, half_back(vp, at, vp, at + drift));
        }
        assert!(shifts[0].length() > 3.0);
    }

    #[test]
    fn each_point_of_a_line_moves_by_its_own_shift() {
        // the camera moved sideways: the line's near end moves more
        let last = camera(Vec3::new(0.0, 0.5, 0.0), Vec3::X);
        let v = after(last);
        let (a, b) = (Vec3::new(2.0, -0.5, 0.0), Vec3::new(30.0, -0.5, 0.0));
        let ctx = egui::Context::default();
        let [pa, pb] = [a, b].map(|p| pixel(v.view_proj, p));
        let mut output = ctx.run_ui(Default::default(), |_| {
            world_line_at(&ctx, a, b);
            ctx.layer_painter(egui::LayerId::background())
                .line_segment([pos2(pa.x, pa.y), pos2(pb.x, pb.y)], egui::Stroke::new(1.0, Color32::WHITE));
            crate::end_world_labels(&ctx);
        });
        output.textures_delta.clear();
        let mut primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        let end = crate::ui_world::take_end(&mut primitives);
        primitives.truncate(end);
        let (mut vertices, mut indices, mut draws) = (Vec::new(), Vec::new(), Vec::new());
        collect(&mut primitives, &v, &mut Places::default(), &mut vertices, &mut indices, &mut draws);
        let end_shift = |p: Vec2| {
            let nearest = vertices
                .iter()
                .min_by(|x, y| Vec2::from(x.pos).distance(p).total_cmp(&Vec2::from(y.pos).distance(p)))
                .expect("the line is drawn");
            Vec2::from(nearest.shift)
        };
        for (end, at) in [(pa, a), (pb, b)] {
            let want = (pixel(last, at) - pixel(v.view_proj, at)) * 0.5;
            assert!(end_shift(end).distance(want) < 0.5, "{at}: {} against {want}", end_shift(end));
        }
        assert!(end_shift(pa).length() > 2.0 * end_shift(pb).length(), "the near end moves more");
    }

    /// The scene's motion is bound for frame generation's frame alone: a
    /// pipeline of the frame's own pass, whose layout has none, is refused at
    /// its creation, on the GPU only, if its shader reads it.
    #[test]
    fn the_moved_entry_points_alone_read_the_scenes_motion() {
        let module = naga::front::wgsl::parse_str(include_str!("shaders/labels.wgsl")).expect("the shader parses");
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .expect("the shader is valid");
        let bound = |group, binding| {
            let at = Some(naga::ResourceBinding { group, binding });
            module.global_variables.iter().find(|(_, v)| v.binding == at).expect("bound").0
        };
        let (motion, history) = (bound(0, MOTION_ENTRY.binding), bound(2, 0));
        for (k, entry) in module.entry_points.iter().enumerate().filter(|(_, e)| e.name.starts_with("fs_")) {
            let reads = |of: naga::Handle<naga::GlobalVariable>| !info.get_entry_point(k)[of].is_empty();
            assert_eq!(reads(motion), entry.name.starts_with("fs_moved_"), "{}: the motion", entry.name);
            assert_eq!(reads(history), entry.name.contains("steady_"), "{}: the history", entry.name);
        }
    }

    /// A label far behind `solid` (a rectangle of the scene in this frame,
    /// in pixels of a 960 x 540 surface), over the sky.
    struct Hidden {
        /// The camera of this frame and the last one.
        cameras: [Mat4; 2],
        /// Left and right side of what stands in front of the label.
        solid: [f32; 2],
        /// Its distance to the camera, in metres.
        distance: f32,
        /// A wall over the whole surface at this distance, behind `solid`
        /// and in front of the label, without a motion of its own.
        wall: Option<f32>,
        /// What the prepass gave it: normal and motion (`scene_motion`), and
        /// whether its readers go by the normal. None: no motion drawn.
        motion: Option<([f32; 4], bool)>,
        /// Pixels of the surface to a texel of the depth (upscaling).
        texel: u32,
        /// With the history of temporal anti-aliasing.
        steady: bool,
    }

    const SURFACE: [u32; 2] = [960, 540];

    /// [`Hidden`] drawn on the GPU: per pixel along the middle line of the
    /// surface, whether the scene hides the label, in this frame's own pass
    /// and on frame generation's frame.
    fn hidden_on_the_gpu(case: &Hidden) -> [Vec<bool>; 2] {
        use wgpu::util::DeviceExt;
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("the label test requires a GPU");
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let [w, h] = SURFACE;
        let target = |size: [u32; 2], format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("label test"),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        // the scene: `solid` over the wall or an empty depth, with its motion
        let scene_size = SURFACE.map(|side| side / case.texel);
        let depth = target(scene_size, wgpu::TextureFormat::Depth32Float).create_view(&Default::default());
        let normals = target(scene_size, crate::gtao::NORMAL_FORMAT).create_view(&Default::default());
        let depth_at = |distance: f32| case.cameras[0].project_point3(Vec3::X * distance).z;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("label test scene"),
            source: wgpu::ShaderSource::Wgsl(
                "struct Solid { motion: vec4<f32>, depth: vec4<f32> }
                @group(0) @binding(0) var<uniform> solid: Solid;
                @vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
                    let p = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0))[i];
                    return vec4<f32>(p, solid.depth.x, 1.0);
                }
                @fragment fn fs() -> @location(0) vec4<f32> { return solid.motion; }"
                    .into(),
            ),
        });
        let scene = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("label test scene"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(crate::gtao::NORMAL_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let motion = case.motion.map_or([0.0; 4], |(m, _)| m);
        let bind = |motion: [f32; 4], distance: f32| {
            let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("label test solid"),
                contents: bytemuck::cast_slice(&[motion, [depth_at(distance), 0.0, 0.0, 0.0]]),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("label test solid"),
                layout: &scene.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                }],
            })
        };
        let solid = bind(motion, case.distance);
        let wall = case.wall.map(|distance| bind([0.0; 4], distance));
        // the label: opaque white, larger than the surface, so that no side
        // of its own comes in however far it moves
        let mut egui = egui_wgpu::Renderer::new(&device, format, Default::default());
        let texture = egui::TextureId::Managed(0);
        let white = egui::ColorImage::filled([1, 1], Color32::WHITE);
        egui.update_texture(
            &device,
            &queue,
            texture,
            &egui::epaint::ImageDelta::full(white, egui::TextureOptions::NEAREST),
        );
        let all = Rect::from_min_max(pos2(-400.0, -400.0), pos2(w as f32 + 400.0, h as f32 + 400.0));
        let mut mesh = egui::Mesh::with_texture(texture);
        mesh.add_rect_with_uv(all, Rect::from_min_max(pos2(0.5, 0.5), pos2(0.5, 0.5)), Color32::WHITE);
        let mut label = [
            ClippedPrimitive {
                clip_rect: all,
                primitive: Primitive::Callback(egui::PaintCallback {
                    rect: all,
                    callback: Arc::new(At {
                        at: Some(Vec3::X * 60.0),
                        key: None,
                    }),
                }),
            },
            ClippedPrimitive {
                clip_rect: all,
                primitive: Primitive::Mesh(mesh),
            },
        ];
        let [now, last] = case.cameras;
        let view = LabelView {
            view_proj: now,
            pixels_per_point: 1.0,
            size: SURFACE,
            jitter: Vec2::ZERO,
            steady: case.steady.then_some(Steady { frame: 1, reset: false }),
            to_last: (last.as_dmat4() * now.as_dmat4().inverse()).as_mat4(),
            frame: 1,
            cut: false,
        };
        let mut labels = LabelDepth::new(&device, format);
        let motion = case.motion.map(|(_, by_normal)| SceneMotion { view: &normals, by_normal });
        labels.prepare(&device, &queue, &depth, motion, &mut label, &view);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("label test scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &normals,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&scene);
            if let Some(wall) = &wall {
                pass.set_bind_group(0, wall, &[]);
                pass.draw(0..3, 0..1);
            }
            pass.set_bind_group(0, &solid, &[]);
            let [left, right] = case.solid.map(|x| x as u32 / case.texel);
            pass.set_scissor_rect(left, 0, right - left, scene_size[1]);
            pass.draw(0..3, 0..1);
        }
        let pictures = [target(SURFACE, format), target(SURFACE, format)];
        let views = pictures.each_ref().map(|p| p.create_view(&Default::default()));
        labels.render(&mut encoder, &views[0], &egui);
        assert_eq!(labels.moved_history.is_some(), case.steady);
        assert!(labels.render_moved(&device, &mut encoder, &views[1], &egui));
        let row = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let lines = pictures.map(|picture| {
            let line = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("label test line"),
                size: crate::readback::readback_size(u64::from(row)),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &picture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y: h / 2, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &line,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: None,
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
            line
        });
        queue.submit([encoder.finish()]);
        for line in &lines {
            line.map_async(wgpu::MapMode::Read, .., |r| r.expect("label readback"));
        }
        device.poll(wgpu::PollType::wait_indefinitely()).expect("label GPU completion");
        let refused = pollster::block_on(scope.pop());
        assert!(refused.is_none(), "{refused:?}");
        lines.map(|line| {
            let bytes = line.get_mapped_range(..).expect("label line");
            bytes[..w as usize * 4].as_chunks::<4>().0.iter().map(|p| p[3] < 128).collect()
        })
    }

    /// Frame generation's frame cuts a label where that frame has what
    /// stands in front of it, not where this frame has it carried along by
    /// the label: the head of an avatar near the camera, which turns around
    /// it, hardly moves while the tag far behind crosses the screen, and
    /// the cut beside the head came and went with every other frame shown.
    #[test]
    #[ignore = "requires a GPU"]
    fn a_label_is_cut_where_the_generated_frame_has_what_hides_it() {
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 960.0 / 540.0, 0.1);
        let camera = |eye: Vec3, toward: Vec3| proj * glam::camera::rh::view::look_at_mat4(eye, eye + toward, Vec3::Z);
        let now = camera(Vec3::ZERO, Vec3::X);
        // last frame, the camera stood aside and looked at the point 3 m
        // ahead: it stays in place, the label 60 m ahead does not
        let around = |side: f32| {
            let eye = Vec3::new(0.0, side, 0.0);
            camera(eye, (Vec3::X * 3.0 - eye).normalize())
        };
        let turned = camera(Vec3::ZERO, Vec3::new(1.0, 0.06, 0.0));
        let head = |last: Mat4| Hidden {
            cameras: [now, last],
            solid: [420.0, 520.0],
            distance: 2.6,
            wall: None,
            motion: None,
            texel: 1,
            steady: false,
        };
        let walks = |dx: f32| Some(([0.0, 0.0, dx / 960.0, 0.0], false));
        let cases = [
            ("the camera around a head", head(around(0.12))),
            ("the other way", head(around(-0.12))),
            (
                "with the history",
                Hidden {
                    steady: true,
                    ..head(around(0.12))
                },
            ),
            (
                "upscaled",
                Hidden {
                    texel: 2,
                    ..head(around(-0.12))
                },
            ),
            (
                "the camera turns, past a wall",
                Hidden {
                    distance: 20.0,
                    ..head(turned)
                },
            ),
            // the camera still: only the motion says where they go
            (
                "a head that walks right",
                Hidden {
                    motion: walks(16.0),
                    ..head(now)
                },
            ),
            (
                "a head that walks left",
                Hidden {
                    motion: walks(-16.0),
                    ..head(now)
                },
            ),
            // the camera follows it: it stays, and says so with a motion of 0
            (
                "a head the camera follows",
                Hidden {
                    distance: 30.0,
                    motion: Some(([0.3, 0.4, 0.0, 0.0], true)),
                    ..head(turned)
                },
            ),
        ];
        // The same heads before a wall that hides the label: it stays hidden
        // along the whole line, also where the generated frame shows a strip
        // of the wall that the head covers in this frame, and that nothing
        // of this frame leads to.
        let before_a_wall = |case: Hidden| Hidden { wall: Some(10.0), ..case };
        let walled = [
            ("the camera around a head before a wall", head(around(0.12))),
            ("the other way before a wall", head(around(-0.12))),
            (
                "before a wall, with the history",
                Hidden {
                    steady: true,
                    ..head(around(0.12))
                },
            ),
            (
                "before a wall, upscaled",
                Hidden {
                    texel: 2,
                    ..head(around(-0.12))
                },
            ),
            (
                "a head that walks right before a wall",
                Hidden {
                    motion: walks(16.0),
                    ..head(now)
                },
            ),
            (
                "a head that walks left before a wall",
                Hidden {
                    motion: walks(-16.0),
                    ..head(now)
                },
            ),
        ];
        let mut seen_through = Vec::new();
        for (name, case) in walled {
            let [real, generated] = hidden_on_the_gpu(&before_a_wall(case));
            for (frame, hidden) in [("real", real), ("generated", generated)] {
                let shown: Vec<usize> = (0..hidden.len()).filter(|x| !hidden[*x]).collect();
                if let (Some(first), Some(last)) = (shown.first(), shown.last()) {
                    seen_through.push(format!("{name}, {frame} frame: {} px from {first} to {last}", shown.len()));
                }
            }
        }
        for (name, case) in cases {
            let [real, generated] = hidden_on_the_gpu(&case);
            let [now, last] = case.cameras;
            let to_last = (last.as_dmat4() * now.as_dmat4().inverse()).as_mat4();
            let half_back = |x: f32, distance: f32| {
                let depth = now.project_point3(Vec3::X * distance).z;
                half_way_back(to_last, Vec3::new(x / 480.0 - 1.0, 0.0, depth), SURFACE).x
            };
            let moved = case.solid.map(|x| match case.motion {
                Some((m, _)) => x - m[2] * 960.0 * 0.5,
                None => x + half_back(x, case.distance),
            });
            for (frame, hidden, sides) in [("real", &real, case.solid), ("generated", &generated, moved)] {
                let count = hidden.iter().filter(|h| **h).count();
                let first = hidden
                    .iter()
                    .position(|h| *h)
                    .unwrap_or_else(|| panic!("{name}, {frame} frame: nothing hidden"));
                let last = hidden.iter().rposition(|h| *h).unwrap_or(first);
                assert_eq!(count, last + 1 - first, "{name}, {frame} frame: hidden in one piece");
                for (found, expected) in [(first as f32, sides[0]), (last as f32 + 1.0, sides[1])] {
                    assert!(
                        (found - expected).abs() <= 1.0 + (case.texel - 1) as f32,
                        "{name}, {frame} frame: hidden from {first} to {}, not {sides:?}",
                        last + 1
                    );
                }
            }
            println!("{name}: {moved:?}, label {:.1}", half_back(480.0, 60.0));
        }
        assert!(seen_through.is_empty(), "the label shows through the wall: {seen_through:#?}");
    }
}

/// Several frames generated between two drawn ones ([`LabelDepth::render_moved_at`]).
#[cfg(test)]
mod several {
    use super::*;

    const COUNTS: std::ops::RangeInclusive<u32> = 1..=crate::fg_count::FG_FRAMES_MOST;

    #[test]
    fn the_frames_stand_evenly_from_the_last_one_to_this_one() {
        assert_eq!(part_back((1, 1)), 0.5, "the only one, half way");
        for count in COUNTS {
            let step = 1.0 / (count + 1) as f32;
            for nth in 1..=count {
                // (the first right after the last frame: most of the way back)
                let want = (count + 1 - nth) as f32 * step;
                assert!((part_back((nth, count)) - want).abs() < 1e-6, "{nth} of {count}");
            }
        }
    }

    #[test]
    fn a_label_steps_in_whole_pixels_and_a_line_does_not() {
        let way = Vec2::new(-10.0, 3.0);
        // a line's vertex, then a label's two, as `collect` leaves them
        let vertex = |shift: Vec2| Vertex {
            shift: shift.to_array(),
            ..bytemuck::Zeroable::zeroed()
        };
        let label = vertex(Back(way).at(0.5));
        let vertices = [vertex(way * 0.5), label, label];
        let mut moved = Vec::new();
        for (nth, line, whole) in [
            (1, Vec2::new(-7.5, 2.25), Vec2::new(-8.0, 2.0)),
            (2, Vec2::new(-5.0, 1.5), Vec2::new(-5.0, 2.0)),
            (3, Vec2::new(-2.5, 0.75), Vec2::new(-3.0, 1.0)),
        ] {
            moved_to(part_back((nth, 3)), &vertices, &[(1..3, Back(way))], &mut moved);
            let shifts: Vec<Vec2> = moved.iter().map(|v| Vec2::from(v.shift)).collect();
            assert_eq!(shifts, [line, whole, whole], "{nth} of 3");
        }
        assert_eq!(Back::default().at(0.75), Vec2::ZERO, "stands nowhere, or jumped");
    }

    #[test]
    fn the_shader_reads_the_same_part_from_the_instance() {
        let mut seen = std::collections::HashSet::new();
        for count in COUNTS {
            for nth in 1..=count {
                let instance = instance_of((nth, count));
                assert!(seen.insert(instance), "{nth} of {count}");
                // (`vs_moved` in shaders/labels.wgsl)
                let (n, c) = ((instance % 8 + 1) as f32, (instance / 8 + 1) as f32);
                assert_eq!(1.0 - n / (c + 1.0), part_back((nth, count)), "{nth} of {count}");
            }
        }
        assert_eq!(instance_of((1, 1)), 0, "the frame's own pass draws instance 0");
        let shader = include_str!("shaders/labels.wgsl");
        for line in ["instance % 8u + 1u", "instance / 8u + 1u", "1.0 - nth / (count + 1.0)"] {
            assert!(shader.contains(line), "{line}");
        }
    }

    #[test]
    fn each_label_collected_keeps_its_way_back() {
        let view = |frame, last: Mat4, now: Mat4| LabelView {
            view_proj: now,
            pixels_per_point: 1.0,
            size: [800, 600],
            jitter: Vec2::ZERO,
            steady: None,
            to_last: last * now.inverse(),
            frame,
            cut: false,
        };
        let (at, moved) = (Vec3::new(0.0, 0.0, -5.0), Vec3::new(0.4, 0.0, -5.0));
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 800.0 / 600.0, 0.1);
        let place = |p: Vec3| {
            let c = proj * p.extend(1.0);
            egui::pos2((c.x / c.w * 0.5 + 0.5) * 800.0, (0.5 - c.y / c.w * 0.5) * 600.0)
        };
        let label = |p: Vec3| {
            let mut mesh = egui::Mesh::default();
            mesh.add_colored_rect(egui::Rect::from_center_size(place(p), egui::vec2(40.0, 10.0)), egui::Color32::WHITE);
            let clip_rect = egui::Rect::EVERYTHING;
            [
                ClippedPrimitive {
                    clip_rect,
                    primitive: Primitive::Callback(egui::PaintCallback {
                        rect: egui::Rect::NOTHING,
                        callback: Arc::new(At { at: Some(p), key: Some(7) }),
                    }),
                },
                ClippedPrimitive {
                    clip_rect,
                    primitive: Primitive::Mesh(mesh),
                },
            ]
        };
        let mut places = Places::default();
        let mut vertices = Vec::new();
        for (frame, p) in [(1, at), (2, moved)] {
            vertices.clear();
            places.begin(frame, false);
            collect(
                &mut label(p),
                &view(frame, proj, proj),
                &mut places,
                &mut vertices,
                &mut Vec::new(),
                &mut Vec::new(),
            );
        }
        let way = place(at).x - place(moved).x;
        assert!(way < -20.0, "{way}");
        let [(label, back)] = &places.backs[..] else {
            panic!("one label: {:?}", places.backs);
        };
        assert_eq!(*label, 0..vertices.len());
        assert!((back.0.x - way).abs() < 1e-2, "{back:?} against {way}");
        for v in &vertices {
            assert_eq!(Vec2::from(v.shift), back.at(0.5));
        }
    }
}
