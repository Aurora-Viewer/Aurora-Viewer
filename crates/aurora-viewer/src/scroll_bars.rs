//! Scroll bars for low vision and long lists (Preferences › Accessibility
//! › Scrolling): the width of every bar, a high-visibility look, arrow
//! buttons at the ends, and how the handle and the track answer the mouse.
//! Aurora's own: Firestorm and the Second Life viewer keep a bar size as a
//! debug setting only (UIScrollbarSize, 15 pixels) and offer no look.
//!
//! - Width: Standard (6 points, as before), Wide (14) or Extra wide (24,
//!   the target size of WCAG 2.5.8).
//! - High-visibility: a light handle on a recessed track (7:1 and more in
//!   the skin's colours and in high contrast, `tests`), at least 40 points
//!   long, with grip lines; it fills the bar while pointed at or dragged,
//!   so its state never rests on colour alone. Off: egui's look in the
//!   theme's widget colours, as before.
//! - A press on the track moves a page towards it, repeating while held,
//!   as on macOS, Windows and GTK; off, the handle jumps to the press.
//! - Shift held while dragging the handle moves four times slower than a
//!   plain drag, and at most one line per point on long lists.
//! - A page or a line of the bar glides there in egui's scroll animation
//!   (at once with Reduce motion, `theme::apply_motion`).
//! - Middle-click auto-scroll, off by default, as in web browsers: the
//!   middle button pressed in a list moves it towards the pointer, faster
//!   the further it goes; a click keeps it going until the next click,
//!   Escape, the wheel, or the pointer going over another window, the
//!   world or out of the viewer. It only starts in the window in front. Where the middle click already means something (the inventory
//!   explorer's folders and tabs), that meaning wins
//!   (`egui::scroll_area::stop_autoscroll`).
//! - Always on: the scroll range stays what it was when a drag starts, so
//!   a list that grows or measures its rows during the drag (chat, an
//!   inventory still loading) does not slide under the pointer.
//!
//! egui 0.37 has none of these: they come from the organisation's egui
//! fork (`ScrollStyle::track_click_pages`, `steady_drag`,
//! `fine_drag_modifiers`, `arrow_buttons`, `handle_visuals`,
//! `middle_click_autoscroll`). Every scroll
//! area's bar comes from `ui::widgets::reserved_scroll_style`, which reads
//! the choice here (process-wide, `set`), so no window sets its own.

use crate::theme::Palette;
use serde::{Deserialize, Serialize};
use std::sync::RwLock;

/// How wide every scroll bar is.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum Width {
    /// 6 points, the bar before this choice existed.
    #[default]
    Standard,
    Wide,
    /// WCAG 2.5.8's minimum target size.
    ExtraWide,
}

impl Width {
    pub fn points(self) -> f32 {
        match self {
            Width::Standard => 6.0,
            Width::Wide => 14.0,
            Width::ExtraWide => 24.0,
        }
    }
}

/// Preferences › Accessibility › Scrolling.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ScrollBars {
    pub width: Width,
    /// The light handle with grip lines on a recessed track; off by default.
    pub high_visibility: bool,
    /// A button at each end of the bar, a line per press; off by default.
    pub arrow_buttons: bool,
    /// Shift held while dragging the handle: four times slower, at most a
    /// line per point; on.
    pub fine_drag: bool,
    /// A press on the track moves a page (on), or the handle jumps to it.
    pub track_click_pages: bool,
    /// The middle button pressed in a list scrolls it towards the pointer,
    /// as in web browsers; off by default.
    pub middle_click_autoscroll: bool,
}

impl ScrollBars {
    pub const DEFAULT: ScrollBars = ScrollBars {
        width: Width::Standard,
        high_visibility: false,
        arrow_buttons: false,
        fine_drag: true,
        track_click_pages: true,
        middle_click_autoscroll: false,
    };
}

impl Default for ScrollBars {
    fn default() -> Self {
        Self::DEFAULT
    }
}

static CURRENT: RwLock<ScrollBars> = RwLock::new(ScrollBars::DEFAULT);

/// The scroll bars of the interface from now on (the theme is applied
/// again by its users).
pub fn set(bars: ScrollBars) {
    if let Ok(mut c) = CURRENT.write() {
        *c = bars;
    }
}

pub fn current() -> ScrollBars {
    CURRENT.read().map(|c| *c).unwrap_or_default()
}

/// The distance of one line: an arrow button's press, one point of a
/// fine drag. About one row of the lists.
const LINE: f32 = 20.0;

/// The handle's shortest length with the high-visibility look: easy to
/// find and to grab on a list of thousands of rows.
const VISIBLE_HANDLE: f32 = 40.0;

/// egui's scroll style for `bars`: solid, in a strip of its own (see
/// `ui::widgets::reserved_scroll_style`), and with `palette` the
/// high-visibility look when it is chosen.
pub fn style(bars: &ScrollBars, palette: Option<&Palette>) -> egui::style::ScrollStyle {
    let width = bars.width.points();
    egui::style::ScrollStyle {
        bar_width: width,
        handle_min_length: if bars.high_visibility { VISIBLE_HANDLE } else { 12.0 },
        dormant_background_opacity: 0.2,
        dormant_handle_opacity: 0.6,
        kinetic: egui::style::KineticScrollStyle {
            decay_time: 0.0,
            rubber_band: false,
            ..Default::default()
        },
        track_click_pages: bars.track_click_pages,
        steady_drag: true,
        fine_drag_modifiers: bars.fine_drag.then_some(egui::Modifiers::SHIFT),
        arrow_buttons: bars.arrow_buttons,
        line_size: LINE,
        handle_visuals: palette.filter(|_| bars.high_visibility).map(|p| look(p, width)),
        middle_click_autoscroll: bars.middle_click_autoscroll,
        glyph_painter: Some(egui::style::ScrollGlyphPainter(paint_glyph)),
        ..egui::style::ScrollStyle::solid()
    }
}

/// The filled Tabler caret pointing `towards` (the solid triangle the
/// scroll bars of other viewers show).
fn caret(towards: egui::Vec2) -> &'static str {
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

/// A caret icon pointing `towards`, its triangle centred on `at` and
/// `width` wide: the triangle is about 0.6 of its icon's width, and sits a
/// twenty-fourth of the icon off its centre, towards the tip.
fn paint_caret(painter: &egui::Painter, towards: egui::Vec2, at: egui::Pos2, width: f32, color: egui::Color32) {
    let Some(texture) = crate::ui::icons::global(caret(towards)) else {
        return;
    };
    let side = width / 0.6;
    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    let centre = at - towards * (side / 24.0);
    painter.image(
        texture.id(),
        egui::Rect::from_center_size(centre, egui::Vec2::splat(side)),
        uv,
        color,
    );
}

/// Paints the arrows and the auto-scroll mark of every scroll area with
/// Tabler carets, as AGENTS.md wants of every glyph (`glyph_painter`): an
/// arrow button's caret as wide as egui's triangle was (0.6 of the
/// button's side, 4 to 12 points); the mark a disc with an outline (a
/// shape, round by the human's choice, 2026-12-18) and a caret for each
/// way the list can move.
fn paint_glyph(painter: &egui::Painter, glyph: egui::style::ScrollGlyph, rect: egui::Rect, foreground: egui::Color32, face: egui::Color32) {
    use egui::style::ScrollGlyph;
    let c = rect.center();
    match glyph {
        ScrollGlyph::Autoscroll { horizontal, vertical } => {
            let radius = rect.width() * 0.5;
            painter.circle(c, radius, face, egui::Stroke::new(1.0, foreground));
            let (width, off) = (radius * 0.6, radius * 0.45);
            let mut ways = Vec::new();
            if vertical {
                ways.extend([egui::vec2(0.0, -1.0), egui::vec2(0.0, 1.0)]);
            }
            if horizontal {
                ways.extend([egui::vec2(-1.0, 0.0), egui::vec2(1.0, 0.0)]);
            }
            for towards in ways {
                paint_caret(painter, towards, c + towards * off, width, foreground);
            }
        }
        arrow => {
            let towards = match arrow {
                ScrollGlyph::ArrowUp => egui::vec2(0.0, -1.0),
                ScrollGlyph::ArrowDown => egui::vec2(0.0, 1.0),
                ScrollGlyph::ArrowLeft => egui::vec2(-1.0, 0.0),
                _ => egui::vec2(1.0, 0.0),
            };
            let width = (rect.size().min_elem() * 0.6).clamp(4.0, 12.0);
            paint_caret(painter, towards, c, width, foreground);
        }
    }
}

/// The high-visibility look in `p`: a light handle on a track a little
/// darker than the window, white with a light violet outline in high
/// contrast. Grip lines and the inset at rest only where the bar is wide
/// enough to show them (Wide and up).
fn look(p: &Palette, width: f32) -> egui::style::ScrollHandleVisuals {
    let roomy = width >= Width::Wide.points();
    let grip_lines = if roomy { 3 } else { 0 };
    let rest_inset = if roomy { 2.0 } else { 0.0 };
    if p.high_contrast {
        egui::style::ScrollHandleVisuals {
            track: p.raised,
            rest: p.ink,
            hovered: p.ink,
            dragged: p.violet,
            grip: p.panel,
            grip_lines,
            rest_inset,
            active_stroke: egui::Stroke::new(2.0, p.violet),
            arrow: p.ink,
        }
    } else {
        let track = p.field.lerp_to_gamma(p.panel, 0.5);
        // a light skin or window background, or another accent, must still
        // read: each state takes the first colour at 3:1 on the track
        let rest = readable(track, &[p.muted, p.ink]);
        egui::style::ScrollHandleVisuals {
            track,
            rest,
            hovered: readable(track, &[p.ink]),
            dragged: readable(track, &[p.violet_light, p.violet, p.ink]),
            grip: readable(rest, &[p.bar, p.panel, p.ink]),
            grip_lines,
            rest_inset,
            active_stroke: egui::Stroke::NONE,
            arrow: rest,
        }
    }
}

/// The first of `choices` at 3:1 or more against `on` (WCAG 1.4.11 for
/// the parts of a control), else the one that comes closest.
fn readable(on: egui::Color32, choices: &[egui::Color32]) -> egui::Color32 {
    use crate::interface_colors::contrast;
    choices
        .iter()
        .copied()
        .find(|c| contrast(*c, on) >= 3.0)
        .or_else(|| choices.iter().copied().max_by(|a, b| contrast(*a, on).total_cmp(&contrast(*b, on))))
        .unwrap_or(on)
}

/// `AURORA_DEMO_SCROLL_BARS=<choices>` (demo mode only): this run's scroll
/// bars over the saved ones, never saved. See `parse`.
pub fn demo_override(saved: ScrollBars) -> ScrollBars {
    match std::env::var("AURORA_DEMO_SCROLL_BARS") {
        Ok(spec) => parse(&spec, saved),
        Err(_) => saved,
    }
}

/// `standard`, `wide` or `extra` (the width), `visible` (high-visibility),
/// `arrows`, `jump` (a press on the track jumps the handle there),
/// `nofine` (no Shift fine control) and `autoscroll` (middle-click
/// auto-scroll), comma-separated, over `base`.
/// Unknown words are left out.
fn parse(spec: &str, base: ScrollBars) -> ScrollBars {
    let mut bars = base;
    for word in spec.split(',').map(str::trim) {
        match word {
            "standard" => bars.width = Width::Standard,
            "wide" => bars.width = Width::Wide,
            "extra" => bars.width = Width::ExtraWide,
            "visible" => bars.high_visibility = true,
            "arrows" => bars.arrow_buttons = true,
            "jump" => bars.track_click_pages = false,
            "nofine" => bars.fine_drag = false,
            "autoscroll" => bars.middle_click_autoscroll = true,
            _ => {}
        }
    }
    bars
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface_colors::contrast;

    #[test]
    fn the_defaults_keep_the_bar_as_it_was() {
        let bars = crate::settings::Settings::default().scroll_bars;
        assert_eq!(bars, ScrollBars::DEFAULT);
        let style = style(&bars, Some(&crate::theme::Theme::default().palette()));
        assert_eq!(style.bar_width, 6.0);
        assert_eq!(style.handle_min_length, 12.0);
        assert!(!style.floating);
        assert!(style.handle_visuals.is_none(), "the theme's colours unless chosen");
        assert!(!style.arrow_buttons);
        // the behaviour changes for everyone
        assert!(style.steady_drag);
        assert!(style.track_click_pages);
        assert_eq!(style.fine_drag_modifiers, Some(egui::Modifiers::SHIFT));
        assert!(!style.middle_click_autoscroll);
    }

    #[test]
    fn every_width_has_a_strip_of_its_own() {
        for width in [Width::Standard, Width::Wide, Width::ExtraWide] {
            let bars = ScrollBars {
                width,
                ..ScrollBars::DEFAULT
            };
            let style = style(&bars, None);
            assert_eq!(style.bar_width, width.points());
            assert!(style.allocated_width() >= width.points() + style.bar_inner_margin);
        }
        assert_eq!(Width::ExtraWide.points(), 24.0, "WCAG 2.5.8 target size");
    }

    /// The handle stands out from its track at 3:1 at least (WCAG 1.4.11)
    /// in every state, in the skin's colours and in high contrast; the grip
    /// lines from the handle.
    #[test]
    fn the_high_visibility_handle_stands_out() {
        let theme = crate::theme::Theme::default();
        let skin = theme.skin_palette();
        let contrast_palette = crate::high_contrast::palette();
        for p in [skin, contrast_palette] {
            let look = look(&p, Width::Wide.points());
            for handle in [look.rest, look.hovered, look.dragged] {
                let ratio = contrast(handle, look.track);
                assert!(ratio >= 3.0, "{handle:?} on {:?}: {ratio:.2}", look.track);
            }
            assert!(contrast(look.grip, look.rest) >= 3.0, "grip lines");
            assert!(contrast(look.arrow, look.track) >= 3.0, "arrows");
            assert_eq!(look.grip_lines, 3);
            assert_eq!(look.rest_inset, 2.0);
        }
        // a light skin with a white window background (the dark violet
        // then marks the drag, the light one would be 2.7:1)
        let light = crate::theme::Theme {
            panel: "#FFFFFF".into(),
            field: "#FFFFFF".into(),
            raised: "#F1F2F6".into(),
            bar: "#FFFFFF".into(),
            ink: "#111318".into(),
            muted: "#5B6170".into(),
            ..crate::theme::Theme::default()
        }
        .skin_palette();
        let look_light = look(&light, Width::Wide.points());
        for handle in [look_light.rest, look_light.hovered, look_light.dragged, look_light.arrow] {
            let ratio = contrast(handle, look_light.track);
            assert!(ratio >= 3.0, "light skin: {handle:?} on {:?}: {ratio:.2}", look_light.track);
        }
        assert_ne!(look_light.dragged, light.violet_light);
        assert!(contrast(look_light.grip, look_light.rest) >= 3.0, "light skin: grip lines");
        // in high contrast the pointed handle keeps its colour: the outline
        // and the full width tell the state
        let look = look(&contrast_palette, Width::Wide.points());
        assert!(look.active_stroke.width > 0.0);
    }

    #[test]
    fn a_thin_bar_has_no_grip_lines() {
        let look = look(&crate::theme::Theme::default().skin_palette(), Width::Standard.points());
        assert_eq!(look.grip_lines, 0);
        assert_eq!(look.rest_inset, 0.0);
    }

    #[test]
    fn the_high_visibility_look_needs_the_palette_and_the_choice() {
        let p = crate::theme::Theme::default().palette();
        let chosen = ScrollBars {
            high_visibility: true,
            ..ScrollBars::DEFAULT
        };
        assert!(style(&chosen, Some(&p)).handle_visuals.is_some());
        assert_eq!(style(&chosen, Some(&p)).handle_min_length, VISIBLE_HANDLE);
        assert!(style(&chosen, None).handle_visuals.is_none());
        assert!(style(&ScrollBars::DEFAULT, Some(&p)).handle_visuals.is_none());
    }

    #[test]
    fn the_choices_reach_the_style() {
        let bars = ScrollBars {
            width: Width::ExtraWide,
            high_visibility: false,
            arrow_buttons: true,
            fine_drag: false,
            track_click_pages: false,
            middle_click_autoscroll: true,
        };
        let style = style(&bars, None);
        assert!(style.middle_click_autoscroll);
        assert!(style.arrow_buttons);
        assert!(!style.track_click_pages);
        assert_eq!(style.fine_drag_modifiers, None);
        assert_eq!(style.line_size, LINE);
    }

    #[test]
    fn the_demo_choices_parse() {
        let bars = parse("wide, visible,arrows,jump,nofine,autoscroll,bogus", ScrollBars::DEFAULT);
        assert_eq!(
            bars,
            ScrollBars {
                width: Width::Wide,
                high_visibility: true,
                arrow_buttons: true,
                fine_drag: false,
                track_click_pages: false,
                middle_click_autoscroll: true,
            }
        );
        assert_eq!(parse("extra", ScrollBars::DEFAULT).width, Width::ExtraWide);
        assert_eq!(parse("", ScrollBars::DEFAULT), ScrollBars::DEFAULT);
    }

    #[test]
    fn old_settings_files_read_the_defaults() {
        let bars: ScrollBars = serde_json::from_str("{}").expect("empty object");
        assert_eq!(bars, ScrollBars::DEFAULT);
        let bars: ScrollBars = serde_json::from_str(r#"{"width":"Wide"}"#).expect("width only");
        assert_eq!(bars.width, Width::Wide);
        assert!(bars.track_click_pages);
    }
}

/// A real egui scroll area under these styles, driven by pointer events:
/// what the user does on the bar and with the middle button.
#[cfg(test)]
mod drive_tests {
    use super::*;

    const ROWS_TALL: f32 = 20.0;
    const VIEW: f32 = 300.0;

    /// Where the list is drawn.
    #[derive(Clone, Copy, PartialEq)]
    enum Host {
        /// A fixed area of its own.
        Area,
        /// A movable window without a title bar, as `widgets::Floater` makes
        /// them: dragging its body moves it.
        Window,
        /// The background layer (panels, windows moved outside the viewer).
        Background,
    }

    /// A list of `rows` rows of 20 points in a `view`-point area near (0, 0),
    /// optionally inside a 400-point outer scroll area with more below it,
    /// and optionally a window in front of it over (100, 100)–(180, 180).
    struct Bench {
        ctx: egui::Context,
        time: f64,
        rows: usize,
        view: f32,
        host: Host,
        stick_to_bottom: bool,
        nested: bool,
        front: bool,
        modifiers: egui::Modifiers,
        pointer: egui::Pos2,
        /// The scroll area's inner rect and offset after the last frame,
        /// and the outer area's offset when nested.
        inner: egui::Rect,
        offset: f32,
        outer_offset: f32,
        /// Rows that act on a middle click by stopping the auto-scroll.
        middle_click_rows: bool,
        /// Primary clicks the rows received.
        clicks: usize,
        /// The list's layer drawn at this scale (a scaled panel), in a
        /// fixed area only.
        scale: f32,
    }

    /// The list: its inner rect and offset.
    fn list(ui: &mut egui::Ui, b: &Bench, clicks: &mut usize) -> (egui::Rect, f32) {
        let out = egui::ScrollArea::vertical()
            .id_salt("list")
            .max_height(b.view)
            .auto_shrink(false)
            .stick_to_bottom(b.stick_to_bottom)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                for _ in 0..b.rows {
                    let (_, r) = ui.allocate_exact_size(egui::vec2(180.0, ROWS_TALL), egui::Sense::click());
                    if b.middle_click_rows && r.middle_clicked() {
                        egui::scroll_area::stop_autoscroll(ui.ctx());
                    }
                    if r.clicked() {
                        *clicks += 1;
                    }
                }
            });
        (out.inner_rect, out.state.clamped_offset().y)
    }

    /// The list, nested in an outer scroll area when asked: (inner rect,
    /// offset, outer offset).
    fn body(ui: &mut egui::Ui, b: &Bench, clicks: &mut usize) -> (egui::Rect, f32, f32) {
        ui.set_width(200.0);
        if !b.nested {
            let (inner, offset) = list(ui, b, clicks);
            return (inner, offset, 0.0);
        }
        let mut seen = (egui::Rect::NOTHING, 0.0);
        let out = egui::ScrollArea::vertical()
            .id_salt("outer")
            .max_height(400.0)
            .auto_shrink(false)
            .show(ui, |ui| {
                seen = list(ui, b, clicks);
                ui.allocate_space(egui::vec2(180.0, 600.0));
            });
        (seen.0, seen.1, out.state.clamped_offset().y)
    }

    impl Bench {
        fn new(bars: ScrollBars, rows: usize) -> Self {
            Self::build(bars, rows, |_| {})
        }

        /// A bench set up by `setup` before its first frames; scroll
        /// animations off unless `setup` asks for them.
        fn build(bars: ScrollBars, rows: usize, setup: impl FnOnce(&mut Self)) -> Self {
            let ctx = egui::Context::default();
            let p = crate::theme::Theme::default().palette();
            ctx.all_styles_mut(|s| {
                s.spacing.scroll = style(&bars, Some(&p));
                s.scroll_animation = egui::style::ScrollAnimation::none();
            });
            let mut bench = Self {
                ctx,
                time: 0.0,
                rows,
                view: VIEW,
                host: Host::Area,
                stick_to_bottom: false,
                nested: false,
                front: false,
                modifiers: egui::Modifiers::NONE,
                pointer: egui::pos2(500.0, 500.0),
                inner: egui::Rect::NOTHING,
                offset: 0.0,
                outer_offset: 0.0,
                middle_click_rows: false,
                clicks: 0,
                scale: 1.0,
            };
            setup(&mut bench);
            // (the bar takes its strip from the frame after the one that
            // measures the content)
            for _ in 0..6 {
                bench.frame(Vec::new());
            }
            bench
        }

        fn animated(&self) {
            self.ctx
                .all_styles_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::default());
        }

        fn frame(&mut self, mut events: Vec<egui::Event>) {
            self.time += 1.0 / 60.0;
            events.insert(0, egui::Event::PointerMoved(self.pointer));
            events.insert(0, egui::Event::ModifiersChanged(self.modifiers));
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                time: Some(self.time),
                predicted_dt: 1.0 / 60.0,
                events,
                ..Default::default()
            };
            let mut seen = (egui::Rect::NOTHING, 0.0, 0.0);
            let mut clicks = 0;
            crate::ui::login::test_output(self.ctx.run_ui(input, |ui| {
                let ctx = ui.ctx().clone();
                match self.host {
                    Host::Area => {
                        let area = egui::Area::new(egui::Id::unique("bench list"))
                            .fixed_pos(egui::Pos2::ZERO)
                            .show(&ctx, |ui| seen = body(ui, self, &mut clicks));
                        if self.scale != 1.0 {
                            ctx.set_transform_layer(area.response.layer_id, egui::emath::TSTransform::from_scaling(self.scale));
                        }
                    }
                    Host::Window => {
                        egui::Window::new("bench window")
                            .title_bar(false)
                            .resizable(false)
                            .default_pos(egui::Pos2::ZERO)
                            .show(&ctx, |ui| seen = body(ui, self, &mut clicks));
                    }
                    Host::Background => {
                        let room = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 600.0));
                        ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| seen = body(ui, self, &mut clicks));
                    }
                }
                if self.front {
                    egui::Area::new(egui::Id::unique("bench front"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(egui::pos2(100.0, 100.0))
                        .show(&ctx, |ui| {
                            ui.allocate_exact_size(egui::vec2(80.0, 80.0), egui::Sense::click());
                        });
                }
            }));
            (self.inner, self.offset, self.outer_offset) = seen;
            self.clicks += clicks;
        }

        /// A middle click in place at `at`.
        fn middle_click(&mut self, at: egui::Pos2) {
            self.pointer = at;
            self.frame(Vec::new());
            self.button(egui::PointerButton::Middle, true);
            self.button(egui::PointerButton::Middle, false);
        }

        fn idle(&mut self, frames: usize) {
            for _ in 0..frames {
                self.frame(Vec::new());
            }
        }

        fn button(&mut self, button: egui::PointerButton, pressed: bool) {
            let event = egui::Event::PointerButton {
                pos: self.pointer,
                button,
                pressed,
                modifiers: self.modifiers,
            };
            self.frame(vec![event]);
        }

        fn move_to(&mut self, to: egui::Pos2, steps: usize) {
            let from = self.pointer;
            for i in 1..=steps {
                self.pointer = from + (to - from) * (i as f32 / steps as f32);
                self.frame(Vec::new());
            }
        }

        /// The middle of the bar's strip, beside the content.
        fn bar_x(&self) -> f32 {
            let s = self.ctx.global_style().spacing.scroll;
            self.inner.right() + s.bar_inner_margin + s.bar_width * 0.5
        }

        /// Grabs the handle at the top of the bar and drags it `by` points
        /// down; the offset the drag gave.
        fn drag_handle(&mut self, by: f32) -> f32 {
            let start = egui::pos2(self.bar_x(), self.inner.top() + 4.0) * self.scale;
            self.pointer = start;
            self.frame(Vec::new());
            self.button(egui::PointerButton::Primary, true);
            self.move_to(start + egui::vec2(0.0, by), 20);
            let offset = self.offset;
            self.button(egui::PointerButton::Primary, false);
            offset
        }
    }

    fn wide() -> ScrollBars {
        ScrollBars {
            width: Width::Wide,
            ..ScrollBars::DEFAULT
        }
    }

    /// Shift makes a drag slower than a plain one on a short list as on a
    /// long one: on a short list, one line per point (the first rule) was
    /// faster than the plain drag.
    #[test]
    fn shift_drags_slower_than_a_plain_drag_on_short_and_long_lists() {
        for rows in [30, 2000] {
            let plain = Bench::new(wide(), rows).drag_handle(40.0);
            let mut fine = Bench::new(wide(), rows);
            fine.modifiers = egui::Modifiers::SHIFT;
            let fine = fine.drag_handle(40.0);
            assert!(plain > 0.0, "{rows} rows: the plain drag scrolls");
            assert!(fine > 0.0, "{rows} rows: the fine drag scrolls");
            assert!(fine < plain * 0.5, "{rows} rows: Shift {fine} against plain {plain}");
            assert!(fine <= 40.0 * LINE + 1.0, "{rows} rows: at most a line per point");
        }
    }

    /// Without Shift, the plain drag is the drag of before: the handle
    /// follows the pointer.
    #[test]
    fn without_fine_control_shift_changes_nothing() {
        let bars = ScrollBars {
            fine_drag: false,
            ..wide()
        };
        let plain = Bench::new(bars, 30).drag_handle(40.0);
        let mut shifted = Bench::new(bars, 30);
        shifted.modifiers = egui::Modifiers::SHIFT;
        assert_eq!(shifted.drag_handle(40.0), plain);
    }

    /// A press on the track below the handle moves one page (the view less
    /// a line), not the handle under the pointer; off, it jumps there.
    #[test]
    fn a_press_on_the_track_moves_a_page() {
        let mut b = Bench::new(wide(), 100);
        b.pointer = egui::pos2(b.bar_x(), b.inner.bottom() - 4.0);
        b.frame(Vec::new());
        b.button(egui::PointerButton::Primary, true);
        assert_eq!(b.offset, VIEW - LINE, "one page, the view less a line");
        b.button(egui::PointerButton::Primary, false);

        let jump = ScrollBars {
            track_click_pages: false,
            ..wide()
        };
        let mut b = Bench::new(jump, 100);
        b.pointer = egui::pos2(b.bar_x(), b.inner.bottom() - 4.0);
        b.frame(Vec::new());
        b.button(egui::PointerButton::Primary, true);
        b.frame(Vec::new());
        assert!(b.offset > VIEW, "the handle jumps under the pointer: {}", b.offset);
    }

    /// A list that grows while its handle is held does not slide under the
    /// pointer: the scroll range stays the one the drag started with.
    #[test]
    fn a_list_that_grows_during_a_drag_stays_under_the_pointer() {
        let mut b = Bench::new(wide(), 60);
        let start = egui::pos2(b.bar_x(), b.inner.top() + 4.0);
        b.pointer = start;
        b.frame(Vec::new());
        b.button(egui::PointerButton::Primary, true);
        b.move_to(start + egui::vec2(0.0, 60.0), 20);
        let held = b.offset;
        assert!(held > 0.0);
        b.rows = 120;
        for _ in 0..3 {
            b.frame(Vec::new());
        }
        assert_eq!(b.offset, held, "the rows doubled under a still pointer");
    }

    fn autoscroll() -> ScrollBars {
        ScrollBars {
            middle_click_autoscroll: true,
            ..ScrollBars::DEFAULT
        }
    }

    /// A middle click in place keeps the list scrolling towards the pointer
    /// until the next press; it starts only with the setting on.
    #[test]
    fn a_middle_click_scrolls_towards_the_pointer_until_the_next_press() {
        for (bars, on) in [(autoscroll(), true), (ScrollBars::DEFAULT, false)] {
            let mut b = Bench::new(bars, 200);
            b.pointer = egui::pos2(60.0, 60.0);
            b.frame(Vec::new());
            b.button(egui::PointerButton::Middle, true);
            b.button(egui::PointerButton::Middle, false);
            b.move_to(egui::pos2(60.0, 160.0), 10);
            for _ in 0..10 {
                b.frame(Vec::new());
            }
            if !on {
                assert_eq!(b.offset, 0.0, "off by default");
                continue;
            }
            assert!(b.offset > 0.0, "scrolls down towards the pointer");
            b.button(egui::PointerButton::Primary, true);
            let stopped = b.offset;
            for _ in 0..10 {
                b.frame(Vec::new());
            }
            assert_eq!(b.offset, stopped, "the next press stops it");
        }
    }

    /// A middle click on a window in front of the list does not scroll the
    /// list behind it, and a clicked auto-scroll stops when the pointer goes
    /// over that window.
    #[test]
    fn the_auto_scroll_stays_on_its_own_window() {
        let mut b = Bench::new(autoscroll(), 200);
        b.front = true;
        b.pointer = egui::pos2(140.0, 140.0);
        b.frame(Vec::new());
        b.button(egui::PointerButton::Middle, true);
        b.button(egui::PointerButton::Middle, false);
        b.move_to(egui::pos2(140.0, 175.0), 5);
        for _ in 0..10 {
            b.frame(Vec::new());
        }
        assert_eq!(b.offset, 0.0, "the list behind the front window");

        b.pointer = egui::pos2(40.0, 40.0);
        b.frame(Vec::new());
        b.button(egui::PointerButton::Middle, true);
        b.button(egui::PointerButton::Middle, false);
        b.move_to(egui::pos2(40.0, 250.0), 10);
        assert!(b.offset > 0.0, "the list itself scrolls");
        b.move_to(egui::pos2(140.0, 140.0), 3);
        let left = b.offset;
        for _ in 0..10 {
            b.frame(Vec::new());
        }
        assert_eq!(b.offset, left, "over the front window it stops");
    }

    /// A row that gives the middle click its own meaning (the inventory
    /// explorer's tab behind) wins: no auto-scroll after it.
    #[test]
    fn a_row_that_takes_the_middle_click_stops_the_auto_scroll() {
        let mut b = Bench::new(autoscroll(), 200);
        b.middle_click_rows = true;
        b.pointer = egui::pos2(60.0, 60.0);
        b.frame(Vec::new());
        b.button(egui::PointerButton::Middle, true);
        b.button(egui::PointerButton::Middle, false);
        b.move_to(egui::pos2(60.0, 250.0), 10);
        for _ in 0..10 {
            b.frame(Vec::new());
        }
        assert_eq!(b.offset, 0.0);
    }

    /// Auto-scroll works in a movable window (the viewer's windows: their
    /// body drags them) and on the background layer (panels, windows moved
    /// outside the viewer), not only in a fixed area.
    #[test]
    fn auto_scroll_works_in_movable_windows_and_on_the_background() {
        for host in [Host::Window, Host::Background] {
            let mut b = Bench::build(autoscroll(), 200, |b| b.host = host);
            let at = b.inner.left_top() + egui::vec2(60.0, 60.0);
            b.middle_click(at);
            b.move_to(at + egui::vec2(0.0, 150.0), 10);
            b.idle(10);
            assert!(b.offset > 0.0, "the list scrolls");
        }
    }

    /// The press that ends a clicked auto-scroll does nothing else, as in
    /// web browsers: the row under it gets no click.
    #[test]
    fn the_click_that_stops_the_auto_scroll_clicks_nothing() {
        let mut b = Bench::new(autoscroll(), 200);
        b.middle_click(egui::pos2(60.0, 60.0));
        b.move_to(egui::pos2(60.0, 200.0), 5);
        b.button(egui::PointerButton::Primary, true);
        b.button(egui::PointerButton::Primary, false);
        assert_eq!(b.clicks, 0, "the stopping click reaches no row");
        b.idle(2);
        b.button(egui::PointerButton::Primary, true);
        b.button(egui::PointerButton::Primary, false);
        assert_eq!(b.clicks, 1, "the next click does");
    }

    /// In a list inside another scroll area, the middle click that stops the
    /// inner list's auto-scroll does not start the outer one's.
    #[test]
    fn stopping_a_nested_list_does_not_start_the_outer_one() {
        let mut b = Bench::build(autoscroll(), 200, |b| b.nested = true);
        let at = b.inner.left_top() + egui::vec2(60.0, 60.0);
        b.middle_click(at);
        b.move_to(at + egui::vec2(0.0, 120.0), 5);
        b.idle(5);
        assert!(b.offset > 0.0, "the inner list scrolls");
        b.middle_click(at + egui::vec2(0.0, 120.0));
        b.move_to(at + egui::vec2(0.0, 200.0), 5);
        b.idle(10);
        assert_eq!(b.outer_offset, 0.0, "the outer area stays");
    }

    /// A list that sticks to its bottom (chat) pages up with the animation
    /// on, from the bottom.
    #[test]
    fn a_list_stuck_to_its_bottom_pages_up_with_the_glide() {
        let mut b = Bench::build(wide(), 100, |b| b.stick_to_bottom = true);
        b.animated();
        b.idle(3);
        let bottom = b.offset;
        assert!(bottom > 0.0, "starts at the bottom");
        b.pointer = egui::pos2(b.bar_x(), b.inner.top() + 4.0);
        b.frame(Vec::new());
        b.button(egui::PointerButton::Primary, true);
        b.button(egui::PointerButton::Primary, false);
        b.idle(40);
        assert_eq!(b.offset, bottom - (VIEW - LINE), "one page up");
    }

    /// A high-visibility handle (40 points at least) on a bar shortened by
    /// its arrow buttons stays within its track: dragging it down scrolls
    /// down, and a press just beside it in jump mode does not panic.
    #[test]
    fn a_long_handle_on_a_short_bar_still_drags_the_right_way() {
        let bars = ScrollBars {
            high_visibility: true,
            arrow_buttons: true,
            track_click_pages: false,
            ..wide()
        };
        let mut b = Bench::build(bars, 200, |b| b.view = 70.0);
        let top = b.inner.top() + 20.0;
        b.pointer = egui::pos2(b.bar_x(), top);
        b.frame(Vec::new());
        b.button(egui::PointerButton::Primary, true);
        b.move_to(egui::pos2(b.bar_x(), top + 10.0), 10);
        b.button(egui::PointerButton::Primary, false);
        assert!(b.offset > 0.0, "down is down: {}", b.offset);
    }

    /// With Shift held, moving onto the handle and pressing in the same
    /// frame scrolls nothing: only the drag after the press counts.
    #[test]
    fn the_move_before_a_fine_press_is_no_drag() {
        let mut b = Bench::new(wide(), 2000);
        b.modifiers = egui::Modifiers::SHIFT;
        b.pointer = egui::pos2(b.bar_x() - 80.0, b.inner.top() + 2.0);
        b.frame(Vec::new());
        b.pointer = egui::pos2(b.bar_x(), b.inner.top() + 8.0);
        b.button(egui::PointerButton::Primary, true);
        b.frame(Vec::new());
        assert_eq!(b.offset, 0.0);
    }

    /// In a panel drawn at twice its size, a fine drag moves the list as
    /// far as the same drag in the panel's own points does unscaled; and
    /// auto-scroll starts and scrolls there.
    #[test]
    fn a_scaled_panel_drags_and_auto_scrolls_in_its_own_points() {
        let mut fine = Bench::new(wide(), 2000);
        fine.modifiers = egui::Modifiers::SHIFT;
        let unscaled = fine.drag_handle(20.0);
        let mut scaled = Bench::build(wide(), 2000, |b| b.scale = 2.0);
        scaled.modifiers = egui::Modifiers::SHIFT;
        let doubled = scaled.drag_handle(40.0);
        assert!(unscaled > 0.0);
        assert!((doubled - unscaled).abs() <= LINE, "scaled {doubled} against {unscaled}");

        let bars = ScrollBars {
            middle_click_autoscroll: true,
            ..wide()
        };
        let mut b = Bench::build(bars, 200, |b| b.scale = 2.0);
        let at = egui::pos2(60.0, 60.0) * 2.0;
        b.middle_click(at);
        b.move_to(at + egui::vec2(0.0, 200.0), 10);
        b.idle(10);
        assert!(b.offset > 0.0, "auto-scroll in the scaled panel");
    }
}
