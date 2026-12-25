//! What the moments in the middle of the view share (`gift_moment.rs`,
//! `teleport_moment.rs`, `friend_moment.rs`): the spark, the line of light and its times, the
//! words without a panel, and the light on the buttons' borders. The light
//! itself is `aurora_render::ui_moment`. An Aurora addition.
//!
//! They have no surface of their own, so none goes through
//! `widgets::overlay`: words, buttons and light stand on the view itself,
//! softened behind them (`aurora_render::ui_soft`).

use super::icons::Icons;
use super::widgets::{self, ActionKind};
use crate::theme::Palette;
use crate::world::World;
use crate::world::names::NameScope;
use egui::{Align2, Color32, FontId, Pos2, Rect, Vec2, pos2, vec2};
use std::sync::Arc;
use uuid::Uuid;

/// Half the line, in points.
pub(crate) const HALF_LINE: f32 = 210.0;
/// How tall a picture stands on the line.
pub(crate) const PICTURE: f32 = 96.0;
/// The widest a name runs before it gets smaller, then takes two lines.
pub(crate) const NAME: f32 = 580.0;
/// How far above the line a picture stands.
pub(crate) const GAP: f32 = 13.0;
pub(crate) const BUTTON: Vec2 = vec2(96.0, 34.0);
/// Nothing is answered this long after what the buttons answer changed.
pub(crate) const SETTLE: f64 = 0.55;
/// The buttons of what comes to the middle, from when it does: they appear
/// at 0.75, and a click meant for the world must not answer them.
pub(crate) fn armed(since: f64) -> f64 {
    since + 1.3
}

/// Seconds an offer nobody looks at keeps the middle of the view.
pub(crate) const ASIDE: f32 = 30.0;

/// How long nobody has looked at an offer, in drawn time: a frame that
/// stalls counts for a tenth of a second at most (`dt`).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Unseen(f32);

impl Unseen {
    /// Another frame; `kept`: the pointer is on it, or it asks something.
    /// True once it should step aside.
    pub(crate) fn passes(&mut self, kept: bool, dt: f32) -> bool {
        self.0 = if kept { 0.0 } else { self.0 + dt };
        self.0 >= ASIDE
    }
}

/// Whether someone is at the offer that stands on `line`: it asks something
/// (`asking`), or the pointer is on it, its words and its buttons. A pointer
/// that rests is no one's: an offer left like that would keep the middle of
/// the view, and every later one, for ever.
pub(crate) fn attended(ctx: &egui::Context, line: Pos2, asking: bool) -> bool {
    let around = Rect::from_min_max(line - vec2(HALF_LINE, PICTURE + GAP), line + vec2(HALF_LINE, 250.0));
    let (at, rests) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.time_since_last_movement()));
    rests < ASIDE && (asking || at.is_some_and(|at| around.contains(at)))
}

/// Seconds a resident stays lit where a spark leaves or lands.
pub(crate) const GLOW: f64 = 1.1;

/// Whether that light is still to come or on: what draws it must go on until
/// it is out, or the world would keep it as it is.
pub(crate) fn glows(glow: Option<(Uuid, f64)>, now: f64) -> bool {
    glow.is_some_and(|(_, at)| now < at + GLOW)
}

/// Where the line stands: a little over the middle, higher when the answers,
/// `deep` under it, would be past the foot of a small view. They come before
/// the picture, which then goes over its top.
pub(crate) fn line_of(screen: Rect, deep: f32) -> Pos2 {
    let y = (screen.center().y - 26.0).max(screen.top() + PICTURE + 70.0);
    pos2(screen.center().x, y.min(screen.bottom() - 12.0 - deep)).round()
}

/// How far under the line `line` the answers of `row` end, the question
/// before a refusal included, so that nothing moves when it is asked.
pub(crate) fn depth(line: Pos2, row: f32) -> f32 {
    row - line.y + BUTTON.y + 30.0
}

/// The moments that share the middle of the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    Teleport,
    Friend,
    Gift,
}

/// Seconds between a moment that ends and the next one.
const PAUSE: f64 = 0.6;

/// One moment at a time has the middle of the view: the one there keeps it,
/// and what comes meanwhile waits. Asked in the order they go first: an
/// invitation (someone waits for us), an offer of friendship, a gift.
#[derive(Debug, Default)]
pub(crate) struct Turns {
    holder: Option<Turn>,
    now: f64,
    /// Nothing opens before.
    rest: f64,
    /// What RLVa hid in the last frame: the names (`hidden_key`), the places.
    hidden: (u64, bool),
}

impl Turns {
    /// RLVa has just hidden more, or something else, than in the last frame:
    /// what is on screen leaves at once. A spark on its way to someone, the
    /// picture that sinks behind the line and the welcome hold what they
    /// showed; what still waits comes back as it may be shown now.
    pub(crate) fn hides(&mut self, names: u64, places: bool) -> bool {
        let before = std::mem::replace(&mut self.hidden, (names, places));
        (names != 0 && names != before.0) || (places && !before.1)
    }

    /// A new frame, with the moment on screen now.
    pub(crate) fn begin(&mut self, now: f64, staged: Option<Turn>) {
        (self.now, self.holder) = (now, staged);
        if staged.is_some() {
            self.rest = now + PAUSE;
        }
    }

    pub(crate) fn may(&self, who: Turn) -> bool {
        self.holder.map_or(self.now >= self.rest, |holder| holder == who)
    }

    /// `who` has something to show: the others wait.
    pub(crate) fn take(&mut self, who: Turn) {
        if self.holder.is_none() {
            self.holder = Some(who);
        }
    }

    /// Whether another moment has the view.
    pub(crate) fn taken(&self, who: Turn) -> bool {
        self.holder.is_some_and(|holder| holder != who)
    }
}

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

/// What the answers of an offer are drawn with.
pub(crate) struct Answers<'a> {
    /// The offer's notification.
    pub id: u64,
    /// The top of the row, at its middle.
    pub top: Pos2,
    /// The icon and the label of the main one.
    pub accept: (&'a str, &'a str),
    /// Asked before a refusal is sent; None when a refusal sends nothing.
    pub question: Option<&'a str>,
    pub tones: [Color32; 2],
    pub shown: f32,
    pub now: f64,
    pub still: bool,
}

/// The offer whose refusal is asked about, since when.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Asking(Option<(u64, f64)>);

impl Asking {
    pub(crate) fn about(&self, id: u64) -> bool {
        self.0.is_some_and(|(asked, _)| asked == id)
    }

    /// What a button pressed does: a refusal is asked about first, and
    /// `settled` keeps the same click from answering.
    fn answer(&mut self, id: u64, pressed: usize, now: f64, settled: &mut f64) -> Option<usize> {
        if now < *settled {
            return None;
        }
        match (self.about(id), pressed) {
            // declined for good, or kept
            (true, 0) => {
                self.0 = None;
                Some(2)
            }
            (true, _) => {
                self.0 = None;
                *settled = now + ASKED;
                None
            }
            (false, 2) => {
                self.0 = Some((id, now));
                *settled = now + ASKED;
                None
            }
            (false, other) => Some(other),
        }
    }
}

/// Nothing is answered this long after the question came or went.
const ASKED: f64 = 0.3;

/// The answers of an offer, or the question before a refusal. Returns the
/// one given: 0 accept, 1 later, 2 decline. `press`: a button of the demo.
pub(crate) fn decide(
    ui: &mut egui::Ui,
    over: &egui::Painter,
    p: &Palette,
    row: &Answers<'_>,
    asking: &mut Asking,
    settled: &mut f64,
    press: Option<usize>,
) -> Option<usize> {
    let since = asking.0.filter(|(id, _)| *id == row.id).map(|(_, since)| since);
    let pressed = match since {
        Some(since) => {
            let shown = if row.still { 1.0 } else { ease_out(progress(row.now, since, 0.25)) };
            confirm(ui, over, p, row, row.shown * shown)
        }
        None => answers(ui, over, p, row.top, row.accept, row.tones, row.shown, row.now, row.still),
    };
    let pressed = pressed.or(press)?;
    if row.question.is_none() {
        return (row.now >= *settled).then_some(pressed);
    }
    asking.answer(row.id, pressed, row.now, settled)
}

/// "Decline this gift?": decline (0) or not (1).
fn confirm(ui: &mut egui::Ui, over: &egui::Painter, p: &Palette, row: &Answers<'_>, shown: f32) -> Option<usize> {
    let mut painter = over.clone();
    painter.multiply_opacity(shown);
    let question = painter.layout_no_wrap(row.question.unwrap_or_default().to_owned(), semibold(ui, 15.0), p.ink);
    let at = row.top - vec2(question.size().x * 0.5, 0.0);
    painter.galley_with_override_text_color(at + vec2(0.0, 1.0), question.clone(), p.navy.gamma_multiply(0.7));
    let top = row.top.y + question.size().y + 10.0;
    painter.galley(at, question, p.ink);
    let all = [
        ("x", aurora_i18n::tr!("ui-notifications-decline"), ActionKind::Danger),
        ("arrow-back-up", aurora_i18n::tr!("common-cancel"), ActionKind::Flat),
    ];
    let widths = all.map(|(icon, label, _)| BUTTON.x.max(widgets::action_button_fit(ui, icon, label)));
    let mut left = row.top.x - (widths[0] + widths[1] + 8.0) * 0.5;
    let mut pressed = None;
    for (i, (icon, label, kind)) in all.into_iter().enumerate() {
        let rect = Rect::from_min_size(pos2(left, top), vec2(widths[i], BUTTON.y));
        left += widths[i] + 8.0;
        if button(ui, p, rect, icon, label, kind, shown).clicked() {
            pressed = Some(i);
        }
        rim(&painter, ui, rect, p, false, row.tones, row.now, row.still);
    }
    pressed
}

/// Accept, "Later" and decline, centred under the words; the one pressed.
#[allow(clippy::too_many_arguments)]
fn answers(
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
            resp = resp.on_hover_text(aurora_i18n::tr!("ui-moment-later-hint"));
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

/// The light on a picture's edge, or on the icon that stands for one: it
/// turns by itself, and to the pointer once it is near.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Glint {
    /// Where it looks (radians, on the picture as a square).
    pub angle: f32,
    /// How near the pointer is, 0 to 1.
    pub near: f32,
}

impl Default for Glint {
    fn default() -> Self {
        Self { angle: -2.2, near: 0.0 }
    }
}

impl Glint {
    /// Follow the pointer (None: there is none, or it rests) round `rect`.
    pub(crate) fn follow(&mut self, rect: Rect, pointer: Option<Pos2>, dt: f32) {
        let side = rect.height().max(1.0);
        // (as on a square, whatever the shape of the picture)
        let away = pointer.map(|at| (at - rect.center()) * vec2(side / rect.width().max(1.0), 1.0));
        let far = away.map_or(f32::INFINITY, Vec2::length);
        let near = (1.0 - far / (side * 1.9)).max(0.0);
        self.near += (near - self.near) * (dt * 6.0).min(1.0);
        match away.filter(|away| far < side * 2.6 && *away != Vec2::ZERO) {
            Some(away) => {
                let turn = std::f32::consts::TAU;
                let off = (away.angle() - self.angle + turn * 0.5).rem_euclid(turn) - turn * 0.5;
                self.angle += off * (dt * 5.0).min(1.0);
            }
            None => self.angle += dt * 0.28,
        }
    }
}

/// The pointer while it is used: it rests after a few seconds, and the
/// light turns by itself again.
pub(crate) fn live_pointer(ctx: &egui::Context) -> Option<Pos2> {
    ctx.input(|i| i.pointer.latest_pos().filter(|_| i.pointer.time_since_last_movement() < 4.0))
}

/// What stands for a picture there is none of: `icon`, lit from above, with
/// `glint` on its edge in the two `tones`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lit_icon(painter: &egui::Painter, p: &Palette, icons: &Icons, icon: &str, rect: Rect, glint: &Glint, tones: [Color32; 2]) {
    let Some(icon) = icons.get(icon) else {
        return;
    };
    // its outline: the icon itself, a little to every side, under it; what
    // it sheds, then the rim
    let ink = p.on_accent;
    let near = glint.near;
    for (reach, copies, lit) in [
        (11.0, 16, 0.05 + 0.04 * near),
        (7.0, 16, 0.08 + 0.06 * near),
        (4.2, 16, 0.14 + 0.1 * near),
        (1.6, 20, 0.85),
    ] {
        for k in 0..copies {
            let off = Vec2::angled(k as f32 / copies as f32 * std::f32::consts::TAU) * reach;
            painter.add(icon_mesh(icon.id(), rect.translate(off), |at| {
                let (tone, share) = glint_tone(at.angle() - glint.angle, ink, tones);
                tone.gamma_multiply(lit * share)
            }));
        }
    }
    // its face is deep, so that the rim reads, and light at its top
    let to = vec2(-0.45, -0.9);
    let (deep, light) = (p.violet.lerp_to_gamma(p.violet_light, 0.3), p.violet_light.lerp_to_gamma(ink, 0.6));
    painter.add(icon_mesh(icon.id(), rect, |at| {
        let t = (0.5 + 0.55 * at.dot(to)).clamp(0.0, 1.0);
        deep.lerp_to_gamma(light, t * t * (3.0 - 2.0 * t))
    }));
}

/// The colour of the light on an edge, `off` (radians) from where it looks,
/// and how much of it there is.
fn glint_tone(off: f32, ink: Color32, tones: [Color32; 2]) -> (Color32, f32) {
    let facing = off.cos();
    let lobe = facing.max(0.0).powi(3) + 0.7 * (-facing).max(0.0).powi(4);
    let side = off.sin();
    let tone = ink.lerp_to_gamma(tones[usize::from(side > 0.0)], side.abs().sqrt().min(1.0) * 0.9);
    (tone, lobe.min(1.0))
}

/// A texture over `rect`, `color` giving its tint from the middle (0) to
/// the sides (-1 and 1).
fn icon_mesh(texture: egui::TextureId, rect: Rect, color: impl Fn(Vec2) -> Color32) -> egui::Mesh {
    const STEPS: u32 = 10;
    let mut mesh = egui::Mesh::with_texture(texture);
    for y in 0..=STEPS {
        for x in 0..=STEPS {
            let uv = vec2(x as f32, y as f32) / STEPS as f32;
            mesh.vertices.push(egui::epaint::Vertex {
                pos: rect.min + uv * rect.size(),
                uv: uv.to_pos2(),
                color: color(uv * 2.0 - Vec2::splat(1.0)),
            });
        }
    }
    for y in 0..STEPS {
        for x in 0..STEPS {
            let at = y * (STEPS + 1) + x;
            mesh.add_triangle(at, at + 1, at + STEPS + 1);
            mesh.add_triangle(at + 1, at + STEPS + 2, at + STEPS + 1);
        }
    }
    mesh
}

/// Where what goes to the inventory is told: on its button, or under it on
/// a bar at the top. `shown` slides it there.
pub(crate) fn by_inventory(ctx: &egui::Context, shown: f32) -> (Align2, Pos2) {
    let screen = ctx.content_rect();
    let bag = ctx.read_response(super::bars::tool_button_id("inventory")).map_or(
        Rect::from_center_size(pos2(screen.center().x, screen.bottom() - 30.0), Vec2::splat(30.0)),
        |r| r.rect,
    );
    let slide = (1.0 - shown) * 10.0;
    if bag.center().y < screen.center().y {
        (Align2::CENTER_TOP, bag.center_bottom() + vec2(0.0, 24.0 - slide))
    } else {
        (Align2::CENTER_BOTTOM, bag.center_top() + vec2(0.0, slide - 24.0))
    }
}

/// What became of an answer, in words without a panel: `caps`, the name, a
/// line of light as far as it is `drawn`, and one button.
pub(crate) struct Note<'a> {
    pub id: egui::Id,
    pub place: (Align2, Pos2),
    pub caps: (&'a str, Color32),
    pub name: String,
    /// The button's icon and label.
    pub button: (&'a str, &'a str),
    pub shown: f32,
    pub drawn: f32,
}

impl Note<'_> {
    /// Whether its button was clicked, and whether the pointer is on it.
    pub(crate) fn show(self, ctx: &egui::Context, p: &Palette) -> (bool, bool) {
        let screen = ctx.content_rect();
        let mut clicked = false;
        let area = egui::Area::new(self.id)
            .fade_in(false)
            .order(egui::Order::Foreground)
            .pivot(self.place.0)
            .fixed_pos(self.place.1)
            .constrain_to(screen.shrink(12.0))
            .show(ctx, |ui| {
                ui.multiply_opacity(self.shown);
                let over = ui.painter().with_clip_rect(screen);
                let soft = over.add(egui::Shape::Noop);
                let shade = over.add(egui::Shape::Noop);
                let caps = spaced(ui, &self.caps.0.to_uppercase(), 10.5, self.caps.1);
                let mut job = egui::text::LayoutJob::simple_singleline(self.name, semibold(ui, 17.0), p.ink);
                job.wrap = egui::text::TextWrapping::truncate_at_width(340.0);
                let name = ui.painter().layout_job(job);
                let (icon, label) = self.button;
                let face = vec2(widgets::action_button_fit(ui, icon, label), 32.0);
                let width = face.x.max(name.size().x).max(caps.size().x);
                let tall = caps.size().y + 3.0 + name.size().y + 8.0 + 13.0 + face.y;
                let (whole, _) = ui.allocate_exact_size(vec2(width, tall), egui::Sense::hover());
                // (a name tag or a text may be behind it)
                let around = whole.expand2(vec2(150.0, 46.0));
                over.set(soft, aurora_render::soften(around, self.shown));
                over.set(shade, soft_shade(around, p.navy));
                let mut y = whole.top();
                for (galley, gap) in [(caps, 3.0), (name, 8.0)] {
                    let left = pos2(whole.center().x - galley.size().x * 0.5, y);
                    y += galley.size().y + gap;
                    over.galley_with_override_text_color(left + vec2(0.0, 1.0), galley.clone(), p.navy.gamma_multiply(0.7));
                    over.galley(left, galley, p.ink);
                }
                hair(&over, pos2(whole.center().x, y), width * 0.5 * self.drawn, p.ink);
                y += 13.0;
                let rect = Rect::from_min_size(pos2(whole.center().x - face.x * 0.5, y), face);
                clicked = button(ui, p, rect, icon, label, ActionKind::Flat, 1.0).clicked();
            });
        (clicked, area.response.contains_pointer())
    }
}

/// The name of who gives or invites; it is asked for until it is known.
pub(crate) fn known_name(world: &World, id: &Uuid) -> String {
    let mut shown = world.social.display_name_in(NameScope::Roster, id);
    if shown == "…" {
        world.social.avatar_names.want(id);
        shown = world.person_name_in(NameScope::Roster, id).unwrap_or(shown);
    }
    // (on one line, and never turning the words around it)
    crate::world::dialog_names::shown(&shown).into_owned()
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

/// What the light of a moment is measured in (points): the northern lights,
/// the blur and the shade grow with the view, up to a point.
pub(crate) fn unit(screen: Rect) -> f32 {
    screen.height().clamp(640.0, 1000.0) * 0.686
}

/// Words centred under `top`, on lines of about the same length, three at
/// the most. Returns their bottom, and whether some are left out.
#[allow(clippy::too_many_arguments)]
pub(crate) fn said(
    ui: &egui::Ui,
    painter: &egui::Painter,
    p: &Palette,
    text: String,
    size: f32,
    strength: f32,
    top: Pos2,
    width: f32,
) -> (f32, bool) {
    let laid = |width: f32| {
        let mut job = egui::text::LayoutJob::simple(text.clone(), FontId::proportional(size), p.ink, width);
        job.halign = egui::Align::Center;
        job.wrap.max_rows = 3;
        ui.painter().layout_job(job)
    };
    let mut galley = laid(width);
    // (no word alone on the last line)
    if galley.rows.len() > 1 && !galley.elided {
        for step in 1..=8 {
            let narrower = laid(width * (1.0 - step as f32 * 0.06));
            if narrower.rows.len() > galley.rows.len() || narrower.elided {
                break;
            }
            galley = narrower;
        }
    }
    painter.galley_with_override_text_color(top + vec2(0.0, 1.0), galley.clone(), p.navy.gamma_multiply(0.7));
    let (bottom, cut) = (top.y + galley.size().y, galley.elided);
    painter.galley_with_override_text_color(top, galley, p.ink.gamma_multiply(strength));
    (bottom, cut)
}

/// The gift's name: large, smaller when long, then on two lines.
pub(crate) fn title(ui: &egui::Ui, text: &str, width: f32, color: Color32) -> Arc<egui::Galley> {
    let text = text.to_uppercase();
    let mut galley = None;
    for size in [31.0, 26.0, 22.0] {
        let laid = ui.painter().layout_no_wrap(text.clone(), semibold(ui, size), color);
        if laid.size().x <= width {
            return laid;
        }
        galley = Some(size);
    }
    let mut job = egui::text::LayoutJob::simple(text, semibold(ui, galley.unwrap_or(22.0)), color, width);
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

/// Up from nothing and back to nothing, from 0 to 1. Never under zero: the
/// sine of an `f32`'s pi is, by a hair, which is no opacity, and has no
/// power.
pub(crate) fn swell(t: f32) -> f32 {
    (t * std::f32::consts::PI).sin().max(0.0)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_rlva_hides_clears_the_view_once() {
        let mut turns = Turns::default();
        assert!(!turns.hides(0, false));
        assert!(turns.hides(0, true) && !turns.hides(0, true));
        assert!(turns.hides(5, true) && !turns.hides(5, true));
        // an exception taken back
        assert!(turns.hides(3, true));
        // lifted
        assert!(!turns.hides(0, true) && !turns.hides(0, false));
    }

    #[test]
    fn a_swell_ends_at_nothing_not_under_it() {
        assert!(std::f32::consts::PI.sin() < 0.0);
        assert_eq!((swell(0.0), swell(1.0)), (0.0, 0.0));
        assert_eq!((swell(1.0).powf(1.5), swell(0.5)), (0.0, 1.0));
        let last = 1.0_f32.next_down();
        assert!(swell(last) >= 0.0 && swell(last).powf(0.8).is_finite());
    }

    #[test]
    fn moments_take_turns() {
        let mut turns = Turns::default();
        turns.begin(10.0, None);
        assert!(turns.may(Turn::Teleport) && turns.may(Turn::Gift));
        // the first asked has something: the others wait
        turns.take(Turn::Teleport);
        assert!(turns.may(Turn::Teleport) && !turns.may(Turn::Friend) && turns.taken(Turn::Gift));
        // a gift being read is not pushed away by an invitation
        turns.begin(11.0, Some(Turn::Gift));
        turns.take(Turn::Teleport);
        assert!(turns.may(Turn::Gift) && !turns.may(Turn::Teleport));
        // it ends, a breath, then the next
        turns.begin(11.1, None);
        assert!(!turns.may(Turn::Teleport) && !turns.taken(Turn::Teleport));
        turns.begin(11.0 + PAUSE, None);
        assert!(turns.may(Turn::Teleport));
    }

    #[test]
    fn an_offer_nobody_looks_at_steps_aside_and_a_stall_does_not_count() {
        let mut unseen = Unseen::default();
        let mut run = |seconds: f32, kept: bool| (0..(seconds * 10.0) as usize).any(|_| unseen.passes(kept, 0.1));
        assert!(!run(ASIDE - 1.0, false));
        // looked at: it starts again
        assert!(!run(0.1, true));
        assert!(!run(ASIDE - 1.0, false));
        assert!(run(2.0, false));
    }

    #[test]
    fn the_answers_stay_in_a_small_view() {
        let view = |w: f32, h: f32| Rect::from_min_size(Pos2::ZERO, vec2(w, h));
        // room enough: a little over the middle, however deep the words go
        assert_eq!(line_of(view(1600.0, 900.0), 0.0), line_of(view(1600.0, 900.0), 260.0));
        // the smallest window at the largest interface size
        let small = view(400.0, 280.0);
        assert!(line_of(small, 0.0).y + 200.0 > 280.0);
        assert!(line_of(small, 200.0).y + 200.0 <= 280.0);
    }

    #[test]
    fn a_light_on_a_resident_goes_on_until_it_is_out() {
        let glow = Some((Uuid::from_u128(3), 10.0));
        assert!(glows(glow, 9.0) && glows(glow, 10.0 + GLOW - 0.01));
        assert!(!glows(glow, 10.0 + GLOW) && !glows(None, 0.0));
    }

    fn square() -> Rect {
        Rect::from_center_size(pos2(400.0, 300.0), Vec2::splat(160.0))
    }

    #[test]
    fn the_light_on_an_edge_turns_to_the_pointer_and_by_itself() {
        let mut glint = Glint::default();
        for _ in 0..120 {
            glint.follow(square(), Some(pos2(500.0, 300.0)), 1.0 / 60.0);
        }
        assert!(glint.angle.cos() > 0.99 && glint.near > 0.5, "{glint:?}");
        // the short way round, over the half turn
        let mut glint = Glint {
            angle: 3.0,
            ..Glint::default()
        };
        glint.follow(square(), Some(pos2(300.0, 299.0)), 1.0 / 60.0);
        assert!((3.0..3.2).contains(&glint.angle));
        // far away, or at rest
        for pointer in [None, Some(pos2(4000.0, 300.0))] {
            let mut glint = Glint {
                near: 1.0,
                ..Glint::default()
            };
            let before = glint.angle;
            for _ in 0..120 {
                glint.follow(square(), pointer, 1.0 / 60.0);
            }
            assert!(glint.angle > before && glint.near < 0.01);
        }
        // on a wide picture its corners are where a square's are
        let wide = Rect::from_center_size(pos2(400.0, 300.0), vec2(320.0, 160.0));
        let mut glint = Glint::default();
        for _ in 0..240 {
            glint.follow(wide, Some(wide.right_bottom()), 1.0 / 60.0);
        }
        assert!((glint.angle.rem_euclid(std::f32::consts::TAU) - std::f32::consts::FRAC_PI_4).abs() < 0.02);
    }

    #[test]
    fn a_refusal_is_asked_about_before_it_is_sent() {
        let (mut asking, mut settled) = (Asking::default(), 0.0);
        let mut press = |asking: &mut Asking, button, now| asking.answer(1, button, now, &mut settled);
        assert_eq!(press(&mut asking, 0, 1.0), Some(0));
        assert_eq!(press(&mut asking, 1, 1.0), Some(1));
        assert_eq!(press(&mut asking, 2, 10.0), None);
        assert!(asking.about(1) && !asking.about(2));
        // the second click of a double click answers nothing
        assert_eq!(press(&mut asking, 0, 10.1), None);
        assert_eq!(press(&mut asking, 1, 11.0), None);
        assert!(!asking.about(1), "kept");
        assert_eq!(press(&mut asking, 2, 12.0), None);
        assert_eq!(press(&mut asking, 0, 13.0), Some(2));
        assert!(!asking.about(1));
        // asked about one offer, another one is not
        assert_eq!(press(&mut asking, 2, 14.0), None);
        assert_eq!(asking.answer(2, 0, 15.0, &mut 0.0), Some(0));
    }
}
