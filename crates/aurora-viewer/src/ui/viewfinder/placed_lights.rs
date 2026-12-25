//! The "Studio lights" page of the viewfinder's light panel
//! (`snapshot::placed_lights`): add a light, then its kind, brightness,
//! colour, reach and beam, and where it stands around the subject.
//!
//! The sliders around the subject are the main way to place it: a front
//! light stands beside the camera or behind it, where no handle can be
//! grabbed without losing the framing. The light shown here also has the
//! build tools' move handles while it is in view (`app::placed_lights`).

use crate::snapshot::placed_lights::{self as placed, Kind, Orbit, PlacedLight, PlacedLights, Tint};
use crate::theme::Palette;
use crate::ui::snapshot::{chip, row};
use crate::ui::widgets;
use aurora_i18n::tr;
use egui::{Align, Layout, RichText};
use std::ops::RangeInclusive;

/// What the section is given of the world, in global metres.
#[derive(Debug, Clone, Copy)]
pub struct PlacedView {
    pub eye: [f64; 3],
    /// What a light is aimed at when it is added, moved to the camera or
    /// aimed again: the subject in focus, else our avatar.
    pub subject: [f64; 3],
    /// RLVa holds the scene's light: the lights are out.
    pub locked: bool,
    /// The photo's shadows are on: a spot casts them.
    pub shadows: bool,
}

/// The page.
pub(super) fn section(ui: &mut egui::Ui, p: &Palette, lights: &mut PlacedLights, view: &PlacedView) {
    ui.spacing_mut().item_spacing.y = 6.0;
    ui.add_enabled_ui(!view.locked, |ui| {
        header(ui, p, lights, view);
        if lights.lights.is_empty() {
            let hint = RichText::new(tr!("photo-placed-none")).size(11.0).color(p.muted);
            ui.add(egui::Label::new(hint).wrap());
            return;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for l in &lights.lights {
                let label = tr!("photo-placed-number", number = i64::from(l.slot) + 1);
                if chip(ui, p, &label, None, lights.selected == Some(l.slot), true).clicked() {
                    lights.selected = Some(l.slot);
                }
            }
        });
        let Some(light) = lights.current() else {
            return;
        };
        let slot = light.slot;
        shine_rows(ui, p, light, view);
        place_rows(ui, p, light, view);
        let mut remove = false;
        ui.horizontal(|ui| {
            if widgets::flat_button(ui, p, tr!("photo-placed-to-camera"))
                .on_hover_text(tr!("photo-placed-to-camera-tip"))
                .clicked()
            {
                // (with the subject of now: around the one it had, a light
                // left somewhere else would stay there)
                light.aim_at(view.subject);
                light.move_to_camera(view.eye);
            }
            if widgets::flat_button(ui, p, tr!("photo-placed-aim"))
                .on_hover_text(tr!("photo-placed-aim-tip"))
                .clicked()
            {
                light.aim_at(view.subject);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                remove = widgets::icon_button(ui, p, "trash-filled", tr!("photo-placed-remove"), true);
            });
        });
        if remove {
            lights.remove(slot);
        }
    })
    .response
    .on_disabled_hover_text(tr!("rlva-blocked"));
}

/// How many lights there are, and "Add light".
fn header(ui: &mut egui::Ui, p: &Palette, lights: &mut PlacedLights, view: &PlacedView) {
    ui.horizontal(|ui| {
        let count = tr!("photo-placed-count", count = lights.lights.len(), most = placed::MAX);
        ui.label(RichText::new(count).color(p.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let room = lights.lights.len() < placed::MAX;
            let add = ui
                .add_enabled_ui(room, |ui| widgets::flat_button(ui, p, tr!("photo-placed-add")))
                .inner
                .on_hover_text(tr!("photo-placed-add-tip"))
                .on_disabled_hover_text(tr!("photo-placed-full"));
            if add.clicked() {
                lights.add(view.eye, view.subject);
            }
        });
    });
}

/// What the light is like.
fn shine_rows(ui: &mut egui::Ui, p: &Palette, light: &mut PlacedLight, view: &PlacedView) {
    row(ui, p, tr!("photo-placed-on"), None, |ui| {
        widgets::switch(ui, p, &mut light.on);
    });
    let unshadowed = light.kind == Kind::Spot && !view.shadows;
    let hint = unshadowed.then(|| tr!("photo-placed-no-shadows"));
    row(ui, p, tr!("photo-placed-type"), hint, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        // (right to left: the bulb first)
        for (kind, label, tip) in [
            (Kind::Spot, tr!("photo-placed-spot"), tr!("photo-placed-spot-tip")),
            (Kind::Bulb, tr!("photo-placed-bulb"), tr!("photo-placed-bulb-tip")),
        ] {
            if chip(ui, p, label, None, light.kind == kind, true).on_hover_text(tip).clicked() {
                light.kind = kind;
            }
        }
    });
    let mut percent = light.brightness * 100.0;
    let brightness = *placed::BRIGHTNESS.start() * 100.0..=*placed::BRIGHTNESS.end() * 100.0;
    if slider(ui, p, tr!("photo-placed-brightness"), &mut percent, brightness, "%", 0) {
        light.brightness = percent / 100.0;
    }
    row(ui, p, tr!("photo-placed-color"), None, |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            // (a colour of one's own: the slider waits in the middle)
            let mut kelvin = match light.tint {
                Tint::Kelvin(k) => k,
                Tint::Rgb(_) => placed::DAYLIGHT,
            };
            let swatch = ui.spacing().interact_size.x + ui.spacing().item_spacing.x;
            ui.spacing_mut().slider_width = (ui.available_width() - swatch).max(40.0);
            let tip = tr!("photo-placed-warmth", kelvin = kelvin.round() as i64);
            let warmth = egui::Slider::new(&mut kelvin, placed::KELVIN).show_value(false);
            if ui.add(warmth).on_hover_text(tip).changed() {
                light.tint = Tint::Kelvin(kelvin);
            }
            let [r, g, b] = placed::tint_srgb(light.tint);
            let mut color = [r, g, b, 255];
            if widgets::color_button(ui, p, "placed_light_color", &mut color, false)
                .on_hover_text(tr!("photo-placed-color-tip"))
                .changed()
            {
                light.tint = Tint::Rgb([color[0], color[1], color[2]]);
            }
        });
    });
    slider(ui, p, tr!("photo-placed-reach"), &mut light.reach, placed::REACH, " m", 1);
    if light.kind == Kind::Spot {
        slider(ui, p, tr!("photo-placed-beam"), &mut light.beam, placed::BEAM, "°", 0);
        // (a bulb shines all round: it points nowhere)
        slider(ui, p, tr!("photo-placed-tilt"), &mut light.tilt, placed::ANGLE, "°", 0);
        slider(ui, p, tr!("photo-placed-turn"), &mut light.turn, placed::ANGLE, "°", 0);
    }
}

/// Where it stands around its subject.
fn place_rows(ui: &mut egui::Ui, p: &Palette, light: &mut PlacedLight, view: &PlacedView) {
    let Orbit {
        mut around,
        mut height,
        mut distance,
    } = light.orbit(view.eye);
    let mut moved = slider(ui, p, tr!("photo-placed-around"), &mut around, -180.0..=180.0, "°", 0);
    moved |= slider(ui, p, tr!("photo-placed-height"), &mut height, placed::HEIGHT, "°", 0);
    moved |= slider(ui, p, tr!("photo-placed-distance"), &mut distance, placed::DISTANCE, " m", 1);
    if moved {
        light.set_orbit(Orbit { around, height, distance }, view.eye);
    }
}

/// A row with a slider and its value; true when it was moved. A value out of
/// `range` (a light aimed at another subject) shows as it is until then.
fn slider(ui: &mut egui::Ui, p: &Palette, label: &str, value: &mut f32, range: RangeInclusive<f32>, unit: &str, decimals: usize) -> bool {
    let mut changed = false;
    row(ui, p, label, None, |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 72.0).max(40.0);
            let slider = egui::Slider::new(value, range)
                .fixed_decimals(decimals)
                .suffix(unit)
                .clamping(egui::SliderClamping::Edits)
                .custom_parser(aurora_i18n::parse_number);
            changed = ui.add(slider).changed();
        });
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: PlacedView = PlacedView {
        eye: [256_124.0, 256_128.0, 25.0],
        subject: [256_128.0, 256_128.0, 25.0],
        locked: false,
        shadows: true,
    };

    fn draw(lights: &mut PlacedLights, view: &PlacedView) {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 900.0))),
                ..Default::default()
            };
            crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                ui.set_width(360.0);
                section(ui, &p, lights, view);
            }));
        }
    }

    /// Drawn and left alone, the section moves nothing: the sliders read a
    /// place worked out each frame, and must not write it back rounded.
    #[test]
    fn drawing_the_section_changes_no_light() {
        for count in [0, 1, placed::MAX] {
            let mut lights = PlacedLights::default();
            for _ in 0..count {
                lights.add(VIEW.eye, VIEW.subject);
            }
            for (i, l) in lights.lights.iter_mut().enumerate() {
                let around = 37.123 * (i as f32 + 1.0);
                l.set_orbit(
                    Orbit {
                        around,
                        height: 12.345,
                        distance: 3.217,
                    },
                    VIEW.eye,
                );
                l.kind = if i % 2 == 0 { Kind::Spot } else { Kind::Bulb };
            }
            let before = lights.clone();
            for view in [VIEW, PlacedView { locked: true, ..VIEW }, PlacedView { shadows: false, ..VIEW }] {
                draw(&mut lights, &view);
                assert_eq!(lights, before, "{count} lights, {view:?}");
            }
            // aimed at a subject farther than the sliders reach
            if let Some(l) = lights.current() {
                l.target = [256_228.0, 256_128.0, 25.0];
                let before = lights.clone();
                draw(&mut lights, &VIEW);
                assert_eq!(lights, before);
            }
        }
    }
}
