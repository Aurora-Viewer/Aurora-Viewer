//! A teleport offer in the middle of the view: a resident's invitation opens
//! on the line of light of the gifts (`gift_moment.rs`) with a picture of the
//! place, instead of a toast. An Aurora addition, on by default (Preferences
//! › Chat › Notifications); Firestorm and the Second Life viewer have only
//! the toast of TeleportOffered.
//!
//! The offer stays the notification centre's: answering here answers it
//! there with the same reply, "Later" leaves it under the bell. We can go to
//! one place only: the offer being read stays, then the newest of those that
//! wait, and the others stay under the bell.
//! An offer that asks to change the content rating keeps its toast, which
//! explains it (`teleport_invites::Rating`).
//!
//! A request to join us (TeleportRequest) opens there too: its subject is a
//! person, whose round picture stands on the line. "Invite" is the Yes of
//! its toast and offers them a teleport; "Decline" is its No, which sends
//! nothing, so it asks nothing first. When they come, a light gathers at
//! them for a moment.
//!
//! Accepted, the line closes and the teleport is one like any other, with
//! the usual teleport screen. Once we are there, a short welcome says where
//! we are and how far our friend is. All of it is
//! drawn on this viewer only: nothing is sent but the answer, and the
//! lookups of the place that its profile would make.

use super::icons::Icons;
use super::moment::*;
use crate::theme::Palette;
use crate::world::World;
use crate::world::names::NameScope;
use crate::world::notifications::{Data, Notifications, Response};
use crate::world::place_snapshots::Spot;
use crate::world::teleport_invites::InviteKind;
use aurora_render::ui_moment::{self, Moment};
use aurora_render::ui_pulse::Wave;
use egui::{Pos2, Rect, Vec2, pos2, vec2};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// The side of the picture, always a square: the middle of one that is not.
const HEIGHT: f32 = super::moment::PICTURE;
/// The icon that stands for a picture.
const ICON: f32 = 80.0;
const CORNER: f32 = 4.0;
/// The place's name is waited for this long before the line opens.
const PATIENCE: f64 = 1.5;
/// The welcome stays this long.
const WELCOME: f64 = 5.5;
/// Who we invited after their request is looked for this long.
const AWAITED: f64 = 300.0;
/// They are here once this near to us (m).
const HERE: f32 = 20.0;
/// Someone here who still loads is lit after this long anyway.
const LOADING: f64 = 12.0;
/// The light at who has come: how long, and how strong against the spark's.
const COME: f64 = 2.6;
const COME_LIGHT: f32 = 2.4;
/// The light on the world, against a gift's.
const LIGHT: f32 = 0.8;

const TONES: [[f32; 3]; 2] = [[0.37, 0.92, 0.83], [0.58, 0.36, 0.98]];

/// An offer, as the moment shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    /// Its notification.
    pub id: u64,
    pub from: Uuid,
    pub name: String,
    /// They may be pointed at in the world (`@shownames` does not hide them).
    pub pointed: bool,
    pub place: String,
    /// Nothing more is to come about the place's name.
    pub known: bool,
    /// `@showloc` hides where it is.
    pub hidden: bool,
    pub message: String,
    pub region: Option<String>,
    pub there: Option<String>,
    pub picture: Option<Uuid>,
    /// "Region (x, y, z)" for the teleport screen; empty when not known or
    /// not to be told.
    pub dest: String,
    /// Another region than the one we are in.
    pub remote: bool,
    pub grid: Option<(u32, u32)>,
    /// They ask to come to us: `place` is their name, `region` and `there`
    /// are about where we are.
    pub request: bool,
}

/// Someone who asked to join us and whom we invited.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Awaited {
    who: Uuid,
    since: f64,
    /// They were seen to be elsewhere since.
    away: bool,
    /// Here since, still loading.
    here: Option<f64>,
}

/// How an awaited resident is seen now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sighting {
    /// How far from us (m).
    pub far: f32,
    /// A cloud still.
    pub loading: bool,
}

#[derive(Debug, Clone)]
pub enum Action {
    Answer(u64, Response),
    Profile(Uuid),
}

/// What the moment draws with.
pub struct Env<'a> {
    pub pics: &'a HashMap<Uuid, egui::TextureHandle>,
    pub images: &'a HashMap<Uuid, egui::TextureHandle>,
    /// Preferences › Interface › Reduce animations off.
    pub motion: bool,
    /// How far who invited us is, once we arrived.
    pub near: Option<String>,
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

/// An offer we accepted, until we are there.
#[derive(Clone, Debug)]
struct Going {
    offer: Offer,
}

/// What the teleport screen does now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    None,
    Covers,
    Leaves,
}

#[derive(Clone, Debug)]
struct Welcome {
    from: Uuid,
    place: String,
}

#[derive(Default)]
pub struct TeleportMomentUi {
    /// Offers that wait under the bell only.
    later: HashSet<u64>,
    /// When the offer to show was first seen.
    first: Option<(u64, f64)>,
    stage: Option<Stage>,
    shown: Option<(Offer, f64)>,
    /// The one that sinks behind the line, since.
    gone: Option<(Offer, f64)>,
    flight: Option<Flight>,
    glow: Option<(Uuid, f64)>,
    /// Who has come after our invitation, since.
    come: Option<(Uuid, f64)>,
    pulse: Option<f64>,
    /// How far under the line the answers end.
    deep: f32,
    settled: f64,
    unseen: Unseen,
    going: Option<Going>,
    awaited: Vec<Awaited>,
    /// Whom "Invite" just sent a spark to, since.
    invited: Option<(Uuid, f64)>,
    welcome: Option<Welcome>,
    /// How much of the picture shows over the icon.
    pictured: f32,
    /// The light on the edge of the picture.
    glint: Glint,
    asking: Asking,
    now: f64,
    /// Where who invites us stands on the screen.
    places: HashMap<Uuid, Pos2>,
    sought: Option<Uuid>,
    /// The details show without the pointer (AURORA_DEMO_TELEPORT_OFFER=look).
    pub look: bool,
    press: Option<Press>,
    pub wanted_pics: HashSet<Uuid>,
    pub wanted_images: HashSet<Uuid>,
}

impl TeleportMomentUi {
    /// The session ended: notifications are numbered from the start again.
    pub fn session_ended(&mut self) {
        *self = Self::default();
    }

    /// The offer to show, of those the user wants here (`wanted`): the one
    /// being read stays, then the others in the order they came. Each gets no
    /// toast (it is `quiet`: listed under the bell only). We go to one place
    /// only: of the invitations that wait, only the newest does, the older
    /// ones stay under the bell. Everyone who asks to join us has their turn.
    /// While nothing may cover the view, or something else has its middle
    /// (`allowed` false), they wait.
    pub fn next(&mut self, list: &mut Notifications, wanted: &HashSet<u64>, allowed: bool) -> Option<u64> {
        self.later.retain(|id| list.list.iter().any(|n| n.id == *id));
        let open = self.shown.as_ref().map(|(offer, _)| offer.id);
        let mut waiting = Vec::new();
        let mut invitation: Option<u64> = None;
        for n in list.list.iter_mut() {
            if !matches!(n.data, Data::Lure { change_rating: false, .. } | Data::TeleportRequest { .. })
                || !wanted.contains(&n.id)
                || self.later.contains(&n.id)
            {
                continue;
            }
            n.quiet = true;
            waiting.push(n.id);
            if matches!(n.data, Data::Lure { .. })
                && open != Some(n.id)
                && let Some(older) = invitation.replace(n.id)
            {
                self.later.insert(older);
                waiting.retain(|id| *id != older);
            }
        }
        let next = open.filter(|id| waiting.contains(id)).or(waiting.first().copied());
        next.filter(|_| allowed)
    }

    /// Whether `id` was put off for later.
    pub fn put_off(&self, id: u64) -> bool {
        self.later.contains(&id)
    }

    /// Whether `id` is the one being read.
    pub fn shows(&self, id: u64) -> bool {
        self.shown.as_ref().is_some_and(|(offer, _)| offer.id == id)
    }

    pub fn press(&mut self, button: Press) {
        self.press = Some(button);
    }

    /// Whether it has the middle of the view.
    pub fn staged(&self) -> bool {
        self.stage.is_some() || self.shown.is_some()
    }

    pub fn active(&self) -> bool {
        self.staged() || self.flight.is_some() || self.pulse.is_some() || self.going.is_some() || self.welcome.is_some()
    }

    /// Where who invites us stands on the screen this frame.
    pub fn see(&mut self, find: impl Fn(Uuid) -> Option<(Pos2, f32)>) {
        self.places = self
            .sought
            .iter()
            .filter_map(|id| find(*id).filter(|(_, far)| *far <= NEAR).map(|(at, _)| (*id, at)))
            .collect();
    }

    /// The accepted offer whose teleport is asked for now: what the teleport
    /// screen says, and whether it shows from the start.
    pub fn departing(&self, notification: u64) -> Option<(String, bool)> {
        let going = self.going.as_ref().filter(|g| g.offer.id == notification)?;
        Some((going.offer.dest.clone(), going.offer.remote))
    }

    /// Whether the spark of our offer to `with` already left, from the line.
    pub fn sparked(&mut self, with: Uuid) -> bool {
        let now = self.now;
        self.invited
            .take_if(|(who, at)| *who == with || now > *at + 2.0)
            .is_some_and(|(who, at)| who == with && now <= at + 2.0)
    }

    /// Look for those we invited after their request: a light gathers at
    /// one who has come. `find`: how they are seen, None while they are not
    /// around. Someone already beside us when invited gets none, and our own
    /// teleport (`moving`) ends the wait.
    pub fn look_out(&mut self, moving: bool, motion: bool, find: impl Fn(Uuid) -> Option<Sighting>) {
        let now = self.now;
        if moving {
            self.awaited.clear();
        }
        let mut come = None;
        self.awaited.retain_mut(|a| {
            let Some(seen) = find(a.who).filter(|s| s.far <= HERE) else {
                (a.away, a.here) = (true, None);
                return now < a.since + AWAITED;
            };
            if !a.away {
                return now < a.since + AWAITED;
            }
            let here = *a.here.get_or_insert(now);
            if seen.loading && now < here + LOADING {
                return true;
            }
            come = Some(a.who);
            false
        });
        if let Some(who) = come.filter(|_| motion) {
            self.come = Some((who, now));
        }
    }

    /// The invitation just given was a preview's: nobody comes.
    pub fn not_invited(&mut self) {
        if let Some((who, _)) = self.invited.take() {
            self.awaited.retain(|a| a.who != who);
        }
    }

    /// We stay where we are: refused, cancelled or failed.
    pub fn stay(&mut self) {
        self.going = None;
    }

    /// Follow the teleport of the accepted offer. Returns it once, when we
    /// are there and the place shows.
    pub fn travel(&mut self, teleporting: bool, failed: bool, screen: Screen) -> Option<Offer> {
        if failed {
            self.stay();
        }
        if teleporting || screen == Screen::Covers {
            return None;
        }
        self.going.take().map(|going| going.offer)
    }

    /// We are at `place`, where `from` invited us.
    pub fn welcome(&mut self, from: Uuid, place: String, motion: bool) {
        let open = self.now + if motion { 0.35 } else { 0.0 };
        self.welcome = Some(Welcome { from, place });
        self.stage = Some(Stage {
            open,
            close: Some(open + WELCOME),
        });
        (self.shown, self.gone) = (None, None);
        self.pulse = motion.then_some(open);
    }

    /// Whose distance the welcome says.
    pub fn welcoming(&self) -> Option<Uuid> {
        self.welcome.as_ref().map(|w| w.from)
    }

    pub fn world_lights(&self) -> Vec<super::gift_moment::WorldLight> {
        let mut out = Vec::new();
        if let Some(stage) = self.stage {
            let strength = stage_rise(&stage, self.now) * stage_fade(&stage, self.now) * LIGHT;
            if strength > 0.002 {
                out.push(super::gift_moment::WorldLight {
                    around: None,
                    strength,
                    colour: linear([0.70, 0.78, 1.0]),
                });
            }
        }
        if let Some((who, at)) = self.glow {
            let t = ((self.now - at) / GLOW) as f32;
            if (0.0..1.0).contains(&t) {
                out.push(super::gift_moment::WorldLight {
                    around: Some(who),
                    strength: super::moment::swell(t).powf(1.5) * 0.8,
                    colour: linear([0.70, 0.78, 1.0]),
                });
            }
        }
        if let Some((who, at)) = self.come {
            let t = ((self.now - at) / COME) as f32;
            if (0.0..1.0).contains(&t) {
                // it gathers quickly and goes slowly
                let strength = super::moment::swell(t.powf(0.6)).powf(1.5) * 0.8 * COME_LIGHT;
                out.push(super::gift_moment::WorldLight {
                    around: Some(who),
                    strength,
                    colour: linear([0.70, 0.78, 1.0]),
                });
            }
        }
        out
    }

    pub fn waves(&self) -> Vec<Wave> {
        self.pulse
            .filter(|at| *at <= self.now)
            .map(|at| Wave {
                time: (self.now - at) as f32,
                colours: TONES,
            })
            .into_iter()
            .collect()
    }

    /// Everything leaves the screen at once (mouselook, do not disturb,
    /// what RLVa hides); the teleport goes on.
    pub fn clear(&mut self) {
        self.stage = None;
        self.shown = None;
        self.gone = None;
        self.flight = None;
        self.glow = None;
        self.come = None;
        self.pulse = None;
        self.welcome = None;
    }

    /// Open the line for `offer`, change to the next one, or close it.
    fn follow(&mut self, offer: Option<&Offer>, line: Pos2, screen: Rect, motion: bool) {
        let now = self.now;
        if let Some(close) = self.stage.and_then(|s| s.close)
            && now >= close + if motion { LEAVE } else { 0.0 }
        {
            // (the next line opens in its turn: `Turns`)
            self.stage = None;
            self.gone = None;
            self.welcome = None;
            return;
        }
        if self.flight.is_some_and(|f| f.at(now).is_none() && now > f.start) {
            self.flight = None;
        }
        if let Some((shown, _)) = &mut self.shown {
            if let Some(offer) = offer.filter(|o| o.id == shown.id) {
                // (the title being read stays: only a name still to come changes it)
                // (nor one RLVa hides or shows again)
                let read = shown.known && shown.hidden == offer.hidden;
                let place = if read { shown.place.clone() } else { offer.place.clone() };
                *shown = Offer {
                    place,
                    known: if read { shown.known } else { offer.known },
                    ..offer.clone()
                };
                return;
            }
            let (left, _) = self.shown.take().unwrap_or_else(|| unreachable!("just seen"));
            self.gone = Some((left, now));
            self.settled = now + 2.0 * SETTLE;
            match offer {
                Some(offer) => {
                    self.shown = Some((offer.clone(), now + 0.18));
                    self.settled = armed(now + 0.18);
                    self.unseen = Unseen::default();
                    self.pictured = 0.0;
                    self.pulse = motion.then_some(now + 0.18);
                }
                None => {
                    if let Some(stage) = &mut self.stage {
                        stage.close = Some(now + 0.12);
                    }
                }
            }
            return;
        }
        let Some(offer) = offer.filter(|_| self.stage.is_none() && self.flight.is_none()) else {
            return;
        };
        let open = if motion {
            let at = self.places.get(&offer.from).copied().filter(|_| offer.pointed);
            let flight = Flight {
                from: at.unwrap_or(pos2(screen.right() + 20.0, screen.top() + screen.height() * 0.68)),
                to: line,
                bend: vec2(-screen.width() * 0.02, -screen.height() * 0.36),
                start: now,
                wait: if at.is_some() { GATHER } else { 0.0 },
                dur: FLY,
            };
            self.glow = at.map(|_| (offer.from, now));
            self.flight = Some(flight);
            flight.end()
        } else {
            now
        };
        self.stage = Some(Stage { open, close: None });
        self.pulse = motion.then_some(open);
        self.shown = Some((offer.clone(), open));
        self.pictured = 0.0;
        self.settled = armed(open);
        self.unseen = Unseen::default();
    }

    /// Draw the offer (from `next`), over the world and without blocking it
    /// beside it, and what follows its answer.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        icons: &Icons,
        offer: Option<&Offer>,
        allowed: bool,
        env: &Env<'_>,
    ) -> Vec<Action> {
        let now = ctx.input(|i| i.time);
        let dt = (now - self.now).clamp(0.0, 0.1) as f32;
        self.now = now;
        self.pulse = self.pulse.filter(|at| now < at + f64::from(aurora_render::ui_pulse::LASTS));
        // its sender is looked for before the spark leaves (`see`, a frame
        // later), and the name of the place is waited for a little
        let looked = std::mem::replace(&mut self.sought, offer.map(|o| o.from));
        if self.first.map(|(id, _)| id) != offer.map(|o| o.id) {
            self.first = offer.map(|o| (o.id, now));
        }
        let waited = self.first.is_some_and(|(_, at)| now >= at + PATIENCE);
        let ready = offer.filter(|o| self.shown.is_some() || (looked == Some(o.from) && (o.known || waited)));
        if let Some(offer) = offer {
            self.wanted_images.extend(offer.picture);
            self.wanted_pics.insert(offer.from);
            if ready.is_none() {
                ctx.request_repaint();
            }
        }
        if !allowed {
            self.clear();
            return Vec::new();
        }
        let screen = ctx.content_rect();
        let line = super::moment::line_of(screen, self.deep);
        self.follow(ready, line, screen, env.motion);
        let mut out = Vec::new();
        if !self.active() {
            return out;
        }
        if let Some((offer, _)) = self.shown.as_ref().filter(|_| now >= self.settled) {
            let kept = self.look || attended(ctx, line, self.asking.about(offer.id));
            if self.unseen.passes(kept, dt) {
                // nobody answers: it goes to the bell
                self.press = Some(Press::Later);
            }
        }
        if env.motion {
            let frame = standing(line);
            // (the demo's pointer goes round the picture)
            let round = self.look.then(|| frame.center() + Vec2::angled(now as f32 * 0.9) * 46.0);
            self.glint.follow(frame, round.or_else(|| live_pointer(ctx)), dt);
        }
        let has = self.shown.as_ref().is_some_and(|(o, _)| picture_of(o, env).is_some());
        self.pictured = match (has, env.motion) {
            (true, true) => (self.pictured + dt / 0.35).min(1.0),
            (has, _) => f32::from(u8::from(has)),
        };
        self.draw(ctx, p, icons, env, screen, line, &mut out);
        if env.motion {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(&mut self, ctx: &egui::Context, p: &Palette, icons: &Icons, env: &Env<'_>, screen: Rect, line: Pos2, out: &mut Vec<Action>) {
        let now = self.now;
        let still = !env.motion;
        let frame = standing(line);
        let corner = self.shown.as_ref().map_or(CORNER, |(offer, _)| corner(offer));
        let unit = super::moment::unit(screen);
        let half = HALF_LINE.min(screen.width() * 0.42);
        egui::Area::new(egui::Id::unique("teleport_moment"))
            .fade_in(false)
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(line.x - 190.0, line.y - GAP - HEIGHT))
            .constrain(false)
            .show(ctx, |ui| {
                let over = ui.painter().with_clip_rect(screen);
                let above = over.with_clip_rect(Rect::from_min_max(screen.min, pos2(screen.right(), line.y - 1.0)));
                let stage = self.stage;
                let open = stage.is_some_and(|s| now >= s.open);
                let rise = stage.map_or(0.0, |s| if still { f32::from(u8::from(open)) } else { stage_rise(&s, now) });
                let fade = stage.map_or(1.0, |s| if still { 1.0 } else { stage_fade(&s, now) });
                if rise > 0.0 && self.welcome.is_none() {
                    let soft = Rect::from_center_size(line + vec2(0.0, 18.0), vec2(half * 2.9, unit * 0.74));
                    over.add(aurora_render::soften(soft, rise * fade));
                }
                let up = match &self.shown {
                    Some(_) if still => 1.0,
                    Some((_, since)) => ease_out(progress(now, since + 0.12, 0.75)),
                    None => 0.0,
                };
                let flying = self.flight.filter(|_| !still).and_then(|f| Some((f, f.at(now)?)));
                let (flight, travel, spark) = flying.map_or(([line; 3], 0.0, 0.0), |(f, (travel, spark))| {
                    ([f.from, f.to, f.from.lerp(f.to, 0.5) + f.bend], travel, spark)
                });
                if stage.is_some() || spark > 0.0 {
                    let pointer = ctx.pointer_latest_pos().filter(|_| !still).unwrap_or(line);
                    let moment = Moment {
                        centre: line,
                        pointer,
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
                        coloured: 0.0,
                        picture: frame,
                        radius: corner,
                        edge: self.pictured * progress(up.into(), 0.8, 0.2) * fade,
                        look: [self.glint.angle, self.glint.near],
                    };
                    ui_moment::paint(&over, moment);
                }
                if open {
                    let sink = HEIGHT + GAP;
                    if let Some((offer, at)) = &self.gone {
                        let down = if still { 1.0 } else { progress(now, *at, 0.32).powi(2) };
                        if down < 1.0 {
                            let mut above = above.clone();
                            above.multiply_opacity(1.0 - down * 0.4);
                            let frame = standing(line);
                            self.place(&above, p, icons, env, offer, frame.translate(vec2(0.0, down * sink)), 1.0);
                        }
                    }
                    if let Some((offer, since)) = self.shown.clone() {
                        self.place(
                            &above,
                            p,
                            icons,
                            env,
                            &offer,
                            frame.translate(vec2(0.0, (1.0 - up) * sink)),
                            self.pictured,
                        );
                        let look = ui.interact(frame, ui.scope_id().with("place"), egui::Sense::hover());
                        self.details(
                            ui,
                            &over,
                            p,
                            &offer,
                            (look.contains_pointer() || self.look) && up > 0.9,
                            frame,
                            line,
                            still,
                        );
                        self.words(ui, &over, p, env, &offer, since, line, screen, still, out);
                    } else if let (Some(welcome), Some(stage)) = (self.welcome.clone(), stage) {
                        let mut over = over.clone();
                        over.multiply_opacity(fade);
                        self.greet(ui, &over, p, env, &welcome, stage.open, line, screen, still);
                    }
                }
            });
    }

    /// The picture of `offer` in `frame`, as far as it came (`pictured`), or
    /// the icon that stands for it.
    #[allow(clippy::too_many_arguments)]
    fn place(&self, painter: &egui::Painter, p: &Palette, icons: &Icons, env: &Env<'_>, offer: &Offer, frame: Rect, pictured: f32) {
        let picture = picture_of(offer, env);
        let pictured = if picture.is_some() { pictured } else { 0.0 };
        if pictured < 1.0 {
            let mut painter = painter.clone();
            painter.multiply_opacity(1.0 - pictured);
            let rect = Rect::from_center_size(frame.center_bottom() - vec2(0.0, ICON * 0.5), Vec2::splat(ICON));
            let icon = if offer.request { "user-filled" } else { "map-pin-filled" };
            lit_icon(&painter, p, icons, icon, rect, &self.glint, [p.teal, p.violet_light]);
        }
        if let Some(texture) = picture {
            let tint = super::widgets::PICTURE_TINT.gamma_multiply(pictured);
            // (a profile's picture is square whatever its size, as everywhere)
            let shown = if offer.request {
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))
            } else {
                filled(texture.size(), frame.size())
            };
            painter.add(egui::epaint::RectShape::filled(frame, corner(offer), tint).with_texture(texture.id(), shown));
        }
    }

    /// The place and who is there, on either side of the picture while the
    /// pointer looks at it.
    #[allow(clippy::too_many_arguments)]
    fn details(&self, ui: &egui::Ui, over: &egui::Painter, p: &Palette, offer: &Offer, looked: bool, frame: Rect, line: Pos2, still: bool) {
        let shown = ui
            .ctx()
            .animate_bool_with_time(ui.scope_id().with(("details", offer.id)), looked, if still { 0.0 } else { 0.22 });
        if shown <= 0.0 {
            return;
        }
        let mut painter = over.clone();
        painter.multiply_opacity(shown);
        let away = frame.width() * 0.5 + 24.0 + (1.0 - shown) * 8.0;
        let titles = if offer.request {
            [
                aurora_i18n::tr!("ui-teleport-moment-coming"),
                aurora_i18n::tr!("ui-teleport-moment-here"),
            ]
        } else {
            [
                aurora_i18n::tr!("ui-teleport-moment-region"),
                aurora_i18n::tr!("ui-teleport-moment-there"),
            ]
        };
        for (side, title, text) in [(-1.0, titles[0], &offer.region), (1.0, titles[1], &offer.there)] {
            if let Some(text) = text {
                aside(ui, &painter, p, side, title, text, pos2(line.x + side * away, line.y));
            }
        }
    }

    /// Under the line: who invites us, where, what they say, the answers.
    #[allow(clippy::too_many_arguments)]
    fn words(
        &mut self,
        ui: &mut egui::Ui,
        over: &egui::Painter,
        p: &Palette,
        env: &Env<'_>,
        offer: &Offer,
        since: f64,
        line: Pos2,
        screen: Rect,
        still: bool,
        out: &mut Vec<Action>,
    ) {
        let now = self.now;
        let appear = |delay: f64| if still { 1.0 } else { ease_out(progress(now, since + delay, 0.5)) };
        let faded = |by: f32| {
            let mut painter = over.clone();
            painter.multiply_opacity(by);
            painter
        };
        let a = appear(0.35);
        let middle = pos2(line.x, line.y + 27.0 + (1.0 - a) * 8.0);
        // (who asks to come is the title, and the picture on the line)
        let link = if offer.request {
            who(ui, &faded(a), p, None, aurora_i18n::tr!("ui-teleport-moment-wants"), middle)
        } else {
            let from = aurora_i18n::tr!("ui-teleport-moment-invites", name = offer.name.clone());
            who(ui, &faded(a), p, env.pics.get(&offer.from), &from, middle)
        };
        let link = if offer.request { standing(line) } else { link.expand(4.0) };
        let link = ui
            .interact(link, ui.scope_id().with("inviter"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(aurora_i18n::tr!("common-view-profile"));
        if link.clicked() && now >= self.settled {
            out.push(Action::Profile(offer.from));
        }
        let a = appear(0.5);
        let mut y = self.headline(ui, &faded(a), p, &offer.place, line, screen, (1.0 - a) * 10.0, still);
        if !offer.message.is_empty() {
            let a = appear(0.6);
            let wide = (screen.width() - 80.0).min(480.0);
            let top = pos2(line.x, y + 6.0 + (1.0 - a) * 10.0);
            let (bottom, cut) = super::moment::said(ui, &faded(a), p, format!("“{}”", offer.message), 14.0, 1.0, top, wide);
            if cut {
                let words = Rect::from_min_max(pos2(line.x - wide * 0.5, top.y), pos2(line.x + wide * 0.5, bottom));
                ui.interact(words, ui.scope_id().with("message"), egui::Sense::hover())
                    .on_hover_text(&offer.message);
            }
            y = bottom;
        }
        let a = appear(0.75);
        let accept = if offer.request {
            ("send-filled", aurora_i18n::tr!("ui-teleport-moment-invite"))
        } else {
            ("plane-departure-filled", aurora_i18n::tr!("common-teleport-3"))
        };
        let top = pos2(line.x, y + 16.0 + (1.0 - a) * 10.0);
        self.deep = depth(line, y + 16.0);
        let press = self.press.take().map(|press| match press {
            // (once asked about, the first button declines)
            Press::Decline if !self.asking.about(offer.id) => 2,
            Press::Accept | Press::Decline => 0,
            Press::Later => 1,
        });
        let answers = Answers {
            id: offer.id,
            top,
            accept,
            // (declined, a request sends nothing: there is nothing to ask)
            question: (!offer.request).then(|| aurora_i18n::tr!("ui-teleport-moment-decline")),
            later_hint: aurora_i18n::tr!("ui-moment-later-hint"),
            tones: [p.teal, p.violet_light],
            shown: a,
            now,
            still,
        };
        let pressed = decide(ui, over, p, &answers, &mut self.asking, &mut self.settled, press);
        let Some(pressed) = pressed else {
            return;
        };
        self.shown = None;
        self.settled = now + 2.0 * SETTLE;
        if let Some(stage) = &mut self.stage {
            stage.close = Some(now + 0.12);
        }
        match pressed {
            0 => {
                out.push(Action::Answer(offer.id, Response::Accept));
                self.gone = Some((offer.clone(), now));
                if offer.request {
                    self.invite(offer, line, screen);
                } else {
                    self.going = Some(Going { offer: offer.clone() });
                }
            }
            1 => {
                self.later.insert(offer.id);
                self.gone = Some((offer.clone(), now));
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
                out.push(Action::Answer(offer.id, Response::Decline));
                self.gone = Some((offer.clone(), now));
            }
        }
    }

    /// The line closes into a spark that goes to who asked to join us, or
    /// past the edge of the screen when they are not in view.
    fn invite(&mut self, offer: &Offer, line: Pos2, screen: Rect) {
        let now = self.now;
        let at = self.places.get(&offer.from).copied().filter(|_| offer.pointed);
        let flight = Flight {
            from: line,
            to: at.unwrap_or(pos2(screen.right() + 20.0, screen.top() + screen.height() * 0.34)),
            bend: vec2(0.0, -screen.height() * 0.16),
            start: now + 0.22,
            wait: 0.0,
            dur: FLY,
        };
        self.glow = at.map(|_| (offer.from, flight.end() - 0.2));
        self.flight = Some(flight);
        self.invited = Some((offer.from, now));
        self.awaited.retain(|a| a.who != offer.from);
        if offer.pointed && self.awaited.len() < 8 {
            self.awaited.push(Awaited {
                who: offer.from,
                since: now,
                away: false,
                here: None,
            });
        }
    }

    /// The name of the place, with the light that passes on it. Returns its
    /// bottom.
    #[allow(clippy::too_many_arguments)]
    fn headline(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        p: &Palette,
        text: &str,
        line: Pos2,
        screen: Rect,
        drop: f32,
        still: bool,
    ) -> f32 {
        let title = title(ui, text, (screen.width() - 80.0).min(super::moment::NAME), p.ink);
        let at = pos2(line.x - title.size().x * 0.5, line.y + 44.0 + drop);
        let sweep = if still {
            -1.0
        } else {
            ((self.now / 5.2).fract() as f32) * 1.9 - 0.45
        };
        painter.galley(at, shimmer(&title, p.ink, [p.teal, p.violet_light], sweep), p.ink);
        at.y + title.size().y
    }

    /// Where we are, and how far who invited us is.
    #[allow(clippy::too_many_arguments)]
    fn greet(
        &mut self,
        ui: &egui::Ui,
        over: &egui::Painter,
        p: &Palette,
        env: &Env<'_>,
        welcome: &Welcome,
        open: f64,
        line: Pos2,
        screen: Rect,
        still: bool,
    ) {
        let now = self.now;
        let appear = |delay: f64| if still { 1.0 } else { ease_out(progress(now, open + delay, 0.5)) };
        let faded = |by: f32| {
            let mut painter = over.clone();
            painter.multiply_opacity(by);
            painter
        };
        faded(appear(0.2)).add(soft_shade(
            Rect::from_center_size(line + vec2(0.0, 66.0), vec2(620.0, 180.0)),
            p.navy,
        ));
        let a = appear(0.35);
        let middle = pos2(line.x, line.y + 27.0 + (1.0 - a) * 8.0);
        who(ui, &faded(a), p, None, aurora_i18n::tr!("ui-teleport-moment-welcome"), middle);
        let a = appear(0.5);
        let bottom = self.headline(ui, &faded(a), p, &welcome.place, line, screen, (1.0 - a) * 10.0, still);
        if let Some(near) = &env.near {
            self.wanted_pics.insert(welcome.from);
            let a = appear(0.8);
            let middle = pos2(line.x, bottom + 22.0 + (1.0 - a) * 8.0);
            who(ui, &faded(a), p, env.pics.get(&welcome.from), near, middle);
        }
    }
}

/// The frame of the picture, standing on the line.
fn standing(line: Pos2) -> Rect {
    Rect::from_center_size(line - vec2(0.0, GAP + HEIGHT * 0.5), Vec2::splat(HEIGHT))
}

/// What stands on the line: the picture of the place, or of who asks to come.
fn picture_of<'a>(offer: &Offer, env: &Env<'a>) -> Option<&'a egui::TextureHandle> {
    if offer.request {
        return env.pics.get(&offer.from);
    }
    offer.picture.and_then(|id| env.images.get(&id))
}

/// A person's picture is round, a place's is not.
fn corner(offer: &Offer) -> f32 {
    if offer.request { HEIGHT * 0.5 } else { CORNER }
}

/// The part of a picture of `size` that fills `frame`.
fn filled(size: [usize; 2], frame: Vec2) -> Rect {
    super::sheet::cover_uv(size[0], size[1], frame)
}

/// Whether the region cell `grid` is part of the region we are in.
fn leads_here(world: &World, grid: (u32, u32)) -> bool {
    let Some(here) = world.main_region else {
        return false;
    };
    let (x, y) = aurora_net::handle_to_origin(here);
    let (wide, deep) = world
        .regions
        .get(&here)
        .map_or((256, 256), |r| (r.heightmap.size_x.max(256), r.heightmap.size_y.max(256)));
    let inside = |cell: u32, start: u32, long: u32| (start / 256..(start + long).div_ceil(256)).contains(&cell);
    inside(grid.0, x, wide) && inside(grid.1, y, deep)
}

/// What a resident wrote with their offer, without the place's address that
/// viewers add under it.
fn said(message: &str) -> String {
    message
        .lines()
        .map(str::trim)
        .filter(|l| {
            let address = l.starts_with("http://") || l.starts_with("https://") || l.starts_with("secondlife://");
            !l.is_empty() && !(address && !l.contains(' '))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// What the moment shows of the offer `id`, asking for what is missing: the
/// place's parcel, and how many are there. Under `@showloc` the place and
/// the message are hidden, as on its card, and nothing is asked.
pub fn offer(world: &mut World, id: u64) -> Option<Offer> {
    let n = world.notifications.list.iter().find(|n| n.id == id)?;
    if let Data::TeleportRequest { from, invite } = n.data {
        let message = said(&world.teleport_invites.get(invite)?.message);
        return Some(request(world, id, from, &message));
    }
    let Data::Lure { from, invite, .. } = n.data else {
        return None;
    };
    let invite = world.teleport_invites.get(invite)?;
    let InviteKind::Offer { place, .. } = &invite.kind else {
        return None;
    };
    let (place, message) = (place.clone(), said(&invite.message));
    let mut offer = Offer {
        id,
        from,
        name: known_name(world, &from),
        pointed: world.rlva_shows_name(NameScope::World, from),
        place: aurora_i18n::tr!("rlva-hidden-generic").to_owned(),
        known: true,
        hidden: true,
        message: String::new(),
        region: None,
        there: None,
        picture: None,
        dest: String::new(),
        remote: place.as_ref().is_some_and(|p| !leads_here(world, p.grid)),
        grid: place.as_ref().map(|p| p.grid),
        request: false,
    };
    if world.rlva.has("showloc") {
        return Some(offer);
    }
    offer.hidden = false;
    offer.message = crate::world::dialog_names::shown(&message).to_string();
    let unnamed = || aurora_i18n::tr!("ui-teleport-moment-place").to_owned();
    let Some(place) = place else {
        offer.place = unnamed();
        return Some(offer);
    };
    let corner = glam::DVec3::new(f64::from(place.grid.0) * 256.0, f64::from(place.grid.1) * 256.0, 0.0);
    let global = corner + place.pos.as_dvec3();
    let spot = Spot::at(global);
    world.place_snapshots.want(spot, global, Uuid::nil(), std::time::Instant::now());
    world.map.want_agents(place.grid);
    let parcel = world.place_snapshots.parcel(spot, &world.profiles.parcels);
    offer.known = parcel.is_some();
    offer.region = place.region.clone();
    offer.place = parcel
        .map(|p| p.name.trim())
        .filter(|name| !name.is_empty())
        .map(|name| crate::world::dialog_names::shown(name).to_string())
        .or_else(|| place.region.clone())
        .unwrap_or_else(unnamed);
    offer.picture = parcel.map(|p| p.snapshot).filter(|id| !id.is_nil());
    let count: i32 = world.map.agents.get(&place.grid).into_iter().flatten().map(|(_, _, n)| *n).sum();
    offer.there = (count > 0).then(|| aurora_i18n::tr!("ui-teleport-moment-people", count = count).to_string());
    offer.dest = place.label().unwrap_or_default();
    Some(offer)
}

/// What the moment shows of the request `id` of `from`, to come where we are.
/// Under `@showloc` our place is not named, and under `@shownearby` nor is
/// how many are around.
pub fn request(world: &World, id: u64, from: Uuid, message: &str) -> Offer {
    let name = known_name(world, &from);
    let shown = !world.rlva.has("showloc");
    let place = Some(world.parcel_name.trim())
        .filter(|name| !name.is_empty())
        .map(|name| crate::world::dialog_names::shown(name).to_string())
        .unwrap_or_else(|| world.region_name());
    let around = world.main_region.and_then(|here| world.coarse.get(&here)).map_or(0, |list| {
        list.len() + usize::from(!list.iter().any(|(who, _)| *who == world.agent_id))
    });
    let counted = shown && around > 0 && !world.rlva.has("shownearby");
    Offer {
        id,
        from,
        place: name.clone(),
        name,
        pointed: world.rlva_shows_name(NameScope::World, from),
        known: true,
        hidden: !shown,
        message: crate::world::dialog_names::shown(message).to_string(),
        region: Some(place).filter(|place| shown && !place.is_empty()),
        there: counted.then(|| aurora_i18n::tr!("ui-teleport-moment-people", count = around as i64).to_string()),
        picture: None,
        dest: String::new(),
        remote: false,
        grid: None,
        request: true,
    }
}

/// The place the welcome names: the one we were invited to, or the region
/// the grid took us to instead. None under `@showloc`.
pub fn arrived_at(world: &World, offer: &Offer) -> Option<String> {
    if world.rlva.has("showloc") {
        return None;
    }
    if offer.grid.is_some_and(|grid| leads_here(world, grid)) && (offer.known || offer.region.is_some()) {
        return Some(offer.place.clone());
    }
    Some(world.region_name()).filter(|name| !name.is_empty())
}

/// How far who invited us is, once they are in sight of the viewer.
pub fn distance(world: &World, who: &Uuid) -> Option<String> {
    if !world.rlva_shows_name(NameScope::World, *who) {
        return None;
    }
    let at = super::context::avatar_position(world, who)?;
    let far = at.distance(super::context::avatar_position(world, &world.agent_id)?);
    let metres = far.round().max(1.0) as i64;
    Some(aurora_i18n::tr!("ui-teleport-moment-near", name = known_name(world, who), distance = metres).to_string())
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

    fn lure(list: &mut Notifications, change_rating: bool) -> u64 {
        list.push(
            Kind::Teleport,
            "Nova offers you a teleport",
            "",
            Data::Lure {
                from: NOVA,
                invite: 1,
                change_rating,
            },
        )
    }

    /// Every offer is for the middle of the view.
    fn next(ui: &mut TeleportMomentUi, list: &mut Notifications, allowed: bool) -> Option<u64> {
        let wanted = list.list.iter().map(|n| n.id).collect();
        ui.next(list, &wanted, allowed)
    }

    fn quiet(list: &Notifications, id: u64) -> bool {
        list.list.iter().any(|n| n.id == id && n.quiet)
    }

    fn to(id: u64) -> Offer {
        Offer {
            id,
            from: NOVA,
            name: "Nova".into(),
            pointed: true,
            place: "Bay".into(),
            known: true,
            hidden: false,
            message: String::new(),
            region: None,
            there: None,
            picture: Some(Uuid::from_u128(7)),
            dest: "Bay (1, 2, 3)".into(),
            remote: true,
            grid: Some((1000, 1000)),
            request: false,
        }
    }

    fn asks(id: u64) -> Offer {
        Offer {
            place: "Nova".into(),
            picture: None,
            request: true,
            ..to(id)
        }
    }

    fn at(far: f32) -> Option<Sighting> {
        Some(Sighting { far, loading: false })
    }

    fn going() -> TeleportMomentUi {
        TeleportMomentUi {
            now: 10.0,
            going: Some(Going { offer: to(1) }),
            ..Default::default()
        }
    }

    #[test]
    fn the_offer_being_read_stays_and_the_newest_of_the_others_comes_next() {
        let (mut list, mut ui) = (Notifications::default(), TeleportMomentUi::default());
        let first = lure(&mut list, false);
        // kept back while the view must stay clear, without a toast
        assert_eq!(next(&mut ui, &mut list, false), None);
        assert!(quiet(&list, first));
        assert_eq!(next(&mut ui, &mut list, true), Some(first));
        ui.follow(Some(&to(first)), LINE, screen(), false);
        let second = lure(&mut list, false);
        assert_eq!(next(&mut ui, &mut list, true), Some(first));
        let third = lure(&mut list, false);
        assert_eq!(next(&mut ui, &mut list, true), Some(first));
        assert!(quiet(&list, second) && quiet(&list, third));
        // answered: we go to one place only, the newest; the other one waits
        // under the bell and does not come back by itself
        list.list.retain(|n| n.id != first);
        ui.shown = None;
        assert_eq!(next(&mut ui, &mut list, true), Some(third));
        list.list.retain(|n| n.id != third);
        assert_eq!(next(&mut ui, &mut list, true), None);
        assert!(quiet(&list, second));
    }

    #[test]
    fn everyone_who_asks_to_join_us_has_their_turn() {
        let (mut list, mut ui) = (Notifications::default(), TeleportMomentUi::default());
        let ask = |list: &mut Notifications| list.push(Kind::Teleport, "Nova", "", Data::TeleportRequest { from: NOVA, invite: 2 });
        let (first, second) = (ask(&mut list), ask(&mut list));
        // (both came while the view had to stay clear)
        assert_eq!(next(&mut ui, &mut list, false), None);
        assert_eq!(next(&mut ui, &mut list, true), Some(first));
        list.list.retain(|n| n.id != first);
        assert_eq!(next(&mut ui, &mut list, true), Some(second));
    }

    #[test]
    fn a_place_hidden_meanwhile_is_no_longer_named() {
        let mut ui = TeleportMomentUi::default();
        ui.follow(Some(&to(1)), LINE, screen(), false);
        let hidden = Offer {
            place: "(hidden)".into(),
            hidden: true,
            ..to(1)
        };
        ui.follow(Some(&hidden), LINE, screen(), false);
        assert_eq!(ui.shown.as_ref().unwrap().0.place, "(hidden)");
        ui.follow(Some(&to(1)), LINE, screen(), false);
        assert_eq!(ui.shown.as_ref().unwrap().0.place, "Bay");
    }

    #[test]
    fn an_offer_that_waits_does_not_cut_the_welcome() {
        let mut ui = TeleportMomentUi {
            now: 10.0,
            ..Default::default()
        };
        ui.welcome(NOVA, "Bay".into(), false);
        ui.now = 11.0;
        ui.follow(Some(&to(2)), LINE, screen(), false);
        assert!(ui.welcome.is_some() && ui.shown.is_none());
        assert_eq!(ui.stage.unwrap().close, Some(10.0 + WELCOME));
        ui.now = 10.0 + WELCOME;
        ui.follow(Some(&to(2)), LINE, screen(), false);
        assert!(!ui.staged());
        ui.now += 1.0;
        ui.follow(Some(&to(2)), LINE, screen(), false);
        assert!(ui.shown.is_some());
    }

    #[test]
    fn an_offer_that_needs_another_rating_or_the_option_off_keep_the_toast() {
        let (mut list, mut ui) = (Notifications::default(), TeleportMomentUi::default());
        let rated = lure(&mut list, true);
        assert_eq!(next(&mut ui, &mut list, true), None);
        let plain = lure(&mut list, false);
        assert_eq!(ui.next(&mut list, &HashSet::new(), true), None);
        assert!(!quiet(&list, rated) && !quiet(&list, plain));
        // one that waits its turn opens after
        assert_eq!(next(&mut ui, &mut list, false), None);
        assert!(quiet(&list, plain));
        assert_eq!(next(&mut ui, &mut list, true), Some(plain));
    }

    #[test]
    fn a_request_to_join_us_opens_like_an_offer() {
        let (mut list, mut ui) = (Notifications::default(), TeleportMomentUi::default());
        let offered = lure(&mut list, false);
        let asked = list.push(Kind::Teleport, "Nova", "", Data::TeleportRequest { from: NOVA, invite: 2 });
        assert_eq!(next(&mut ui, &mut list, true), Some(offered));
        assert!(quiet(&list, offered) && quiet(&list, asked));
        list.list.retain(|n| n.id != offered);
        assert_eq!(next(&mut ui, &mut list, true), Some(asked));
        // its option off, it is a toast
        let (mut list, mut ui) = (Notifications::default(), TeleportMomentUi::default());
        let asked = list.push(Kind::Teleport, "Nova", "", Data::TeleportRequest { from: NOVA, invite: 2 });
        assert_eq!(ui.next(&mut list, &HashSet::new(), true), None);
        assert!(!quiet(&list, asked));
        assert_eq!((corner(&asks(1)), corner(&to(1))), (HEIGHT * 0.5, CORNER));
    }

    #[test]
    fn who_we_invited_is_lit_once_they_have_come() {
        let mut ui = TeleportMomentUi {
            now: 10.0,
            ..Default::default()
        };
        ui.invite(&asks(1), LINE, screen());
        assert!(ui.flight.unwrap().to.x > screen().right() && ui.glow.is_none());
        ui.look_out(false, true, |_| None);
        // elsewhere in the region, then a cloud beside us, then themselves
        ui.look_out(false, true, |_| at(90.0));
        ui.now = 40.0;
        ui.look_out(false, true, |_| Some(Sighting { far: 2.0, loading: true }));
        assert!(ui.come.is_none());
        ui.now = 43.0;
        ui.look_out(false, true, |_| at(2.0));
        assert_eq!(ui.come, Some((NOVA, 43.0)));
        ui.now = 44.0;
        assert!(matches!(&ui.world_lights()[..], [light] if light.around == Some(NOVA) && light.strength > 1.0));
        ui.now = 43.0 + COME;
        assert!(ui.world_lights().is_empty());
        assert!(ui.awaited.is_empty());
    }

    #[test]
    fn no_light_for_who_was_here_who_never_came_or_after_we_left() {
        let invited = |offer: &Offer| {
            let mut ui = TeleportMomentUi {
                now: 10.0,
                ..Default::default()
            };
            ui.invite(offer, LINE, screen());
            ui
        };
        let mut here = invited(&asks(1));
        here.look_out(false, true, |_| at(3.0));
        assert!(here.come.is_none() && !here.awaited.is_empty());
        let mut late = invited(&asks(1));
        late.now = 10.0 + AWAITED + 1.0;
        late.look_out(false, true, |_| None);
        assert!(late.awaited.is_empty());
        let mut moved = invited(&asks(1));
        moved.look_out(false, true, |_| None);
        moved.look_out(true, true, |_| at(3.0));
        assert!(moved.come.is_none() && moved.awaited.is_empty());
        // nor is one whose name RLVa hides ever pointed at
        assert!(invited(&Offer { pointed: false, ..asks(1) }).awaited.is_empty());
        // a preview's
        let mut shown = invited(&asks(1));
        shown.not_invited();
        assert!(shown.awaited.is_empty() && !shown.sparked(NOVA));
    }

    #[test]
    fn an_invitation_leaves_with_one_spark() {
        let mut ui = TeleportMomentUi {
            now: 10.0,
            ..Default::default()
        };
        ui.invite(&asks(1), LINE, screen());
        assert!(!ui.sparked(Uuid::from_u128(9)));
        assert!(ui.sparked(NOVA));
        assert!(!ui.sparked(NOVA), "a later offer of ours has its own");
        ui.invite(&asks(1), LINE, screen());
        ui.now = 20.0;
        assert!(!ui.sparked(NOVA));
    }

    #[test]
    fn the_next_offer_takes_the_place_and_nothing_is_answered_meanwhile() {
        let mut ui = TeleportMomentUi {
            now: 10.0,
            ..Default::default()
        };
        ui.follow(Some(&to(1)), LINE, screen(), true);
        let open = ui.stage.unwrap().open;
        assert!(open > 11.0 && ui.settled > open);
        ui.now = open + 5.0;
        ui.follow(Some(&to(2)), LINE, screen(), true);
        assert_eq!(ui.shown.as_ref().map(|(o, _)| o.id), Some(2));
        assert_eq!(ui.gone.as_ref().map(|(o, _)| o.id), Some(1));
        assert!(ui.settled > ui.now + 1.0);
        // answered from the bell: the line closes
        ui.now += 3.0;
        ui.follow(None, LINE, screen(), true);
        assert!(ui.shown.is_none() && ui.stage.unwrap().close.is_some());
    }

    #[test]
    fn the_title_being_read_stays_and_the_picture_still_comes() {
        let mut ui = TeleportMomentUi::default();
        let early = Offer { picture: None, ..to(1) };
        ui.follow(Some(&early), LINE, screen(), false);
        let late = Offer {
            place: "Another name".into(),
            ..to(1)
        };
        ui.follow(Some(&late), LINE, screen(), false);
        let (shown, _) = ui.shown.unwrap();
        assert_eq!((shown.place.as_str(), shown.picture), ("Bay", late.picture));
    }

    #[test]
    fn an_inviter_whose_name_is_hidden_is_never_pointed_at() {
        let hidden = Offer { pointed: false, ..to(1) };
        for (offer, seen) in [(hidden, false), (to(1), true)] {
            let mut ui = TeleportMomentUi::default();
            ui.places.insert(NOVA, pos2(300.0, 500.0));
            ui.follow(Some(&offer), LINE, screen(), true);
            assert_eq!(ui.flight.unwrap().from == pos2(300.0, 500.0), seen);
            assert_eq!(ui.glow.is_some(), seen);
        }
    }

    #[test]
    fn we_are_welcomed_once_when_the_teleport_screen_gives_the_view_back() {
        let mut ui = going();
        assert_eq!(ui.departing(1), Some(("Bay (1, 2, 3)".to_owned(), true)));
        assert_eq!(ui.departing(2), None, "answered from the bell");
        assert!(ui.travel(true, false, Screen::Covers).is_none());
        assert!(ui.travel(false, false, Screen::Covers).is_none());
        assert!(ui.travel(false, false, Screen::Leaves).is_some());
        assert!(ui.travel(false, false, Screen::Leaves).is_none());
        // in the same region there is no such screen
        assert!(going().travel(false, false, Screen::None).is_some());
    }

    #[test]
    fn a_teleport_that_fails_or_is_cancelled_welcomes_no_one() {
        let mut ui = going();
        assert!(ui.travel(false, true, Screen::None).is_none());
        assert!(ui.travel(false, false, Screen::None).is_none());
        let mut ui = going();
        ui.stay();
        assert!(ui.travel(false, false, Screen::Leaves).is_none());
    }

    #[test]
    fn the_message_shows_without_the_address_under_it() {
        assert_eq!(
            said("Come and see!\r\nhttp://maps.secondlife.com/secondlife/Bay/1/2/3"),
            "Come and see!"
        );
        assert_eq!(said("https://example.org is down"), "https://example.org is down");
        assert_eq!(said("secondlife:///app/teleport/Bay/1/2/3"), "");
    }

    #[test]
    fn a_picture_of_any_shape_fills_a_square() {
        let frame = standing(LINE);
        assert_eq!(frame.size(), vec2(HEIGHT, HEIGHT));
        assert!((frame.bottom() - (LINE.y - GAP)).abs() < 1e-3);
        assert_eq!(filled([512, 512], frame.size()), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)));
        // (its middle, neither squeezed nor stretched)
        let wide = filled([512, 256], frame.size());
        assert_eq!((wide.center(), wide.size()), (pos2(0.5, 0.5), vec2(0.5, 1.0)));
        let high = filled([256, 512], frame.size());
        assert_eq!((high.center(), high.size()), (pos2(0.5, 0.5), vec2(1.0, 0.5)));
    }

    /// Invited, they get an offer from us; declined, nothing is sent.
    #[test]
    fn a_request_says_where_they_would_come_and_showloc_hides_it() {
        let asked = || {
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            for event in crate::demo::events() {
                world.apply(event);
            }
            world.mutes = Default::default();
            let (_, event) = crate::demo::teleport_offer::event("request", crate::demo::teleport_offer::FIRST_AT, world.agent_id).unwrap();
            world.apply(event);
            let id = world
                .notifications
                .list
                .iter()
                .find(|n| matches!(n.data, Data::TeleportRequest { .. }))
                .expect("a request")
                .id;
            (world, id)
        };
        let (mut world, id) = asked();
        let open = offer(&mut world, id).unwrap();
        assert!(open.request && open.place == open.name && !open.message.is_empty() && open.region.is_some());
        let (commands, _) = world.respond_notification(id, Response::Decline);
        assert!(commands.is_empty(), "{commands:?}");
        let (mut world, id) = asked();
        world.rlva.configure(true);
        assert!(world.rlva.receive(&aurora_net::ChatMessage {
            from_name: "Fixture".into(),
            source_id: Uuid::from_u128(99),
            owner_id: Uuid::nil(),
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: "@showloc=n".into(),
        }));
        let kept = offer(&mut world, id).unwrap();
        assert!(kept.region.is_none() && kept.there.is_none());
        let (commands, _) = world.respond_notification(id, Response::Accept);
        assert!(
            matches!(&commands[..], [aurora_net::NetCommand::OfferTeleport { .. }]),
            "{commands:?}"
        );
    }

    /// `@showloc` hides the place as on the offer's card, and looks nothing up.
    #[test]
    fn showloc_hides_the_place_its_picture_and_the_message() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let (_, event) = crate::demo::teleport_offer::event("1", crate::demo::teleport_offer::FIRST_AT, world.agent_id).unwrap();
        world.mutes = Default::default();
        world.apply(event);
        let id = world
            .notifications
            .list
            .iter()
            .find(|n| matches!(n.data, Data::Lure { .. }))
            .expect("an offer")
            .id;
        world.place_snapshots.take_commands();
        let open = offer(&mut world, id).unwrap();
        assert!(!open.message.is_empty() && open.remote);
        assert!(!world.place_snapshots.take_commands().is_empty());
        world.rlva.configure(true);
        assert!(world.rlva.receive(&aurora_net::ChatMessage {
            from_name: "Fixture".into(),
            source_id: Uuid::from_u128(99),
            owner_id: Uuid::nil(),
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: "@showloc=n".into(),
        }));
        let kept = offer(&mut world, id).unwrap();
        assert!(kept.message.is_empty() && kept.picture.is_none() && kept.region.is_none() && kept.there.is_none() && kept.dest.is_empty());
        assert_eq!(kept.place, aurora_i18n::tr!("rlva-hidden-generic"));
        assert!(arrived_at(&world, &kept).is_none());
    }
}
