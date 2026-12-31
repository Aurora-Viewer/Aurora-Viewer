//! The head of a studio light's row (`super`): its eye, its colour under its
//! type's icon, its name, a pin when it is kept on, its brightness and its
//! distance.

use super::super::{bold, icon, keep_keys, regular};
use crate::snapshot::placed_lights::{self as placed, Kind, PlacedLight};
use crate::theme::Palette;
use crate::ui::widgets;
use aurora_i18n::{number, tr};
use egui::{Align2, Color32, Id, Pos2, Rect, Sense, Vec2};

/// The head's height, its square parts' side and the room between them.
const HEIGHT: f32 = 40.0;
const SIDE: f32 = 28.0;
const GAP: f32 = 8.0;
const ARROW: f32 = 16.0;
/// The pin of a light kept on.
const PIN: f32 = 14.0;

/// What was pressed on a head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Press {
    /// The row, to open it or close it.
    Open,
    /// The eye.
    Switch,
}

pub(super) fn eye_id(slot: u8) -> Id {
    Id::unique(("vf_placed_eye", slot))
}

pub(super) fn head_id(slot: u8) -> Id {
    Id::unique(("vf_placed_head", slot))
}

/// The icon of a type, on the light's colour.
fn kind_icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Bulb => "bulb-filled",
        Kind::Spot => "cone-2-filled",
        Kind::Softbox => "rectangle-filled",
        Kind::Bokeh => "circles-filled",
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Bulb => tr!("photo-placed-bulb"),
        Kind::Spot => tr!("photo-placed-spot"),
        Kind::Softbox => tr!("photo-placed-softbox"),
        Kind::Bokeh => tr!("photo-placed-bokeh"),
    }
}

/// What a closed row tells of its light: how bright, below 0 how much it
/// darkens, and how far from its subject (m).
fn summary(light: &PlacedLight, distance: f32) -> String {
    if !light.on {
        return tr!("photo-vf-off").to_owned();
    }
    let percent = number(f64::from(light.strength() * 100.0), 0);
    let distance = number(f64::from(distance), 1);
    tr!("photo-placed-summary", brightness = percent, distance = distance).to_string()
}

/// Whether a dark icon reads better than a light one on `rgb`: past a
/// relative luminance of 0.18, where both contrast alike.
fn dark_icon(rgb: [u8; 3]) -> bool {
    let [r, g, b] = rgb.map(egui::ecolor::linear_f32_from_gamma_u8);
    0.2126 * r + 0.7152 * g + 0.0722 * b > 0.18
}

/// The tile of a light of colour `rgb`: nearly the panel's own when it is off.
fn tile_color(p: &Palette, rgb: [u8; 3], on: bool) -> Color32 {
    let [r, g, b] = rgb;
    let color = Color32::from_rgb(r, g, b);
    if on { color } else { p.panel.lerp_to_gamma(color, 0.4).to_opaque() }
}

/// Its type's icon, for the tile as it shows: not `ink`, which a light skin
/// makes dark.
fn mark_color(p: &Palette, rgb: [u8; 3], on: bool) -> Color32 {
    let tile = tile_color(p, rgb, on);
    if dark_icon([tile.r(), tile.g(), tile.b()]) {
        p.navy
    } else {
        p.on_accent
    }
}

/// The colour its tile shows: its own, black for one that darkens.
fn shown_color(light: &PlacedLight) -> [u8; 3] {
    if light.darkens() { [0; 3] } else { placed::tint_srgb(light.tint) }
}

/// The head of `light`, `distance` metres from its subject, its row `open`
/// or not; what was pressed on it.
pub(super) fn show(ui: &mut egui::Ui, p: &Palette, light: &PlacedLight, distance: f32, open: bool) -> Option<Press> {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), HEIGHT), Sense::hover());
    let middle = rect.center().y;
    let square = |left: f32, side: f32| Rect::from_center_size(Pos2::new(left + side / 2.0, middle), Vec2::splat(side));
    let eye = square(rect.left() + 6.0, SIDE);
    let body = Rect::from_min_max(Pos2::new(eye.right(), rect.top()), rect.max);
    let slot = i64::from(light.slot) + 1;
    let enabled = ui.is_enabled();
    let radius = ui.visuals().window_corner_radius;

    let switch = ui.interact(eye, eye_id(light.slot), Sense::click());
    let head = ui.interact(body, head_id(light.slot), Sense::click());
    keep_keys(&switch);
    keep_keys(&head);

    let painter = ui.painter();
    if head.hovered() {
        painter.rect_filled(rect, radius, p.raised.gamma_multiply(0.5));
    }
    let face = if switch.hovered() { p.raised } else { p.field };
    painter.rect_filled(eye, ui.visuals().widgets.inactive.corner_radius, face);
    let (glyph, tint) = if light.on { ("eye-filled", p.ink) } else { ("eye-off", p.muted) };
    icon(painter, glyph, eye.shrink(6.0), tint);

    // its colour, dim when it is off
    let tile = square(eye.right() + GAP, SIDE);
    let rgb = shown_color(light);
    painter.rect_filled(tile, radius, tile_color(p, rgb, light.on));
    let mark = mark_color(p, rgb, light.on);
    icon(painter, kind_icon(light.kind), tile.shrink(6.0), mark);

    // from the right: the arrow, the summary, then what is left to the name
    let arrow = square(rect.right() - 8.0 - ARROW, ARROW);
    icon(painter, if open { "chevron-down" } else { "chevron-right" }, arrow, p.muted);
    let told = painter.layout_no_wrap(summary(light, distance), regular(12.0), p.muted);
    let mut told_left = arrow.left() - 6.0 - told.size().x;
    painter.galley(Pos2::new(told_left, middle - told.size().y / 2.0), told, p.muted);
    if light.keep {
        told_left -= PIN + 5.0;
        icon(painter, "pin-filled", square(told_left, PIN), p.muted);
    }

    let name = tr!("photo-placed-number", number = slot);
    let color = if light.on { p.ink } else { p.muted };
    let left = tile.right() + GAP;
    let room = (told_left - GAP - left).max(0.0);
    let font = bold(ui.ctx(), 13.0);
    let named = painter.layout_no_wrap(name.to_string(), font.clone(), color).size().x;
    let kind = kind_name(light.kind);
    let kind_w = painter.layout_no_wrap(kind.to_owned(), regular(13.0), p.muted).size().x;
    widgets::paint_elided(ui, &name, Pos2::new(left, middle), room, font, color);
    // (the type's icon tells it already: it goes first)
    if named + 5.0 + kind_w <= room {
        let at = Pos2::new(left + named + 5.0, middle);
        ui.painter().text(at, Align2::LEFT_CENTER, kind, regular(13.0), p.muted);
    }

    switch.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, enabled, light.on, &*name));
    head.widget_info(|| {
        let kept = if light.keep {
            format!(", {}", tr!("studio-lights-keep"))
        } else {
            String::new()
        };
        let told = format!("{name}, {kind}, {}{kept}", summary(light, distance));
        egui::WidgetInfo::labeled(egui::Role::Button, enabled, told)
    });
    ui.ctx().accesskit_node_builder(head.id, |node| node.set_expanded(open));
    let tip = if light.on {
        tr!("photo-placed-switch-off", number = slot)
    } else {
        tr!("photo-placed-switch-on", number = slot)
    };
    if switch.on_hover_text(tip).clicked() {
        Some(Press::Switch)
    } else {
        head.clicked().then_some(Press::Open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_gives_brightness_and_distance_or_off() {
        let mut l = PlacedLight {
            brightness: 0.8,
            ..Default::default()
        };
        // the decimal separator is that of the run's language
        let distance = aurora_i18n::number_text("2.0");
        let expected = tr!("photo-placed-summary", brightness = "80", distance = distance);
        assert_eq!(summary(&l, 2.04), expected);
        l.on = false;
        assert_eq!(summary(&l, 2.04), tr!("photo-vf-off"));
        // how much it darkens; a cloud does not
        (l.on, l.brightness) = (true, -0.5);
        let told = |percent: f64| {
            let distance = aurora_i18n::number_text("2.0");
            tr!("photo-placed-summary", brightness = number(percent, 0), distance = distance)
        };
        assert_eq!(summary(&l, 2.04), told(-50.0));
        l.kind = Kind::Bokeh;
        assert_eq!(summary(&l, 2.04), told(0.0));
    }

    /// Black while it darkens, whatever its colour.
    #[test]
    fn the_tile_shows_what_a_light_gives() {
        let mut l = PlacedLight {
            tint: placed::Tint::Rgb([255, 128, 0]),
            ..Default::default()
        };
        assert_eq!(shown_color(&l), [255, 128, 0]);
        l.brightness = -0.5;
        assert_eq!(shown_color(&l), [0; 3]);
    }

    #[test]
    fn the_icon_reads_on_any_color() {
        assert!(dark_icon([255, 243, 220]) && dark_icon([255, 255, 0]));
        assert!(!dark_icon([20, 10, 60]) && !dark_icon([0, 0, 0]));
        // on the tile as it shows, dimmed when off, on a dark skin and a light one
        let dark = crate::theme::Theme::default().palette();
        let mut light = dark;
        (light.panel, light.ink) = (dark.ink, dark.navy);
        let level = |c: [u8; 3]| {
            let [r, g, b] = c.map(egui::ecolor::linear_f32_from_gamma_u8);
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        for p in [&dark, &light] {
            for rgb in [[0, 0, 0], [20, 10, 60], [255, 0, 0], [128, 128, 128], [255, 255, 255]] {
                for on in [true, false] {
                    let (tile, mark) = (tile_color(p, rgb, on), mark_color(p, rgb, on));
                    let (a, b) = (level([tile.r(), tile.g(), tile.b()]), level([mark.r(), mark.g(), mark.b()]));
                    assert!(a.max(b) / a.min(b) >= 3.0, "{rgb:?}, on: {on}: {mark:?} on {tile:?}");
                }
            }
        }
    }

    #[test]
    fn every_type_has_its_icon() {
        let kinds = [Kind::Bulb, Kind::Spot, Kind::Softbox, Kind::Bokeh];
        let icons = ["bulb-filled", "cone-2-filled", "rectangle-filled", "circles-filled"];
        assert_eq!(kinds.map(kind_icon), icons);
        for kind in kinds {
            assert!(crate::ui::icons::embedded(kind_icon(kind)), "{kind:?}");
        }
        assert!(crate::ui::icons::embedded("pin-filled"));
    }
}
