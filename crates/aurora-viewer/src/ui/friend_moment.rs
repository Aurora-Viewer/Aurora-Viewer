//! A friendship offer in the middle of the view (#465): it opens on the line
//! of light of the gifts and the teleport offers (`gift_moment.rs`,
//! `teleport_moment.rs`), with the round picture of who asks, and hearts
//! that rise from the line. An Aurora addition, on by default (Preferences ›
//! Chat › Notifications); Firestorm and the Second Life viewer have only the
//! toast of OfferFriendship (notifications.xml).
//!
//! The offer stays the notification centre's: answering here answers it
//! there with the same reply, "Later" leaves it under the bell, and one
//! answered from the bell leaves the line. Others who ask meanwhile stand
//! further down the line; each is answered by itself. Accepted, our own
//! picture joins theirs for a moment. All of it is drawn on this viewer
//! only: nothing is sent but the answer, and the lookup of their profile
//! that their picture needs.

use super::icons::Icons;
use super::moment::*;
use super::widgets;
use crate::theme::Palette;
use crate::world::World;
use crate::world::names::NameScope;
use crate::world::notifications::{Data, Notifications, Response};
use aurora_render::ui_moment::{self, Moment};
use aurora_render::ui_pulse::Wave;
use egui::{Align2, Color32, Pos2, Rect, Vec2, pos2, vec2};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const PIC: f32 = PICTURE;
const SMALL: f32 = 42.0;
/// The icon that stands for a picture.
const ICON: f32 = 80.0;
/// So many wait on the line, the others are counted.
const SHOWN: usize = 4;
/// A name still to come is waited for this long before the line opens.
const PATIENCE: f64 = 1.5;
/// "You're now friends with…" stays this long.
const BOND: f64 = 3.2;
/// The two pictures meet, then the badge pops between them.
const MEET: f64 = 0.75;
const BADGE_AT: f64 = 0.55;
/// Hearts rise for this long after someone's picture came.
const HEARTS: f64 = 4.2;
/// The light on the world, against a gift's.
const LIGHT: f32 = 0.8;
/// Rose and violet.
const TONES: [[f32; 3]; 2] = [[0.97, 0.63, 0.81], [0.66, 0.55, 0.98]];

/// Someone who asks, as the moment shows them.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    /// Its notification.
    pub id: u64,
    pub from: Uuid,
    pub name: String,
    /// Their name is known (the title may be written).
    pub known: bool,
    /// They may be pointed at in the world (`@shownames` does not hide them).
    pub pointed: bool,
    pub message: String,
    pub joined: Option<String>,
    pub near: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Action {
    Answer(u64, Response),
    Profile(Uuid),
}

/// What the moment draws with.
pub struct Env<'a> {
    pub pics: &'a HashMap<Uuid, egui::TextureHandle>,
    pub me: Uuid,
    /// Our own name, for our initials.
    pub own: &'a str,
    /// Preferences › Interface › Reduce animations off.
    pub motion: bool,
    /// The bell, where "Later" goes.
    pub bell: Option<Rect>,
}

/// The buttons, for the demo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Accept,
    Later,
    Decline,
}

#[derive(Clone, Copy, Debug)]
struct Placed {
    id: u64,
    since: f64,
}

/// Two who have just become friends.
#[derive(Clone, Debug)]
struct Bond {
    with: Request,
    since: f64,
}

/// What sinks behind the line.
#[derive(Clone, Copy, Debug)]
struct Gone {
    who: Uuid,
    /// With our own picture beside it.
    both: bool,
    at: f64,
}

#[derive(Default)]
pub struct FriendMomentUi {
    /// Offers that wait under the bell only.
    later: HashSet<u64>,
    /// When the first offer to show was first seen.
    first: Option<(u64, f64)>,
    stage: Option<Stage>,
    middle: Option<Placed>,
    /// The one in the middle, as it was last drawn.
    seen: Option<Request>,
    beside: Vec<Placed>,
    /// Its spark is on its way to the line.
    coming: Option<Placed>,
    bond: Option<Bond>,
    gone: Option<Gone>,
    flight: Option<Flight>,
    glow: Option<(Uuid, f64)>,
    pulses: Vec<f64>,
    /// How far under the line the answers end.
    deep: f32,
    settled: f64,
    unseen: Unseen,
    glint: Glint,
    asking: Asking,
    now: f64,
    /// Where those who ask stand on the screen.
    places: HashMap<Uuid, Pos2>,
    sought: HashSet<Uuid>,
    /// The details show without the pointer (AURORA_DEMO_FRIEND_PROMPT=look).
    pub look: bool,
    press: Option<Press>,
    pub wanted_pics: HashSet<Uuid>,
}

impl FriendMomentUi {
    /// The session ended: notifications are numbered from the start again.
    pub fn session_ended(&mut self) {
        *self = Self::default();
    }

    /// The offers to show, the oldest first. With the prompts on
    /// (`enabled`), each gets no toast (it is `quiet`: listed under the bell
    /// only); while nothing may cover the view (`allowed` false: mouselook,
    /// do not disturb, something else in the middle) they wait.
    pub fn next(&mut self, list: &mut Notifications, enabled: bool, allowed: bool) -> Vec<u64> {
        self.later.retain(|id| list.list.iter().any(|n| n.id == *id));
        let mut out = Vec::new();
        if enabled {
            for n in &mut list.list {
                if matches!(n.data, Data::Friend { .. }) && !self.later.contains(&n.id) {
                    n.quiet = true;
                    out.push(n.id);
                }
            }
        }
        if !allowed {
            out.clear();
        }
        out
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

    pub fn active(&self) -> bool {
        self.stage.is_some() || self.flight.is_some() || !self.pulses.is_empty() || glows(self.glow, self.now)
    }

    /// Where those who ask stand on the screen this frame.
    pub fn see(&mut self, find: impl Fn(Uuid) -> Option<(Pos2, f32)>) {
        self.places = self
            .sought
            .iter()
            .filter_map(|id| find(*id).filter(|(_, far)| *far <= NEAR).map(|(at, _)| (*id, at)))
            .collect();
    }

    pub fn world_lights(&self) -> Vec<super::gift_moment::WorldLight> {
        let colour = linear([0.92, 0.72, 0.95]);
        let mut out = Vec::new();
        if let Some(stage) = self.stage {
            let strength = stage_rise(&stage, self.now) * stage_fade(&stage, self.now) * LIGHT;
            if strength > 0.002 {
                out.push(super::gift_moment::WorldLight {
                    around: None,
                    strength,
                    colour,
                });
            }
        }
        if let Some((who, at)) = self.glow {
            let t = ((self.now - at) / GLOW) as f32;
            if (0.0..1.0).contains(&t) {
                out.push(super::gift_moment::WorldLight {
                    around: Some(who),
                    strength: super::moment::swell(t).powf(1.5) * 0.8,
                    colour,
                });
            }
        }
        out
    }

    /// The pulses on their way, the latest first.
    pub fn waves(&self) -> Vec<Wave> {
        let mut out: Vec<Wave> = self
            .pulses
            .iter()
            .filter(|at| **at <= self.now)
            .map(|at| Wave {
                time: (self.now - at) as f32,
                colours: TONES,
            })
            .collect();
        out.sort_by(|a, b| a.time.total_cmp(&b.time));
        out
    }

    /// Everything leaves the screen at once (mouselook, do not disturb,
    /// what RLVa hides).
    pub fn clear(&mut self) {
        self.stage = None;
        self.middle = None;
        self.beside.clear();
        self.coming = None;
        self.bond = None;
        self.gone = None;
        self.flight = None;
        self.glow = None;
        self.pulses.clear();
    }

    /// Follow who asks: open the line for the first, bring the others to it
    /// one at a time, let go of those answered elsewhere.
    fn follow(&mut self, requests: &[Request], line: Pos2, screen: Rect, motion: bool) {
        let now = self.now;
        if let Some(close) = self.stage.and_then(|s| s.close)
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
        let waits = |id: u64| requests.iter().any(|r| r.id == id);
        self.beside.retain(|b| waits(b.id));
        self.coming = self.coming.filter(|c| waits(c.id));
        if let Some(coming) = self.coming.take_if(|c| now >= c.since) {
            self.beside.push(coming);
            self.unseen = Unseen::default();
        }
        if let Some(bond) = self.bond.take_if(|b| now >= b.since + BOND) {
            self.part(&bond.with, line, screen, motion);
        }
        if self.middle.is_some_and(|m| !waits(m.id)) {
            // (answered from the bell)
            self.leave_middle();
        }
        let staged = |ui: &Self, r: &Request| {
            ui.middle.is_some_and(|m| m.id == r.id) || ui.beside.iter().any(|b| b.id == r.id) || ui.coming.is_some_and(|c| c.id == r.id)
        };
        let Some(stage) = self.stage else {
            // (a spark of ours on its way lands first)
            let Some(first) = requests.first().filter(|_| self.flight.is_none()) else {
                return;
            };
            let open = if motion { self.send_from(first, line, screen).end() } else { now };
            self.stage = Some(Stage { open, close: None });
            self.middle = Some(Placed { id: first.id, since: open });
            self.pulse(open, motion);
            self.settled = armed(open);
            self.unseen = Unseen::default();
            return;
        };
        let open = stage.close.is_none() && now >= stage.open + 1.2 && self.bond.is_none();
        if open
            && self.coming.is_none()
            && self.flight.is_none()
            && let Some(next) = requests.iter().find(|r| !staged(self, r))
        {
            let foot = slot(self.beside.len().min(SHOWN - 1), line).center_bottom() + vec2(0.0, GAP);
            let since = if motion { self.send_from(next, foot, screen).end() } else { now };
            self.pulse(since, motion);
            self.coming = Some(Placed { id: next.id, since });
        }
    }

    fn pulse(&mut self, at: f64, motion: bool) {
        if motion {
            self.pulses.push(at);
        }
    }

    /// The spark of `request`, from who asks when they are in view.
    fn send_from(&mut self, request: &Request, to: Pos2, screen: Rect) -> Flight {
        let at = self.places.get(&request.from).copied().filter(|_| request.pointed);
        let flight = Flight {
            from: at.unwrap_or(pos2(screen.right() + 20.0, screen.top() + screen.height() * 0.68)),
            to,
            bend: vec2(-screen.width() * 0.02, -screen.height() * 0.36),
            start: self.now,
            wait: if at.is_some() { GATHER } else { 0.0 },
            dur: FLY,
        };
        self.glow = at.map(|_| (request.from, self.now));
        self.flight = Some(flight);
        flight
    }

    /// The one in the middle is answered: it sinks behind the line, and the
    /// next one takes its place, or the line closes.
    fn leave_middle(&mut self) {
        if let Some(seen) = self.seen.take() {
            self.gone = Some(Gone {
                who: seen.from,
                both: false,
                at: self.now,
            });
        }
        self.next_in_line();
    }

    /// `id` comes to the middle at `since`, with its own time to be seen.
    fn stand_in_the_middle(&mut self, id: u64, since: f64) {
        self.middle = Some(Placed { id, since });
        self.settled = armed(since);
        self.unseen = Unseen::default();
    }

    fn next_in_line(&mut self) {
        let now = self.now;
        self.settled = now + SETTLE;
        if self.beside.is_empty() {
            self.middle = None;
            if let Some(stage) = &mut self.stage {
                stage.close = Some(now + if self.coming.is_some() { 0.0 } else { 0.12 });
            }
            // (one still on its way opens a line of its own)
            self.coming = None;
        } else {
            let next = self.beside.remove(0).id;
            self.stand_in_the_middle(next, now + 0.18);
        }
    }

    /// The new friends were shown: the next one who asks takes their place,
    /// or the line closes into a spark that goes to them.
    fn part(&mut self, with: &Request, line: Pos2, screen: Rect, motion: bool) {
        let now = self.now;
        self.gone = Some(Gone {
            who: with.from,
            both: true,
            at: now,
        });
        self.next_in_line();
        if self.middle.is_some() || !motion {
            return;
        }
        let at = self.places.get(&with.from).copied().filter(|_| with.pointed);
        let flight = Flight {
            from: line,
            to: at.unwrap_or(pos2(screen.right() + 20.0, screen.top() + screen.height() * 0.34)),
            bend: vec2(0.0, -screen.height() * 0.16),
            start: now + 0.22,
            wait: 0.0,
            dur: FLY,
        };
        self.glow = at.map(|_| (with.from, flight.end() - 0.2));
        self.flight = Some(flight);
    }

    /// Draw those who ask (from `next`), over the world and without blocking
    /// it beside them.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        icons: &Icons,
        requests: &[Request],
        allowed: bool,
        env: &Env<'_>,
    ) -> Vec<Action> {
        let now = ctx.input(|i| i.time);
        let dt = (now - self.now).clamp(0.0, 0.1) as f32;
        self.now = now;
        self.pulses.retain(|at| now < at + f64::from(aurora_render::ui_pulse::LASTS));
        // each is looked for before their spark leaves (`see`, a frame
        // later), and the first one's name is waited for a little
        let bonded = self.bond.as_ref().map(|b| b.with.from);
        let looked = std::mem::replace(&mut self.sought, requests.iter().map(|r| r.from).chain(bonded).collect());
        if self.first.map(|(id, _)| id) != requests.first().map(|r| r.id) {
            self.first = requests.first().map(|r| (r.id, now));
        }
        let waited = self.first.is_some_and(|(_, at)| now >= at + PATIENCE);
        let ready = requests
            .iter()
            .enumerate()
            .take_while(|(i, r)| looked.contains(&r.from) && (self.staged() || *i > 0 || r.known || waited))
            .count();
        if ready < requests.len() {
            ctx.request_repaint();
        }
        self.wanted_pics.extend(requests.iter().map(|r| r.from));
        if !allowed {
            self.clear();
            return Vec::new();
        }
        let screen = ctx.content_rect();
        let line = super::moment::line_of(screen, self.deep);
        self.follow(&requests[..ready], line, screen, env.motion);
        let mut out = Vec::new();
        if !self.active() {
            return out;
        }
        if let Some(middle) = self.middle.filter(|_| now >= self.settled) {
            let kept = self.look || attended(ctx, line, self.asking.about(middle.id));
            if self.unseen.passes(kept, dt) {
                // nobody answers: the whole line goes to the bell
                self.later.extend(self.beside.drain(..).chain(self.coming.take()).map(|r| r.id));
                self.press = Some(Press::Later);
            }
        }
        if env.motion {
            let pic = standing(line);
            // (the demo's pointer goes round the picture)
            let round = self.look.then(|| pic.center() + Vec2::angled(now as f32 * 0.9) * 46.0);
            self.glint.follow(pic, round.or_else(|| live_pointer(ctx)), dt);
        }
        if self.stage.is_some() || self.flight.is_some() {
            self.draw(ctx, p, icons, requests, env, screen, line, &mut out);
        }
        if env.motion {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        icons: &Icons,
        requests: &[Request],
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
        let fade = stage.map_or(1.0, |s| if still { 1.0 } else { stage_fade(&s, now) });
        let middle = self.middle.and_then(|m| {
            let mut request = requests.iter().find(|r| r.id == m.id)?.clone();
            // (a name being read stays: only one still to come changes it)
            if let Some(seen) = self.seen.as_ref().filter(|s| s.id == m.id && s.known) {
                request.name.clone_from(&seen.name);
                request.known = true;
            }
            Some((m, request))
        });
        self.seen = middle.as_ref().map(|(_, r)| r.clone());
        // how far the two pictures are from one another
        let meet = match &self.bond {
            Some(_) if still => 1.0,
            Some(bond) => ease_out(progress(now, bond.since, MEET)),
            None => 0.0,
        };
        let pic = standing(line).translate(vec2(-APART * meet, 0.0));
        let unit = super::moment::unit(screen);
        let half = HALF_LINE.min(screen.width() * 0.42);
        egui::Area::new(egui::Id::unique("friend_moment"))
            .fade_in(false)
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(line.x - 190.0, line.y - GAP - PIC))
            .constrain(false)
            .show(ctx, |ui| {
                let over = ui.painter().with_clip_rect(screen);
                if rise > 0.0 {
                    let soft = Rect::from_center_size(line + vec2(0.0, 18.0), vec2(half * 2.9, unit * 0.74));
                    over.add(aurora_render::soften(soft, rise * fade));
                }
                let up = match &middle {
                    Some(_) if still => 1.0,
                    Some((m, _)) => ease_out(progress(now, m.since + 0.12, 0.75)),
                    None => f32::from(u8::from(self.bond.is_some())),
                };
                let flying = self.flight.filter(|_| !still).and_then(|f| Some((f, f.at(now)?)));
                let (flight, travel, spark) = flying.map_or(([line; 3], 0.0, 0.0), |(f, (travel, spark))| {
                    ([f.from, f.to, f.from.lerp(f.to, 0.5) + f.bend], travel, spark)
                });
                let who = middle.as_ref().map(|(_, r)| r.from).or(self.bond.as_ref().map(|b| b.with.from));
                let has_picture = who.is_some_and(|who| env.pics.contains_key(&who));
                let moment = Moment {
                    centre: line,
                    pointer: ctx.pointer_latest_pos().filter(|_| !still).unwrap_or(line),
                    unit,
                    half_line: half / unit,
                    time: if still { 40.0 } else { ((now + 3600.0) % 7200.0) as f32 },
                    flight,
                    travel,
                    spark,
                    split: stage.map_or(0.0, |s| if still { 1.0 } else { progress(now, s.open, SPLIT) }),
                    rise,
                    fade,
                    shade_reach: 135.0 / unit,
                    shade: 0.8,
                    colours: TONES,
                    coloured: 1.0,
                    picture: pic,
                    radius: PIC * 0.5,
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
                        let at = standing(line).translate(vec2(0.0, down * (PIC + GAP)));
                        if gone.both {
                            self.face(&above, p, icons, env, gone.who, at.translate(vec2(-APART, 0.0)));
                            own_face(ui, &above, p, env, at.translate(vec2(APART, 0.0)));
                        } else {
                            self.face(&above, p, icons, env, gone.who, at);
                        }
                    }
                }
                if let Some(bond) = self.bond.clone() {
                    self.friends(ui, &over, &above, p, icons, env, &bond, meet, pic, line, screen, still);
                } else if let Some((placed, request)) = middle {
                    if !still {
                        rising(&above, icons, now - placed.since - 0.3, line, tones());
                    }
                    let at = pic.translate(vec2(0.0, (1.0 - up) * (PIC + GAP)));
                    self.face(&above, p, icons, env, request.from, at);
                    let look = ui
                        .interact(pic, ui.scope_id().with("picture"), egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(aurora_i18n::tr!("common-view-profile"));
                    if look.clicked() && now >= self.settled {
                        out.push(Action::Profile(request.from));
                    }
                    self.details(
                        ui,
                        &over,
                        p,
                        &request,
                        (look.contains_pointer() || self.look) && up > 0.9,
                        line,
                        still,
                    );
                    self.words(ui, &over, p, env, &request, placed.since, None, line, screen, still, out);
                }
                self.waiting(ui, &above, &over, p, icons, requests, env, line, still);
            });
    }

    /// The round picture of `who`, or the icon that stands for it.
    #[allow(clippy::too_many_arguments)]
    fn face(&self, painter: &egui::Painter, p: &Palette, icons: &Icons, env: &Env<'_>, who: Uuid, rect: Rect) {
        if let Some(face) = env.pics.get(&who) {
            disc(painter, face, rect);
        } else {
            let size = Vec2::splat(rect.height() * ICON / PIC);
            let icon = Rect::from_center_size(rect.center_bottom() - vec2(0.0, size.y * 0.5), size);
            if rect.height() < PIC {
                // (too small for the light on its edge)
                painter.circle_filled(rect.center(), rect.height() * 0.5, p.raised);
                if let Some(user) = icons.get("user-filled") {
                    let at = Rect::from_center_size(rect.center(), size * 0.62);
                    painter.image(user.id(), at, whole(), p.ink);
                }
            } else {
                lit_icon(painter, p, icons, "user-filled", icon, &self.glint, tones());
            }
        }
    }

    /// When they joined and how far they are, on either side of the picture
    /// while the pointer looks at it.
    #[allow(clippy::too_many_arguments)]
    fn details(&self, ui: &egui::Ui, over: &egui::Painter, p: &Palette, request: &Request, looked: bool, line: Pos2, still: bool) {
        let shown = ui
            .ctx()
            .animate_bool_with_time(ui.scope_id().with(("details", request.id)), looked, if still { 0.0 } else { 0.22 });
        if shown <= 0.0 {
            return;
        }
        let mut painter = over.clone();
        painter.multiply_opacity(shown);
        let away = PIC * 0.5 + 26.0 + (1.0 - shown) * 8.0;
        for (side, title, text) in [
            (-1.0, aurora_i18n::tr!("ui-friend-moment-joined"), &request.joined),
            (1.0, aurora_i18n::tr!("ui-friend-moment-now"), &request.near),
        ] {
            // (those who wait stand on the right)
            if let Some(text) = text.as_ref().filter(|_| side < 0.0 || self.beside.is_empty()) {
                aside(ui, &painter, p, side, title, text, pos2(line.x + side * away, line.y));
            }
        }
    }

    /// The others who ask, further down the line: a click brings one to the
    /// middle.
    #[allow(clippy::too_many_arguments)]
    fn waiting(
        &mut self,
        ui: &mut egui::Ui,
        above: &egui::Painter,
        over: &egui::Painter,
        p: &Palette,
        icons: &Icons,
        requests: &[Request],
        env: &Env<'_>,
        line: Pos2,
        still: bool,
    ) {
        let now = self.now;
        let mut chosen = None;
        // (our own picture needs the room while two become friends)
        let aside = match (&self.bond, &self.gone) {
            _ if still => f32::from(u8::from(self.bond.is_some())),
            (Some(bond), _) => ease_out(progress(now, bond.since, MEET)),
            (None, Some(gone)) if gone.both => 1.0 - ease_out(progress(now, gone.at, 0.4)),
            _ => 0.0,
        } * APART;
        for (i, placed) in self.beside.iter().enumerate().take(SHOWN) {
            let Some(request) = requests.iter().find(|r| r.id == placed.id) else {
                continue;
            };
            let up = if still { 1.0 } else { ease_out(progress(now, placed.since, 0.5)) };
            let rect = slot(i, line).translate(vec2(aside, 0.0));
            let resp = ui
                .interact(rect, ui.scope_id().with(("waits", request.id)), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let hot = ui
                .ctx()
                .animate_bool_with_time(resp.id.with("hot"), resp.hovered(), if still { 0.0 } else { 0.14 });
            let mut painter = above.clone();
            painter.multiply_opacity(0.72 + 0.28 * hot);
            let at = rect.translate(vec2(0.0, (1.0 - up) * (SMALL + GAP) - hot * 4.0));
            self.face(&painter, p, icons, env, request.from, at);
            if resp.hovered() {
                let name = ui.painter().layout_no_wrap(request.name.clone(), semibold(ui, 12.5), p.ink);
                over.galley(pos2(rect.center().x - name.size().x * 0.5, rect.top() - 28.0), name, p.ink);
            }
            if resp.clicked() && now >= self.settled {
                chosen = Some(i);
            }
        }
        let more = self.beside.len().saturating_sub(SHOWN);
        if more > 0 {
            let at = slot(SHOWN, line).left_center() + vec2(aside, 0.0);
            let text = format!("+{}", aurora_i18n::integer(more as i64));
            over.text(at, Align2::LEFT_CENTER, text, semibold(ui, 15.0), p.ink);
        }
        if let (Some(i), Some(middle)) = (chosen, self.middle) {
            let placed = Placed {
                id: middle.id,
                since: now + 0.1,
            };
            let id = std::mem::replace(&mut self.beside[i], placed).id;
            self.gone = self.seen.take().map(|seen| Gone {
                who: seen.from,
                both: false,
                at: now,
            });
            self.stand_in_the_middle(id, now + 0.18);
        }
    }

    /// Under the line: what they ask, who, what they say, what it means and
    /// the answers. `bonded`: how long ago it was accepted.
    #[allow(clippy::too_many_arguments)]
    fn words(
        &mut self,
        ui: &mut egui::Ui,
        over: &egui::Painter,
        p: &Palette,
        env: &Env<'_>,
        request: &Request,
        since: f64,
        bonded: Option<f64>,
        line: Pos2,
        screen: Rect,
        still: bool,
        out: &mut Vec<Action>,
    ) {
        let now = self.now;
        // (what was asked leaves as the two become friends; the name stays)
        let left = bonded.map_or(1.0, |since| if still { 0.0 } else { 1.0 - progress(now, since, 0.2) });
        let appear = |delay: f64| {
            if still || bonded.is_some() {
                1.0
            } else {
                ease_out(progress(now, since + delay, 0.5))
            }
        };
        let faded = |by: f32| {
            let mut painter = over.clone();
            painter.multiply_opacity(by);
            painter
        };
        let a = appear(0.35);
        let caps = pos2(line.x, line.y + 27.0 + (1.0 - a) * 8.0);
        if left > 0.0 {
            who(ui, &faded(a * left), p, None, aurora_i18n::tr!("ui-friend-moment-wants"), caps);
        }
        if let Some(since) = bonded {
            let a = if still { 1.0 } else { ease_out(progress(now, since + 0.2, 0.45)) };
            who(ui, &faded(a), p, None, aurora_i18n::tr!("ui-friend-moment-friends"), caps);
        }
        let a = appear(0.5);
        let title = title(ui, &request.name, (screen.width() - 80.0).min(NAME), p.ink);
        let at = pos2(line.x - title.size().x * 0.5, line.y + 44.0 + (1.0 - a) * 10.0);
        let sweep = if still { -1.0 } else { ((now / 5.2).fract() as f32) * 1.9 - 0.45 };
        let mut y = at.y + title.size().y;
        faded(a).galley(at, shimmer(&title, p.ink, tones(), sweep), p.ink);
        if left <= 0.0 {
            return;
        }
        let wide = (screen.width() - 80.0).min(480.0);
        if !request.message.is_empty() {
            let a = appear(0.6);
            let text = format!("“{}”", request.message);
            let top = pos2(line.x, y + 6.0 + (1.0 - a) * 10.0);
            let (bottom, cut) = said(ui, &faded(a * left), p, text, 14.0, 1.0, top, wide);
            if cut {
                let words = Rect::from_min_max(pos2(line.x - wide * 0.5, top.y), pos2(line.x + wide * 0.5, bottom));
                ui.interact(words, ui.scope_id().with("message"), egui::Sense::hover())
                    .on_hover_text(&request.message);
            }
            y = bottom;
        }
        let a = appear(0.68);
        let note = aurora_i18n::tr!("ui-friend-moment-note").to_owned();
        (y, _) = said(
            ui,
            &faded(a * left),
            p,
            note,
            12.5,
            0.78,
            pos2(line.x, y + 7.0 + (1.0 - a) * 10.0),
            wide,
        );
        let a = appear(0.75);
        self.deep = depth(line, y + 16.0);
        let press = self.press.take().filter(|_| bonded.is_none()).map(|press| match press {
            // (once asked about, the first button declines)
            Press::Decline if !self.asking.about(request.id) => 2,
            Press::Accept | Press::Decline => 0,
            Press::Later => 1,
        });
        let answers = Answers {
            id: request.id,
            top: pos2(line.x, y + 16.0 + (1.0 - a) * 10.0),
            accept: ("user-check", aurora_i18n::tr!("ui-notifications-accept")),
            question: Some(aurora_i18n::tr!("ui-friend-moment-decline")),
            later_hint: aurora_i18n::tr!("ui-moment-later-hint-kept"),
            tones: tones(),
            shown: a * left,
            now,
            still,
        };
        let pressed = decide(ui, over, p, &answers, &mut self.asking, &mut self.settled, press);
        let Some(pressed) = pressed.filter(|_| bonded.is_none()) else {
            return;
        };
        match pressed {
            0 => {
                out.push(Action::Answer(request.id, Response::Accept));
                self.middle = None;
                self.settled = now + BOND + SETTLE;
                self.glow =
                    (!still && request.pointed && self.places.contains_key(&request.from)).then_some((request.from, now + BADGE_AT));
                self.bond = Some(Bond {
                    with: request.clone(),
                    since: now,
                });
            }
            1 => {
                self.later.insert(request.id);
                self.leave_middle();
                self.flight = Some(Flight {
                    from: line,
                    to: env.bell.map_or(screen.right_top() + vec2(-30.0, 30.0), |r| r.center()),
                    bend: vec2(0.0, -90.0),
                    start: now + 0.22,
                    wait: 0.0,
                    dur: 0.8,
                });
            }
            _ => {
                out.push(Action::Answer(request.id, Response::Decline));
                self.leave_middle();
            }
        }
    }

    /// The two new friends: our picture joins theirs, the badge between them.
    #[allow(clippy::too_many_arguments)]
    fn friends(
        &mut self,
        ui: &mut egui::Ui,
        over: &egui::Painter,
        above: &egui::Painter,
        p: &Palette,
        icons: &Icons,
        env: &Env<'_>,
        bond: &Bond,
        meet: f32,
        pic: Rect,
        line: Pos2,
        screen: Rect,
        still: bool,
    ) {
        let age = self.now - bond.since;
        let pop = if still {
            1.0
        } else {
            ease_out_back(progress(self.now, bond.since + BADGE_AT, 0.4))
        };
        if !still {
            burst(above, icons, age - BADGE_AT, pos2(line.x, pic.center().y), tones());
            let lit = super::moment::swell(progress(self.now, bond.since + BADGE_AT, 0.9));
            hair(over, line, HALF_LINE.min(screen.width() * 0.42), p.ink.gamma_multiply(lit));
        }
        self.face(above, p, icons, env, bond.with.from, pic);
        let mut painter = above.clone();
        painter.multiply_opacity(meet);
        // (ours comes in from the right)
        let own = standing(line).translate(vec2(APART + (1.0 - meet) * 110.0, 0.0));
        painter.circle_stroke(own.center(), PIC * 0.5 + 1.0, egui::Stroke::new(2.0, p.navy.gamma_multiply(0.7)));
        own_face(ui, &painter, p, env, own);
        if pop > 0.0 {
            let badge = pos2(line.x, line.y - GAP - 9.0);
            above.circle_filled(badge, 17.0 * pop, p.navy);
            above.circle_filled(badge, 15.0 * pop, p.violet);
            if let Some(hands) = icons.get("heart-handshake") {
                let at = Rect::from_center_size(badge, Vec2::splat(18.0 * pop));
                above.image(hands.id(), at, whole(), p.on_accent);
            }
        }
        self.words(
            ui,
            over,
            p,
            env,
            &bond.with,
            bond.since,
            Some(bond.since),
            line,
            screen,
            still,
            &mut Vec::new(),
        );
    }
}

/// How far each of two pictures is from the middle.
const APART: f32 = PIC * 0.42;

/// Where the picture stands on the line.
fn standing(line: Pos2) -> Rect {
    Rect::from_center_size(line - vec2(0.0, GAP + PIC * 0.5), Vec2::splat(PIC))
}

/// The place of the `i`th who waits.
fn slot(i: usize, line: Pos2) -> Rect {
    let left = line.x + PIC * 0.5 + 24.0 + i as f32 * (SMALL + 10.0);
    Rect::from_min_size(pos2(left, line.y - GAP - SMALL), Vec2::splat(SMALL))
}

/// The two colours, for what is not in the light's shader.
fn tones() -> [Color32; 2] {
    TONES.map(|tone| {
        let [r, g, b] = tone.map(|v| (v * 255.0).round() as u8);
        Color32::from_rgb(r, g, b)
    })
}

fn whole() -> Rect {
    Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))
}

fn disc(painter: &egui::Painter, face: &egui::TextureHandle, rect: Rect) {
    painter.add(egui::epaint::RectShape::filled(rect, rect.height() * 0.5, widgets::PICTURE_TINT).with_texture(face.id(), whole()));
}

/// Our own picture, or our initials.
fn own_face(ui: &egui::Ui, painter: &egui::Painter, p: &Palette, env: &Env<'_>, rect: Rect) {
    if let Some(face) = env.pics.get(&env.me) {
        disc(painter, face, rect);
        return;
    }
    painter.circle_filled(rect.center(), rect.height() * 0.5, p.raised);
    let text = widgets::initials(env.own);
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        semibold(ui, rect.height() * 0.34),
        p.violet_pale,
    );
}

/// Overshoots a little before settling: the badge pops in.
fn ease_out_back(t: f32) -> f32 {
    const C: f32 = 1.70158;
    1.0 + (C + 1.0) * (t - 1.0).powi(3) + C * (t - 1.0).powi(2)
}

/// A number from 0 to 1 of its own for the `i`th heart, one per `salt`.
fn chance(i: usize, salt: f32) -> f32 {
    ((i as f32 * 12.9898 + salt * 78.233).sin().abs() * 437.585).fract()
}

/// Hearts that rise from the line behind the picture, `age` seconds after it
/// came: each sways a little and is gone before it is far.
fn rising(painter: &egui::Painter, icons: &Icons, age: f64, line: Pos2, tones: [Color32; 2]) {
    let Some(heart) = icons.get("heart-filled") else {
        return;
    };
    const COUNT: usize = 9;
    const LIFE: f64 = 2.0;
    for i in 0..COUNT {
        let start = (HEARTS - LIFE) * i as f64 / (COUNT - 1) as f64;
        let t = ((age - start) / LIFE) as f32;
        if !(0.0..1.0).contains(&t) {
            continue;
        }
        // (on both sides in turn, clear of the picture)
        let side = if i % 2 == 0 { -1.0 } else { 1.0 };
        let sway = (t * 5.0 + chance(i, 0.3) * 6.0).sin() * 7.0;
        let at = line
            + vec2(
                side * (30.0 + 74.0 * chance(i, 0.1)) + sway,
                -8.0 - t * (110.0 + 60.0 * chance(i, 0.7)),
            );
        let size = 11.0 + 7.0 * chance(i, 0.5);
        let alpha = super::moment::swell(t).powf(0.8) * 0.85;
        painter.image(
            heart.id(),
            Rect::from_center_size(at, Vec2::splat(size)),
            whole(),
            tones[usize::from(chance(i, 0.9) > 0.5)].gamma_multiply(alpha),
        );
    }
}

/// Hearts that fan out from between the two new friends.
fn burst(painter: &egui::Painter, icons: &Icons, age: f64, from: Pos2, tones: [Color32; 2]) {
    let Some(heart) = icons.get("heart-filled") else {
        return;
    };
    const COUNT: usize = 20;
    for i in 0..COUNT {
        let t = (age / (1.3 + 0.7 * f64::from(chance(i, 0.2)))) as f32;
        if !(0.0..1.0).contains(&t) {
            continue;
        }
        let side = if i % 2 == 0 { -1.0 } else { 1.0 };
        let out = 1.0 - (1.0 - t).powi(3);
        let far = vec2(side * (95.0 + 125.0 * chance(i, 0.4)), 55.0 - 170.0 * chance(i, 0.8)) * out;
        let at = from + far - vec2(0.0, 26.0 * t);
        let size = (12.0 + 12.0 * chance(i, 0.6)) * (0.5 + 0.5 * out);
        let alpha = (1.0 - t * t) * (t * 9.0).min(1.0);
        painter.image(
            heart.id(),
            Rect::from_center_size(at, Vec2::splat(size)),
            whole(),
            tones[usize::from(chance(i, 0.9) > 0.5)].gamma_multiply(alpha),
        );
    }
}

/// The offers `ids` (from `next`), as the moment shows them, asking for the
/// names and the profiles still to come. An offer of friendship names who
/// makes it whatever `@shownames` (process_improved_im tests nothing for
/// IM_FRIENDSHIP_OFFERED, llimprocessing.cpp); when they joined and where
/// they stand stay hidden under it.
pub fn requests(world: &mut World, ids: &[u64]) -> Vec<Request> {
    let mut out = Vec::new();
    for id in ids {
        let Some(n) = world.notifications.list.iter().find(|n| n.id == *id) else {
            continue;
        };
        let Data::Friend { from, .. } = n.data else {
            continue;
        };
        let message = n.body.split_whitespace().collect::<Vec<_>>().join(" ");
        let message = crate::world::dialog_names::shown(&message).into_owned();
        let name = known_name(world, &from);
        let pointed = world.rlva_shows_name(NameScope::World, from);
        world.want_profile(from);
        let born = world.profiles.get(&from).filter(|p| p.hide_age != Some(true)).and_then(|p| p.born);
        out.push(Request {
            id: *id,
            from,
            known: name != "…",
            name,
            pointed,
            message,
            joined: born.filter(|_| pointed).map(joined),
            near: pointed.then(|| near(world, &from)),
        });
    }
    out
}

/// "Mar 2014".
fn joined(born: f64) -> String {
    let (year, month, _) = crate::world::profiles::split(born);
    let month = super::land::months()[(month as usize).clamp(1, 12) - 1];
    aurora_i18n::tr!("ui-friend-moment-joined-date", month = month, year = year.to_string()).to_string()
}

pub(crate) fn near(world: &World, who: &Uuid) -> String {
    let at = |id: &Uuid| super::context::avatar_position(world, id);
    match at(who).zip(at(&world.agent_id)) {
        Some((them, us)) => {
            let metres = them.distance(us).round().max(1.0) as i64;
            aurora_i18n::tr!("ui-friend-moment-away", distance = metres).to_string()
        }
        None => aurora_i18n::tr!("ui-friend-moment-elsewhere").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::notifications::Kind;

    const NOVA: Uuid = Uuid::from_u128(3);
    const TESS: Uuid = Uuid::from_u128(4);

    fn offer(list: &mut Notifications, from: Uuid) -> u64 {
        list.push(
            Kind::Friendship,
            "Nova offers you friendship",
            "Hi!",
            Data::Friend {
                from,
                tx: Uuid::from_u128(9),
                offline: false,
            },
        );
        list.list.last().map(|n| n.id).expect("just pushed")
    }

    fn request(id: u64, from: Uuid) -> Request {
        Request {
            id,
            from,
            name: "Nova".into(),
            known: true,
            pointed: true,
            message: "Hi!".into(),
            joined: None,
            near: None,
        }
    }

    /// The view, a clock and the moment.
    struct Stage {
        ctx: egui::Context,
        ui: FriendMomentUi,
        time: f64,
        motion: bool,
        pointer: Option<Pos2>,
        /// The pointer is left where it is.
        rests: bool,
        view: Vec2,
    }

    impl Stage {
        fn new(motion: bool) -> Self {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            Self {
                ctx,
                ui: FriendMomentUi::default(),
                time: 0.0,
                motion,
                pointer: None,
                rests: false,
                view: vec2(1280.0, 800.0),
            }
        }

        /// So many seconds with those who ask.
        fn run(&mut self, seconds: f64, requests: &[Request], allowed: bool) -> Vec<Action> {
            let theme = crate::theme::Theme::default();
            let (icons, pics) = (Icons::default(), HashMap::new());
            let env = Env {
                pics: &pics,
                me: Uuid::from_u128(1),
                own: "Aurora Demo",
                motion: self.motion,
                bell: None,
            };
            let mut out = Vec::new();
            for step in 0..(seconds / 0.05).ceil() as usize {
                self.time += 0.05;
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.view)),
                    time: Some(self.time),
                    // (a pointer at rest sends nothing)
                    events: self
                        .pointer
                        .filter(|_| !self.rests)
                        .map(|at| egui::Event::PointerMoved(at + vec2((step % 2) as f32 * 3.0, 0.0)))
                        .into_iter()
                        .collect(),
                    ..Default::default()
                };
                let mut output = self.ctx.run_ui(input, |ui| {
                    out.extend(self.ui.show(ui.ctx(), &theme.palette(), &icons, requests, allowed, &env));
                });
                output.textures_delta.clear();
            }
            out
        }
    }

    /// Offers show without a toast, the oldest first; with the prompts off
    /// they keep their toasts, and while the view must stay clear they wait.
    #[test]
    fn offers_wait_without_toasts_only_when_enabled() {
        let mut list = Notifications::default();
        let mut ui = FriendMomentUi::default();
        let first = offer(&mut list, NOVA);
        let second = offer(&mut list, TESS);
        assert!(ui.next(&mut list, false, true).is_empty());
        assert!(list.list.iter().all(|n| !n.quiet));
        assert!(ui.next(&mut list, true, false).is_empty());
        assert!(list.list.iter().all(|n| n.quiet));
        assert_eq!(ui.next(&mut list, true, true), vec![first, second]);
        ui.later.insert(first);
        assert_eq!(ui.next(&mut list, true, true), vec![second]);
        // (still under the bell)
        assert_eq!(list.list.len(), 2);
    }

    /// The first who asks has the middle, the others come to the line one at
    /// a time, and nothing moves for the one being read.
    #[test]
    fn others_join_the_line() {
        for motion in [true, false] {
            let mut stage = Stage::new(motion);
            let two = [request(1, NOVA), request(2, TESS)];
            stage.run(4.0, &two[..1], true);
            assert_eq!(stage.ui.middle.map(|m| m.id), Some(1));
            stage.run(4.0, &two, true);
            assert_eq!(stage.ui.middle.map(|m| m.id), Some(1));
            assert_eq!(stage.ui.beside.iter().map(|b| b.id).collect::<Vec<_>>(), [2]);
            // the first is answered from the bell: the second takes its place
            stage.run(0.2, &two[1..], true);
            assert_eq!(stage.ui.middle.map(|m| m.id), Some(2));
            // nobody left: the line closes
            stage.run(2.0, &[], true);
            assert!(!stage.ui.staged());
        }
    }

    /// Accept answers once, shows the two together, then lets go.
    #[test]
    fn accepted_shows_both_then_closes() {
        for motion in [true, false] {
            let mut stage = Stage::new(motion);
            let one = [request(1, NOVA)];
            stage.run(4.0, &one, true);
            stage.ui.press(Press::Accept);
            let out = stage.run(0.05, &one, true);
            assert!(matches!(out.as_slice(), [Action::Answer(1, Response::Accept)]), "{out:?}");
            // the notification leaves with its answer
            assert!(stage.run(1.0, &[], true).is_empty());
            assert!(stage.ui.bond.is_some());
            stage.run(BOND + 3.0, &[], true);
            assert!(stage.ui.bond.is_none() && !stage.ui.staged());
        }
    }

    /// Someone who waits takes the place of the new friends, with no answer
    /// given for them meanwhile.
    #[test]
    fn the_next_follows_the_new_friends() {
        let mut stage = Stage::new(true);
        let two = [request(1, NOVA), request(2, TESS)];
        stage.run(8.0, &two, true);
        stage.ui.press(Press::Accept);
        stage.run(0.05, &two, true);
        stage.ui.press(Press::Accept);
        assert!(stage.run(1.0, &two[1..], true).is_empty());
        assert!(stage.ui.bond.is_some() && stage.ui.middle.is_none());
        stage.ui.press = None;
        assert!(stage.run(BOND, &two[1..], true).is_empty());
        assert_eq!(stage.ui.middle.map(|m| m.id), Some(2));
    }

    /// Decline asks first; Later leaves the offer unanswered.
    #[test]
    fn decline_asks_and_later_keeps() {
        let mut stage = Stage::new(true);
        let one = [request(1, NOVA)];
        stage.run(4.0, &one, true);
        stage.ui.press(Press::Decline);
        assert!(stage.run(1.0, &one, true).is_empty());
        stage.ui.press(Press::Decline);
        let out = stage.run(0.05, &one, true);
        assert!(matches!(out.as_slice(), [Action::Answer(1, Response::Decline)]), "{out:?}");

        let mut stage = Stage::new(true);
        stage.run(4.0, &one, true);
        stage.ui.press(Press::Later);
        assert!(stage.run(0.05, &one, true).is_empty());
        assert!(stage.ui.later.contains(&1));
    }

    /// A click in the world as the buttons come answers nothing.
    #[test]
    fn nothing_is_answered_before_the_buttons_are_seen() {
        let mut stage = Stage::new(false);
        let two = [request(1, NOVA), request(2, TESS)];
        stage.run(1.0, &two, true);
        stage.ui.press(Press::Accept);
        assert!(stage.run(0.1, &two, true).is_empty());
        stage.run(3.0, &two, true);
        // the next one to come to the middle is as safe
        assert!(stage.run(0.1, &two[1..], true).is_empty());
        stage.run(0.9, &two[1..], true);
        stage.ui.press(Press::Accept);
        assert!(stage.run(0.1, &two[1..], true).is_empty());
        stage.run(1.0, &two[1..], true);
        stage.ui.press(Press::Accept);
        assert_eq!(stage.run(0.1, &two[1..], true).len(), 1);
    }

    /// Left alone, the whole line goes under the bell, unanswered; not while
    /// the pointer is on it nor while it asks something.
    #[test]
    fn an_unanswered_line_steps_aside() {
        let two = [request(1, NOVA), request(2, TESS)];
        for motion in [true, false] {
            let mut stage = Stage::new(motion);
            stage.pointer = Some(pos2(640.0, 400.0));
            assert!(stage.run(40.0, &two, true).is_empty());
            assert!(stage.ui.staged() && stage.ui.later.is_empty());
            stage.pointer = Some(pos2(20.0, 20.0));
            stage.ui.press(Press::Decline);
            stage.run(40.0, &two, true);
            assert!(stage.ui.staged() && stage.ui.later.is_empty(), "it asks something");
            stage.ui.asking = Asking::default();
            assert!(stage.run(29.0, &two, true).is_empty());
            assert!(stage.ui.staged());
            assert!(stage.run(1.5, &two, true).is_empty());
            assert_eq!(stage.ui.later, HashSet::from([1, 2]));
            stage.run(2.0, &[], true);
            assert!(!stage.ui.staged());
        }
    }

    /// The next one does not step aside for the time the first was left.
    #[test]
    fn whoever_comes_to_the_middle_has_its_own_time() {
        let two = [request(1, NOVA), request(2, TESS)];
        let mut stage = Stage::new(true);
        stage.run(29.0, &two, true);
        assert!(stage.ui.staged() && stage.ui.later.is_empty());
        // the first is answered from the bell
        stage.run(26.0, &two[1..], true);
        assert!(stage.ui.staged() && stage.ui.later.is_empty());
        stage.run(8.0, &two[1..], true);
        assert_eq!(stage.ui.later, HashSet::from([2]));
    }

    /// Left with the pointer on it, or on its question, it does not keep the
    /// middle of the view for ever.
    #[test]
    fn a_pointer_left_on_it_does_not_keep_it() {
        for asks in [false, true] {
            let mut stage = Stage::new(true);
            let one = [request(1, NOVA)];
            stage.pointer = Some(pos2(640.0, 400.0));
            stage.run(4.0, &one, true);
            if asks {
                stage.ui.press(Press::Decline);
            }
            stage.rests = true;
            assert!(stage.run(25.0, &one, true).is_empty());
            assert!(stage.ui.staged());
            assert!(stage.run(45.0, &one, true).is_empty());
            assert_eq!(stage.ui.later, HashSet::from([1]));
        }
    }

    /// The light on a new friend goes out, as long as the moment is drawn
    /// while it says it is active.
    #[test]
    fn the_light_on_a_new_friend_goes_out() {
        let mut stage = Stage::new(true);
        stage.ui.places.insert(NOVA, pos2(300.0, 500.0));
        let one = [request(1, NOVA)];
        stage.run(4.0, &one, true);
        stage.ui.press(Press::Accept);
        stage.run(0.05, &one, true);
        let mut lit = false;
        for _ in 0..400 {
            if !stage.ui.active() {
                break;
            }
            stage.run(0.05, &[], true);
            lit |= stage.ui.stage.is_none() && !stage.ui.world_lights().is_empty();
        }
        assert!(lit && !stage.ui.active());
        assert!(stage.ui.world_lights().is_empty());
    }

    /// The smallest window at the largest interface size, and all that can
    /// be said: the answers are still in it.
    #[test]
    fn the_answers_are_in_a_small_view() {
        let mut stage = Stage::new(false);
        stage.view = vec2(400.0, 280.0);
        let long = Request {
            name: "A resident with a very long display name".into(),
            message: "We met at the opening last week and talked about the garden. ".repeat(6),
            ..request(1, NOVA)
        };
        stage.run(3.0, std::slice::from_ref(&long), true);
        let screen = Rect::from_min_size(Pos2::ZERO, stage.view);
        assert!(stage.ui.deep > 150.0, "{}", stage.ui.deep);
        assert!(line_of(screen, stage.ui.deep).y + stage.ui.deep <= screen.bottom());
    }

    /// Mouselook or do not disturb: all of it leaves at once.
    #[test]
    fn a_blocked_view_is_cleared() {
        let mut stage = Stage::new(true);
        let one = [request(1, NOVA)];
        stage.run(4.0, &one, true);
        stage.run(0.05, &one, false);
        assert!(!stage.ui.active());
        assert!(stage.ui.world_lights().is_empty());
        stage.run(4.0, &one, true);
        assert!(stage.ui.staged());
    }

    /// The month and the year they joined.
    #[test]
    fn the_date_is_short() {
        assert!(joined(1_394_000_000.0).contains("2014"));
    }
}
