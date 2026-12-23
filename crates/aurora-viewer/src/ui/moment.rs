//! What the moments in the middle of the view share (`gift_moment.rs`,
//! `teleport_moment.rs`): the spark, the line of light and its times, the
//! words without a panel, and the light on the buttons' borders. The light
//! itself is `aurora_render::ui_moment`. An Aurora addition.

use super::widgets::{self, ActionKind};
use crate::theme::Palette;
use egui::{Color32, FontId, Pos2, Rect, Vec2, vec2};
use std::sync::Arc;

/// Seconds: the spark gathers at the giver, then flies.
pub(crate) const GATHER: f64 = 0.43;
pub(crate) const FLY: f64 = 1.05;
pub(crate) const REST: f64 = 0.3;
/// The line runs from its middle to its ends; the northern lights rise.
pub(crate) const SPLIT: f64 = 1.25;
pub(crate) const RISE: f64 = 1.9;
pub(crate) const LEAVE: f64 = 0.6;

/// A spark on its way.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Flight {
    pub from: Pos2,
    pub to: Pos2,
    pub bend: Vec2,
    pub start: f64,
    /// Seconds it gathers before it leaves.
    pub wait: f64,
    pub dur: f64,
}

impl Flight {
    pub(crate) fn end(&self) -> f64 {
        self.start + self.wait + self.dur
    }

    /// How far it is and how bright; None once it is gone.
    pub(crate) fn at(&self, now: f64) -> Option<(f32, f32)> {
        let t = now - self.start;
        if t < 0.0 || now > self.end() + REST {
            return None;
        }
        let travel = ease_in_out(((t - self.wait) / self.dur).clamp(0.0, 1.0) as f32);
        let on = (t / 0.3).min(1.0) as f32;
        let off = 1.0 - ((now - self.end()) / REST).clamp(0.0, 1.0) as f32;
        Some((travel, on * off))
    }
}

/// The line, from the spark that opens it to its end.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stage {
    /// When the line opens (the spark has arrived).
    pub open: f64,
    pub close: Option<f64>,
}

/// Light on the border of a button: two highlights that turn to the
/// pointer on the main one, the part nearest to it on all of them.
#[allow(clippy::too_many_arguments)]
pub(crate) fn rim(painter: &egui::Painter, ui: &egui::Ui, rect: Rect, p: &Palette, main: bool, tones: [Color32; 2], now: f64, still: bool) {
    let pointer = ui.ctx().pointer_latest_pos().filter(|_| !still);
    let toward = pointer.map_or(now as f32 * if still { 0.0 } else { 0.5 }, |at| (at - rect.center()).angle());
    let radius = f32::from(ui.visuals().widgets.inactive.corner_radius.nw);
    let ink = p.on_accent;
    edge(painter, rect, radius, |at| {
        let near = pointer.map_or(0.0, |to| (1.0 - (to - at).length() / 92.0).max(0.0).powi(2));
        let mut alpha = near * 0.7;
        let mut colour = ink;
        if main {
            // the angle as on a square, so that the long sides get their share
            let from = (at - rect.center()) / rect.size();
            let to = Vec2::angled(toward);
            let facing = from.normalized().dot(to);
            let lobe = facing.max(0.0).powi(3) + 0.6 * (-facing).max(0.0).powi(4);
            alpha = (0.16 + lobe * 0.84).max(alpha);
            let side = from.normalized().dot(to.rot90());
            colour = ink.lerp_to_gamma(if side > 0.0 { tones[0] } else { tones[1] }, side.abs() * 0.75);
        }
        colour.gamma_multiply(alpha)
    });
}

pub(crate) fn stage_rise(stage: &Stage, now: f64) -> f32 {
    ease_out(progress(now, stage.open + 0.18, RISE))
}

pub(crate) fn stage_fade(stage: &Stage, now: f64) -> f32 {
    stage.close.map_or(1.0, |close| 1.0 - ease_in_out(progress(now, close, LEAVE)))
}

pub(crate) fn button(ui: &mut egui::Ui, p: &Palette, rect: Rect, icon: &str, label: &str, kind: ActionKind, shown: f32) -> egui::Response {
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.multiply_opacity(shown);
        widgets::action_button(ui, p, icon, label, kind, rect.size())
    })
    .inner
}

pub(crate) fn semibold(ui: &egui::Ui, size: f32) -> FontId {
    FontId::new(size, super::fonts::semibold(ui.ctx()))
}

/// Small spaced capitals.
pub(crate) fn spaced(ui: &egui::Ui, text: &str, size: f32, color: Color32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    let format = egui::TextFormat {
        font_id: semibold(ui, size),
        color,
        extra_letter_spacing: size * 0.16,
        ..Default::default()
    };
    job.append(text, 0.0, format);
    job.wrap = egui::text::TextWrapping::truncate_at_width(520.0);
    ui.painter().layout_job(job)
}

/// The gift's name: large, smaller when long, then on two lines.
pub(crate) fn title(ui: &egui::Ui, text: &str, width: f32, color: Color32) -> Arc<egui::Galley> {
    let text = text.to_uppercase();
    let mut galley = None;
    for size in [32.0, 27.0, 23.0] {
        let laid = ui.painter().layout_no_wrap(text.clone(), semibold(ui, size), color);
        if laid.size().x <= width {
            return laid;
        }
        galley = Some(size);
    }
    let mut job = egui::text::LayoutJob::simple(text, semibold(ui, galley.unwrap_or(23.0)), color, width);
    job.halign = egui::Align::LEFT;
    job.wrap.max_rows = 2;
    ui.painter().layout_job(job)
}

/// `galley` with a band of light on its letters: `sweep` is its middle, 0
/// at the first letter and 1 at the last.
pub(crate) fn shimmer(galley: &Arc<egui::Galley>, ink: Color32, tones: [Color32; 2], sweep: f32) -> Arc<egui::Galley> {
    let mut lit = (**galley).clone();
    let width = lit.size().x.max(1.0);
    for placed in &mut lit.rows {
        let left = placed.pos.x;
        for vertex in &mut Arc::make_mut(&mut placed.row).visuals.mesh.vertices {
            let off = (left + vertex.pos.x) / width - sweep;
            let near = (1.0 - (off / 0.27).powi(2)).max(0.0);
            let tone = if off < 0.0 { tones[1] } else { tones[0] };
            // white in the middle of the band, its colours on both sides
            let strength = near * (off.abs() / 0.1).min(1.0) * 0.85;
            vertex.color = ink.lerp_to_gamma(tone, strength);
        }
    }
    Arc::new(lit)
}

/// A line of light, whole in its middle and gone at its ends.
pub(crate) fn hair(painter: &egui::Painter, middle: Pos2, half: f32, color: Color32) {
    let mut mesh = egui::Mesh::default();
    for (x, color) in [(-half, Color32::TRANSPARENT), (0.0, color), (half, Color32::TRANSPARENT)] {
        mesh.colored_vertex(middle + vec2(x, 0.0), color);
        mesh.colored_vertex(middle + vec2(x, 1.0), color);
    }
    for k in [0, 2] {
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 2, k + 3);
    }
    painter.add(mesh);
}

/// A shade under words that have no panel: deepest in the middle of `rect`,
/// with no edge of its own.
pub(crate) fn soft_shade(rect: Rect, color: Color32) -> egui::Mesh {
    const RINGS: u32 = 12;
    const SIDES: u32 = 48;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.center(), color.gamma_multiply(0.72));
    for ring in 1..=RINGS {
        let out = ring as f32 / RINGS as f32;
        let t = 1.0 - out * out;
        let shade = color.gamma_multiply(0.72 * t * t);
        for side in 0..SIDES {
            let to = Vec2::angled(side as f32 / SIDES as f32 * std::f32::consts::TAU);
            mesh.colored_vertex(rect.center() + rect.size() * 0.5 * out * to, shade);
        }
    }
    let at = |ring: u32, side: u32| 1 + (ring - 1) * SIDES + side % SIDES;
    for side in 0..SIDES {
        mesh.add_triangle(0, at(1, side), at(1, side + 1));
        for ring in 1..RINGS {
            mesh.add_triangle(at(ring, side), at(ring + 1, side), at(ring + 1, side + 1));
            mesh.add_triangle(at(ring, side), at(ring + 1, side + 1), at(ring, side + 1));
        }
    }
    mesh
}

/// A hair of light round `rect`, `color` giving it at each point.
pub(crate) fn edge(painter: &egui::Painter, rect: Rect, radius: f32, color: impl Fn(Pos2) -> Color32) {
    const CORNER_STEPS: usize = 5;
    const SIDE_STEPS: usize = 14;
    let mut path: Vec<(Pos2, Vec2)> = Vec::new();
    let inner = rect.shrink(radius);
    let quarter = std::f32::consts::FRAC_PI_2;
    for (i, corner) in [inner.right_top(), inner.right_bottom(), inner.left_bottom(), inner.left_top()]
        .into_iter()
        .enumerate()
    {
        for step in 0..=CORNER_STEPS {
            let out = Vec2::angled((i as f32 - 1.0 + step as f32 / CORNER_STEPS as f32) * quarter);
            path.push((corner + out * radius, out));
        }
        let next = [inner.right_bottom(), inner.left_bottom(), inner.left_top(), inner.right_top()][i];
        let out = Vec2::angled(i as f32 * quarter);
        for step in 1..SIDE_STEPS {
            path.push((corner.lerp(next, step as f32 / SIDE_STEPS as f32) + out * radius, out));
        }
    }
    let mut mesh = egui::Mesh::default();
    let count = path.len() as u32;
    for (at, out) in &path {
        let full = color(*at);
        // a soft pixel on each side of a solid one
        for (away, color) in [(-1.5, Color32::TRANSPARENT), (-0.7, full), (0.2, full), (1.0, Color32::TRANSPARENT)] {
            mesh.colored_vertex(*at + *out * away, color);
        }
    }
    for i in 0..count {
        let (a, b) = (i * 4, (i + 1) % count * 4);
        for k in 0..3 {
            mesh.add_triangle(a + k, a + k + 1, b + k);
            mesh.add_triangle(a + k + 1, b + k + 1, b + k);
        }
    }
    painter.add(mesh);
}

pub(crate) fn progress(now: f64, start: f64, seconds: f64) -> f32 {
    ((now - start) / seconds).clamp(0.0, 1.0) as f32
}

pub(crate) fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

pub(crate) fn ease_in_out(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (2.0 - 2.0 * t).powi(3) * 0.5
    }
}

pub(crate) fn linear(c: [f32; 3]) -> [f32; 3] {
    c.map(|v| v.max(0.0).powf(2.2))
}
