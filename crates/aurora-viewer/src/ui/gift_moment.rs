//! A gift in the middle of the view: a resident's inventory offer opens on
//! one line of light instead of a toast. An Aurora addition, on by default
//! (Preferences › Chat › Notifications); Firestorm and the Second Life viewer
//! have only the toast of UserGiveItem.
//!
//! The offer stays the notification centre's, as a friendship's is
//! (`friend_moment.rs`): answering here answers it there with the same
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
use super::moment::*;
use super::widgets::{self, ActionKind};
use crate::theme::Palette;
use crate::world::World;
use crate::world::names::NameScope;
use crate::world::notifications::{Data, Notifications, Response};
use aurora_render::ui_moment::{self, Moment};
use aurora_render::ui_pulse::Wave;
use egui::{Align2, Color32, Pos2, Rect, Vec2, pos2, vec2};
use glam::Vec3;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

mod tint;

/// Side of the picture in the middle, and of those that wait beside it.
const PIC: f32 = super::moment::PICTURE;
const SMALL: f32 = 42.0;
/// Radius of a picture's corners.
const CORNER: f32 = 4.0;
/// The gifts shown waiting beside the one in the middle; "+2" says the rest.
const SHOWN: usize = 4;

/// "In your inventory" stays this long.
const KEPT: f64 = 7.0;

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
    Profile(Uuid),
}

/// What the moment draws with.
pub struct Env<'a> {
    pub pics: &'a HashMap<Uuid, egui::TextureHandle>,
    pub images: &'a HashMap<Uuid, egui::TextureHandle>,
    /// Preferences › Interface › Reduce animations off.
    pub motion: bool,
    pub me: Uuid,
    /// The light takes the colours of the gift.
    pub colours: bool,
    /// The bell, where "Later" goes.
    pub bell: Option<Rect>,
}

/// A gift in its place on the line, since when.
#[derive(Clone, Copy, Debug)]
struct Placed {
    id: u64,
    since: f64,
}

/// A picture that leaves the middle.
#[derive(Clone, Debug)]
struct Gone {
    picture: Option<Uuid>,
    at: f64,
}

/// What was kept, for "Open inventory".
#[derive(Clone, Debug)]
struct Kept {
    item: String,
    count: usize,
    object: Uuid,
    show: f64,
    until: f64,
}

/// The buttons, for the demo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Accept,
    Later,
    Decline,
    All,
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
    unseen: Unseen,
    /// The colours each picture gives, as its pixels came.
    tints: HashMap<Uuid, Option<Colours>>,
    colours: Colours,
    coloured: f32,
    last: f64,
    /// Where the givers looked for stand on the screen.
    givers: HashMap<Uuid, Pos2>,
    sought: HashSet<Uuid>,
    /// Our own gifts to show: to whom, and whether they kept it. One
    /// spark at a time, once both of us were looked for.
    given: Vec<(Uuid, bool)>,
    /// How far under the line the answers end.
    deep: f32,
    /// The giver the spark leaves or comes back to, and when.
    glow: Option<(Uuid, f64)>,
    /// Who a gift of ours reaches, and when: its light winds around them
    /// (`aurora_render::gift_light`).
    reach: Option<(Uuid, f64)>,
    /// Which side of a resident the light on them came from: kept while it
    /// lasts, for it not to turn with the camera.
    sides: HashMap<Uuid, Vec3>,
    /// The pulse of each gift over the world: when it leaves, and the
    /// gift's picture, whose colours it takes.
    pulses: Vec<(f64, Option<Uuid>)>,
    /// The details show without the pointer (AURORA_DEMO_GIFT=look).
    pub look: bool,
    /// The light on the edge of the picture.
    glint: Glint,
    asking: Asking,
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

    /// The gifts waiting for an answer here, oldest first, of those the user
    /// wants here (`wanted`). Each gets no toast (it is `quiet`: listed under
    /// the bell only); while nothing may cover the view (`allowed` false)
    /// they wait, and show after.
    pub fn next(&mut self, list: &mut Notifications, wanted: &HashSet<u64>, allowed: bool) -> Vec<u64> {
        self.later.retain(|id| list.list.iter().any(|n| n.id == *id));
        let mut waiting = Vec::new();
        for n in list.list.iter_mut() {
            if gives(&n.data) && wanted.contains(&n.id) && !self.later.contains(&n.id) {
                n.quiet = true;
                waiting.push(n.id);
            }
        }
        if allowed { waiting } else { Vec::new() }
    }

    /// A gift of ours left for `with`, or came to them (`kept`): a spark
    /// goes from us to them, or back.
    pub fn given(&mut self, with: Uuid, kept: bool) {
        // (one light for several at once, and never a long row of them)
        if self.given.len() < 8 && !self.given.contains(&(with, kept)) {
            self.given.push((with, kept));
        }
    }

    /// The light of a gift around us, without one (`App::test_gift_light`).
    pub fn try_light(&mut self, now: f64) {
        self.pulses.push((now, None));
    }

    /// The next spark of our own gifts, once nothing else is on screen.
    fn give(&mut self, me: Uuid, now: f64, screen: Rect, looked: &HashSet<Uuid>) {
        if self.stage.is_some() || self.flight.is_some() || self.given.is_empty() || !looked.contains(&self.given[0].0) {
            return;
        }
        let (with, kept) = self.given.remove(0);
        let place = |id: &Uuid| self.givers.get(id).copied();
        // someone out of view is past the edge of the screen; we stand at
        // its foot when the camera does not see us
        let ours = place(&me).unwrap_or(pos2(screen.center().x, screen.bottom() - 90.0));
        let theirs = place(&with);
        let edge = pos2(screen.right() + 20.0, screen.top() + screen.height() * 0.4);
        let away = theirs.unwrap_or(edge);
        let (from, to) = if kept { (away, ours) } else { (ours, away) };
        let flight = Flight {
            from,
            to,
            bend: vec2(0.0, -screen.height() * 0.16),
            start: now,
            wait: GATHER * 0.6,
            dur: FLY,
        };
        // Aurora's own colours: the picture is not shown
        self.coloured = 0.0;
        // it lights who receives it, us or them
        let lit = if kept { Some(me) } else { theirs.map(|_| with) };
        self.glow = lit.map(|id| (id, flight.end() - 0.2));
        // (their answer does not put out the light still around them)
        if !kept {
            self.reach = theirs.map(|_| (with, flight.end() - 0.05));
        }
        self.flight = Some(flight);
    }

    /// Whether `id` was put off for later.
    pub fn put_off(&self, id: u64) -> bool {
        self.later.contains(&id)
    }

    pub fn press(&mut self, button: Press) {
        self.press = Some(button);
    }

    /// Whether it has the middle of the view.
    pub fn staged(&self) -> bool {
        self.stage.is_some()
    }

    /// Whether anything of it is on screen.
    pub fn active(&self) -> bool {
        self.stage.is_some()
            || self.flight.is_some()
            || self.kept.is_some()
            || !self.pulses.is_empty()
            || !self.given.is_empty()
            || glows(self.glow, self.now)
            || self.reached().is_some()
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

    /// Who a gift of ours is reaching, and the seconds since (negative: it is
    /// on its way).
    pub fn reached(&self) -> Option<(Uuid, f32)> {
        let (who, at) = self.reach?;
        let time = (self.now - at) as f32;
        (time < aurora_render::gift_light::LASTS).then_some((who, time))
    }

    /// Keep where the light on each resident came from (`toward`: the way to
    /// the camera from them), from its first frame to its last.
    pub fn hold_sides(&mut self, me: Uuid, toward: impl Fn(Uuid) -> Option<Vec3>) {
        let us = self.pulses.iter().any(|(at, _)| *at <= self.now).then_some(me);
        let them = self.reached().filter(|(_, time)| *time >= 0.0).map(|(who, _)| who);
        self.sides.retain(|who, _| us == Some(*who) || them == Some(*who));
        for who in us.into_iter().chain(them) {
            if !self.sides.contains_key(&who)
                && let Some(way) = toward(who)
            {
                self.sides.insert(who, way);
            }
        }
    }

    pub fn side(&self, who: &Uuid) -> Option<Vec3> {
        self.sides.get(who).copied()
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
            let t = ((self.now - at) / GLOW) as f32;
            if (0.0..1.0).contains(&t) {
                out.push(WorldLight {
                    around: Some(giver),
                    strength: super::moment::swell(t).powf(1.5) * 0.8,
                    colour,
                });
            }
        }
        out
    }

    /// `gift` sends its pulse over the world at `at`, as it lands on the line.
    fn pulse(&mut self, gift: &Gift, at: f64, motion: bool) {
        if motion {
            self.pulses.push((at, gift.picture));
        }
    }

    /// The pulses on their way, the latest first; `coloured`: in the colours
    /// of their gifts.
    pub fn waves(&self, coloured: bool) -> Vec<Wave> {
        self.pulses
            .iter()
            .rev()
            .filter(|(at, _)| *at <= self.now)
            .map(|(at, picture)| Wave {
                time: (self.now - at) as f32,
                colours: picture
                    .filter(|_| coloured)
                    .and_then(|id| self.tints.get(&id).copied().flatten())
                    .unwrap_or([[0.37, 0.92, 0.83], [0.58, 0.36, 0.98]]),
            })
            .collect()
    }

    /// Everything leaves the screen at once (mouselook, do not disturb,
    /// what RLVa hides).
    pub fn clear(&mut self) {
        self.pulses.clear();
        self.stage = None;
        self.middle = None;
        self.beside.clear();
        self.coming = None;
        self.gone = None;
        self.flight = None;
        self.glow = None;
        self.reach = None;
    }

    /// Follow what waits: open the line for a first gift, bring the others
    /// to it one at a time, let go of what was answered elsewhere.
    fn follow(&mut self, now: f64, gifts: &[Gift], line: Pos2, screen: Rect, motion: bool) {
        if let Some(stage) = self.stage
            && let Some(close) = stage.close
            && now >= close + if motion { LEAVE } else { 0.0 }
        {
            // (the next line opens in its turn: `Turns`)
            self.stage = None;
            self.gone = None;
            return;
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
            self.unseen = Unseen::default();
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
            // a spark of ours on its way lands first
            if self.flight.is_some() {
                return;
            }
            self.kept = None;
            let open = if motion {
                self.send_from(first, line, now, screen).end()
            } else {
                now
            };
            self.stage = Some(Stage { open, close: None });
            self.pulse(first, open, motion);
            self.stand_in_the_middle(first.id, open);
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
            self.pulse(gift, since, motion);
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

    /// `id` comes to the middle at `since`, with its own time to be seen.
    fn stand_in_the_middle(&mut self, id: u64, since: f64) {
        self.middle = Some(Placed { id, since });
        self.settled = armed(since);
        self.unseen = Unseen::default();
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
            self.stand_in_the_middle(next.id, now + 0.18);
        }
    }

    /// Draw the gifts of `gifts` (from `next`), over the world and without
    /// blocking it beside them.
    #[allow(clippy::too_many_arguments)]
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, icons: &Icons, gifts: &[Gift], allowed: bool, env: &Env<'_>) -> Vec<Action> {
        let now = ctx.input(|i| i.time);
        let dt = (now - self.last).clamp(0.0, 0.1) as f32;
        (self.last, self.now) = (now, now);
        self.pulses.retain(|(at, _)| now < at + f64::from(aurora_render::gift_light::LASTS));
        // a gift starts once its giver was looked for (`see`, a frame later):
        // the spark leaves them, not the edge of the screen
        let looked = std::mem::replace(&mut self.sought, gifts.iter().filter(|g| g.named).map(|g| g.from).collect());
        // (one already on the line stays there, whatever comes before it)
        let on_line = |id: u64| self.middle.iter().chain(&self.beside).chain(&self.coming).any(|g| g.id == id);
        let ready: Vec<Gift> = gifts
            .iter()
            .filter(|g| !g.named || looked.contains(&g.from) || on_line(g.id))
            .cloned()
            .collect();
        if ready.len() < gifts.len() {
            ctx.request_repaint();
        }
        if !allowed || !env.motion {
            // (what could not be shown is not shown late)
            self.given.clear();
        }
        if !self.given.is_empty() {
            self.sought.extend(self.given.iter().map(|(with, _)| *with).chain([env.me]));
            ctx.request_repaint();
        }
        if !allowed {
            self.clear();
            return Vec::new();
        }
        let screen = ctx.content_rect();
        let line = super::moment::line_of(screen, self.deep);
        self.follow(now, &ready, line, screen, env.motion);
        self.give(env.me, now, screen, &looked);
        let mut out = Vec::new();
        if !self.active() {
            return out;
        }
        if let Some(middle) = self.middle.filter(|_| now >= self.settled) {
            let kept = self.look || attended(ctx, line, self.asking.about(middle.id));
            if self.unseen.passes(kept, dt) {
                // nobody answers: the whole line goes to the bell
                self.later.extend(self.beside.drain(..).chain(self.coming.take()).map(|g| g.id));
                self.press = Some(Press::Later);
            }
        }
        self.colour(gifts, env, dt);
        if env.motion {
            let pic = Rect::from_center_size(line - vec2(0.0, GAP + PIC * 0.5), Vec2::splat(PIC));
            // (the demo's pointer goes round the picture)
            let round = self.look.then(|| pic.center() + Vec2::angled(now as f32 * 0.9) * 46.0);
            self.glint.follow(pic, round.or_else(|| live_pointer(ctx)), dt);
        }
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
        let unit = super::moment::unit(screen);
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
                    over.add(aurora_render::soften(soft, rise * fade));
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
                    // (an hour in from the start: what only shows once the
                    // viewer has run for a while shows at once)
                    time: if still { 40.0 } else { ((now + 3600.0) % 7200.0) as f32 },
                    flight,
                    travel,
                    spark,
                    split,
                    rise,
                    fade,
                    shade_reach: 135.0 / unit,
                    shade: 0.8,
                    colours: self.colours,
                    coloured: self.coloured,
                    picture: pic,
                    radius: CORNER,
                    edge: if has_picture { progress(up.into(), 0.8, 0.2) * fade } else { 0.0 },
                    look: [self.glint.angle, self.glint.near],
                };
                ui_moment::paint(&over, moment);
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
                self.details(ui, &over, p, gift, (look.hovered() || self.look) && up > 0.9, line, still);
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
        let rect = Rect::from_center_size(rect.center() + vec2(0.0, rect.height() * 0.08), rect.size() * 0.8);
        lit_icon(
            painter,
            p,
            icons,
            "gift-filled",
            rect,
            &self.glint,
            [self.tone(0, p), self.tone(1, p)],
        );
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
            aside(ui, &painter, p, side, title, text, pos2(line.x + side * away, line.y));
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
            self.stand_in_the_middle(id, now + 0.18);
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
        let face = gift.named.then(|| env.pics.get(&gift.from)).flatten();
        if gift.named {
            self.wanted_pics.insert(gift.from);
        }
        let name_rect = who(ui, &faded(a), p, face, &from, pos2(line.x, line.y + 27.0 + (1.0 - a) * 8.0));
        if gift.named {
            let link = ui
                .interact(name_rect.expand(4.0), ui.scope_id().with("giver"), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(aurora_i18n::tr!("common-view-profile"));
            if link.clicked() && now >= self.settled {
                out.push(Action::Profile(gift.from));
            }
        }
        // what
        let a = appear(0.5);
        let title = title(ui, &gift.item, (screen.width() - 80.0).min(super::moment::NAME), p.ink);
        let at = pos2(line.x - title.size().x * 0.5, line.y + 44.0 + (1.0 - a) * 10.0);
        let bottom = at.y + title.size().y;
        let tones = [self.tone(0, p), self.tone(1, p)];
        let sweep = if still { -1.0 } else { ((now / 5.2).fract() as f32) * 1.9 - 0.45 };
        faded(a).galley(at, shimmer(&title, p.ink, tones, sweep), p.ink);
        // the answers
        let a = appear(0.7);
        let row = bottom + 16.0 + (1.0 - a) * 10.0;
        self.deep = depth(line, bottom + 16.0) + if self.beside.is_empty() { 0.0 } else { 12.0 };
        let accept = ("check", aurora_i18n::tr!("ui-notifications-accept"));
        let (mut every, mut press) = (false, None);
        match self.press.take() {
            Some(Press::Accept) => press = Some(0),
            Some(Press::Later) => press = Some(1),
            // (once asked about, the first button declines)
            Some(Press::Decline) => press = Some(if self.asking.about(gift.id) { 0 } else { 2 }),
            Some(Press::All) => every = true,
            None => {}
        }
        let answers = Answers {
            id: gift.id,
            top: pos2(line.x, row),
            accept,
            question: Some(aurora_i18n::tr!("ui-gift-moment-decline")),
            later_hint: aurora_i18n::tr!("ui-moment-later-hint"),
            tones,
            shown: a,
            now,
            still,
        };
        let pressed = decide(ui, over, p, &answers, &mut self.asking, &mut self.settled, press);
        if !self.beside.is_empty() && !self.asking.about(gift.id) {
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
            show: landed,
            until: landed + KEPT,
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
        // it stands on the inventory's button, where the gift went, and
        // hangs from it on a bar at the top
        let name = if kept.count > 1 {
            aurora_i18n::tr!("ui-gift-moment-kept-more", name = kept.item.clone(), count = kept.count - 1)
        } else {
            kept.item.clone()
        };
        let note = Note {
            id: egui::Id::unique("gift_moment_kept"),
            place: by_inventory(ctx, shown),
            caps: (aurora_i18n::tr!("ui-gift-moment-kept"), p.teal),
            name,
            button: ("briefcase-filled", aurora_i18n::tr!("ui-gift-moment-open-inventory")),
            shown,
            // the line of light, drawn from its middle
            drawn: if env.motion {
                ease_out(progress(now, kept.show + 0.1, 0.7))
            } else {
                1.0
            },
        };
        let (clicked, looked) = note.show(ctx, p);
        if clicked {
            out.push(Action::Show(kept.object));
            done = true;
        }
        if looked {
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
                known_name(world, &from)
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
                Some(crate::world::dialog_names::shown(&name).into_owned())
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
        let wanted = HashSet::from([id]);
        assert!(ui.next(&mut list, &wanted, false).is_empty());
        assert!(list.list[0].quiet);
        assert_eq!(ui.next(&mut list, &wanted, true), [id]);
    }

    #[test]
    fn an_object_s_offer_and_the_moment_turned_off_keep_the_toast() {
        let mut list = Notifications::default();
        let task = offer(&mut list, Uuid::nil(), true);
        let mut ui = GiftMomentUi::default();
        assert!(ui.next(&mut list, &HashSet::from([task]), true).is_empty());
        assert!(!list.list[0].quiet);
        offer(&mut list, Uuid::from_u128(5), false);
        // (or a giver the moment is not for)
        assert!(ui.next(&mut list, &HashSet::new(), true).is_empty());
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

    /// What "You can" says is what `agent_mask` gives: the rights of the
    /// owner on what is ours, everyone's on anything else.
    #[test]
    fn you_can_says_the_rights_we_hold() {
        const ME: Uuid = Uuid::from_u128(1);
        let said = |own: u32, change: &dyn Fn(&mut aurora_net::inventory::InvItem)| {
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            world.agent_id = ME;
            let (mut item, offer) =
                crate::demo::gift::event("1", crate::demo::gift::FIRST_AT, ME, Uuid::from_u128(8), None).expect("the first gift");
            item.owner_mask = own;
            change(&mut item);
            world.inventory.add_items(vec![item]);
            world.apply(offer);
            let id = world
                .notifications
                .list
                .iter()
                .find(|n| gives(&n.data))
                .map(|n| n.id)
                .expect("its offer");
            gifts(&world, &[id]).remove(0).can
        };
        let (copy, modify, transfer) = (1 << 15, 1 << 14, 1 << 13);
        let full = copy | modify | transfer;
        let words = |masks: u32| {
            let named = [
                (copy, aurora_i18n::tr!("common-copy")),
                (modify, aurora_i18n::tr!("common-modify")),
                (transfer, aurora_i18n::tr!("common-transfer")),
            ];
            let held: Vec<_> = named.iter().filter(|(bit, _)| masks & bit != 0).map(|(_, word)| *word).collect();
            Some(held.join("  ·  "))
        };
        assert_eq!(said(full, &|_| {}), words(full));
        for lost in [copy, modify, transfer] {
            assert_eq!(said(full & !lost, &|_| {}), words(full & !lost));
        }
        assert_eq!(said(0, &|_| {}), None);
        // a group's, someone else's: ours says nothing of what they allow
        assert_eq!(said(full, &|it| it.group_owned = true), None);
        assert_eq!(
            said(full, &|it| (it.owner, it.everyone_mask) = (NOVA, copy | modify)),
            words(copy | modify)
        );
    }

    /// The next one does not step aside for the time the first was left.
    #[test]
    fn whoever_comes_to_the_middle_has_its_own_time() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut ui = GiftMomentUi::default();
        let (both, next) = ([gift(1), gift(2)], [gift(2)]);
        for n in 0..580 {
            frame(&ctx, &mut ui, f64::from(n) * 0.05, &both);
        }
        assert_eq!((ui.middle.map(|m| m.id), ui.later.len()), (Some(1), 0));
        // the first is answered from the bell
        for n in 580..1100 {
            frame(&ctx, &mut ui, f64::from(n) * 0.05, &next);
        }
        assert_eq!((ui.middle.map(|m| m.id), ui.later.len()), (Some(2), 0));
        for n in 1100..1300 {
            frame(&ctx, &mut ui, f64::from(n) * 0.05, &next);
        }
        assert_eq!(ui.later, HashSet::from([2]));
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
    fn our_gift_goes_to_them_and_its_answer_comes_back() {
        let me = Uuid::from_u128(1);
        let looked = HashSet::from([me, NOVA]);
        let mut ui = GiftMomentUi::default();
        ui.givers.extend([(me, pos2(800.0, 700.0)), (NOVA, pos2(300.0, 500.0))]);
        ui.given(NOVA, false);
        ui.given(NOVA, true);
        // not before both were looked for
        ui.give(me, 1.0, screen(), &HashSet::new());
        assert!(ui.flight.is_none() && ui.active());
        ui.give(me, 1.0, screen(), &looked);
        let out = ui.flight.expect("a spark");
        assert_eq!(
            (out.from, out.to, ui.glow.map(|g| g.0)),
            (pos2(800.0, 700.0), pos2(300.0, 500.0), Some(NOVA))
        );
        // one at a time, and a gift that comes meanwhile waits for it
        ui.give(me, 1.1, screen(), &looked);
        ui.follow(1.1, &[gift(1)], LINE, screen(), true);
        assert!(ui.given.len() == 1 && ui.stage.is_none());
        ui.flight = None;
        ui.give(me, 4.0, screen(), &looked);
        let back = ui.flight.expect("a spark");
        assert_eq!((back.from, back.to, ui.glow.map(|g| g.0)), (out.to, out.from, Some(me)));
    }

    /// The app draws it only while it is active: the light must be out by
    /// then, or it stays on the resident.
    #[test]
    fn the_light_of_our_gift_goes_out() {
        let me = Uuid::from_u128(1);
        let looked = HashSet::from([me, NOVA]);
        for kept in [false, true] {
            let mut ui = GiftMomentUi::default();
            ui.givers.extend([(me, pos2(800.0, 700.0)), (NOVA, pos2(300.0, 500.0))]);
            ui.given(NOVA, kept);
            let mut lit = false;
            for step in 0..200 {
                if !ui.active() {
                    break;
                }
                ui.now = 1.0 + f64::from(step) * 0.05;
                ui.follow(ui.now, &[], LINE, screen(), true);
                ui.give(me, ui.now, screen(), &looked);
                lit |= !ui.world_lights().is_empty();
            }
            assert!(lit && !ui.active());
            assert!(ui.world_lights().is_empty());
        }
    }

    /// Mouselook, photo mode, do not disturb: nothing of it stays around who
    /// our gift reaches either.
    #[test]
    fn the_light_around_who_our_gift_reaches_leaves_with_the_rest() {
        let me = Uuid::from_u128(1);
        let mut ui = GiftMomentUi::default();
        ui.givers.extend([(me, pos2(800.0, 700.0)), (NOVA, pos2(300.0, 500.0))]);
        ui.given(NOVA, false);
        ui.give(me, 1.0, screen(), &HashSet::from([me, NOVA]));
        ui.now = ui.flight.unwrap().end() + 1.0;
        assert!(ui.reached().is_some_and(|(who, time)| who == NOVA && time > 0.9));
        ui.clear();
        assert!(ui.reached().is_none() && !ui.active());
    }

    #[test]
    fn the_light_does_not_turn_with_the_camera() {
        let me = Uuid::from_u128(1);
        let mut ui = GiftMomentUi::default();
        ui.try_light(1.0);
        ui.now = 1.1;
        ui.hold_sides(me, |_| Some(Vec3::X));
        ui.now = 2.0;
        ui.hold_sides(me, |_| Some(Vec3::Y));
        assert_eq!(ui.side(&me), Some(Vec3::X));
        // the next one comes from where the camera is by then
        ui.pulses.clear();
        ui.hold_sides(me, |_| Some(Vec3::Y));
        assert_eq!(ui.side(&me), None);
        ui.try_light(3.0);
        ui.now = 3.0;
        ui.hold_sides(me, |_| Some(Vec3::Y));
        assert_eq!(ui.side(&me), Some(Vec3::Y));
    }

    #[test]
    fn sparks_never_make_a_long_row() {
        let mut ui = GiftMomentUi::default();
        for n in 0..100 {
            ui.given(Uuid::from_u128(n), true);
            ui.given(NOVA, true);
        }
        assert_eq!(ui.given.len(), 8);
        assert_eq!(ui.given.iter().filter(|g| **g == (NOVA, true)).count(), 1);
    }

    /// One frame of the moment.
    fn frame(ctx: &egui::Context, ui: &mut GiftMomentUi, time: f64, gifts: &[Gift]) {
        let theme = crate::theme::Theme::default();
        let (icons, none) = (Icons::default(), HashMap::new());
        let env = Env {
            pics: &none,
            images: &none,
            motion: true,
            me: Uuid::from_u128(1),
            colours: true,
            bell: None,
        };
        let input = egui::RawInput {
            screen_rect: Some(screen()),
            time: Some(time),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |root| {
            ui.show(root.ctx(), &theme.palette(), &icons, gifts, true, &env);
        });
        output.textures_delta.clear();
    }

    /// One that waited longer, and is only now for the middle of the view,
    /// joins the line: the one being read stays.
    #[test]
    fn an_older_gift_does_not_push_the_one_being_read() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut ui = GiftMomentUi::default();
        let open = [gift(2)];
        for n in 0..80 {
            frame(&ctx, &mut ui, f64::from(n) * 0.05, &open);
        }
        assert_eq!(ui.middle.map(|m| m.id), Some(2));
        let stranger = Gift {
            from: Uuid::from_u128(77),
            ..gift(1)
        };
        let both = [stranger, gift(2)];
        for n in 80..160 {
            frame(&ctx, &mut ui, f64::from(n) * 0.05, &both);
            assert_eq!(ui.middle.map(|m| m.id), Some(2));
            assert!(ui.stage.is_some_and(|s| s.close.is_none()));
        }
        assert_eq!(ui.beside.iter().map(|b| b.id).collect::<Vec<_>>(), [1]);
    }

    /// A line that closes ends there: what comes next opens in its turn,
    /// after an invitation that waits.
    #[test]
    fn a_line_that_closed_lets_the_others_go_first() {
        let mut ui = GiftMomentUi::default();
        ui.follow(10.0, &[gift(1)], LINE, screen(), false);
        ui.follow(12.0, &[], LINE, screen(), false);
        ui.follow(13.0, &[gift(2)], LINE, screen(), false);
        assert!(!ui.staged());
        ui.follow(13.1, &[gift(2)], LINE, screen(), false);
        assert_eq!(ui.middle.map(|m| m.id), Some(2));
    }

    #[test]
    fn our_gift_to_someone_away_leaves_the_screen_and_lights_no_one() {
        let me = Uuid::from_u128(1);
        let mut ui = GiftMomentUi::default();
        ui.given(NOVA, false);
        ui.give(me, 1.0, screen(), &HashSet::from([me, NOVA]));
        assert!(ui.flight.is_some_and(|f| f.to.x > 1600.0) && ui.glow.is_none());
    }

    #[test]
    fn each_gift_sends_its_own_pulse_as_it_lands() {
        let mut ui = GiftMomentUi::default();
        ui.follow(1.0, &[gift(1)], LINE, screen(), true);
        let open = ui.stage.unwrap().open;
        ui.now = open - 0.1;
        assert!(ui.waves(true).is_empty());
        ui.now = open + 0.5;
        assert!((ui.waves(true)[0].time - 0.5).abs() < 1e-3);
        // the second one, while the first is still on its way
        let both = [gift(1), gift(2)];
        ui.follow(open + 1.3, &both, LINE, screen(), true);
        ui.follow(open + 1.4, &both, LINE, screen(), true);
        ui.now = ui.coming.unwrap().since + 0.2;
        let times: Vec<f32> = ui.waves(true).iter().map(|w| w.time).collect();
        assert!(times.len() == 2 && (times[0] - 0.2).abs() < 1e-3 && times[1] > 1.0, "{times:?}");
        // Reduce animations
        let mut ui = GiftMomentUi::default();
        ui.follow(1.0, &[gift(1)], LINE, screen(), false);
        assert!(ui.pulses.is_empty());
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
