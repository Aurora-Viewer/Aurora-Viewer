//! What the moments in the middle of the view share (`gift_moment.rs`,
//! `teleport_moment.rs`): the spark, the line of light and its times, the
//! words without a panel, and the light on the buttons' borders. The light
//! itself is `aurora_render::ui_moment`. An Aurora addition.

use super::icons::Icons;
use super::widgets::{self, ActionKind};
use crate::theme::Palette;
use crate::world::World;
use crate::world::names::NameScope;
use egui::{Align2, Color32, FontId, Pos2, Rect, Vec2, pos2, vec2};
use std::sync::Arc;
use uuid::Uuid;

/// Half the line, in points.
pub(crate) const HALF_LINE: f32 = 306.0;
/// How far above the line a picture stands.
pub(crate) const GAP: f32 = 13.0;
pub(crate) const BUTTON: Vec2 = vec2(106.0, 34.0);
/// Nothing is answered this long after what the buttons answer changed.
pub(crate) const SETTLE: f64 = 0.55;
/// Farther than this from us (m), a resident is not looked for in the view.
pub(crate) const NEAR: f32 = 48.0;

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

/// Accept, "Later" and decline, centred under the words; the one pressed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn answers(
    ui: &mut egui::Ui,
    over: &egui::Painter,
    p: &Palette,
    top: Pos2,
    accept: (&str, &str),
    tones: [Color32; 2],
    shown: f32,
    now: f64,
    still: bool,
) -> Option<usize> {
    let all = [
        (accept.0, accept.1, ActionKind::Primary),
        ("clock-filled", aurora_i18n::tr!("ui-friend-prompt-later"), ActionKind::Flat),
        ("x", aurora_i18n::tr!("ui-notifications-decline"), ActionKind::Flat),
    ];
    let widths = all.map(|(icon, label, _)| BUTTON.x.max(widgets::action_button_fit(ui, icon, label)));
    let mut left = top.x - (widths.iter().sum::<f32>() + 16.0) * 0.5;
    let mut painter = over.clone();
    painter.multiply_opacity(shown);
    let mut pressed = None;
    for (i, (icon, label, kind)) in all.into_iter().enumerate() {
        let rect = Rect::from_min_size(pos2(left, top.y), vec2(widths[i], BUTTON.y));
        left += widths[i] + 8.0;
        let mut resp = button(ui, p, rect, icon, label, kind, shown);
        rim(&painter, ui, rect, p, i == 0, tones, now, still);
        if i == 1 {
            resp = resp.on_hover_text(aurora_i18n::tr!("ui-friend-prompt-later-hint"));
        }
        if resp.clicked() {
            pressed = Some(i);
        }
    }
    pressed
}

/// Who it comes from, in small capitals centred on `middle`, their picture
/// before them. Returns where the words are.
pub(crate) fn who(
    ui: &egui::Ui,
    painter: &egui::Painter,
    p: &Palette,
    face: Option<&egui::TextureHandle>,
    text: &str,
    middle: Pos2,
) -> Rect {
    let caps = spaced(ui, &text.to_uppercase(), 11.5, p.ink);
    let lead = if face.is_some() { 32.0 } else { 0.0 };
    let left = middle.x - (caps.size().x + lead) * 0.5;
    if let Some(face) = face {
        let disc = Rect::from_center_size(pos2(left + 12.0, middle.y), Vec2::splat(24.0));
        painter.add(
            egui::epaint::RectShape::filled(disc, 12.0, widgets::PICTURE_TINT)
                .with_texture(face.id(), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))),
        );
        painter.circle_stroke(disc.center(), 12.5, egui::Stroke::new(1.0, p.ink.gamma_multiply(0.45)));
    }
    let rect = Rect::from_min_size(pos2(left + lead, middle.y - caps.size().y * 0.5), caps.size());
    painter.galley(rect.min, caps, p.ink);
    rect
}

/// A detail standing on the line beside the picture, on the left (`side`
/// -1) or on the right (1) of `foot`.
pub(crate) fn aside(ui: &egui::Ui, painter: &egui::Painter, p: &Palette, side: f32, title: &str, text: &str, foot: Pos2) {
    let align = if side < 0.0 { Align2::RIGHT_BOTTOM } else { Align2::LEFT_BOTTOM };
    let at = foot - vec2(0.0, 14.0);
    let text = painter.layout_no_wrap(text.to_owned(), semibold(ui, 15.0), p.ink);
    let caps = spaced(ui, &title.to_uppercase(), 10.5, p.ink);
    let whole = align.anchor_size(at, vec2(text.size().x.max(caps.size().x), text.size().y + caps.size().y + 3.0));
    // the northern lights are at their brightest here: a shade under the
    // words, which stops at the line
    painter
        .with_clip_rect(Rect::everything_above(foot.y - 1.0).intersect(painter.clip_rect()))
        .add(soft_shade(whole.expand2(vec2(72.0, 52.0)), p.navy));
    for (galley, y) in [(caps, whole.top()), (text, whole.bottom())] {
        let size = galley.size();
        let x = if side < 0.0 { whole.right() - size.x } else { whole.left() };
        let at = pos2(x, if y == whole.top() { y } else { y - size.y });
        painter.galley_with_override_text_color(at + vec2(0.0, 1.0), galley.clone(), p.navy);
        painter.galley(at, galley, p.ink);
    }
}

/// What stands for a picture there is none of: `icon`, lit from above.
pub(crate) fn lit_icon(painter: &egui::Painter, p: &Palette, icons: &Icons, icon: &str, rect: Rect) {
    let Some(icon) = icons.get(icon) else {
        return;
    };
    let (top, bottom) = (p.violet_light.lerp_to_gamma(p.on_accent, 0.55), p.violet_light);
    let mut mesh = egui::Mesh::with_texture(icon.id());
    for (corner, uv, color) in [
        (rect.left_top(), pos2(0.0, 0.0), top),
        (rect.right_top(), pos2(1.0, 0.0), top),
        (rect.right_bottom(), pos2(1.0, 1.0), bottom),
        (rect.left_bottom(), pos2(0.0, 1.0), bottom),
    ] {
        mesh.vertices.push(egui::epaint::Vertex { pos: corner, uv, color });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

/// The name of who gives or invites; it is asked for until it is known.
pub(crate) fn known_name(world: &World, id: &Uuid) -> String {
    let shown = world.social.display_name_in(NameScope::Roster, id);
    if shown != "…" {
        return shown;
    }
    world.social.avatar_names.want(id);
    world.person_name_in(NameScope::Roster, id).unwrap_or(shown)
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
