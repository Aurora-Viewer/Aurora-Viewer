//! The Aurora Weather window: the weather drawn for this viewer only
//! (Aurora's own: the Legacy Viewer has none). A summary of the sky shown
//! now with the main switch on its right; cards in as many columns as the
//! window's width holds, one to five (narrowed, the right ones go under the
//! left ones): what falls and what it leaves on the ground; the wind (with
//! its compass), thunder and the northern lights (with their preview), each
//! switch on its title row greying its card; the quality and the clean-up
//! and snow-fill actions at the foot. The window resizes by its edges: the
//! summary stays on top and the foot at the bottom, the cards scrolling
//! between them.
//!
//! The settings are those of [`WeatherSettings`], unchanged: this module is
//! their window only. With "Let Aurora decide" on (the Auto card, on top),
//! the cards it decides show its weather, greyed (`weather::auto`).

use super::environment::{colour_names, compass_point};
use super::widgets;
use crate::theme::Palette;
use crate::weather::auto::AutoWeather;
use crate::weather::auto::climate::Trait;
use crate::weather::auto::model::{DayType, SnowRule};
use crate::weather::fog::{FOG_ANISOTROPY, FOG_HEIGHT};
use crate::weather::{
    AuroraColours, DEEP_SNOW_REACH, FogTier, PUDDLE_DISTANCE, Precipitation, SNOW_DISTANCE, WeatherQuality, WeatherSettings,
};
use egui::{Align, Layout, RichText, Sense, Stroke, Vec2};

/// The window's size when it first opens: two columns of cards, all of
/// them shown (the floater keeps it within the screen).
pub const WINDOW_SIZE: Vec2 = Vec2::new(700.0, 880.0);
/// The smallest it resizes to: one column of cards, the summary, a card's
/// first rows and the foot.
pub const WINDOW_MIN_SIZE: Vec2 = Vec2::new(360.0, 320.0);
/// The least width of a column of cards at a text scale of 1: one more
/// column fits each time the body widens by this much (and a gap).
pub(crate) const COLUMN_MIN_W: f32 = 300.0;
/// Narrower than this body width at a text scale of 1, the summary
/// compacts: a smaller picture and title.
const COMPACT_SUMMARY_W: f32 = 520.0;
/// The side of the summary's picture of the sky, and in a compact summary.
const SKY_TILE: f32 = 72.0;
const SKY_TILE_COMPACT: f32 = 44.0;
/// The side of the wind's compass, at most and at least.
const COMPASS: f32 = 112.0;
const COMPASS_MIN: f32 = 84.0;
/// The height of the northern lights' preview.
const AURORA_PREVIEW_H: f32 = 70.0;
/// The size of a row's label and of its value.
const LABEL_SIZE: f32 = 12.5;
pub(crate) const VALUE_SIZE: f32 = 12.0;
/// The size of the words under a slider's ends.
pub(crate) const ENDS_SIZE: f32 = 11.0;
/// The compass steps of the wind's direction (degrees), as its slider had.
const DIRECTION_STEP: f32 = 5.0;

/// What the window asks the app to do, besides the settings it edits.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WeatherActions {
    /// Clean up: the snow lying, the wet ground and puddles, the footprints
    /// and the snow on avatars go at once.
    pub clean: bool,
    /// The snow lies everywhere as deep as a long snowfall leaves it.
    pub fill: bool,
}

/// The window, at `pos`: resized by its edges, its body laid out in its
/// exact rect (`steady_size`) so that nothing in it, rounded to the screen's
/// pixels, measures past the window: at 127 % the columns came out a point
/// wider than it, and a resize took that for the least width the window
/// could have (a window widened into more columns could not be narrowed).
pub fn floater<'a>(pos: egui::Pos2) -> widgets::Floater<'a> {
    let mut floater = widgets::Floater::new("aurora_weather", aurora_i18n::tr!("ui-weather-aurora"), pos, WINDOW_SIZE)
        .help(aurora_i18n::tr!("ui-weather-window-help"))
        .steady_size();
    floater.min_size = WINDOW_MIN_SIZE;
    floater
}

/// The window's body, in the window of [`floater`]: the summary on top and
/// the foot at the bottom (`widgets::above_footer`, the foot's height as it
/// was drawn), the cards scrolling between them in as many columns as its
/// width holds.
pub fn body(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings, auto: &AutoWeather) -> WeatherActions {
    let before = w.clone();
    let mut actions = WeatherActions::default();
    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
    summary(ui, p, w, auto);
    ui.add_space(4.0);
    let one_row = foot_in_one_row(ui, w);
    let (mut list, footer) = widgets::above_footer(ui);
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("weather_cards")
        .auto_shrink([false, false])
        .show(&mut list, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            // Aurora deciding the weather (and turning it on): first, never
            // greyed
            auto_card(ui, p, w, auto);
            ui.add_space(4.0);
            // what Aurora's weather will do, while it decides
            if w.enabled
                && auto_on(w)
                && let Some(f) = auto.forecast()
            {
                forecast_card(ui, p, w, f);
                ui.add_space(4.0);
            }
            // the presets set everything together (and turn the weather on):
            // above the cards, never greyed
            presets_card(ui, p, w);
            ui.add_space(4.0);
            // the main switch off, every card is greyed, its settings kept
            ui.add_enabled_ui(w.enabled, |ui| cards(ui, p, w, auto));
        });
    footer.show(ui, |ui| foot(ui, p, w, &mut actions, one_row));
    if *w != before {
        w.take_over(&before);
        w.touched = true;
    }
    actions
}

/// The cards, in the order they stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Card {
    Precipitation,
    Ground,
    Fog,
    Wind,
    Tint,
    Debris,
    Thunder,
    NorthernLights,
}

/// How many columns of cards a body `width` wide holds, each at least
/// `column_min` wide: 1 to 5.
pub(crate) fn column_count(width: f32, gap: f32, column_min: f32) -> usize {
    (((width + gap) / (column_min + gap)).floor() as usize).clamp(1, 5)
}

/// The cards of each of `n` columns, left to right: what falls and what it
/// leaves together, then the fog, then the wind and thunder, then the
/// northern lights; narrowed, the right columns go under the left ones.
fn layout(n: usize) -> &'static [&'static [Card]] {
    use Card::*;
    match n {
        0 | 1 => &[&[Precipitation, Tint, Ground, Fog, Wind, Debris, Thunder, NorthernLights]],
        2 => &[&[Precipitation, Tint, Ground, Fog], &[Wind, Debris, Thunder, NorthernLights]],
        3 => &[&[Precipitation, Tint, Ground], &[Fog, Wind], &[Debris, Thunder, NorthernLights]],
        4 => &[&[Precipitation, Tint], &[Ground, Fog], &[Wind, Debris], &[Thunder, NorthernLights]],
        _ => &[
            &[Precipitation, Tint],
            &[Ground],
            &[Fog],
            &[Wind, Debris],
            &[Thunder, NorthernLights],
        ],
    }
}

/// The cards in as many columns as the width holds (wider columns at a
/// larger text scale), each laid out in its own rect, its width a whole
/// number of the screen's pixels: the room the columns take is what they
/// are given, whatever a card measures (egui's `columns` rounded their
/// edges past it).
fn cards(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings, auto: &AutoWeather) {
    // Aurora's weather for the cards it decides, once a frame (without the
    // saved presets, which only the Presets card shows)
    let shown = (w.enabled && auto_on(w)).then(|| {
        let saved = std::mem::take(&mut w.saved);
        let mut s = w.clone();
        w.saved = saved;
        s.auto.on = true;
        auto.apply(&mut s);
        s
    });
    let gap = ui.spacing().item_spacing.x;
    let room = ui.available_width();
    let column_min = COLUMN_MIN_W * crate::ui::fonts::scale(ui.ctx());
    let columns = layout(column_count(room, gap, column_min));
    let n = columns.len() as f32;
    let ppp = ui.ctx().pixels_per_point();
    let column_w = (((room - gap * (n - 1.0)) / n) * ppp).floor() / ppp;
    let top_left = ui.cursor().min;
    let mut bottom = top_left.y;
    for (i, cards) in columns.iter().enumerate() {
        let x = top_left.x + i as f32 * (column_w + gap);
        let rect = egui::Rect::from_min_size(egui::pos2(x, top_left.y), Vec2::new(column_w, f32::INFINITY));
        // the column's place in the order, not the frame's count: the same
        // ids from frame to frame at one width (a card changes column, and
        // its widgets their ids, when the width changes the column count)
        let mut col = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("weather_column", i))
                .max_rect(rect)
                .layout(Layout::top_down(Align::Min)),
        );
        col.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        for (j, card) in cards.iter().enumerate() {
            if j > 0 {
                col.add_space(4.0);
            }
            show_card(&mut col, p, w, *card, shown.as_ref());
        }
        bottom = bottom.max(col.min_rect().bottom());
    }
    let used = column_w * n + gap * (n - 1.0);
    ui.advance_cursor_after_rect(egui::Rect::from_min_max(top_left, egui::pos2(top_left.x + used, bottom)));
}

/// Whether the auto mode is on: its switch, or `AURORA_AUTO_WEATHER` until
/// the window is used.
fn auto_on(w: &WeatherSettings) -> bool {
    w.auto.on || (!w.touched && crate::weather::auto::env_on())
}

/// Whether Aurora decides what `card` sets now (the Auto card's switches).
fn auto_owns(w: &WeatherSettings, card: Card) -> bool {
    w.enabled
        && auto_on(w)
        && match card {
            Card::Precipitation | Card::Thunder => w.auto.falling,
            Card::Wind => w.auto.wind,
            Card::Fog => w.auto.fog,
            _ => false,
        }
}

/// A card; `shown`: Aurora's weather, while the auto mode is on. The rows
/// Aurora decides show its values, greyed (their own settings wait under
/// them for when it is let decide no more); the others stay the user's.
fn show_card(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings, card: Card, shown: Option<&WeatherSettings>) {
    let owned = shown.filter(|_| auto_owns(w, card));
    match card {
        Card::Precipitation => precipitation_card(ui, p, w, owned),
        Card::Fog => fog_card(ui, p, w, owned),
        // what falls leaves it, Aurora's rain or the user's
        Card::Ground => {
            let falling = w.precipitation_on || auto_owns(w, Card::Precipitation);
            ui.add_enabled_ui(falling, |ui| ground_card(ui, p, w));
        }
        _ => match owned {
            Some(s) => {
                let mut s = s.clone();
                ui.add_enabled_ui(false, |ui| draw_card(ui, p, &mut s, card))
                    .response
                    .on_disabled_hover_text(aurora_i18n::tr!("ui-weather-auto-owned-tip"));
            }
            None => draw_card(ui, p, w, card),
        },
    }
}

fn draw_card(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings, card: Card) {
    match card {
        Card::Precipitation => precipitation_card(ui, p, w, None),
        // what falls leaves it: greyed with the "Falling" card
        Card::Ground => {
            ui.add_enabled_ui(w.precipitation_on, |ui| ground_card(ui, p, w));
        }
        Card::Fog => fog_card(ui, p, w, None),
        Card::Wind => wind_card(ui, p, w),
        Card::Tint => tint_card(ui, p, w),
        Card::Debris => debris_card(ui, p, w),
        Card::Thunder => thunder_card(ui, p, w),
        Card::NorthernLights => northern_lights_card(ui, p, w),
    }
}

/// What the summary shows: its picture, the picture's colour, its title.
pub(crate) struct SkyNow {
    pub(crate) icon: &'static str,
    pub(crate) color: egui::Color32,
    pub(crate) title: &'static str,
}

/// The weather at a glance, for the weather tile and the top bar's
/// readout (`ui/vehicle_hud/weather.rs`, `ui/bars/islands.rs`): the sky
/// drawn, as the window's summary names it, and while Aurora decides, its
/// day, the temperature, the chance of rain within the hour and today's
/// highest and lowest.
pub(crate) struct Glance {
    pub(crate) now: SkyNow,
    pub(crate) day: Option<String>,
    pub(crate) temperature: Option<f32>,
    pub(crate) chance_hour: Option<f32>,
    pub(crate) today: Option<(f32, f32)>,
    pub(crate) fahrenheit: bool,
}

/// The weather `w` draws now, with the auto weather over it.
pub(crate) fn glance(p: &Palette, w: &WeatherSettings, auto: &AutoWeather) -> Glance {
    let mut drawn = w.in_effect();
    auto.apply(&mut drawn);
    let deciding = w.enabled && auto_on(w);
    let target = auto.target().filter(|_| deciding);
    let forecast = auto.forecast().filter(|_| deciding);
    Glance {
        now: sky_now(p, &drawn),
        day: target.map(|t| match outlook_word(auto.outlook()) {
            Some(o) => aurora_i18n::tr!("ui-weather-auto-day-outlook", day = day_word(t.day_type), outlook = o),
            None => day_word(t.day_type).to_owned(),
        }),
        temperature: target.map(|t| t.temperature),
        // (the graph's points are 20 minutes apart: now and the next three)
        chance_hour: forecast.map(|f| f.points.iter().take(4).map(|pt| pt.chance).fold(0.0, f32::max)),
        today: forecast.and_then(|f| f.days.first()).map(|d| (d.high, d.low)),
        fahrenheit: w.auto.fahrenheit,
    }
}

/// The glance in a few lines, for a tooltip: the sky, Aurora's day,
/// today's highest and lowest, and the next three hours.
pub(crate) fn glance_tip(g: &Glance, forecast: Option<&crate::weather::auto::forecast::Forecast>) -> String {
    let mut lines = vec![g.now.title.to_owned()];
    lines.extend(g.day.clone());
    if let Some((high, low)) = g.today {
        lines.push(aurora_i18n::tr!(
            "ui-weather-glance-today",
            high = degrees(high, g.fahrenheit),
            low = degrees(low, g.fahrenheit)
        ));
    }
    if g.temperature.is_some()
        && let Some(f) = forecast
    {
        // whole hours from the next one
        for pt in f
            .points
            .iter()
            .filter(|pt| pt.unix > f.made_at && pt.unix.rem_euclid(3600.0) < 1.0)
            .take(3)
        {
            lines.push(format!(
                "{}  {}  {}",
                slt_time(pt.unix),
                degrees(pt.temperature, g.fahrenheit),
                chance_text(pt.chance)
            ));
        }
    } else {
        lines.push(aurora_i18n::tr!("ui-weather-glance-no-forecast").to_owned());
    }
    lines.join("\n")
}

/// Rain at least this strong brings thunder (`scene::thunder::MIN_RAIN`).
fn stormy(w: &WeatherSettings) -> bool {
    !w.snowing() && w.thunder && w.rain_or_amount() >= crate::scene::thunder::MIN_RAIN
}

/// The word for how hard it falls, rain or snow, 0 (nothing) to 1.
fn amount_word(snow: bool, amount: f32) -> &'static str {
    let step = if amount <= 0.0 {
        0
    } else if amount < 0.2 {
        1
    } else if amount < 0.45 {
        2
    } else if amount < 0.75 {
        3
    } else {
        4
    };
    match (snow, step) {
        (_, 0) => aurora_i18n::tr!("ui-weather-now-clear"),
        (false, 1) => aurora_i18n::tr!("ui-weather-now-drizzle"),
        (false, 2) => aurora_i18n::tr!("ui-weather-now-light-rain"),
        (false, 3) => aurora_i18n::tr!("ui-weather-now-rain"),
        (false, _) => aurora_i18n::tr!("ui-weather-now-downpour"),
        (true, 1) => aurora_i18n::tr!("ui-weather-now-flurries"),
        (true, 2) => aurora_i18n::tr!("ui-weather-now-light-snow"),
        (true, 3) => aurora_i18n::tr!("ui-weather-now-snow"),
        (true, _) => aurora_i18n::tr!("ui-weather-now-blizzard"),
    }
}

/// The word for how hard the wind blows, 0 (calm) to 1 (a gale).
fn wind_word(v: f32) -> &'static str {
    if v < 0.08 {
        aurora_i18n::tr!("ui-weather-wind-calm")
    } else if v < 0.3 {
        aurora_i18n::tr!("ui-weather-wind-breeze")
    } else if v < 0.55 {
        aurora_i18n::tr!("ui-weather-wind-steady")
    } else if v < 0.8 {
        aurora_i18n::tr!("ui-weather-wind-strong")
    } else {
        aurora_i18n::tr!("ui-weather-wind-gale")
    }
}

/// The wind in a few words: how hard its gusts blow, and from where.
fn wind_summary(w: &WeatherSettings) -> String {
    let from = if w.wind_follow_region {
        aurora_i18n::tr!("ui-weather-wind-region").to_owned()
    } else {
        compass_point(w.wind_from)
    };
    format!("{} · {from}", wind_word(w.wind_max))
}

/// The sky `w` draws (its settings [`WeatherSettings::in_effect`]).
fn sky_now(p: &Palette, w: &WeatherSettings) -> SkyNow {
    let amount = w.rain_or_amount();
    let snow = w.snowing();
    if !w.enabled {
        SkyNow {
            icon: "cloud-off",
            color: p.muted,
            title: aurora_i18n::tr!("ui-weather-now-off"),
        }
    } else if amount <= 0.0 {
        SkyNow {
            icon: "moon-filled",
            color: p.violet_pale,
            title: aurora_i18n::tr!("ui-weather-now-clear"),
        }
    } else if stormy(w) {
        SkyNow {
            icon: "cloud-storm",
            color: p.amber,
            title: aurora_i18n::tr!("ui-weather-now-storm"),
        }
    } else if snow {
        SkyNow {
            icon: "snowflake",
            color: p.ink,
            title: amount_word(true, amount),
        }
    } else {
        SkyNow {
            icon: "cloud-rain",
            color: p.indigo_light,
            title: amount_word(false, amount),
        }
    }
}

/// The top of the window: the sky shown now (its picture, its name and a
/// few chips), and on its right the main switch. Narrowed, a smaller
/// picture and title, its chips wrapping under them.
fn summary(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings, auto: &AutoWeather) {
    widgets::surface(ui, p, |ui| {
        ui.set_min_width(ui.available_width());
        let compact = ui.available_width() < COMPACT_SUMMARY_W * crate::ui::fonts::scale(ui.ctx());
        let (side, title_size) = if compact { (SKY_TILE_COMPACT, 16.0) } else { (SKY_TILE, 20.0) };
        ui.horizontal_top(|ui| {
            // what is drawn, not what the greyed cards still hold (with
            // Aurora's weather over it)
            let mut drawn = w.in_effect();
            auto.apply(&mut drawn);
            let now = sky_now(p, &drawn);
            let (tile, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
            ui.painter().rect_filled(tile, ui.visuals().window_corner_radius, p.bar);
            widgets::paint_glyph(ui.painter(), now.icon, tile.center(), side * 0.58, now.color);
            let gap = ui.spacing().item_spacing.x;
            let text_w = (ui.available_width() - widgets::SWITCH_SIZE.x - gap).max(80.0);
            ui.allocate_ui_with_layout(Vec2::new(text_w, side), Layout::top_down(Align::Min), |ui| {
                ui.set_width(text_w);
                ui.spacing_mut().item_spacing.y = if compact { 2.0 } else { 3.0 };
                ui.label(RichText::new(aurora_i18n::tr!("ui-weather-now")).size(VALUE_SIZE).color(p.muted));
                ui.add(
                    egui::Label::new(
                        RichText::new(now.title)
                            .font(widgets::control_font(ui, title_size))
                            .strong()
                            .color(p.ink),
                    )
                    .wrap(),
                );
                ui.add_space(if compact { 1.0 } else { 2.0 });
                chips(ui, p, &drawn);
            });
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                if widgets::switch(ui, p, &mut w.enabled)
                    .on_hover_text(aurora_i18n::tr!("ui-weather-enabled-tip"))
                    .changed()
                {
                    // the user's own choice now: the auto mode leaves it
                    w.auto.main_was_off = false;
                }
            });
        });
    });
}

/// The chips under the sky's name: the wind, and what else the weather
/// brings now (lightning, puddles, snow on the ground, the northern lights).
/// `w`: what is drawn ([`WeatherSettings::in_effect`]).
fn chips(ui: &mut egui::Ui, p: &Palette, w: &WeatherSettings) {
    if !w.enabled {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
        if w.auto.on {
            chip(ui, p, "wand", p.violet_light, aurora_i18n::tr!("ui-weather-auto-decides"));
        }
        if w.wind_on {
            chip(ui, p, "wind", p.teal, &wind_summary(w));
        }
        let falling = w.rain_or_amount() > 0.0;
        let raining = !w.snowing() && falling;
        if stormy(w) {
            chip(ui, p, "bolt-filled", p.amber, aurora_i18n::tr!("ui-weather-chip-lightning"));
        }
        if raining && w.puddles {
            chip(ui, p, "droplet-filled", p.indigo_light, aurora_i18n::tr!("ui-weather-puddles"));
        }
        if w.snowing() && falling && w.snow_settles {
            chip(ui, p, "mountain-filled", p.ink, aurora_i18n::tr!("ui-weather-chip-snow-lying"));
        }
        if w.fog_on {
            chip(ui, p, "mist", p.ink, fog_word(w.fog_density));
        }
        if w.aurora {
            chip(
                ui,
                p,
                "sparkles-filled",
                aurora_top(p, w.aurora_colours),
                aurora_i18n::tr!("ui-weather-northern-lights"),
            );
        }
    });
}

/// A small pill with an icon and a few words.
fn chip(ui: &mut egui::Ui, p: &Palette, icon: &str, tint: egui::Color32, text: &str) {
    let font = egui::FontId::proportional(VALUE_SIZE);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, p.ink);
    let size = Vec2::new(8.0 + 14.0 + 5.0 + galley.size().x + 8.0, 22.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, ui.visuals().window_corner_radius, p.ink.gamma_multiply(0.07));
    widgets::paint_glyph(ui.painter(), icon, egui::pos2(rect.left() + 15.0, rect.center().y), 14.0, tint);
    widgets::paint_row_text(ui.painter(), galley, rect.left() + 27.0, rect.center().y, p.ink);
}

/// The switch on a card's title row, on its right: what it turns on and
/// its tip.
pub(crate) struct Head<'a> {
    pub(crate) on: &'a mut bool,
    pub(crate) tip: &'a str,
    /// Greyed: Aurora decides it now (the Auto card).
    pub(crate) locked: bool,
}

/// A card: its icon and title, its switch on the right of the title
/// (`head`), then its rows, given whether that switch is on. A click on
/// its title folds it to that row (unfolds it again), greyed or not: the
/// state is egui's (`CollapsingState`, by the card's icon and title, two
/// cards sharing an icon), kept like a collapsible section's. Folded, its
/// rows still run, unseen and inert, so that what they do with the
/// switch's state (`w.x = on`) holds.
pub(crate) fn card<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: &str,
    title: &str,
    head: Option<Head<'_>>,
    rows: impl FnOnce(&mut egui::Ui, bool) -> R,
) -> R {
    widgets::surface(ui, p, |ui| {
        ui.set_min_width(ui.available_width());
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        // (by the card alone, wherever it is laid out: a card moves between
        // columns as the window is resized)
        let id = egui::Id::unique(("weather_card", icon, title));
        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
        let mut on = true;
        ui.horizontal(|ui| {
            ui.set_min_height(widgets::SWITCH_SIZE.y);
            let open = state.is_open();
            let title_row = ui
                .scope(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    widgets::glyph(ui, if open { "caret-down-filled" } else { "caret-right-filled" }, p.muted, 12.0);
                    widgets::glyph(ui, icon, p.violet_light, 16.0);
                    ui.label(RichText::new(title).font(widgets::control_font(ui, 13.0)).strong().color(p.ink));
                })
                .response;
            let fold = ui
                .interact(title_row.rect, id.with("fold"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            // a greyed card (its effect off, or Aurora's) folds all the
            // same: a disabled Ui reports no click, so it is read here
            let greyed_hover = !ui.is_enabled() && ui.rect_contains_pointer(title_row.rect);
            if greyed_hover {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let greyed_click = greyed_hover && ui.input(|i| i.pointer.primary_clicked());
            if fold.clicked() || greyed_click {
                state.toggle(ui);
            }
            if let Some(head) = head {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(!head.locked, |ui| widgets::switch(ui, p, head.on).on_hover_text(head.tip))
                        .response
                        .on_disabled_hover_text(head.tip);
                });
                on = *head.on;
            }
        });
        let mut rows = Some(rows);
        let shown = state.show_body_unindented(ui, |ui| rows.take().map(|rows| rows(ui, on)));
        match (shown.and_then(|r| r.inner), rows.take()) {
            (Some(out), _) => out,
            // folded: the rows unseen, taking no room and no input. They are
            // laid out far off the screen: an invisible widget still answers
            // the pointer in egui (hover, a disabled one's tooltip), and here
            // it would lie over the next card
            (None, Some(rows)) => {
                let at = egui::Rect::from_min_size(egui::pos2(-1.0e6, -1.0e6), Vec2::new(ui.available_width(), 0.0));
                let mut hidden = ui.new_child(egui::UiBuilder::new().max_rect(at).invisible());
                rows(&mut hidden, on)
            }
            (None, None) => unreachable!("the rows ran or are still here"),
        }
    })
}

/// A row's label with its tip, cut to `width` so that a long one cannot
/// run under what is on its right.
pub(crate) fn label(ui: &mut egui::Ui, p: &Palette, text: &str, tip: &str, width: f32) {
    ui.allocate_ui_with_layout(Vec2::new(width.max(0.0), 18.0), Layout::left_to_right(Align::Center), |ui| {
        ui.add(egui::Label::new(RichText::new(text).size(LABEL_SIZE).color(p.ink)).truncate())
            .on_hover_text(tip);
    });
}

/// A setting with a switch on its right, its icon before its label.
pub(crate) fn switch_row(ui: &mut egui::Ui, p: &Palette, icon: &str, text: &str, tip: &str, on: &mut bool) -> egui::Response {
    ui.horizontal(|ui| {
        widgets::glyph(ui, icon, p.muted, 15.0);
        let gap = ui.spacing().item_spacing.x;
        let width = ui.available_width() - widgets::SWITCH_SIZE.x - gap;
        label(ui, p, text, tip, width);
        widgets::switch(ui, p, on).on_hover_text(tip)
    })
    .inner
}

/// A slider under its label, its value in words on the right, and the
/// words of its two ends under it (`ends`).
pub(crate) fn slider_row(
    ui: &mut egui::Ui,
    p: &Palette,
    (text, tip): (&str, &str),
    value: &str,
    ends: Option<(&str, &str)>,
    slider: egui::Slider<'_>,
) -> egui::Response {
    ui.horizontal(|ui| {
        let galley = ui
            .painter()
            .layout_no_wrap(value.to_owned(), egui::FontId::proportional(VALUE_SIZE), p.violet_pale);
        let gap = ui.spacing().item_spacing.x;
        let width = ui.available_width() - galley.size().x - gap;
        label(ui, p, text, tip, width);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value).size(VALUE_SIZE).color(p.violet_pale));
        });
    });
    ui.add_space(-3.0);
    let resp = ui
        .scope(|ui| {
            ui.spacing_mut().slider_width = ui.available_width();
            ui.add(slider.show_value(false).trailing_fill(true)).on_hover_text(tip)
        })
        .inner;
    if let Some((low, high)) = ends {
        ui.add_space(-5.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(low).size(ENDS_SIZE).color(p.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(high).size(ENDS_SIZE).color(p.muted));
            });
        });
    }
    resp
}

/// The words for the day the auto weather sees.
fn day_word(t: DayType) -> &'static str {
    match t {
        DayType::Clear => aurora_i18n::tr!("ui-weather-auto-day-clear"),
        DayType::Fair => aurora_i18n::tr!("ui-weather-auto-day-fair"),
        DayType::Cloudy => aurora_i18n::tr!("ui-weather-auto-day-cloudy"),
        DayType::Unsettled => aurora_i18n::tr!("ui-weather-auto-day-unsettled"),
        DayType::Stormy => aurora_i18n::tr!("ui-weather-auto-day-stormy"),
    }
}

fn outlook_word(o: crate::weather::auto::Outlook) -> Option<&'static str> {
    use crate::weather::auto::Outlook;
    match o {
        Outlook::Steady => None,
        Outlook::Building => Some(aurora_i18n::tr!("ui-weather-auto-building")),
        Outlook::Heavier => Some(aurora_i18n::tr!("ui-weather-auto-heavier")),
        Outlook::Easing => Some(aurora_i18n::tr!("ui-weather-auto-easing")),
        Outlook::Clearing => Some(aurora_i18n::tr!("ui-weather-auto-clearing")),
    }
}

fn trait_word(t: Trait) -> &'static str {
    match t {
        Trait::Snowy => aurora_i18n::tr!("ui-weather-auto-trait-snowy"),
        Trait::SnowLine => aurora_i18n::tr!("ui-weather-auto-trait-snow-line"),
        Trait::Coast => aurora_i18n::tr!("ui-weather-auto-trait-coast"),
        Trait::Island => aurora_i18n::tr!("ui-weather-auto-trait-island"),
        Trait::Desert => aurora_i18n::tr!("ui-weather-auto-trait-desert"),
        Trait::High => aurora_i18n::tr!("ui-weather-auto-trait-high"),
    }
}

/// "Let Aurora decide": the switch, what Aurora sees of the day and the
/// place, what it decides, and the limits it keeps to.
fn auto_card(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings, auto: &AutoWeather) {
    let shown_on = auto_on(w);
    let mut on = shown_on;
    let head = Head {
        on: &mut on,
        tip: aurora_i18n::tr!("ui-weather-auto-tip"),
        locked: false,
    };
    card(ui, p, "wand", aurora_i18n::tr!("ui-weather-auto"), Some(head), |ui, on| {
        let note = |ui: &mut egui::Ui, text: &str| {
            ui.add(egui::Label::new(RichText::new(text).size(VALUE_SIZE).color(p.muted)).wrap());
        };
        if !on {
            note(ui, aurora_i18n::tr!("ui-weather-auto-tip"));
            return;
        }
        match auto.target() {
            Some(t) if w.enabled => {
                let line = match outlook_word(auto.outlook()) {
                    Some(o) => aurora_i18n::tr!("ui-weather-auto-day-outlook", day = day_word(t.day_type), outlook = o),
                    None => day_word(t.day_type).to_owned(),
                };
                ui.label(RichText::new(line).size(LABEL_SIZE).color(p.ink));
                let traits = auto.climate().traits();
                let place = if traits.is_empty() {
                    aurora_i18n::tr!("ui-weather-auto-place-plain").to_owned()
                } else {
                    let words: Vec<&str> = traits.into_iter().map(trait_word).collect();
                    let list = words.join(aurora_i18n::tr!("ui-weather-auto-trait-separator"));
                    aurora_i18n::tr!("ui-weather-auto-place", traits = list)
                };
                note(ui, &place);
            }
            _ if !w.enabled => note(ui, aurora_i18n::tr!("ui-weather-now-off")),
            _ => note(ui, aurora_i18n::tr!("ui-weather-auto-waiting")),
        }
        ui.add_space(2.0);
        let a = &mut w.auto;
        // in two columns where the window has room for two of cards: what
        // Aurora decides, and its limits
        let two = ui.available_width() >= 2.0 * COLUMN_MIN_W * crate::ui::fonts::scale(ui.ctx());
        if two {
            ui.columns(2, |cols| {
                auto_decides(&mut cols[0], p, a);
                auto_limits(&mut cols[1], p, a);
            });
        } else {
            auto_decides(ui, p, a);
            ui.add_space(2.0);
            auto_limits(ui, p, a);
        }
    });
    // its switch used (turned on, it draws: the main switch with it, as a
    // preset does; turned off, the main switch goes back off if it turned
    // it on, so that the window's own weather does not start in its place)
    if on != shown_on {
        w.auto.on = on;
        w.auto.switched = true;
        if on {
            w.auto.main_was_off = !w.enabled;
            w.enabled = true;
        } else if std::mem::take(&mut w.auto.main_was_off) {
            w.enabled = false;
        }
    }
}

/// A forecast's temperature (°C-like) in the user's unit.
pub(crate) fn degrees(c: f32, fahrenheit: bool) -> String {
    let v = if fahrenheit { c * 1.8 + 32.0 } else { c };
    format!("{v:.0}°")
}

/// The wind's gusts (0..1, the Wind card's scale) as a speed in the
/// user's unit (km/h, or mph with °F).
fn wind_speed(gusts: f32, fahrenheit: bool) -> String {
    let m_s = gusts.clamp(0.0, 1.0) * crate::weather::WIND_MAX;
    if fahrenheit {
        aurora_i18n::tr!("ui-weather-forecast-mph", speed = format!("{:.0}", m_s * 2.237))
    } else {
        aurora_i18n::tr!("ui-weather-forecast-kmh", speed = format!("{:.0}", m_s * 3.6))
    }
}

pub(crate) fn chance_text(chance: f32) -> String {
    aurora_i18n::tr!("ui-weather-forecast-chance", chance = format!("{:.0}", chance * 100.0))
}

/// The whole hour of `unix` in SLT, short ("4 PM"), for the graph's axis.
fn slt_hour(unix: f64) -> String {
    let u = unix as i64;
    let t = (u + crate::ui::bars::clock::offset(crate::settings::ClockZone::Slt, u)).rem_euclid(86_400);
    crate::ui::bars::clock::hour_short(t / 3600, crate::ui::bars::clock::chat_twelve_hours())
}

/// The time of `unix` in SLT, as the clock writes hours (12 or 24).
pub(crate) fn slt_time(unix: f64) -> String {
    let u = unix as i64;
    let t = (u + crate::ui::bars::clock::offset(crate::settings::ClockZone::Slt, u)).rem_euclid(86_400);
    crate::ui::bars::clock::hour_text(t / 3600, (t / 60) % 60, "", crate::ui::bars::clock::chat_twelve_hours())
}

/// A weather day's icon and its colour.
fn day_icon(p: &Palette, d: &crate::weather::auto::forecast::Day) -> (&'static str, egui::Color32) {
    if d.snow {
        ("snowflake", p.ink)
    } else if d.thunder {
        ("cloud-storm", p.amber)
    } else if d.chance >= 0.5 {
        ("cloud-rain", p.indigo_light)
    } else {
        match d.day_type {
            DayType::Clear => ("sun-filled", p.amber),
            DayType::Fair => ("cloud-filled", p.violet_pale),
            _ => ("cloud-filled", p.muted),
        }
    }
}

/// "Forecast": the hours ahead as a graph (temperature, rain or wind) and
/// the weather days ahead as tiles, from the auto weather's model.
fn forecast_card(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings, f: &crate::weather::auto::forecast::Forecast) {
    let f_unit = w.auto.fahrenheit;
    card(
        ui,
        p,
        "chart-area-line-filled",
        aurora_i18n::tr!("ui-weather-forecast"),
        None,
        |ui, _| {
            let id = egui::Id::unique("weather_forecast_tab");
            let mut tab: usize = ui.data(|d| d.get_temp(id)).unwrap_or(0);
            ui.horizontal(|ui| {
                let tabs = [
                    (aurora_i18n::tr!("ui-weather-forecast-temperature"), true),
                    (aurora_i18n::tr!("ui-weather-forecast-rain"), true),
                    (aurora_i18n::tr!("ui-weather-forecast-wind"), true),
                ];
                if widgets::segmented(ui, p, &mut tab, &tabs) {
                    ui.data_mut(|d| d.insert_temp(id, tab));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let units = [
                        (aurora_i18n::tr!("ui-weather-forecast-celsius"), true),
                        (aurora_i18n::tr!("ui-weather-forecast-fahrenheit"), true),
                    ];
                    let mut unit = usize::from(w.auto.fahrenheit);
                    if widgets::segmented(ui, p, &mut unit, &units) {
                        w.auto.fahrenheit = unit == 1;
                    }
                });
            });
            forecast_graph(ui, p, f, tab.min(2), f_unit, GRAPH_H);
            ui.add_space(2.0);
            forecast_days(ui, p, f, f_unit);
        },
    );
}

/// About the width of a graph's value ("29 km/h") and time ("10 PM",
/// "22:00") at 100 %, with room between them.
const LABEL_W: f32 = 46.0;
const TIME_W: f32 = 52.0;

/// Every how many hours the graph labels its values, and its times (an
/// even number, from midnight), for `px_per_hour` across, values
/// `label_w` and times `time_w` wide.
fn label_strides(px_per_hour: f32, label_w: f32, time_w: f32) -> (i64, i64) {
    let every = |w: f32| (w / px_per_hour.max(1.0)).ceil().max(1.0) as i64;
    let time = every(time_w).max(2);
    (every(label_w), time + time % 2)
}

/// The Forecast card's graph's height.
const GRAPH_H: f32 = 120.0;

/// The graph of the hours ahead, `height` high (the card's, or the weather
/// tile's room): `tab` 0 the temperature (a line over an area), 1 the
/// chance of rain or snow (bars), 2 the wind (a line).
pub(crate) fn forecast_graph(
    ui: &mut egui::Ui,
    p: &Palette,
    f: &crate::weather::auto::forecast::Forecast,
    tab: usize,
    fahrenheit: bool,
    height: f32,
) {
    let points = &f.points;
    if points.len() < 2 {
        return;
    }
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let painter = ui.painter_at(rect);
    let plot = egui::Rect::from_min_max(rect.min + Vec2::new(12.0, 18.0), rect.max - Vec2::new(12.0, 18.0));
    let value = |pt: &crate::weather::auto::forecast::Point| match tab {
        0 => pt.temperature,
        1 => pt.chance,
        _ => pt.wind,
    };
    let values: Vec<f32> = points.iter().map(value).collect();
    let (lo, hi) = match tab {
        0 => {
            let lo = values.iter().copied().fold(f32::MAX, f32::min);
            let hi = values.iter().copied().fold(f32::MIN, f32::max);
            (lo - 2.0, hi + 2.0)
        }
        1 => (0.0, 1.0),
        _ => (0.0, values.iter().copied().fold(0.3, f32::max)),
    };
    let x_of = |i: usize| plot.left() + plot.width() * i as f32 / (points.len() - 1) as f32;
    let y_of = |v: f32| plot.bottom() - plot.height() * ((v - lo) / (hi - lo).max(1e-3)).clamp(0.0, 1.0);
    let color = match tab {
        0 => p.amber,
        1 => p.indigo_light,
        _ => p.teal,
    };
    // the weather days' starts
    for d in &f.days {
        let t = (d.start - points[0].unix) / (points[points.len() - 1].unix - points[0].unix);
        if t > 0.0 && t < 1.0 {
            let x = plot.left() + plot.width() * t as f32;
            painter.line_segment(
                [egui::pos2(x, plot.top()), egui::pos2(x, plot.bottom())],
                Stroke::new(1.0, p.muted.gamma_multiply(0.35)),
            );
        }
    }
    if tab == 1 {
        let bar = (plot.width() / points.len() as f32 * 0.6).max(2.0);
        for (i, v) in values.iter().enumerate() {
            if *v > 0.0 {
                let x = x_of(i);
                let c = if points[i].snow { p.ink } else { color };
                painter.line_segment(
                    [egui::pos2(x, plot.bottom()), egui::pos2(x, y_of(*v))],
                    Stroke::new(bar, c.gamma_multiply(0.8)),
                );
            }
        }
        painter.line_segment(
            [egui::pos2(plot.left(), plot.bottom()), egui::pos2(plot.right(), plot.bottom())],
            Stroke::new(1.0, p.muted.gamma_multiply(0.5)),
        );
    } else {
        let line: Vec<egui::Pos2> = values.iter().enumerate().map(|(i, v)| egui::pos2(x_of(i), y_of(*v))).collect();
        // the area under the line
        let mut mesh = egui::Mesh::default();
        let fill = color.gamma_multiply(0.22);
        for (i, pt) in line.iter().enumerate() {
            mesh.colored_vertex(*pt, fill);
            mesh.colored_vertex(egui::pos2(pt.x, plot.bottom()), fill);
            if i > 0 {
                let k = (i * 2) as u32;
                mesh.add_triangle(k - 2, k - 1, k);
                mesh.add_triangle(k - 1, k + 1, k);
            }
        }
        painter.add(egui::Shape::mesh(mesh));
        painter.add(egui::Shape::line(line, Stroke::new(2.0, color)));
    }
    // values every hour and times every two (from midnight SLT) where
    // there is room, fewer in a narrow window (a label is about "29 km/h"
    // wide); none so close to an end that it would be cut (the pointer
    // shows those moments)
    let font = egui::FontId::proportional(ENDS_SIZE);
    let span_h = ((points[points.len() - 1].unix - points[0].unix) / 3600.0).max(1.0) as f32;
    let label_w = LABEL_W * crate::ui::fonts::scale(ui.ctx());
    let (value_every, time_every) = label_strides(plot.width() / span_h, label_w, TIME_W * crate::ui::fonts::scale(ui.ctx()));
    for (i, pt) in points.iter().enumerate() {
        if pt.unix.rem_euclid(3600.0) >= 1.0 {
            continue;
        }
        let x = x_of(i);
        if x - rect.left() < 0.5 * label_w || rect.right() - x < 0.5 * label_w {
            continue;
        }
        let u = pt.unix as i64;
        let hour = (u + crate::ui::bars::clock::offset(crate::settings::ClockZone::Slt, u)).div_euclid(3600);
        if hour.rem_euclid(value_every) == 0 {
            let text = match tab {
                0 => degrees(pt.temperature, fahrenheit),
                1 => chance_text(pt.chance),
                _ => wind_speed(pt.wind, fahrenheit),
            };
            let y = y_of(values[i]) - 3.0;
            painter.text(
                egui::pos2(x, y.min(plot.bottom() - 3.0)),
                egui::Align2::CENTER_BOTTOM,
                text,
                font.clone(),
                p.muted,
            );
        }
        if hour.rem_euclid(time_every) == 0 {
            painter.text(
                egui::pos2(x, rect.bottom()),
                egui::Align2::CENTER_BOTTOM,
                slt_hour(pt.unix),
                font.clone(),
                p.muted,
            );
        }
    }
    // the moment under the pointer
    if let Some(pos) = resp.hover_pos() {
        let t = ((pos.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
        let i = (t * (points.len() - 1) as f32).round() as usize;
        let pt = &points[i];
        let x = x_of(i);
        painter.line_segment(
            [egui::pos2(x, plot.top()), egui::pos2(x, plot.bottom())],
            Stroke::new(1.0, p.ink.gamma_multiply(0.5)),
        );
        resp.on_hover_text_at_pointer(format!(
            "{} · {} · {} · {}",
            slt_time(pt.unix),
            degrees(pt.temperature, fahrenheit),
            chance_text(pt.chance),
            wind_speed(pt.wind, fahrenheit)
        ));
    }
}

/// The weather days ahead (`model::WEATHER_DAY`), a tile each: when it starts, its look, its highest
/// and lowest temperature, the chance of rain or snow.
pub(crate) fn forecast_days(ui: &mut egui::Ui, p: &Palette, f: &crate::weather::auto::forecast::Forecast, fahrenheit: bool) {
    let days = &f.days;
    if days.is_empty() {
        return;
    }
    ui.columns(days.len(), |cols| {
        for (i, (col, d)) in cols.iter_mut().zip(days).enumerate() {
            col.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let when = if i == 0 {
                    aurora_i18n::tr!("ui-weather-forecast-now").to_owned()
                } else {
                    slt_time(d.start)
                };
                ui.label(RichText::new(when).size(VALUE_SIZE).color(if i == 0 { p.ink } else { p.muted }));
                let (icon, color) = day_icon(p, d);
                widgets::glyph(ui, icon, color, 24.0);
                ui.label(
                    RichText::new(format!("{} {}", degrees(d.high, fahrenheit), degrees(d.low, fahrenheit)))
                        .size(VALUE_SIZE)
                        .color(p.ink),
                );
                if d.chance > 0.0 {
                    ui.label(RichText::new(chance_text(d.chance)).size(ENDS_SIZE).color(p.indigo_light));
                }
            });
        }
    });
}

/// The Auto card's switches: what Aurora decides.
fn auto_decides(ui: &mut egui::Ui, p: &Palette, a: &mut crate::weather::auto::AutoSettings) {
    ui.label(
        RichText::new(aurora_i18n::tr!("ui-weather-auto-decides"))
            .size(VALUE_SIZE)
            .color(p.muted),
    );
    switch_row(
        ui,
        p,
        "cloud-rain",
        aurora_i18n::tr!("ui-weather-auto-falling"),
        aurora_i18n::tr!("ui-weather-auto-falling-tip"),
        &mut a.falling,
    );
    switch_row(
        ui,
        p,
        "wind",
        aurora_i18n::tr!("ui-weather-auto-wind"),
        aurora_i18n::tr!("ui-weather-auto-wind-tip"),
        &mut a.wind,
    );
    switch_row(
        ui,
        p,
        "mist",
        aurora_i18n::tr!("ui-weather-auto-fog"),
        aurora_i18n::tr!("ui-weather-auto-fog-tip"),
        &mut a.fog,
    );
    switch_row(
        ui,
        p,
        "cloud-filled",
        aurora_i18n::tr!("ui-weather-auto-clouds"),
        aurora_i18n::tr!("ui-weather-auto-clouds-tip"),
        &mut a.clouds,
    );
}

/// The Auto card's limits: when it may snow, the thunder, the heaviest
/// rain, drier or wetter (greyed while what falls is the user's).
fn auto_limits(ui: &mut egui::Ui, p: &Palette, a: &mut crate::weather::auto::AutoSettings) {
    ui.add_enabled_ui(a.falling, |ui| {
        ui.horizontal(|ui| {
            widgets::glyph(ui, "snowflake", p.muted, 15.0);
            let width = ui.available_width();
            label(
                ui,
                p,
                aurora_i18n::tr!("ui-weather-auto-snow"),
                aurora_i18n::tr!("ui-weather-auto-snow-tip"),
                width,
            );
        });
        ui.horizontal_wrapped(|ui| {
            for (rule, text) in [
                (SnowRule::Never, aurora_i18n::tr!("ui-weather-auto-snow-never")),
                (SnowRule::SnowyPlaces, aurora_i18n::tr!("ui-weather-auto-snow-places")),
                (SnowRule::Seasons, aurora_i18n::tr!("ui-weather-auto-snow-seasons")),
            ] {
                widgets::radio_value(ui, p, &mut a.snow, rule, text);
            }
        });
        switch_row(
            ui,
            p,
            "bolt-filled",
            aurora_i18n::tr!("ui-weather-auto-thunder"),
            aurora_i18n::tr!("ui-weather-auto-thunder-tip"),
            &mut a.thunder,
        );
        slider_row(
            ui,
            p,
            (
                aurora_i18n::tr!("ui-weather-auto-heaviest"),
                aurora_i18n::tr!("ui-weather-auto-heaviest-tip"),
            ),
            amount_word(false, a.heaviest),
            None,
            egui::Slider::new(&mut a.heaviest, 0.1..=1.0),
        );
        let how = if a.wetness < 0.4 {
            aurora_i18n::tr!("ui-weather-auto-drier")
        } else if a.wetness > 0.6 {
            aurora_i18n::tr!("ui-weather-auto-wetter")
        } else {
            aurora_i18n::tr!("ui-weather-auto-usual")
        };
        slider_row(
            ui,
            p,
            (
                aurora_i18n::tr!("ui-weather-auto-wetness"),
                aurora_i18n::tr!("ui-weather-auto-wetness-tip"),
            ),
            how,
            Some((
                aurora_i18n::tr!("ui-weather-auto-drier"),
                aurora_i18n::tr!("ui-weather-auto-wetter"),
            )),
            egui::Slider::new(&mut a.wetness, 0.0..=1.0),
        );
    });
}

/// "Precipitation": rain or snow as two tiles, how hard it falls and, in
/// snow, how big the flakes are.
fn precipitation_card(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings, auto: Option<&WeatherSettings>) {
    let mut view = auto.cloned();
    let owned = view.is_some();
    let mut on = view.as_ref().map_or(w.precipitation_on, |v| v.precipitation_on);
    let head = Head {
        on: &mut on,
        tip: if owned {
            aurora_i18n::tr!("ui-weather-auto-owned-tip")
        } else {
            aurora_i18n::tr!("ui-weather-precipitation-on-tip")
        },
        locked: owned,
    };
    card(
        ui,
        p,
        "cloud-rain",
        aurora_i18n::tr!("ui-weather-precipitation"),
        Some(head),
        |ui, on| match view.as_mut() {
            // Aurora's rain or snow, greyed; the flakes' size stays the user's
            Some(v) => {
                ui.add_enabled_ui(false, |ui| precipitation_rows(ui, p, v))
                    .response
                    .on_disabled_hover_text(aurora_i18n::tr!("ui-weather-auto-owned-tip"));
                if v.snowing() {
                    flake_row(ui, p, w);
                }
            }
            None => {
                w.precipitation_on = on;
                ui.add_enabled_ui(on, |ui| {
                    precipitation_rows(ui, p, w);
                    if w.snowing() {
                        flake_row(ui, p, w);
                    }
                });
            }
        },
    );
}

/// The "Falling" card's rows, under its switch.
fn precipitation_rows(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings) {
    // AURORA_SNOW shows as snow until the window is used
    let snowing = w.snowing();
    let (rain_line, snow_line) = (aurora_i18n::tr!("ui-weather-rain-sub"), aurora_i18n::tr!("ui-weather-snow-sub"));
    // both as tall as the taller: a line that wraps in one language
    // keeps the pair even
    let column = (ui.available_width() - ui.spacing().item_spacing.x) * 0.5;
    let height = tile_height(ui, rain_line, column).max(tile_height(ui, snow_line, column));
    ui.columns(2, |tiles| {
        let [rain, snow] = tiles else { return };
        if tile(
            rain,
            p,
            "cloud-rain",
            aurora_i18n::tr!("ui-weather-rain"),
            (rain_line, height),
            !snowing,
        ) {
            w.precipitation = Precipitation::Rain;
        }
        if tile(
            snow,
            p,
            "snowflake",
            aurora_i18n::tr!("ui-weather-snow"),
            (snow_line, height),
            snowing,
        ) {
            w.precipitation = Precipitation::Snow;
        }
    });
    let snowing = w.snowing();
    let mut amount = w.rain_or_amount();
    let ends = if snowing {
        (
            aurora_i18n::tr!("ui-weather-now-flurries"),
            aurora_i18n::tr!("ui-weather-now-blizzard"),
        )
    } else {
        (
            aurora_i18n::tr!("ui-weather-now-drizzle"),
            aurora_i18n::tr!("ui-weather-now-downpour"),
        )
    };
    if slider_row(
        ui,
        p,
        (aurora_i18n::tr!("ui-weather-amount"), aurora_i18n::tr!("ui-weather-amount-tip")),
        amount_word(snowing, amount),
        Some(ends),
        egui::Slider::new(&mut amount, 0.0..=1.0),
    )
    .changed()
    {
        w.amount = amount;
    }
}

/// The flakes' size, in snow.
fn flake_row(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings) {
    {
        let size = if w.snow_size < 0.33 {
            aurora_i18n::tr!("ui-weather-flake-fine")
        } else if w.snow_size < 0.67 {
            aurora_i18n::tr!("ui-weather-flake-medium")
        } else {
            aurora_i18n::tr!("ui-weather-flake-big")
        };
        slider_row(
            ui,
            p,
            (
                aurora_i18n::tr!("ui-weather-flake-size"),
                aurora_i18n::tr!("ui-weather-flake-size-tip"),
            ),
            size,
            Some((aurora_i18n::tr!("ui-weather-flake-fine"), aurora_i18n::tr!("ui-weather-flake-big"))),
            egui::Slider::new(&mut w.snow_size, 0.0..=1.0),
        );
    }
}

/// The line under a tile's name, wrapped to a tile `width` wide.
fn tile_line(ui: &egui::Ui, line: &str, width: f32, color: egui::Color32) -> std::sync::Arc<egui::Galley> {
    ui.painter().layout(
        line.to_owned(),
        egui::FontId::proportional(ENDS_SIZE),
        color,
        (width - 20.0).max(1.0),
    )
}

/// How tall a tile `width` wide is with `line` under its name.
fn tile_height(ui: &egui::Ui, line: &str, width: f32) -> f32 {
    10.0 + 24.0 + 4.0 + 16.0 + tile_line(ui, line, width, egui::Color32::PLACEHOLDER).size().y + 10.0
}

/// A tile of a two-way choice: an icon, a name and a line under it, lit
/// with the accent while `on`; `height` is the pair's. True when clicked.
fn tile(ui: &mut egui::Ui, p: &Palette, icon: &str, name: &str, (line, height): (&str, f32), on: bool) -> bool {
    let width = ui.available_width();
    let line_galley = tile_line(ui, line, width, p.muted);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let enabled = ui.is_enabled();
    let radius = ui.visuals().window_corner_radius;
    let face = match (on, resp.hovered() && enabled) {
        (true, _) => p.violet.gamma_multiply(0.22),
        (false, true) => p.raised,
        (false, false) => p.raised.gamma_multiply(0.55),
    };
    let painter = ui.painter();
    painter.rect_filled(rect, radius, face);
    if on {
        painter.rect_stroke(rect, radius, Stroke::new(1.0, p.violet), egui::StrokeKind::Inside);
    }
    let fade = |c: egui::Color32| if enabled { c } else { c.gamma_multiply(0.5) };
    let left = rect.left() + 10.0;
    let icon_color = if on { p.violet_pale } else { p.muted };
    widgets::paint_glyph(painter, icon, egui::pos2(left + 12.0, rect.top() + 22.0), 24.0, fade(icon_color));
    let name_font = egui::FontId::new(13.0, crate::ui::fonts::semibold(ui.ctx()));
    let name_galley = painter.layout_no_wrap(name.to_owned(), name_font, fade(p.ink));
    widgets::paint_row_text(painter, name_galley, left, rect.top() + 46.0, fade(p.ink));
    painter.galley(egui::pos2(left, rect.top() + 56.0), line_galley, fade(p.muted));
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.clicked() && enabled && !on
}

/// "On the ground": in rain the puddles and how far the wet ground goes;
/// in snow the snow lying, the footprints, the snow on avatars, the ice and
/// deep snow.
fn ground_card(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings) {
    card(ui, p, "mountain-filled", aurora_i18n::tr!("ui-weather-ground"), None, |ui, _| {
        if !w.snowing() {
            switch_row(
                ui,
                p,
                "droplet-filled",
                aurora_i18n::tr!("ui-weather-puddles"),
                aurora_i18n::tr!("ui-weather-puddles-tip"),
                &mut w.puddles,
            );
            // the wet ground is drawn in any rain, the puddles or not
            let distance = format!("{:.0} m", w.puddle_distance);
            slider_row(
                ui,
                p,
                (aurora_i18n::tr!("ui-weather-distance"), aurora_i18n::tr!("ui-weather-distance-tip")),
                &distance,
                None,
                egui::Slider::new(&mut w.puddle_distance, PUDDLE_DISTANCE).step_by(1.0),
            );
            return;
        }
        switch_row(
            ui,
            p,
            "mountain-filled",
            aurora_i18n::tr!("ui-weather-snow-settles"),
            aurora_i18n::tr!("ui-weather-snow-settles-tip"),
            &mut w.snow_settles,
        );
        let settles = w.snow_settles;
        ui.add_enabled_ui(settles, |ui| {
            let distance = format!("{:.0} m", w.snow_distance);
            slider_row(
                ui,
                p,
                (
                    aurora_i18n::tr!("ui-weather-snow-distance"),
                    aurora_i18n::tr!("ui-weather-snow-distance-tip"),
                ),
                &distance,
                None,
                egui::Slider::new(&mut w.snow_distance, SNOW_DISTANCE).step_by(1.0),
            );
            switch_row(
                ui,
                p,
                "shoe",
                aurora_i18n::tr!("ui-weather-footprints"),
                aurora_i18n::tr!("ui-weather-footprints-tip"),
                &mut w.snow_footprints,
            );
            let footprints = w.snow_footprints;
            ui.add_enabled_ui(footprints, |ui| {
                let reach = format!("{:.0} m", w.snow_footprints_reach);
                slider_row(
                    ui,
                    p,
                    (
                        aurora_i18n::tr!("ui-weather-footprints-reach"),
                        aurora_i18n::tr!("ui-weather-footprints-reach-tip"),
                    ),
                    &reach,
                    None,
                    egui::Slider::new(&mut w.snow_footprints_reach, 32.0..=64.0).step_by(8.0),
                );
            });
        });
        // snow gathering on avatars, whether or not it settles on the ground
        switch_row(
            ui,
            p,
            "user",
            aurora_i18n::tr!("ui-weather-avatar-snow"),
            aurora_i18n::tr!("ui-weather-avatar-snow-tip"),
            &mut w.snow_on_avatars,
        );
        switch_row(
            ui,
            p,
            "ice-skating",
            aurora_i18n::tr!("ui-weather-ice"),
            aurora_i18n::tr!("ui-weather-ice-tip"),
            &mut w.ice,
        );
        ui.add_enabled_ui(settles, |ui| {
            deep_snow_row(ui, p, w);
            let deep = w.snow_deep;
            ui.add_enabled_ui(deep, |ui| {
                let reach = format!("{:.0} m", w.snow_deep_reach);
                slider_row(
                    ui,
                    p,
                    (
                        aurora_i18n::tr!("ui-weather-deep-snow-reach"),
                        aurora_i18n::tr!("ui-weather-deep-snow-reach-tip"),
                    ),
                    &reach,
                    None,
                    egui::Slider::new(&mut w.snow_deep_reach, DEEP_SNOW_REACH).step_by(1.0),
                );
            });
        });
    });
}

/// "Deep snow", with the mark of an experimental setting after its label.
fn deep_snow_row(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings) {
    let text = aurora_i18n::tr!("ui-weather-deep-snow");
    let tip = aurora_i18n::tr!("ui-weather-deep-snow-tip");
    ui.horizontal(|ui| {
        widgets::glyph(ui, "snowflake", p.muted, 15.0);
        let gap = ui.spacing().item_spacing.x;
        let width = ui.available_width() - widgets::SWITCH_SIZE.x - 14.0 - gap * 2.0;
        let galley = ui
            .painter()
            .layout_no_wrap(text.to_owned(), egui::FontId::proportional(LABEL_SIZE), p.ink);
        label(ui, p, text, tip, width.min(galley.size().x + 1.0));
        let (mark, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
        widgets::experimental_mark(ui, p, mark, ui.scope_id().with("deep_snow_experimental"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            widgets::switch(ui, p, &mut w.snow_deep).on_hover_text(tip);
        });
    });
}

/// "Wind": its switch on the title's right; whether it blows the region's
/// way, then its compass (where it comes from: click or drag on it) beside
/// its lulls, its gusts and its direction.
fn wind_card(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings) {
    let mut on = w.wind_on;
    let head = Head {
        on: &mut on,
        tip: aurora_i18n::tr!("ui-weather-wind-on-tip"),
        locked: false,
    };
    card(ui, p, "wind", aurora_i18n::tr!("ui-weather-wind"), Some(head), |ui, on| {
        w.wind_on = on;
        ui.add_enabled_ui(on, |ui| wind_rows(ui, p, w));
    });
}

/// The "Wind" card's rows, under its switch.
fn wind_rows(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings) {
    switch_row(
        ui,
        p,
        "map-pin-filled",
        aurora_i18n::tr!("ui-weather-wind-follow-region"),
        aurora_i18n::tr!("ui-weather-wind-follow-region-tip"),
        &mut w.wind_follow_region,
    );
    // the compass gives up some of its size before the sliders beside it do
    let side = compass_side(ui.available_width());
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.add_enabled_ui(!w.wind_follow_region, |ui| {
                compass(ui, p, &mut w.wind_from, side, aurora_i18n::tr!("ui-weather-wind-from-tip"));
            });
            let summary = wind_summary(w);
            ui.allocate_ui_with_layout(Vec2::new(side, 16.0), Layout::top_down(Align::Center), |ui| {
                ui.label(RichText::new(summary).size(ENDS_SIZE).color(p.muted));
            });
        });
        ui.vertical(|ui| {
            // the wind wanders between its lulls and its gusts;
            // dragging one past the other takes it along
            let lulls = wind_word(w.wind_min);
            if slider_row(
                ui,
                p,
                (aurora_i18n::tr!("ui-weather-lulls"), aurora_i18n::tr!("ui-weather-wind-tip")),
                lulls,
                None,
                egui::Slider::new(&mut w.wind_min, 0.0..=1.0),
            )
            .changed()
            {
                w.wind_max = w.wind_max.max(w.wind_min);
            }
            let gusts = wind_word(w.wind_max);
            if slider_row(
                ui,
                p,
                (aurora_i18n::tr!("ui-weather-gusts"), aurora_i18n::tr!("ui-weather-gusts-tip")),
                gusts,
                None,
                egui::Slider::new(&mut w.wind_max, 0.0..=1.0),
            )
            .changed()
            {
                w.wind_min = w.wind_min.min(w.wind_max);
            }
            ui.add_enabled_ui(!w.wind_follow_region, |ui| {
                let from = format!("{} · {:.0}°", compass_point(w.wind_from), w.wind_from);
                slider_row(
                    ui,
                    p,
                    (
                        aurora_i18n::tr!("ui-weather-wind-from"),
                        aurora_i18n::tr!("ui-weather-wind-from-tip"),
                    ),
                    &from,
                    None,
                    egui::Slider::new(&mut w.wind_from, 0.0..=355.0).step_by(f64::from(DIRECTION_STEP)),
                );
            });
        });
    });
}

/// The side of the wind's compass in a card row `width` wide: about a
/// third of it (0.36), between [`COMPASS_MIN`] and [`COMPASS`].
pub(crate) fn compass_side(width: f32) -> f32 {
    (width * 0.36).clamp(COMPASS_MIN, COMPASS)
}

/// Degrees clockwise from north of `pos` seen from `center`, north up.
fn bearing(center: egui::Pos2, pos: egui::Pos2) -> f32 {
    let d = pos - center;
    d.x.atan2(-d.y).to_degrees().rem_euclid(360.0)
}

/// A direction on the wind's slider: its steps, 0 to 355.
fn snap_direction(degrees: f32) -> f32 {
    ((degrees / DIRECTION_STEP).round() * DIRECTION_STEP).rem_euclid(360.0)
}

/// The point at `degrees` clockwise from north, `radius` from `center`.
fn at(center: egui::Pos2, radius: f32, degrees: f32) -> egui::Pos2 {
    let a = degrees.to_radians();
    center + Vec2::new(a.sin(), -a.cos()) * radius
}

/// The wind's compass, north up: a dot on its rim where the wind comes
/// `from` (degrees clockwise from north), an arrow the way it blows. A
/// click or a drag sets where it comes from, in the slider's steps. The
/// Weather page's wind and the Sea page's (`environment/sea.rs`).
pub(crate) fn compass(ui: &mut egui::Ui, p: &Palette, from: &mut f32, side: f32, tip: impl Into<egui::WidgetText>) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click_and_drag());
    let enabled = ui.is_enabled();
    if enabled
        && (resp.dragged() || resp.clicked())
        && let Some(pos) = resp.interact_pointer_pos()
        && pos.distance(rect.center()) > 4.0
    {
        *from = snap_direction(bearing(rect.center(), pos));
    }
    let resp = resp.on_hover_text(tip);
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    let fade = |c: egui::Color32| if enabled { c } else { c.gamma_multiply(0.45) };
    let painter = ui.painter();
    let c = rect.center();
    let r = side * 0.5 - 1.0;
    painter.circle_filled(c, r, p.bar);
    painter.circle_stroke(c, r * 0.84, Stroke::new(1.0, fade(p.raised)));
    for i in 0..8 {
        let deg = i as f32 * 45.0;
        let (inner, outer) = if i % 2 == 0 { (r * 0.9, r * 0.98) } else { (r * 0.92, r * 0.97) };
        painter.line_segment([at(c, inner, deg), at(c, outer, deg)], Stroke::new(1.5, fade(p.muted_dim)));
    }
    let font = egui::FontId::proportional(10.0);
    for (deg, north) in [(0.0, true), (90.0, false), (180.0, false), (270.0, false)] {
        let color = if north { p.violet_pale } else { p.muted };
        painter.text(
            at(c, r * 0.66, deg),
            egui::Align2::CENTER_CENTER,
            compass_point(deg),
            font.clone(),
            fade(color),
        );
    }
    // where it comes from, on the rim; the arrow points the way it blows
    painter.circle_filled(at(c, r * 0.84, *from), 4.0, fade(p.teal));
    let to = *from + 180.0;
    let tip = at(c, r * 0.42, to);
    let back = r * 0.3;
    let wing_l = at(c, back, to + 145.0);
    let wing_r = at(c, back, to - 145.0);
    let notch = at(c, back * 0.35, to + 180.0);
    let arrow = fade(p.violet_light);
    painter.add(egui::Shape::convex_polygon(vec![tip, wing_r, notch], arrow, Stroke::NONE));
    painter.add(egui::Shape::convex_polygon(vec![tip, notch, wing_l], arrow, Stroke::NONE));
}

/// "Thunder": the switch, then how often lightning strikes. It comes with
/// heavy rain: greyed while it snows, or while nothing falls.
fn thunder_card(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings) {
    let snowing = w.snowing();
    let mut on = w.thunder;
    ui.add_enabled_ui(!snowing && w.precipitation_on, |ui| {
        let head = Head {
            on: &mut on,
            tip: aurora_i18n::tr!("ui-weather-thunder-tip"),
            locked: false,
        };
        card(
            ui,
            p,
            "bolt-filled",
            aurora_i18n::tr!("ui-weather-thunder"),
            Some(head),
            |ui, on| {
                w.thunder = on;
                let note = if snowing {
                    aurora_i18n::tr!("ui-weather-thunder-snow-note")
                } else {
                    aurora_i18n::tr!("ui-weather-thunder-tip")
                };
                ui.add(egui::Label::new(RichText::new(note).size(VALUE_SIZE).color(p.muted)).wrap());
                ui.add_enabled_ui(w.thunder, |ui| {
                    let often = if w.thunder_frequency < 0.25 {
                        aurora_i18n::tr!("ui-weather-strikes-seldom")
                    } else if w.thunder_frequency < 0.7 {
                        aurora_i18n::tr!("ui-weather-strikes-storm")
                    } else {
                        aurora_i18n::tr!("ui-weather-strikes-often")
                    };
                    slider_row(
                        ui,
                        p,
                        (aurora_i18n::tr!("ui-weather-strikes"), aurora_i18n::tr!("ui-weather-strikes-tip")),
                        often,
                        Some((
                            aurora_i18n::tr!("ui-weather-strikes-seldom"),
                            aurora_i18n::tr!("ui-weather-strikes-often"),
                        )),
                        egui::Slider::new(&mut w.thunder_frequency, 0.0..=1.0),
                    );
                });
            },
        );
    });
}

/// The word for how thick the fog is, 0 (a mist) to 1.
fn fog_word(v: f32) -> &'static str {
    if v < 0.2 {
        aurora_i18n::tr!("ui-weather-fog-mist")
    } else if v < 0.5 {
        aurora_i18n::tr!("ui-weather-fog-light")
    } else if v < 0.8 {
        aurora_i18n::tr!("ui-weather-fog-thick")
    } else {
        aurora_i18n::tr!("ui-weather-fog-dense")
    }
}

/// "Fog": how it is drawn, how thick and how high, how the wind carries
/// it, its glow around the lights, and its colour (weather/fog.rs).
fn fog_card(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings, auto: Option<&WeatherSettings>) {
    let mut view = auto.cloned();
    let owned = view.is_some();
    let mut on = view.as_ref().map_or(w.fog_on, |v| v.fog_on);
    let head = Head {
        on: &mut on,
        tip: if owned {
            aurora_i18n::tr!("ui-weather-auto-owned-tip")
        } else {
            aurora_i18n::tr!("ui-weather-fog-on-tip")
        },
        locked: owned,
    };
    card(ui, p, "mist", aurora_i18n::tr!("ui-weather-fog"), Some(head), |ui, on| {
        if !owned {
            w.fog_on = on;
        }
        // (Aurora's fog may be off for now: how it looks stays the user's
        // to set)
        ui.add_enabled_ui(on || owned, |ui| fog_rows(ui, p, w, view.as_mut()));
    });
}

/// The "Fog" card's rows, under its switch.
/// `view`: Aurora's fog, while it decides how thick and how high (those
/// two rows show it, greyed).
fn fog_rows(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings, view: Option<&mut WeatherSettings>) {
    ui.horizontal(|ui| {
        let gap = ui.spacing().item_spacing.x;
        let options = [
            (aurora_i18n::tr!("ui-weather-fog-look-height"), true),
            (aurora_i18n::tr!("ui-weather-fog-look-volume"), true),
            (aurora_i18n::tr!("ui-weather-fog-look-lights"), true),
        ];
        let width = ui.available_width() - widgets::segmented_size(ui, &options).x - gap;
        label(
            ui,
            p,
            aurora_i18n::tr!("ui-weather-fog-look"),
            aurora_i18n::tr!("ui-weather-fog-look-tip"),
            width,
        );
        let mut i = FogTier::ALL.iter().position(|t| *t == w.fog_tier).unwrap_or(2);
        if widgets::segmented(ui, p, &mut i, &options) {
            w.fog_tier = FogTier::ALL[i.min(2)];
        }
    });
    match view {
        Some(v) => {
            ui.add_enabled_ui(false, |ui| fog_amount_rows(ui, p, v))
                .response
                .on_disabled_hover_text(aurora_i18n::tr!("ui-weather-auto-owned-tip"));
        }
        None => fog_amount_rows(ui, p, w),
    }
    ui.columns(2, |cols| {
        let [left, right] = cols else { return };
        let drift = format!("{:.0} %", w.fog_drift * 100.0);
        slider_row(
            left,
            p,
            (
                aurora_i18n::tr!("ui-weather-fog-drift"),
                aurora_i18n::tr!("ui-weather-fog-drift-tip"),
            ),
            &drift,
            Some((
                aurora_i18n::tr!("ui-weather-fog-still"),
                aurora_i18n::tr!("ui-weather-fog-windblown"),
            )),
            egui::Slider::new(&mut w.fog_drift, 0.0..=1.0),
        );
        let glow = format!("{:.0} %", w.fog_anisotropy / FOG_ANISOTROPY.end() * 100.0);
        slider_row(
            right,
            p,
            (aurora_i18n::tr!("ui-weather-fog-glow"), aurora_i18n::tr!("ui-weather-fog-glow-tip")),
            &glow,
            Some((
                aurora_i18n::tr!("ui-weather-fog-glow-soft"),
                aurora_i18n::tr!("ui-weather-fog-glow-tight"),
            )),
            egui::Slider::new(&mut w.fog_anisotropy, FOG_ANISOTROPY),
        );
    });
    switch_row(
        ui,
        p,
        "cloud-filled",
        aurora_i18n::tr!("ui-weather-fog-from-sky"),
        aurora_i18n::tr!("ui-weather-fog-from-sky-tip"),
        &mut w.fog_from_sky,
    );
    ui.horizontal(|ui| {
        widgets::glyph(ui, "palette-filled", p.muted, 15.0);
        let gap = ui.spacing().item_spacing.x;
        let width = ui.available_width() - widgets::SWITCH_SIZE.x - ui.spacing().interact_size.x - 2.0 * gap;
        label(
            ui,
            p,
            aurora_i18n::tr!("ui-weather-fog-follow-sky"),
            aurora_i18n::tr!("ui-weather-fog-follow-sky-tip"),
            width,
        );
        let to_byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
        let mut rgba = [to_byte(w.fog_colour[0]), to_byte(w.fog_colour[1]), to_byte(w.fog_colour[2]), 255];
        ui.add_enabled_ui(!w.fog_follow_sky, |ui| {
            if widgets::color_button(ui, p, "weather fog colour", &mut rgba, false)
                .on_hover_text(aurora_i18n::tr!("ui-weather-fog-colour-tip"))
                .changed()
            {
                w.fog_colour = [rgba[0], rgba[1], rgba[2]].map(|c| f32::from(c) / 255.0);
            }
        });
        widgets::switch(ui, p, &mut w.fog_follow_sky).on_hover_text(aurora_i18n::tr!("ui-weather-fog-follow-sky-tip"));
    });
}

/// The fog's thickness and height.
fn fog_amount_rows(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings) {
    slider_row(
        ui,
        p,
        (
            aurora_i18n::tr!("ui-weather-fog-density"),
            aurora_i18n::tr!("ui-weather-fog-density-tip"),
        ),
        fog_word(w.fog_density),
        Some((aurora_i18n::tr!("ui-weather-fog-mist"), aurora_i18n::tr!("ui-weather-fog-dense"))),
        egui::Slider::new(&mut w.fog_density, 0.0..=1.0),
    );
    let height = format!("{:.0} m", w.fog_height);
    slider_row(
        ui,
        p,
        (
            aurora_i18n::tr!("ui-weather-fog-height"),
            aurora_i18n::tr!("ui-weather-fog-height-tip"),
        ),
        &height,
        Some((aurora_i18n::tr!("ui-weather-fog-low"), aurora_i18n::tr!("ui-weather-fog-high"))),
        egui::Slider::new(&mut w.fog_height, FOG_HEIGHT).logarithmic(true),
    );
}

/// "Colour": the colour and opacity of what falls (the rain's thickness in
/// rain; the snow's fall and melting in snow) and the fog following that
/// colour; the presets above set them too.
fn tint_card(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings) {
    card(ui, p, "palette-filled", aurora_i18n::tr!("ui-weather-tint"), None, |ui, _| {
        let snowing = w.snowing();
        let (tint, opacity) = if snowing {
            (&mut w.snow_tint, &mut w.snow_opacity)
        } else {
            (&mut w.rain_tint, &mut w.rain_opacity)
        };
        colour_row(
            ui,
            p,
            if snowing {
                aurora_i18n::tr!("ui-weather-snow-colour")
            } else {
                aurora_i18n::tr!("ui-weather-rain-colour")
            },
            aurora_i18n::tr!("ui-weather-fall-colour-tip"),
            tint,
        );
        let shown = format!("{:.0} %", *opacity * 100.0);
        slider_row(
            ui,
            p,
            (
                aurora_i18n::tr!("ui-weather-fall-opacity"),
                aurora_i18n::tr!("ui-weather-fall-opacity-tip"),
            ),
            &shown,
            None,
            egui::Slider::new(opacity, 0.0..=crate::weather::tint::OPACITY_MAX),
        );
        if snowing {
            let speed = format!("{:.0} %", w.fall_speed * 100.0);
            slider_row(
                ui,
                p,
                (
                    aurora_i18n::tr!("ui-weather-fall-speed"),
                    aurora_i18n::tr!("ui-weather-fall-speed-tip"),
                ),
                &speed,
                None,
                egui::Slider::new(&mut w.fall_speed, crate::weather::tint::FALL_SPEED),
            );
            let flutter = format!("{:.0} %", w.flutter * 100.0);
            slider_row(
                ui,
                p,
                (aurora_i18n::tr!("ui-weather-flutter"), aurora_i18n::tr!("ui-weather-flutter-tip")),
                &flutter,
                None,
                egui::Slider::new(&mut w.flutter, crate::weather::tint::FLUTTER),
            );
            switch_row(
                ui,
                p,
                "sun-filled",
                aurora_i18n::tr!("ui-weather-fall-melts"),
                aurora_i18n::tr!("ui-weather-fall-melts-tip"),
                &mut w.fall_melts,
            );
        } else {
            let thick = format!("{:.0} %", w.liquid_thickness * 100.0);
            slider_row(
                ui,
                p,
                (
                    aurora_i18n::tr!("ui-weather-thickness"),
                    aurora_i18n::tr!("ui-weather-thickness-tip"),
                ),
                &thick,
                Some((
                    aurora_i18n::tr!("ui-weather-thickness-clear"),
                    aurora_i18n::tr!("ui-weather-thickness-thick"),
                )),
                egui::Slider::new(&mut w.liquid_thickness, 0.0..=1.0),
            );
        }
        switch_row(
            ui,
            p,
            "mist",
            aurora_i18n::tr!("ui-weather-fog-follows-fall"),
            aurora_i18n::tr!("ui-weather-fog-follows-fall-tip"),
            &mut w.fog_follows_fall,
        );
    });
}

/// "Debris": what the wind blows about (the user's choice: the viewer
/// cannot know the place), how much, leaves coming on the wind where no
/// foliage is near, and tumbleweeds.
fn debris_card(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings) {
    let mut on = w.debris_on;
    let head = Head {
        on: &mut on,
        tip: aurora_i18n::tr!("ui-weather-debris-on-tip"),
        locked: false,
    };
    card(ui, p, "leaf-filled", aurora_i18n::tr!("ui-weather-debris"), Some(head), |ui, on| {
        w.debris_on = on;
        ui.add_enabled_ui(on, |ui| {
            let options = [
                (aurora_i18n::tr!("ui-weather-debris-leaves"), true),
                (aurora_i18n::tr!("ui-weather-debris-sand"), true),
                (aurora_i18n::tr!("ui-weather-debris-paper"), true),
                (aurora_i18n::tr!("ui-weather-debris-embers"), true),
                (aurora_i18n::tr!("ui-weather-debris-motes"), true),
            ];
            let mut i = crate::weather::DebrisChoice::ALL
                .iter()
                .position(|k| *k == w.debris_kind)
                .unwrap_or(0);
            if widgets::segmented(ui, p, &mut i, &options) {
                w.debris_kind = crate::weather::DebrisChoice::ALL[i.min(crate::weather::DebrisChoice::ALL.len() - 1)];
            }
            let amount = format!("{:.0} %", w.debris_density * 100.0);
            slider_row(
                ui,
                p,
                (
                    aurora_i18n::tr!("ui-weather-debris-density"),
                    aurora_i18n::tr!("ui-weather-debris-density-tip"),
                ),
                &amount,
                Some((
                    aurora_i18n::tr!("ui-weather-debris-few"),
                    aurora_i18n::tr!("ui-weather-debris-many"),
                )),
                egui::Slider::new(&mut w.debris_density, 0.0..=1.0),
            );
            match w.debris_kind {
                crate::weather::DebrisChoice::Leaves => pictures_rows(ui, p, &mut w.debris_pictures_leaves, PictureSet::Leaves),
                crate::weather::DebrisChoice::Paper => pictures_rows(ui, p, &mut w.debris_pictures_paper, PictureSet::Paper),
                _ => {}
            }
            if w.debris_kind == crate::weather::DebrisChoice::Leaves {
                switch_row(
                    ui,
                    p,
                    "wind",
                    aurora_i18n::tr!("ui-weather-debris-stream"),
                    aurora_i18n::tr!("ui-weather-debris-stream-tip"),
                    &mut w.debris_stream,
                );
            }
        });
        // tumbleweeds roll with any debris or none
        switch_row(
            ui,
            p,
            "circle-filled",
            aurora_i18n::tr!("ui-weather-tumbleweeds"),
            aurora_i18n::tr!("ui-weather-tumbleweeds-tip"),
            &mut w.tumbleweeds,
        );
    });
}

/// "Presets": the whole weather at once (what falls and its colour, the
/// fog, the wind's strength, the debris), full width above the cards: the
/// built-in ones, then the user's own (what is drawn now marked, each with a
/// button that deletes it), and the weather now saved under a name.
fn presets_card(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings) {
    use crate::weather::{CurrentPreset, PRESET_NAME_MAX, WeatherPreset};
    card(ui, p, "sparkles-filled", aurora_i18n::tr!("ui-weather-presets"), None, |ui, _| {
        let drawn = w.drawn_presets();
        let button = |ui: &mut egui::Ui, name: &str, on: bool, tip: &str| {
            let text = RichText::new(name).size(LABEL_SIZE);
            ui.add(egui::Button::new(text).selected(on)).on_hover_text(tip).clicked()
        };
        let mut pick = None;
        let mut forget = None;
        ui.horizontal_wrapped(|ui| {
            for preset in WeatherPreset::ALL {
                let on = drawn.contains(&CurrentPreset::BuiltIn(preset));
                if button(ui, preset.label(), on, aurora_i18n::tr!("ui-weather-presets-tip")) {
                    w.apply_preset(preset);
                    // a preset is the user's weather: Aurora no longer decides
                    w.auto.on = false;
                    w.auto.main_was_off = false;
                }
            }
            for (i, saved) in w.saved.iter().enumerate() {
                let on = drawn.contains(&CurrentPreset::Saved(i));
                if button(ui, &saved.name, on, aurora_i18n::tr!("ui-weather-preset-saved-tip")) {
                    pick = Some(i);
                }
                // (its own button: deleting one must not take drawing it first)
                if widgets::icon_button(ui, p, "trash-filled", aurora_i18n::tr!("ui-weather-preset-forget-tip"), true) {
                    forget = Some(i);
                }
            }
        });
        if let Some(i) = pick {
            w.apply_saved(i);
            w.auto.on = false;
            w.auto.main_was_off = false;
        }
        if let Some(i) = forget {
            w.saved.remove(i);
        }
        // the weather now, saved under a name (kept while it is typed)
        let id = egui::Id::unique("weather_preset_name");
        let mut name: String = ui.data_mut(|d| d.get_temp(id)).unwrap_or_default();
        ui.horizontal(|ui| {
            let gap = ui.spacing().item_spacing.x;
            let tip = aurora_i18n::tr!("ui-weather-preset-save-tip");
            let text = RichText::new(aurora_i18n::tr!("ui-weather-preset-save"))
                .size(LABEL_SIZE)
                .color(p.ink);
            ui.label(text).on_hover_text(tip);
            let field = ui.add(
                egui::TextEdit::singleline(&mut name)
                    .hint_text(aurora_i18n::tr!("ui-weather-preset-save-hint"))
                    .char_limit(PRESET_NAME_MAX)
                    .desired_width((ui.available_width() - 24.0 - gap).clamp(0.0, 240.0)),
            );
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ok = !name.trim().is_empty();
            if (widgets::icon_button(ui, p, "device-floppy-filled", tip, ok) || entered) && w.save_preset(&name) {
                name.clear();
            }
        });
        ui.data_mut(|d| d.insert_temp(id, name));
    });
}

/// Which pictures a file chooser adds to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PictureSet {
    Leaves,
    Paper,
}

/// The files picked in the chooser (its own thread), for their list.
static PICKED: std::sync::Mutex<Vec<(PictureSet, Vec<std::path::PathBuf>)>> = std::sync::Mutex::new(Vec::new());
/// A chooser is open: one at a time.
static CHOOSING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The debris' own pictures (leaves or paper): their file names, each with
/// a button to take it out, and one to add more (a file chooser, off the
/// frame); none: the drawn shapes.
fn pictures_rows(ui: &mut egui::Ui, p: &Palette, list: &mut Vec<std::path::PathBuf>, set: PictureSet) {
    use crate::scene::debris_textures::MAX;
    if let Ok(mut picked) = PICKED.lock() {
        picked.retain(|(s, files)| {
            if *s != set {
                return true;
            }
            for f in files {
                if list.len() < MAX && !list.contains(f) {
                    list.push(f.clone());
                }
            }
            false
        });
    }
    ui.horizontal(|ui| {
        widgets::glyph(ui, "photo-filled", p.muted, 15.0);
        let gap = ui.spacing().item_spacing.x;
        let width = ui.available_width() - ui.spacing().interact_size.x * 2.0 - gap;
        label(
            ui,
            p,
            aurora_i18n::tr!("ui-weather-debris-pictures"),
            aurora_i18n::tr!("ui-weather-debris-pictures-tip"),
            width,
        );
        let choosing = CHOOSING.load(std::sync::atomic::Ordering::Relaxed);
        let add = ui
            .add_enabled(
                list.len() < MAX && !choosing,
                egui::Button::new(RichText::new(aurora_i18n::tr!("ui-weather-debris-pictures-add")).size(LABEL_SIZE)),
            )
            .on_hover_text(aurora_i18n::tr!("ui-weather-debris-pictures-tip"));
        if add.clicked() && !CHOOSING.swap(true, std::sync::atomic::Ordering::Relaxed) {
            let ctx = ui.ctx().clone();
            let spawned = std::thread::Builder::new().name("aurora-debris-pictures".into()).spawn(move || {
                let files = rfd::FileDialog::new()
                    .set_title(aurora_i18n::tr!("ui-weather-debris-pictures"))
                    .add_filter(
                        aurora_i18n::tr!("ui-weather-debris-pictures-type"),
                        &["png", "jpg", "jpeg", "tga", "bmp", "webp"],
                    )
                    .pick_files();
                if let (Some(files), Ok(mut picked)) = (files, PICKED.lock()) {
                    picked.push((set, files));
                }
                CHOOSING.store(false, std::sync::atomic::Ordering::Relaxed);
                ctx.request_repaint();
            });
            if spawned.is_err() {
                CHOOSING.store(false, std::sync::atomic::Ordering::Relaxed);
            }
        }
    });
    let mut gone = None;
    for (i, path) in list.iter().enumerate() {
        ui.horizontal(|ui| {
            let name = path
                .file_name()
                .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
            let width = ui.available_width() - ui.spacing().interact_size.y - ui.spacing().item_spacing.x;
            label(ui, p, &name, &path.display().to_string(), width);
            if widgets::icon_button(ui, p, "x", aurora_i18n::tr!("ui-weather-debris-pictures-remove"), true) {
                gone = Some(i);
            }
        });
    }
    if let Some(i) = gone {
        list.remove(i);
    }
}

/// A colour setting (sRGB 0..1): its label, a colour button on the right.
fn colour_row(ui: &mut egui::Ui, p: &Palette, text: &str, tip: &str, colour: &mut [f32; 3]) {
    ui.horizontal(|ui| {
        widgets::glyph(ui, "palette-filled", p.muted, 15.0);
        let gap = ui.spacing().item_spacing.x;
        let width = ui.available_width() - ui.spacing().interact_size.x - gap;
        label(ui, p, text, tip, width);
        let to_byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
        let mut rgba = [to_byte(colour[0]), to_byte(colour[1]), to_byte(colour[2]), 255];
        if widgets::color_button(ui, p, text, &mut rgba, false).on_hover_text(tip).changed() {
            *colour = [rgba[0], rgba[1], rgba[2]].map(|c| f32::from(c) / 255.0);
        }
    });
}

/// The aurora's colour at its foot: green, teal in the brand's colours.
fn aurora_foot(p: &Palette, colours: AuroraColours) -> egui::Color32 {
    match colours {
        AuroraColours::Aurora => p.teal,
        _ => egui::Color32::from_rgb(0x34, 0xD3, 0x7A), // theme-guard: content — the aurora's own green
    }
}

/// The aurora's colour toward its top.
fn aurora_top(p: &Palette, colours: AuroraColours) -> egui::Color32 {
    match colours {
        AuroraColours::Green => egui::Color32::from_rgb(0x9C, 0xF5, 0xC2), // theme-guard: content — the aurora's pale green top
        AuroraColours::Violet => egui::Color32::from_rgb(0xA7, 0x8B, 0xFA), // theme-guard: content — the aurora's violet top
        AuroraColours::Red => egui::Color32::from_rgb(0xF8, 0x71, 0x71),   // theme-guard: content — the aurora's red top
        AuroraColours::Aurora => p.violet,
    }
}

/// "Northern lights": the switch, a preview of the night sky, how bright,
/// where and how high, and their colours.
fn northern_lights_card(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings) {
    let mut on = w.aurora;
    let head = Head {
        on: &mut on,
        tip: aurora_i18n::tr!("ui-weather-northern-lights-tip"),
        locked: false,
    };
    card(
        ui,
        p,
        "sparkles-filled",
        aurora_i18n::tr!("ui-weather-northern-lights"),
        Some(head),
        |ui, on| {
            w.aurora = on;
            ui.add_enabled_ui(w.aurora, |ui| {
                aurora_preview(ui, p, w);
                let bright = format!("{:.0} %", w.aurora_intensity * 100.0);
                slider_row(
                    ui,
                    p,
                    (
                        aurora_i18n::tr!("ui-weather-northern-lights-brightness"),
                        aurora_i18n::tr!("ui-weather-northern-lights-brightness-tip"),
                    ),
                    &bright,
                    Some((
                        aurora_i18n::tr!("ui-weather-northern-lights-faint"),
                        aurora_i18n::tr!("ui-weather-northern-lights-display"),
                    )),
                    egui::Slider::new(&mut w.aurora_intensity, 0.0..=1.0),
                );
                ui.columns(2, |cols| {
                    let [left, right] = cols else { return };
                    let heading = format!("{} · {:.0}°", compass_point(w.aurora_heading), w.aurora_heading);
                    slider_row(
                        left,
                        p,
                        (
                            aurora_i18n::tr!("ui-weather-northern-lights-direction"),
                            aurora_i18n::tr!("ui-weather-northern-lights-direction-tip"),
                        ),
                        &heading,
                        None,
                        egui::Slider::new(&mut w.aurora_heading, 0.0..=355.0).step_by(f64::from(DIRECTION_STEP)),
                    );
                    let height = format!("{:.0} %", w.aurora_height * 100.0);
                    slider_row(
                        right,
                        p,
                        (
                            aurora_i18n::tr!("ui-weather-northern-lights-height"),
                            aurora_i18n::tr!("ui-weather-northern-lights-height-tip"),
                        ),
                        &height,
                        None,
                        egui::Slider::new(&mut w.aurora_height, 0.0..=1.0),
                    );
                });
                ui.horizontal(|ui| {
                    let gap = ui.spacing().item_spacing.x;
                    let names = colour_names();
                    let options = names.map(|n| (n, true));
                    let width = ui.available_width() - widgets::segmented_size(ui, &options).x - gap;
                    label(
                        ui,
                        p,
                        aurora_i18n::tr!("ui-weather-northern-lights-colours"),
                        aurora_i18n::tr!("ui-weather-northern-lights-colours-choice-tip"),
                        width,
                    );
                    let mut i = usize::from(w.aurora_colours.index());
                    if widgets::segmented(ui, p, &mut i, &options) {
                        w.aurora_colours = AuroraColours::ALL.get(i).copied().unwrap_or_default();
                    }
                });
                ui.horizontal(|ui| {
                    widgets::glyph(ui, "moon-filled", p.violet_pale, 13.0);
                    ui.label(
                        RichText::new(aurora_i18n::tr!("ui-weather-northern-lights-night"))
                            .size(ENDS_SIZE)
                            .color(p.muted),
                    );
                });
            });
        },
    );
}

/// The night sky as a strip of horizon, north in its middle: the curtain
/// of light toward its direction, as high as its foot is seen, as bright as
/// it is set, in its colours.
fn aurora_preview(ui: &mut egui::Ui, p: &Palette, w: &WeatherSettings) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, AURORA_PREVIEW_H), Sense::hover());
    let enabled = ui.is_enabled();
    let fade = |c: egui::Color32| if enabled { c } else { c.gamma_multiply(0.4) };
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let radius = ui.visuals().window_corner_radius;
    painter.rect_filled(rect, radius, p.navy);
    // a few stars, always at the same places
    for (x, y, s) in [
        (0.12, 0.2, 1.2),
        (0.3, 0.42, 0.8),
        (0.47, 0.12, 1.0),
        (0.63, 0.3, 1.3),
        (0.81, 0.16, 0.9),
        (0.9, 0.46, 0.8),
    ] {
        let pos = egui::pos2(rect.left() + rect.width() * x, rect.top() + rect.height() * y);
        painter.circle_filled(pos, s, fade(p.ink.gamma_multiply(0.6)));
    }
    let ground = rect.bottom() - 14.0;
    // north in the middle, the whole round of the horizon across
    let heading = (w.aurora_heading + 180.0).rem_euclid(360.0) - 180.0;
    let center_x = rect.center().x + heading / 360.0 * rect.width();
    let band_w = rect.width() * 0.42;
    let band_h = 34.0;
    let foot = ground - 4.0 - w.aurora_height * (rect.height() - band_h - 22.0);
    let strength = 0.25 + 0.75 * w.aurora_intensity;
    let (low, high) = (aurora_foot(p, w.aurora_colours), aurora_top(p, w.aurora_colours));
    // drawn again one width aside, so that it wraps round the edges
    for shift in [-rect.width(), 0.0, rect.width()] {
        let cx = center_x + shift;
        if cx + band_w * 0.5 < rect.left() || cx - band_w * 0.5 > rect.right() {
            continue;
        }
        painter.add(egui::Shape::mesh(curtain(cx, foot, band_w, band_h, strength, low, high, enabled)));
    }
    painter.rect_filled(
        egui::Rect::from_min_max(egui::pos2(rect.left(), ground), rect.max),
        egui::CornerRadius::ZERO,
        p.bar,
    );
    let font = egui::FontId::proportional(9.5);
    for deg in [0.0f32, 90.0, 180.0, 270.0] {
        let x = rect.center().x + ((deg + 180.0).rem_euclid(360.0) - 180.0) / 360.0 * rect.width();
        painter.text(
            egui::pos2(x, ground + 7.0),
            egui::Align2::CENTER_CENTER,
            compass_point(deg),
            font.clone(),
            fade(p.muted),
        );
    }
    widgets::paint_glyph(
        &painter,
        "moon-filled",
        egui::pos2(rect.right() - 14.0, rect.top() + 13.0),
        13.0,
        fade(p.violet_pale),
    );
}

/// How much of the curtain shows at `u` across it (0 and 1 its sides).
/// `sin(PI)` is a hair below zero in `f32`, and its power 1.5 is NaN: a NaN
/// alpha that stopped a development build at the colour's assertion (the
/// merge queue's run of 2026-11-21), so the sine is held at zero first.
fn side_fade(u: f32) -> f32 {
    (u * std::f32::consts::PI).sin().max(0.0).powf(1.5)
}

/// The curtain of light: a mesh whose colour goes from `low` at its foot to
/// `high` toward its top, fading out at its top, its foot and its sides.
#[allow(clippy::too_many_arguments)]
fn curtain(
    cx: f32,
    foot: f32,
    width: f32,
    height: f32,
    strength: f32,
    low: egui::Color32,
    high: egui::Color32,
    enabled: bool,
) -> egui::Mesh {
    const COLS: usize = 16;
    const ROWS: usize = 6;
    let mut mesh = egui::Mesh::default();
    for row in 0..=ROWS {
        let v = row as f32 / ROWS as f32;
        // 0 at the foot, 1 at the top: brightest a little above its foot
        let profile = (v * 4.0).min(1.0) * (1.0 - v).powf(1.4);
        let color = low.lerp_to_gamma(high, v.powf(0.8));
        for col in 0..=COLS {
            let u = col as f32 / COLS as f32;
            // a gentle wave along it, the sides fading out
            let side = side_fade(u);
            let wave = (u * std::f32::consts::TAU * 1.5).sin() * 3.0 * v;
            let alpha = (profile * side * strength * if enabled { 1.0 } else { 0.4 }).clamp(0.0, 1.0);
            let pos = egui::pos2(cx - width * 0.5 + u * width, foot - v * height + wave);
            mesh.colored_vertex(pos, color.gamma_multiply(alpha));
        }
    }
    let stride = (COLS + 1) as u32;
    for row in 0..ROWS as u32 {
        for col in 0..COLS as u32 {
            let a = row * stride + col;
            mesh.add_triangle(a, a + 1, a + stride);
            mesh.add_triangle(a + 1, a + stride + 1, a + stride);
        }
    }
    mesh
}

/// The height of the foot's buttons.
const FOOT_BUTTON_H: f32 = 24.0;

/// The quality's options, in their order.
fn quality_options() -> [(&'static str, bool); 3] {
    [
        (aurora_i18n::tr!("ui-weather-quality-low"), true),
        (aurora_i18n::tr!("ui-weather-quality-medium"), true),
        (aurora_i18n::tr!("ui-weather-quality-high"), true),
    ]
}

/// Whether the quality and the foot's buttons fit side by side in `ui`'s
/// width, measured in its language and text scale (a fixed width let a long
/// language's buttons run over the quality).
fn foot_in_one_row(ui: &egui::Ui, w: &WeatherSettings) -> bool {
    let gap = ui.spacing().item_spacing.x;
    let label = ui
        .painter()
        .layout_no_wrap(
            aurora_i18n::tr!("ui-weather-quality").to_owned(),
            egui::FontId::proportional(LABEL_SIZE),
            egui::Color32::PLACEHOLDER,
        )
        .size()
        .x;
    let quality = 15.0 + gap + label + gap + widgets::segmented_size(ui, &quality_options()).x;
    let mut buttons = widgets::action_button_fit(ui, "eraser", aurora_i18n::tr!("ui-weather-clean-up"));
    if w.snowing() {
        buttons += gap + widgets::action_button_fit(ui, "snowflake", aurora_i18n::tr!("ui-weather-snow-fill"));
    }
    // a gap at least between the two groups
    quality + gap * 2.0 + buttons <= ui.available_width()
}

/// The foot of the window: the quality on the left; on the right the
/// clean-up and, in snow, the snow fill, or under the quality when they do
/// not fit beside it (`one_row`). The main switch off greys all but the
/// clean-up: what the weather left can still go at once.
fn foot(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings, actions: &mut WeatherActions, one_row: bool) {
    ui.horizontal(|ui| {
        quality(ui, p, w);
        if one_row {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| foot_buttons(ui, p, w, actions));
        }
    });
    if !one_row {
        // a row of its own, as tall as its buttons
        let row = Vec2::new(ui.available_width(), FOOT_BUTTON_H);
        ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| foot_buttons(ui, p, w, actions));
    }
}

/// The weather's quality, greyed with the main switch.
fn quality(ui: &mut egui::Ui, p: &Palette, w: &mut WeatherSettings) {
    let mut i = match w.quality {
        WeatherQuality::Low => 0,
        WeatherQuality::Medium => 1,
        WeatherQuality::High => 2,
    };
    if quality_row(
        ui,
        p,
        w.enabled,
        aurora_i18n::tr!("ui-weather-quality-tip"),
        &mut i,
        &quality_options(),
    ) {
        w.quality = match i {
            0 => WeatherQuality::Low,
            1 => WeatherQuality::Medium,
            _ => WeatherQuality::High,
        };
    }
}

/// A page's quality in its foot (the weather's, and enhanced water's on the
/// Sea page: environment/sea.rs `foot`): its glyph, its label with `tip`,
/// and the choices, greyed unless `enabled`. Whether `selected` changed.
pub(crate) fn quality_row(
    ui: &mut egui::Ui,
    p: &Palette,
    enabled: bool,
    tip: &str,
    selected: &mut usize,
    options: &[(&str, bool)],
) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        widgets::glyph(ui, "adjustments-horizontal-filled", p.muted, 15.0);
        ui.label(RichText::new(aurora_i18n::tr!("ui-weather-quality")).size(LABEL_SIZE).color(p.ink))
            .on_hover_text(tip);
        widgets::segmented(ui, p, selected, options)
    })
    .inner
}

/// The clean-up and, in snow, the snow fill, right to left.
fn foot_buttons(ui: &mut egui::Ui, p: &Palette, w: &WeatherSettings, actions: &mut WeatherActions) {
    let size = Vec2::new(0.0, FOOT_BUTTON_H);
    if widgets::action_button(
        ui,
        p,
        "eraser",
        aurora_i18n::tr!("ui-weather-clean-up"),
        widgets::ActionKind::Flat,
        size,
    )
    .on_hover_text(aurora_i18n::tr!("ui-weather-clean-up-tip"))
    .clicked()
    {
        actions.clean = true;
    }
    if w.snowing()
        && widgets::action_button_if(
            ui,
            p,
            "snowflake",
            aurora_i18n::tr!("ui-weather-snow-fill"),
            widgets::ActionKind::Flat,
            size,
            w.enabled && w.precipitation_on && w.snow_settles,
        )
        .on_hover_text(aurora_i18n::tr!("ui-weather-snow-fill-tip"))
        .clicked()
    {
        actions.fill = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every icon the window draws is embedded: a name that is not (an
    /// outline name of a filled-only icon) draws nothing.
    #[test]
    fn the_graph_labels_fewer_hours_in_a_narrow_window() {
        // wide: every hour, times every two
        assert_eq!(label_strides(60.0, LABEL_W, TIME_W), (1, 2));
        // the narrowest window (about 26 px an hour): every second hour
        assert_eq!(label_strides(26.0, LABEL_W, TIME_W), (2, 2));
        assert_eq!(label_strides(14.0, LABEL_W, TIME_W), (4, 4));
        assert_eq!(label_strides(17.0, LABEL_W, TIME_W), (3, 4));
        // the wide weather tile's graph (about 23 px an hour): times every
        // fourth hour, not overlapping
        assert_eq!(label_strides(23.0, LABEL_W, TIME_W), (2, 4));
    }

    #[test]
    fn every_forecast_day_has_an_icon() {
        use crate::weather::auto::forecast::Day;
        let p = crate::theme::Theme::default().palette();
        for day_type in [DayType::Clear, DayType::Fair, DayType::Cloudy, DayType::Unsettled, DayType::Stormy] {
            for (snow, thunder, chance) in [(false, false, 0.0), (false, false, 0.8), (false, true, 0.8), (true, false, 0.8)] {
                let d = Day {
                    start: 0.0,
                    day_type,
                    high: 10.0,
                    low: 2.0,
                    chance,
                    snow,
                    thunder,
                };
                let (icon, _) = day_icon(&p, &d);
                assert!(crate::ui::icons::embedded(icon), "{day_type:?}: icon {icon:?} is not embedded");
            }
        }
    }

    #[test]
    fn every_icon_of_the_window_exists() {
        let src = include_str!("weather_window.rs");
        let mut checked = 0;
        for marker in ["card(", "glyph(", "chip(", "icon_button(", "switch_row(", "tile("] {
            let mut rest = src;
            while let Some(at) = rest.find(marker) {
                rest = &rest[at + marker.len()..];
                let window = &rest[..rest.len().min(120)];
                // the first string literal of the call is its icon
                let Some(open) = window.find('"') else { continue };
                let Some(len) = window[open + 1..].find('"') else { continue };
                let name = &window[open + 1..open + 1 + len];
                if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase() || c == '-') {
                    continue;
                }
                assert!(crate::ui::icons::embedded(name), "icon {name:?} ({marker}…) is not embedded");
                checked += 1;
            }
        }
        assert!(checked > 20, "{checked} icons found");
    }

    #[test]
    fn the_curtain_fades_out_at_both_sides_without_a_nan() {
        // the right side's sine is a hair below zero in f32
        for col in 0..=16 {
            let side = side_fade(col as f32 / 16.0);
            assert!(side.is_finite() && (0.0..=1.0).contains(&side), "{col}: {side}");
        }
        assert_eq!(side_fade(1.0), 0.0);
        assert!((side_fade(0.5) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_compass_reads_clockwise_from_north_with_north_up() {
        let c = egui::pos2(50.0, 50.0);
        assert!((bearing(c, egui::pos2(50.0, 10.0)) - 0.0).abs() < 0.01);
        assert!((bearing(c, egui::pos2(90.0, 50.0)) - 90.0).abs() < 0.01);
        assert!((bearing(c, egui::pos2(50.0, 90.0)) - 180.0).abs() < 0.01);
        assert!((bearing(c, egui::pos2(10.0, 50.0)) - 270.0).abs() < 0.01);
        // and back: the point at a bearing reads as that bearing
        for deg in [0.0, 45.0, 135.0, 270.0, 315.0] {
            assert!((bearing(c, at(c, 30.0, deg)) - deg).abs() < 0.01, "{deg}");
        }
    }

    #[test]
    fn the_columns_follow_the_width_and_every_card_shows_once() {
        assert_eq!(column_count(WINDOW_MIN_SIZE.x - 24.0, 6.0, COLUMN_MIN_W), 1);
        assert_eq!(column_count(WINDOW_SIZE.x - 24.0, 6.0, COLUMN_MIN_W), 2);
        assert_eq!(column_count(960.0, 6.0, COLUMN_MIN_W), 3);
        assert_eq!(column_count(4000.0, 6.0, COLUMN_MIN_W), 5);
        // a larger text: wider columns, fewer of them
        assert_eq!(column_count(960.0, 6.0, COLUMN_MIN_W * 1.5), 2);
        for n in 1..=5 {
            let cards: Vec<Card> = layout(n).iter().flat_map(|c| c.iter().copied()).collect();
            assert_eq!(layout(n).len(), n);
            assert_eq!(
                cards,
                [
                    Card::Precipitation,
                    Card::Tint,
                    Card::Ground,
                    Card::Fog,
                    Card::Wind,
                    Card::Debris,
                    Card::Thunder,
                    Card::NorthernLights
                ],
                "{n}"
            );
        }
    }

    /// The body at `width` and `height`: the width it took.
    fn laid_out(width: f32, height: f32) -> f32 {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut w = WeatherSettings {
            touched: true,
            precipitation: Precipitation::Snow,
            aurora: true,
            ..WeatherSettings::default()
        };
        // a dozen saved presets, their names as long as they can be
        for i in 0..12 {
            w.save_preset(&format!("{i}{}", "W".repeat(38)));
        }
        let mut taken = 0.0;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(2000.0, 1400.0))),
                ..Default::default()
            },
            |ui| {
                let rect = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), Vec2::new(width, height));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                child.set_min_size(rect.size());
                body(&mut child, &p, &mut w, &Default::default());
                taken = child.min_rect().width();
            },
        );
        output.textures_delta.clear();
        taken
    }

    /// A card drawn three frames (folded or not): whether its rows ran each
    /// frame and how tall it was.
    fn card_frames(folded: bool) -> (bool, f32) {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut ran = true;
        let mut height = 0.0;
        for _ in 0..3 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let id = egui::Id::unique(("weather_card", "mist", "Fog"));
                let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
                state.set_open(!folded);
                state.store(ui.ctx());
                let mut on = true;
                let mut this_frame = false;
                let head = Head {
                    on: &mut on,
                    tip: "",
                    locked: false,
                };
                let top = ui.cursor().min.y;
                card(ui, &p, "mist", "Fog", Some(head), |ui, _| {
                    this_frame = true;
                    ui.label("a row");
                    ui.label("another row");
                });
                ran &= this_frame;
                height = ui.cursor().min.y - top;
            });
            output.textures_delta.clear();
        }
        (ran, height)
    }

    #[test]
    fn a_folded_card_keeps_its_title_row_and_still_runs_its_rows() {
        let (ran_open, open) = card_frames(false);
        let (ran_folded, folded) = card_frames(true);
        // its rows run folded too (what they do with the switch holds)
        assert!(ran_open && ran_folded);
        assert!(folded < open - 20.0, "folded {folded}, open {open}");
    }

    #[test]
    fn the_body_fits_its_width_from_the_narrowest_to_five_columns() {
        for width in [WINDOW_MIN_SIZE.x - 24.0, 420.0, 520.0, 610.0, 676.0, 960.0, 1300.0, 1700.0] {
            for height in [WINDOW_MIN_SIZE.y - 60.0, 900.0] {
                let taken = laid_out(width, height);
                assert!(taken <= width + 0.5, "{width} x {height}: took {taken}");
            }
        }
    }

    #[test]
    fn narrowed_the_compass_shrinks() {
        assert_eq!(compass_side(400.0), COMPASS);
        assert_eq!(compass_side(200.0), COMPASS_MIN);
        let mid = compass_side(280.0);
        assert!(mid > COMPASS_MIN && mid < COMPASS, "{mid}");
    }

    #[test]
    fn a_direction_snaps_to_the_sliders_steps_and_stays_below_a_full_turn() {
        assert_eq!(snap_direction(0.0), 0.0);
        assert_eq!(snap_direction(272.4), 270.0);
        assert_eq!(snap_direction(273.0), 275.0);
        // just short of north is north, never 360
        assert_eq!(snap_direction(358.0), 0.0);
    }

    #[test]
    fn the_sky_is_named_by_what_falls_and_how_hard() {
        assert_eq!(amount_word(false, 0.0), amount_word(true, 0.0));
        assert_ne!(amount_word(false, 0.1), amount_word(false, 0.9));
        assert_ne!(amount_word(false, 0.6), amount_word(true, 0.6));
        let mut w = WeatherSettings {
            touched: true,
            amount: 0.9,
            thunder: true,
            ..WeatherSettings::default()
        };
        assert!(stormy(&w));
        // no thunder in light rain, in snow, or switched off
        w.amount = 0.2;
        assert!(!stormy(&w));
        w.amount = 0.9;
        w.precipitation = Precipitation::Snow;
        assert!(!stormy(&w));
        w.precipitation = Precipitation::Rain;
        w.thunder = false;
        assert!(!stormy(&w));
    }
}

/// The window resized by its edges, as on a screen at 127 %: it follows the
/// pointer both ways. Its body once came out a few points taller than the
/// window (the foot's height guessed short), and every frame of a resize
/// grew the window to it: dragging the bottom up made it taller, and a
/// corner widened into more columns could not be brought back.
#[cfg(test)]
mod resize_tests {
    use super::*;

    struct Fixture {
        ctx: egui::Context,
        weather: WeatherSettings,
        frame: u32,
    }

    impl Fixture {
        fn show(&mut self, events: Vec<egui::Event>) -> egui::Rect {
            self.frame += 1;
            let p = crate::theme::Theme::default().palette();
            let weather = &mut self.weather;
            let mut out = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(2400.0, 1300.0))),
                    time: Some(f64::from(self.frame) / 60.0),
                    events,
                    ..Default::default()
                },
                |ui| {
                    floater(egui::pos2(100.0, 80.0))
                        .silent()
                        .show(ui.ctx(), &p, &mut true, |ui| body(ui, &p, weather, &Default::default()));
                },
            );
            out.textures_delta.clear();
            self.ctx.memory(|m| m.area_rect(egui::Id::unique("aurora_weather"))).expect("shown")
        }

        fn button(&mut self, pos: egui::Pos2, pressed: bool) -> egui::Rect {
            self.show(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }])
        }

        /// Drags from `grip` through `steps` (offsets), checking each
        /// frame's size against `expected`.
        fn drag(&mut self, grip: egui::Pos2, steps: &[Vec2], expected: impl Fn(Vec2) -> Vec2) -> egui::Rect {
            self.show(vec![egui::Event::PointerMoved(grip)]);
            self.button(grip, true);
            for step in steps {
                let rect = self.show(vec![egui::Event::PointerMoved(grip + *step)]);
                let want = expected(*step);
                assert!(
                    (rect.width() - want.x).abs() < 1.0 && (rect.height() - want.y).abs() < 1.0,
                    "dragged by {step:?}: {} x {}, expected {want:?}",
                    rect.width(),
                    rect.height()
                );
            }
            self.button(grip + *steps.last().expect("a step"), false);
            self.show(vec![])
        }
    }

    #[test]
    fn the_window_follows_its_edges_both_ways() {
        for mode in ["rain", "snow"] {
            follows_its_edges(mode);
        }
    }

    /// In the demo's `mode` weather, the viewer's own fonts.
    fn follows_its_edges(mode: &str) {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(1.27);
        crate::theme::Theme::default().apply(&ctx, 1.0);
        crate::ui::fonts::apply(&ctx, &crate::settings::Settings::default().font);
        let mut weather = WeatherSettings::default();
        crate::demo::env::weather_scene(mode, &mut weather);
        let mut f = Fixture { ctx, weather, frame: 0 };
        let mut start = f.show(vec![]);
        for _ in 0..8 {
            start = f.show(vec![]);
        }
        let size = start.size();
        // the bottom dragged up: shorter at every frame
        let ys = [-50.0, -150.0, -300.0];
        let steps: Vec<Vec2> = ys.iter().map(|y| Vec2::new(0.0, *y)).collect();
        let shorter = f.drag(egui::pos2(start.center().x, start.bottom() - 1.0), &steps, |d| size + d);
        // the corner: wider into more columns, then back narrower than at first
        let size = shorter.size();
        let steps = [
            Vec2::new(300.0, 100.0),
            Vec2::new(700.0, 200.0),
            Vec2::new(100.0, 50.0),
            Vec2::new(-200.0, -100.0),
        ];
        let back = f.drag(shorter.max - Vec2::splat(4.0), &steps, |d| size + d);
        // at rest, it keeps its size and the foot stays at the bottom
        let mut rest = back;
        for _ in 0..60 {
            rest = f.show(vec![]);
        }
        assert_eq!(rest.size(), back.size());
        // five columns and back to one, by the right side
        let size = rest.size();
        let steps = [
            Vec2::new(900.0, 0.0),
            Vec2::new(1200.0, 0.0),
            Vec2::new(600.0, 0.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(-(size.x - WINDOW_MIN_SIZE.x), 0.0),
        ];
        let narrow = f.drag(egui::pos2(rest.right() - 1.0, rest.center().y), &steps, |d| size + d);
        // one column, the foot in two rows: it stays put at rest too
        let mut rest = narrow;
        for _ in 0..60 {
            rest = f.show(vec![]);
        }
        assert_eq!(rest.size(), narrow.size(), "{mode}");
        // from there the corner, wider and taller: the foot goes back to
        // one row on the way, and both sides keep following the pointer
        let size = rest.size();
        let steps = [
            Vec2::new(80.0, 40.0),
            Vec2::new(200.0, 120.0),
            Vec2::new(420.0, 200.0),
            Vec2::new(150.0, 60.0),
        ];
        f.drag(rest.max - Vec2::splat(4.0), &steps, |d| size + d);
    }

    /// Snow, rain and the night, the viewer's own fonts and a 127 %
    /// screen: the right side dragged a screen pixel at a time from the
    /// narrowest out to five columns and back, the window as wide as the
    /// pointer asks at every frame (a column a point too wide held it).
    #[test]
    fn every_width_follows_the_pointer_at_127_percent() {
        for mode in ["snow", "rain", "night"] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(1.27);
            crate::theme::Theme::default().apply(&ctx, 1.0);
            crate::ui::fonts::apply(&ctx, &crate::settings::Settings::default().font);
            let mut weather = WeatherSettings::default();
            crate::demo::env::weather_scene(mode, &mut weather);
            let mut f = Fixture { ctx, weather, frame: 0 };
            let mut start = f.show(vec![]);
            for _ in 0..8 {
                start = f.show(vec![]);
            }
            let size = start.size();
            let pixel = 1.0 / 1.27;
            let narrowest = WINDOW_MIN_SIZE.x - size.x;
            let widest = 1800.0 - size.x;
            let mut steps = Vec::new();
            let mut x = 0.0;
            while x > narrowest {
                steps.push(Vec2::new(x, 0.0));
                x -= pixel;
            }
            while x < widest {
                steps.push(Vec2::new(x, 0.0));
                x += pixel;
            }
            while x > narrowest {
                steps.push(Vec2::new(x, 0.0));
                x -= pixel;
            }
            f.drag(egui::pos2(start.right() - 1.0, start.center().y), &steps, |d| size + d);
        }
    }
}
