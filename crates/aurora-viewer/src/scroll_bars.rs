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
        ..egui::style::ScrollStyle::solid()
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
        egui::style::ScrollHandleVisuals {
            track: p.field.lerp_to_gamma(p.panel, 0.5),
            rest: p.muted,
            hovered: p.ink,
            dragged: p.violet_light,
            grip: p.bar,
            grip_lines,
            rest_inset,
            active_stroke: egui::Stroke::NONE,
            arrow: p.muted,
        }
    }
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
            let bars = ScrollBars { width, ..ScrollBars::DEFAULT };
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
