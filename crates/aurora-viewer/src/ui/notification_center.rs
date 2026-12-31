// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llscreenchannel.cpp, newview/llscreenchannel.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora's notification center (Preferences › Aurora › Notifications,
//! "Animated bell"): a new notification unrolls from the bell at the right
//! end of the navigation bar, stays a few seconds (a fine bar shows the time
//! left, hovering pauses it), then folds back into the bell, whose count
//! bounces. Clicking the bell opens the full list at the same place, with a
//! "To do" tab and the persistent "History" (world/notification_history.rs).
//! In do not disturb the bell is paused: nothing unrolls nor rings but the
//! script menus (`dnd_shows`), everything still arrives in "To do". The Firestorm behaviour (toasts stacked apart from
//! the bell) stays in `ui::notifications` as the Legacy style.

use super::icons::Icons;
use super::notifications::{self as cards, NotifUi, ToastEnv};
use crate::settings::PresencePosition;
use crate::theme::Palette;
use crate::world::World;
use crate::world::chat_log::format::Slt;
use crate::world::notification_history::{self as history, Entry, Follow, History, Outcome};
use crate::world::notifications::{Data, Kind, Notification, Notifications, Response};
use aurora_i18n::UiUpper;
use egui::{Rangef, Rect, RichText, Vec2};

/// Width of the panel under the bell (the mockup's 360 px), with
/// Firestorm's bars; the islands give it theirs (`NotifUi::column`).
pub const WIDTH: f32 = 360.0;
/// What the panel's overlay adds around its content: 6 px of margin and the
/// 1 px border on each side.
const PANEL_FRAME: f32 = 14.0;
/// Points from the window's top right corner to the stand-in for a bell
/// not drawn yet (`bell_anchor`).
const BELL_INSET: f32 = 8.0;
/// The room the panel keeps from the screen's sides, widened or not.
const SCREEN_INSET: f32 = 6.0;
/// The width of the grip along the panel's left edge (inside it: a press
/// just outside would close the list).
const GRIP: f32 = 5.0;
/// Seconds a card stays rolled out: information / waiting for an answer.
pub const SHOW_INFO: f64 = 6.0;
pub const SHOW_ANSWER: f64 = 12.0;
/// The pause of ray tracing: several lines to read, on what makes room. As
/// long as its toast in the Legacy look (`notifications::toast_seconds`).
pub const SHOW_ROOM: f64 = super::notifications::TOAST_OFFER;
/// Unrolling and folding (the mockup's 220 and 260 ms).
pub const UNROLL: f32 = 0.22;
pub const FOLD: f64 = 0.26;
/// Cards shown rolled out at once; the others wait behind "+ N more".
pub const MAX_PEEK: usize = 3;
/// The bell's bounce and ring (380 and 520 ms).
const BUMP: f64 = 0.38;
const RING: f64 = 0.52;
/// A friend online / offline: a small toast apart from the center, then a
/// fade (the mockup's 3.5 s and 300 ms); at the top right it waits that
/// long at most for the bell's cards to fold (`presence`).
pub const PRESENCE: f64 = 3.5;
const PRESENCE_FADE: f64 = 0.3;

/// A card rolled out under the bell.
#[derive(Debug, Clone, PartialEq)]
pub struct Peek {
    pub id: u64,
    pub total: f64,
    pub left: f64,
    /// When it started to fold back into the bell.
    pub folding: Option<f64>,
    /// A scripted object's window (`Notification::stays_until_answered`):
    /// it stays out until answered, like the Legacy Viewer's script
    /// floaters (no time left, no fold).
    pub pinned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    ToDo,
    History,
}

/// What the center remembers from one frame to the next.
#[derive(Default)]
pub struct CenterUi {
    pub peek: Vec<Peek>,
    pub tab: Tab,
    pub query: String,
    /// Dialogs already opened as independent floaters in this session.
    script_floater_ids: std::collections::HashSet<u64>,
    last_seen: u64,
    last_time: Option<f64>,
    /// The panel's rectangle last frame (hovering it pauses the cards).
    panel: Option<Rect>,
    /// Height of each card last frame (folding shrinks it).
    heights: std::collections::HashMap<u64, f32>,
    /// The count the bell showed, and when it last bounced / rang.
    shown_count: usize,
    bump_at: Option<f64>,
    ring_at: Option<f64>,
    /// Friends' online / offline toasts, shown or waiting (`presence`).
    pub presence: Vec<presence::Toast>,
    /// The size each of them was drawn with last frame.
    presence_sizes: std::collections::HashMap<u64, Vec2>,
    /// The panel's height last time it was fully unrolled.
    unrolled_height: f32,
    /// The width of the panel's content this frame.
    inner_width: f32,
}

/// What the frame tells the center besides its notifications.
#[derive(Debug, Clone, Copy, Default)]
pub struct Moment {
    pub now: f64,
    /// The pointer is over the rolled-out panel.
    pub hovered: bool,
    /// Do not disturb: the bell is paused.
    pub dnd: bool,
    /// Mouselook or the photo's full frame: nothing over the view...
    pub hidden: bool,
    /// ...but what awaits an answer, in mouselook
    /// (`notifications::clear_view_shows`, #4363).
    pub scripts_in_view: bool,
    /// The full list is open.
    pub open: bool,
    /// The friends' toasts stand at the top right, where the cards unroll:
    /// they wait while the cards or the list are out.
    pub under_bell: bool,
}

/// How long `n` stays rolled out.
pub fn show_seconds(n: &Notification, message_seconds: f64) -> f64 {
    match n.data {
        // a message is information; a shorter IM toast setting shortens it
        Data::Message { .. } => message_seconds.clamp(1.0, SHOW_INFO),
        // ShowMyComplexityChanges (the notice's expiry)
        Data::Complexity { seconds } => f64::from(seconds),
        Data::GraphicsRoom(_) => SHOW_ROOM,
        _ if n.interactive() => SHOW_ANSWER,
        _ => SHOW_INFO,
    }
}

/// Shows in do not disturb as well: a script menu or text box (#491). The
/// Legacy Viewer opens its script floater for both (ScriptDialog) whatever
/// the status (LLScriptHandler::processNotification) and keeps only the
/// other toasts back (LLScreenChannel::addToast).
pub fn dnd_shows(n: &Notification) -> bool {
    matches!(n.data, Data::Dialog { .. } | Data::TextBox { .. })
}

/// A scripted object's window out of the way of the list, the clear view
/// (mouselook lets it out) or do not disturb, which can be shown now.
fn may_show(n: &Notification, m: &Moment) -> bool {
    !m.open && super::notifications::clear_view_shows(n, m.hidden, m.scripts_in_view) && (!m.dnd || dnd_shows(n))
}

/// Rolls out as a card: what is listed, and a message kept out of the bell
/// (`ToastPrefs::im_in_bell` off) or the complexity notice, whose card
/// leaves with its time.
fn card(n: &Notification) -> bool {
    !n.transient || matches!(n.data, Data::Message { .. } | Data::Complexity { .. })
}

/// The count on the bell: what waits in "To do", without the cards still
/// rolled out (they are counted when they fold in).
pub fn bell_count(list: &Notifications, c: &CenterUi) -> usize {
    list.listed().filter(|n| !n.read && !c.peek.iter().any(|p| p.id == n.id)).count()
}

/// Advance the cards: new arrivals unroll (unless the bell is paused, a
/// script menu excepted, the view must stay clear or the list is open), time
/// runs out unless the panel is hovered, a card that ran out (or was
/// answered) folds into the bell. A scripted object's window has no time: it
/// stays out until answered, and comes back after whatever kept it in.
/// Returns whether something moves (a repaint is needed).
pub fn update(list: &Notifications, c: &mut CenterUi, m: Moment, message_seconds: f64) -> bool {
    let dt = c.last_time.map_or(0.0, |t| (m.now - t).max(0.0));
    c.last_time = Some(m.now);
    // a friend online: its own small toast, never a card nor a count
    for n in list
        .list
        .iter()
        .filter(|n| n.id > c.last_seen && n.transient && matches!(n.data, Data::Presence { .. }))
    {
        if !m.hidden {
            c.presence.push(presence::Toast {
                id: n.id,
                arrived: m.now,
                shown: None,
            });
        }
    }
    for n in list.list.iter().filter(|n| n.id > c.last_seen && card(n)) {
        if !n.stays_until_answered() && !n.read && !n.quiet && may_show(n, &m) {
            let total = show_seconds(n, message_seconds);
            c.peek.push(Peek {
                id: n.id,
                total,
                left: total,
                folding: None,
                pinned: false,
            });
        }
    }
    if let Some(last) = list.list.iter().map(|n| n.id).max() {
        c.last_seen = c.last_seen.max(last);
    }
    if m.open || (m.hidden && !m.scripts_in_view) {
        // the list shows everything / the view stays clear: no card stays out
        c.peek.clear();
    } else {
        if m.hidden {
            // mouselook: only what awaits an answer stays out (#4363)
            c.peek.retain(|p| p.pinned);
        }
        if m.dnd {
            // the bell is paused: only the script menus stay out (#491)
            c.peek
                .retain(|p| p.pinned && list.list.iter().find(|n| n.id == p.id).is_none_or(dnd_shows));
        }
    }
    // a scripted object's window stays out until answered: when it arrives,
    // and again once the list closes, the view clears or do not disturb
    // ends (seen in the list or not, it is still waiting)
    let mut back = false;
    for n in list.list.iter().filter(|n| n.stays_until_answered() && !n.quiet && card(n)) {
        if may_show(n, &m) && !c.peek.iter().any(|p| p.id == n.id) {
            c.peek.push(Peek {
                id: n.id,
                total: SHOW_ANSWER,
                left: SHOW_ANSWER,
                folding: None,
                pinned: true,
            });
            back = true;
        }
    }
    if back {
        c.peek.sort_by_key(|p| p.id);
    }
    for p in c.peek.iter_mut() {
        let gone = !list.list.iter().any(|n| n.id == p.id && (p.pinned || !n.read) && card(n));
        if p.folding.is_none() {
            if !m.hovered && !p.pinned {
                p.left -= dt;
            }
            if (p.left <= 0.0 && !p.pinned) || gone {
                p.folding = Some(m.now);
            }
        }
    }
    let before = c.peek.len();
    c.peek.retain(|p| p.folding.is_none_or(|t| m.now - t < FOLD));
    let folded = before != c.peek.len();
    // the friends' toasts, once the cards of this frame are known
    presence::advance(&mut c.presence, m.now, m.under_bell && (m.open || !c.peek.is_empty()));
    c.presence.retain(|t| list.list.iter().any(|n| n.id == t.id));
    let kept: Vec<u64> = c.presence.iter().map(|t| t.id).collect();
    c.presence_sizes.retain(|id, _| kept.contains(id));
    let count = bell_count(list, c);
    if count > c.shown_count || (folded && count > 0) {
        c.bump_at = Some(m.now);
        if !m.dnd {
            c.ring_at = Some(m.now);
        }
    }
    c.shown_count = count;
    let bell_moves = c.bump_at.is_some_and(|t| m.now - t < RING.max(BUMP));
    !c.peek.is_empty() || !c.presence.is_empty() || bell_moves
}

/// Where the cards unroll: under the bell the bars drew last, or, while
/// they have drawn none this session (one that starts in mouselook, where
/// the bars are hidden: #4363), under the top right corner, where the bell
/// island stands.
pub fn bell_anchor(bell: Option<Rect>, screen: Rect) -> Rect {
    bell.unwrap_or_else(|| {
        let slot = super::bars::islands::SLOT;
        Rect::from_min_size(
            egui::pos2(screen.right() - BELL_INSET - slot, screen.top() + BELL_INSET),
            Vec2::splat(slot),
        )
    })
}

/// The cards shown rolled out (the newest three) and how many wait behind.
pub fn visible(c: &CenterUi) -> (Vec<Peek>, usize) {
    // the script menus waiting for an answer first (the newest three), the
    // newest other cards in the room left; the rest waits behind "+ N more"
    let mut keep: Vec<usize> = (0..c.peek.len()).rev().filter(|i| c.peek[*i].pinned).take(MAX_PEEK).collect();
    let room = MAX_PEEK - keep.len();
    keep.extend((0..c.peek.len()).rev().filter(|i| !c.peek[*i].pinned).take(room));
    keep.sort_unstable();
    let shown: Vec<Peek> = keep.iter().map(|i| c.peek[*i].clone()).collect();
    let behind = c.peek.len() - shown.len();
    (shown, behind)
}

/// Bell at the right end of the navigation bar: red count (grey when paused),
/// bounce when the count grows, a small ring; in do not disturb a grey bell
/// with a moon. Returns its response: a click opens the center, a right
/// click turns do not disturb on or off (#491).
/// In an island of the Aurora bars (`island`): a slot of the island, the
/// ringing bell while something waits, and the count in the violet of the
/// Conversations button's (one counter for both, grey while paused).
#[allow(clippy::too_many_arguments)]
pub fn bell(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    c: &CenterUi,
    unread: usize,
    open: bool,
    dnd: bool,
    island: bool,
) -> egui::Response {
    let now = ui.input(|i| i.time);
    let size = if island {
        Vec2::splat(super::bars::islands::SLOT)
    } else {
        Vec2::new(26.0, 22.0)
    };
    let (rect, resp) = super::notifications::bell_button(ui, size);
    if resp.hovered() || open {
        let radius = if island {
            ui.visuals().window_corner_radius
        } else {
            ui.visuals().widgets.inactive.corner_radius
        };
        ui.painter().rect_filled(rect, radius, p.raised);
    }
    let icon = if dnd {
        "bell-z-filled"
    } else if island && unread > 0 {
        "bell-ringing-filled"
    } else {
        "bell-filled"
    };
    let col = if dnd { p.muted } else { p.ink };
    // the ring: a damped swing around the top of the bell
    let angle = c
        .ring_at
        .filter(|_| !dnd)
        .map(|t| ((now - t) / RING) as f32)
        .filter(|t| *t < 1.0)
        .map_or(0.0, |t| (t * std::f32::consts::TAU * 2.0).sin() * 0.25 * (1.0 - t));
    if let Some(t) = icons.get(icon) {
        let r = Rect::from_center_size(rect.center(), Vec2::splat(16.0));
        egui::Image::new(t).tint(col).rotate(angle, Vec2::new(0.5, 0.1)).paint_at(ui, r);
    }
    // A full red dot: the moon read as the away status, and half of it
    // looked cut off by the bell (#491).
    if dnd {
        ui.painter().circle_filled(rect.left_bottom() + Vec2::new(5.0, -5.0), 3.5, p.danger);
    }
    // the bounce: 1 → 1.45 → 1 over 380 ms
    let s = c
        .bump_at
        .map(|t| ((now - t) / BUMP) as f32)
        .filter(|t| *t < 1.0)
        .map_or(1.0, |t| 1.0 + 0.45 * (t * std::f32::consts::PI).sin());
    if unread > 0 && island {
        super::bars::islands::count(ui, p, rect, unread, s, dnd);
    } else if unread > 0 {
        // the interface's one counter, pinned by its top right corner: the
        // bounce grows inside the bar
        let anchor = rect.right_top() + Vec2::new(3.0, -1.0);
        super::widgets::UnreadCount::new(unread, super::widgets::CountSize::Bar)
            .scale(s)
            .paused(dnd)
            .paint(ui.painter(), p, anchor, egui::Align2::RIGHT_TOP);
    }
    let tip = if dnd {
        aurora_i18n::tr!("ui-notifications-bell-paused").to_owned()
    } else {
        aurora_i18n::tr!("notifications-unread-count", count = unread)
    };
    resp.on_hover_text(super::notifications::bell_tip(tip, dnd))
}

/// What a click in the center asks the app for, besides answering a card.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// Turn do not disturb off (the paused bell's banner).
    EndDnd,
    /// An entry of the history: put back in "To do", open what it was about.
    Follow(Entry),
}

/// The center: the rolled-out cards, or the full list when open. Returns the
/// answers to apply and the other requests.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ctx: &egui::Context,
    p: &Palette,
    icons: &Icons,
    world: &World,
    list: &mut Notifications,
    hist: &mut History,
    nui: &mut NotifUi,
    env: &mut ToastEnv<'_>,
    dnd: bool,
) -> (Vec<(u64, Response)>, Vec<Ask>) {
    let mut answers = Vec::new();
    let mut asks = Vec::new();
    let now = ctx.input(|i| i.time);
    // published by the islands this frame (Firestorm's bars have none)
    let column = nui.column.take();
    let hovered = nui
        .center
        .panel
        .zip(ctx.pointer_hover_pos())
        .is_some_and(|(r, pos)| r.contains(pos));
    let moving = update(
        list,
        &mut nui.center,
        Moment {
            now,
            hovered,
            dnd,
            hidden: env.hidden,
            scripts_in_view: env.scripts_in_view,
            open: nui.open,
            under_bell: env.presence_at == PresencePosition::TopRight,
        },
        env.message_seconds,
    );
    // a friend's notice leaves the list with its toast, a message kept out
    // of the bell with its card
    let (presence, peek) = (&nui.center.presence, &nui.center.peek);
    list.list
        .retain(|n| !n.transient || presence.iter().any(|t| t.id == n.id) || peek.iter().any(|p| p.id == n.id));
    let listed_now = list.listed().next().is_some();
    if nui.open && super::notifications::list_emptied(nui.was_listed, listed_now, nui.center.tab) {
        nui.open = false;
    }
    nui.was_listed = listed_now;
    let screen = ctx.content_rect();
    let bell = bell_anchor(nui.bell, screen);
    // with the islands, exactly under the system and bell islands, the
    // overlay's margins and border within that width; with Firestorm's bars
    // its own width, ending under the bell. Either widens to the left to the
    // width the user dragged it to (`NotifUi::width`), the friends' toasts
    // under the bell with it.
    let (base, frame) = match column {
        Some(c) => (c.x_range(), PANEL_FRAME),
        None => {
            let left = ((bell.right() + 4.0).min(screen.right() - SCREEN_INSET) - WIDTH).max(screen.left() + SCREEN_INSET);
            (Rangef::new(left, left + WIDTH), 12.0)
        }
    };
    let span = widened(base, nui.width, screen.x_range(), SCREEN_INSET);
    let column = column.map(|c| Rect::from_x_y_ranges(span, c.y_range()));
    presence_toasts(ctx, p, list, nui, env, column, now, &mut answers);
    let (x, inner) = (span.min, span.span() - frame);
    nui.center.inner_width = inner;
    let (anchor_y, above, available) = super::widgets::popup_vertical(screen, bell, screen.height() * 0.65 + 80.0, 6.0);
    let pos = egui::pos2(x, anchor_y);
    // Keep the notification center anchored to the bell; only the actionable
    // script menus get independent windows with their native move/collapse UI.
    let script_room = super::layout::work_area(ctx).intersect(screen);
    show_script_dialogs(ctx, p, icons, world, list, nui, env, bell, script_room, span.span(), &mut answers);
    let (shown, behind) = visible(&nui.center);
    let other_cards = behind > 0
        || shown.iter().any(|peek| {
            list.list
                .iter()
                .find(|n| n.id == peek.id)
                .is_none_or(|n| !floats_script_dialog(n, env.hidden))
        });
    let unroll = ctx.animate_bool_with_time_and_easing(
        egui::Id::unique("notification_center_unroll"),
        nui.open || other_cards,
        UNROLL,
        egui::emath::easing::cubic_out,
    );
    if unroll <= 0.0 {
        nui.center.panel = None;
        if moving {
            ctx.request_repaint();
        }
        return (answers, asks);
    }
    // the height it had last time it was fully out (a clip read back from the
    // panel itself would feed its own list's height)
    let height = Some(nui.center.unrolled_height)
        .filter(|h| *h > 1.0)
        .unwrap_or(screen.height() * 0.5);
    let area = egui::Area::new(egui::Id::unique("notification_center"))
        .fade_in(false)
        .order(egui::Order::Foreground)
        .pivot(if above { egui::Align2::LEFT_BOTTOM } else { egui::Align2::LEFT_TOP })
        .fixed_pos(pos)
        .constrain(false)
        .show(ctx, |ui| {
            // unroll from the bell: the panel is revealed from its top
            if unroll < 1.0 {
                let shown = (height * unroll).max(1.0);
                let top = if above { pos - Vec2::new(0.0, shown) } else { pos };
                let clip = Rect::from_min_size(top, Vec2::new(inner + PANEL_FRAME, shown));
                ui.set_clip_rect(clip.intersect(ui.clip_rect()));
                ui.multiply_opacity(unroll);
            }
            let panel = super::widgets::overlay(ui, p, egui::Margin::same(6), |ui| {
                ui.set_width(inner);
                ui.set_max_height((available - PANEL_FRAME).max(1.0));
                if nui.open {
                    full_list(ui, p, icons, world, list, hist, nui, env, dnd, &mut answers, &mut asks);
                } else {
                    rolled_out(ui, p, icons, world, list, nui, env, now, &mut answers);
                }
            })
            .response
            .rect;
            if unroll >= 1.0 {
                width_grip(ui, panel, base.span(), nui);
            }
        });
    nui.center.panel = Some(area.response.rect);
    if unroll >= 1.0 {
        nui.center.unrolled_height = area.response.rect.height();
    }
    // the rolled-out cards wait while the pointer is on them: say so beside
    if hovered && !nui.open && !nui.center.peek.is_empty() {
        egui::Area::new(egui::Id::unique("notification_center_paused"))
            .fade_in(false)
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(if above {
                pos + Vec2::new(-6.0, 4.0 - height)
            } else {
                pos + Vec2::new(-6.0, 4.0)
            })
            .interactable(false)
            .show(ctx, |ui| {
                super::widgets::overlay(ui, p, egui::Margin::symmetric(7, 3), |ui| {
                    ui.label(
                        RichText::new(aurora_i18n::tr!("ui-notifications-paused-hint"))
                            .size(11.0)
                            .color(p.muted),
                    );
                });
            });
    }
    if nui.open {
        // a click outside closes the list (not on the bell: it toggles itself)
        let out = ctx.input(|i| i.pointer.any_pressed())
            && ctx
                .pointer_interact_pos()
                .is_some_and(|q| !area.response.rect.contains(q) && !bell.contains(q));
        if out {
            nui.open = false;
        }
    }
    if moving || unroll < 1.0 {
        ctx.request_repaint();
    }
    (answers, asks)
}

/// The panel's span across the screen: `base` (the islands' column, or the
/// default width under the bell) widened to the left to the user's `wanted`
/// width, never narrower than `base` (0 or less: `base` itself), and kept
/// `inset` from the screen's sides; out of room on the left, it grows to the
/// right.
fn widened(base: Rangef, wanted: f32, screen: Rangef, inset: f32) -> Rangef {
    if !wanted.is_finite() || wanted <= base.span() {
        return base;
    }
    let room = (screen.span() - inset * 2.0).max(base.span());
    let width = wanted.min(room);
    let left = (base.max - width).max(screen.min + inset).min(base.min);
    let right = (left + width).min(screen.max - inset).max(base.max);
    Rangef::new(left, right)
}

/// The width a drag of the grip asks for: the panel's width this frame less
/// the pointer's move (to the left widens), 0 (the default) when it comes
/// back to `base` or below; the screen bounds it on the next frame
/// (`widened`), so a drag past the edge leaves no dead stretch on return.
fn dragged_width(panel: f32, delta: f32, base: f32) -> f32 {
    let width = panel - delta;
    if !width.is_finite() || width <= base + 0.5 { 0.0 } else { width }
}

/// The grip along the panel's left edge: dragged, the panel widens or
/// narrows back (saved when released, `NotifUi::width_committed`);
/// double-clicked, it takes its default width again. An Aurora addition:
/// the Legacy Viewer's notification well has a fixed width.
fn width_grip(ui: &mut egui::Ui, panel: Rect, base: f32, nui: &mut NotifUi) {
    let grip = Rect::from_min_max(
        egui::pos2(panel.left(), panel.top() + 6.0),
        egui::pos2(panel.left() + GRIP, panel.bottom() - 6.0),
    );
    let h = ui.interact(grip, egui::Id::unique("notification_center_width"), egui::Sense::click_and_drag());
    if h.hovered() || h.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if h.dragged() {
        nui.width = dragged_width(panel.width(), h.drag_delta().x, base);
    }
    if h.drag_stopped() {
        nui.width_committed = true;
    }
    if h.double_clicked() {
        nui.width = 0.0;
        nui.width_committed = true;
    }
}

/// A newly opened dialog starts as near the bell as the toolbar-free work
/// area permits. Existing dialog rectangles are obstacles, never moved.
fn script_dialog_position(room: Rect, bell: Rect, size: Vec2, occupied: &[Rect]) -> egui::Pos2 {
    let size = size.min(room.size()).max(Vec2::splat(1.0));
    let min = room.min;
    let max = (room.max - size).max(min);
    let preferred = (bell.center() - size * 0.5).clamp(min, max);
    let gap = 6.0;
    let mut xs = vec![preferred.x, min.x, max.x];
    let mut ys = vec![preferred.y, min.y, max.y];
    for r in occupied {
        xs.extend([r.left() - gap - size.x, r.right() + gap, r.left(), r.right() - size.x]);
        ys.extend([r.top() - gap - size.y, r.bottom() + gap, r.top(), r.bottom() - size.y]);
    }
    // When the room is crowded, try a short cascade too: expose title bars
    // rather than placing two new windows at the very same coordinates.
    for offset in [24.0, 48.0, 72.0] {
        xs.extend([preferred.x - offset, preferred.x + offset]);
        ys.extend([preferred.y - offset, preferred.y + offset]);
    }
    let mut best = preferred;
    let mut best_score = (f32::INFINITY, f32::INFINITY, f32::INFINITY);
    for y in ys {
        for &x in &xs {
            let at = egui::pos2(x, y).clamp(min, max);
            let rect = Rect::from_min_size(at, size);
            let header = Rect::from_min_size(at, egui::vec2(size.x, size.y.min(36.0)));
            let overlap = |a: Rect, b: Rect| {
                let r = a.intersect(b);
                r.width().max(0.0) * r.height().max(0.0)
            };
            let covered_headers = occupied
                .iter()
                .map(|&r| {
                    let old_header = Rect::from_min_size(r.min, egui::vec2(r.width(), r.height().min(36.0)));
                    overlap(header, r) + overlap(rect, old_header)
                })
                .sum::<f32>();
            let covered = occupied.iter().map(|&r| overlap(rect, r.expand(gap))).sum::<f32>();
            let distance = (at - preferred).length_sq();
            let score = (covered_headers, covered, distance);
            if score < best_score {
                best = at;
                best_score = score;
            }
        }
    }
    // Area's pivot is right/top; the candidates above are left/top.
    egui::pos2(best.x + size.x, best.y)
}

/// Estimate the first frame; on the following pass the actual measured
/// rectangle is used once, keeping the new window nearest the bell.
fn script_dialog_initial_height(ctx: &egui::Context, n: &Notification, width: f32) -> f32 {
    let sample: String = n.body.chars().take(1024).collect();
    let body = ctx
        .fonts_mut(|f| {
            f.layout(
                sample,
                egui::FontId::proportional(12.0),
                egui::Color32::PLACEHOLDER,
                (width - 64.0).max(1.0),
            )
            .size()
            .y
        })
        .min(300.0);
    48.0 + body + script_dialog_controls_height(&n.data)
}

/// The message may scroll, leaving space for the title and response rows.
fn script_dialog_controls_height(data: &Data) -> f32 {
    match data {
        Data::Dialog { buttons, .. } => 30.0 * buttons.len().div_ceil(3) as f32 + 58.0,
        Data::TextBox { .. } => 112.0,
        _ => 0.0,
    }
}

fn script_dialog_body_limit(data: &Data, height: f32) -> f32 {
    (height - 48.0 - script_dialog_controls_height(data)).clamp(1.0, 300.0)
}

/// Text-box prompts have an uncapped body. Keep them in the same auto-shrinking
/// scroll area even when they fit, so the measured viewport height cannot switch
/// the layout back to an overflowing card on the next frame.
fn script_dialog_scroll_card(data: &Data, minimized: bool, estimated: f32, measured: Option<f32>, room: f32) -> bool {
    !minimized && (matches!(data, Data::TextBox { .. }) || estimated > room || measured.is_some_and(|height| height > room))
}

/// Ordinary script menus and text boxes get their own local, movable floater.
/// Permission, URL, inventory and other notices keep their existing presentation.
/// In mouselook the original compact overlay remains available.
fn floats_script_dialog(n: &Notification, hidden: bool) -> bool {
    !hidden && matches!(n.data, Data::Dialog { .. } | Data::TextBox { .. })
}

/// Keep the usual dialog width for short messages; grow for the longest
/// text line, but keep a modest cap and let the existing body wrap beyond it.
fn script_dialog_auto_width(ctx: &egui::Context, base: f32, text: &str, room: f32) -> f32 {
    let room = room.max(1.0);
    let base = base.max(250.0).min(room);
    let cap = base.max(560.0).min(room);
    let sample: String = text.chars().take(1024).collect();
    let text_width = ctx.fonts_mut(|f| {
        f.layout_no_wrap(sample, egui::FontId::proportional(12.0), egui::Color32::PLACEHOLDER)
            .size()
            .x
    });
    (text_width + 64.0).clamp(base, cap)
}
/// The opened script dialogs have the usual viewer window controls; collapsing
/// or moving them is presentation only and never sends an answer to the script.
#[allow(clippy::too_many_arguments)]
fn show_script_dialogs(
    ctx: &egui::Context,
    p: &Palette,
    icons: &Icons,
    world: &World,
    list: &mut Notifications,
    nui: &mut NotifUi,
    env: &mut ToastEnv<'_>,
    bell: Rect,
    room: Rect,
    width: f32,
    answers: &mut Vec<(u64, Response)>,
) {
    nui.center.script_floater_ids.retain(|id| list.list.iter().any(|n| n.id == *id));
    if env.hidden || nui.open {
        return;
    }
    let (shown, _) = visible(&nui.center);
    let mut occupied: Vec<(u64, Rect)> = shown
        .iter()
        .filter(|peek| nui.center.script_floater_ids.contains(&peek.id))
        .filter_map(|peek| {
            let id = egui::Id::unique(format!("script_dialog_{}", peek.id));
            ctx.memory(|m| m.area_rect(id)).map(|rect| (peek.id, rect))
        })
        .collect();
    // If an ordinary notification is already visible, do not place a
    // new script dialog on its panel. Never relocate the existing panel.
    if let Some(panel) = nui.center.panel {
        occupied.push((u64::MAX, panel));
    }
    for peek in shown.iter().rev() {
        let Some(n) = list.list.iter_mut().find(|n| n.id == peek.id && floats_script_dialog(n, false)) else {
            continue;
        };
        let id = egui::Id::unique(format!("script_dialog_{}", n.id));
        let local_width = script_dialog_auto_width(ctx, width, &world.notification_body(n), room.width());
        let fresh = nui.center.script_floater_ids.insert(n.id);
        let pending = ctx.data_mut(|d| d.get_temp::<bool>(id.with("initial_place"))).unwrap_or(false);
        let place = fresh || (pending && !ctx.input(|i| i.pointer.primary_down()));
        let full_height = script_dialog_initial_height(ctx, n, local_width);
        let body_limit = script_dialog_body_limit(&n.data, room.height());
        let estimated = egui::vec2(local_width, full_height.min(room.height()));
        let size = if pending && !fresh {
            ctx.memory(|m| m.area_rect(id))
                .filter(|r| r.width() > 0.0 && r.height() > 0.0)
                .map_or(estimated, |r| r.size())
        } else {
            estimated
        };
        let obstacles: Vec<Rect> = occupied.iter().filter(|(other, _)| *other != n.id).map(|(_, r)| *r).collect();
        let default_pos = script_dialog_position(room, bell, size, &obstacles);
        let mut minimized = if fresh {
            false
        } else {
            ctx.data_mut(|d| d.get_temp::<bool>(id.with("minimized"))).unwrap_or(false)
        };
        let mut area = egui::Area::new(id)
            .order(egui::Order::Foreground)
            .fade_in(false)
            .movable(true)
            .pivot(egui::Align2::RIGHT_TOP)
            .default_pos(default_pos)
            .constrain(true)
            .constrain_to(room);
        if place {
            area = area.current_pos(default_pos);
        }
        let shown = area.show(ctx, |ui| {
            let overlay = super::widgets::overlay(ui, p, egui::Margin::same(6), |ui| {
                ui.set_width((local_width - PANEL_FRAME).max(1.0));
                ui.spacing_mut().item_spacing.y = super::notifications::CARD_ROW_SPACING;
                if cards::close_script_prompt(ui.ctx(), n, true) {
                    return Some(Response::Dismiss);
                }
                // On an extremely short work area the controls themselves
                // may not fit. Give the whole card a bounded scroll area as
                // a fallback, rather than clipping inaccessible buttons.
                let scroll_card = script_dialog_scroll_card(
                    &n.data,
                    minimized,
                    full_height,
                    ctx.memory(|m| m.area_rect(id)).map(|r| r.height()),
                    room.height(),
                );
                let mut draw = |ui: &mut egui::Ui| {
                    let inner = ui.scope(|ui| {
                        cards::movable_script_card(
                            ui,
                            p,
                            icons,
                            world,
                            env.images,
                            env.emoji,
                            &mut nui.wanted_images,
                            n,
                            &mut minimized,
                            body_limit,
                        )
                    });
                    cards::script_prompt_drawn(ui, n, inner.response.rect);
                    if !n.read {
                        let r = inner.response.rect;
                        ui.painter().rect_filled(
                            Rect::from_min_max(r.left_top(), egui::pos2(r.left() + 2.0, r.bottom())),
                            0.0,
                            p.violet,
                        );
                    }
                    inner.inner
                };
                if scroll_card {
                    // The Area starts with its last measured size. Supply the
                    // current room as the parent's height limit too, otherwise
                    // the scroll viewport cannot grow again after a resize.
                    let content_height = (room.height() - PANEL_FRAME).max(1.0);
                    ui.set_max_height(content_height);
                    crate::ui::scroll_area::ScrollArea::vertical()
                        .id_salt(id.with("short_room"))
                        .max_height(content_height)
                        .show(ui, draw)
                        .inner
                } else {
                    draw(ui)
                }
            });
            overlay.inner
        });
        ctx.data_mut(|d| {
            d.insert_temp(id.with("minimized"), minimized);
            // Keep the measured placement pending through a drag elsewhere,
            // but never move a dialog back after the resident dragged it.
            d.insert_temp(id.with("initial_place"), fresh || (pending && !place && !shown.response.dragged()));
        });
        occupied.retain(|(other, _)| *other != n.id);
        occupied.push((n.id, shown.response.rect));
        if let Some(response) = shown.inner {
            answers.push((n.id, response));
        }
    }
}

/// The new cards under the bell, each with its time left, folding away.
#[allow(clippy::too_many_arguments)]
fn rolled_out(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    world: &World,
    list: &mut Notifications,
    nui: &mut NotifUi,
    env: &mut ToastEnv<'_>,
    now: f64,
    answers: &mut Vec<(u64, Response)>,
) {
    // ToastGap, as between the Legacy toasts
    ui.spacing_mut().item_spacing.y = env.toast_gap;
    let (shown, behind) = visible(&nui.center);
    // newest on top
    for peek in shown.iter().rev() {
        let Some(n) = list.list.iter_mut().find(|n| n.id == peek.id) else {
            continue;
        };
        if floats_script_dialog(n, env.hidden) {
            continue;
        }
        let fold = peek.folding.map_or(0.0, |t| (((now - t) / FOLD) as f32).clamp(0.0, 1.0));
        let full_h = nui.center.heights.get(&peek.id).copied().unwrap_or(0.0);
        let keep = 1.0 - fold;
        let top = ui.cursor().min;
        let width = nui.center.inner_width;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(top, Vec2::new(width, 4000.0))));
        // the card keeps its own row spacing; ToastGap stands between cards
        child.spacing_mut().item_spacing.y = super::notifications::CARD_ROW_SPACING;
        if fold > 0.0 {
            child.set_clip_rect(Rect::from_min_size(top, Vec2::new(width + 12.0, full_h * keep)).intersect(ui.clip_rect()));
            child.multiply_opacity(keep);
        }
        let r = center_card(
            &mut child,
            p,
            icons,
            world,
            env,
            &mut nui.wanted_pics,
            &mut nui.wanted_images,
            n,
            true,
        );
        let card = child.min_rect();
        nui.center.heights.insert(peek.id, card.height());
        // the time left, a fine violet bar along the card's bottom
        if peek.folding.is_none() && !peek.pinned {
            let frac = (peek.left / peek.total).clamp(0.0, 1.0) as f32;
            let bar = Rect::from_min_size(egui::pos2(card.left(), card.bottom() - 2.0), Vec2::new(card.width() * frac, 2.0));
            child.painter().rect_filled(bar, 0.0, p.violet_light.gamma_multiply(0.55));
        }
        let used = if fold > 0.0 { full_h * keep } else { card.height() };
        ui.advance_cursor_after_rect(Rect::from_min_size(top, Vec2::new(card.width(), used)));
        if let Some(r) = r {
            answers.push((peek.id, r));
        }
    }
    if cards::more_link_shows(behind, env.hidden) {
        let more = ui
            .add(
                egui::Label::new(
                    RichText::new(aurora_i18n::tr!("ui-notifications-more", count = behind))
                        .size(12.0)
                        .strong()
                        .color(p.violet_light),
                )
                .sense(egui::Sense::click()),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if more.clicked() {
            nui.open = true;
        }
    }
}

/// The full list: "To do" and "History" tabs, "Mark all read", the paused
/// bell's banner.
#[allow(clippy::too_many_arguments)]
fn full_list(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    world: &World,
    list: &mut Notifications,
    hist: &mut History,
    nui: &mut NotifUi,
    env: &mut ToastEnv<'_>,
    dnd: bool,
    answers: &mut Vec<(u64, Response)>,
    asks: &mut Vec<Ask>,
) {
    ui.horizontal(|ui| {
        if let Some(t) = icons.get("bell-filled") {
            ui.add(egui::Image::new(t).tint(p.violet_light).fit_to_exact_size(Vec2::splat(14.0)));
        }
        ui.label(
            RichText::new(aurora_i18n::tr!("ui-notifications-notifications"))
                .size(13.0)
                .strong()
                .color(p.ink),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let any = list.listed().any(|n| !n.interactive() || !n.read);
            if ui
                .add_enabled(
                    any,
                    egui::Button::new(
                        RichText::new(aurora_i18n::tr!("ui-notifications-mark-all-read"))
                            .size(11.5)
                            .color(p.muted),
                    )
                    .frame(false),
                )
                .on_hover_text(aurora_i18n::tr!("ui-notifications-mark-all-read-tip"))
                .clicked()
            {
                list.read_all();
            }
        });
    });
    if dnd {
        ui.add_space(2.0);
        egui::Frame::new()
            .fill(p.danger.gamma_multiply(0.12))
            .corner_radius(ui.visuals().widgets.inactive.corner_radius)
            .inner_margin(egui::Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                const MOON: f32 = 12.0;
                // the text wraps before "Turn off"
                let off_w = ui
                    .painter()
                    .layout_no_wrap(
                        aurora_i18n::tr!("ui-notifications-dnd-off").to_owned(),
                        egui::FontId::proportional(11.5),
                        p.ink,
                    )
                    .size()
                    .x;
                let text_w = (ui.available_width() - MOON - ui.spacing().item_spacing.x - off_w - 12.0).max(40.0);
                let text = egui::WidgetText::from(
                    RichText::new(aurora_i18n::tr!("ui-notifications-dnd-banner"))
                        .size(11.5)
                        .strong()
                        .color(p.danger),
                )
                .into_galley(ui, Some(egui::TextWrapMode::Wrap), text_w, egui::TextStyle::Body);
                // one row as tall as the text, the moon, the text and "Turn off"
                // centred on it: in a zero-height `allocate_ui` egui started the
                // text on the row's middle line, half a row below the others
                let row_h = text.size().y.max(ui.spacing().interact_size.y);
                let row = Vec2::new(ui.available_width(), row_h);
                ui.allocate_ui_with_layout(row, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if let Some(t) = icons.get("moon-filled") {
                        ui.add(egui::Image::new(t).tint(p.danger).fit_to_exact_size(Vec2::splat(MOON)));
                    }
                    ui.add(egui::Label::new(text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let off = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(aurora_i18n::tr!("ui-notifications-dnd-off"))
                                        .size(11.5)
                                        .strong()
                                        .color(p.ink),
                                )
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if off.clicked() {
                            asks.push(Ask::EndDnd);
                        }
                    });
                });
            });
    }
    ui.add_space(4.0);
    tabs(ui, p, &mut nui.center.tab);
    ui.add_space(4.0);
    let max_h = (ui.ctx().content_rect().height() * 0.65).min(ui.available_height().max(0.0));
    match nui.center.tab {
        Tab::ToDo => {
            if list.listed().next().is_none() {
                empty(ui, p, aurora_i18n::tr!("ui-notifications-nothing-to-do"));
                return;
            }
            crate::ui::scroll_area::ScrollArea::vertical()
                .max_height(max_h)
                .min_scrolled_height(max_h)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    // the region restart pinned at the top, then newest first
                    let pinned = |n: &Notification| matches!(n.data, Data::RegionRestart);
                    for first in [true, false] {
                        for n in list.list.iter_mut().rev().filter(|n| !n.transient && pinned(n) == first) {
                            if let Some(r) = center_card(ui, p, icons, world, env, &mut nui.wanted_pics, &mut nui.wanted_images, n, false) {
                                answers.push((n.id, r));
                            }
                        }
                    }
                });
        }
        Tab::History => history_list(ui, p, icons, world, hist, &mut nui.center.query, max_h, asks, &nui.privacy),
    }
}

/// The "To do" / "History" tabs of a list (Aurora's center and Firestorm's
/// well); returns whether the history is shown.
pub(super) fn tabs(ui: &mut egui::Ui, p: &Palette, tab: &mut Tab) -> bool {
    let options = [
        (aurora_i18n::tr!("ui-notifications-to-do"), false),
        (aurora_i18n::tr!("ui-notifications-history"), false),
    ];
    let mut i = usize::from(*tab == Tab::History);
    if super::widgets::segmented(ui, p, &mut i, &options) {
        *tab = if i == 1 { Tab::History } else { Tab::ToDo };
    }
    *tab == Tab::History
}

/// The history with its search, by day, and the action left on each entry
/// (shared by both styles).
#[allow(clippy::too_many_arguments)]
pub(super) fn history_list(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    world: &World,
    hist: &mut History,
    query: &mut String,
    max_h: f32,
    asks: &mut Vec<Ask>,
    privacy: &crate::world::rlva::privacy::TextFilter,
) {
    // laid out from the right: the button takes the width of its label in
    // every language ("Effacer l'historique"), the search field the rest; one
    // row high, or Align::Center would centre it in the panel's height
    let row = Vec2::new(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui
            .add_enabled(
                !hist.is_empty(),
                egui::Button::new(
                    RichText::new(aurora_i18n::tr!("ui-notifications-clear-history"))
                        .size(11.5)
                        .color(p.muted),
                )
                .frame(false),
            )
            .clicked()
        {
            hist.clear();
        }
        {
            let width = ui.available_width();
            crate::ui::widgets::search_text_edit(ui, p, query, |edit| {
                edit.hint_text(aurora_i18n::tr!("ui-notifications-search-history"))
                    .desired_width(width)
            })
        };
    });
    ui.add_space(4.0);
    let query = query.trim().to_lowercase();
    let found: Vec<(usize, Entry)> = history::search(hist, "")
        .into_iter()
        .filter_map(|(i, e)| {
            let mut e = e.clone();
            hide_teleport_history_location(&mut e, world.rlva.has("showloc"));
            // the kinds that name their resident keep its name under
            // `@shownames` (`Kind::names`), and the bodies shown as written
            // stay as written (`Kind::text`); a script's prompt stays as
            // received, its owner's name included (`Kind::as_received`)
            let kind = Kind::of_look(e.look);
            let text = entry_text(&e);
            let privacy = if world.rlva.enabled() {
                world.rlva_filter_in(text.names)
            } else {
                privacy
            };
            if !kind.as_received() {
                privacy.redact_notice(
                    &world.social.avatar_names,
                    &mut e.title,
                    text.rewritten.then_some(&mut e.body),
                    &mut e.name_links,
                );
            }
            (query.is_empty() || e.title.to_lowercase().contains(&query) || e.body.to_lowercase().contains(&query)).then_some((i, e))
        })
        .collect();
    if found.is_empty() {
        empty(ui, p, aurora_i18n::tr!("ui-notifications-history-empty"));
        return;
    }
    let today = history::now_secs();
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("notification_history")
        .max_height(max_h)
        .min_scrolled_height(max_h)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let mut last_day = None;
            for (index, e) in found {
                let day = day_label(e.time, today);
                if last_day.as_ref() != Some(&day) {
                    ui.label(RichText::new(day.ui_upper()).size(10.5).strong().color(p.muted_dim));
                    last_day = Some(day);
                }
                if let Some(follow) = history_card(ui, p, icons, world, &e) {
                    if follow == Follow::Restore {
                        if let Some(e) = hist.take(index) {
                            asks.push(Ask::Follow(e));
                        }
                    } else {
                        asks.push(Ask::Follow(e));
                    }
                }
            }
        });
}

/// A card of the center; unread, it has the violet edge.
fn center_card(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    world: &World,
    env: &mut ToastEnv<'_>,
    wanted: &mut std::collections::HashSet<uuid::Uuid>,
    wanted_images: &mut std::collections::HashSet<uuid::Uuid>,
    n: &mut Notification,
    window: bool,
) -> Option<Response> {
    if super::notifications::close_script_prompt(ui.ctx(), n, window) {
        return Some(Response::Dismiss);
    }
    if matches!(n.data, Data::RegionRestart)
        && let Some(info) = &env.restart
    {
        return super::region_restart::bell_card(ui, p, info);
    }
    let read = n.read;
    let inner = ui.scope(|ui| {
        if matches!(n.data, Data::Message { .. }) {
            cards::person_card(ui, p, icons, world, env, wanted, n, false)
        } else {
            cards::card(ui, p, icons, world, env.images, env.emoji, wanted_images, n, false, true)
        }
    });
    if window {
        super::notifications::script_prompt_drawn(ui, n, inner.response.rect);
    }
    // a new version of Aurora: the aurora's edge, read or not
    if matches!(n.data, Data::Update { .. }) {
        aurora::paint_edge(ui, p, inner.response.rect);
    } else if !read {
        let r = inner.response.rect;
        ui.painter().rect_filled(
            Rect::from_min_max(r.left_top(), egui::pos2(r.left() + 2.0, r.bottom())),
            0.0,
            p.violet,
        );
    }
    inner.inner
}

/// The nearby chat lines over the chat bar (`ui::chat::toasts`), when
/// they show: the friends' toasts stack above them.
fn chat_lines(ctx: &egui::Context) -> Option<Rect> {
    let layer = egui::LayerId::new(egui::Order::Background, egui::Id::unique("chat_toasts"));
    ctx.memory(|m| m.areas().is_visible(&layer).then(|| m.area_rect(layer.id)).flatten())
}

/// The friends' online / offline toasts at their place in the room the
/// bars leave (`presence`); clicking one opens an IM. At the top right with
/// the islands they take the center's width under the system and bell
/// islands (`column`), their text cut short if it does not fit.
#[allow(clippy::too_many_arguments)]
fn presence_toasts(
    ctx: &egui::Context,
    p: &Palette,
    list: &Notifications,
    nui: &mut NotifUi,
    env: &mut ToastEnv<'_>,
    column: Option<Rect>,
    now: f64,
    answers: &mut Vec<(u64, Response)>,
) {
    let shown: Vec<(u64, f64)> = nui.center.presence.iter().filter_map(|t| Some((t.id, t.shown?))).collect();
    if shown.is_empty() || env.hidden {
        return;
    }
    let mut room = presence::room(super::layout::work_area(ctx), env.classic_bars);
    let fixed = column.filter(|_| env.presence_at == PresencePosition::TopRight);
    if let Some(c) = fixed {
        room.max.x = c.right();
    }
    let sizes: Vec<(Vec2, bool)> = shown
        .iter()
        .map(|(id, _)| {
            let (size, measured) = presence::size_of(&nui.center.presence_sizes, *id);
            (fixed.map_or(size, |c| Vec2::new(c.width(), size.y)), measured)
        })
        .collect();
    let avoid: Vec<Rect> = chat_lines(ctx).into_iter().collect();
    let only: Vec<Vec2> = sizes.iter().map(|(s, _)| *s).collect();
    let rects = presence::stack(room, env.presence_at, &only, &avoid, env.toast_gap);
    let Some(min) = rects.iter().flatten().map(|r| r.min).reduce(|a, b| a.min(b)) else {
        return;
    };
    egui::Area::new(egui::Id::unique("notification_presence"))
        .fade_in(false)
        .order(egui::Order::Foreground)
        .fixed_pos(min)
        .constrain(false)
        .show(ctx, |ui| {
            for (((id, since), rect), (_, measured)) in shown.into_iter().zip(rects).zip(sizes) {
                let (Some(rect), Some(n)) = (rect, list.list.iter().find(|n| n.id == id)) else {
                    continue;
                };
                let Data::Presence { who, online } = n.data else {
                    continue;
                };
                let fade = ((now - since - PRESENCE) / PRESENCE_FADE).clamp(0.0, 1.0) as f32;
                let mut name_hover = None;
                let frame = ui
                    .scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                        // laid out with a guess on its first frame: unseen, measured
                        if !measured {
                            ui.set_invisible();
                        }
                        ui.multiply_opacity(1.0 - fade);
                        super::widgets::overlay(ui, p, egui::Margin::symmetric(12, 8), |ui| {
                            if fixed.is_some() {
                                ui.set_width(ui.available_width());
                            }
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 9.0;
                                let (pic, _) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::hover());
                                nui.wanted_pics.insert(who);
                                // the initials of the name, not of the notice's quote
                                let name = n.title.trim_start_matches(['\'', '"']);
                                super::widgets::avatar_disc(ui, p, pic, env.pics.get(&who), name, false);
                                let status = if online {
                                    super::presence::Status::Online
                                } else {
                                    super::presence::Status::Offline
                                };
                                super::presence::paint_dot(ui.painter(), p, pic, status, p.panel);
                                name_hover = cards::text::show(ui, p, &n.title, &n.name_links, 12.5, p.ink, true, false, n.kind.names());
                            });
                        })
                        .response
                        .rect
                    })
                    .inner;
                nui.center.presence_sizes.insert(id, frame.size());
                if !measured {
                    continue;
                }
                let click = ui.interact(frame, egui::Id::unique(("notification_presence", id)), egui::Sense::click());
                if name_hover.is_some() {
                    let click = click
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(aurora_i18n::tr!("common-view-profile"));
                    if click.clicked()
                        && let Some(target) = name_hover
                    {
                        cards::text::open(ctx, n.kind.names(), target);
                    }
                    continue;
                }
                if n.opens() {
                    let click = click
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(aurora_i18n::tr!("ui-notifications-send-im"));
                    if click.clicked() {
                        answers.push((id, Response::Open));
                    }
                }
            }
        });
}

fn empty(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.add_space(12.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(text).size(12.0).color(p.muted_dim));
    });
    ui.add_space(12.0);
}

fn at(secs: u64) -> std::time::SystemTime {
    std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)
}

/// "Today", "Yesterday" or the date of a history entry, in Second Life time
/// like the days of the conversations.
pub fn day_label(time: u64, now: u64) -> String {
    let day = |t: u64| {
        let s = Slt::of(at(t));
        (s.year, s.month, s.day)
    };
    let d = day(time);
    if d == day(now) {
        aurora_i18n::tr!("ui-chat-today").to_owned()
    } else if d == day(now.saturating_sub(86_400)) {
        aurora_i18n::tr!("ui-chat-yesterday").to_owned()
    } else {
        let month = crate::ui::land::months()[(d.1.clamp(1, 12) - 1) as usize];
        aurora_i18n::tr!(
            "ui-chat-day",
            day = d.2.to_string(),
            month = month.to_string(),
            year = d.0.to_string()
        )
        .to_owned()
    }
}

fn outcome_label(o: Outcome) -> &'static str {
    match o {
        Outcome::Answered => aurora_i18n::tr!("ui-notifications-outcome-answered"),
        Outcome::Declined => aurora_i18n::tr!("ui-notifications-outcome-declined"),
        Outcome::Kept => aurora_i18n::tr!("ui-notifications-outcome-kept"),
        Outcome::Ignored => aurora_i18n::tr!("ui-notifications-outcome-ignored"),
        Outcome::Read => aurora_i18n::tr!("ui-notifications-outcome-read"),
    }
}

fn follow_label(f: &Follow) -> Option<&'static str> {
    Some(match f {
        Follow::None => return None,
        Follow::Conversation(_) => aurora_i18n::tr!("ui-notifications-open-conversation"),
        Follow::Place(_) => aurora_i18n::tr!("ui-notifications-show-place"),
        Follow::Inventory(_) => aurora_i18n::tr!("ui-notifications-show-in-inventory"),
        Follow::Restore => aurora_i18n::tr!("ui-notifications-restore"),
    })
}

/// How an entry of the history shows its text under `@shownames` and
/// `@showloc`: as the kind of its notice did (`Kind::text`), or naming
/// everyone when the notice named its resident (`Entry::named`).
fn entry_text(e: &Entry) -> crate::world::names::TextScope {
    if e.named {
        crate::world::names::NameScope::Roster.into()
    } else {
        Kind::of_look(e.look).text()
    }
}

/// History can predate the current restriction or come from an earlier
/// session. Filter the displayed copy before search, including its action.
fn hide_teleport_history_location(entry: &mut Entry, showloc: bool) {
    if showloc && entry.look == crate::world::notification_history::Look::Teleport {
        entry.body = aurora_i18n::tr!("rlva-hidden-generic").into();
        if !matches!(entry.follow, Follow::Conversation(_)) {
            entry.follow = Follow::None;
        }
    }
}

/// A greyed card of the history: its state, and the useful action left.
fn history_card(ui: &mut egui::Ui, p: &Palette, icons: &Icons, world: &World, e: &Entry) -> Option<Follow> {
    let mut out = None;
    let (icon, accent) = cards::look_style(p, e.look);
    egui::Frame::new()
        .fill(p.field.gamma_multiply(0.8))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.multiply_opacity(0.75);
            ui.horizontal_top(|ui| {
                if let Some(t) = icons.get(icon) {
                    ui.add(egui::Image::new(t).tint(accent).fit_to_exact_size(Vec2::splat(16.0)));
                }
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        // keep room for the time
                        let time = hhmm(e.time);
                        let w = (ui.available_width() - 12.0 - cards::time_width(ui, &time)).max(40.0);
                        ui.allocate_ui(Vec2::new(w, 18.0), |ui| {
                            cards::text::show(ui, p, &e.title, &e.name_links, 12.5, p.ink, true, true, entry_text(e).names);
                        });
                        ui.label(RichText::new(time).size(10.5).color(p.muted_dim));
                    });
                    if !e.body.is_empty() {
                        super::chat::text_with_links(ui, p, world, entry_text(e), &e.body, &e.name_links, 12.0, p.muted);
                    }
                    ui.horizontal(|ui| {
                        egui::Frame::new()
                            .fill(p.raised)
                            .corner_radius(ui.visuals().window_corner_radius)
                            .inner_margin(egui::Margin::symmetric(7, 1))
                            .show(ui, |ui| {
                                ui.label(RichText::new(outcome_label(e.outcome)).size(10.5).strong().color(p.muted));
                            });
                        if let Some(label) = follow_label(&e.follow) {
                            let link = ui
                                .add(
                                    egui::Label::new(RichText::new(label).size(11.0).strong().color(p.violet_light))
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if link.clicked() {
                                out = Some(e.follow.clone());
                            }
                        }
                    });
                });
            });
        });
    out
}

fn hhmm(secs: u64) -> String {
    super::chat::hhmm(at(secs))
}

pub mod aurora;
pub mod presence;

#[cfg(test)]
pub(super) mod tests;
