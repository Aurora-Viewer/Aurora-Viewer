// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/fsareasearch.cpp
//     Copyright (c) 2012 Techwolf Lupindo
//     originally LGPL 2.1 only
// Firestorm's changes to this source: Copyright (C) The Phoenix Firestorm
// Project, Inc. Independent Rust implementation by the Aurora Viewer
// contributors, distributed under GPL-3.0-or-later.
// See NOTICE.md.

//! Session-only markers for filtered Area Search objects.
//! Inspired by the beacon concept in FSAreaSearch::draw (Firestorm,
//! indra/newview/fsareasearch.cpp, originally LGPL 2.1 only); no Firestorm
//! code was copied or ported for these markers. Reuses Aurora's own
//! homogeneous clipping, viewport edge directions and semantic palette,
//! not Firestorm's AreaSearchBeaconColor or debug-beacon settings.
use crate::theme::Palette;
use crate::ui::{hud, minimap};
use egui::{FontId, Rect, Stroke, vec2};
use glam::Vec3;

/// The local overlay is intentionally legible through scene geometry, like
/// the built-in tracker beacon. It stays behind the actual viewer interface.
pub(crate) fn draw<'a>(ctx: &egui::Context, p: &Palette, proj: &hud::Projector, markers: impl IntoIterator<Item = (Vec3, &'a str, f32)>) {
    let screen = ctx.content_rect();
    let inner = screen.shrink2(vec2(38.0, 64.0));
    if !inner.is_positive() {
        return;
    }
    let painter = hud::world_painter(ctx);
    // Use the skin's semantic light blue, independent of the chosen accent.
    let color = p.axis_z;
    aurora_render::world_label_at(ctx, None);
    let mut labels: Vec<Rect> = Vec::new();
    for (world, name, distance) in markers {
        let clip = proj.view_proj * world.extend(1.0);
        let Some((at, on_screen, direction)) = minimap::beacon_marker(clip, inner, proj) else {
            continue;
        };
        if on_screen
            && let Some(segment) = minimap::beacon_segment(
                proj.view_proj * (world - Vec3::Z * 2.0).extend(1.0),
                proj.view_proj * (world + Vec3::Z * 8.0).extend(1.0),
                proj,
            )
        {
            painter.line_segment(segment, Stroke::new(7.0, color.gamma_multiply(0.13)));
            painter.line_segment(segment, Stroke::new(2.0, color.gamma_multiply(0.78)));
        }
        painter.circle_filled(at, 10.0, p.bar.gamma_multiply(0.88));
        painter.circle_stroke(at, 9.5, Stroke::new(2.0, color));
        let stroke = Stroke::new(1.5, color);
        if on_screen {
            for axis in [vec2(1.0, 0.0), vec2(0.0, 1.0)] {
                painter.line_segment([at - axis * 14.0, at - axis * 4.0], stroke);
                painter.line_segment([at + axis * 4.0, at + axis * 14.0], stroke);
            }
            painter.circle_filled(at, 2.0, color);
        } else {
            // A chevron points towards a result even when it is off-screen.
            let side = vec2(-direction.y, direction.x);
            let p0 = at + direction * 5.0;
            painter.line_segment([p0 - direction * 8.0 + side * 4.0, p0], stroke);
            painter.line_segment([p0 - direction * 8.0 - side * 4.0, p0], stroke);
        }
        let name: String = name.chars().filter(|c| !c.is_control()).take(48).collect();
        let distance = super::table::metres(distance);
        let text = if name.is_empty() {
            distance
        } else {
            format!("{name} · {distance}")
        };
        let galley = painter.layout(text, FontId::proportional(12.0), p.ink, 240.0_f32.min(inner.width()));
        let size = galley.size() + vec2(14.0, 8.0);
        let center = if on_screen {
            at - vec2(0.0, size.y / 2.0 + 18.0)
        } else {
            at - direction * (18.0 + (size.x * direction.x.abs() + size.y * direction.y.abs()) * 0.5)
        };
        let max = (inner.max - size).max(inner.min);
        let label = Rect::from_min_size((center - size / 2.0).clamp(inner.min, max), size);
        // Keep the nearest labels legible; all crosshairs remain visible.
        if labels.iter().any(|r| r.expand(3.0).intersects(label)) {
            continue;
        }
        labels.push(label);
        crate::ui::widgets::paint_world_label(&painter, p, label);
        painter.galley(label.min + vec2(7.0, 4.0), galley, p.ink);
    }
}
