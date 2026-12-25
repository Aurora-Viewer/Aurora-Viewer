// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lldrawpoolavatar.cpp, newview/lldrawpoolavatar.h,
//   newview/llhudtext.cpp, newview/llhudtext.h, llcharacter/lljoint.cpp,
//   llcharacter/lljoint.h, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/llvoavatar.cpp, newview/llvoavatar.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Zi Ree (FS:Zi, avatar hitboxes)
//   newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Debug overlays drawn over the 3D view (Preferences › Debug): bounding
//! boxes, culling decisions, lights, glowing objects, reflection probes,
//! avatar skeletons and collision volumes, and detail levels. Lines are projected on the CPU and
//! painted by egui. The scene depth occludes the avatar hitboxes.

use super::hud::Projector;
use crate::scene::{LodInfo, Scene};
use crate::settings::DebugView;
use crate::world::World;
use egui::{Color32, Stroke};
use glam::{Mat4, Quat, Vec3};
use std::time::Instant;

/// Objects considered around the camera (nearest first).
const MAX_OBJECTS: usize = 600;
pub const RANGE: f32 = 96.0;
/// Detail levels: labels drawn at most, and how far from the pointer
/// (points) an object is labelled.
const LOD_LABELS: usize = 16;
const LOD_REACH: f32 = 150.0;
/// Height of a label line (points).
const LOD_LINE: f32 = 13.0;
const SKELETON_RANGE: f32 = 32.0;

const GREEN: Color32 = Color32::from_rgb(80, 220, 120);
const RED: Color32 = Color32::from_rgb(240, 70, 70);
const ORANGE: Color32 = Color32::from_rgb(245, 160, 50);
const GREY: Color32 = Color32::from_gray(140);

/// The hitbox frame the Legacy Viewer draws for Developer › Render Metadata ›
/// Avatar Hitboxes: the avatar's own position and rotation, half its scale
/// in either direction. Port of `LLDrawPoolAvatar::renderAvatars`
/// (indra/newview/lldrawpoolavatar.cpp, originally LGPL 2.1), gated by
/// `DebugRenderHitboxes` (indra/newview/app_settings/settings.xml).
fn avatar_hitbox_frame(pos: Vec3, rot: Quat, scale: Vec3) -> (Vec3, Quat, Vec3) {
    (pos, rot, scale * 0.5)
}

/// Rotation of the Legacy Viewer's hitbox: `LLViewerObject::getRotationRegion`
/// (indra/newview/llviewerobject.cpp, originally LGPL 2.1), the rotation the
/// simulator reported, composed with the parent's for a seated avatar. The
/// drawn body (`world.bodies`, FSAvatarAlign) turns toward where the avatar
/// goes and lags behind its turns; using it here made the box chase the
/// movement instead of holding the avatar's reported facing (#4510).
fn hitbox_rotation(world: &World, avatar: &crate::world::objects::Object, now: Instant) -> Option<Quat> {
    let rotation = if avatar.parent_id != 0 {
        let parent = world.objects.parent_of(avatar)?;
        let (_, seat_rotation, _) = Scene::object_transform_unshifted(world, parent, now)?;
        seat_rotation * avatar.rotation
    } else if avatar.full_id == world.agent_id && world.agent.has_local_control() {
        world.agent.body_rotation()
    } else {
        avatar.rotation
    };
    let length_squared = rotation.length_squared();
    (length_squared.is_finite() && length_squared > f32::EPSILON).then(|| rotation.normalize())
}

struct Lines<'a> {
    painter: egui::Painter,
    proj: &'a Projector,
    /// Stroke width (points).
    width: f32,
}

impl Lines<'_> {
    fn seg(&self, a: Vec3, b: Vec3, color: Color32) {
        if let (Some((pa, _)), Some((pb, _))) = (self.proj.project(a), self.proj.project(b)) {
            self.painter.line_segment([pa, pb], Stroke::new(self.width, color));
        }
    }

    /// Box from 8 corners in the (±x, ±y, ±z) order of `corner`.
    fn cube(&self, corner: impl Fn(f32, f32, f32) -> Vec3, color: Color32) {
        let s = [-1.0f32, 1.0];
        for &a in &s {
            for &b in &s {
                self.seg(corner(-1.0, a, b), corner(1.0, a, b), color);
                self.seg(corner(a, -1.0, b), corner(a, 1.0, b), color);
                self.seg(corner(a, b, -1.0), corner(a, b, 1.0), color);
            }
        }
    }

    fn obb(&self, pos: Vec3, rot: Quat, half: Vec3, color: Color32) {
        self.cube(|x, y, z| pos + rot * (half * Vec3::new(x, y, z)), color);
    }

    /// Keep each visible part of an edge, even when both ends leave the view.
    /// Mark it with the world endpoints for the scene depth test.
    fn hitbox(&self, ctx: &egui::Context, pos: Vec3, rot: Quat, half: Vec3, color: Color32) {
        let x = rot * (Vec3::X * half.x);
        let y = rot * (Vec3::Y * half.y);
        let z = rot * (Vec3::Z * half.z);
        let corners = [
            pos - x - y - z,
            pos + x - y - z,
            pos - x + y - z,
            pos + x + y - z,
            pos - x - y + z,
            pos + x - y + z,
            pos - x + y + z,
            pos + x + y + z,
        ];
        let clip = corners.map(|point| self.proj.view_proj * point.extend(1.0));
        let stroke = Stroke::new(self.width, color);
        for (a, b) in [
            (0, 1),
            (2, 3),
            (4, 5),
            (6, 7),
            (0, 2),
            (1, 3),
            (4, 6),
            (5, 7),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ] {
            if let Some(segment) = super::minimap::beacon_segment(clip[a], clip[b], self.proj) {
                aurora_render::world_line_at(ctx, corners[a], corners[b]);
                self.painter.line_segment(segment, stroke);
            }
        }
    }

    /// Sphere as its three great circles.
    fn sphere(&self, c: Vec3, r: f32, color: Color32) {
        const N: usize = 32;
        let pt = |axis: usize, i: usize| {
            let a = i as f32 / N as f32 * std::f32::consts::TAU;
            let (s, co) = a.sin_cos();
            c + r * match axis {
                0 => Vec3::new(co, s, 0.0),
                1 => Vec3::new(co, 0.0, s),
                _ => Vec3::new(0.0, co, s),
            }
        };
        for axis in 0..3 {
            for i in 0..N {
                self.seg(pt(axis, i), pt(axis, i + 1), color);
            }
        }
    }

    /// The unit sphere's three great circles through `m`: an ellipsoid when
    /// `m` scales unevenly (a collision volume).
    fn ellipsoid(&self, m: Mat4, color: Color32) {
        const N: usize = 24;
        let pt = |axis: usize, i: usize| {
            let a = i as f32 / N as f32 * std::f32::consts::TAU;
            let (s, co) = a.sin_cos();
            m.transform_point3(match axis {
                0 => Vec3::new(co, s, 0.0),
                1 => Vec3::new(co, 0.0, s),
                _ => Vec3::new(0.0, co, s),
            })
        };
        for axis in 0..3 {
            for i in 0..N {
                self.seg(pt(axis, i), pt(axis, i + 1), color);
            }
        }
    }

    /// Bounding sphere as the circle it covers on screen.
    fn screen_circle(&self, c: Vec3, r: f32, eye: Vec3, color: Color32) {
        let Some((pc, w)) = self.proj.project(c) else {
            return;
        };
        // radius in points: project a point r away, perpendicular to the view
        let side = (c - eye).cross(Vec3::Z).try_normalize().unwrap_or(Vec3::X);
        let rp = self
            .proj
            .project(c + side * r)
            .map(|(p, _)| p.distance(pc))
            .unwrap_or(r / w.max(0.01) * 500.0);
        self.painter.circle_stroke(pc, rp.max(1.5), Stroke::new(1.0, color));
    }

    fn label(&self, at: Vec3, text: &str, color: Color32) {
        if let Some((p, _)) = self.proj.project(at) {
            self.painter.text(
                p + egui::vec2(4.0, -4.0),
                egui::Align2::LEFT_BOTTOM,
                text,
                egui::FontId::proportional(10.0),
                color,
            );
        }
    }

    fn cross(&self, at: Vec3, size: f32, color: Color32) {
        if let Some((p, _)) = self.proj.project(at) {
            let s = Stroke::new(1.5, color);
            self.painter.line_segment([p - egui::vec2(size, 0.0), p + egui::vec2(size, 0.0)], s);
            self.painter.line_segment([p - egui::vec2(0.0, size), p + egui::vec2(0.0, size)], s);
        }
    }
}

/// Probes passed in: (origin, radius, kind, box world-to-unit, captured).
pub type ProbeList = Vec<(Vec3, f32, f32, Mat4, bool)>;

/// The label of a detail level, like Firestorm's "LOD Info" (LOD, Dist,
/// BiasedR): the level shown, the one the distance asks for when it is
/// another, that distance and the radius, and how many objects share them
/// (the rigged meshes an avatar wears are judged together).
fn lod_text(info: &LodInfo, count: usize) -> String {
    let mut s = format!("LOD {}", info.shown);
    if info.asked != info.shown {
        s.push_str(&format!(" → {}", info.asked));
    }
    s.push_str(&format!(
        " · d {} · r {}",
        aurora_i18n::number(info.distance as f64, 2),
        aurora_i18n::number(info.radius as f64, 2)
    ));
    if info.rigged {
        s.push_str(" · ");
        s.push_str(aurora_i18n::tr!("ui-debug-overlay-rigged"));
    }
    if count > 1 {
        s.push_str(&format!(" ×{count}"));
    }
    s
}

/// Green at the finest level, orange below it, red while the level shown
/// is not the one asked for (its geometry is on its way, or never came).
fn lod_color(info: &LodInfo) -> Color32 {
    if info.shown != info.asked {
        RED
    } else if info.shown >= 3 {
        GREEN
    } else {
        ORANGE
    }
}

/// The labels to draw: the objects that show within `reach` of the pointer,
/// those it is over first (the disc of their bounds), then the nearest to
/// it, `max` at most. `on_screen` gives where a point shows. Objects with
/// the same numbers (what an avatar wears) make one label, at the first of
/// them.
fn lod_labels(
    infos: &[LodInfo],
    pointer: egui::Pos2,
    reach: f32,
    max: usize,
    on_screen: impl Fn(Vec3) -> Option<egui::Pos2>,
) -> Vec<(egui::Pos2, LodInfo, usize)> {
    let mut near: Vec<((f32, f32), egui::Pos2, LodInfo)> = infos
        .iter()
        .filter_map(|i| {
            let p = on_screen(i.at)?;
            let d = p.distance(pointer);
            // (the size of its bounds on screen, from a point above it)
            let disc = on_screen(i.at + Vec3::Z * i.bounds).map_or(0.0, |q| q.distance(p));
            let outside = (d - disc).max(0.0);
            (outside <= reach).then_some(((outside, d), p, *i))
        })
        .collect();
    near.sort_by(|a, b| a.0.0.total_cmp(&b.0.0).then(a.0.1.total_cmp(&b.0.1)));
    let mut out: Vec<(egui::Pos2, LodInfo, usize)> = Vec::new();
    for (_, p, info) in near {
        let same = |o: &LodInfo| {
            o.rigged
                && info.rigged
                && (o.shown, o.asked) == (info.shown, info.asked)
                && o.radius == info.radius
                && o.distance == info.distance
        };
        if let Some(group) = out.iter_mut().find(|(_, o, _)| same(o)) {
            group.2 += 1;
        } else if out.len() < max {
            out.push((p, info, 1));
        }
    }
    // one under the other where they would cover each other
    out.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
    for i in 1..out.len() {
        let (above, here) = (out[i - 1].0, out[i].0);
        if (here.x - above.x).abs() < 170.0 && here.y < above.y + LOD_LINE {
            out[i].0.y = above.y + LOD_LINE;
        }
    }
    out
}

/// Whether the debug text of object `idx` shows: LLViewerObject::setDebugText
/// (indra/newview/llviewerobject.cpp) writes it in the object's LLHUDText,
/// which LLHUDText::setString (llhudtext.cpp) empties when
/// RlvActions::canShowHoverText refuses the object (@showhovertextall,
/// @showhovertextworld or @showhovertexthud, @showhovertext:<object>).
fn debug_text_shown(world: &World, idx: usize, hud: bool) -> bool {
    world.objects.get(idx).is_none_or(|o| world.rlva.hover_visible(o.full_id, hud))
}

/// The bounds (centre, radius) of the drawn objects (`idx`, centre, radius,
/// on the HUD) whose debug text RLVa hides (`debug_text_shown`).
fn hidden_debug_texts(world: &World, drawn: impl Iterator<Item = (usize, Vec3, f32, bool)>) -> Vec<(Vec3, f32)> {
    if !world.rlva.enabled() {
        return Vec::new();
    }
    drawn
        .filter(|&(idx, _, _, hud)| !debug_text_shown(world, idx, hud))
        .map(|(_, center, radius, _)| (center, radius))
        .collect()
}

/// O10: the avatars' hitboxes (LLDrawPoolAvatar::renderAvatars, not for
/// control avatars), in the colour of their minimap dot and 2 points wide
/// like the Legacy Viewer's, hidden by what the scene has in front of them
/// as its depth-tested boxes are. Painted with the world, before its end
/// marker: the overlay's own layer draws over everything. Visual parity
/// only: picking still tests the fixed click box (scene::picking).
pub fn draw_hitboxes(ctx: &egui::Context, world: &World, scene: &Scene, proj: &Projector, eye: Vec3, dv: &DebugView) {
    if !dv.avatar_hitboxes {
        return;
    }
    let now = Instant::now();
    let wide = Lines {
        painter: super::hud::world_painter(ctx),
        proj,
        width: 2.0,
    };
    let range_squared = scene.draw_distance * scene.draw_distance;
    for (idx, o) in world.objects.avatars() {
        if !scene
            .gpu
            .get(idx)
            .is_some_and(|gpu| gpu.is_avatar && !gpu.hidden && !gpu.unseen && !gpu.parcel_hidden && !gpu.rlva_hidden)
        {
            continue;
        }
        // The Legacy Viewer draws the box at the simulator's object position
        // (`getPositionAgent`): the hover, shape and water offsets only lift
        // the drawn body (`LLVOAvatar::updateCharacter`), never the box.
        let Some((pp, _, _)) = Scene::object_transform_unshifted(world, idx, now) else {
            continue;
        };
        if !pp.is_finite() || pp.distance_squared(eye) > range_squared || !world.parcel_object_visible(idx) {
            continue;
        }
        let Some(rot) = hitbox_rotation(world, o, now) else {
            continue;
        };
        let (pos, rot, half) = avatar_hitbox_frame(pp, rot, o.scale);
        wide.hitbox(ctx, pos, rot, half, super::minimap::avatar_color(world, &o.full_id));
    }
    aurora_render::world_label_at(ctx, None);
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    ctx: &egui::Context,
    world: &World,
    scene: &Scene,
    proj: &Projector,
    eye: Vec3,
    dv: &DebugView,
    probes: Option<ProbeList>,
    lod: &[LodInfo],
) {
    if !dv.any_overlay() {
        return;
    }
    let lines = Lines {
        painter: ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("debug_overlay"))),
        proj,
        width: 1.0,
    };
    let now = Instant::now();

    if dv.lod_info {
        let pointer = ctx.input(|i| i.pointer.latest_pos()).unwrap_or_else(|| ctx.content_rect().center());
        let font = egui::FontId::proportional(11.0);
        let hidden = hidden_debug_texts(world, scene.gpu.iter().enumerate().map(|(i, g)| (i, g.center, g.radius, g.hud)));
        let lod: Vec<LodInfo> = lod.iter().filter(|i| !hidden.contains(&(i.at, i.bounds))).copied().collect();
        for (at, info, count) in lod_labels(&lod, pointer, LOD_REACH, LOD_LABELS, |p| proj.project(p).map(|(p, _)| p)) {
            let text = lod_text(&info, count);
            // (a dark copy under it: the label is read over any scene)
            let shadow = Color32::from_black_alpha(200);
            lines
                .painter
                .text(at + egui::vec2(5.0, 1.0), egui::Align2::LEFT_CENTER, &text, font.clone(), shadow);
            lines.painter.text(
                at + egui::vec2(4.0, 0.0),
                egui::Align2::LEFT_CENTER,
                &text,
                font.clone(),
                lod_color(&info),
            );
            lines.painter.circle_filled(at, 2.0, lod_color(&info));
        }
    }

    // objects near the camera, nearest first
    let mut near: Vec<(f32, usize)> = scene
        .gpu
        .iter()
        .enumerate()
        .filter(|(_, g)| !g.faces.is_empty() && !g.hud)
        .map(|(i, g)| (g.center.distance(eye), i))
        .filter(|(d, _)| *d < RANGE)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.truncate(MAX_OBJECTS);

    for &(_, idx) in &near {
        let Some(g) = scene.gpu.get(idx) else {
            continue;
        };
        let Some(o) = world.objects.get(idx) else {
            continue;
        };
        // worn objects and rigged meshes follow their avatar's box
        let worn = g.owner_avatar.is_some() || g.rigged;
        if dv.bounds
            && !worn
            && let Some((pos, rot, _)) = Scene::object_transform(world, idx, now, 0)
        {
            let half = if g.is_avatar {
                Vec3::new(0.3, 0.3, o.scale.z.max(1.0) * 0.5)
            } else {
                o.scale * 0.5
            };
            lines.obb(pos, rot, half, Color32::from_rgb(94, 234, 212));
        }
        if dv.glow_objects
            && g.faces.iter().any(|f| f.glow)
            && let Some((pos, rot, _)) = Scene::object_transform(world, idx, now, 0)
        {
            if worn {
                lines.screen_circle(g.center, g.radius, eye, ORANGE);
            } else {
                lines.obb(pos, rot, o.scale * 0.5, ORANGE);
            }
        }
        if dv.culling {
            // the decision build_lists made, on the sphere it tested
            let (color, why) = match &scene.last_cull {
                Some(v) => {
                    let d = (g.center - v.eye).length();
                    if d - g.radius > scene.draw_distance && !g.is_avatar {
                        (ORANGE, "distance")
                    } else if !v.sphere_visible(g.center, g.radius) {
                        (RED, aurora_i18n::tr!("ui-debug-overlay-outside-view"))
                    } else if v.pixel_size(g.center, g.radius) < 1.5 && !g.is_avatar {
                        (GREY, aurora_i18n::tr!("ui-debug-overlay-too-small"))
                    } else {
                        (GREEN, "")
                    }
                }
                None => (GREY, ""),
            };
            lines.screen_circle(g.center, g.radius, eye, color);
            if !why.is_empty() && g.center.distance(eye) < 24.0 && debug_text_shown(world, idx, false) {
                lines.label(g.center, why, color);
            }
        }
    }

    if dv.lights {
        for (idx, o) in world.objects.iter() {
            let Some(l) = o.extra.light else {
                continue;
            };
            let Some(g) = scene.gpu.get(idx) else {
                continue;
            };
            if g.hud || g.center.distance(eye) > RANGE {
                continue;
            }
            let c = Color32::from_rgb(
                (l.color[0].clamp(0.0, 1.0) * 255.0) as u8,
                (l.color[1].clamp(0.0, 1.0) * 255.0) as u8,
                (l.color[2].clamp(0.0, 1.0) * 255.0) as u8,
            );
            lines.cross(g.center, 6.0, c);
            lines.sphere(g.center, l.radius, c.gamma_multiply(0.7));
            if g.center.distance(eye) < 24.0 && debug_text_shown(world, idx, false) {
                lines.label(
                    g.center,
                    &aurora_i18n::tr!(
                        "status-m-falling",
                        value0 = aurora_i18n::number_text(&format!("{:.1}", l.radius)),
                        value1 = aurora_i18n::number_text(&format!("{:.2}", l.falloff))
                    ),
                    c,
                );
            }
        }
    }

    if let (true, Some(list)) = (dv.probes, probes) {
        for (origin, radius, kind, box_inv, done) in list {
            if origin.distance(eye) > RANGE + radius {
                continue;
            }
            let color = match (kind, done) {
                (_, false) => GREY,
                (0.0, _) => Color32::from_rgb(94, 234, 212),
                _ => Color32::from_rgb(139, 92, 246),
            };
            lines.cross(origin, 5.0, color);
            if kind < 0.0 {
                let m = box_inv.inverse();
                lines.cube(|x, y, z| m.transform_point3(Vec3::new(x, y, z)), color);
            } else {
                lines.sphere(origin, radius, color);
            }
        }
    }

    if dv.skeletons
        && let Some(skeleton) = &world.avatar_lib.skeleton
    {
        let rig = &world.avatar_lib.rig;
        let bones = skeleton_bones(skeleton, rig.len());
        let rest: Vec<Mat4> = rig.default_world_inv.iter().map(Mat4::inverse).collect();
        let pelvis = world.avatar_lib.pelvis;
        // every skeleton posed this frame, avatars and animesh alike, placed
        // by the model matrix their rigged meshes are drawn with
        for (owner, poses) in &world.avatar_poses {
            let Some(&model) = world.avatar_models.get(owner) else {
                continue;
            };
            if model.transform_point3(pelvis).distance(eye) > SKELETON_RANGE {
                continue;
            }
            for (a, b) in bone_segments(&bones, poses, &rest, model) {
                lines.seg(a, b, BONE);
            }
        }
    }

    if dv.collision_volumes
        && let Some(skeleton) = &world.avatar_lib.skeleton
    {
        let rig = &world.avatar_lib.rig;
        let volumes = collision_volumes(skeleton, rig.len());
        let rest: Vec<Mat4> = rig.default_world_inv.iter().map(Mat4::inverse).collect();
        let pelvis = world.avatar_lib.pelvis;
        for (owner, poses) in &world.avatar_poses {
            let Some(&model) = world.avatar_models.get(owner) else {
                continue;
            };
            if model.transform_point3(pelvis).distance(eye) > SKELETON_RANGE {
                continue;
            }
            // red for an animated object's skeleton (isControlAvatar)
            let animesh = world
                .objects
                .index_of_uuid(owner)
                .and_then(|i| world.objects.get(i))
                .is_some_and(|o| !o.is_avatar());
            let color = if animesh { CV_ANIMESH } else { CV_AVATAR };
            for (volume, end) in collision_frames(&volumes, poses, &rest, model) {
                lines.ellipsoid(volume, color);
                lines.seg(volume.transform_point3(Vec3::ZERO), volume.transform_point3(end), color);
                lines.ellipsoid(volume * Mat4::from_scale(Vec3::splat(CV_DOT)), CV_DOT_COLOR);
            }
        }
    }
}

/// LLVOAvatar::renderCollisionVolumes' colours of a part seen through the
/// body (the overlay has no depth test, as for the bones): blue for an
/// avatar, red for an animated object, the centre dot white.
const CV_AVATAR: Color32 = Color32::from_rgb(0, 0, 255);
const CV_ANIMESH: Color32 = Color32::from_rgb(255, 0, 0);
const CV_DOT_COLOR: Color32 = Color32::from_rgb(255, 255, 255);
/// The centre dot's scale in the volume's own frame (center_dot_scale).
const CV_DOT: f32 = 0.05;

/// The collision volumes of avatar_skeleton.xml, with their end in their own
/// space, at their rig index (the rig's joints are the file's, in order).
fn collision_volumes(skeleton: &aurora_assets::Skeleton, joints: usize) -> Vec<(usize, Vec3)> {
    skeleton
        .joints
        .iter()
        .take(joints)
        .enumerate()
        .filter(|(_, joint)| joint.is_collision_volume)
        .map(|(index, joint)| (index, joint.end))
        .collect()
}

/// Port of LLVOAvatar::renderCollisionVolumes (indra/newview/llvoavatar.cpp,
/// originally LGPL 2.1): each volume's posed world matrix, its own scale
/// included (LLXformMatrix), so the unit sphere drawn through it is the
/// volume's ellipsoid; with the volume's end, the line drawn from its centre.
fn collision_frames<'a>(
    volumes: &'a [(usize, Vec3)],
    poses: &'a [Mat4],
    rest: &'a [Mat4],
    model: Mat4,
) -> impl Iterator<Item = (Mat4, Vec3)> + 'a {
    volumes
        .iter()
        .filter_map(move |&(joint, end)| Some((model * *poses.get(joint)? * *rest.get(joint)?, end)))
}

/// The colour of a bone (LLVOAvatar::renderBones' OTHER_COLOR_OCCLUDED: the
/// overlay has no depth test, so the colour of a bone seen through the body).
const BONE: Color32 = Color32::from_rgb(0, 255, 0);

/// The bones the skeleton view draws, with their end in their own space:
/// every bone of avatar_skeleton.xml, neither a collision volume nor an
/// attachment point the rig adds after them. The rig's joints are the
/// skeleton file's in the same order (`anim::Rig::new`). Read from the file,
/// not from the rig's names: those also hold the aliases ("hip", "lCollar",
/// "avatar_mPelvis"…), and a joint met under an alias was left out.
fn skeleton_bones(skeleton: &aurora_assets::Skeleton, joints: usize) -> Vec<(usize, Vec3)> {
    skeleton
        .joints
        .iter()
        .take(joints)
        .enumerate()
        .filter(|(_, joint)| !joint.is_collision_volume)
        .map(|(index, joint)| (index, joint.end))
        .collect()
}

/// Port of LLVOAvatar::renderBones (indra/newview/llvoavatar.cpp, originally
/// LGPL 2.1): each bone from its origin to its end (LLJoint::getEnd), both
/// through the joint's posed world matrix. `poses` are the scene's rest to
/// posed matrices (`World::avatar_poses`), `rest` the default rig's joint
/// matrices, `model` the skeleton's place in the world
/// (`World::avatar_models`).
fn bone_segments<'a>(
    bones: &'a [(usize, Vec3)],
    poses: &'a [Mat4],
    rest: &'a [Mat4],
    model: Mat4,
) -> impl Iterator<Item = (Vec3, Vec3)> + 'a {
    bones.iter().filter_map(move |&(joint, end)| {
        let world = model * *poses.get(joint)? * *rest.get(joint)?;
        Some((world.transform_point3(Vec3::ZERO), world.transform_point3(end)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(x: f32, shown: u8, asked: u8, distance: f32, rigged: bool) -> LodInfo {
        LodInfo {
            at: Vec3::new(x, 0.0, 0.0),
            bounds: 0.0,
            shown,
            asked,
            radius: 1.25,
            distance,
            rigged,
        }
    }

    /// Every bone of the skeleton file is drawn, those with aliases included
    /// ("hip", "abdomen", "lCollar"…), and no collision volume nor
    /// attachment point.
    #[test]
    fn the_skeleton_view_draws_every_bone_of_the_skeleton_file() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let skeleton = lib.skeleton.as_ref().expect("the skeleton file");
        let bones = skeleton_bones(skeleton, lib.rig.len());
        let expected = skeleton.joints.iter().filter(|j| !j.is_collision_volume).count();
        assert!(expected > 130, "{expected}");
        assert_eq!(bones.len(), expected);
        for name in [
            "mPelvis",
            "mTorso",
            "mChest",
            "mNeck",
            "mHead",
            "mCollarLeft",
            "mShoulderLeft",
            "mHipRight",
            "mFaceRoot",
        ] {
            let joint = lib.rig.names[name];
            assert_eq!(lib.rig.canonical_names[joint], name);
            assert!(bones.iter().any(|b| b.0 == joint), "{name} is missing");
        }
        for (index, joint) in skeleton.joints.iter().enumerate() {
            assert_eq!(bones.iter().any(|b| b.0 == index), !joint.is_collision_volume, "{}", joint.name);
        }
        assert!(bones.iter().all(|b| b.0 < skeleton.joints.len()));
    }

    /// A bone goes from its posed origin to its posed end, placed by the
    /// skeleton's model matrix; a joint without a pose is not drawn.
    #[test]
    fn a_bone_runs_from_its_posed_origin_to_its_end() {
        let hip = Vec3::new(0.0, 0.0, 1.0);
        let bones = [(0, Vec3::new(0.5, 0.0, 0.0)), (1, Vec3::X)];
        let rest = [Mat4::from_translation(hip), Mat4::IDENTITY];
        // a quarter turn about the hip, and the figure standing at (10, 0, 0)
        let turn = Mat4::from_translation(hip) * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2) * Mat4::from_translation(-hip);
        let model = Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0)) * Mat4::from_translation(-hip);
        let segments: Vec<_> = bone_segments(&bones, &[turn], &rest, model).collect();
        assert_eq!(segments.len(), 1);
        let (a, b) = segments[0];
        assert!(a.abs_diff_eq(Vec3::new(10.0, 0.0, 0.0), 1e-5), "{a}");
        assert!(b.abs_diff_eq(Vec3::new(10.0, 0.5, 0.0), 1e-5), "{b}");
    }

    /// The collision skeleton draws the skeleton file's collision volumes,
    /// and no bone.
    #[test]
    fn the_collision_view_draws_every_collision_volume() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let skeleton = lib.skeleton.as_ref().expect("the skeleton file");
        let volumes = collision_volumes(skeleton, lib.rig.len());
        let expected = skeleton.joints.iter().filter(|j| j.is_collision_volume).count();
        assert!(expected >= 26, "{expected}");
        assert_eq!(volumes.len(), expected);
        for name in ["PELVIS", "CHEST", "HEAD", "L_UPPER_ARM", "R_FOOT"] {
            let joint = lib.rig.names[name];
            assert!(volumes.iter().any(|v| v.0 == joint), "{name} is missing");
        }
        for (index, _) in &volumes {
            assert!(skeleton.joints[*index].is_collision_volume);
        }
    }

    /// A volume keeps its own scale: the unit sphere through its matrix is
    /// its ellipsoid, posed and placed like the bones.
    #[test]
    fn a_collision_volume_is_its_scaled_posed_frame() {
        let volumes = [(0, Vec3::new(0.0, 0.0, 1.0))];
        let rest = [Mat4::from_scale_rotation_translation(
            Vec3::new(0.1, 0.2, 0.3),
            Quat::IDENTITY,
            Vec3::Z,
        )];
        let turn = Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let model = Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0));
        let frames: Vec<_> = collision_frames(&volumes, &[turn], &rest, model).collect();
        assert_eq!(frames.len(), 1);
        let (m, end) = frames[0];
        let centre = m.transform_point3(Vec3::ZERO);
        assert!(centre.abs_diff_eq(Vec3::new(10.0, 0.0, 1.0), 1e-5), "{centre}");
        // x of the volume (0.1) now along y, y (0.2) along -x
        assert!(m.transform_point3(Vec3::X).abs_diff_eq(Vec3::new(10.0, 0.1, 1.0), 1e-5));
        assert!(m.transform_point3(Vec3::Y).abs_diff_eq(Vec3::new(9.8, 0.0, 1.0), 1e-5));
        assert!(m.transform_point3(end).abs_diff_eq(Vec3::new(10.0, 0.0, 1.3), 1e-5));
        // a joint the pose does not have is skipped
        assert_eq!(collision_frames(&[(3, Vec3::ZERO)], &[turn], &rest, model).count(), 0);
    }

    #[test]
    fn a_label_tells_the_level_and_what_it_comes_from() {
        // (numbers and words in the language the tests run in)
        let n = |v: f64| aurora_i18n::number(v, 2);
        let r = n(1.25);
        assert_eq!(lod_text(&info(0.0, 3, 3, 12.5, false), 1), format!("LOD 3 · d {} · r {r}", n(12.5)));
        assert_eq!(
            lod_text(&info(0.0, 1, 2, 40.0, false), 1),
            format!("LOD 1 → 2 · d {} · r {r}", n(40.0))
        );
        assert_eq!(
            lod_text(&info(0.0, 2, 2, 23.0, true), 6),
            format!("LOD 2 · d {} · r {r} · {} ×6", n(23.0), aurora_i18n::tr!("ui-debug-overlay-rigged"))
        );
        assert_eq!(lod_color(&info(0.0, 3, 3, 1.0, false)), GREEN);
        assert_eq!(lod_color(&info(0.0, 2, 2, 1.0, false)), ORANGE);
        assert_eq!(lod_color(&info(0.0, 2, 3, 1.0, false)), RED);
    }

    #[test]
    fn labels_are_those_around_the_pointer() {
        // objects along x, shown where they are (1 m = 1 point)
        let on_screen = |p: Vec3| (p.x >= 0.0).then_some(egui::pos2(p.x, 100.0));
        let infos = [
            info(500.0, 3, 3, 10.0, false),
            info(520.0, 2, 2, 30.0, false),
            // behind the camera: not shown
            info(-5.0, 2, 2, 30.0, false),
            // too far from the pointer
            info(900.0, 1, 1, 80.0, false),
            // three rigged meshes of one avatar, and one of another
            info(560.0, 2, 2, 25.0, true),
            info(561.0, 2, 2, 25.0, true),
            info(562.0, 2, 2, 25.0, true),
            info(563.0, 2, 2, 26.0, true),
        ];
        let labels = lod_labels(&infos, egui::pos2(510.0, 100.0), 150.0, 16, on_screen);
        assert_eq!(labels.len(), 4);
        let counts: Vec<usize> = labels.iter().map(|l| l.2).collect();
        assert_eq!(counts.iter().sum::<usize>(), 6);
        assert!(counts.contains(&3), "{counts:?}");
        // none over another: a line apart where they are close
        for (i, a) in labels.iter().enumerate() {
            for b in &labels[i + 1..] {
                assert!((a.0.y - b.0.y).abs() >= LOD_LINE - 0.01, "{:?} {:?}", a.0, b.0);
            }
        }
        // no more than asked, the nearest to the pointer first
        let two = lod_labels(&infos, egui::pos2(510.0, 100.0), 150.0, 2, on_screen);
        assert_eq!(two.len(), 2);
        assert!(two.iter().all(|l| !l.1.rigged || l.2 == 3), "{two:?}");
        // a large object the pointer is over comes before a small one nearer
        // to it: its centre is far, its bounds are under the pointer
        let on_plane = |p: Vec3| Some(egui::pos2(p.x, 100.0 - p.z));
        let mut large = info(100.0, 1, 1, 60.0, false);
        large.bounds = 300.0;
        let small = info(400.0, 3, 3, 5.0, false);
        let first = lod_labels(&[small, large], egui::pos2(380.0, 100.0), 150.0, 1, on_plane);
        assert_eq!(first[0].1.shown, 1);
    }

    #[test]
    fn the_hitbox_follows_the_avatars_own_frame_like_the_legacy_viewer() {
        // half the avatar's scale in either direction, kept oriented
        let (pos, rot, half) = avatar_hitbox_frame(
            Vec3::new(10.0, 4.0, 1.0),
            Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            Vec3::new(0.6, 0.6, 1.9),
        );
        assert!(pos.abs_diff_eq(Vec3::new(10.0, 4.0, 1.0), 1e-6));
        assert!(rot.abs_diff_eq(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), 1e-6));
        assert!(half.abs_diff_eq(Vec3::new(0.3, 0.3, 0.95), 1e-6));
        // the corners reach the rotated half extents, not an axis-aligned box
        let corner = pos + rot * (half * Vec3::new(1.0, 1.0, 1.0));
        assert!(corner.abs_diff_eq(Vec3::new(9.7, 4.3, 1.95), 1e-5), "{corner}");
    }

    /// Visible portions of hitbox edges survive clipping at the screen edge
    /// and the camera plane. Each drawn edge has one depth marker.
    #[test]
    fn a_hitbox_draws_its_edges_only_while_on_screen() {
        let paint = |view_proj: Mat4, pos: Vec3, half: Vec3| {
            let ctx = egui::Context::default();
            let proj = Projector {
                view_proj,
                width: 800.0,
                height: 600.0,
                ppp: 1.0,
            };
            let mut output = ctx.run_ui(Default::default(), |_| {
                let lines = Lines {
                    painter: crate::ui::hud::world_painter(&ctx),
                    proj: &proj,
                    width: 2.0,
                };
                lines.hitbox(&ctx, pos, Quat::IDENTITY, half, RED);
            });
            output.textures_delta.clear();
            let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
            let mut marks = 0;
            let mut meshes = 0;
            for p in &primitives {
                match &p.primitive {
                    egui::epaint::Primitive::Callback(_) => marks += 1,
                    egui::epaint::Primitive::Mesh(_) => meshes += 1,
                }
            }
            (marks, meshes)
        };
        let small = Vec3::splat(0.25);
        assert_eq!(paint(Mat4::IDENTITY, Vec3::ZERO, small), (12, 12));
        assert_eq!(paint(Mat4::IDENTITY, Vec3::X, small), (8, 8));
        // All eight corners are off-screen but four edges cross the view.
        assert_eq!(paint(Mat4::IDENTITY, Vec3::ZERO, Vec3::new(2.0, 0.25, 0.25)), (4, 4));
        assert_eq!(paint(Mat4::IDENTITY, Vec3::X * 2.0, small), (0, 0));
        let perspective = glam::camera::rh::proj::directx::perspective_infinite_reverse(std::f32::consts::FRAC_PI_2, 1.0, 0.1);
        assert_eq!(paint(perspective, -Vec3::Z * 0.2, Vec3::new(0.12, 0.12, 0.3)), (8, 8));
        assert_eq!(paint(perspective, Vec3::Z, small), (0, 0));
        assert_eq!(paint(Mat4::IDENTITY, Vec3::splat(f32::NAN), small), (0, 0));
    }

    #[test]
    fn hitbox_rotation_uses_the_reported_facing_in_the_linked_seats_frame() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        for frame in [250, 300] {
            for event in crate::demo::sit_events(frame) {
                if let aurora_net::NetEvent::ObjectUpdates { handle, .. } = &event {
                    world.main_region = Some(*handle);
                }
                world.apply(event);
            }
        }
        let idx = world.objects.index_of_uuid(&world.agent_id).expect("avatar");
        world.objects.get_mut(idx).expect("avatar").parent_id = 951;
        let seat = world.objects.parent_of(world.objects.get(idx).expect("avatar")).expect("seat");
        let root = world
            .objects
            .parent_of(world.objects.get(seat).expect("seat"))
            .expect("linkset root");
        let root_rotation = Quat::from_rotation_x(0.7);
        let seat_rotation = Quat::from_rotation_z(0.5);
        let reported = Quat::from_rotation_y(0.9);
        world.objects.get_mut(root).expect("linkset root").rotation = root_rotation;
        world.objects.get_mut(seat).expect("seat").rotation = seat_rotation;
        world.objects.get_mut(idx).expect("avatar").rotation = reported;
        let now = Instant::now();
        let avatar = world.objects.get(idx).expect("avatar");
        let seated = hitbox_rotation(&world, avatar, now).expect("seated rotation");
        assert!(seated.abs_diff_eq(root_rotation * seat_rotation * reported, 1e-6), "{seated:?}");
        world.objects.get_mut(idx).expect("avatar").parent_id = 0;
        world.agent_id = uuid::Uuid::nil();
        let standing = hitbox_rotation(&world, world.objects.get(idx).expect("avatar"), now).expect("standing rotation");
        assert!(standing.abs_diff_eq(reported, 1e-6), "{standing:?}");
    }

    #[test]
    fn hitboxes_follow_draw_distance_and_scene_visibility() {
        let lib = std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        let mut avatar = crate::demo::action_avatar(false);
        avatar.position = Vec3::ZERO;
        avatar.scale = Vec3::splat(0.5);
        let id = avatar.full_id;
        world.apply(aurora_net::NetEvent::MainRegionChanged { handle: 1 });
        world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle: 1,
            objects: vec![avatar],
        });
        let idx = world.objects.index_of_uuid(&id).expect("avatar");
        let mut scene = Scene::new(std::path::PathBuf::new(), lib);
        scene.gpu.resize_with(idx + 1, Default::default);
        scene.gpu[idx].is_avatar = true;
        let dv = DebugView {
            avatar_hitboxes: true,
            ..Default::default()
        };
        let paints_box = |scene: &Scene| {
            let ctx = egui::Context::default();
            let proj = Projector {
                view_proj: Mat4::IDENTITY,
                width: 800.0,
                height: 600.0,
                ppp: 1.0,
            };
            let mut output = ctx.run_ui(Default::default(), |_| {
                draw_hitboxes(&ctx, &world, scene, &proj, Vec3::X * 40.0, &dv);
            });
            output.textures_delta.clear();
            ctx.tessellate(output.shapes, output.pixels_per_point)
                .into_iter()
                .any(|p| matches!(p.primitive, egui::epaint::Primitive::Mesh(_)))
        };
        scene.draw_distance = 32.0;
        assert!(!paints_box(&scene));
        scene.draw_distance = 64.0;
        assert!(paints_box(&scene));
        scene.gpu[idx].parcel_hidden = true;
        assert!(!paints_box(&scene));
        scene.gpu[idx].parcel_hidden = false;
        scene.gpu[idx].hidden = true;
        assert!(!paints_box(&scene));
    }

    /// The hitbox stays on the simulator's object position when hover height
    /// lifts the drawn body, like the Legacy Viewer: it draws the box at
    /// `getPositionAgent` while the hover offset only moves the render root
    /// (`LLDrawPoolAvatar::renderAvatars`, `LLVOAvatar::updateCharacter` in
    /// indra/newview).
    #[test]
    fn the_hitbox_ignores_hover_height_like_the_legacy_viewer() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let id = uuid::Uuid::from_u128(0xB0B0_2026_1127);
        let mut avatar = crate::demo::action_avatar(false);
        avatar.full_id = id;
        let sim_z = avatar.position.z;
        world.apply(aurora_net::NetEvent::MainRegionChanged { handle: 1 });
        world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle: 1,
            objects: vec![avatar],
        });
        world.apply(aurora_net::NetEvent::Appearance(aurora_net::AvatarAppearance {
            avatar_id: id,
            texture_entry: None,
            visual_params: vec![128; 6],
            cof_version: 1,
            appearance_version: 1,
            hover_height: 0.5,
            attachments: Vec::new(),
        }));
        let hover = world.appearance_hover(&id);
        assert!((hover - 0.5).abs() < 1e-6, "the fixture must hover, got {hover}");
        let idx = world.objects.index_of_uuid(&id).expect("avatar");
        let now = Instant::now();
        let shifted = Scene::object_transform(&world, idx, now, 0).expect("avatar").0;
        let raw = Scene::object_transform_unshifted(&world, idx, now).expect("avatar").0;
        assert!((raw.z - sim_z).abs() < 1e-4, "the box sits on the sim position: {}", raw.z);
        assert!(
            (shifted.z - raw.z - hover).abs() < 1e-4,
            "hover lifts the drawn body, never the box: {} vs {hover}",
            shifted.z - raw.z
        );
    }

    /// The debug texts go where the floating text goes
    /// (LLViewerObject::setDebugText): an object @showhovertext names, then
    /// every world object under @showhovertextworld, loses them; a HUD's
    /// stays under @showhovertextworld.
    #[test]
    fn debug_texts_are_hidden_with_the_floating_texts() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let objects: Vec<(usize, uuid::Uuid)> = world
            .objects
            .iter()
            .filter(|(_, o)| !o.is_avatar())
            .take(2)
            .map(|(i, o)| (i, o.full_id))
            .collect();
        let [(a, id), (b, _)] = objects[..] else {
            panic!("the demo has objects");
        };
        let drawn = || [(a, Vec3::X, 1.0, false), (b, Vec3::Y, 2.0, false), (b, Vec3::Z, 3.0, true)].into_iter();
        assert!(hidden_debug_texts(&world, drawn()).is_empty());
        world.rlva.configure(true);
        world.rlva_console_input(&format!("@showhovertext:{id}=n"));
        assert_eq!(hidden_debug_texts(&world, drawn()), vec![(Vec3::X, 1.0)]);
        assert!(!debug_text_shown(&world, a, false) && debug_text_shown(&world, b, false));
        world.rlva_console_input("@showhovertextworld=n");
        assert_eq!(hidden_debug_texts(&world, drawn()), vec![(Vec3::X, 1.0), (Vec3::Y, 2.0)]);
        world.rlva_console_input("@showhovertexthud=n");
        assert_eq!(hidden_debug_texts(&world, drawn()).len(), 3);
    }
}
