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
//!   (`ui::scroll_area::stop_autoscroll`).
//! - Always on: the scroll range stays what it was when a drag starts, so
//!   a list that grows or measures its rows during the drag (chat, an
//!   inventory still loading) does not slide under the pointer.
//!
//! egui 0.37 has none of these: `ui::scroll_area::ScrollArea` draws and
//! drives the bars on stock egui, for every window's scroll areas, from
//! the `Config` the theme installs (`config`). The width also sizes egui's
//! own strip (`style`, through `ui::widgets::reserved_scroll_style`, read
//! process-wide from `set`), and the bars egui draws itself (menus, the
//! combo box lists not shown with `ui::widgets::ChoiceList`).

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
pub const LINE: f32 = 20.0;

/// The handle's shortest length with the high-visibility look: easy to
/// find and to grab on a list of thousands of rows.
const VISIBLE_HANDLE: f32 = 40.0;

/// egui's scroll style for `bars`: solid, in a strip of its own (see
/// `ui::widgets::reserved_scroll_style`), as wide as chosen, with a long
/// handle for the high-visibility look. Aurora's bar paints over that strip
/// (`ui::scroll_area`); the areas egui makes itself keep egui's bar in it.
pub fn style(bars: &ScrollBars) -> egui::style::ScrollStyle {
    egui::style::ScrollStyle {
        bar_width: bars.width.points(),
        handle_min_length: if bars.high_visibility { VISIBLE_HANDLE } else { 12.0 },
        dormant_background_opacity: 0.2,
        dormant_handle_opacity: 0.6,
        kinetic: egui::style::KineticScrollStyle {
            decay_time: 0.0,
            rubber_band: false,
            ..Default::default()
        },
        ..egui::style::ScrollStyle::solid()
    }
}

/// What `ui::scroll_area` draws and does for `bars`, the high-visibility
/// look in `palette` when it is chosen.
pub fn config(bars: &ScrollBars, palette: &Palette) -> crate::ui::scroll_area::Config {
    crate::ui::scroll_area::Config {
        bars: *bars,
        look: bars.high_visibility.then(|| look(palette, bars.width.points())),
    }
}

/// The colours and shapes of the high-visibility bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub track: egui::Color32,
    /// The handle at rest, pointed at, dragged.
    pub rest: egui::Color32,
    pub hovered: egui::Color32,
    pub dragged: egui::Color32,
    pub grip: egui::Color32,
    pub grip_lines: u8,
    /// How far the handle stands in from the bar's sides at rest.
    pub rest_inset: f32,
    /// Around the handle pointed at or dragged.
    pub active_stroke: egui::Stroke,
    pub arrow: egui::Color32,
}

/// The high-visibility look in `p`: a light handle on a track a little
/// darker than the window, white with a light violet outline in high
/// contrast. Grip lines and the inset at rest only where the bar is wide
/// enough to show them (Wide and up).
fn look(p: &Palette, width: f32) -> Look {
    let roomy = width >= Width::Wide.points();
    let grip_lines = if roomy { 3 } else { 0 };
    let rest_inset = if roomy { 2.0 } else { 0.0 };
    if p.high_contrast {
        Look {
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
        Look {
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
        let style = style(&bars);
        assert_eq!(style.bar_width, 6.0);
        assert_eq!(style.handle_min_length, 12.0);
        assert!(!style.floating);
        let config = config(&bars, &crate::theme::Theme::default().palette());
        assert!(config.look.is_none(), "the theme's colours unless chosen");
        assert!(!config.bars.arrow_buttons);
        // the behaviour changes for everyone
        assert!(config.bars.track_click_pages);
        assert!(config.bars.fine_drag);
        assert!(!config.bars.middle_click_autoscroll);
    }

    #[test]
    fn every_width_has_a_strip_of_its_own() {
        for width in [Width::Standard, Width::Wide, Width::ExtraWide] {
            let bars = ScrollBars {
                width,
                ..ScrollBars::DEFAULT
            };
            let style = style(&bars);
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
        assert!(config(&chosen, &p).look.is_some());
        assert_eq!(style(&chosen).handle_min_length, VISIBLE_HANDLE);
        assert!(config(&ScrollBars::DEFAULT, &p).look.is_none());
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
        let config = config(&bars, &crate::theme::Theme::default().palette());
        assert_eq!(config.bars, bars);
        assert_eq!(style(&bars).bar_width, 24.0);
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
