//! A gift in the middle of the view: a resident's inventory offer opens on
//! one line of light instead of a toast. An Aurora addition, on by default
//! (Preferences › Chat › Toasts); the Legacy Viewer has only the toast of
//! UserGiveItem.
//!
//! The offer stays the notification centre's, as a friendship's is
//! (`friend_prompt.rs`): answering here answers it there with the same
//! reply, "Later" leaves it under the bell, and an offer answered from the
//! bell or from its conversation leaves the screen with it. Gifts that come
//! while one is open join it on the line, one at a time: nothing being read
//! or about to be clicked moves, and only the gift in the middle is
//! answered, but for "Accept all", which counts what it accepts.
//!
//! The spark comes from the giver's avatar when it is in view, from the
//! edge of the screen otherwise, and always for a giver whose name RLVa
//! hides. All of it is drawn on this viewer only (`aurora_render::ui_moment`
//! for the light): nothing is sent but the answers.

use super::icons::Icons;
use super::widgets::{self, ActionKind};
use crate::theme::Palette;
use crate::world::World;
use crate::world::names::NameScope;
use crate::world::notifications::{Data, Notifications, Response};
use aurora_render::ui_moment::{self, Moment};
use egui::{Align2, Color32, FontId, Pos2, Rect, Vec2, pos2, vec2};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

mod tint;

/// Side of the picture in the middle, and of those that wait beside it.
const PIC: f32 = 136.0;
const SMALL: f32 = 56.0;
/// How far above the line a picture stands.
const GAP: f32 = 13.0;
/// Radius of a picture's corners.
const CORNER: f32 = 4.0;
/// Half the line, in points.
const HALF_LINE: f32 = 306.0;
/// The gifts shown waiting beside the one in the middle; "+2" says the rest.
const SHOWN: usize = 4;
const BUTTON: Vec2 = vec2(106.0, 34.0);

/// Seconds: the spark gathers at the giver, then flies.
const GATHER: f64 = 0.43;
const FLY: f64 = 1.05;
const REST: f64 = 0.3;
/// The line runs from its middle to its ends; the northern lights rise.
const SPLIT: f64 = 1.25;
const RISE: f64 = 1.9;
const LEAVE: f64 = 0.6;
/// Nothing is answered this long after what the buttons answer changed.
const SETTLE: f64 = 0.55;
/// "In your inventory" stays this long.
const KEPT: f64 = 7.0;
/// Farther than this from us (m), a giver is not looked for in the view.
const NEAR: f32 = 48.0;

type Colours = [[f32; 3]; 2];

/// An offer, as the moment shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Gift {
    /// Its notification.
    pub id: u64,
    pub from: Uuid,
    /// The giver's name may be shown, and so their picture and where they
    /// stand (`inventory_offers::Offer::named`).
    pub named: bool,
    pub giver: String,
    pub item: String,
    pub object: Uuid,
    /// Its own picture, or one its folder borrows from what it holds.
    pub picture: Option<Uuid>,
    pub made_by: Option<String>,
    pub can: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Action {
    Answer(u64, Response),
    /// Show what was kept in the inventory.
    Show(Uuid),
    /// Open the conversation with the giver, for our own words.
    Thank(Uuid),
    Profile(Uuid),
}

/// What the moment draws with.
pub struct Env<'a> {
    pub pics: &'a HashMap<Uuid, egui::TextureHandle>,
    pub images: &'a HashMap<Uuid, egui::TextureHandle>,
    /// Preferences › Interface › Reduce animations off.
    pub motion: bool,
    /// The light takes the colours of the gift.
    pub colours: bool,
    /// The bell, where "Later" goes.
    pub bell: Option<Rect>,
}

/// A spark on its way.
#[derive(Clone, Copy, Debug)]
struct Flight {
    from: Pos2,
    to: Pos2,
    bend: Vec2,
    start: f64,
    /// Seconds it gathers before it leaves.
    wait: f64,
    dur: f64,
}

impl Flight {
    fn end(&self) -> f64 {
        self.start + self.wait + self.dur
    }

    /// How far it is and how bright; None once it is gone.
    fn at(&self, now: f64) -> Option<(f32, f32)> {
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

/// A gift in its place on the line, since when.
#[derive(Clone, Copy, Debug)]
struct Placed {
    id: u64,
    since: f64,
}

/// The line, from the spark that opens it to its end.
#[derive(Clone, Copy, Debug)]
struct Stage {
    /// When the line opens (the spark has arrived).
    open: f64,
    close: Option<f64>,
}

/// A picture that leaves the middle.
#[derive(Clone, Debug)]
struct Gone {
    picture: Option<Uuid>,
    at: f64,
}

/// What was kept, for "Open inventory" and "Say thanks".
#[derive(Clone, Debug)]
struct Kept {
    item: String,
    count: usize,
    object: Uuid,
    from: Option<Uuid>,
    show: f64,
    until: f64,
    thanked: bool,
}

/// The buttons, for the demo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Accept,
    Later,
    Decline,
    All,
    Thanks,
}

#[derive(Default)]
pub struct GiftMomentUi {
    /// Gifts put off with "Later": they wait under the bell only.
    later: HashSet<u64>,
    stage: Option<Stage>,
    middle: Option<Placed>,
    beside: Vec<Placed>,
    /// The one whose spark is on its way to the line.
    coming: Option<Placed>,
    gone: Option<Gone>,
    flight: Option<Flight>,
    kept: Option<Kept>,
    /// No answer is taken before this.
    settled: f64,
    /// The colours each picture gives, as its pixels came.
    tints: HashMap<Uuid, Option<Colours>>,
    colours: Colours,
    coloured: f32,
    last: f64,
    /// Where the givers looked for stand on the screen.
    givers: HashMap<Uuid, Pos2>,
    sought: HashSet<Uuid>,
    /// The giver the spark leaves or comes back to, and when.
    glow: Option<(Uuid, f64)>,
    now: f64,
    /// The picture in the middle at the last frame: the one that leaves.
    seen: Option<Uuid>,
    /// An answer given without the pointer (AURORA_DEMO_GIFT).
    press: Option<Press>,
    pub wanted_pics: HashSet<Uuid>,
    pub wanted_images: HashSet<Uuid>,
}

/// The light a moment lays on the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldLight {
    /// Around us, or around that resident.
    pub around: Option<Uuid>,
    /// 0 to 1.
    pub strength: f32,
    /// Linear.
    pub colour: [f32; 3],
}

impl GiftMomentUi {
    /// The session ended: notifications are numbered from the start again.
    pub fn session_ended(&mut self) {
        let tints = std::mem::take(&mut self.tints);
        *self = Self { tints, ..Self::default() };
    }

    /// The pixels of an interface picture came: the colours it would give.
    pub fn note_picture(&mut self, picture: Uuid, rgba: &[u8]) {
        if self.tints.len() > 4096 {
            self.tints.clear();
        }
        self.tints.insert(picture, tint::of(rgba));
    }

    /// The gifts waiting for an answer here, oldest first. With the moment
    /// on (`enabled`), each gets no toast (it is `quiet`: listed under the
    /// bell only); while nothing may cover the view (`allowed` false) they
    /// wait, and show after.
    pub fn next(&mut self, list: &mut Notifications, enabled: bool, allowed: bool) -> Vec<u64> {
        self.later.retain(|id| list.list.iter().any(|n| n.id == *id));
        if !enabled {
            return Vec::new();
        }
        let mut waiting = Vec::new();
        for n in list.list.iter_mut() {
            if gives(&n.data) && !self.later.contains(&n.id) {
                n.quiet = true;
                waiting.push(n.id);
            }
        }
        if allowed { waiting } else { Vec::new() }
    }

    pub fn press(&mut self, button: Press) {
        self.press = Some(button);
    }

    /// Whether anything of it is on screen.
    pub fn active(&self) -> bool {
        self.stage.is_some() || self.flight.is_some() || self.kept.is_some()
    }

    /// Where the givers stand on the screen this frame; `find` answers for
    /// one in view and near enough.
    pub fn see(&mut self, find: impl Fn(Uuid) -> Option<(Pos2, f32)>) {
        self.givers = self
            .sought
            .iter()
            .filter_map(|id| find(*id).filter(|(_, far)| *far <= NEAR).map(|(at, _)| (*id, at)))
            .collect();
    }

    /// What the moment lights in the world now, if anything.
    pub fn world_lights(&self) -> Vec<WorldLight> {
        let own = linear([0.70, 0.78, 1.0]);
        let tone = linear(std::array::from_fn(|k| 0.5 * self.colours[0][k] + 0.5));
        let colour = std::array::from_fn(|k| own[k] + (tone[k] - own[k]) * self.coloured);
        let mut out = Vec::new();
        if let Some(stage) = self.stage {
            let (rise, fade) = (stage_rise(&stage, self.now), stage_fade(&stage, self.now));
            // it breathes with the northern lights
            let breath = 0.93 + 0.07 * ((self.now / 0.9).sin() * (self.now / 0.37).sin()) as f32;
            let strength = rise * fade * breath;
            if strength > 0.002 {
                out.push(WorldLight {
                    around: None,
                    strength,
                    colour,
                });
            }
        }
        if let Some((giver, at)) = self.glow {
            let t = ((self.now - at) / 1.1) as f32;
            if (0.0..1.0).contains(&t) {
                out.push(WorldLight {
                    around: Some(giver),
                    strength: (t * std::f32::consts::PI).sin().powf(1.5) * 0.8,
                    colour,
                });
            }
        }
        out
    }

    /// Everything leaves the screen at once (mouselook, do not disturb).
    fn clear(&mut self) {
        self.stage = None;
        self.middle = None;
        self.beside.clear();
        self.coming = None;
        self.gone = None;
        self.flight = None;
        self.glow = None;
    }

    /// Follow what waits: open the line for a first gift, bring the others
    /// to it one at a time, let go of what was answered elsewhere.
    fn follow(&mut self, now: f64, gifts: &[Gift], line: Pos2, screen: Rect, motion: bool) {
        if let Some(stage) = self.stage
            && let Some(close) = stage.close
            && now >= close + if motion { LEAVE } else { 0.0 }
        {
            self.stage = None;
            self.gone = None;
        }
        if self.flight.is_some_and(|f| f.at(now).is_none() && now > f.start) {
            self.flight = None;
        }
        let waits = |id: u64| gifts.iter().any(|g| g.id == id);
        self.beside.retain(|g| waits(g.id));
        self.coming = self.coming.filter(|g| waits(g.id));
        if let Some(middle) = self.middle
            && !waits(middle.id)
        {
            self.leave_middle(now, None, line);
        }
        if let Some(coming) = self.coming
            && now >= coming.since
        {
            self.coming = None;
            self.beside.push(coming);
            // "Accept all" counts one more
            self.settled = self.settled.max(now + if self.beside.len() == 1 { 0.0 } else { SETTLE });
        }
        let new = |ui: &Self, g: &Gift| {
            ui.middle.is_none_or(|m| m.id != g.id) && !ui.beside.iter().any(|b| b.id == g.id) && ui.coming.is_none_or(|c| c.id != g.id)
        };
        if self.stage.is_none() {
            let Some(first) = gifts.first() else {
                return;
            };
            self.kept = None;
            let open = if motion {
                self.send_from(first, line, now, screen).end()
            } else {
                now
            };
            self.stage = Some(Stage { open, close: None });
            self.middle = Some(Placed { id: first.id, since: open });
            self.settled = open + 0.9;
            return;
        }
        let open = self.stage.is_some_and(|s| s.close.is_none() && now >= s.open + 1.2);
        if open
            && self.coming.is_none()
            && self.flight.is_none()
            && let Some(gift) = gifts.iter().find(|g| new(self, g))
        {
            let slot = slot(self.beside.len().min(SHOWN - 1), line).center_bottom();
            let since = if motion {
                self.send_from(gift, slot + vec2(0.0, GAP), now, screen).end()
            } else {
                now
            };
            self.coming = Some(Placed { id: gift.id, since });
        }
    }

    /// A spark from the giver of `gift` to `to`.
    fn send_from(&mut self, gift: &Gift, to: Pos2, now: f64, screen: Rect) -> Flight {
        let giver = self.givers.get(&gift.from).copied().filter(|_| gift.named);
        let flight = match giver {
            Some(from) => {
                self.glow = Some((gift.from, now));
                Flight {
                    from,
                    to,
                    bend: vec2(screen.width() * 0.02, -screen.height() * 0.3),
                    start: now,
                    wait: GATHER,
                    dur: FLY,
                }
            }
            None => Flight {
                from: pos2(screen.right() + 20.0, screen.top() + screen.height() * 0.68),
                to,
                bend: vec2(-screen.width() * 0.02, -screen.height() * 0.42),
                start: now,
                wait: 0.0,
                dur: FLY,
            },
        };
        self.flight = Some(flight);
        flight
    }

    /// The gift in the middle is answered: it goes to `to` (nowhere: it
    /// fades), the next one takes its place, or the line closes.
    fn leave_middle(&mut self, now: f64, to: Option<Pos2>, line: Pos2) {
        self.gone = Some(Gone {
            picture: self.seen,
            at: now,
        });
        if let Some(to) = to {
            self.flight = Some(Flight {
                from: line,
                to,
                bend: vec2(0.0, -90.0),
                start: now + 0.22,
                wait: 0.0,
                dur: 0.8,
            });
        }
        self.settled = now + SETTLE;
        if self.beside.is_empty() {
            self.middle = None;
            if let Some(stage) = &mut self.stage {
                stage.close = Some(now + if self.coming.is_some() { 0.0 } else { 0.12 });
            }
            // (one still on its way opens a line of its own)
            self.coming = None;
        } else {
            let next = self.beside.remove(0);
            self.middle = Some(Placed {
                id: next.id,
                since: now + 0.18,
            });
        }
    }

    /// Draw the gifts of `gifts` (from `next`), over the world and without
    /// blocking it beside them.
    #[allow(clippy::too_many_arguments)]
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, icons: &Icons, gifts: &[Gift], allowed: bool, env: &Env<'_>) -> Vec<Action> {
        let now = ctx.input(|i| i.time);
        let dt = (now - self.last).clamp(0.0, 0.1) as f32;
        (self.last, self.now) = (now, now);
        // a gift starts once its giver was looked for (`see`, a frame later):
        // the spark leaves them, not the edge of the screen
        let looked = std::mem::replace(&mut self.sought, gifts.iter().filter(|g| g.named).map(|g| g.from).collect());
        let ready = gifts.iter().take_while(|g| !g.named || looked.contains(&g.from)).count();
        if ready < gifts.len() {
            ctx.request_repaint();
        }
        if let Some(kept) = &self.kept {
            self.sought.extend(kept.from);
        }
        if !allowed {
            self.clear();
            return Vec::new();
        }
        let screen = ctx.content_rect();
        let line = pos2(screen.center().x, (screen.center().y - 26.0).max(screen.top() + PIC + 70.0)).round();
        self.follow(now, &gifts[..ready], line, screen, env.motion);
        let mut out = Vec::new();
        if !self.active() {
            return out;
        }
        self.colour(gifts, env, dt);
        if self.stage.is_some() || self.flight.is_some() {
            self.draw(ctx, p, icons, gifts, env, screen, line, &mut out);
        }
        self.draw_kept(ctx, p, env, &mut out);
        if env.motion {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        out
    }

    /// Slide to the colours of the gift in the middle, or back to Aurora's.
    fn colour(&mut self, gifts: &[Gift], env: &Env<'_>, dt: f32) {
        let step = if env.motion { 1.0 - (-dt * 5.0).exp() } else { 1.0 };
        // (while it leaves, the line keeps what it has)
        let Some(gift) = self.middle.and_then(|m| gifts.iter().find(|g| g.id == m.id)) else {
            return;
        };
        let wanted = gift
            .picture
            .filter(|id| env.colours && env.images.contains_key(id))
            .and_then(|id| self.tints.get(&id).copied().flatten());
        if let Some(wanted) = wanted {
            if self.coloured < 0.02 {
                self.colours = wanted;
            }
            for (have, want) in self.colours.iter_mut().flatten().zip(wanted.iter().flatten()) {
                *have += (want - *have) * step;
            }
        }
        self.coloured += (f32::from(u8::from(wanted.is_some())) - self.coloured) * step;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        icons: &Icons,
        gifts: &[Gift],
        env: &Env<'_>,
        screen: Rect,
        line: Pos2,
        out: &mut Vec<Action>,
    ) {
        let now = self.now;
        let still = !env.motion;
        let stage = self.stage;
        let open = stage.is_some_and(|s| now >= s.open);
        let rise = stage.map_or(0.0, |s| if still { 1.0 } else { stage_rise(&s, now) });
        let fade = stage.map_or(1.0, |s| stage_fade(&s, now));
        let split = stage.map_or(0.0, |s| {
            if still {
                1.0
            } else {
                ((now - s.open) / SPLIT).clamp(0.0, 1.0) as f32
            }
        });
        let middle = self.middle.and_then(|m| Some((m, gifts.iter().find(|g| g.id == m.id)?)));
        let pic = Rect::from_center_size(line - vec2(0.0, GAP + PIC * 0.5), Vec2::splat(PIC));
        let top_left = pos2(line.x - 190.0, pic.top());
        let pointer = ctx.pointer_latest_pos().unwrap_or(line);
        let unit = screen.height().clamp(640.0, 1000.0);
        let half = HALF_LINE.min(screen.width() * 0.42);
        egui::Area::new(egui::Id::unique("gift_moment"))
            .fade_in(false)
            .order(egui::Order::Foreground)
            .fixed_pos(top_left)
            .constrain(false)
            .show(ctx, |ui| {
                let over = ui.painter().with_clip_rect(screen);
                if rise > 0.0 {
                    let soft = Rect::from_center_size(line + vec2(0.0, 18.0), vec2(half * 2.9, unit * 0.74));
                    over.add(aurora_render::glass_soft(soft, rise * fade));
                }
                // the picture rises from behind the line, and sinks into it
                let up = middle.map_or(0.0, |(m, _)| {
                    if still {
                        1.0
                    } else {
                        ease_out(progress(now, m.since + 0.12, 0.75))
                    }
                });
                let flying = self.flight.and_then(|f| Some((f, f.at(now)?)));
                let (flight, travel, spark) = match flying {
                    Some((f, (travel, spark))) if !still => ([f.from, f.to, f.from.lerp(f.to, 0.5) + f.bend], travel, spark),
                    _ => ([line; 3], 0.0, 0.0),
                };
                let has_picture = middle.is_some_and(|(_, g)| g.picture.is_some_and(|id| env.images.contains_key(&id)));
                let moment = Moment {
                    centre: line,
                    pointer: if still { line } else { pointer },
                    unit,
                    half_line: half / unit,
                    time: if still { 40.0 } else { (now % 7200.0) as f32 },
                    flight,
                    travel,
                    spark,
                    split,
                    rise,
                    fade,
                    shade_reach: 150.0 / unit,
                    shade: 0.8,
                    colours: self.colours,
                    coloured: self.coloured,
                    picture: pic,
                    radius: CORNER,
                    edge: if has_picture { progress(up.into(), 0.8, 0.2) * fade } else { 0.0 },
                };
                // the whole screen while a spark crosses it, the line's
                // surroundings once it waits
                let around = if spark > 0.0 {
                    screen
                } else {
                    Rect::from_min_max(line - vec2(half * 1.9, unit * 0.8), line + vec2(half * 1.9, unit * 0.62)).intersect(screen)
                };
                ui_moment::paint(&over, around, moment);
                if !open {
                    return;
                }
                let above = over.with_clip_rect(Rect::from_min_max(screen.min, pos2(screen.right(), line.y - 1.0)));
                if let Some(gone) = &self.gone {
                    let down = if still { 1.0 } else { progress(now, gone.at, 0.32).powi(2) };
                    if down < 1.0 {
                        let mut above = above.clone();
                        above.multiply_opacity(1.0 - down * 0.4);
                        self.picture(&above, p, icons, env, gone.picture, pic.translate(vec2(0.0, down * (PIC + GAP))));
                    }
                }
                let Some((placed, gift)) = middle else {
                    return;
                };
                let at = pic.translate(vec2(0.0, (1.0 - up) * (PIC + GAP)));
                self.wanted_images.extend(gift.picture);
                self.seen = gift.picture;
                self.picture(&above, p, icons, env, gift.picture, at);
                let look = ui.interact(pic, ui.scope_id().with("picture"), egui::Sense::hover());
                self.details(ui, &over, p, gift, look.hovered() && up > 0.9, line, still);
                self.waiting(ui, &above, &over, p, icons, gifts, env, line, now, still);
                self.words(ui, &over, p, gifts, env, placed, gift, line, now, still, screen, out);
            });
    }

    fn picture(&self, painter: &egui::Painter, p: &Palette, icons: &Icons, env: &Env<'_>, picture: Option<Uuid>, rect: Rect) {
        let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        if let Some(texture) = picture.and_then(|id| env.images.get(&id)) {
            painter.add(egui::epaint::RectShape::filled(rect, CORNER, widgets::PICTURE_TINT).with_texture(texture.id(), whole));
            return;
        }
        // no picture, or not here yet: a gift, lit from above
        let Some(icon) = icons.get("gift-filled") else {
            return;
        };
        let rect = Rect::from_center_size(rect.center() + vec2(0.0, rect.height() * 0.08), rect.size() * 0.8);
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

    /// Who made it and what we can do with it, on either side of the
    /// picture while the pointer looks at it.
    #[allow(clippy::too_many_arguments)]
    fn details(&self, ui: &egui::Ui, over: &egui::Painter, p: &Palette, gift: &Gift, looked: bool, line: Pos2, still: bool) {
        let shown = ui
            .ctx()
            .animate_bool_with_time(ui.scope_id().with(("details", gift.id)), looked, if still { 0.0 } else { 0.22 });
        if shown <= 0.0 {
            return;
        }
        let mut painter = over.clone();
        painter.multiply_opacity(shown);
        let away = PIC * 0.5 + 26.0 + (1.0 - shown) * 8.0;
        for (side, title, text) in [
            (-1.0, aurora_i18n::tr!("ui-gift-moment-made-by"), &gift.made_by),
            (1.0, aurora_i18n::tr!("ui-gift-moment-you-can"), &gift.can),
        ] {
            // (the gifts that wait stand on the right)
            let Some(text) = text.as_ref().filter(|_| side < 0.0 || self.beside.is_empty()) else {
                continue;
            };
            let align = if side < 0.0 { Align2::RIGHT_BOTTOM } else { Align2::LEFT_BOTTOM };
            let at = pos2(line.x + side * away, line.y - 14.0);
            painter.text(at, align, text, semibold(ui, 14.0), p.ink);
            let caps = spaced(ui, &title.to_uppercase(), 10.5, p.muted);
            let x = if side < 0.0 { at.x - caps.size().x } else { at.x };
            painter.galley(pos2(x, at.y - 36.0), caps, p.muted);
        }
    }

    /// The gifts that wait beside the one in the middle: a click brings one
    /// there.
    #[allow(clippy::too_many_arguments)]
    fn waiting(
        &mut self,
        ui: &mut egui::Ui,
        above: &egui::Painter,
        over: &egui::Painter,
        p: &Palette,
        icons: &Icons,
        gifts: &[Gift],
        env: &Env<'_>,
        line: Pos2,
        now: f64,
        still: bool,
    ) {
        let mut chosen = None;
        for (i, placed) in self.beside.iter().enumerate().take(SHOWN) {
            let Some(gift) = gifts.iter().find(|g| g.id == placed.id) else {
                continue;
            };
            self.wanted_images.extend(gift.picture);
            let up = if still { 1.0 } else { ease_out(progress(now, placed.since, 0.5)) };
            let rect = slot(i, line);
            let resp = ui
                .interact(rect, ui.scope_id().with(("waits", gift.id)), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let hot = ui
                .ctx()
                .animate_bool_with_time(resp.id.with("hot"), resp.hovered(), if still { 0.0 } else { 0.14 });
            let mut painter = above.clone();
            painter.multiply_opacity(0.72 + 0.28 * hot);
            let at = rect.translate(vec2(0.0, (1.0 - up) * (SMALL + GAP) - hot * 4.0));
            self.picture(&painter, p, icons, env, gift.picture, at);
            if resp.hovered() {
                let name = ui.painter().layout_no_wrap(gift.item.clone(), semibold(ui, 12.5), p.ink);
                over.galley(pos2(rect.center().x - name.size().x * 0.5, rect.top() - 28.0), name, p.ink);
            }
            if resp.clicked() && now >= self.settled {
                chosen = Some(i);
            }
        }
        let more = self.beside.len().saturating_sub(SHOWN);
        if more > 0 {
            let at = slot(SHOWN, line).left_center();
            let text = format!("+{}", aurora_i18n::integer(more as i64));
            over.text(at, Align2::LEFT_CENTER, text, semibold(ui, 15.0), p.ink);
        }
        if let (Some(i), Some(middle)) = (chosen, self.middle) {
            let id = std::mem::replace(
                &mut self.beside[i],
                Placed {
                    id: middle.id,
                    since: now + 0.1,
                },
            )
            .id;
            self.gone = Some(Gone {
                picture: gifts.iter().find(|g| g.id == middle.id).and_then(|g| g.picture),
                at: now,
            });
            self.middle = Some(Placed { id, since: now + 0.18 });
            self.settled = now + SETTLE;
        }
    }

    /// Under the line: who gives, what, and the answers.
    #[allow(clippy::too_many_arguments)]
    fn words(
        &mut self,
        ui: &mut egui::Ui,
        over: &egui::Painter,
        p: &Palette,
        gifts: &[Gift],
        env: &Env<'_>,
        placed: Placed,
        gift: &Gift,
        line: Pos2,
        now: f64,
        still: bool,
        screen: Rect,
        out: &mut Vec<Action>,
    ) {
        let appear = |delay: f64| {
            if still {
                1.0
            } else {
                ease_out(progress(now, placed.since + delay, 0.5))
            }
        };
        let faded = |by: f32| {
            let mut painter = over.clone();
            painter.multiply_opacity(by);
            painter
        };
        // who gives: "2 GIFTS FROM (picture) NOVA"
        let same = 1 + self
            .beside
            .iter()
            .filter(|b| gifts.iter().any(|g| g.id == b.id && g.from == gift.from && g.named == gift.named))
            .count();
        let from = if same > 1 {
            aurora_i18n::tr!("ui-gift-moment-from-several", count = same, name = gift.giver.clone())
        } else {
            aurora_i18n::tr!("ui-gift-moment-from", name = gift.giver.clone())
        };
        let a = appear(0.35);
        let caps = spaced(ui, &from.to_uppercase(), 11.5, p.ink);
        let face = gift.named.then(|| env.pics.get(&gift.from)).flatten();
        if gift.named {
            self.wanted_pics.insert(gift.from);
        }
        let lead = if face.is_some() { 32.0 } else { 0.0 };
        let x = line.x - (caps.size().x + lead) * 0.5;
        let y = line.y + 27.0 + (1.0 - a) * 8.0;
        let painter = faded(a);
        if let Some(face) = face {
            let disc = Rect::from_center_size(pos2(x + 12.0, y), Vec2::splat(24.0));
            painter.add(
                egui::epaint::RectShape::filled(disc, 12.0, widgets::PICTURE_TINT)
                    .with_texture(face.id(), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))),
            );
            painter.circle_stroke(disc.center(), 12.5, egui::Stroke::new(1.0, p.ink.gamma_multiply(0.45)));
        }
        let name_rect = Rect::from_min_size(pos2(x + lead, y - caps.size().y * 0.5), caps.size());
        painter.galley(name_rect.min, caps, p.ink);
        if gift.named {
            let link = ui
                .interact(name_rect.expand(4.0), ui.scope_id().with("giver"), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(aurora_i18n::tr!("common-view-profile"));
            if link.clicked() {
                out.push(Action::Profile(gift.from));
            }
        }
        // what
        let a = appear(0.5);
        let title = title(ui, &gift.item, (screen.width() - 80.0).min(640.0), p.ink);
        let at = pos2(line.x - title.size().x * 0.5, line.y + 44.0 + (1.0 - a) * 10.0);
        let bottom = at.y + title.size().y;
        let tones = [self.tone(0, p), self.tone(1, p)];
        let sweep = if still { -1.0 } else { ((now / 5.2).fract() as f32) * 1.9 - 0.45 };
        faded(a).galley(at, shimmer(&title, p.ink, tones, sweep), p.ink);
        // the answers
        let a = appear(0.7);
        let row = bottom + 16.0 + (1.0 - a) * 10.0;
        let all = [
            ("check", aurora_i18n::tr!("ui-notifications-accept"), ActionKind::Primary),
            ("clock-filled", aurora_i18n::tr!("ui-friend-prompt-later"), ActionKind::Flat),
            ("x", aurora_i18n::tr!("ui-notifications-decline"), ActionKind::Flat),
        ];
        let widths = all.map(|(icon, label, _)| BUTTON.x.max(widgets::action_button_fit(ui, icon, label)));
        let mut left = line.x - (widths.iter().sum::<f32>() + 16.0) * 0.5;
        let mut pressed = None;
        for (i, (icon, label, kind)) in all.into_iter().enumerate() {
            let rect = Rect::from_min_size(pos2(left, row), vec2(widths[i], BUTTON.y));
            left += widths[i] + 8.0;
            let resp = button(ui, p, rect, icon, label, kind, a);
            self.rim(&faded(a), ui, rect, p, i == 0, tones, now, still);
            let resp = if i == 1 {
                resp.on_hover_text(aurora_i18n::tr!("ui-friend-prompt-later-hint"))
            } else {
                resp
            };
            if resp.clicked() && now >= self.settled {
                pressed = Some(i);
            }
        }
        let mut every = false;
        match self.press.take() {
            Some(Press::Accept) => pressed = Some(0),
            Some(Press::Later) => pressed = Some(1),
            Some(Press::Decline) => pressed = Some(2),
            Some(Press::All) => every = true,
            other => self.press = other,
        }
        if !self.beside.is_empty() {
            let count = self.beside.len() + 1;
            let label = aurora_i18n::tr!("ui-gift-moment-accept-all", count = count);
            let width = BUTTON.x.max(widgets::action_button_fit(ui, "checks", &label));
            let rect = Rect::from_min_size(pos2(line.x - width * 0.5, row + BUTTON.y + 12.0), vec2(width, 30.0));
            every |= button(ui, p, rect, "checks", &label, ActionKind::SoftAccent, a).clicked() && now >= self.settled;
        }
        let ctx = ui.ctx().clone();
        let bag = || {
            ctx.read_response(super::bars::tool_button_id("inventory"))
                .map_or(pos2(screen.center().x, screen.bottom() - 30.0), |r| r.rect.center())
        };
        let landed = if still { now } else { now + 1.0 };
        let keep = |item: &str, count: usize| Kept {
            item: item.to_owned(),
            count,
            object: gift.object,
            from: gift.named.then_some(gift.from),
            show: landed,
            until: landed + KEPT,
            thanked: false,
        };
        if every {
            out.push(Action::Answer(gift.id, Response::Accept));
            out.extend(self.beside.iter().map(|b| Action::Answer(b.id, Response::Accept)));
            self.kept = Some(keep(&gift.item, self.beside.len() + 1));
            self.beside.clear();
            self.leave_middle(now, Some(bag()), line);
        }
        match pressed {
            Some(0) => {
                out.push(Action::Answer(gift.id, Response::Accept));
                self.kept = Some(keep(&gift.item, 1));
                self.leave_middle(now, Some(bag()), line);
            }
            Some(1) => {
                self.later.insert(gift.id);
                let bell = env.bell.map_or(screen.right_top() + vec2(-30.0, 30.0), |r| r.center());
                self.leave_middle(now, Some(bell), line);
            }
            Some(_) => {
                out.push(Action::Answer(gift.id, Response::Decline));
                self.leave_middle(now, None, line);
            }
            None => {}
        }
    }

    /// One of the two colours of the light, for what is not in its shader.
    fn tone(&self, which: usize, p: &Palette) -> Color32 {
        let own = [p.teal, p.violet_light][which];
        let [r, g, b] = self.colours[which].map(|v| (v * 255.0).round() as u8);
        own.lerp_to_gamma(Color32::from_rgb(r, g, b), self.coloured)
    }

    /// Light on the border of a button: two highlights that turn to the
    /// pointer on the main one, the part nearest to it on all of them.
    #[allow(clippy::too_many_arguments)]
    fn rim(&self, painter: &egui::Painter, ui: &egui::Ui, rect: Rect, p: &Palette, main: bool, tones: [Color32; 2], now: f64, still: bool) {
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

    /// "In your inventory", once the gift got there.
    fn draw_kept(&mut self, ctx: &egui::Context, p: &Palette, env: &Env<'_>, out: &mut Vec<Action>) {
        let now = self.now;
        // not under a line still open: the next gift has the view
        if self.middle.is_some() {
            if let Some(kept) = &mut self.kept {
                kept.show = now + 0.2;
                kept.until = kept.show + KEPT;
            }
            return;
        }
        let Some(mut kept) = self.kept.take() else {
            return;
        };
        if now < kept.show {
            self.kept = Some(kept);
            return;
        }
        let shown = if env.motion {
            ease_out(progress(now, kept.show, 0.4)) * (1.0 - progress(now, kept.until - 0.4, 0.4))
        } else {
            1.0
        };
        let mut done = now >= kept.until;
        let area = egui::Area::new(egui::Id::unique("gift_moment_kept"))
            .fade_in(false)
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -76.0 + (1.0 - shown) * 10.0))
            .show(ctx, |ui| {
                ui.multiply_opacity(shown);
                widgets::overlay(ui, p, egui::Margin::symmetric(16, 12), |ui| {
                    ui.vertical_centered(|ui| {
                        ui.set_max_width(320.0);
                        let caps = spaced(ui, &aurora_i18n::tr!("ui-gift-moment-kept").to_uppercase(), 10.5, p.teal);
                        ui.label(caps);
                        let name = if kept.count > 1 {
                            aurora_i18n::tr!("ui-gift-moment-kept-more", name = kept.item.clone(), count = kept.count - 1)
                        } else {
                            kept.item.clone()
                        };
                        ui.add(egui::Label::new(egui::RichText::new(name).font(semibold(ui, 14.0)).color(p.ink)).truncate());
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let open = aurora_i18n::tr!("ui-gift-moment-open-inventory");
                            let thanks = aurora_i18n::tr!("ui-gift-moment-say-thanks");
                            let size = |ui: &egui::Ui, icon, label| vec2(widgets::action_button_fit(ui, icon, label), 30.0);
                            let (a, b) = (size(ui, "briefcase-filled", open), size(ui, "heart-filled", thanks));
                            let row = a.x + if kept.from.is_some() { b.x + 8.0 } else { 0.0 };
                            ui.add_space(((ui.available_width() - row) * 0.5).max(0.0));
                            if widgets::action_button(ui, p, "briefcase-filled", open, ActionKind::Flat, a).clicked() {
                                out.push(Action::Show(kept.object));
                                done = true;
                            }
                            if let Some(from) = kept.from {
                                let resp = widgets::action_button(ui, p, "heart-filled", thanks, ActionKind::Flat, b);
                                let pressed = self.press.take_if(|b| *b == Press::Thanks).is_some();
                                if (resp.clicked() || pressed) && !kept.thanked {
                                    kept.thanked = true;
                                    kept.until = now + 1.4;
                                    out.push(Action::Thank(from));
                                    // it goes back the way the gift came
                                    if let Some(to) = self.givers.get(&from).copied().filter(|_| env.motion) {
                                        let flight = Flight {
                                            from: resp.rect.center(),
                                            to,
                                            bend: vec2(0.0, -140.0),
                                            start: now,
                                            wait: 0.1,
                                            dur: 0.9,
                                        };
                                        self.glow = Some((from, flight.end() - 0.2));
                                        self.flight = Some(flight);
                                    }
                                }
                            }
                        });
                    });
                });
            });
        if area.response.contains_pointer() && !kept.thanked {
            // looked at: it stays
            kept.until = kept.until.max(now + 2.0);
        }
        if !done {
            self.kept = Some(kept);
        }
    }
}

/// A resident's offer of something already in our inventory: an object's
/// waits for its answer to deliver, and stays the bell's.
fn gives(data: &Data) -> bool {
    matches!(data, Data::Inventory { task: false, object, .. } if !object.is_nil())
}

/// What the moment shows of the offers `ids`, from the world.
pub fn gifts(world: &World, ids: &[u64]) -> Vec<Gift> {
    ids.iter()
        .filter_map(|id| {
            let n = world.notifications.list.iter().find(|n| n.id == *id)?;
            let Data::Inventory { from, object, .. } = n.data else {
                return None;
            };
            let offer = world.inventory_offers.list.iter().find(|o| o.notification == *id)?;
            let named = offer.named && world.notifications.names_resident(*id);
            let giver = if named {
                let shown = world.social.display_name_in(NameScope::Roster, &from);
                if shown == "…" {
                    world.social.avatar_names.want(&from);
                    world.person_name_in(NameScope::Roster, &from).unwrap_or(shown)
                } else {
                    shown
                }
            } else {
                world.rlva_anonymous(from).display_name.clone()
            };
            let inv = &world.inventory;
            let item = inv.items.get(&object);
            let made_by = item.filter(|it| !it.creator.is_nil()).and_then(|it| {
                let name = world.social.display_name_in(NameScope::Creator { owner: it.owner }, &it.creator);
                if name == "…" {
                    world.social.avatar_names.want(&it.creator);
                    return None;
                }
                Some(name)
            });
            let can = item.map(|it| {
                let mask = crate::world::inventory::actions::agent_mask(it, world.agent_id);
                [
                    (1 << 15, aurora_i18n::tr!("common-copy")),
                    (1 << 14, aurora_i18n::tr!("common-modify")),
                    (1 << 13, aurora_i18n::tr!("common-transfer")),
                ]
                .iter()
                .filter(|(bit, _)| mask & bit != 0)
                .map(|(_, word)| *word)
                .collect::<Vec<_>>()
                .join("  ·  ")
            });
            Some(Gift {
                id: *id,
                from,
                named,
                giver,
                item: crate::world::dialog_names::shown(&offer.item).to_string(),
                object,
                picture: super::inventory::given_picture(inv, object),
                made_by,
                can: can.filter(|c| !c.is_empty()),
            })
        })
        .collect()
}

/// The place of the `i`th gift that waits.
fn slot(i: usize, line: Pos2) -> Rect {
    let left = line.x + PIC * 0.5 + 24.0 + i as f32 * (SMALL + 10.0);
    Rect::from_min_size(pos2(left, line.y - GAP - SMALL), Vec2::splat(SMALL))
}

fn stage_rise(stage: &Stage, now: f64) -> f32 {
    ease_out(progress(now, stage.open + 0.18, RISE))
}

fn stage_fade(stage: &Stage, now: f64) -> f32 {
    stage.close.map_or(1.0, |close| 1.0 - ease_in_out(progress(now, close, LEAVE)))
}

fn button(ui: &mut egui::Ui, p: &Palette, rect: Rect, icon: &str, label: &str, kind: ActionKind, shown: f32) -> egui::Response {
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.multiply_opacity(shown);
        widgets::action_button(ui, p, icon, label, kind, rect.size())
    })
    .inner
}

fn semibold(ui: &egui::Ui, size: f32) -> FontId {
    FontId::new(size, super::fonts::semibold(ui.ctx()))
}

/// Small spaced capitals.
fn spaced(ui: &egui::Ui, text: &str, size: f32, color: Color32) -> Arc<egui::Galley> {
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
fn title(ui: &egui::Ui, text: &str, width: f32, color: Color32) -> Arc<egui::Galley> {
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
fn shimmer(galley: &Arc<egui::Galley>, ink: Color32, tones: [Color32; 2], sweep: f32) -> Arc<egui::Galley> {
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

/// A hair of light round `rect`, `color` giving it at each point.
fn edge(painter: &egui::Painter, rect: Rect, radius: f32, color: impl Fn(Pos2) -> Color32) {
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

fn progress(now: f64, start: f64, seconds: f64) -> f32 {
    ((now - start) / seconds).clamp(0.0, 1.0) as f32
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn ease_in_out(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (2.0 - 2.0 * t).powi(3) * 0.5
    }
}

fn linear(c: [f32; 3]) -> [f32; 3] {
    c.map(|v| v.max(0.0).powf(2.2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::notifications::Kind;

    const NOVA: Uuid = Uuid::from_u128(3);
    const LINE: Pos2 = pos2(800.0, 420.0);

    fn screen() -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 900.0))
    }

    fn offer(list: &mut Notifications, object: Uuid, task: bool) -> u64 {
        list.push(
            Kind::Inventory,
            "Nova gives you something",
            "",
            Data::Inventory {
                from: NOVA,
                tx: Uuid::from_u128(9),
                asset_type: 6,
                object,
                task,
                task_offer: None,
            },
        )
    }

    fn gift(id: u64) -> Gift {
        Gift {
            id,
            from: NOVA,
            named: true,
            giver: "Nova".into(),
            item: "Cardigan".into(),
            object: Uuid::from_u128(u128::from(id) + 100),
            picture: None,
            made_by: None,
            can: None,
        }
    }

    #[test]
    fn a_resident_s_offer_gets_no_toast_and_waits_while_the_view_is_kept_clear() {
        let mut list = Notifications::default();
        let id = offer(&mut list, Uuid::from_u128(5), false);
        let mut ui = GiftMomentUi::default();
        assert!(ui.next(&mut list, true, false).is_empty());
        assert!(list.list[0].quiet);
        assert_eq!(ui.next(&mut list, true, true), [id]);
    }

    #[test]
    fn an_object_s_offer_and_the_moment_turned_off_keep_the_toast() {
        let mut list = Notifications::default();
        offer(&mut list, Uuid::nil(), true);
        let mut ui = GiftMomentUi::default();
        assert!(ui.next(&mut list, true, true).is_empty());
        assert!(!list.list[0].quiet);
        offer(&mut list, Uuid::from_u128(5), false);
        assert!(ui.next(&mut list, false, true).is_empty());
        assert!(!list.list[1].quiet);
    }

    #[test]
    fn the_second_gift_joins_the_line_and_moves_nothing() {
        let mut ui = GiftMomentUi::default();
        ui.follow(10.0, &[gift(1)], LINE, screen(), true);
        let open = ui.stage.expect("a line").open;
        assert!(open > 10.0 + FLY - 0.01);
        let both = [gift(1), gift(2)];
        ui.follow(open + 2.0, &both, LINE, screen(), true);
        let coming = ui.coming.expect("the second on its way");
        assert_eq!((ui.middle.map(|m| m.id), coming.id, ui.beside.len()), (Some(1), 2, 0));
        ui.follow(coming.since + 0.01, &both, LINE, screen(), true);
        assert_eq!((ui.middle.map(|m| m.id), ui.beside.len()), (Some(1), 1));
    }

    #[test]
    fn a_gift_answered_elsewhere_leaves_its_place_to_the_next() {
        let mut ui = GiftMomentUi::default();
        for _ in 0..3 {
            ui.follow(10.0, &[gift(1), gift(2)], LINE, screen(), false);
            ui.follow(12.0, &[gift(1), gift(2)], LINE, screen(), false);
        }
        assert_eq!((ui.middle.map(|m| m.id), ui.beside.len()), (Some(1), 1));
        ui.follow(13.0, &[gift(2)], LINE, screen(), false);
        assert_eq!((ui.middle.map(|m| m.id), ui.beside.len()), (Some(2), 0));
        // nothing is answered right after what the buttons answer changed
        assert!(ui.settled > 13.0);
        ui.follow(14.0, &[], LINE, screen(), false);
        ui.follow(14.5, &[], LINE, screen(), false);
        assert!(ui.stage.is_none() && ui.middle.is_none());
    }

    #[test]
    fn a_giver_whose_name_is_hidden_is_never_pointed_at() {
        let mut ui = GiftMomentUi::default();
        ui.givers.insert(NOVA, pos2(300.0, 500.0));
        let hidden = Gift { named: false, ..gift(1) };
        assert!(ui.send_from(&hidden, LINE, 0.0, screen()).from.x > 1600.0);
        assert!(ui.glow.is_none());
        assert_eq!(ui.send_from(&gift(1), LINE, 0.0, screen()).from, pos2(300.0, 500.0));
    }

    #[test]
    fn a_giver_far_away_is_not_looked_for() {
        let mut ui = GiftMomentUi::default();
        ui.sought.insert(NOVA);
        ui.see(|_| Some((LINE, NEAR + 1.0)));
        assert!(ui.givers.is_empty());
        ui.see(|_| Some((LINE, NEAR - 1.0)));
        assert_eq!(ui.givers.len(), 1);
    }

    #[test]
    fn the_light_on_the_world_goes_with_the_line() {
        let mut ui = GiftMomentUi {
            now: 20.0,
            ..GiftMomentUi::default()
        };
        assert!(ui.world_lights().is_empty());
        ui.stage = Some(Stage { open: 10.0, close: None });
        assert!(ui.world_lights()[0].strength > 0.8);
        ui.stage = Some(Stage {
            open: 10.0,
            close: Some(19.0),
        });
        assert!(ui.world_lights().is_empty());
    }
}
