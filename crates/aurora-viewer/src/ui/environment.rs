// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterenvironmentadjust.cpp,
//   newview/llfloaterenvironmentadjust.h, llmath/llmath.h,
//   llui/llscrolllistctrl.cpp, llui/llscrolllistctrl.h,
//   llui/llvirtualtrackball.cpp, llui/llvirtualtrackball.h
//     Copyright (C) 2010-2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/quickprefs.cpp
//     Copyright (C) 2011, WoLf Loonie @ Second Life
//     Copyright (C) 2013, Zi Ree @ Second Life
//     Copyright (C) 2013, Ansariel Hiller @ Second Life
//     Copyright (C) 2013, Cinder Biscuits @ Me too
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Environment" window and "Personal lighting".
//!
//! The selector is Firestorm's quick preferences environment block
//! (FloaterQuickPrefs, newview/quickprefs.cpp, floater_quickprefs.xml:
//! "Sky environment", "Water environment", "Day/Night" lists with < > arrows,
//! "Personal lighting…" and the reset button), plus Aurora's time of day
//! presets. "Personal lighting" follows LLFloaterEnvironmentAdjust
//! (newview/llfloaterenvironmentadjust.cpp, floater_adjust_environment.xml):
//! the same controls, ranges and scales, on the local sky. Both originally
//! LGPL 2.1.

use super::widgets::{self, ChoiceList as _, Floater};
use crate::light_balance::{FILL_SCALE, GainScale, SUN_SCALE, hundredths};
use crate::theme::Palette;
use crate::world::eep::SkyFrame;
use crate::world::eep_env::{EnvSelector, LocalView};
use crate::world::env_select::{self, SettingsCatalog, SettingsKind, Shown};
use crate::world::inventory::Inventory;
use egui::{RichText, Vec2};
use glam::{Quat, Vec3};
use uuid::Uuid;

use crate::weather::WeatherSettings;

mod sea;

/// What the window asks the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvAction {
    /// Apply a settings item from a list.
    Pick(SettingsKind, Uuid),
    /// "Shared environment" (the reset button, or that entry of a list).
    Shared,
    /// A time of day preset (1..=4).
    Preset(u8),
    /// Keep the local environment for the parcel under the agent.
    SaveParcel,
    /// Forget what is kept for that parcel.
    ForgetParcel,
}

/// What can be done for the parcel under the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParcelChoice {
    /// No local environment to keep, or no parcel yet.
    #[default]
    Nothing,
    Save,
    Saved,
}

/// LLFloaterEnvironmentAdjust slider scales.
const SLIDER_SCALE_SUN_AMBIENT: f32 = 3.0;
const SLIDER_SCALE_BLUE_HORIZON_DENSITY: f32 = 2.0;
const SLIDER_SCALE_GLOW_R: f32 = 20.0;
const SLIDER_SCALE_GLOW_B: f32 = -5.0;
/// F_APPROXIMATELY_ZERO (llmath.h).
const APPROXIMATELY_ZERO: f32 = 0.00001;

/// The least width of the selector's label column; the real one comes from
/// [`label_column_w`], so that "Sky environment" / "Water environment" are
/// not painted over their lists (#3109).
const LABEL_W: f32 = 74.0;
const COMBO_W: f32 = 216.0;
/// Height of a list's entries under its search field.
const LIST_H: f32 = 420.0;
const LABEL_FONT: f32 = 12.5;
/// Width of the Environment window with a label column of [`LABEL_W`]; a
/// wider column widens the window by as much.
const SELECTOR_W: f32 = 440.0;

/// The labels of the selector's rows: sky, water, day cycle and time of day.
fn selector_labels() -> [&'static str; 4] {
    [
        aurora_i18n::tr!("ui-environment-sky-environment"),
        aurora_i18n::tr!("ui-environment-water-environment"),
        aurora_i18n::tr!("extra-day-night"),
        aurora_i18n::tr!("ui-environment-time"),
    ]
}

/// Widest of `labels` at the selector's label size, so the column fits the
/// current language instead of a fixed English guess.
fn label_column_w(ctx: &egui::Context, labels: &[&str]) -> f32 {
    let font = egui::FontId::proportional(LABEL_FONT);
    labels
        .iter()
        .map(|label| {
            ctx.fonts_mut(|f| {
                f.layout_no_wrap((*label).to_owned(), font.clone(), egui::Color32::PLACEHOLDER)
                    .size()
                    .x
            })
        })
        .fold(LABEL_W, f32::max)
        .ceil()
}

/// Label in a fixed column, cut at the column's width so a long string
/// cannot cover the list (on the width only: a large text size is taller
/// than the row's 20 px and keeps its descenders).
fn paint_selector_label(ui: &mut egui::Ui, p: &Palette, label: &str, tip: &str, label_w: f32) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(label_w, 20.0), egui::Sense::hover());
    let clip = egui::Rect::from_x_y_ranges(rect.x_range(), ui.clip_rect().y_range()).intersect(ui.clip_rect());
    ui.painter().with_clip_rect(clip).text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(LABEL_FONT),
        p.ink,
    );
    if !tip.is_empty() {
        resp.on_hover_text(tip);
    }
}

fn selector_combo_width(ui: &egui::Ui, fill_row: bool) -> f32 {
    #[cfg(test)]
    tests::record_selector_mode(ui, fill_row);

    if fill_row {
        let navigation = 2.0 * (widgets::SMALL_ICON_BUTTON_SIDE + ui.spacing().item_spacing.x);
        (ui.available_width() - navigation).max(1.0)
    } else {
        COMBO_W
    }
}

#[derive(Default)]
pub struct EnvironmentUi {
    /// The Weather window's clean-up button was pressed (taken by the app:
    /// the snow lying, the wet ground and puddles, the footprints and the
    /// snow on avatars go at once).
    pub weather_clean: bool,
    /// Its snow-fill button was pressed (taken by the app: the snow lies
    /// everywhere as deep as a long snowfall leaves it).
    pub weather_fill: bool,
    catalog: SettingsCatalog,
    /// The command palette's lists, and the inventory (its root and
    /// generation) they were read from.
    named: (Option<(Uuid, u64)>, SettingsCatalog),
    /// Inventory generation, sort and A–Z choice the lists were built
    /// from, and when.
    built: Option<(u64, super::inventory::view::Sort, bool)>,
    built_at: Option<std::time::Instant>,
    /// Folders still to load for the lists (0: complete).
    pub scan_left: usize,
    /// "Reset" of "Personal lighting" waits for a confirmation
    /// (PersonalSettingsConfirmReset).
    confirm_reset: bool,
    /// The sun and moon beacons of "Personal lighting" (kept by the app).
    pub beacons: [bool; 2],
    /// "Personal lighting"'s "Light balance": the gains of sunlight, ambient
    /// light and reflections (kept by the app in the settings).
    pub balance: [f32; 3],
    /// The sky shown is a classic one, which the gains leave as it is (kept by
    /// the app).
    pub classic_sky: bool,
    /// Where the real night sky is seen from (kept by the app in the
    /// settings; `None` with the Legacy Viewer's stars).
    pub night: Option<NightSkyPick>,
    /// The Aurora Weather window is open (from the Environment window).
    pub weather_open: bool,
    /// The name typed for a sea preset (its Sea section).
    sea_name: String,
    /// The Aurora Weather window's page: 0 the weather, 1 the sea (one at a
    /// time: both at once made the window taller than many screens).
    weather_tab: usize,
    /// The parcel button (kept by the app).
    pub parcel_choice: ParcelChoice,
    /// Open this list's drop-down on the next frame (demo captures).
    pub open_list: Option<SettingsKind>,
    /// Type this into an open list's search field (demo captures).
    pub search_list: Option<(SettingsKind, &'static str)>,
    /// RLVa holds the environment (@setenv or @setsphere, kept by the app):
    /// the lists, "Personal lighting", the way back to the shared
    /// environment and the time presets are greyed, as
    /// FloaterQuickPrefs::enableWindlightButtons does
    /// (indra/newview/quickprefs.cpp). The Environment window has them
    /// greyed too, where the Legacy Viewer has no such window.
    pub rlva_locked: bool,
    /// `AURORA_DEMO_WEATHER_WINDOW` was looked at (once, at the start).
    demo_weather_done: bool,
}

impl EnvironmentUi {
    /// Rebuild the lists when the inventory changed (loadPresets), at most
    /// once a second while folders keep arriving.
    pub fn refresh(&mut self, ctx: &egui::Context, inv: &Inventory) {
        let version = (inv.generation, super::inventory::view::picker_sort(ctx), lists_by_name(ctx));
        let due = self.built_at.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(1)) || self.scan_left == 0;
        let sort_changed = self.built.is_some_and(|built| (built.1, built.2) != (version.1, version.2));
        if self.built != Some(version) && (due || sort_changed) {
            let ranks = list_ranks(ctx, inv);
            self.catalog = SettingsCatalog::build(inv, |id| ranks.rank(id));
            self.built = Some(version);
            self.built_at = Some(std::time::Instant::now());
        }
    }

    pub fn catalog(&self) -> &SettingsCatalog {
        &self.catalog
    }

    /// The lists by name (`SettingsCatalog::by_name`), read again when the
    /// inventory changed.
    pub fn by_name(&mut self, inv: &mut Inventory) -> &SettingsCatalog {
        let version = Some((inv.root, inv.generation));
        if self.named.0 != version {
            self.named = (version, SettingsCatalog::by_name(inv));
        }
        &self.named.1
    }

    /// The name of an environment of any of the lists.
    pub fn name_of(&self, kind: SettingsKind, asset: Uuid) -> Option<&str> {
        self.catalog.name_of(kind, asset).or_else(|| self.named.1.name_of(kind, asset))
    }

    /// The selector window. `lighting` opens "Personal lighting".
    pub fn show_selector(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        view: LocalView,
        loading: bool,
        time_of_day: u8,
        open: &mut bool,
        lighting: &mut bool,
        weather: &mut WeatherSettings,
        sea: &mut crate::weather::sea::SeaSettings,
        water: &mut crate::settings::WaterEffectsSettings,
        sea_now: &aurora_render::water_sea::Sea,
    ) -> Vec<EnvAction> {
        let mut out = Vec::new();
        let screen = ctx.content_rect();
        // left of the notification toasts (top right)
        let pos = egui::pos2(screen.right() - 740.0, screen.top() + 90.0);
        // as wide as its labels ask: English needs more than French or
        // Japanese, whose labels fit the least column
        let label_w = label_column_w(ctx, &selector_labels());
        Floater::new(
            "environment_selector",
            aurora_i18n::tr!("common-environment"),
            pos,
            Vec2::new(SELECTOR_W + label_w - LABEL_W, 300.0),
        )
        .fixed()
        .help(aurora_i18n::tr!("ui-environment-choose-a-sky-water-or-day-cycle-from-your"))
        .show(ctx, p, open, |ui| {
            let mut weather_open = self.weather_open;
            self.selector_body_with_width(
                ui,
                p,
                view,
                loading,
                Some(time_of_day),
                LABEL_W,
                lighting,
                Some(&mut weather_open),
                &mut out,
                true,
            );
            self.weather_open = weather_open;
        });
        // Aurora Weather, its own window (opened from the Environment window
        // or the Quick preferences, drawn here for both)
        if !self.demo_weather_done {
            self.demo_weather_done = true;
            if let Some(mode) = crate::demo::env::weather_window() {
                crate::demo::env::weather_scene(mode, weather);
                self.weather_open = true;
            }
        }
        let mut weather_open = self.weather_open;
        self.show_weather(ctx, p, weather, sea, water, sea_now, &mut weather_open);
        self.weather_open = weather_open;
        out
    }

    /// Show the Aurora Weather window's Sea page (the water demo's panel).
    pub fn open_sea_page(&mut self) {
        self.weather_tab = 1;
    }

    /// "Aurora Weather": the weather drawn for this viewer, beside the
    /// Environment window (Aurora's own: the Legacy Viewer has none).
    fn show_weather(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        weather: &mut WeatherSettings,
        sea: &mut crate::weather::sea::SeaSettings,
        water: &mut crate::settings::WaterEffectsSettings,
        sea_now: &aurora_render::water_sea::Sea,
        open: &mut bool,
    ) {
        if !*open {
            return;
        }
        let screen = ctx.content_rect();
        // left of the Environment window, which it opens beside
        let left = screen.right() - 750.0 - super::weather_window::WINDOW_SIZE.x;
        let pos = egui::pos2(left.max(screen.left() + 10.0), screen.top() + 90.0);
        let actions = super::weather_window::floater(pos).show(ctx, p, open, |ui| {
            // its two pages: the weather (weather_window.rs), and the sea of
            // enhanced water (one at a time: both made it taller than many
            // screens)
            let mut tab = self.weather_tab.min(1);
            widgets::segmented(
                ui,
                p,
                &mut tab,
                &[(aurora_i18n::tr!("ui-sea-tab-weather"), true), (aurora_i18n::tr!("ui-sea"), true)],
            );
            self.weather_tab = tab;
            ui.add_space(6.0);
            if tab == 1 {
                // the sea: the user's whoever sets the weather (scrolling in
                // the window's steady size), as the weather's cards, with the
                // sea drawn now, and enhanced water's quality in a foot as
                // the weather's (its own scope: the foot's height is kept
                // apart from the Weather page's)
                ui.push_id("aurora_weather_sea_page", |ui| {
                    let (mut list, footer) = widgets::above_footer(ui);
                    crate::ui::scroll_area::ScrollArea::vertical()
                        .id_salt("aurora_weather_sea")
                        .auto_shrink([false, false])
                        .show(&mut list, |ui| sea::body(ui, p, sea, water, &mut self.sea_name, sea_now));
                    footer.show(ui, |ui| sea::foot(ui, p, water));
                });
                return None;
            }
            Some(super::weather_window::body(ui, p, weather))
        });
        if let Some(actions) = actions.flatten() {
            self.weather_clean |= actions.clean;
            self.weather_fill |= actions.fill;
        }
    }

    /// The lists, "Personal lighting…", the reset button and (with
    /// `time_of_day`) the time presets, shared by the Environment window and
    /// the Quick preferences window (the Legacy Viewer's has no presets);
    /// `label_w` is the width of the labels' column.
    #[allow(clippy::too_many_arguments)]
    pub fn selector_body(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        view: LocalView,
        loading: bool,
        time_of_day: Option<u8>,
        label_w: f32,
        lighting: &mut bool,
        weather_open: Option<&mut bool>,
        out: &mut Vec<EnvAction>,
    ) {
        self.selector_body_with_width(ui, p, view, loading, time_of_day, label_w, lighting, weather_open, out, false);
    }

    #[allow(clippy::too_many_arguments)]
    fn selector_body_with_width(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        view: LocalView,
        loading: bool,
        time_of_day: Option<u8>,
        label_w: f32,
        lighting: &mut bool,
        weather_open: Option<&mut bool>,
        out: &mut Vec<EnvAction>,
        fill_row: bool,
    ) {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 6.0);
        let [sky, water, day, time] = selector_labels();
        // Quick preferences passes a wide column; the Environment window's
        // 74 px was too narrow for English "Water environment" (#3109).
        let label_w = label_w.max(label_column_w(ui.ctx(), &[sky, water, day, time]));
        let free = !self.rlva_locked;
        let rows = [
            (SettingsKind::Sky, sky, aurora_i18n::tr!("ui-environment-sky-settings"), view.sky),
            (
                SettingsKind::Water,
                water,
                aurora_i18n::tr!("ui-environment-water-settings"),
                view.water,
            ),
            (
                SettingsKind::Day,
                day,
                aurora_i18n::tr!("ui-environment-day-cycle-settings"),
                view.day,
            ),
        ];
        for (kind, label, tip, shown) in rows {
            widgets::surface(ui, p, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    paint_selector_label(ui, p, label, tip, label_w);
                    ui.add_enabled_ui(free, |ui| {
                        if let Some(a) = self.list_row(ui, p, kind, shown, selector_combo_width(ui, fill_row)) {
                            out.push(a);
                        }
                    });
                });
            });
        }
        ui.add_space(6.0);
        widgets::divider(ui, p);
        // Actions use the whole width, and wrap as the text grows (#3613).
        // Indenting them by the labels' width clipped Aurora Weather.
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(free, |ui| {
                if widgets::flat_button(ui, p, aurora_i18n::tr!("common-personal-lighting"))
                    .on_hover_text(aurora_i18n::tr!("ui-environment-adjust-the-current-sky-for-your-view-only"))
                    .clicked()
                {
                    widgets::toggle_floater(ui.ctx(), "personal_lighting", lighting);
                }
            });
            // each arrow right after its own button: this one the sky's,
            // water's and day cycle's (it leaves my own weather alone)
            if widgets::icon_button(
                ui,
                p,
                "restore",
                aurora_i18n::tr!("ui-environment-return-to-shared-environment"),
                free,
            ) {
                out.push(EnvAction::Shared);
            }
            // the parcel pin beside it: it keeps or forgets this same
            // sky, water and day cycle for the parcel; greyed while RLVa
            // holds the environment, like the lists
            if self.parcel_choice == ParcelChoice::Saved {
                let forget = ui
                    .add_enabled_ui(free, |ui| {
                        widgets::icon_toggle(ui, p, "map-pin-filled", aurora_i18n::tr!("parcel-environment-forget"), true)
                    })
                    .inner;
                if forget && free {
                    out.push(EnvAction::ForgetParcel);
                }
            } else if widgets::icon_button(
                ui,
                p,
                "map-pin-filled",
                aurora_i18n::tr!("parcel-environment-save"),
                free && self.parcel_choice == ParcelChoice::Save,
            ) {
                out.push(EnvAction::SaveParcel);
            }
            // Aurora Weather after them ("Aurora" in the aurora gradient):
            // this viewer's own weather, nothing for a region to set
            let Some(open) = weather_open else {
                return;
            };
            ui.add_space(12.0);
            {
                let font = widgets::control_font(ui, 12.0);
                let label = crate::ui::options::aurora_word(p, aurora_i18n::tr!("ui-weather-aurora"), font, p.ink);
                if ui
                    .add_enabled(free, egui::Button::new(label).min_size(Vec2::new(0.0, 20.0)))
                    .on_hover_text(aurora_i18n::tr!("ui-weather-window-tip"))
                    .clicked()
                {
                    widgets::toggle_floater(ui.ctx(), "aurora_weather", open);
                }
            }
        });
        if let Some(time_of_day) = time_of_day {
            widgets::divider(ui, p);
            ui.horizontal(|ui| {
                paint_selector_label(ui, p, time, "", label_w);
                for (i, name) in [
                    aurora_i18n::tr!("ui-environment-sunrise"),
                    aurora_i18n::tr!("common-midday"),
                    aurora_i18n::tr!("ui-environment-lie-down"),
                    aurora_i18n::tr!("common-midnight"),
                ]
                .iter()
                .enumerate()
                {
                    let preset = i as u8 + 1;
                    let on = time_of_day == preset;
                    let text = RichText::new(*name).size(12.0).color(if on { p.on_accent } else { p.muted });
                    let b = egui::Button::new(text)
                        .fill(if on { p.violet } else { p.raised })
                        .corner_radius(ui.visuals().window_corner_radius)
                        .min_size(Vec2::new(0.0, 20.0));
                    if ui
                        .add_enabled(free, b)
                        .on_hover_text(super::bars::time_of_day()[preset as usize])
                        .clicked()
                    {
                        // FSRepeatedEnvTogglesShared is off by default: the
                        // same preset again stays
                        out.push(EnvAction::Preset(preset));
                    }
                }
            });
        }
        let status = if self.scan_left > 0 {
            aurora_i18n::tr!("ui-environment-loading-inventory-folders", value0 = format!("{}", self.scan_left))
        } else if loading {
            aurora_i18n::tr!("ui-environment-loading-settings").to_owned()
        } else {
            let c = &self.catalog;
            aurora_i18n::tr!(
                "ui-environment-skies-waters-day-cycles",
                value0 = format!("{}", c.sky.len()),
                value1 = format!("{}", c.water.len()),
                value2 = format!("{}", c.day.len())
            )
        };
        ui.label(RichText::new(status).size(11.0).color(p.muted_dim));
    }

    /// One list with its < > arrows.
    fn list_row(&mut self, ui: &mut egui::Ui, p: &Palette, kind: SettingsKind, shown: Shown, width: f32) -> Option<EnvAction> {
        let salt = ("env_list", kind as u8);
        // opened by `settings_list` itself: its combo sits in a child `Ui`,
        // whose ids are not this one's
        if self.open_list == Some(kind) {
            self.open_list = None;
            ui.data_mut(|d| d.insert_temp(demo_open_id(&salt), String::new()));
        }
        if let Some((k, text)) = self.search_list
            && k == kind
        {
            self.search_list = None;
            ui.data_mut(|d| d.insert_temp(demo_open_id(&salt), text.to_owned()));
        }
        settings_list(ui, p, &self.catalog, kind, shown, salt, width, true).map(|pick| match pick {
            ListPick::Item(id) => EnvAction::Pick(kind, id),
            ListPick::Shared => EnvAction::Shared,
        })
    }

    /// Drops "Reset"'s open question: the window that asked it is closed.
    pub fn forget_reset_question(&mut self) {
        self.confirm_reset = false;
    }

    /// "Personal lighting": edits the local sky at once. Returns
    /// [`EnvAction::Shared`] when "Reset" is confirmed.
    pub fn show_lighting(&mut self, ctx: &egui::Context, p: &Palette, eep: &mut EnvSelector, open: &mut bool) -> Option<EnvAction> {
        let mut out = None;
        let screen = ctx.content_rect();
        let pos = egui::pos2(screen.right() - 1150.0, screen.top() + 90.0);
        Floater::new(
            "personal_lighting",
            aurora_i18n::tr!("ui-environment-personal-lighting"),
            pos,
            Vec2::new(400.0, 560.0),
        )
        .fixed()
        .help(aurora_i18n::tr!("ui-environment-adjusts-the-sky-for-your-view-only-other-people"))
        .show(ctx, p, open, |ui| {
            // first and without a local sky: it acts on whatever sky is shown
            light_balance(ui, p, &mut self.balance, self.classic_sky);
            widgets::divider(ui, p);
            let Some(mut s) = eep.personal_sky() else {
                ui.label(
                    RichText::new(aurora_i18n::tr!("ui-environment-no-local-sky-to-edit"))
                        .size(12.0)
                        .color(p.muted),
                );
                return;
            };
            let before = s;
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 5.0);
            ui.spacing_mut().slider_width = 160.0;
            section(ui, p, aurora_i18n::tr!("ui-environment-sky"));
            egui::Grid::new("personal_lighting_colors")
                .num_columns(4)
                .spacing(Vec2::new(8.0, 4.0))
                .show(ui, |ui| {
                    color(ui, p, aurora_i18n::tr!("common-ambient"), &mut s.ambient, SLIDER_SCALE_SUN_AMBIENT);
                    color(
                        ui,
                        p,
                        aurora_i18n::tr!("ui-environment-sun"),
                        &mut s.sunlight,
                        SLIDER_SCALE_SUN_AMBIENT,
                    );
                    ui.end_row();
                    color(
                        ui,
                        p,
                        aurora_i18n::tr!("ui-environment-blue-horizon"),
                        &mut s.blue_horizon,
                        SLIDER_SCALE_BLUE_HORIZON_DENSITY,
                    );
                    color(
                        ui,
                        p,
                        aurora_i18n::tr!("ui-environment-blue-density"),
                        &mut s.blue_density,
                        SLIDER_SCALE_BLUE_HORIZON_DENSITY,
                    );
                    ui.end_row();
                    color(ui, p, aurora_i18n::tr!("ui-environment-clouds"), &mut s.cloud_color, 1.0);
                    ui.end_row();
                });
            slider(
                ui,
                p,
                aurora_i18n::tr!("ui-environment-haze-horizon"),
                &mut s.haze_horizon,
                0.0..=5.0,
            );
            slider(
                ui,
                p,
                aurora_i18n::tr!("ui-environment-haze-density"),
                &mut s.haze_density,
                0.0..=5.0,
            );
            slider(
                ui,
                p,
                aurora_i18n::tr!("ui-environment-cloud-coverage"),
                &mut s.cloud_shadow,
                0.0..=1.0,
            );
            slider(ui, p, aurora_i18n::tr!("ui-environment-cloud-size"), &mut s.cloud_scale, 0.01..=3.0);
            let mut ambiance = s.probe_ambiance;
            if slider(ui, p, aurora_i18n::tr!("ui-environment-probe-ambiance"), &mut ambiance, 0.0..=10.0)
                .on_hover_text(aurora_i18n::tr!(
                    "ui-environment-intensity-of-indirect-environment-lighting-at-zero-hdr-scale"
                ))
                .changed()
            {
                // setReflectionProbeAmbiance: the sky is no longer "classic"
                s.probe_ambiance = ambiance;
                s.can_auto_adjust = false;
            }
            // updateGammaLabel
            let hdr = s.probe_ambiance != 0.0;
            let r = slider(
                ui,
                p,
                if hdr {
                    aurora_i18n::tr!("ui-environment-hdr-scale")
                } else {
                    aurora_i18n::tr!("common-brightness")
                },
                &mut s.gamma,
                0.0..=20.0,
            );
            if hdr {
                r.on_hover_text(aurora_i18n::tr!(
                    "ui-environment-intensity-of-lighting-effects-such-as-realistic-bright-skies"
                ));
            }
            section(ui, p, aurora_i18n::tr!("ui-environment-sun"));
            // floater_adjust_environment's sunbeacon / moonbeacon
            widgets::checkbox(ui, p, &mut self.beacons[0], aurora_i18n::tr!("ui-env-editor-sun-beacon"));
            let (mut az, mut el) = azimuth_elevation(s.sun_rotation);
            let a = slider(ui, p, aurora_i18n::tr!("ui-environment-azimuth"), &mut az, 0.0..=359.99).changed();
            let e = slider(ui, p, aurora_i18n::tr!("ui-environment-elevation"), &mut el, -90.0..=90.0).changed();
            if a || e {
                s.sun_rotation = rotation_from(az, el);
            }
            slider(ui, p, aurora_i18n::tr!("common-scale"), &mut s.sun_scale, 0.25..=20.0);
            // glow: 40..0.2 shown as 0..1.99 (size), focus scaled by -5
            let mut focus = s.glow.z / SLIDER_SCALE_GLOW_B;
            let mut size = 2.0 - s.glow.x / SLIDER_SCALE_GLOW_R;
            let f = slider(ui, p, aurora_i18n::tr!("ui-environment-glare-sharpness"), &mut focus, -2.0..=2.0).changed();
            let z = slider(ui, p, aurora_i18n::tr!("ui-environment-glow-size"), &mut size, 0.0..=1.99).changed();
            if f || z {
                s.glow = Vec3::new((2.0 - size) * SLIDER_SCALE_GLOW_R, 0.0, focus * SLIDER_SCALE_GLOW_B);
            }
            slider(
                ui,
                p,
                aurora_i18n::tr!("ui-environment-star-brightness"),
                &mut s.star_brightness,
                0.0..=500.0,
            );
            section(ui, p, aurora_i18n::tr!("ui-environment-moon"));
            widgets::checkbox(ui, p, &mut self.beacons[1], aurora_i18n::tr!("ui-env-editor-moon-beacon"));
            let (mut az, mut el) = azimuth_elevation(s.moon_rotation);
            let a = slider(ui, p, aurora_i18n::tr!("ui-environment-azimuth"), &mut az, 0.0..=359.99).changed();
            let e = slider(ui, p, aurora_i18n::tr!("ui-environment-elevation"), &mut el, -90.0..=90.0).changed();
            if a || e {
                s.moon_rotation = rotation_from(az, el);
            }
            if let Some(night) = &mut self.night {
                night_sky_rows(ui, p, night);
            }
            ui.add_space(4.0);
            out = foot_reset(ui, p, &mut self.confirm_reset, &mut self.balance);
            if !same_sky(&before, &s) {
                eep.edit_personal(|sky| {
                    *sky = s;
                    true
                });
            }
        });
        if out.is_some() {
            *open = false;
        }
        if !*open {
            self.forget_reset_question();
        }
        out
    }
}

/// Personal Lighting's night sky rows: the same place, latitude and
/// longitude as
/// Preferences › Graphics › Environment (world/night_sky.rs), so a photo's
/// stars can be set from the photo window's light panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NightSkyPick {
    pub place: crate::world::night_sky::SkyPlace,
    pub latitude: f32,
    pub longitude: f32,
    /// The longitude counts (the star hour is the real time).
    pub real_time: bool,
    /// Changed this frame.
    pub changed: bool,
}

fn night_sky_rows(ui: &mut egui::Ui, p: &Palette, night: &mut NightSkyPick) {
    use crate::world::night_sky::SkyPlace;
    section(ui, p, aurora_i18n::tr!("ui-options-night-sky"));
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(130.0, 18.0), egui::Sense::hover());
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            aurora_i18n::tr!("ui-options-night-sky-place"),
            egui::FontId::proportional(12.0),
            p.ink,
        );
        egui::ComboBox::from_id_salt("personal_lighting_sky_place")
            .width(160.0)
            .selected_text(night.place.label())
            .show_choices(ui, |ui| {
                for place in SkyPlace::ALL {
                    night.changed |= widgets::choice_value(ui, &mut night.place, place, place.label()).changed();
                }
            });
    })
    .response
    .on_hover_text(aurora_i18n::tr!("ui-options-night-sky-place-help"));
    if let Some(latitude) = night.place.latitude() {
        night.latitude = latitude;
    }
    if let Some(longitude) = night.place.longitude() {
        night.longitude = longitude;
    }
    // a preset's latitude is shown, greyed; Custom sets its own
    let custom = night.place == SkyPlace::Custom;
    ui.add_enabled_ui(custom, |ui| {
        night.changed |= slider(
            ui,
            p,
            aurora_i18n::tr!("ui-options-night-sky-latitude"),
            &mut night.latitude,
            -90.0..=90.0,
        )
        .changed();
    });
    // the longitude counts with the real time only (Preferences, "Star hour")
    ui.add_enabled_ui(custom && night.real_time, |ui| {
        night.changed |= slider(
            ui,
            p,
            aurora_i18n::tr!("ui-options-night-sky-longitude"),
            &mut night.longitude,
            -180.0..=180.0,
        )
        .on_hover_text(aurora_i18n::tr!("ui-options-night-sky-longitude-help"))
        .changed();
    });
}

/// The foot of "Personal lighting": "Reset" asks once ("Return to shared
/// environment?"), then returns [`EnvAction::Shared`] and sets the light
/// balance (`gains`) back to 1 with it: with gains left on, the picture would
/// not be the shared environment. Only this button does so: the other ways back
/// to the shared environment leave the user's gains.
fn foot_reset(ui: &mut egui::Ui, p: &Palette, asked: &mut bool, gains: &mut [f32; 3]) -> Option<EnvAction> {
    let mut out = None;
    ui.horizontal(|ui| {
        if *asked {
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-environment-return-to-shared-environment-2"))
                    .size(12.0)
                    .color(p.ink),
            );
            if widgets::flat_button(ui, p, aurora_i18n::tr!("common-yes")).clicked() {
                *asked = false;
                *gains = [1.0; 3];
                out = Some(EnvAction::Shared);
            }
            if widgets::flat_button(ui, p, aurora_i18n::tr!("common-no")).clicked() {
                *asked = false;
            }
        } else {
            let hint = format!(
                "{}\n{}",
                aurora_i18n::tr!("ui-environment-close-and-return-to-shared-environment"),
                aurora_i18n::tr!("lighting-reset-also-balance")
            );
            if widgets::flat_button(ui, p, aurora_i18n::tr!("common-reset"))
                .on_hover_text(hint)
                .clicked()
            {
                *asked = true;
            }
        }
    });
    out
}

/// The balance of sunlight, ambient light and reflections (`gains`, in that
/// order). The values are settings, not part of the sky.
fn light_balance(ui: &mut egui::Ui, p: &Palette, gains: &mut [f32; 3], classic_sky: bool) {
    section(ui, p, aurora_i18n::tr!("lighting-balance"));
    if classic_sky {
        ui.label(
            RichText::new(aurora_i18n::tr!("lighting-balance-classic-sky"))
                .size(11.0)
                .color(p.muted),
        );
    }
    let [sun, ambient, reflection] = gains;
    ui.add_enabled_ui(!classic_sky, |ui| {
        gain_slider(ui, p, aurora_i18n::tr!("lighting-sun-gain"), sun, SUN_SCALE).on_hover_text(aurora_i18n::tr!("lighting-sun-gain-help"));
        // (the sky has an "Ambient" of its own further down)
        gain_slider(ui, p, aurora_i18n::tr!("lighting-ambient-gain"), ambient, FILL_SCALE)
            .on_hover_text(aurora_i18n::tr!("lighting-ambient-gain-help"));
        gain_slider(ui, p, aurora_i18n::tr!("lighting-reflection-gain"), reflection, FILL_SCALE)
            .on_hover_text(aurora_i18n::tr!("lighting-reflection-gain-help"));
        ui.horizontal_wrapped(|ui| {
            if let Some(stops) = crate::light_balance::contrast_stops(*sun, *ambient) {
                ui.label(
                    RichText::new(aurora_i18n::tr!(
                        "lighting-contrast",
                        stops = aurora_i18n::number_text(&format!("{stops:+.1}"))
                    ))
                    .size(11.0)
                    .color(p.muted_dim),
                );
            }
            if widgets::flat_button(ui, p, aurora_i18n::tr!("lighting-reset-balance")).clicked() {
                (*sun, *ambient, *reflection) = (1.0, 1.0, 1.0);
            }
        });
    });
}

fn section(ui: &mut egui::Ui, p: &Palette, title: &str) {
    ui.add_space(2.0);
    ui.label(RichText::new(title).size(13.0).strong().color(p.ink));
}

pub(super) fn slider(ui: &mut egui::Ui, p: &Palette, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>) -> egui::Response {
    slider_w(ui, p, label, v, range, 130.0)
}

/// [`slider`] with a wider label column (the sky and water editors).
pub(super) fn slider_w(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    v: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    label_w: f32,
) -> egui::Response {
    ui.horizontal(|ui| {
        slider_label(ui, p, label, label_w);
        // clamped and stepped when moved only: a value off the 0.01 steps
        // (any real sky) stays as it is, and the settings unchanged
        ui.add(widgets::restricted_number(
            egui::Slider::new(v, range)
                .custom_parser(aurora_i18n::parse_number)
                .step_by(0.01)
                .max_decimals(2)
                .clamping(egui::SliderClamping::Edits)
                .trailing_fill(true),
            widgets::TextPolicy::Decimal,
        ))
    })
    .inner
}

fn slider_label(ui: &mut egui::Ui, p: &Palette, label: &str, width: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 18.0), egui::Sense::hover());
    ui.painter().text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(12.0),
        p.ink,
    );
}

/// A [`slider`] for a gain of the light balance: the handle along
/// [`GainScale`] (gain 1 in its middle, finer toward 0), the number the gain
/// itself. The response is the handle's and the number's.
pub(super) fn gain_slider(ui: &mut egui::Ui, p: &Palette, label: &str, gain: &mut f32, scale: GainScale) -> egui::Response {
    ui.horizontal(|ui| {
        slider_label(ui, p, label, 130.0);
        let before = *gain;
        let track = ui.add(
            egui::Slider::from_get_set(0.0..=1.0, |at| {
                if let Some(at) = at {
                    *gain = scale.gain_at(at as f32);
                }
                f64::from(scale.at(*gain))
            })
            .show_value(false)
            // set when moved only, as `slider`: egui's default writes the value
            // back each frame, which would round a saved 2.999 to 3
            .clamping(egui::SliderClamping::Edits)
            // (egui would pull the handle off the pointer, to round places)
            .smart_aim(false)
            .trailing_fill(true),
        );
        // An arrow key moves the gain by a hundredth: by a point of the
        // handle it would stay at 0, and at 1 within the catch.
        // (asked outside `ui.input`, which holds the context's lock)
        let focused = track.has_focus();
        let presses = ui.input(|input| {
            use egui::{Key, accesskit::Action};
            let keys = |key| if focused { input.num_presses(key) as i32 } else { 0 };
            let asked = |action| input.num_accesskit_action_requests(track.id, action) as i32;
            keys(Key::ArrowRight) - keys(Key::ArrowLeft) + asked(Action::Increment) - asked(Action::Decrement)
        });
        if presses != 0 {
            *gain = scale.stepped(before, presses);
        }
        // A screen reader asks for a gain, which egui takes for a place.
        let asked = ui.input(|input| {
            use egui::accesskit::{Action, ActionData};
            input
                .accesskit_action_requests(track.id, Action::SetValue)
                .filter_map(|request| match request.data {
                    Some(ActionData::NumericValue(value)) => Some(value as f32),
                    _ => None,
                })
                // the last of a frame's requests, as egui's own slider
                .last()
        });
        if let Some(asked) = asked {
            *gain = scale.clamp(hundredths(asked));
        }
        // typed or dragged: as `slider`'s number
        let number = ui.add(widgets::restricted_number(
            egui::DragValue::from_get_set(|typed| {
                if let Some(typed) = typed {
                    *gain = scale.clamp(hundredths(typed as f32));
                }
                f64::from(*gain)
            })
            .custom_parser(aurora_i18n::parse_number)
            .range(0.0..=f64::from(scale.top))
            .clamp_existing_to_range(false)
            .speed(0.01)
            .max_decimals(2),
            widgets::TextPolicy::Decimal,
        ));
        // egui's slider and number take a screen reader's request when they
        // are gray too, and take a value that is no number with it.
        let refused = !ui.is_enabled()
            || ui.input(|input| {
                use egui::accesskit::{Action, ActionData};
                [track.id, number.id].into_iter().any(|id| {
                    input
                        .accesskit_action_requests(id, Action::SetValue)
                        .any(|request| matches!(request.data, Some(ActionData::NumericValue(value)) if !value.is_finite()))
                })
            });
        if refused {
            *gain = before;
        }
        // ... and hears the gain and its ends, not the handle's place in 0..1.
        ui.ctx().accesskit_node_builder(track.id, |node| {
            node.set_label(label);
            node.set_numeric_value(f64::from(*gain));
            node.set_max_numeric_value(f64::from(scale.top));
            node.set_numeric_value_step(0.01);
        });
        // the number has the same name as its handle
        ui.ctx().accesskit_node_builder(number.id, |node| node.set_label(label));
        let mut response = track | number;
        if refused {
            // egui has marked the request it took, which is put back above
            response.flags.remove(egui::response::Flags::CHANGED);
        } else if *gain != before {
            response.mark_changed();
        }
        response
    })
    .inner
}

/// A label and its color swatch (LLColorSwatchCtrl) showing `value / scale`,
/// two grid cells.
pub(super) fn color(ui: &mut egui::Ui, p: &Palette, label: &str, value: &mut Vec3, scale: f32) {
    color_w(ui, p, label, value, scale, 122.0);
}

/// [`color`] with a wider label column (the sky and water editors).
pub(super) fn color_w(ui: &mut egui::Ui, p: &Palette, label: &str, value: &mut Vec3, scale: f32, label_w: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(label_w, 20.0), egui::Sense::hover());
    ui.painter().text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(12.0),
        p.ink,
    );
    // linear components, as egui's color button edited them
    let [r, g, b] = (*value / scale).clamp(Vec3::ZERO, Vec3::ONE).to_array();
    let mut srgba = egui::Color32::from(egui::Rgba::from_rgb(r, g, b)).to_srgba_unmultiplied();
    ui.spacing_mut().interact_size = Vec2::new(44.0, 18.0);
    if super::widgets::color_button(ui, p, ("sky_color", label), &mut srgba, false).changed() {
        let linear = egui::Rgba::from(egui::Color32::from_rgb(srgba[0], srgba[1], srgba[2]));
        *value = Vec3::new(linear.r(), linear.g(), linear.b()) * scale;
    }
}

fn same_sky(a: &SkyFrame, b: &SkyFrame) -> bool {
    a.ambient == b.ambient
        && a.blue_horizon == b.blue_horizon
        && a.blue_density == b.blue_density
        && a.sunlight == b.sunlight
        && a.cloud_color == b.cloud_color
        && a.haze_horizon == b.haze_horizon
        && a.haze_density == b.haze_density
        && a.cloud_shadow == b.cloud_shadow
        && a.cloud_scale == b.cloud_scale
        && a.probe_ambiance == b.probe_ambiance
        && a.can_auto_adjust == b.can_auto_adjust
        && a.gamma == b.gamma
        && a.sun_rotation == b.sun_rotation
        && a.sun_scale == b.sun_scale
        && a.glow == b.glow
        && a.star_brightness == b.star_brightness
        && a.moon_rotation == b.moon_rotation
}

/// What was picked in a [`settings_list`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListPick {
    /// A settings item.
    Item(Uuid),
    /// The "Shared environment" entry: sky, water and day cycle back to the
    /// region's or parcel's (FloaterQuickPrefs::onClickResetToRegionDefault).
    Shared,
}

/// One sky, water or day cycle list with its < > arrows (FloaterQuickPrefs'
/// combos and their Prev / Next buttons), `width` wide: what was picked.
/// Also the photo's Light section. `shared_pickable`: the "Shared
/// environment" entry can be picked; the photo's lists keep it a state label,
/// since their reset returns to the user's own environment, which need not
/// be the shared one.
#[allow(clippy::too_many_arguments)]
pub fn settings_list(
    ui: &mut egui::Ui,
    p: &Palette,
    catalog: &SettingsCatalog,
    kind: SettingsKind,
    shown: Shown,
    salt: impl std::hash::Hash + std::fmt::Debug,
    width: f32,
    shared_pickable: bool,
) -> Option<ListPick> {
    let list = catalog.list(kind);
    let second = if kind == SettingsKind::Day {
        aurora_i18n::tr!("common-nothing")
    } else {
        aurora_i18n::tr!("ui-environment-based-on-day-cycle")
    };
    let item = match shown {
        Shown::Item(id) => catalog.choice_of(kind, id),
        _ => None,
    };
    let text = match shown {
        Shown::Shared => aurora_i18n::tr!("ui-environment-shared-environment").to_owned(),
        Shown::DayBased => second.to_owned(),
        Shown::Item(_) => item.map_or_else(
            || aurora_i18n::tr!("ui-environment-inventory-settings").to_owned(),
            |c| c.name.clone(),
        ),
        Shown::Preset(n) => super::bars::time_of_day()
            .get(n as usize)
            .copied()
            .unwrap_or(aurora_i18n::tr!("common-time-of-day"))
            .to_owned(),
        Shown::Personal => aurora_i18n::tr!("ui-environment-personal-lighting").to_owned(),
    };
    let mut picked = None;
    // `width` at most: a long name is cut, never widening its window
    let size = Vec2::new(width, ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_max_width(width);
        // the search text lives with the list; a list that opens starts it
        // empty, with the field focused so typing filters at once
        let combo_id = ui.make_persistent_id(egui::IdSalt::new(&salt));
        let query_id = combo_id.with("search");
        let popup_id = combo_id.with("popup");
        let height_id = combo_id.with("content-height");
        let demo = ui.data_mut(|d| d.remove_temp::<String>(demo_open_id(&salt)));
        if let Some(text) = &demo {
            egui::Popup::open_id(ui.ctx(), popup_id);
            ui.data_mut(|d| d.insert_temp(query_id, text.clone()));
        }
        let open = egui::ComboBox::is_open(ui.ctx(), combo_id);
        let opening = !open || demo.is_some();
        if opening && demo.is_none() {
            ui.data_mut(|d| d.remove_temp::<String>(query_id));
        }
        let mut query: String = ui.data_mut(|d| d.get_temp(query_id)).unwrap_or_default();
        // Give egui the measured height and the button's width before it
        // positions the popup. Filtering keeps an upward list anchored and
        // never feeds a scrollbar's animated width into the next frame.
        if opening && demo.is_none() {
            ui.data_mut(|d| d.remove_temp::<f32>(height_id));
        } else if let Some(wanted) = ui.data(|d| d.get_temp::<f32>(height_id))
            && let Some(mut area) = egui::AreaState::load(ui.ctx(), popup_id)
        {
            area.size = area.size.map(|_| Vec2::new(width, wanted));
            let layer = egui::LayerId::new(egui::Order::Foreground, popup_id);
            ui.ctx().memory_mut(|m| m.areas_mut().set_state(layer, area));
        }
        let margins = egui::Frame::popup(ui.style()).total_margin().sum().y;
        let max_content_height = LIST_H + 40.0;
        let mut content_height = None;
        egui::ComboBox::from_id_salt(salt)
            .width(width)
            .height(max_content_height)
            .selected_text(RichText::new(&text).size(12.0).color(p.ink))
            .truncate()
            // a click in the search field must not close the list
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| {
                // The scroll area's divider and search field fill this width.
                // Derive it from the button, never the previous popup width:
                // a scrollbar otherwise feeds its extra width into each frame.
                // ComboBox owns another scroll area around this content.
                // Reserve its full gutter even while its bar is animating
                // after a filter change, rather than briefly widening the menu.
                let gutter = ui.spacing().scroll.allocated_width();
                ui.set_width((width - egui::Frame::popup(ui.style()).total_margin().sum().x - gutter).max(1.0));
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                // Aurora addition: the Legacy Viewer's lists only jump to
                // the first name starting with the letters typed
                // (LLScrollListCtrl::handleUnicodeCharHere). `search_field`
                // with ↑ ↓ left to the list, so ↓ reaches the names, and
                // the A–Z switch at its end (also an Aurora addition).
                let search = ui
                    .horizontal(|ui| {
                        let width = ui.available_width() - 20.0 - ui.spacing().item_spacing.x;
                        let search = crate::ui::widgets::search_text_edit(ui, p, &mut query, |edit| {
                            edit.hint_text(aurora_i18n::tr!("ui-environment-search-by-name"))
                                .desired_width(width)
                                .event_filter(egui::EventFilter {
                                    horizontal_arrows: true,
                                    vertical_arrows: false,
                                    ..Default::default()
                                })
                        });
                        order_toggle(ui, p);
                        search
                    })
                    .inner;
                if opening {
                    search.request_focus();
                }
                let matches = env_select::matching(list, &query);
                // Enter takes the first match
                let enter = search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if enter && let Some(c) = matches.first() {
                    if shown != Shown::Item(c.asset) {
                        picked = Some(ListPick::Item(c.asset));
                    }
                    ui.close();
                }
                // the search stays put above its own scrolling list
                let searching = !query.trim().is_empty();
                let scroll = crate::ui::scroll_area::ScrollArea::vertical().max_height(LIST_H).show(ui, |ui| {
                    if !searching {
                        // Aurora difference: Firestorm adds "Region default"
                        // disabled (setDefaultPresetsEnabled(false)) and goes
                        // back to it only through its ResetToRegionDefault
                        // button, so the greyed entry reads as unavailable.
                        // Here it does what that button does (the ↺ beside
                        // "Personal lighting"): sky, water and day cycle back
                        // to the shared environment. The second entry ("Based
                        // on day cycle", "Nothing") stays a state label: it
                        // would clear one layer only.
                        let shared = aurora_i18n::tr!("ui-environment-shared-environment");
                        let on = shown == Shown::Shared;
                        if shared_pickable {
                            if widgets::search_list_item(ui, on, RichText::new(shared).size(12.0))
                                .on_hover_text(aurora_i18n::tr!("ui-environment-shared-environment-pick-tip"))
                                .clicked()
                            {
                                // also when this row is the selected one:
                                // another layer may still be the user's own
                                picked = Some(ListPick::Shared);
                                ui.close();
                            }
                        } else {
                            ui.add_enabled(false, egui::Button::selectable(on, RichText::new(shared).size(12.0)));
                        }
                        ui.add_enabled(
                            false,
                            egui::Button::selectable(shown == Shown::DayBased, RichText::new(second).size(12.0)),
                        );
                        widgets::divider(ui, p);
                    } else if matches.is_empty() {
                        // cut to the list's width: the drop-down does not wrap,
                        // and a long query would widen it
                        ui.add(
                            egui::Label::new(
                                RichText::new(aurora_i18n::tr!("ui-environment-no-match", query = query.trim().to_string()))
                                    .size(12.0)
                                    .color(p.muted),
                            )
                            .truncate(),
                        );
                    }
                    for c in matches {
                        let on = shown == Shown::Item(c.asset);
                        if widgets::search_list_item(ui, on, RichText::new(&c.name).size(12.0))
                            .on_hover_text(&c.name)
                            .clicked()
                        {
                            if !on {
                                picked = Some(ListPick::Item(c.asset));
                            }
                            ui.close();
                        }
                    }
                });
                // what the names ask for, not only the part of them that fit
                let cut = scroll.content_size.y.min(LIST_H) - scroll.inner_rect.height();
                content_height = Some(ui.min_rect().height() + cut.max(0.0));
            });
        if let Some(content) = content_height {
            let wanted = (content.min(max_content_height) + margins).min(ui.ctx().content_rect().height());
            ui.data_mut(|d| d.insert_temp(height_id, wanted));
        }
        ui.data_mut(|d| d.insert_temp(query_id, query));
    });
    if widgets::icon_button(ui, p, "caret-left-filled", aurora_i18n::tr!("common-previous"), !list.is_empty()) {
        picked = env_select::step(list, env_select::shown_index(list, shown), false).map(ListPick::Item);
    }
    if widgets::icon_button(ui, p, "caret-right-filled", aurora_i18n::tr!("common-next"), !list.is_empty()) {
        picked = env_select::step(list, env_select::shown_index(list, shown), true).map(ListPick::Item);
    }
    picked
}

/// A list to open on its next frame, with this text in its search field
/// (demo captures).
pub(crate) fn demo_open_id(salt: &(impl std::hash::Hash + std::fmt::Debug)) -> egui::Id {
    egui::Id::unique("env_list_demo_open").with(salt)
}

/// Whether the sky, water and day cycle lists are A–Z (`env_lists_by_name`
/// of the settings), published by the app once per frame like the
/// inventory selectors' sort. Every list of settings items follows it: the
/// selector and the photo's Light section, the editors' Load menus, the
/// parcel and region pickers.
pub fn set_lists_by_name(ctx: &egui::Context, by_name: bool) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("env_lists_by_name"), by_name));
}

pub fn lists_by_name(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(egui::Id::unique("env_lists_by_name"))).unwrap_or_default()
}

/// The choice a list's switch made since the app last saved it.
pub fn take_lists_by_name_change(ctx: &egui::Context) -> Option<bool> {
    ctx.data_mut(|d| d.remove_temp(egui::Id::unique("env_lists_by_name_changed")))
}

fn flip_lists_by_name(ctx: &egui::Context, by_name: bool) {
    set_lists_by_name(ctx, by_name);
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("env_lists_by_name_changed"), by_name));
}

/// The A–Z switch beside a list's search field.
pub fn order_toggle(ui: &mut egui::Ui, p: &Palette) {
    let mut by_name = lists_by_name(ui.ctx());
    let tip = if by_name {
        aurora_i18n::tr!("ui-environment-sorted-by-name")
    } else {
        aurora_i18n::tr!("ui-environment-in-inventory-order")
    };
    if widgets::sort_by_name_toggle(ui, p, &mut by_name, tip) {
        flip_lists_by_name(ui.ctx(), by_name);
    }
}

/// The same switch as the first row of a Load menu, which stays open.
pub fn order_menu_row(ui: &mut egui::Ui, p: &Palette) {
    let mut by_name = lists_by_name(ui.ctx());
    if super::menu::toggle(
        ui,
        p,
        "sort-ascending-letters",
        aurora_i18n::tr!("ui-environment-sort-by-name"),
        &mut by_name,
    ) {
        flip_lists_by_name(ui.ctx(), by_name);
    }
    super::menu::separator(ui, p);
}

/// The place of each settings item in the lists ([`env_select::ranks`]),
/// kept until the inventory, its sort or the lists' order change.
pub struct ListRanks {
    version: (Uuid, Uuid, u64, super::inventory::view::Sort, &'static str, bool),
    ranks: std::collections::HashMap<Uuid, usize>,
}

impl ListRanks {
    pub fn rank(&self, id: Uuid) -> usize {
        self.ranks.get(&id).copied().unwrap_or(usize::MAX)
    }
}

pub fn list_ranks(ctx: &egui::Context, inv: &Inventory) -> std::sync::Arc<ListRanks> {
    let key = egui::Id::unique("env_list_ranks");
    let version = (
        inv.root,
        inv.lib_root,
        inv.generation,
        super::inventory::view::picker_sort(ctx),
        aurora_i18n::language(),
        lists_by_name(ctx),
    );
    if let Some(ranks) = ctx.data(|d| d.get_temp::<std::sync::Arc<ListRanks>>(key))
        && ranks.version == version
    {
        return ranks;
    }
    let order = super::inventory::view::picker_order(ctx, inv);
    let ranks = std::sync::Arc::new(ListRanks {
        version,
        ranks: env_select::ranks(inv, version.5, |id| order.rank(id)),
    });
    ctx.data_mut(|d| d.insert_temp(key, ranks.clone()));
    ranks
}

/// Azimuth and elevation (degrees) of a sun or moon rotation
/// (LLVirtualTrackball::getAzimuthAndElevationDeg).
pub fn azimuth_elevation(q: Quat) -> (f32, f32) {
    let d = q * Vec3::X;
    let mut az = if d.x.abs() > APPROXIMATELY_ZERO || d.y.abs() > APPROXIMATELY_ZERO {
        d.x.atan2(d.y)
    } else {
        0.0
    };
    az -= std::f32::consts::FRAC_PI_2;
    if az < 0.0 {
        az += std::f32::consts::TAU;
    }
    (az.to_degrees(), d.z.clamp(-1.0, 1.0).asin().to_degrees())
}

/// The rotation for an azimuth and elevation (degrees): elevation about Y,
/// then azimuth about Z (onSunAzimElevChanged).
pub fn rotation_from(azimuth: f32, elevation: f32) -> Quat {
    let az = azimuth.to_radians();
    let mut el = elevation.to_radians();
    if el.abs() < APPROXIMATELY_ZERO {
        el = APPROXIMATELY_ZERO;
    }
    Quat::from_rotation_z(-az) * Quat::from_rotation_y(-el)
}

/// The compass point nearest `degrees` (clockwise from north).
pub(crate) fn compass_point(degrees: f32) -> String {
    let i = ((degrees.rem_euclid(360.0) + 22.5) / 45.0) as usize % 8;
    match i {
        0 => aurora_i18n::tr!("ui-weather-compass-n"),
        1 => aurora_i18n::tr!("ui-weather-compass-ne"),
        2 => aurora_i18n::tr!("ui-weather-compass-e"),
        3 => aurora_i18n::tr!("ui-weather-compass-se"),
        4 => aurora_i18n::tr!("ui-weather-compass-s"),
        5 => aurora_i18n::tr!("ui-weather-compass-sw"),
        6 => aurora_i18n::tr!("ui-weather-compass-w"),
        _ => aurora_i18n::tr!("ui-weather-compass-nw"),
    }
    .to_string()
}

/// The names of the aurora's colours, in [`crate::weather::AuroraColours::ALL`] order.
pub(crate) fn colour_names() -> [&'static str; 4] {
    [
        aurora_i18n::tr!("ui-weather-northern-lights-green"),
        aurora_i18n::tr!("ui-weather-northern-lights-violet"),
        aurora_i18n::tr!("ui-weather-northern-lights-red"),
        aurora_i18n::tr!("ui-weather-northern-lights-aurora"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::widgets::elide_tests::{Frames, painted};

    fn selector_modes_id() -> egui::Id {
        egui::Id::unique("environment-selector-width-modes-test")
    }

    pub(super) fn record_selector_mode(ui: &egui::Ui, fill_row: bool) {
        ui.data_mut(|d| {
            if let Some(mut modes) = d.get_temp::<Vec<bool>>(selector_modes_id()) {
                modes.push(fill_row);
                d.insert_temp(selector_modes_id(), modes);
            }
        });
    }

    #[test]
    fn selector_entry_points_choose_their_own_width_mode() {
        let theme = crate::theme::Theme::default();
        let p = theme.palette();

        for standalone in [false, true] {
            let ctx = egui::Context::default();
            theme.apply(&ctx, 1.0);
            let mut environment = EnvironmentUi::default();
            let mut lighting = false;
            let mut open = true;
            let mut weather = WeatherSettings::default();
            let mut sea = crate::weather::sea::SeaSettings::default();
            let mut water = crate::settings::WaterEffectsSettings::default();
            let sea_now = aurora_render::water_sea::Sea::default();

            ctx.data_mut(|d| d.insert_temp(selector_modes_id(), Vec::<bool>::new()));

            for _ in 0..3 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 800.0))),
                        ..Default::default()
                    },
                    |ui| {
                        if standalone {
                            environment.show_selector(
                                ui.ctx(),
                                &p,
                                LocalView::SHARED,
                                false,
                                0,
                                &mut open,
                                &mut lighting,
                                &mut weather,
                                &mut sea,
                                &mut water,
                                &sea_now,
                            );
                        } else {
                            environment.selector_body(
                                ui,
                                &p,
                                LocalView::SHARED,
                                false,
                                Some(0),
                                LABEL_W,
                                &mut lighting,
                                None,
                                &mut Vec::new(),
                            );
                        }
                    },
                );
                output.textures_delta.clear();
            }

            let modes = ctx.data_mut(|d| d.remove_temp::<Vec<bool>>(selector_modes_id())).unwrap();
            assert!(modes.len() >= 3, "selector rows were not exercised");
            assert!(modes.iter().all(|&mode| mode == standalone), "unexpected modes: {modes:?}");
        }
    }

    #[test]
    fn standalone_selector_uses_remaining_row_width() {
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let catalog = SettingsCatalog::default();

        for text_size in [1.0, 1.5, 2.0] {
            for row_width in [420.0, 480.0] {
                for fill_row in [false, true] {
                    let ctx = egui::Context::default();
                    theme.apply(&ctx, text_size);

                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 800.0))),
                            ..Default::default()
                        },
                        |ui| {
                            ui.allocate_ui_with_layout(
                                Vec2::new(row_width, 30.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 6.0);
                                    paint_selector_label(ui, &p, "Water environment", "", 120.0);
                                    ui.add_enabled_ui(true, |ui| {
                                        let right = ui.available_rect_before_wrap().right();
                                        let width = selector_combo_width(ui, fill_row);

                                        if fill_row {
                                            assert!(width > COMBO_W);
                                        } else {
                                            assert_eq!(width, COMBO_W);
                                        }

                                        settings_list(
                                            ui,
                                            &p,
                                            &catalog,
                                            SettingsKind::Water,
                                            Shown::Shared,
                                            "selector_width_test",
                                            width,
                                            true,
                                        );

                                        let remaining = right - ui.min_rect().right();

                                        assert!(remaining >= -1.0, "selector exceeds row by {} points", -remaining,);

                                        if fill_row {
                                            assert!(remaining.abs() <= 1.0, "unused row width: {remaining}",);
                                        } else {
                                            assert!(remaining > 1.0);
                                        }
                                    });
                                },
                            );
                        },
                    );
                    output.textures_delta.clear();
                }
            }
        }
    }

    #[test]
    fn scrolling_environment_popup_keeps_its_width_across_frames_and_filtering() {
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let catalog = SettingsCatalog {
            sky: (0..60)
                .map(|n| env_select::SettingsChoice {
                    item: Uuid::from_u128(n + 1),
                    asset: Uuid::from_u128(n + 101),
                    name: format!("A very long environment name for the scrolling sky list {n}"),
                })
                .collect(),
            ..Default::default()
        };
        for text_size in [1.0, 1.5, 2.0] {
            let ctx = egui::Context::default();
            theme.apply(&ctx, text_size);
            let salt = "stable_environment_popup";
            let mut baseline = None::<f32>;
            for frame in 0..80 {
                if [0, 30, 40].contains(&frame) {
                    let query = if frame == 30 { "not found" } else { "" };
                    ctx.data_mut(|d| d.insert_temp(demo_open_id(&salt), query.to_owned()));
                }
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 800.0))),
                        ..Default::default()
                    },
                    |ui| {
                        settings_list(ui, &p, &catalog, SettingsKind::Sky, Shown::Shared, salt, 240.0, true);
                    },
                );
                output.textures_delta.clear();
                let popup = ctx.memory(|m| m.areas().top_layer_id(egui::Order::Foreground)).expect("popup open");
                let rect = egui::AreaState::load(&ctx, popup.id).expect("popup area").rect();
                if frame == 10 {
                    baseline = Some(rect.width());
                }
                if frame >= 10 {
                    assert!(
                        (rect.width() - baseline.unwrap()).abs() < 2.0,
                        "text size {text_size}, frame {frame}: {rect:?}, initial {baseline:?}"
                    );
                    assert!(rect.width() < 280.0, "the popup stays near its 240 px button: {rect:?}");
                }
            }
        }
    }

    /// Clicks the `label` row of an open sky list showing `shown`: what the
    /// list returns.
    fn click_in_open_list(shown: Shown, shared_pickable: bool, label: &str) -> Option<ListPick> {
        fn text_rect(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(egui::Rect::from_min_size(t.pos, t.galley.size())),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| text_rect(s, label)),
                _ => None,
            }
        }
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let catalog = SettingsCatalog {
            sky: (0..3)
                .map(|n| env_select::SettingsChoice {
                    item: Uuid::from_u128(n + 1),
                    asset: Uuid::from_u128(n + 101),
                    name: format!("Sky {n}"),
                })
                .collect(),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        theme.apply(&ctx, 1.0);
        let salt = "pick_shared_environment";
        ctx.data_mut(|d| d.insert_temp(demo_open_id(&salt), String::new()));
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>| {
            time += 0.1;
            let mut picked = None;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 800.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    picked = settings_list(ui, &p, &catalog, SettingsKind::Sky, shown, salt, COMBO_W, shared_pickable);
                },
            );
            (crate::ui::login::test_output(output), picked)
        };
        for _ in 0..4 {
            frame(Vec::new());
        }
        let (out, _) = frame(Vec::new());
        // the last one drawn: the open list's row, over the list's own button
        let pos = out
            .shapes
            .iter()
            .filter_map(|s| text_rect(&s.shape, label))
            .next_back()
            .unwrap_or_else(|| panic!("no row {label}"))
            .center();
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(vec![egui::Event::PointerMoved(pos)]);
        let (_, down) = frame(vec![button(true)]);
        let (_, up) = frame(vec![button(false)]);
        down.or(up)
    }

    #[test]
    fn shared_environment_can_be_picked_from_a_list() {
        let shared = aurora_i18n::tr!("ui-environment-shared-environment");
        let picked_sky = Shown::Item(Uuid::from_u128(102));
        assert_eq!(click_in_open_list(picked_sky, true, shared), Some(ListPick::Shared));
        assert_eq!(click_in_open_list(Shown::Preset(2), true, shared), Some(ListPick::Shared));
        assert_eq!(click_in_open_list(Shown::Personal, true, shared), Some(ListPick::Shared));
        // this list already shared: another one may not be
        assert_eq!(click_in_open_list(Shown::Shared, true, shared), Some(ListPick::Shared));
        // the photo's lists keep it a state label
        assert_eq!(click_in_open_list(picked_sky, false, shared), None);
        // the second entry stays a state label everywhere
        let day_based = aurora_i18n::tr!("ui-environment-based-on-day-cycle");
        assert_eq!(click_in_open_list(picked_sky, true, day_based), None);
        // an item is still picked as before
        assert_eq!(
            click_in_open_list(picked_sky, true, "Sky 0"),
            Some(ListPick::Item(Uuid::from_u128(101)))
        );
    }

    #[test]
    fn selector_label_column_fits_water_environment() {
        let ctx = egui::Context::default();
        let mut width = 0.0;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                ..Default::default()
            },
            |ctx| {
                // English whatever the language of the PC running the test
                // (`tr!` follows it: "Env. eau" fits the old column)
                egui::CentralPanel::default().show(ctx, |ui| {
                    width = label_column_w(
                        ui.ctx(),
                        &[
                            aurora_i18n::text_in("en", "ui-environment-sky-environment"),
                            aurora_i18n::text_in("en", "ui-environment-water-environment"),
                            aurora_i18n::text_in("en", "extra-day-night"),
                            aurora_i18n::text_in("en", "ui-environment-time"),
                        ],
                    );
                });
            },
        );
        // the font atlas of the first frame: dropped uncleared, it panics
        // under debug assertions (`--profile ci`, the merge queue)
        output.textures_delta.clear();
        assert!(
            width > LABEL_W,
            "English Water environment needs more than the old {LABEL_W} px column, got {width}"
        );
        let water = aurora_i18n::text_in("en", "ui-environment-water-environment");
        let water_w = ctx.fonts_mut(|f| {
            f.layout_no_wrap(water.to_owned(), egui::FontId::proportional(LABEL_FONT), egui::Color32::PLACEHOLDER)
                .size()
                .x
        });
        assert!(width + 0.5 >= water_w, "column {width} must cover {water} ({water_w})");
    }

    #[test]
    fn an_open_list_grows_as_inventory_arrives_and_stays_anchored_after_filtering() {
        let theme = crate::theme::Theme::default();
        let palette = theme.palette();
        let empty = SettingsCatalog::default();
        let loaded = SettingsCatalog {
            sky: (0..30)
                .map(|n| env_select::SettingsChoice {
                    item: Uuid::from_u128(n + 1),
                    asset: Uuid::from_u128(n + 101),
                    name: format!("Sky {n}"),
                })
                .collect(),
            ..Default::default()
        };
        for below in [true, false] {
            let ctx = egui::Context::default();
            theme.apply(&ctx, 1.0);
            let salt = "streaming_environment_list";
            let frame = |catalog: &SettingsCatalog, search: Option<&str>| {
                if let Some(search) = search {
                    ctx.data_mut(|d| d.insert_temp(demo_open_id(&salt), search.to_owned()));
                }
                for _ in 0..4 {
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 800.0))),
                        ..Default::default()
                    };
                    let mut output = ctx.run_ui(input, |ui| {
                        ui.add_space(if below { 20.0 } else { 740.0 });
                        settings_list(ui, &palette, catalog, SettingsKind::Sky, Shown::Shared, salt, COMBO_W, true);
                    });
                    output.textures_delta.clear();
                }
                let popup = ctx.memory(|m| m.areas().top_layer_id(egui::Order::Foreground)).expect("open popup");
                egui::AreaState::load(&ctx, popup.id).expect("popup area").rect()
            };
            let initial = frame(&empty, Some(""));
            let full = frame(&loaded, None);
            assert!(full.height() > initial.height() + 180.0, "new inventory: {initial:?} -> {full:?}");
            let filtered = frame(&loaded, Some("no such sky"));
            let restored = frame(&loaded, Some(""));
            assert!(filtered.height() + 180.0 < full.height());
            assert!((restored.height() - full.height()).abs() < 2.0);
            let edge = |r: egui::Rect| if below { r.top() } else { r.bottom() };
            assert!((edge(initial) - edge(full)).abs() < 2.0 && (edge(filtered) - edge(restored)).abs() < 2.0);
        }
    }

    #[test]
    fn azimuth_and_elevation_round_trip() {
        for (az, el) in [(0.0f32, 30.0f32), (30.0, 10.0), (135.0, -20.0), (270.0, 60.0), (359.0, 1.0)] {
            let q = rotation_from(az, el);
            let (a, e) = azimuth_elevation(q);
            assert!((a - az).abs() < 0.01 || (a - az).abs() > 359.9, "{az} -> {a}");
            assert!((e - el).abs() < 0.01, "{el} -> {e}");
            // elevation lifts the direction, azimuth turns it clockwise from east
            let d = q * Vec3::X;
            assert!((d.z - el.to_radians().sin()).abs() < 1e-5);
        }
        let d = rotation_from(90.0, 0.0) * Vec3::X;
        assert!(d.y < -0.99, "90° is south of east: {d}");
        let (_, e) = azimuth_elevation(rotation_from(0.0, 90.0));
        assert!((e - 90.0).abs() < 0.1, "{e}");
    }

    #[test]
    fn light_balance_drawn_changes_nothing() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut gains = [6.543, 0.0, 2.999];
        for _ in 0..3 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                light_balance(ui, &p, &mut gains, false);
                light_balance(ui, &p, &mut gains, true);
            });
            output.textures_delta.clear();
        }
        assert_eq!(gains, [6.543, 0.0, 2.999]);
    }

    /// A sunlight gain slider, its handle's travel as wide as in "Personal
    /// lighting": the rect from the rail's left end to the number's right.
    fn draw_gain(ui: &mut egui::Ui, gain: &mut f32) -> egui::Response {
        let p = crate::theme::Theme::default().palette();
        ui.spacing_mut().slider_width = 160.0;
        gain_slider(ui, &p, "gain", gain, SUN_SCALE)
    }

    fn gain_frame(frames: &mut Frames, gain: &mut f32, events: Vec<egui::Event>) -> egui::Response {
        let mut response = None;
        frames.run(events, |ui| response = Some(draw_gain(ui, gain)));
        response.expect("drawn")
    }

    fn pointer(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    fn key(key: egui::Key, pressed: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Default::default(),
        }
    }

    #[test]
    fn a_gain_slider_reaches_its_ends_and_has_one_in_its_middle() {
        for (x, expected) in [(0.5, 0.0), (80.0, 1.0), (159.5, 8.0)] {
            let (mut frames, mut gain) = (Frames::new(), 0.5);
            let rect = gain_frame(&mut frames, &mut gain, Vec::new()).rect;
            let pos = egui::pos2(rect.left() + x, rect.center().y);
            frames.click(pos, |ui| {
                draw_gain(ui, &mut gain);
            });
            assert_eq!(gain, expected, "pressed at {x}");
        }
    }

    #[test]
    fn a_small_drag_in_the_middle_of_a_gain_slider_does_not_skip_one() {
        for offset in [0.0, 0.25, 0.5, 0.75] {
            let (mut frames, mut gain) = (Frames::new(), 1.0);
            let rect = gain_frame(&mut frames, &mut gain, Vec::new()).rect;
            let at = |x: f32| egui::pos2(rect.left() + x + offset, rect.center().y);
            let down = vec![egui::Event::PointerMoved(at(60.0)), pointer(at(60.0), true)];
            gain_frame(&mut frames, &mut gain, down);
            let seen: Vec<f32> = (60..=100)
                .map(|x| {
                    gain_frame(&mut frames, &mut gain, vec![egui::Event::PointerMoved(at(x as f32))]);
                    gain
                })
                .collect();
            assert!(seen.windows(2).all(|pair| pair[0] <= pair[1]), "{seen:?}");
            assert!(seen[0] < 1.0 && seen[seen.len() - 1] > 1.0, "{seen:?}");
            assert!(seen.contains(&1.0), "offset {offset}: {seen:?}");
        }
    }

    #[test]
    fn arrow_keys_step_a_gain_slider_by_a_hundredth_at_zero_and_one() {
        use egui::Key::{ArrowLeft, ArrowRight};
        let (mut frames, mut gain) = (Frames::new(), 0.0);
        let handle = gain_frame(&mut frames, &mut gain, Vec::new()).id;
        frames.ctx.memory_mut(|m| m.request_focus(handle));
        // (a frame with the focus: the arrows then stay with the handle)
        gain_frame(&mut frames, &mut gain, Vec::new());
        for (from, arrow, to) in [
            (0.0, ArrowRight, 0.01),
            (0.01, ArrowLeft, 0.0),
            (1.0, ArrowRight, 1.01),
            (1.0, ArrowLeft, 0.99),
            (1.01, ArrowLeft, 1.0),
            (8.0, ArrowRight, 8.0),
        ] {
            gain = from;
            gain_frame(&mut frames, &mut gain, vec![key(arrow, true)]);
            gain_frame(&mut frames, &mut gain, vec![key(arrow, false)]);
            assert_eq!(gain, to, "{arrow:?} from {from}");
        }
    }

    #[test]
    fn the_wheel_leaves_a_gain_slider_alone() {
        for value in [0.0, 1.0] {
            let (mut frames, mut gain) = (Frames::new(), value);
            let rect = gain_frame(&mut frames, &mut gain, Vec::new()).rect;
            for x in [rect.left() + 40.0, rect.right() - 10.0] {
                let over = egui::Event::PointerMoved(egui::pos2(x, rect.center().y));
                let turn = egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, 1.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: Default::default(),
                };
                gain_frame(&mut frames, &mut gain, vec![over, turn]);
                gain_frame(&mut frames, &mut gain, Vec::new());
            }
            assert_eq!(gain, value);
        }
    }

    #[test]
    fn a_screen_reader_hears_and_sets_the_gain_not_the_handle() {
        use egui::accesskit::{Action, ActionData, ActionRequest, TreeId};
        let (mut frames, mut gain) = (Frames::new(), 1.0);
        frames.ctx.enable_accesskit();
        let handle = gain_frame(&mut frames, &mut gain, Vec::new()).id;
        let heard = |frames: &mut Frames, gain: &mut f32| {
            let (_, platform) = frames.run_with_output(Vec::new(), |ui| {
                draw_gain(ui, gain);
            });
            let update = platform.accesskit_update.expect("a tree");
            let (_, node) = update
                .nodes
                .iter()
                .find(|(id, _)| *id == handle.accesskit_id())
                .expect("the handle");
            (node.label().map(str::to_owned), node.numeric_value(), node.max_numeric_value())
        };
        assert_eq!(heard(&mut frames, &mut gain), (Some("gain".to_owned()), Some(1.0), Some(8.0)));
        let request = |action, data| {
            egui::Event::AccessKitActionRequest(ActionRequest {
                action,
                target_tree: TreeId::ROOT,
                target_node: handle.accesskit_id(),
                data,
            })
        };
        for (action, data, expected) in [
            (Action::SetValue, Some(ActionData::NumericValue(2.5)), 2.5),
            (Action::SetValue, Some(ActionData::NumericValue(20.0)), 8.0),
            (Action::SetValue, Some(ActionData::NumericValue(0.5)), 0.5),
            (Action::Increment, None, 0.51),
            (Action::Decrement, None, 0.5),
        ] {
            gain_frame(&mut frames, &mut gain, vec![request(action, data)]);
            assert_eq!(gain, expected, "{action:?}");
            assert_eq!(heard(&mut frames, &mut gain).1, Some(f64::from(expected)));
        }
        // of two requests in one frame the last one holds
        let two = [3.0, 4.0].map(|value| request(Action::SetValue, Some(ActionData::NumericValue(value))));
        gain_frame(&mut frames, &mut gain, two.to_vec());
        assert_eq!(gain, 4.0);
        gain_frame(
            &mut frames,
            &mut gain,
            vec![request(Action::SetValue, Some(ActionData::NumericValue(0.5)))],
        );
        // The number beside the handle can be asked too. Neither takes a value
        // that is no number, and gray ones take nothing.
        let (_, platform) = frames.run_with_output(Vec::new(), |ui| {
            draw_gain(ui, &mut gain);
        });
        let nodes = platform.accesskit_update.expect("a tree").nodes;
        let (number, node) = nodes
            .iter()
            .find(|(_, node)| node.role() == egui::accesskit::Role::SpinButton)
            .expect("the number");
        assert_eq!(node.label(), Some("gain"));
        let set = |value| (Action::SetValue, Some(ActionData::NumericValue(value)));
        for target in [handle.accesskit_id(), *number] {
            for (gray, (action, data)) in [
                (false, set(f64::NAN)),
                (false, set(f64::INFINITY)),
                (false, set(f64::NEG_INFINITY)),
                (true, set(3.0)),
                (true, (Action::Increment, None)),
                (true, (Action::Decrement, None)),
            ] {
                let request = egui::Event::AccessKitActionRequest(ActionRequest {
                    action,
                    target_tree: TreeId::ROOT,
                    target_node: target,
                    data: data.clone(),
                });
                let mut changed = false;
                frames.run(vec![request], |ui| {
                    if gray {
                        ui.disable();
                    }
                    changed |= draw_gain(ui, &mut gain).changed();
                });
                assert_eq!((gain, changed), (0.5, false), "{action:?} {data:?}, gray: {gray}");
            }
        }
    }

    #[test]
    fn a_gain_can_be_typed() {
        for (typed, expected) in [("2.5", 2.5), ("9", 8.0), ("0", 0.0), ("1.234", 1.23)] {
            let (mut frames, mut gain) = (Frames::new(), 1.0);
            let rect = gain_frame(&mut frames, &mut gain, Vec::new()).rect;
            frames.click(egui::pos2(rect.right() - 10.0, rect.center().y), |ui| {
                draw_gain(ui, &mut gain);
            });
            gain_frame(&mut frames, &mut gain, Vec::new());
            gain_frame(&mut frames, &mut gain, vec![egui::Event::Text(typed.to_owned())]);
            gain_frame(&mut frames, &mut gain, vec![key(egui::Key::Enter, true)]);
            gain_frame(&mut frames, &mut gain, Vec::new());
            assert_eq!(gain, expected, "typed {typed}");
        }
    }

    /// Clicks the foot's "Reset", then `answer` under its question: what the
    /// window asks of the app, and the gains afterwards.
    fn answer_the_foot_reset(answer: &str) -> (Option<EnvAction>, [f32; 3]) {
        let mut frames = Frames::new();
        let p = crate::theme::Theme::default().palette();
        let (mut asked, mut gains, mut out) = (false, [3.0, 0.5, 0.0], None);
        for label in [aurora_i18n::tr!("common-reset"), answer] {
            let mut draw = |ui: &mut egui::Ui| out = foot_reset(ui, &p, &mut asked, &mut gains).or(out);
            let texts = frames.run(Vec::new(), &mut draw);
            frames.click(painted(&texts, label).rect.center(), &mut draw);
        }
        assert!(!asked, "the question is answered");
        (out, gains)
    }

    #[test]
    fn a_confirmed_foot_reset_sets_the_light_balance_back() {
        let (out, gains) = answer_the_foot_reset(aurora_i18n::tr!("common-yes"));
        assert_eq!(out, Some(EnvAction::Shared));
        assert_eq!(gains, [1.0, 1.0, 1.0]);
    }

    #[test]
    fn a_declined_foot_reset_keeps_the_light_balance() {
        let (out, gains) = answer_the_foot_reset(aurora_i18n::tr!("common-no"));
        assert_eq!(out, None);
        assert_eq!(gains, [3.0, 0.5, 0.0]);
    }

    /// The lists' own way back to the shared environment (the restore button,
    /// also in Quick preferences) is not the foot's "Reset".
    #[test]
    fn the_lists_shared_environment_keeps_the_light_balance() {
        let mut frames = Frames::new();
        let p = crate::theme::Theme::default().palette();
        let mut window = EnvironmentUi {
            balance: [3.0, 0.5, 0.0],
            ..Default::default()
        };
        let (mut lighting, mut out) = (false, Vec::new());
        let mut draw = |ui: &mut egui::Ui| {
            ui.set_max_width(360.0);
            window.selector_body(ui, &p, LocalView::SHARED, false, None, 100.0, &mut lighting, None, &mut out);
        };
        let texts = frames.run(Vec::new(), &mut draw);
        // the restore button stands right after "Personal lighting…"
        let button = painted(&texts, aurora_i18n::tr!("common-personal-lighting")).rect;
        for x in (8..40).step_by(4) {
            frames.click(egui::pos2(button.right() + x as f32, button.center().y), &mut draw);
        }
        assert!(out.contains(&EnvAction::Shared), "the restore button was not hit: {out:?}");
        assert_eq!(window.balance, [3.0, 0.5, 0.0]);
    }
}
