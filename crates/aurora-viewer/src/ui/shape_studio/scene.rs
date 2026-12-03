// Ported from MCD Next (MCDUnreal/Source/MCDNext/MCDAppearance.cpp, SAppearanceScene),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under GPL-3.0-or-later.

//! The Shape Studio over the world (MCD `SAppearanceScene`): the world
//! dimmed behind the avatar with a soft avatar-shaped cut-out (the blur is
//! the depth of field the app sets, `App::shape_studio_lens`), the edited
//! region's glow, the pin of the hovered slider, the height ruler of Body,
//! the viewfinder with its live label, and the messages at the top of the
//! free area. Drawn under the windows, over the world.

use super::Frame;
use crate::shape_editor::{
    State,
    studio::{self, Cat, Region},
};
use crate::theme::Palette;
use crate::world::World;
use egui::{Align2, Color32, FontId, Mesh, Pos2, Rect, Shape, Stroke, Vec2};
use glam::Vec3;

/// MCD's body capsules (joint, joint, radius in metres): the avatar's shape
/// that the dimming leaves out.
const BODY: &[(&str, &str, f32)] = &[
    ("mHead", "mSkull", 0.13),
    ("mNeck", "mHead", 0.08),
    ("mPelvis", "mChest", 0.19),
    ("mChest", "mNeck", 0.16),
    ("mCollarLeft", "mShoulderLeft", 0.09),
    ("mCollarRight", "mShoulderRight", 0.09),
    ("mShoulderLeft", "mElbowLeft", 0.075),
    ("mShoulderRight", "mElbowRight", 0.075),
    ("mElbowLeft", "mWristLeft", 0.065),
    ("mElbowRight", "mWristRight", 0.065),
    ("mWristLeft", "mHandMiddle1Left", 0.07),
    ("mWristRight", "mHandMiddle1Right", 0.07),
    ("mHipLeft", "mHipRight", 0.15),
    ("mHipLeft", "mKneeLeft", 0.10),
    ("mHipRight", "mKneeRight", 0.10),
    ("mKneeLeft", "mAnkleLeft", 0.08),
    ("mKneeRight", "mAnkleRight", 0.08),
    ("mAnkleLeft", "mToeLeft", 0.07),
    ("mAnkleRight", "mToeRight", 0.07),
];

/// Every joint the Studio reads: the capsules, the regions, the cameras.
pub const JOINTS: &[&str] = &[
    "mHead",
    "mSkull",
    "mNeck",
    "mPelvis",
    "mTorso",
    "mChest",
    "mCollarLeft",
    "mCollarRight",
    "mShoulderLeft",
    "mShoulderRight",
    "mElbowLeft",
    "mElbowRight",
    "mWristLeft",
    "mWristRight",
    "mHandMiddle1Left",
    "mHandMiddle1Right",
    "mHipLeft",
    "mHipRight",
    "mKneeLeft",
    "mKneeRight",
    "mAnkleLeft",
    "mAnkleRight",
    "mToeLeft",
    "mToeRight",
    "mFootLeft",
    "mFootRight",
    "mEyeLeft",
    "mEyeRight",
    "mFaceForeheadCenter",
    "mFaceEar1Left",
    "mFaceEar1Right",
    "mFaceNoseBase",
    "mFaceLipLowerCenter",
    "mFaceChin",
    "mFaceCheekUpperLeft",
    "mFaceCheekUpperRight",
    "mFaceJaw",
    "LEFT_PEC",
    "RIGHT_PEC",
    "BELLY",
    "BUTT",
];

/// The veil's strength at full fade (MCD: 24 % black).
const VEIL: f32 = 0.24;

#[allow(clippy::too_many_arguments)]
pub(super) fn paint(ctx: &egui::Context, p: &Palette, world: &World, st: &mut State, frame: &Frame, panel: Rect, free: Rect, now: f64) {
    let fade = st.studio.fade;
    if fade <= 0.001 {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("shape_studio_scene")));
    let screen = ctx.content_rect();
    let joint = |name: &str| frame.joints.get(name).copied();
    let project = |w: Vec3| frame.projector.project(w).map(|(p, _)| p);
    let right = (frame.focus - frame.eye).cross(Vec3::Z).normalize_or_zero();
    // points per metre at a point (the camera's right, one metre)
    let ppm = |w: Vec3, at: Pos2| project(w + right).map_or(0.0, |q| q.distance(at));

    // 1. the world behind the avatar a little darker, the avatar left out
    // with a soft edge (MCD: a 48 × 27 grid of vertices whose alpha follows
    // the distance to the body's capsules)
    let veil = VEIL * fade * st.studio.background_fade;
    if veil > 0.001 {
        let mut segs: Vec<(Pos2, Pos2, f32)> = Vec::new();
        let mut feather: f32 = 40.0;
        for (a, b, r) in BODY {
            let (Some(pa), Some(pb)) = (joint(a), joint(b)) else {
                continue;
            };
            let (Some(a2), Some(b2)) = (project(pa), project(pb)) else {
                continue;
            };
            let k = ppm(pa, a2);
            segs.push((a2, b2, (r + 0.10) * k));
            feather = feather.max(0.35 * k);
        }
        let (nx, ny) = (48u32, 27u32);
        let mut mesh = Mesh::default();
        for yi in 0..=ny {
            for xi in 0..=nx {
                let at = Pos2::new(
                    screen.left() + screen.width() * xi as f32 / nx as f32,
                    screen.top() + screen.height() * yi as f32 / ny as f32,
                );
                let mut d = f32::MAX;
                for (a, b, r) in &segs {
                    let ab = *b - *a;
                    let t = ((at - *a).dot(ab) / ab.length_sq().max(1e-4)).clamp(0.0, 1.0);
                    d = d.min(at.distance(*a + ab * t) - r);
                }
                let m = if segs.is_empty() { 1.0 } else { smoothstep(0.0, feather, d) };
                mesh.colored_vertex(at, p.navy.gamma_multiply(veil * m));
            }
        }
        for yi in 0..ny {
            for xi in 0..nx {
                let a = yi * (nx + 1) + xi;
                let (b, c) = (a + 1, a + nx + 1);
                mesh.add_triangle(a, b, c + 1);
                mesh.add_triangle(a, c + 1, c);
            }
        }
        painter.add(Shape::mesh(mesh));
    }

    // 2. the edited region lights up softly (a category picked, a slider
    // grabbed; held while dragging)
    let age = (now - st.studio.glow_at) as f32;
    let glow = studio::glow_alpha(age, st.studio.drag.is_some()) * fade;
    if glow > 0.01 {
        let spot = st.studio.glow.spot();
        for name in spot.joints.into_iter().flatten() {
            let Some(w) = joint(name) else {
                continue;
            };
            let Some(c) = project(w) else {
                continue;
            };
            let r = (spot.radius * ppm(w, c) * 1.6).max(14.0);
            soft_disc(&painter, c, r, p.violet_light, 0.55 * glow);
        }
        ctx.request_repaint();
    }

    // 3. the pin: the hovered slider's place on the avatar, its name and
    // value
    if let Some(id) = st.studio.hover
        && let Some((_, slider)) = st.studio.slider(id)
        && slider.region != Region::Height
        && let Some(draft) = st.draft.as_ref()
    {
        let spot = slider.region.spot();
        let mut at = spot.joints[0].and_then(joint).and_then(project);
        // the side towards the label
        if let (Some(a), Some(b)) = (at, spot.joints[1].and_then(joint).and_then(project))
            && b.x > a.x
        {
            at = Some(b);
        }
        if let Some(c) = at {
            let pulse = 0.5 + 0.5 * (now as f32 * 4.0).sin();
            painter.circle_stroke(c, 13.0, Stroke::new(2.0, p.violet_light));
            painter.circle_stroke(
                c,
                13.0 + 6.0 * pulse,
                Stroke::new(1.0, p.violet_light.gamma_multiply(0.4 * (1.0 - pulse))),
            );
            soft_disc(&painter, c, 5.0, p.violet_light, 1.0);
            let (l0, l1) = (c + Vec2::new(13.0, 0.0), c + Vec2::new(64.0, 0.0));
            painter.line_segment([l0, l1], Stroke::new(2.0, p.violet_light));
            let value = studio::value(draft, slider.param);
            let (name, _, _) = slider.param.labels();
            let bold = FontId::new(14.0, crate::ui::fonts::semibold(ctx));
            let small = FontId::proportional(11.5);
            let gn = painter.layout_no_wrap(name.to_owned(), bold.clone(), p.ink);
            let gv = painter.layout_no_wrap(value.to_string(), bold, p.violet_light);
            let gh = studio::pin_hint(slider.param, value).map(|h| painter.layout_no_wrap(h.to_owned(), small, p.muted));
            let w = 12.0 + gn.size().x + 10.0 + gv.size().x + gh.as_ref().map_or(0.0, |g| 10.0 + g.size().x) + 12.0;
            let h = gn.size().y + 12.0;
            let card = Rect::from_min_size(l1 - Vec2::new(0.0, h * 0.5), Vec2::new(w, h));
            crate::ui::widgets::paint_world_label(&painter, p, card);
            let mut x = card.left() + 12.0;
            let y = card.center().y;
            for g in [Some(gn), Some(gv), gh].into_iter().flatten() {
                let size = g.size();
                painter.galley(Pos2::new(x, y - size.y * 0.5), g, p.ink);
                x += size.x + 10.0;
            }
        }
        ctx.request_repaint();
    }

    // 4. the height ruler (Body, the camera on Auto): from the feet to the
    // top of the head, beside the avatar, in metres and feet / inches
    if st.studio.manual.is_none()
        && st.studio.current().is_some_and(|c| c.cat == Cat::Body)
        && let (Some(fl), Some(fr), Some(draft)) = (joint("mFootLeft"), joint("mFootRight"), st.draft.as_ref())
    {
        let height = super::stature_cached(&mut st.studio.stature, world, &draft.edited.params);
        let mid = (fl + fr) * 0.5;
        let base = Vec3::new(mid.x, mid.y, mid.z - 0.08);
        let top = base + Vec3::Z * height;
        if let (Some(b), Some(t)) = (project(base + right * 0.45), project(top + right * 0.45)) {
            let color = p.violet_light.gamma_multiply(0.8 * fade);
            painter.line_segment([t, b], Stroke::new(1.5, color));
            for k in 0..=20 {
                let q = t + (b - t) * (k as f32 / 20.0);
                let len = if k % 5 == 0 { 10.0 } else { 5.0 };
                painter.line_segment([q, q + Vec2::new(len, 0.0)], Stroke::new(1.0, color));
            }
            let (feet, inches) = studio::feet_inches(height);
            let text = aurora_i18n::tr!(
                "shape-studio-height",
                metres = aurora_i18n::number(f64::from(height), 2),
                feet = feet as i64,
                inches = inches as i64
            );
            let g = painter.layout_no_wrap(text, FontId::new(14.0, crate::ui::fonts::semibold(ctx)), p.ink);
            let size = g.size();
            let card = Rect::from_min_size(
                (t + (b - t) * 0.5) + Vec2::new(16.0, -size.y * 0.5 - 6.0),
                size + Vec2::new(20.0, 12.0),
            );
            crate::ui::widgets::paint_world_label(&painter, p, card);
            painter.galley(card.min + Vec2::new(10.0, 6.0), g, p.ink);
        }
    }

    // 5. the viewfinder: corners around the free area and the live label
    let x0 = panel.right() + 26.0;
    let x1 = free.right() - 4.0;
    let (top, bottom) = (free.top() + 16.0, free.bottom() - 70.0);
    if x1 - x0 > 120.0 && bottom - top > 120.0 {
        let color = p.violet_light.gamma_multiply(0.55 * fade);
        let arm = 26.0;
        for (corner, dx, dy) in [
            (Pos2::new(x0, top), 1.0, 1.0),
            (Pos2::new(x1, top), -1.0, 1.0),
            (Pos2::new(x0, bottom), 1.0, -1.0),
            (Pos2::new(x1, bottom), -1.0, -1.0),
        ] {
            painter.add(Shape::line(
                vec![corner + Vec2::new(dx * arm, 0.0), corner, corner + Vec2::new(0.0, dy * arm)],
                Stroke::new(2.0, color),
            ));
        }
        let blink = 0.55 + 0.45 * (now as f32 * 3.0).sin();
        soft_disc(&painter, Pos2::new(x0 + 40.0, top + 12.0), 6.0, p.violet_light, blink * fade);
        painter.text(
            Pos2::new(x0 + 52.0, top + 12.0),
            Align2::LEFT_CENTER,
            aurora_i18n::tr!("shape-studio-live"),
            FontId::new(12.0, crate::ui::fonts::semibold(ctx)),
            p.violet_light.gamma_multiply(0.85 * fade),
        );
        ctx.request_repaint();
    }

    // 6. the messages, at the top of the free area for four seconds
    if let Some((text, at)) = st.studio.toast.clone() {
        let age = (now - at) as f32;
        if age > 4.0 {
            st.studio.toast = None;
        } else {
            let alpha = (age / 0.2).min((4.0 - age) / 0.4).clamp(0.0, 1.0);
            egui::Area::new(egui::Id::unique("shape_studio_toast"))
                .order(egui::Order::Middle)
                .pivot(Align2::CENTER_TOP)
                .fixed_pos(Pos2::new(free.center().x, top + 32.0))
                .interactable(false)
                .show(ctx, |ui| {
                    ui.multiply_opacity(alpha);
                    crate::ui::widgets::overlay(ui, p, egui::Margin::symmetric(14, 8), |ui| {
                        ui.label(egui::RichText::new(text).color(p.ink));
                    });
                });
            ctx.request_repaint();
        }
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-4)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// MCD's soft radial glow: a bright centre, a clear rim.
fn soft_disc(painter: &egui::Painter, c: Pos2, r: f32, color: Color32, a: f32) {
    let a = a.clamp(0.0, 1.0);
    let mut mesh = Mesh::default();
    mesh.colored_vertex(c, color.gamma_multiply(a));
    let n = 40u32;
    for k in 0..n {
        let ang = std::f32::consts::TAU * k as f32 / n as f32;
        let dir = Vec2::new(ang.cos(), ang.sin());
        mesh.colored_vertex(c + dir * r * 0.55, color.gamma_multiply(a * 0.45));
        mesh.colored_vertex(c + dir * r, Color32::TRANSPARENT);
    }
    for k in 0..n {
        let (m0, e0) = (1 + 2 * k, 2 + 2 * k);
        let (m1, e1) = (1 + 2 * ((k + 1) % n), 2 + 2 * ((k + 1) % n));
        mesh.add_triangle(0, m0, m1);
        mesh.add_triangle(m0, e0, e1);
        mesh.add_triangle(m0, e1, m1);
    }
    painter.add(Shape::mesh(mesh));
}
