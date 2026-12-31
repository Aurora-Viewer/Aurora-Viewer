//! The same quality choices in the FPS hover card and the system menu.

use super::{BarAction, StatusInfo};
use crate::graphics_presets::Preset;
use crate::theme::Palette;
use crate::ui::menu;
use aurora_i18n::{UiUpper, tr};

pub(super) fn choices(ui: &mut egui::Ui, p: &Palette, st: &StatusInfo, action: &mut BarAction) {
    menu::section(ui, p, tr!("ui-bars-graphics-presets"));
    let custom = st.graphics_saved.iter().any(|(_, active)| *active);
    for preset in Preset::ALL {
        if menu::check(
            ui,
            p,
            "device-desktop-filled",
            preset.label(),
            !custom && st.graphics_preset == Some(preset),
            true,
        ) {
            *action = BarAction::GraphicsPreset(preset);
        }
    }
    if !st.graphics_saved.is_empty() {
        menu::section(ui, p, tr!("graphics-saved-title"));
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("graphics_saved_list")
            .max_height(132.0)
            .show(ui, |ui| {
                for (name, active) in &st.graphics_saved {
                    if menu::check(ui, p, "device-floppy-filled", name, *active, true) {
                        *action = BarAction::SavedGraphicsPreset(name.clone());
                    }
                }
            });
    }
    menu::separator(ui, p);
    let cap = tr!("graphics-fps-cap", limit = st.fps_limit);
    if menu::check(ui, p, "gauge-filled", &cap, st.fps_cap, true) {
        *action = BarAction::FpsCap(!st.fps_cap);
    }
    if menu::item(ui, p, "adjustments-filled", tr!("ui-bars-open-graphics-preferences")) {
        *action = BarAction::GraphicsPreferences;
    }
}

/// The frames shown and drawn, while frame generation shows frames (the
/// readout counts the shown ones), and how many are made now: the readout's
/// tag has no hover of its own under this card.
fn frame_generation(ui: &mut egui::Ui, p: &Palette, st: &StatusInfo) {
    let Some(rates) = super::islands::fg_rates_text(st) else {
        return;
    };
    let heading = tr!("ui-bars-fps-fg", rates = rates.as_str());
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(menu::PAD as i8, 3))
        .show(ui, |ui| {
            // the look of `menu::section`, on two lines where the card is
            // too narrow for the words (French)
            let font = egui::FontId::new(10.5, crate::ui::fonts::semibold(ui.ctx()));
            let heading = egui::RichText::new(heading.ui_upper()).font(font).color(p.muted_dim);
            ui.add(egui::Label::new(heading).wrap().selectable(false));
            ui.add_space(3.0);
            let tip = egui::RichText::new(crate::ui::perf::fg_tag_tip()).size(12.0).color(p.muted);
            ui.add(egui::Label::new(tip).wrap().selectable(false));
        });
}

pub(super) fn hover(response: &egui::Response, p: &Palette, st: &StatusInfo, action: &mut BarAction) {
    let p = &p.window();
    // An ordinary egui tooltip closes on wheel input. This card is a
    // hover panel, like the system tip, so a long profile list can scroll.
    let ctx = &response.ctx;
    let id = egui::Id::unique("bars_graphics_hover");
    let now = ctx.input(|i| i.time);
    let was_open = is_open(ctx);
    let hovered = response.hovered();
    let keep = was_open
        && ctx.memory(|m| m.area_rect(id)).is_some_and(|card| {
            let bridge = egui::Rect::from_min_max(
                egui::pos2(card.left(), response.rect.bottom()),
                egui::pos2(card.right(), card.top() + 1.0),
            );
            crate::ui::bar_scale::pointer_latest(ctx).is_some_and(|pos| card.contains(pos) || bridge.contains(pos))
        });
    let forced = super::demo::get().fps_presets && ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT) >= 300;
    let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let dismissed = ctx.data(|d| d.get_temp::<bool>(id.with("dismissed"))).unwrap_or(false) && (hovered || keep);
    ctx.data_mut(|d| d.insert_temp(id.with("dismissed"), escape || dismissed));
    let blocked = egui::Popup::is_any_open(ctx) || escape || dismissed;
    let open = if blocked {
        false
    } else if forced || keep {
        true
    } else if hovered {
        let since = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(id.with("since"), || now));
        let delay = f64::from(ctx.global_style().interaction.tooltip_delay);
        ctx.request_repaint_after_secs((delay - (now - since)).max(0.0) as f32);
        was_open || now - since >= delay
    } else {
        false
    };
    ctx.data_mut(|d| {
        d.insert_temp(id.with("open"), open);
        if blocked || (!open && !hovered) {
            d.remove_temp::<f64>(id.with("since"));
        }
    });
    if !open {
        return;
    }
    let mut picked = BarAction::None;
    crate::ui::bar_scale::mark_local(ctx, egui::LayerId::new(egui::Order::Foreground, id));
    egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(egui::pos2(response.rect.right() - 268.0, response.rect.bottom() + 4.0))
        .constrain_to(crate::ui::bar_scale::screen(ctx))
        .fade_in(false)
        .show(ctx, |ui| {
            crate::ui::widgets::overlay(ui, p, egui::Margin::same(4), |ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                ui.set_width(260.0);
                frame_generation(ui, p, st);
                choices(ui, p, st, &mut picked);
            });
        });
    if !matches!(picked, BarAction::None) {
        *action = picked;
        ctx.data_mut(|d| {
            d.insert_temp(id.with("open"), false);
            d.remove_temp::<f64>(id.with("since"));
        });
    }
}

pub(super) fn is_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(egui::Id::unique("bars_graphics_hover").with("open")))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fps_card_says_what_frame_generation_makes() {
        let p = crate::theme::Theme::default().palette();
        let card = |fg_rates: Option<(f32, f32)>| -> Vec<String> {
            let ctx = egui::Context::default();
            let mut st = crate::ui::bars::islands::tests::status(false, false);
            st.fg_rates = fg_rates;
            let output = crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(260.0);
                frame_generation(ui, &p, &st);
            }));
            output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                    _ => None,
                })
                .collect()
        };
        let tip = crate::ui::perf::fg_tag_tip();
        assert!(card(Some((120.0, 30.0))).contains(&tip), "how many frames are made now");
        assert!(card(None).is_empty(), "nothing without frame generation");
    }

    /// The heading and the sentence stay within the card, three-digit rates
    /// included. Their width follows the language, which every test of a run
    /// shares: each one in turn, in a test process of its own.
    #[test]
    fn the_fps_card_keeps_frame_generation_within_its_width() {
        const ALONE: &str = "AURORA_TEST_FPS_CARD_LANGUAGES_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let path = concat!(module_path!(), "::the_fps_card_keeps_frame_generation_within_its_width");
            let (_, name) = path.split_once("::").expect("test module path");
            let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .args([name, "--exact", "--test-threads=1"])
                .env(ALONE, "1")
                .output()
                .expect("the test binary starts");
            let stdout = String::from_utf8_lossy(&run.stdout);
            let stderr = String::from_utf8_lossy(&run.stderr);
            assert!(run.status.success(), "the run in each language failed:\n{stdout}\n{stderr}");
            assert!(stdout.contains("1 passed"), "the run in each language ran this test:\n{stdout}");
            return;
        }
        let p = crate::theme::Theme::default().palette();
        for language in ["en", "fr", "ja"] {
            aurora_i18n::select(language, None);
            assert_eq!(aurora_i18n::language(), language);
            let ctx = egui::Context::default();
            crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
            let mut st = crate::ui::bars::islands::tests::status(false, false);
            st.fg_rates = Some((240.0, 120.0));
            let mut card = egui::Rect::NOTHING;
            let mut output = egui::FullOutput::default();
            // (the fonts are there from the second frame)
            for _ in 0..2 {
                output = crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
                    ui.set_width(260.0);
                    card = ui.max_rect();
                    frame_generation(ui, &p, &st);
                }));
            }
            assert_eq!(card.width(), 260.0);
            let texts: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect(), t.galley.elided)),
                    _ => None,
                })
                .collect();
            let rates = crate::ui::bars::islands::fg_rates_text(&st).expect("rates");
            let heading = tr!("ui-bars-fps-fg", rates = rates.as_str()).ui_upper();
            assert!(texts.iter().any(|(text, ..)| *text == heading), "{language}: {texts:?}");
            for (text, rect, elided) in &texts {
                assert!(
                    !elided && rect.left() >= card.left() && rect.right() <= card.right(),
                    "{language}: {text:?} at {rect:?} in {card:?}"
                );
            }
        }
    }
}
