//! A teleport offer in the middle of the view: a resident's invitation opens
//! on the line of light of the gifts (`gift_moment.rs`) with a picture of the
//! place, instead of a toast. An Aurora addition, on by default (Preferences
//! › Chat › Notifications); Firestorm and the Second Life viewer have only
//! the toast of TeleportOffered.
//!
//! The offer stays the notification centre's: answering here answers it
//! there with the same reply, "Later" leaves it under the bell. We can go to
//! one place only: the newest offer shows, the others wait under the bell.
//! An offer that asks to change the content rating keeps its toast, which
//! explains it (`teleport_invites::Rating`).
//!
//! Accepted, the picture grows until it fills the screen, and is the
//! backdrop of the teleport screen until the place itself shows. Then a
//! short welcome says where we are and how far our friend is. All of it is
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

/// The picture of the place is this high and as wide as its own shape makes
/// it: most are square, the sizes a snapshot is saved in for the inventory
/// (panel_snapshot_inventory.xml), some twice as wide.
const HEIGHT: f32 = 160.0;
/// The icon that stands for a picture.
const ICON: f32 = 116.0;
const CORNER: f32 = 4.0;
/// How much larger than its frame the picture is: it slides under it with
/// the pointer.
const ROOM: f32 = 1.12;
/// Seconds the picture takes to fill the screen.
const GROW: f64 = 1.15;
/// The place's name is waited for this long before the line opens.
const PATIENCE: f64 = 1.5;
/// The welcome stays this long.
const WELCOME: f64 = 5.5;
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
}

#[derive(Debug, Clone)]
pub enum Action {
    Answer(u64, Response),
    /// Its refusal, and the place: it can be taken back for a while.
    Decline(u64, String),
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
    at: f64,
    /// Where its picture grows from.
    frame: Rect,
    /// The picture fills the view, or is on its way to.
    pictured: bool,
    /// It gives the view back since.
    fade: Option<f64>,
    /// The teleport is over, whatever became of it.
    over: bool,
}

/// What the teleport screen does now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    None,
    /// Drawn, not yet over the whole view.
    Coming,
    Covers,
    Leaves,
}

/// What the teleport screen takes over from the moment.
pub struct Through {
    /// The picture of the place, its backdrop.
    pub picture: Option<Uuid>,
    /// Seconds before it shows.
    pub wait: f32,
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
    /// When the newest offer was first seen.
    first: Option<(u64, f64)>,
    stage: Option<Stage>,
    shown: Option<(Offer, f64)>,
    /// The one that sinks behind the line, since.
    gone: Option<(Offer, f64)>,
    flight: Option<Flight>,
    glow: Option<(Uuid, f64)>,
    pulse: Option<f64>,
    settled: f64,
    going: Option<Going>,
    welcome: Option<Welcome>,
    /// How much of the picture shows over the icon.
    pictured: f32,
    /// The light on the edge of the picture.
    glint: Glint,
    /// An offer whose refusal was taken back: it returns without a spark.
    back: Option<u64>,
    /// Where the pointer pulls the picture, -1 to 1.
    pull: Vec2,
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

    /// The offer to show, the newest the user wants here (`wanted`). It gets
    /// no toast (it is `quiet`: listed under the bell only), and the older
    /// ones stay there; while nothing may cover the view (`allowed` false)
    /// it waits. One that comes while something else has the middle of the
    /// view (`busy`) keeps its toast.
    pub fn next(&mut self, list: &mut Notifications, wanted: &HashSet<u64>, allowed: bool, busy: bool) -> Option<u64> {
        self.later.retain(|id| list.list.iter().any(|n| n.id == *id));
        let mut newest: Option<u64> = None;
        for n in list.list.iter_mut() {
            if !matches!(n.data, Data::Lure { change_rating: false, .. }) || !wanted.contains(&n.id) || self.later.contains(&n.id) {
                continue;
            }
            if busy && !n.quiet {
                self.later.insert(n.id);
                continue;
            }
            n.quiet = true;
            if let Some(older) = newest.replace(n.id) {
                self.later.insert(older);
            }
        }
        newest.filter(|_| allowed)
    }

    pub fn press(&mut self, button: Press) {
        self.press = Some(button);
    }

    /// The refusal of `id` is taken back.
    pub fn back(&mut self, id: u64) {
        self.back = Some(id);
    }

    /// Whether an offer or a welcome is in the middle.
    pub fn engaged(&self) -> bool {
        self.shown.is_some() || self.welcome.is_some() || self.going.is_some()
    }

    /// Whether it has the middle of the view.
    pub fn staged(&self) -> bool {
        self.stage.is_some() || self.shown.is_some()
    }

    fn active(&self) -> bool {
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

    /// What the teleport screen that opens now takes over.
    pub fn through(&self) -> Option<Through> {
        let going = self.going.as_ref().filter(|g| !g.over)?;
        let wait = if going.pictured { GROW } else { 0.45 };
        Some(Through {
            picture: going.offer.picture.filter(|_| going.pictured),
            wait: (going.at + wait - self.now).max(0.0) as f32,
        })
    }

    /// We stay where we are: refused, cancelled or failed.
    pub fn stay(&mut self) {
        let now = self.now;
        if let Some(going) = &mut self.going {
            going.over = true;
            going.fade.get_or_insert(now);
        }
    }

    /// Follow the teleport of the accepted offer. Returns it once, when we
    /// are there and the place shows.
    pub fn travel(&mut self, teleporting: bool, failed: bool, screen: Screen) -> Option<Offer> {
        let now = self.now;
        let going = self.going.as_mut().filter(|g| !g.over)?;
        if screen == Screen::Covers {
            // the teleport screen has the picture now
            going.pictured = false;
        }
        if failed {
            self.stay();
            return None;
        }
        let grown = !going.pictured || now >= going.at + GROW;
        if teleporting || !grown || matches!(screen, Screen::Coming | Screen::Covers) {
            return None;
        }
        going.over = true;
        going.fade = Some(now);
        Some(going.offer.clone())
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
            let t = ((self.now - at) / 1.1) as f32;
            if (0.0..1.0).contains(&t) {
                out.push(super::gift_moment::WorldLight {
                    around: Some(who),
                    strength: (t * std::f32::consts::PI).sin().powf(1.5) * 0.8,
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

    /// Everything leaves the screen at once (mouselook, do not disturb); the
    /// teleport goes on.
    fn clear(&mut self) {
        self.stage = None;
        self.shown = None;
        self.gone = None;
        self.flight = None;
        self.glow = None;
        self.pulse = None;
        self.welcome = None;
        if let Some(going) = &mut self.going {
            going.pictured = false;
        }
    }

    /// Open the line for `offer`, change to a newer one, or close it.
    fn follow(&mut self, offer: Option<&Offer>, line: Pos2, screen: Rect, motion: bool) {
        let now = self.now;
        if let Some(close) = self.stage.and_then(|s| s.close)
            && now >= close + if motion { LEAVE } else { 0.0 }
        {
            self.stage = None;
            self.gone = None;
            self.welcome = None;
        }
        if self.flight.is_some_and(|f| f.at(now).is_none() && now > f.start) {
            self.flight = None;
        }
        if self.welcome.is_some()
            && offer.is_some()
            && let Some(stage) = &mut self.stage
        {
            // the next invitation has the view
            stage.close = Some(stage.close.unwrap_or(now).min(now));
        }
        if let Some((shown, _)) = &mut self.shown {
            if let Some(offer) = offer.filter(|o| o.id == shown.id) {
                // (the title being read stays: only a name still to come changes it)
                let place = if shown.known { shown.place.clone() } else { offer.place.clone() };
                *shown = Offer {
                    place,
                    known: shown.known,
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
        let back = self.back.take_if(|id| *id == offer.id).is_some();
        let open = if back {
            now + 0.05
        } else if motion {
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
        self.pulse = (motion && !back).then_some(open);
        self.shown = Some((offer.clone(), open));
        self.pictured = 0.0;
        self.settled = open + 0.9;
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
        if self.going.as_ref().is_some_and(|g| {
            let left = if env.motion { f64::from(super::loading::FADE_SECONDS) } else { 0.0 };
            g.over && (!g.pictured || g.fade.is_some_and(|at| now >= at + left))
        }) {
            self.going = None;
        }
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
        let line = pos2(screen.center().x, (screen.center().y - 26.0).max(screen.top() + HEIGHT + 70.0)).round();
        self.follow(ready, line, screen, env.motion);
        let mut out = Vec::new();
        if !self.active() {
            return out;
        }
        let pointer = ctx.pointer_latest_pos().unwrap_or(screen.center());
        let pull = ((pointer - screen.center()) / (screen.size() * 0.5)).clamp(Vec2::splat(-1.0), Vec2::splat(1.0));
        if env.motion {
            self.pull += (pull - self.pull) * (1.0 - (-dt * 6.0).exp());
            let frame = self
                .shown
                .as_ref()
                .map_or(standing(line, 1.0), |(offer, _)| frame_of(offer, env, line));
            // (the demo's pointer goes round the picture)
            let round = self.look.then(|| frame.center() + Vec2::angled(now as f32 * 0.9) * 46.0);
            self.glint.follow(frame, round.or_else(|| live_pointer(ctx)), dt);
        }
        let has = self
            .shown
            .as_ref()
            .is_some_and(|(o, _)| o.picture.is_some_and(|id| env.images.contains_key(&id)));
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
        let frame = self
            .shown
            .as_ref()
            .map_or(standing(line, 1.0), |(offer, _)| frame_of(offer, env, line));
        let unit = screen.height().clamp(640.0, 1000.0);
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
                        shade_reach: 150.0 / unit,
                        shade: 0.8,
                        colours: TONES,
                        coloured: 0.0,
                        picture: frame,
                        radius: CORNER,
                        edge: self.pictured * progress(up.into(), 0.8, 0.2) * fade,
                        look: [self.glint.angle, self.glint.near],
                    };
                    let around = if spark > 0.0 {
                        screen
                    } else {
                        Rect::from_min_max(line - vec2(half * 1.9, unit * 0.8), line + vec2(half * 1.9, unit * 0.62)).intersect(screen)
                    };
                    ui_moment::paint(&over, around, moment);
                }
                if open {
                    let sink = HEIGHT + GAP;
                    if let Some((offer, at)) = &self.gone {
                        let down = if still { 1.0 } else { progress(now, *at, 0.32).powi(2) };
                        if down < 1.0 {
                            let mut above = above.clone();
                            above.multiply_opacity(1.0 - down * 0.4);
                            let frame = frame_of(offer, env, line);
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
                        self.details(ui, &over, p, &offer, (look.hovered() || self.look) && up > 0.9, frame, line, still);
                        self.words(ui, &over, p, env, &offer, since, line, screen, frame, still, out);
                    } else if let (Some(welcome), Some(stage)) = (self.welcome.clone(), stage) {
                        let mut over = over.clone();
                        over.multiply_opacity(fade);
                        self.greet(ui, &over, p, env, &welcome, stage.open, line, screen, still);
                    }
                }
                self.grow(&over, p, env, screen, still);
            });
    }

    /// The picture of `offer` in `frame`, as far as it came (`pictured`), or
    /// the icon that stands for it.
    #[allow(clippy::too_many_arguments)]
    fn place(&self, painter: &egui::Painter, p: &Palette, icons: &Icons, env: &Env<'_>, offer: &Offer, frame: Rect, pictured: f32) {
        let picture = offer.picture.and_then(|id| env.images.get(&id));
        let pictured = if picture.is_some() { pictured } else { 0.0 };
        if pictured < 1.0 {
            let mut painter = painter.clone();
            painter.multiply_opacity(1.0 - pictured);
            let rect = Rect::from_center_size(frame.center_bottom() - vec2(0.0, ICON * 0.5), Vec2::splat(ICON));
            lit_icon(&painter, p, icons, "map-pin-filled", rect, &self.glint, [p.teal, p.violet_light]);
        }
        if let Some(texture) = picture {
            let tint = super::widgets::PICTURE_TINT.gamma_multiply(pictured);
            painter.add(
                egui::epaint::RectShape::filled(frame, CORNER, tint)
                    .with_texture(texture.id(), crop(texture.size(), frame.size(), ROOM, self.pull)),
            );
            let mut painter = painter.clone();
            painter.multiply_opacity(pictured);
            gloss(&painter, p, frame, &self.glint);
        }
    }

    /// The region and who is there, on either side of the picture while the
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
        for (side, title, text) in [
            (-1.0, aurora_i18n::tr!("ui-teleport-moment-region"), &offer.region),
            (1.0, aurora_i18n::tr!("ui-teleport-moment-there"), &offer.there),
        ] {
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
        frame: Rect,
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
        let from = aurora_i18n::tr!("ui-teleport-moment-invites", name = offer.name.clone());
        let middle = pos2(line.x, line.y + 27.0 + (1.0 - a) * 8.0);
        let link = who(ui, &faded(a), p, env.pics.get(&offer.from), &from, middle);
        let link = ui
            .interact(link.expand(4.0), ui.scope_id().with("inviter"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(aurora_i18n::tr!("common-view-profile"));
        if link.clicked() {
            out.push(Action::Profile(offer.from));
        }
        let a = appear(0.5);
        let mut y = self.headline(ui, &faded(a), p, &offer.place, line, screen, (1.0 - a) * 10.0, still);
        if !offer.message.is_empty() {
            let a = appear(0.6);
            let mut job = egui::text::LayoutJob::simple(
                format!("“{}”", offer.message),
                egui::FontId::proportional(14.0),
                p.ink,
                (screen.width() - 80.0).min(480.0),
            );
            job.halign = egui::Align::Center;
            job.wrap.max_rows = 3;
            let said = ui.painter().layout_job(job);
            let at = pos2(line.x, y + 6.0 + (1.0 - a) * 10.0);
            let painter = faded(a);
            painter.galley_with_override_text_color(at + vec2(0.0, 1.0), said.clone(), p.navy.gamma_multiply(0.7));
            y += 6.0 + said.size().y;
            painter.galley(at, said, p.ink);
        }
        let a = appear(0.75);
        let accept = ("plane-departure-filled", aurora_i18n::tr!("common-teleport-3"));
        let top = pos2(line.x, y + 16.0 + (1.0 - a) * 10.0);
        let mut pressed = answers(ui, over, p, top, accept, [p.teal, p.violet_light], a, now, still).filter(|_| now >= self.settled);
        match self.press.take() {
            Some(Press::Accept) => pressed = Some(0),
            Some(Press::Later) => pressed = Some(1),
            Some(Press::Decline) => pressed = Some(2),
            None => {}
        }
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
                let pictured = offer.picture.is_some_and(|id| env.images.contains_key(&id));
                if !pictured {
                    self.gone = Some((offer.clone(), now));
                }
                self.going = Some(Going {
                    offer: offer.clone(),
                    at: if still { now - GROW } else { now },
                    frame,
                    pictured,
                    fade: None,
                    over: false,
                });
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
                out.push(Action::Decline(offer.id, offer.place.clone()));
                self.gone = Some((offer.clone(), now));
            }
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
        let title = title(ui, text, (screen.width() - 80.0).min(640.0), p.ink);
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
            Rect::from_center_size(line + vec2(0.0, 66.0), vec2(720.0, 190.0)),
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

    /// The picture of the place we go to, from its frame to the whole view,
    /// until the teleport screen takes it over or the place shows.
    fn grow(&self, over: &egui::Painter, p: &Palette, env: &Env<'_>, screen: Rect, still: bool) {
        let Some(going) = self.going.as_ref().filter(|g| g.pictured) else {
            return;
        };
        let Some(texture) = going.offer.picture.and_then(|id| env.images.get(&id)) else {
            return;
        };
        let t = ease_in_out(progress(self.now, going.at, GROW));
        let left = match going.fade {
            Some(at) if !still => 1.0 - progress(self.now, at, super::loading::FADE_SECONDS.into()),
            Some(_) => 0.0,
            None => 1.0,
        };
        let rect = Rect::from_min_max(going.frame.min.lerp(screen.min, t), going.frame.max.lerp(screen.max, t));
        // at its end it is what `backdrop::Backdrop` draws
        let uv = crop(texture.size(), rect.size(), ROOM + (1.0 - ROOM) * t, self.pull);
        let corner = CORNER * (1.0 - t);
        over.add(
            egui::epaint::RectShape::filled(rect, corner, super::widgets::PICTURE_TINT.gamma_multiply(left)).with_texture(texture.id(), uv),
        );
        over.rect_filled(rect, corner, super::backdrop::shade(p, t * left));
    }
}

/// A frame standing on the line for a picture of that shape.
fn standing(line: Pos2, aspect: f32) -> Rect {
    let size = vec2(HEIGHT * aspect.clamp(0.75, 2.0), HEIGHT);
    Rect::from_center_size(line - vec2(0.0, GAP + HEIGHT * 0.5), size)
}

/// Where the picture of `offer` stands; a square until it is here.
fn frame_of(offer: &Offer, env: &Env<'_>, line: Pos2) -> Rect {
    let texture = offer.picture.and_then(|id| env.images.get(&id));
    standing(line, texture.map_or(1.0, |t| t.size()[0] as f32 / t.size()[1].max(1) as f32))
}

/// The part of a picture of `size` that fills `frame`, `zoom` times larger
/// than it has to be and pulled to one side (-1 to 1) by what is left over.
fn crop(size: [usize; 2], frame: Vec2, zoom: f32, pull: Vec2) -> Rect {
    let whole = super::sheet::cover_uv(size[0], size[1], frame);
    let part = whole.size() / zoom.max(1.0);
    Rect::from_center_size(whole.center() + (whole.size() - part) * 0.5 * pull, part)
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
        message: String::new(),
        region: None,
        there: None,
        picture: None,
        dest: String::new(),
        remote: place.as_ref().is_some_and(|p| !leads_here(world, p.grid)),
        grid: place.as_ref().map(|p| p.grid),
    };
    if world.rlva.has("showloc") {
        return Some(offer);
    }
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
    fn next(ui: &mut TeleportMomentUi, list: &mut Notifications, allowed: bool, busy: bool) -> Option<u64> {
        let wanted = list.list.iter().map(|n| n.id).collect();
        ui.next(list, &wanted, allowed, busy)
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
            message: String::new(),
            region: None,
            there: None,
            picture: Some(Uuid::from_u128(7)),
            dest: "Bay (1, 2, 3)".into(),
            remote: true,
            grid: Some((1000, 1000)),
        }
    }

    fn going(pictured: bool) -> TeleportMomentUi {
        TeleportMomentUi {
            now: 10.0,
            going: Some(Going {
                offer: to(1),
                at: 10.0,
                frame: screen(),
                pictured,
                fade: None,
                over: false,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn the_newest_offer_shows_and_the_others_wait_under_the_bell() {
        let (mut list, mut ui) = (Notifications::default(), TeleportMomentUi::default());
        let first = lure(&mut list, false);
        // kept back while the view must stay clear, without a toast
        assert_eq!(next(&mut ui, &mut list, false, false), None);
        assert!(quiet(&list, first));
        assert_eq!(next(&mut ui, &mut list, true, false), Some(first));
        let second = lure(&mut list, false);
        assert_eq!(next(&mut ui, &mut list, true, false), Some(second));
        // answered, the older one does not come back by itself
        list.list.retain(|n| n.id != second);
        assert_eq!(next(&mut ui, &mut list, true, false), None);
        assert!(quiet(&list, first));
    }

    #[test]
    fn an_offer_that_needs_another_rating_the_option_off_or_an_open_gift_keep_the_toast() {
        let (mut list, mut ui) = (Notifications::default(), TeleportMomentUi::default());
        let rated = lure(&mut list, true);
        assert_eq!(next(&mut ui, &mut list, true, false), None);
        let plain = lure(&mut list, false);
        assert_eq!(ui.next(&mut list, &HashSet::new(), true, false), None);
        assert_eq!(next(&mut ui, &mut list, false, true), None);
        assert!(!quiet(&list, rated) && !quiet(&list, plain));
        // and it stays one once the gift is answered
        assert_eq!(next(&mut ui, &mut list, true, false), None);
    }

    #[test]
    fn a_newer_offer_takes_the_place_and_nothing_is_answered_meanwhile() {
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
    fn an_offer_whose_refusal_is_taken_back_returns_without_a_spark() {
        let mut ui = TeleportMomentUi {
            now: 10.0,
            ..Default::default()
        };
        ui.back(1);
        ui.follow(Some(&to(1)), LINE, screen(), true);
        assert!(ui.flight.is_none() && ui.pulse.is_none() && ui.stage.is_some_and(|s| s.open < 10.1));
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
    fn the_teleport_screen_takes_the_picture_once_it_fills_the_view() {
        let mut ui = going(true);
        assert_eq!(ui.departing(1), Some(("Bay (1, 2, 3)".to_owned(), true)));
        assert_eq!(ui.departing(2), None, "answered from the bell");
        ui.now = 10.15;
        let through = ui.through().unwrap();
        assert_eq!(through.picture, to(1).picture);
        assert!((through.wait - 1.0).abs() < 1e-3);
        assert!(ui.travel(true, false, Screen::Coming).is_none());
        assert!(ui.going.as_ref().unwrap().pictured);
        assert!(ui.travel(true, false, Screen::Covers).is_none());
        assert!(!ui.going.as_ref().unwrap().pictured);
        // there: once, when the screen gives the view back
        assert!(ui.travel(false, false, Screen::Covers).is_none());
        assert!(ui.travel(false, false, Screen::Leaves).is_some());
        assert!(ui.travel(false, false, Screen::Leaves).is_none());
    }

    #[test]
    fn a_teleport_in_the_same_region_waits_for_the_picture_to_be_whole() {
        let mut ui = going(true);
        ui.now = 10.4;
        assert!(ui.travel(false, false, Screen::None).is_none());
        ui.now = 10.0 + GROW;
        assert!(ui.travel(false, false, Screen::None).is_some());
    }

    #[test]
    fn a_teleport_that_fails_or_is_cancelled_welcomes_no_one() {
        let mut ui = going(true);
        assert!(ui.travel(false, true, Screen::None).is_none());
        ui.now = 20.0;
        assert!(ui.travel(false, false, Screen::None).is_none());
        let mut ui = going(false);
        ui.stay();
        assert!(ui.through().is_none() && ui.travel(false, false, Screen::Leaves).is_none());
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
    fn the_frame_takes_the_shape_of_the_picture() {
        assert_eq!(standing(LINE, 1.0).size(), vec2(HEIGHT, HEIGHT));
        assert_eq!(standing(LINE, 2.0).size(), vec2(HEIGHT * 2.0, HEIGHT));
        // (whatever it is, it stands on the line, and stays a picture)
        for aspect in [0.01, 0.75, 1.0, 40.0] {
            let frame = standing(LINE, aspect);
            assert!((frame.bottom() - (LINE.y - GAP)).abs() < 1e-3 && frame.width() <= HEIGHT * 2.0 && frame.width() >= HEIGHT * 0.75);
        }
        let size = [512, 512];
        assert_eq!(crop(size, standing(LINE, 1.0).size(), 1.0, Vec2::ZERO).size(), vec2(1.0, 1.0));
    }

    #[test]
    fn the_picture_fills_its_frame_and_never_shows_past_its_edge() {
        for pull in [Vec2::ZERO, vec2(1.0, -1.0), vec2(-1.0, 1.0)] {
            let uv = crop([512, 256], vec2(312.0, 156.0), ROOM, pull);
            assert!(
                uv.min.x >= -1e-4 && uv.min.y >= -1e-4 && uv.max.x <= 1.0001 && uv.max.y <= 1.0001,
                "{uv:?}"
            );
        }
        // whole at the end, as the teleport screen draws it
        assert_eq!(
            crop([512, 256], vec2(1600.0, 800.0), 1.0, vec2(1.0, 1.0)),
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))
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
