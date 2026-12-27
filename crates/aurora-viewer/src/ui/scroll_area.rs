// `ScrollArea::show_rows` is adapted from egui's own (`containers/scroll_area.rs`,
// egui 0.37), MIT OR Apache-2.0, used here under MIT
// (https://github.com/emilk/egui):
//
// Copyright (c) 2018-2021 Emil Ernerfeldt
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

//! Aurora's scroll area: egui's `ScrollArea`, with the scroll bars of
//! Preferences › Accessibility › Scrolling (`crate::scroll_bars`) drawn and
//! driven here, on stock egui.
//!
//! egui keeps the layout, the wheel, the keyboard and `scroll_to_*`. Its own
//! bar still takes its strip beside the content, but it only senses the
//! hover (`ScrollSource::scroll_bar` off) and is painted in transparent
//! colours. On that strip this module puts a bar of its own:
//!
//! - the width and the high-visibility look, arrow buttons at the ends;
//! - a press on the track moves a page, gliding, again while held, until the
//!   handle reaches the pointer;
//! - a steady drag: the scroll range is kept from the press, so a list that
//!   grows or measures its rows during the drag (chat, an inventory still
//!   loading) does not slide under the pointer;
//! - Shift for a slower drag;
//! - middle-click auto-scroll, in the window in front only.
//!
//! It moves the list through egui's public offset, before the content is
//! laid out (no frame of delay). An offset set that way alone leaves egui
//! thinking a list stuck to its bottom (chat) still is, and it would snap
//! back: so the offset is set a hair past the target and an explicit scroll
//! in the same pass brings it there, which egui counts as a scroll by the
//! user. A press that ends the auto-scroll is taken out of the input before
//! egui sees it (`Plugin::input_hook`): it clicks nothing.
//!
//! Every window's scroll areas go through this type; `ui/theme_guard.rs`
//! keeps egui's from coming back. The areas egui makes itself (menus, the
//! combo box lists not shown with `widgets::ChoiceList`) keep egui's bar, at
//! the width and in the colours of `scroll_bars::style`.

use crate::scroll_bars::{LINE, Look, ScrollBars};
use egui::scroll_area::{ScrollAreaOutput, ScrollBarVisibility, ScrollSource, State};
use egui::{Id, IdSalt, Pos2, Rangef, Rect, Sense, Ui, Vec2, Vec2b};
use std::ops::Range;

/// Delay before a held press on the track or an arrow button repeats.
const REPEAT_DELAY: f64 = 0.35;

/// Time between two repeats of a held press.
const REPEAT_INTERVAL: f64 = 0.06;

/// A Shift drag moves at most this share of what a plain drag moves per
/// point (and at most a line).
const FINE_DRAG_SHARE: f32 = 0.25;

/// Space between an arrow button and the track.
const ARROW_GAP: f32 = 2.0;

/// Points of pointer distance from where the auto-scroll started before it
/// moves.
const AUTOSCROLL_DEAD_ZONE: f32 = 10.0;

/// How far past its target the offset is set, for the explicit scroll of
/// the same pass to bring it back (see the module comment).
const NUDGE: f32 = 0.01;
/// A scroll past any end, which egui clamps to the end of the content.
const PAST_THE_END: f32 = 1.0e6;

/// The scroll bars of a context, set by `install` from the theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub bars: ScrollBars,
    /// The high-visibility look, when it is chosen.
    pub look: Option<Look>,
}

fn config_id() -> Id {
    Id::unique("aurora scroll bars")
}

/// The scroll bars of every `ScrollArea` drawn in `ctx` from now on.
/// `Theme::apply` calls it.
pub fn install(ctx: &egui::Context, config: Config) {
    ctx.data_mut(|d| d.insert_temp(config_id(), config));
    // (once per context: egui keeps the first of a type)
    ctx.add_plugin(Plugin);
}

fn config(ctx: &egui::Context) -> Option<Config> {
    ctx.data(|d| d.get_temp::<Config>(config_id()))
}

/// egui's `ScrollArea`, with Aurora's scroll bars. The same builder.
#[must_use = "call show, show_rows or show_viewport"]
pub struct ScrollArea {
    inner: egui::ScrollArea,
    enabled: Vec2b,
    salt: Option<IdSalt>,
    source: ScrollSource,
    /// The offset the caller set on that axis for this pass.
    offset_set: [Option<f32>; 2],
}

impl ScrollArea {
    pub fn new(direction_enabled: impl Into<Vec2b>) -> Self {
        let enabled = direction_enabled.into();
        Self {
            inner: egui::ScrollArea::new(enabled),
            enabled,
            salt: None,
            source: ScrollSource::default(),
            offset_set: [None; 2],
        }
    }

    pub fn vertical() -> Self {
        Self::new([false, true])
    }

    pub fn horizontal() -> Self {
        Self::new([true, false])
    }

    pub fn both() -> Self {
        Self::new([true, true])
    }

    pub fn max_width(mut self, max_width: f32) -> Self {
        self.inner = self.inner.max_width(max_width);
        self
    }

    pub fn max_height(mut self, max_height: f32) -> Self {
        self.inner = self.inner.max_height(max_height);
        self
    }

    pub fn min_scrolled_width(mut self, min_scrolled_width: f32) -> Self {
        self.inner = self.inner.min_scrolled_width(min_scrolled_width);
        self
    }

    pub fn min_scrolled_height(mut self, min_scrolled_height: f32) -> Self {
        self.inner = self.inner.min_scrolled_height(min_scrolled_height);
        self
    }

    pub fn scroll_bar_visibility(mut self, visibility: ScrollBarVisibility) -> Self {
        self.inner = self.inner.scroll_bar_visibility(visibility);
        self
    }

    pub fn id_salt(mut self, id_salt: impl egui::AsIdSalt) -> Self {
        // egui keeps `IdSalt::new` of the salt: the same here, for its id
        self.salt = Some(IdSalt::new(&id_salt));
        self.inner = self.inner.id_salt(id_salt);
        self
    }

    pub fn scroll_offset(mut self, offset: Vec2) -> Self {
        self.offset_set = [Some(offset.x), Some(offset.y)];
        self.inner = self.inner.scroll_offset(offset);
        self
    }

    pub fn vertical_scroll_offset(mut self, offset: f32) -> Self {
        self.offset_set[1] = Some(offset);
        self.inner = self.inner.vertical_scroll_offset(offset);
        self
    }

    pub fn horizontal_scroll_offset(mut self, offset: f32) -> Self {
        self.offset_set[0] = Some(offset);
        self.inner = self.inner.horizontal_scroll_offset(offset);
        self
    }

    pub fn scroll_source(mut self, source: ScrollSource) -> Self {
        self.source = source;
        self.inner = self.inner.scroll_source(source);
        self
    }

    pub fn auto_shrink(mut self, auto_shrink: impl Into<Vec2b>) -> Self {
        self.inner = self.inner.auto_shrink(auto_shrink);
        self
    }

    pub fn animated(mut self, animated: bool) -> Self {
        self.inner = self.inner.animated(animated);
        self
    }

    pub fn stick_to_bottom(mut self, stick: bool) -> Self {
        self.inner = self.inner.stick_to_bottom(stick);
        self
    }

    pub fn show<R>(self, ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> ScrollAreaOutput<R> {
        self.show_viewport(ui, |ui, _| add_contents(ui))
    }

    /// Only the rows in view are drawn. Adapted from egui 0.37's
    /// `ScrollArea::show_rows` (notice at the top of this file), which does
    /// not say how wide the view is (`fit_view`).
    pub fn show_rows<R>(
        self,
        ui: &mut Ui,
        row_height_sans_spacing: f32,
        total_rows: usize,
        add_contents: impl FnOnce(&mut Ui, Range<usize>) -> R,
    ) -> ScrollAreaOutput<R> {
        let gap = ui.spacing().item_spacing.y;
        let step = row_height_sans_spacing + gap;
        self.show_viewport(ui, |ui, viewport| {
            ui.set_height((step * total_rows as f32 - gap).max(0.0));
            let mut first = (viewport.min.y / step).floor() as usize;
            let mut end = (viewport.max.y / step).ceil() as usize + 1;
            if end > total_rows {
                // past the end (the list got shorter): the last rows
                first = total_rows.saturating_sub(end.saturating_sub(first));
                end = total_rows;
            }
            let top = ui.max_rect().top();
            let rows = Rect::from_x_y_ranges(ui.max_rect().x_range(), top + first as f32 * step..=top + end as f32 * step);
            ui.scope_builder(egui::UiBuilder::new().max_rect(rows), |ui| {
                // (a row keeps its id while the list scrolls)
                ui.skip_ahead_auto_ids(first);
                add_contents(ui, first..end)
            })
            .inner
        })
    }

    pub fn show_viewport<R>(self, ui: &mut Ui, add_contents: impl FnOnce(&mut Ui, Rect) -> R) -> ScrollAreaOutput<R> {
        let enabled = self.enabled;
        let (inner, prepared) = self.prepare(ui);
        let Some(prepared) = prepared else {
            return inner.show_viewport(ui, |ui, viewport| {
                fit_view(ui, viewport.size(), enabled);
                add_contents(ui, viewport)
            });
        };
        let out = inner.show_viewport(ui, |ui, viewport| {
            prepared.enter(ui);
            fit_view(ui, viewport.size(), enabled);
            let inner = add_contents(ui, viewport);
            prepared.leave(ui);
            inner
        });
        prepared.finish(ui, &out);
        out
    }

    /// egui's area for this pass, and what Aurora's bar does around it
    /// (none without `install`: egui's bar then).
    fn prepare(self, ui: &mut Ui) -> (egui::ScrollArea, Option<Prepared>) {
        let Some(config) = config(ui.ctx()) else {
            return (self.inner, None);
        };
        let ctx = ui.ctx().clone();
        // the id egui gives the area (`ScrollArea::begin`)
        let id = ui.make_persistent_id(self.salt.unwrap_or_else(|| IdSalt::new("scroll_area")));
        let interactive = self.source.scroll_bar && ui.is_enabled();
        let mut inner = self.inner.scroll_source(ScrollSource {
            scroll_bar: false,
            ..self.source
        });

        let offset = State::load(&ctx, id).map(|s| s.clamped_offset()).unwrap_or_default();
        let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
        let mut bar = ctx.data(|d| d.get_temp::<Bar>(bar_key(id))).unwrap_or_default();
        if bar.pass + 1 < pass {
            // not shown for a while: no press, glide or geometry carries over
            bar = Bar::default();
        }
        // the caller moves the list this pass (a row brought into view, an
        // anchor kept in place), not only hands back where it is (a table
        // that sets its offset every pass): a glide gives way
        let caller_moves: [bool; 2] =
            std::array::from_fn(|d| self.offset_set[d].is_some_and(|o| (o - offset[d]).abs() > 0.5) && bar.axes[d].drag.is_none());
        for d in 0..2 {
            if caller_moves[d] {
                bar.axes[d].glide = None;
            }
        }
        let targets = bar.drive(ui, id, &config, offset, interactive);
        let mut nudge = Vec2::ZERO;
        let mut to_end = [false; 2];
        for d in 0..2 {
            let Some(target) = targets[d] else { continue };
            if !self.enabled[d] || target == offset[d] || caller_moves[d] {
                continue;
            }
            nudge[d] = NUDGE;
            // at an end, past it: egui clamps the offset to the end exactly,
            // which is what it compares to keep a list stuck to its bottom.
            // The end is laid out where it was; the scroll after the content
            // carries the offset past the end the content has now (a row that
            // arrived this pass), so a list that follows its end goes on
            let max = bar.axes[d].geom.map_or(f32::INFINITY, |g| g.max_offset);
            let set = if target >= max - 0.5 {
                to_end[d] = true;
                max
            } else if target <= 0.5 {
                -1.0
            } else {
                target + NUDGE
            };
            inner = if d == 0 {
                inner.horizontal_scroll_offset(set)
            } else {
                inner.vertical_scroll_offset(set)
            };
            bar.axes[d].expect = Some(target.clamp(0.0, max));
        }
        if nudge != Vec2::ZERO {
            // the explicit scroll lands at once, not in egui's animation
            inner = inner.animated(false);
        }
        ctx.data_mut(|d| d.insert_temp(bar_key(id), bar));

        // egui's own bar, painted with the outer `Ui`'s colours, disappears
        let saved = ui.style().clone();
        let visuals = &mut ui.style_mut().visuals;
        visuals.extreme_bg_color = egui::Color32::TRANSPARENT;
        for w in [
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
        ] {
            w.bg_fill = egui::Color32::TRANSPARENT;
            w.fg_stroke.color = egui::Color32::TRANSPARENT;
        }
        let prepared = Prepared {
            id,
            config,
            saved,
            nudge,
            to_end,
            enabled: self.enabled,
            interactive,
        };
        (inner, Some(prepared))
    }
}

/// Keep the content's room within the view on an axis that does not scroll.
///
/// egui rounds both sides of that room to whole pixels, each on its own: at
/// an interface scale where the window's margins are not whole pixels, it
/// comes out up to a pixel wider than the view. Content that fills it (a
/// wrapped script) then widens the area, and with it the window. While an
/// edge of a window is dragged, `widgets::resize` takes a window wider than
/// asked for one that reached its least width, and `Floater::show` puts it
/// back on whole pixels: the next pass was again too wide, and the window
/// grew for as long as the edge was held (#7113).
fn fit_view(ui: &mut Ui, view: Vec2, enabled: Vec2b) {
    // (below zero in a room narrower than the bar's strip)
    let view = view.max(Vec2::ZERO);
    let room = ui.max_rect().size();
    if !enabled.x && room.x > view.x {
        ui.set_max_width(view.x);
    }
    if !enabled.y && room.y > view.y {
        ui.set_max_height(view.y);
    }
}

/// What a scroll area's pass carries from `prepare` to `finish`.
struct Prepared {
    id: Id,
    config: Config,
    /// The outer `Ui`'s style before egui's bar was hidden.
    saved: std::sync::Arc<egui::Style>,
    nudge: Vec2,
    /// The move goes to the end of that axis.
    to_end: [bool; 2],
    enabled: Vec2b,
    interactive: bool,
}

impl Prepared {
    /// The content keeps the window's colours.
    fn enter(&self, ui: &mut Ui) {
        ui.set_style(self.saved.clone());
    }

    /// After the content, so that no area nested in it takes the scroll.
    fn leave(&self, ui: &Ui) {
        if self.nudge != Vec2::ZERO {
            // (egui takes the delta from the offset, then clamps it to the
            // content of this pass)
            let delta = Vec2::new(
                if self.to_end[0] { -PAST_THE_END } else { self.nudge.x },
                if self.to_end[1] { -PAST_THE_END } else { self.nudge.y },
            );
            ui.scroll_with_delta_animation(delta, egui::style::ScrollAnimation::none());
        }
        // a reveal the content asked for this pass (a section or a row
        // brought into view): a page glide gives way to it, instead of
        // carrying on from where the reveal lands
        let ctx = ui.ctx();
        let reveal = ctx.viewport(|vp| vp.this_pass.scroll_target.clone().map(|t| t.is_some()));
        if (0..2).any(|d| reveal[d] && self.enabled[d]) {
            let mut bar = ctx.data(|d| d.get_temp::<Bar>(bar_key(self.id))).unwrap_or_default();
            for d in 0..2 {
                if reveal[d] && self.enabled[d] {
                    bar.axes[d].glide = None;
                    bar.axes[d].expect = None;
                }
            }
            ctx.data_mut(|d| d.insert_temp(bar_key(self.id), bar));
        }
    }

    /// Aurora's bar over egui's strip, and the auto-scroll.
    fn finish<R>(self, ui: &mut Ui, out: &ScrollAreaOutput<R>) {
        ui.set_style(self.saved.clone());
        debug_assert_eq!(out.id, self.id, "the id egui gave the scroll area");
        let ctx = ui.ctx().clone();
        let mut bar = ctx.data(|d| d.get_temp::<Bar>(bar_key(self.id))).unwrap_or_default();
        bar.pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
        let offset = out.state.clamped_offset();
        let view = out.inner_rect.size();
        for d in 0..2 {
            bar.overflow[d] = self.enabled[d] && out.content_size[d] > view[d] + 0.5;
            // egui's bar of this pass: where it is, whether it shows
            let strip = ctx.viewport(|vp| vp.this_pass.widgets.get(self.id.with(d)).map(|w| w.rect));
            // never over the content, also while egui's strip opens or closes
            let strip = strip.map(|mut r| {
                r.min[1 - d] = r.min[1 - d].max(out.inner_rect.max[1 - d]);
                r
            });
            let Some(strip) = strip.filter(|r| r.is_positive()) else {
                // a press on the bar ends with it
                bar.axes[d] = Axis::default();
                continue;
            };
            let arrow_len = if self.config.bars.arrow_buttons {
                strip.size()[1 - d].max(16.0).min(strip.size()[d] / 4.0)
            } else {
                0.0
            };
            let mut track = strip;
            if arrow_len > 0.0 {
                track.min[d] += arrow_len + ARROW_GAP;
                track.max[d] -= arrow_len + ARROW_GAP;
            }
            let geom = Geom {
                strip,
                track,
                arrow_len,
                content: out.content_size[d],
                view: view[d],
                max_offset: (out.content_size[d] - view[d]).max(0.0),
                min_len: ui.spacing().scroll.handle_min_length,
            };
            bar.axes[d].geom = Some(geom);
            // as egui's bar: not a keyboard focus stop
            let sense = if self.interactive {
                Sense::CLICK | Sense::DRAG
            } else {
                Sense::hover()
            };
            let response = ui.interact(strip, bar_id(self.id, d), sense);
            response.widget_info(|| egui::WidgetInfo::new(egui::Role::ScrollBar));
            paint_bar(ui, &self.config, d, &geom, &bar.axes[d], offset[d], &response, self.interactive);
        }
        autoscroll(ui, self.id, &self.config, &mut bar, out.inner_rect);
        ctx.data_mut(|d| d.insert_temp(bar_key(self.id), bar));
    }
}

fn bar_key(id: Id) -> Id {
    id.with("aurora bar")
}

fn bar_id(id: Id, d: usize) -> Id {
    id.with(("aurora bar", d))
}

/// Aurora's bars of one scroll area, between passes.
#[derive(Clone, Copy, Debug, Default)]
struct Bar {
    axes: [Axis; 2],
    /// The content overflows on that axis (the last pass).
    overflow: [bool; 2],
    /// The last pass the area was shown in.
    pass: u64,
}

/// One bar.
#[derive(Clone, Copy, Debug, Default)]
struct Axis {
    /// Where it was the last pass; none while it does not show.
    geom: Option<Geom>,
    drag: Option<Drag>,
    repeat: Option<Repeat>,
    glide: Option<Glide>,
    /// The offset this bar left the list at: another one means something
    /// else moved it (the wheel, a scroll to a row), and a glide gives way.
    expect: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
struct Geom {
    /// egui's strip, the arrow buttons included.
    strip: Rect,
    /// Where the handle travels.
    track: Rect,
    arrow_len: f32,
    content: f32,
    view: f32,
    max_offset: f32,
    min_len: f32,
}

/// The handle held.
#[derive(Clone, Copy, Debug)]
struct Drag {
    /// The pointer's distance from the handle's start.
    grab: f32,
    /// The content size and largest offset at the press, kept for the
    /// whole drag (steady drag).
    range: (f32, f32),
    /// The pointer the last pass.
    last: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum RepeatSource {
    /// The track, paging towards the press: -1 or +1.
    Track(f32),
    /// An arrow button: -1 (start) or +1 (end).
    Arrow(f32),
}

/// A held press on the track or an arrow button.
#[derive(Clone, Copy, Debug)]
struct Repeat {
    source: RepeatSource,
    /// When the next step is due.
    next: f64,
}

/// A page or a line on its way, in the time of `Style::scroll_animation`.
#[derive(Clone, Copy, Debug)]
struct Glide {
    from: f32,
    to: f32,
    start: f64,
    end: f64,
    /// It goes to the end: the end of the content as it grows.
    to_end: bool,
}

/// The handle's span along the track for `offset`, out of a scroll range of
/// `content` (`max_offset` the largest offset).
fn handle_span(geom: &Geom, d: usize, content: f32, max_offset: f32, offset: f32) -> Rangef {
    // (an offset past the range: a steady drag's range kept from the press
    // while the list grew)
    let offset = offset.clamp(0.0, max_offset.max(0.0));
    let track = geom.track.min[d]..=geom.track.max[d];
    let track_len = geom.track.size()[d].max(0.0);
    let from_content = |c: f32| egui::emath::remap_clamp(c, 0.0..=content.max(1.0), track.clone());
    // the minimum leaves the handle room to travel on a short bar (a long
    // minimum and arrow buttons): longer than its track, the drag would run
    // backwards
    let size = (from_content(offset + geom.view) - from_content(offset))
        .max(geom.min_len.min(track_len * 0.75))
        .min(track_len);
    let start = if max_offset > 0.0 {
        egui::emath::remap_clamp(offset, 0.0..=max_offset, geom.track.min[d]..=(geom.track.max[d] - size))
    } else {
        geom.track.min[d]
    };
    Rangef::new(start, start + size)
}

impl Bar {
    /// The offsets this pass's press, glide or auto-scroll want, before the
    /// content is laid out.
    fn drive(&mut self, ui: &Ui, id: Id, config: &Config, offset: Vec2, interactive: bool) -> [Option<f32>; 2] {
        let ctx = ui.ctx();
        let (now, shift, wheel) = ui.input(|i| {
            (
                i.time,
                i.modifiers.shift_only(),
                i.smooth_scroll_delta != Vec2::ZERO || i.events.iter().any(|e| matches!(e, egui::Event::MouseWheel { .. })),
            )
        });
        let animation = ui.style().scroll_animation;
        let mut targets = [None, None];
        for d in 0..2 {
            let axis = &mut self.axes[d];
            let Some(geom) = axis.geom else { continue };
            let current = offset[d];
            if let Some(expected) = axis.expect
                && (current - expected).abs() > 1.0
            {
                if wheel {
                    // the wheel takes over
                    axis.glide = None;
                } else if let Some(glide) = &mut axis.glide {
                    // the content kept its rows in place (rows above measured,
                    // a row arrived): the glide moves with them
                    let moved = current - expected;
                    glide.from += moved;
                    glide.to = (glide.to + moved).clamp(0.0, geom.max_offset);
                }
            }
            axis.expect = None;
            let response = if interactive { ctx.read_response(bar_id(id, d)) } else { None };
            // (also a press released in the same pass: a tap, a quick click
            // at a low frame rate)
            let pressed = response.and_then(|r| r.interact_pointer_pos()).map(|p| p[d]);
            let mut step = |axis: &mut Axis, delta: f32| {
                let from = axis.glide.map_or(current, |g| g.to);
                let to = (from + delta).clamp(0.0, geom.max_offset);
                let duration = ((to - current).abs() / animation.points_per_second).clamp(animation.duration.min, animation.duration.max);
                if duration > 0.0 {
                    axis.glide = Some(Glide {
                        from: current,
                        to,
                        start: now,
                        end: now + f64::from(duration),
                        to_end: to >= geom.max_offset - 0.5,
                    });
                } else {
                    axis.glide = None;
                    targets[d] = Some(to);
                }
            };
            match pressed {
                None => {
                    axis.drag = None;
                    axis.repeat = None;
                }
                Some(p) => {
                    let handle = |range: (f32, f32), offset: f32| handle_span(&geom, d, range.0, range.1, offset);
                    let range = axis.drag.map_or((geom.content, geom.max_offset), |g| g.range);
                    let fresh = axis.drag.is_none() && axis.repeat.is_none();
                    let mut jumped = false;
                    let at_start = geom.arrow_len > 0.0 && p < geom.strip.min[d] + geom.arrow_len;
                    let at_end = geom.arrow_len > 0.0 && p > geom.strip.max[d] - geom.arrow_len;
                    if fresh && (at_start || at_end) {
                        let sign = if at_start { -1.0 } else { 1.0 };
                        step(axis, sign * LINE);
                        axis.repeat = Some(Repeat {
                            source: RepeatSource::Arrow(sign),
                            next: now + REPEAT_DELAY,
                        });
                    } else if fresh && handle(range, current).contains(p) {
                        // the press that grabs the handle moves nothing
                        axis.glide = None;
                        axis.drag = Some(Drag {
                            grab: p - handle(range, current).min,
                            range,
                            last: p,
                        });
                    } else if fresh && config.bars.track_click_pages {
                        let dir = if p < handle(range, current).min { -1.0 } else { 1.0 };
                        let page = (geom.view - LINE).max(geom.view * 0.5);
                        step(axis, dir * page);
                        axis.repeat = Some(Repeat {
                            source: RepeatSource::Track(dir),
                            next: now + REPEAT_DELAY,
                        });
                    } else if fresh {
                        // the handle jumps under the pointer, then drags
                        axis.glide = None;
                        jumped = true;
                        let span = handle(range, current);
                        axis.drag = Some(Drag {
                            grab: span.span() * 0.5,
                            range,
                            last: p,
                        });
                    } else if let Some(Repeat { source, next }) = axis.repeat {
                        if now >= next {
                            match source {
                                RepeatSource::Arrow(sign) => {
                                    step(axis, sign * LINE);
                                    axis.repeat = Some(Repeat {
                                        source,
                                        next: now + REPEAT_INTERVAL,
                                    });
                                }
                                RepeatSource::Track(dir) => {
                                    // where the handle is going, not where the glide has it
                                    let heading = handle(range, axis.glide.map_or(current, |g| g.to));
                                    let reached = if dir < 0.0 { heading.min <= p } else { heading.max >= p };
                                    if !reached {
                                        let page = (geom.view - LINE).max(geom.view * 0.5);
                                        step(axis, dir * page);
                                    }
                                    axis.repeat = Some(Repeat {
                                        source,
                                        next: now + REPEAT_INTERVAL,
                                    });
                                }
                            }
                        }
                        if let Some(r) = axis.repeat {
                            ctx.request_repaint_after_secs((r.next - now).max(0.0) as f32);
                        }
                    }
                    if let Some(mut drag) = axis.drag {
                        let (_, range_max) = drag.range;
                        let span = handle(drag.range, current);
                        let travel = geom.track.size()[d] - span.span();
                        // (the jump itself lands under the pointer, Shift or not)
                        let target = if shift && config.bars.fine_drag && !jumped {
                            // slower than a plain drag, always: a quarter of its
                            // speed, at most a line per point on long lists; the
                            // handle is grabbed again where it is, so a plain drag
                            // carries on from there
                            let plain = if travel > 0.0 { range_max / travel } else { 0.0 };
                            let per_point = (plain * FINE_DRAG_SHARE).min(LINE);
                            let to = (current + (p - drag.last) * per_point).clamp(0.0, range_max);
                            drag.grab = p - handle(drag.range, to).min;
                            to
                        } else if travel > 0.0 && p - drag.grab >= geom.track.min[d] + travel - 0.5 {
                            // the handle held at the end follows the end of a list
                            // that grows (chat stays stuck to its bottom)
                            geom.max_offset
                        } else if travel > 0.0 {
                            egui::emath::remap_clamp(p - drag.grab, geom.track.min[d]..=(geom.track.min[d] + travel), 0.0..=range_max)
                        } else {
                            0.0
                        };
                        drag.last = p;
                        axis.drag = Some(drag);
                        targets[d] = Some(target);
                    }
                }
            }
            if let Some(glide) = &mut axis.glide
                && glide.to_end
            {
                glide.to = geom.max_offset;
            }
            if let Some(glide) = axis.glide {
                let t = if glide.end > glide.start {
                    ((now - glide.start) / (glide.end - glide.start)).clamp(0.0, 1.0) as f32
                } else {
                    1.0
                };
                targets[d] = Some(egui::emath::lerp(glide.from..=glide.to, egui::emath::ease_in_ease_out(t)));
                if t >= 1.0 {
                    axis.glide = None;
                } else {
                    ctx.request_repaint();
                }
            }
        }
        if let Some(velocity) = autoscroll_velocity(ui, id, self) {
            let dt = ui.input(|i| i.stable_dt.min(0.1));
            for d in 0..2 {
                if velocity[d] != 0.0 {
                    let max = self.axes[d].geom.map_or(f32::INFINITY, |g| g.max_offset);
                    targets[d] = Some((offset[d] + velocity[d] * dt).clamp(0.0, max));
                    self.axes[d].glide = None;
                }
            }
        }
        targets
    }
}

/// Paint one bar: the track, the handle and the arrow buttons, in the
/// theme's widget colours (the bar as egui drew it) or the high-visibility
/// look.
#[expect(clippy::too_many_arguments)]
fn paint_bar(ui: &Ui, config: &Config, d: usize, geom: &Geom, axis: &Axis, offset: f32, response: &egui::Response, interactive: bool) {
    let range = axis.drag.map_or((geom.content, geom.max_offset), |g| g.range);
    let span = handle_span(geom, d, range.0, range.1, offset);
    let cross = geom.strip.min[1 - d]..=geom.strip.max[1 - d];
    let handle = if d == 0 {
        Rect::from_x_y_ranges(span, cross.clone())
    } else {
        Rect::from_x_y_ranges(cross.clone(), span)
    };
    // a bar that takes no press keeps its colours at rest, as egui's
    let pointer = response.hover_pos().filter(|_| interactive);
    let pressed = interactive && response.is_pointer_button_down_on();
    let dragging = axis.drag.is_some();
    let hovering = pointer.is_some_and(|p| handle.contains(p));
    let visuals = ui.visuals();
    let widget = if pressed || dragging {
        &visuals.widgets.active
    } else if hovering {
        &visuals.widgets.hovered
    } else {
        &visuals.widgets.inactive
    };
    let radius = widget.corner_radius;
    let painter = ui.painter();
    let track_color = config.look.map_or(visuals.extreme_bg_color, |l| l.track);
    let track_rect = if geom.arrow_len > 0.0 { geom.track } else { geom.strip };
    painter.rect_filled(track_rect, radius, track_color);

    match &config.look {
        None => {
            let color = if ui.spacing().scroll.foreground_color {
                widget.fg_stroke.color
            } else {
                widget.bg_fill
            };
            painter.rect_filled(handle, radius, color);
        }
        Some(look) => {
            let active = dragging || hovering;
            let inset = if active { 0.0 } else { look.rest_inset };
            let mut shown = handle;
            shown.min[1 - d] += inset;
            shown.max[1 - d] -= inset;
            let color = if dragging {
                look.dragged
            } else if hovering {
                look.hovered
            } else {
                look.rest
            };
            painter.rect_filled(shown, radius, color);
            if active && look.active_stroke.width > 0.0 {
                painter.rect_stroke(shown, radius, look.active_stroke, egui::StrokeKind::Outside);
            }
            paint_grip(painter, look, d, shown);
        }
    }

    if geom.arrow_len > 0.0 {
        for (start, towards) in [(true, -1.0), (false, 1.0)] {
            let along = if start {
                Rangef::new(geom.strip.min[d], geom.strip.min[d] + geom.arrow_len)
            } else {
                Rangef::new(geom.strip.max[d] - geom.arrow_len, geom.strip.max[d])
            };
            let rect = if d == 0 {
                Rect::from_x_y_ranges(along, cross.clone())
            } else {
                Rect::from_x_y_ranges(cross.clone(), along)
            };
            let on = pointer.is_some_and(|p| rect.contains(p));
            let held = matches!(axis.repeat, Some(Repeat { source: RepeatSource::Arrow(s), .. }) if s == towards);
            let color = match &config.look {
                Some(look) if held => look.dragged,
                Some(look) if on => look.hovered,
                Some(look) => look.arrow,
                None => {
                    let w = if held {
                        &visuals.widgets.active
                    } else if on {
                        &visuals.widgets.hovered
                    } else {
                        &visuals.widgets.inactive
                    };
                    if ui.spacing().scroll.foreground_color {
                        w.fg_stroke.color
                    } else {
                        w.bg_fill
                    }
                }
            };
            painter.rect_filled(rect, radius, track_color);
            let mut way = Vec2::ZERO;
            way[d] = towards;
            let width = (rect.size().min_elem() * 0.6).clamp(4.0, 12.0);
            paint_caret(painter, way, rect.center(), width, color);
        }
    }
}

/// Grip lines across the middle of a high-visibility handle, when they fit.
fn paint_grip(painter: &egui::Painter, look: &Look, d: usize, handle: Rect) {
    let lines = f32::from(look.grip_lines);
    if lines == 0.0 {
        return;
    }
    let (thickness, gap) = (2.0, 3.0);
    let span = lines * thickness + (lines - 1.0) * gap;
    let cross = handle.size()[1 - d];
    if cross < 8.0 || handle.size()[d] < span + 8.0 {
        return;
    }
    let length = (cross - 8.0).max(4.0);
    let center = handle.center();
    let across = Rangef::new(center[1 - d] - length * 0.5, center[1 - d] + length * 0.5);
    for k in 0..look.grip_lines {
        let start = center[d] - span * 0.5 + f32::from(k) * (thickness + gap);
        let along = Rangef::new(start, start + thickness);
        let line = if d == 0 {
            Rect::from_x_y_ranges(along, across)
        } else {
            Rect::from_x_y_ranges(across, along)
        };
        painter.rect_filled(line, crate::ui::widgets::TRACK_RADIUS, look.grip);
    }
}

/// The filled Tabler caret pointing `towards` (the solid triangle of the
/// scroll bars of other viewers).
fn caret(towards: Vec2) -> &'static str {
    if towards.y < 0.0 {
        "caret-up-filled"
    } else if towards.y > 0.0 {
        "caret-down-filled"
    } else if towards.x < 0.0 {
        "caret-left-filled"
    } else {
        "caret-right-filled"
    }
}

/// A caret icon pointing `towards`, its triangle centred on `at` and `width`
/// wide: the triangle is about 0.6 of its icon's width, and sits a
/// twenty-fourth of the icon off its centre, towards the tip.
fn paint_caret(painter: &egui::Painter, towards: Vec2, at: Pos2, width: f32, color: egui::Color32) {
    let Some(texture) = crate::ui::icons::global(caret(towards)) else {
        return;
    };
    let side = width / 0.6;
    let uv = Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0));
    let centre = at - towards * (side / 24.0);
    painter.image(texture.id(), Rect::from_center_size(centre, Vec2::splat(side)), uv, color);
}

/// Where the auto-scroll started: a disc with an outline (a shape, round by
/// the human's choice, 2026-12-18) and a caret for each way the list can
/// move.
fn paint_autoscroll_mark(painter: &egui::Painter, visuals: &egui::Visuals, at: Pos2, scale: f32, movable: [bool; 2]) {
    let radius = 12.0 * scale;
    let foreground = visuals.widgets.inactive.fg_stroke.color;
    painter.circle(at, radius, visuals.widgets.inactive.bg_fill, egui::Stroke::new(1.0, foreground));
    let (width, off) = (radius * 0.6, radius * 0.45);
    let mut ways = Vec::new();
    if movable[1] {
        ways.extend([egui::vec2(0.0, -1.0), egui::vec2(0.0, 1.0)]);
    }
    if movable[0] {
        ways.extend([egui::vec2(-1.0, 0.0), egui::vec2(1.0, 0.0)]);
    }
    for towards in ways {
        paint_caret(painter, towards, at + towards * off, width, foreground);
    }
}

/// Middle-click auto-scrolling, one area at a time per viewport.
#[derive(Clone, Copy, Debug, Default)]
struct Autoscroll {
    run: Option<Run>,
    /// The pass of the last `stop_autoscroll` or end: no area starts in it
    /// or the next.
    stop: Option<u64>,
    /// The input hook took out the press, Escape or wheel that ends it.
    ended_by_input: bool,
    /// Pointer buttons whose press the hook took out: their release goes too.
    swallowed: [bool; 5],
}

#[derive(Clone, Copy, Debug)]
struct Run {
    area: Id,
    /// The last pass the area ran in.
    seen: u64,
    /// Where the middle button was pressed, in the area's layer.
    anchor: Pos2,
    started: f64,
    /// Released in place: goes on until the next press.
    latched: bool,
}

fn autoscroll_key(viewport: egui::ViewportId) -> Id {
    Id::unique(("aurora autoscroll", viewport))
}

/// The middle press of this pass pastes the primary selection (X11,
/// Wayland) into a text field: egui's `TextEdit` takes it when it is
/// editable and the pointer presses it, and says so in
/// `mutable_text_under_cursor` (a read-only field takes no paste).
fn pastes_into_field(ui: &Ui) -> bool {
    ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::MiddleClickPaste { .. })))
        && ui.ctx().output(|o| o.mutable_text_under_cursor)
}

/// A widget that gives the middle button a meaning of its own under it
/// (opening a folder in a tab, closing a tab, panning a 3D view) takes the
/// press before an auto-scroll starts: call it with its response every pass.
/// Only a press that starts on it: a held auto-scroll that passes over it
/// goes on.
pub fn claim_middle(ui: &Ui, response: &egui::Response) {
    use egui::PointerButton::Middle;
    let (pressed, down) = ui.input(|i| (i.pointer.button_pressed(Middle), i.pointer.button_down(Middle)));
    if (pressed && response.contains_pointer()) || (down && response.is_pointer_button_down_on()) {
        stop_autoscroll(ui.ctx());
    }
}

/// Stop the middle-click auto-scroll. For a widget that gives the middle
/// click a meaning of its own (opening a tab, closing one): call it when it
/// acts on the click.
pub fn stop_autoscroll(ctx: &egui::Context) {
    // (read before taking the context's data: the lock is not reentrant)
    let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    let key = autoscroll_key(ctx.viewport_id());
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Autoscroll>(key).stop = Some(pass));
}

/// The speed the auto-scroll moves the area `id` at this pass, in points
/// per second, when it runs in it.
fn autoscroll_velocity(ui: &Ui, id: Id, bar: &Bar) -> Option<Vec2> {
    let ctx = ui.ctx();
    let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    // (as in `stop_autoscroll`: a second read while another thread waits to
    // write never returns)
    let key = autoscroll_key(ctx.viewport_id());
    let run = ctx
        .data(|d| d.get_temp::<Autoscroll>(key))
        .filter(|a| !a.ended_by_input)
        .and_then(|a| a.run)
        .filter(|r| r.area == id && r.seen + 1 >= pass)?;
    let to_local = ctx.layer_transform_to_global(ui.layer_id()).unwrap_or_default().inverse();
    let pos = to_local * ui.input(|i| i.pointer.latest_pos())?;
    let mut velocity = Vec2::ZERO;
    for d in 0..2 {
        if bar.overflow[d] {
            let distance = pos[d] - run.anchor[d];
            let beyond = (distance.abs() - AUTOSCROLL_DEAD_ZONE).max(0.0);
            velocity[d] = distance.signum() * 2.0 * beyond.powf(1.4);
        }
    }
    Some(velocity)
}

/// Start the auto-scroll on a middle press in `inner` (the innermost area
/// under the pointer, in the window in front), keep it going, end it.
fn autoscroll(ui: &Ui, id: Id, config: &Config, bar: &mut Bar, inner: Rect) {
    use egui::{LayerId, PointerButton};
    let ctx = ui.ctx();
    let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    let key = autoscroll_key(ctx.viewport_id());
    let (pressed, released, down, focused, screen, now) = ui.input(|i| {
        (
            i.pointer.button_pressed(PointerButton::Middle),
            i.pointer.button_released(PointerButton::Middle),
            i.pointer.button_down(PointerButton::Middle),
            i.focused,
            i.pointer.latest_pos(),
            i.time,
        )
    });
    // the pointer is over this area's own window (layer), not one in front of
    // it; where no window is, the background layer (panels, the root)
    let on_own_layer = |p: Pos2| ctx.layer_id_at(p).unwrap_or_else(LayerId::background) == ui.layer_id();
    // `inner` and the anchor are in the layer's own points, which a layer
    // transform (a scaled panel) sets apart from the screen's
    let to_global = ctx.layer_transform_to_global(ui.layer_id()).unwrap_or_default();
    let local = screen.map(|p| to_global.inverse() * p);
    let mut auto = ctx.data(|d| d.get_temp::<Autoscroll>(key)).unwrap_or_default();
    let enabled = config.bars.middle_click_autoscroll && ui.is_enabled();
    let movable = bar.overflow;
    // a widget gave the middle click its own meaning (or an auto-scroll
    // ended) this pass or the last: no area starts
    let stopped = auto.stop.is_some_and(|at| at + 1 >= pass);
    match auto.run.filter(|r| r.area == id) {
        None => {
            let held_elsewhere = auto.run.is_some_and(|r| r.seen + 1 >= pass);
            if enabled
                && pressed
                && !stopped
                && !pastes_into_field(ui)
                && !held_elsewhere
                && movable.iter().any(|m| *m)
                && let (Some(p), Some(screen)) = (local, screen)
                && inner.contains(p)
                && ui.clip_rect().contains(p)
                && on_own_layer(screen)
            {
                auto.run = Some(Run {
                    area: id,
                    seen: pass,
                    anchor: p,
                    started: now,
                    // pressed and released in the same pass (a tap, a quick
                    // click at a low frame rate): a click in place
                    latched: released,
                });
                auto.ended_by_input = false;
            }
        }
        Some(mut run) => {
            let moved = local.is_some_and(|p| (p - run.anchor).length() > AUTOSCROLL_DEAD_ZONE);
            // hidden for a pass or more: it does not pick up again when shown
            let lost = run.seen + 1 < pass;
            // a latched one never runs on behind the pointer's back: it ends
            // when the pointer goes over another window or the world, leaves
            // the viewer, or the viewer loses the focus
            let away = !focused || screen.is_none_or(|p| !on_own_layer(p));
            // held, it lasts while the button is down: a release the viewer
            // never saw (the focus went elsewhere) ends it too
            let let_go = !run.latched && !down && !released;
            let stop = !enabled
                || lost
                || stopped
                || auto.ended_by_input
                || !movable.iter().any(|m| *m)
                || (run.latched && away)
                || !focused
                || let_go
                || (!run.latched && released && (moved || now - run.started > 0.5));
            if stop {
                auto.run = None;
                auto.stop = Some(pass);
                auto.ended_by_input = false;
            } else {
                if released {
                    // a click in place: keep going until the next press
                    run.latched = true;
                }
                run.seen = pass;
                auto.run = Some(run);
                ctx.set_cursor_icon(match movable {
                    [true, true] => egui::CursorIcon::AllScroll,
                    [false, _] => egui::CursorIcon::ResizeVertical,
                    [true, false] => egui::CursorIcon::ResizeHorizontal,
                });
                paint_autoscroll_mark(
                    &ctx.layer_painter(LayerId::new(egui::Order::Tooltip, id.with("autoscroll"))),
                    ui.visuals(),
                    to_global * run.anchor,
                    to_global.scaling,
                    movable,
                );
                ctx.request_repaint();
            }
        }
    }
    ctx.data_mut(|d| d.insert_temp(key, auto));
}

/// Takes out of the input what ends an auto-scroll, before egui sees it: a
/// press (and its release) while it is latched, and Escape, as in web
/// browsers: the press clicks nothing under the pointer. The wheel ends a
/// latched one too, and still scrolls.
struct Plugin;

impl egui::Plugin for Plugin {
    fn debug_name(&self) -> &'static str {
        "Aurora scroll bars"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
        let key = autoscroll_key(input.viewport_id);
        ctx.data_mut(|d| {
            let auto = d.get_temp_mut_or_default::<Autoscroll>(key);
            if !input.focused {
                // a release that goes to another window never comes back
                auto.swallowed = [false; 5];
            }
            // (the counter moves at the end of a pass: here it is the pass
            // about to run, so the owner was shown in the last one)
            let live = auto.run.filter(|r| r.seen + 1 >= pass);
            if live.is_none() && !auto.swallowed.iter().any(|s| *s) {
                return;
            }
            let latched = live.is_some_and(|r| r.latched);
            let mut middle_taken = false;
            input.events.retain(|e| match e {
                egui::Event::PointerButton { button, pressed: true, .. } if latched => {
                    auto.ended_by_input = true;
                    auto.swallowed[*button as usize] = true;
                    middle_taken |= *button == egui::PointerButton::Middle;
                    false
                }
                // the primary selection's paste that comes with the middle
                // press taken (X11, Wayland): it pastes nothing either
                egui::Event::MiddleClickPaste { .. } if middle_taken => false,
                egui::Event::PointerButton { button, pressed: true, .. } if auto.swallowed[*button as usize] => {
                    // the release of the swallowed press was lost: this press
                    // and its release are the user's
                    auto.swallowed[*button as usize] = false;
                    true
                }
                egui::Event::PointerButton {
                    button, pressed: false, ..
                } if auto.swallowed[*button as usize] => {
                    auto.swallowed[*button as usize] = false;
                    false
                }
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                } if live.is_some() => {
                    auto.ended_by_input = true;
                    false
                }
                egui::Event::MouseWheel { .. } if latched => {
                    auto.ended_by_input = true;
                    true
                }
                _ => true,
            });
        });
    }
}

#[cfg(test)]
mod tests;
