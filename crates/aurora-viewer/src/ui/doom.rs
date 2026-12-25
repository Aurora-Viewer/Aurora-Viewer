//! What DOOM (`crate::doom`) shows: the game's picture over the world while
//! it has the controls, the window of its game files, and the menu of its
//! toolbar button.

use super::widgets::{self, ActionKind, Floater};
use super::{layout, menu};
use crate::doom::Doom;
use crate::doom::files::{Download, Files, Refused, SavedGames};
use crate::theme::Palette;
use aurora_i18n::tr;
use egui::{Align2, Color32, Id, Rect, RichText, Vec2, pos2};
use std::time::Duration;

/// The window of the game files.
pub const WINDOW: &str = "doom";
/// The picture is 320 × 200, meant for a screen of 4 by 3.
const ASPECT: f32 = 4.0 / 3.0;
/// The rows of the picture, and those of the marine's health, weapons and
/// face at its bottom.
const PICTURE_ROWS: f32 = 200.0;
const BAR_ROWS: f32 = 32.0;
const BAR_WIDTH: f32 = 640.0;
/// How long the keys are shown when the game takes the controls.
const HINT: Duration = Duration::from_secs(8);

/// What its menu or its window asks (`app/doom.rs`).
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    /// Its menu opened for the first time: what there is to show.
    Look,
    /// The controls to the game, started first if it has to be.
    Play,
    /// Difficulty 0 to 4.
    NewGame(u8),
    Save(u8),
    Load(u8),
    End,
    /// The window of the game files.
    Files,
    /// Another game file.
    PlayFile(String),
    Download,
    StopDownload,
    ChooseFile,
    /// Played from above the table, or through the marine's eyes.
    View {
        above: bool,
    },
    /// The table ahead of the avatar, or where a click says.
    PutTable,
    PlaceTable,
    /// The longest side of the level (m).
    TableSize(f32),
    RemoveTable,
}

/// What the button's menu needs of the game, given by the app each frame.
#[derive(Clone, Debug, Default)]
pub struct MenuState {
    /// The game files were looked for.
    pub awake: bool,
    pub playing: bool,
    pub running: bool,
    pub has_file: bool,
    pub can_save: bool,
    /// The game is in a level, which a table can show.
    pub in_level: bool,
    /// Played from above.
    pub above: bool,
    /// The size of the table, when there is one.
    pub table: Option<f32>,
    pub saved: SavedGames,
}

impl MenuState {
    pub fn of(doom: &Doom) -> Self {
        if !doom.awake() {
            return Self::default();
        }
        Self {
            awake: true,
            playing: doom.playing(),
            running: doom.running(),
            has_file: doom.files.chosen().is_some(),
            can_save: doom.status().can_save(),
            in_level: doom.status().level,
            above: doom.table.above,
            table: doom.table.place.map(|p| p.size),
            saved: doom.saved.clone(),
        }
    }
}

/// The largest 4 by 3 picture in `room`.
fn picture_rect(room: Rect) -> Rect {
    let size = if room.width() > room.height() * ASPECT {
        Vec2::new(room.height() * ASPECT, room.height())
    } else {
        Vec2::new(room.width(), room.width() / ASPECT)
    };
    Rect::from_center_size(room.center(), size)
}

/// Where the last rows of the picture go when the game is played from above.
fn bar_rect(room: Rect) -> Rect {
    let width = room.width().min(BAR_WIDTH);
    let size = Vec2::new(width, width / ASPECT * BAR_ROWS / PICTURE_ROWS);
    Rect::from_min_size(pos2(room.center().x - size.x * 0.5, room.bottom() - size.y - 8.0), size)
}

/// The game's picture between the bars, under the windows, while it has the
/// controls; with its keys for the first seconds. Played from above, the
/// world is seen and only the bar of the marine's health is the game's.
pub fn picture(ctx: &egui::Context, p: &Palette, doom: &Doom, above: bool) {
    let Some(since) = doom.playing_for() else { return };
    let room = layout::work_area(ctx);
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, Id::unique("doom_picture")));
    if !above {
        // theme-guard: content — the black around the game's picture
        painter.rect_filled(room, 0.0, Color32::BLACK);
    }
    if let Some(texture) = &doom.picture {
        let (rect, top) = if above {
            (bar_rect(room), 1.0 - BAR_ROWS / PICTURE_ROWS)
        } else {
            (picture_rect(room), 0.0)
        };
        let part = Rect::from_min_max(pos2(0.0, top), pos2(1.0, 1.0));
        // theme-guard: content — the game's own colours
        painter.image(texture.id(), rect, part, Color32::WHITE);
    }
    if since > HINT {
        return;
    }
    ctx.request_repaint_after(HINT.saturating_sub(since));
    egui::Area::new(Id::unique("doom_hint"))
        .anchor(Align2::CENTER_TOP, Vec2::new(0.0, room.top() - ctx.content_rect().top() + 12.0))
        .order(egui::Order::Foreground)
        .interactable(false)
        .show(ctx, |ui| {
            widgets::overlay(ui, p, egui::Margin::symmetric(14, 8), |ui| {
                ui.label(RichText::new(tr!("doom-hint-leave")).size(13.0).strong().color(p.ink));
                ui.label(RichText::new(tr!("doom-hint-keys")).size(12.0).color(p.muted));
            });
        });
}

/// The rows of the toolbar button's right click.
pub fn button_menu(ui: &mut egui::Ui, p: &Palette, state: &MenuState) -> Option<Choice> {
    if !state.awake {
        ui.ctx().request_repaint();
        return Some(Choice::Look);
    }
    let mut choice = None;
    if state.has_file {
        let play = if state.running { tr!("doom-resume") } else { tr!("doom-play") };
        if menu::item(ui, p, "player-play-filled", play) {
            choice = Some(Choice::Play);
        }
        menu::submenu(ui, p, "skull", tr!("doom-new-game"), true, |ui| {
            let skills = [
                tr!("doom-skill-0"),
                tr!("doom-skill-1"),
                tr!("doom-skill-2"),
                tr!("doom-skill-3"),
                tr!("doom-skill-4"),
            ];
            for (skill, label) in (0u8..).zip(skills) {
                if menu::item(ui, p, "", label) {
                    choice = Some(Choice::NewGame(skill));
                }
            }
        });
        if menu::check_keys(ui, p, "eye-filled", tr!("doom-view-above"), state.above, true, "Tab") {
            choice = Some(Choice::View { above: !state.above });
        }
        menu::submenu(ui, p, "cube", tr!("doom-table"), state.in_level || state.table.is_some(), |ui| {
            if menu::item_if(ui, p, "map-pin-filled", tr!("doom-table-here"), state.in_level) {
                choice = Some(Choice::PutTable);
            }
            if menu::item_tip(
                ui,
                p,
                "arrows-move",
                tr!("doom-table-place"),
                state.in_level,
                tr!("doom-table-place-tip"),
            ) {
                choice = Some(Choice::PlaceTable);
            }
            menu::submenu(ui, p, "ruler-2", tr!("doom-table-size"), state.table.is_some(), |ui| {
                for size in crate::doom::table::SIZES {
                    let label = tr!("doom-table-metres", size = aurora_i18n::number_text(&format!("{size:.0}")));
                    if menu::check(ui, p, "", &label, state.table == Some(size), true) {
                        choice = Some(Choice::TableSize(size));
                    }
                }
            });
            if menu::item_if(ui, p, "trash-filled", tr!("doom-table-remove"), state.table.is_some()) {
                choice = Some(Choice::RemoveTable);
            }
        });
        menu::submenu(ui, p, "device-floppy-filled", tr!("doom-save"), state.can_save, |ui| {
            for (slot, name) in (0u8..).zip(&state.saved.slots) {
                if menu::item(ui, p, "", &slot_label(slot, name.as_deref())) {
                    choice = Some(Choice::Save(slot));
                }
            }
        });
        let any = state.saved != SavedGames::default();
        menu::submenu(ui, p, "folder-open-filled", tr!("doom-load"), any, |ui| {
            if let Some(level) = &state.saved.autosave
                && menu::item(ui, p, "history", &tr!("doom-autosave", level = level.as_str()))
            {
                choice = Some(Choice::Load(aurora_doom::AUTOSAVE));
            }
            for (slot, name) in (0u8..).zip(&state.saved.slots) {
                if menu::item_if(ui, p, "", &slot_label(slot, name.as_deref()), name.is_some()) {
                    choice = Some(Choice::Load(slot));
                }
            }
        });
        if state.running && menu::item(ui, p, "player-stop-filled", tr!("doom-end")) {
            choice = Some(Choice::End);
        }
    }
    if menu::item(ui, p, "files-filled", tr!("doom-files")) {
        choice = Some(Choice::Files);
    }
    choice
}

fn slot_label(slot: u8, name: Option<&str>) -> String {
    format!("{}. {}", slot + 1, name.unwrap_or(tr!("doom-slot-empty")))
}

/// The names people know the games by; another file keeps its own.
fn game_title(name: &str) -> &str {
    match name {
        "freedoom1" => "Freedoom: Phase 1",
        "freedoom2" => "Freedoom: Phase 2",
        "doom1" => "DOOM (shareware)",
        "doom" => "DOOM",
        "doom2" => "DOOM II",
        "tnt" => "Final DOOM: TNT",
        "plutonia" => "Final DOOM: Plutonia",
        other => other,
    }
}

fn megabytes(bytes: u64) -> String {
    aurora_i18n::number_text(&format!("{:.0}", bytes as f64 / (1024.0 * 1024.0)))
}

/// The window of the game files: which one to play, Freedoom's download, the
/// user's own.
pub fn window(ctx: &egui::Context, p: &Palette, doom: &mut Doom) -> Option<Choice> {
    let mut open = doom.window;
    if !open {
        return None;
    }
    let mut choice = None;
    let mut floater = Floater::new(WINDOW, "DOOM", pos2(360.0, 160.0), Vec2::new(440.0, 320.0));
    floater.min_size = Vec2::new(380.0, 240.0);
    floater.show(ctx, p, &mut open, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        if let Some(line) = &doom.failure {
            note(ui, &tr!("doom-failed", reason = line.as_str()), p.warn);
        }
        games(ui, p, &doom.files, &mut choice);
        add_games(ui, p, &doom.files, &mut choice);
    });
    doom.window = open;
    choice
}

fn games(ui: &mut egui::Ui, p: &Palette, files: &Files, choice: &mut Option<Choice>) {
    if files.games().is_empty() {
        note(ui, tr!("doom-files-none"), p.ink);
        return;
    }
    for name in files.games() {
        let kind = if files.chosen() == Some(name.as_str()) {
            ActionKind::Primary
        } else {
            ActionKind::Flat
        };
        let width = ui.available_width();
        if widgets::action_button(ui, p, "player-play-filled", game_title(name), kind, Vec2::new(width, 32.0)).clicked() {
            *choice = Some(Choice::PlayFile(name.clone()));
        }
    }
}

fn add_games(ui: &mut egui::Ui, p: &Palette, files: &Files, choice: &mut Option<Choice>) {
    let button = Vec2::new(0.0, 30.0);
    let freedoom = aurora_updater::freedoom::GAMES
        .iter()
        .all(|game| files.games().iter().any(|name| name == game));
    if !freedoom {
        widgets::divider(ui, p);
        note(
            ui,
            &tr!("doom-freedoom-about", size = megabytes(aurora_updater::freedoom::SIZE)),
            p.muted,
        );
        match files.download {
            Download::Running(progress) => {
                let fraction = progress.received as f32 / progress.total.max(1) as f32;
                let text = if progress.preparing {
                    tr!("doom-freedoom-preparing")
                } else {
                    tr!("doom-freedoom-downloading")
                };
                let width = ui.available_width().min(320.0);
                widgets::progress(ui, p, "doom_freedoom", fraction, width, text, None);
                if widgets::action_button(ui, p, "x", tr!("common-cancel"), ActionKind::Flat, button).clicked() {
                    *choice = Some(Choice::StopDownload);
                }
            }
            Download::Idle | Download::Failed => {
                if matches!(files.download, Download::Failed) {
                    note(ui, tr!("doom-freedoom-failed"), p.warn);
                }
                let kind = if files.games().is_empty() {
                    ActionKind::Primary
                } else {
                    ActionKind::Flat
                };
                if widgets::action_button(ui, p, "download-filled", tr!("doom-freedoom-download"), kind, button).clicked() {
                    *choice = Some(Choice::Download);
                }
            }
        }
    }
    widgets::divider(ui, p);
    note(ui, tr!("doom-own-about"), p.muted);
    if let Some(why) = files.refused {
        let text = match why {
            Refused::NotAGame => tr!("doom-own-not-a-game"),
            Refused::Unreadable => tr!("doom-own-unreadable"),
        };
        note(ui, text, p.warn);
    }
    ui.add_enabled_ui(!files.adding, |ui| {
        if widgets::action_button(ui, p, "folder-open-filled", tr!("doom-own-choose"), ActionKind::Flat, button).clicked() {
            *choice = Some(Choice::ChooseFile);
        }
    });
}

fn note(ui: &mut egui::Ui, text: &str, color: Color32) {
    ui.add(egui::Label::new(RichText::new(text).size(13.0).color(color)).wrap());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_keeps_the_shape_of_its_rows() {
        let room = Rect::from_min_size(pos2(0.0, 30.0), Vec2::new(1920.0, 1000.0));
        let bar = bar_rect(room);
        assert_eq!(bar.width(), BAR_WIDTH);
        // 320 by 32 texels, each a fifth taller than it is wide
        assert!((bar.width() / bar.height() - 320.0 / (32.0 * 1.2)).abs() < 1e-3);
        assert!(room.contains_rect(bar));
        assert_eq!(
            bar_rect(Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(400.0, 900.0))).width(),
            400.0
        );
    }

    #[test]
    fn the_picture_is_four_by_three_whatever_the_window() {
        for size in [Vec2::new(1920.0, 1000.0), Vec2::new(500.0, 900.0)] {
            let room = Rect::from_min_size(pos2(10.0, 40.0), size);
            let rect = picture_rect(room);
            assert!((rect.width() / rect.height() - ASPECT).abs() < 1e-3);
            assert!(room.expand(0.01).contains_rect(rect));
            assert!((rect.width() - room.width()).abs() < 0.01 || (rect.height() - room.height()).abs() < 0.01);
        }
    }
}
