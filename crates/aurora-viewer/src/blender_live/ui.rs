//! The LiveMesh floater (Build › LiveMesh), in the family of the Inspect and
//! Area Search windows: a summary card, a switch of three tabs, cards.
//! Aurora's own: Firestorm has no live link with Blender or Maya.
//!
//! - The summary card above every tab: which program is connected, the
//!   revision, what the preview shows, Stop or Enable preview; then the
//!   errors and the Undo of the last placement change.
//! - Objects (`ui/objects.rs`): one row per object the plug-in sends, that
//!   opens in place on its Quick look, where it is, its position, rotation
//!   and size, its figures and Import.
//! - Avatar (`ui/avatar.rs`): the weight check, the Fit lab and the shape
//!   transfer.
//! - Setup (`ui/setup.rs`): the plug-in in each Blender found, the Maya
//!   plug-in, the manual ZIP and the connection.

mod avatar;
mod objects;
mod setup;

use super::*;
use crate::theme::Palette;
use crate::ui::board;
use crate::ui::widgets::{self, Floater};
use aurora_i18n::UiUpper;
use egui::{RichText, Sense, Stroke, Vec2};

pub(super) use objects::ListView;
#[cfg(test)]
pub(super) use objects::{Show, row_ids, second_figure};

const SIZE: Vec2 = Vec2::new(420.0, 760.0);
const MIN_SIZE: Vec2 = Vec2::new(360.0, 380.0);

/// The window placed at `size` (no smaller than its minimum), once, for the
/// demo's captures of a narrow or short window (`AURORA_DEMO_BLENDER_LIVE_SIZE`).
pub(crate) fn demo_size(ctx: &egui::Context, size: Vec2) {
    let work = crate::ui::layout::work_area(ctx);
    // beside the Build window the static scenarios open at the left
    widgets::place_floater(
        ctx,
        "blender_live",
        work.min + Vec2::new(460.0, 12.0),
        size.max(MIN_SIZE).min(work.size()),
    );
}
/// The body's height from which the summary card shows its counts.
const ROOMY: f32 = 520.0;

impl Tab {
    pub(super) const ALL: [Tab; 3] = [Tab::Objects, Tab::Avatar, Tab::Setup];

    fn label(self) -> &'static str {
        match self {
            Tab::Objects => aurora_i18n::tr!("blender-live-objects"),
            Tab::Avatar => aurora_i18n::tr!("blender-live-tab-avatar"),
            Tab::Setup => aurora_i18n::tr!("livemesh-tab-setup"),
        }
    }
}

pub(super) fn show(live: &mut Live, ctx: &egui::Context, p: &Palette, can_upload: bool) -> bool {
    // a Derez, Detach, Drop or Attach from the world's menu while the window
    // is closed or minimized keeps its Undo, over the world
    if !live.open || widgets::floater_minimized(ctx, "blender_live") {
        world_undo_toast(live, ctx, p);
    }
    if !live.open {
        return false;
    }
    let mut open = live.open;
    let mut start = false;
    let mut floater = Floater::new(
        "blender_live",
        aurora_i18n::tr!("blender-live-title"),
        egui::pos2(70.0, 110.0),
        SIZE,
    )
    .steady_size();
    floater.min_size = MIN_SIZE;
    if live.received_at.is_some() {
        // the "2 s ago" times move on
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
    }
    floater.show(ctx, p, &mut open, |ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 8.0);
        // the body keeps the window's width: a long label or a row of fields
        // wraps instead of widening the window
        ui.set_max_width(ui.available_width());
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        let (mut body, footer) = widgets::above_footer(ui);
        {
            let ui = &mut body;
            // a short window keeps its room for the list: the counts go
            let roomy = ui.available_height() >= ROOMY;
            start = summary(live, ui, p, roomy);
            undo_toast(live, ui, p);
            tabs(live, ui, p);
            if live.tab == Tab::Objects {
                objects::search_row(live, ui, p);
            }
            let index = Tab::ALL.iter().position(|tab| *tab == live.tab).unwrap_or(0);
            // each tab keeps its own scroll position
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt(("blender_live_tab", index))
                .max_height(ui.available_height())
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    match live.tab {
                        Tab::Objects => objects::show(live, ui, p, can_upload),
                        Tab::Avatar => avatar::show(live, ui, p),
                        Tab::Setup => setup::show(live, ui, p),
                    }
                });
        }
        footer.show(ui, |ui| footer_line(ui, p));
    });
    live.open = open;
    start
}

/// Whether a plug-in is connected now.
fn connected(live: &Live) -> bool {
    live.server.as_ref().is_some_and(|server| server.shared.status.lock().connected)
}

/// The program the connected plug-in named, if it did.
fn program(live: &Live) -> Option<Program> {
    live.server.as_ref().and_then(|server| {
        let status = server.shared.status.lock();
        status.connected.then(|| status.program.clone()).flatten()
    })
}

/// The objects shown and the prims they make, as the summary and the tab
/// count them: removed and hidden ones left out.
fn shown_counts(live: &Live) -> (usize, usize) {
    let Some(snapshot) = live.snapshot.as_ref() else { return (0, 0) };
    let objects = snapshot
        .sources
        .iter()
        .filter(|s| s.link.is_none() && live.state(s.id) == SourceState::Visible)
        .count();
    let prims = snapshot
        .meshes
        .iter()
        .filter(|m| live.state(m.source) == SourceState::Visible && live.state(live.linked_root(m.source)) == SourceState::Visible)
        .count();
    (objects, prims)
}

/// The summary card: the link, what it shows (in a `roomy` window), and the
/// one button that stops or starts the preview; then the errors. True when
/// Enable preview was clicked.
fn summary(live: &mut Live, ui: &mut egui::Ui, p: &Palette, roomy: bool) -> bool {
    let mut start = false;
    let connected = connected(live);
    let program = program(live);
    // the Blender mark only for Blender: Maya, a plug-in that does not say,
    // and no connection at all get the plug
    let (icon, headline, color) = match (&program, connected) {
        (Some(program), true) if program.app == App::Blender => (
            "brand-blender",
            aurora_i18n::tr!("livemesh-connected-blender", version = program.version.as_str()),
            p.teal,
        ),
        (Some(program), true) => (
            "plug-connected",
            aurora_i18n::tr!("livemesh-connected-maya", version = program.version.as_str()),
            p.teal,
        ),
        (None, true) => ("plug-connected", aurora_i18n::tr!("livemesh-plugin-connected").to_owned(), p.teal),
        (_, false) if live.running() => ("plug-connected", aurora_i18n::tr!("livemesh-waiting-plugin").to_owned(), p.amber),
        (_, false) => ("plug-connected", aurora_i18n::tr!("blender-live-stopped").to_owned(), p.muted),
    };
    // the revision shown stays named after a disconnection, as the preview
    // stays
    let shown = live.snapshot.as_ref().map(|s| s.revision).zip(live.received_at);
    let subline = if let Some((revision, at)) = shown {
        let ago = ago(at).0;
        aurora_i18n::tr!("livemesh-summary-changed", revision = revision, ago = ago.as_str())
    } else if connected {
        aurora_i18n::tr!("livemesh-summary-nothing").to_owned()
    } else if live.running() {
        aurora_i18n::tr!("livemesh-summary-waiting").to_owned()
    } else {
        aurora_i18n::tr!("livemesh-summary-off").to_owned()
    };
    card(ui, p, None, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let (tile, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
            ui.painter().rect_filled(tile, ui.visuals().window_corner_radius, p.field);
            crate::ui::sheet::icon_at(ui, icon, tile.center(), 18.0, if connected { p.teal } else { p.muted });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if live.running() {
                    if action(
                        ui,
                        p,
                        "player-stop-filled",
                        aurora_i18n::tr!("common-stop"),
                        widgets::ActionKind::Flat,
                        true,
                    )
                    .on_hover_text(aurora_i18n::tr!("blender-live-stop"))
                    .clicked()
                    {
                        live.stop();
                    }
                } else if action(
                    ui,
                    p,
                    "player-play-filled",
                    aurora_i18n::tr!("blender-live-start"),
                    widgets::ActionKind::Primary,
                    true,
                )
                .clicked()
                {
                    start = true;
                }
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        widgets::status_dot(ui, color);
                        ui.add(
                            egui::Label::new(
                                RichText::new(&headline)
                                    .size(13.5)
                                    .family(crate::ui::fonts::semibold(ui.ctx()))
                                    .color(p.ink),
                            )
                            .truncate(),
                        );
                    });
                    ui.add(egui::Label::new(RichText::new(&subline).size(11.5).color(p.muted)).truncate());
                });
            });
        });
        // the counts of what the preview shows, kept after a disconnection
        // as the preview is
        if roomy && live.snapshot.is_some() {
            let (objects, prims) = shown_counts(live);
            figures(
                ui,
                p,
                &[
                    (objects.to_string(), aurora_i18n::tr!("livemesh-figure-objects")),
                    (prims.to_string(), aurora_i18n::tr!("livemesh-figure-prims")),
                    (live.triangles.to_string(), aurora_i18n::tr!("livemesh-figure-triangles")),
                ],
            );
        }
    });
    let error = live
        .error
        .clone()
        .or_else(|| live.server.as_ref().and_then(|s| s.shared.status.lock().error.clone()));
    if let Some(error) = error {
        ui.colored_label(p.danger, aurora_i18n::tr!("blender-live-error", error = error));
    }
    if !live.import.message.is_empty() {
        ui.colored_label(if live.import.error { p.danger } else { p.muted }, &live.import.message);
    }
    start
}

/// The switch of the three tabs: Objects with its count, Setup with a dot
/// while a Blender found has an older plug-in.
fn tabs(live: &mut Live, ui: &mut egui::Ui, p: &Palette) {
    let objects = live.snapshot.is_some().then(|| shown_counts(live).0);
    let update = live
        .installer
        .installations
        .iter()
        .any(|installation| installation.action() == installer::Action::Update);
    let tabs: Vec<_> = Tab::ALL
        .iter()
        .map(|tab| match tab {
            Tab::Objects => (tab.label(), objects, false),
            Tab::Avatar => (tab.label(), None, false),
            Tab::Setup => (tab.label(), None, update),
        })
        .collect();
    let mut index = Tab::ALL.iter().position(|tab| *tab == live.tab).unwrap_or(0);
    if widgets::count_tabs_marked(ui, p, "blender_live_tabs", &mut index, &tabs) {
        live.tab = Tab::ALL[index.min(Tab::ALL.len() - 1)];
    }
}

/// The footer: only you see the preview, the whole rule on hover.
fn footer_line(ui: &mut egui::Ui, p: &Palette) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        widgets::status_dot(ui, p.violet);
        ui.add(egui::Label::new(RichText::new(aurora_i18n::tr!("livemesh-footer")).size(11.5).color(p.muted)).truncate())
            .on_hover_text(aurora_i18n::tr!("blender-live-local-only"));
    });
}

/// A card of the window: the face of the Inspect window's tiles under what
/// it holds, with its title line (icon, title, note) when there is one.
pub(super) fn card<R>(ui: &mut egui::Ui, p: &Palette, head: Option<(&str, &str, &str)>, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let face = ui.painter().add(egui::Shape::Noop);
    let out = egui::Frame::new().inner_margin(10).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.0;
        if let Some((icon, title, note)) = head {
            card_head(ui, p, icon, title, note);
        }
        body(ui)
    });
    ui.painter()
        .set(face, board::surface_shape(ui, p, out.response.rect, board::Form::Usual));
    out.inner
}

/// A card's title line: its icon in the accent, its title, a quiet note at
/// the right end.
fn card_head(ui: &mut egui::Ui, p: &Palette, icon: &str, title: &str, note: &str) {
    let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::hover());
    crate::ui::sheet::icon_at(ui, icon, line.left_center() + Vec2::new(8.0, 0.0), 15.0, p.violet_light);
    let font = egui::FontId::new(13.0, crate::ui::fonts::semibold(ui.ctx()));
    let title_w = ui.painter().layout_no_wrap(title.to_owned(), font.clone(), p.ink).size().x;
    let left = line.left() + 24.0;
    widgets::paint_elided(ui, title, egui::pos2(left, line.center().y), line.right() - left, font, p.ink);
    let room = line.right() - left - title_w - 16.0;
    if !note.is_empty() && room > 40.0 {
        let note_font = egui::FontId::proportional(11.0);
        let note_w = ui
            .painter()
            .layout_no_wrap(note.to_owned(), note_font.clone(), p.muted)
            .size()
            .x
            .min(room);
        widgets::paint_elided(
            ui,
            note,
            egui::pos2(line.right() - note_w, line.center().y),
            note_w,
            note_font,
            p.muted,
        );
    }
}

/// A row of small figure tiles of equal width: a value over its word.
pub(super) fn figures(ui: &mut egui::Ui, p: &Palette, items: &[(String, &str)]) {
    let value_font = egui::FontId::new(13.0, crate::ui::fonts::semibold(ui.ctx()));
    let word_font = egui::FontId::proportional(10.5);
    let value_h = ui.fonts_mut(|f| f.row_height(&value_font));
    let word_h = ui.fonts_mut(|f| f.row_height(&word_font));
    let height = 8.0 + value_h + 1.0 + word_h + 8.0;
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let n = items.len().max(1) as f32;
    let gap = 4.0;
    let width = (row.width() - gap * (n - 1.0)) / n;
    for (i, (value, word)) in items.iter().enumerate() {
        let tile = egui::Rect::from_min_size(row.left_top() + Vec2::new(i as f32 * (width + gap), 0.0), Vec2::new(width, height));
        ui.painter()
            .rect_filled(tile, ui.visuals().window_corner_radius, p.field.gamma_multiply(0.7));
        let left = tile.left() + 8.0;
        let top = tile.top() + 8.0;
        widgets::paint_elided(
            ui,
            value,
            egui::pos2(left, top + value_h / 2.0),
            width - 16.0,
            value_font.clone(),
            p.ink,
        );
        widgets::paint_elided(
            ui,
            word,
            egui::pos2(left, top + value_h + 1.0 + word_h / 2.0),
            width - 16.0,
            word_font.clone(),
            p.muted,
        );
    }
}

/// The button of an `action_row`: its icon, label, kind and whether it is
/// enabled.
pub(super) type RowButton<'a> = (&'a str, &'a str, widgets::ActionKind, bool);

/// A well under the window's surface for a block of buttons
/// (`widgets::recess`), so their faces stand out. In high contrast the well
/// and the panels are both black: it takes the light edge of the other islands
/// there (`widgets::border_stroke`).
pub(super) fn well(ui: &egui::Ui, p: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(widgets::recess(p, p.panel))
        .stroke(widgets::border_stroke(p, egui::Stroke::NONE))
        .corner_radius(ui.visuals().window_corner_radius)
}

/// A row of an action inside a card: its icon on an accent tile, a title and
/// a line under it, the button at its right end. True when the button is
/// clicked.
pub(super) fn action_row(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: &str,
    title: &str,
    detail: &str,
    button: Option<RowButton<'_>>,
    tip: Option<&str>,
) -> bool {
    /// The narrowest the title and its detail may get beside the button: a
    /// narrower row puts the button under them instead of squeezing the text
    /// into a column of a few letters.
    const MIN_TEXT: f32 = 150.0;
    const TILE: f32 = 30.0;
    const GAP: f32 = 10.0;
    let mut clicked = false;
    let text = |ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.add(
            egui::Label::new(
                RichText::new(title)
                    .size(12.5)
                    .family(crate::ui::fonts::semibold(ui.ctx()))
                    .color(p.ink),
            )
            .wrap(),
        );
        if !detail.is_empty() {
            ui.add(egui::Label::new(RichText::new(detail).size(11.0).color(p.muted)).wrap());
        }
    };
    let mut press = |ui: &mut egui::Ui| {
        if let Some((icon, label, kind, enabled)) = button {
            let response = action(ui, p, icon, label, kind, enabled);
            let response = match tip {
                Some(tip) => response.on_hover_text(tip).on_disabled_hover_text(tip),
                None => response,
            };
            clicked = response.clicked();
        }
    };
    well(ui, p).inner_margin(8).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let button_width = button.map_or(0.0, |(icon, label, ..)| widgets::action_button_fit(ui, icon, label) + GAP);
        let room = ui.available_width() - TILE - GAP;
        let stacked = button.is_some() && room - button_width < MIN_TEXT;
        // a button wider than the room under the text goes under the tile
        // too, at the row's whole width (a long label at a large text size)
        let below = stacked && button_width - GAP > room;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            let (tile, _) = ui.allocate_exact_size(Vec2::splat(TILE), Sense::hover());
            ui.painter()
                .rect_filled(tile, ui.visuals().window_corner_radius, p.violet.gamma_multiply(0.16));
            crate::ui::sheet::icon_at(ui, icon, tile.center(), 15.0, p.violet_light);
            if stacked {
                ui.vertical(|ui| {
                    text(ui);
                    if !below {
                        ui.add_space(6.0);
                        press(ui);
                    }
                });
            } else {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    press(ui);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), text);
                });
            }
        });
        if below {
            ui.add_space(6.0);
            press(ui);
        }
    });
    clicked
}

/// A button with its icon, as wide as its label.
pub(super) fn action(ui: &mut egui::Ui, p: &Palette, icon: &str, label: &str, kind: widgets::ActionKind, enabled: bool) -> egui::Response {
    // as wide as its label, never wider than the room it has: a label longer
    // than the window (a large text size) is shortened by the button, with
    // its tooltip, instead of the window cutting the button
    let width = widgets::action_button_fit(ui, icon, label).min(ui.available_width());
    let size = Vec2::new(width, ui.spacing().interact_size.y.max(26.0));
    widgets::action_button_if(ui, p, icon, label, kind, size, enabled)
}

/// The toast of the last placement change (Derez, Detach, Drop, Attach),
/// with its Undo, for `objects::Undo::SHOWN`. Placement is local to this
/// viewer, so the change is made at once and the toast offers it back
/// instead of asking first.
fn undo_toast(live: &mut Live, ui: &mut egui::Ui, p: &Palette) {
    let Some(text) = undo_text(live, ui.ctx()) else { return };
    egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(1.0, p.violet.gamma_multiply(0.45)))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin {
            left: 10,
            right: 4,
            top: 4,
            bottom: 4,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            undo_row(live, ui, p, &text);
        });
}

/// The same toast over the world, above the toolbar, when the window is
/// closed or minimized: the change came from the world's menu, so its Undo
/// stays within reach. It names the window, which is not in sight.
fn world_undo_toast(live: &mut Live, ctx: &egui::Context, p: &Palette) {
    let Some(text) = undo_text(live, ctx) else { return };
    egui::Area::new(egui::Id::unique("blender_live_world_undo"))
        .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -WORLD_TOAST_ABOVE))
        .show(ctx, |ui| {
            ui.set_max_width(WORLD_TOAST_WIDTH);
            widgets::overlay(
                ui,
                p,
                egui::Margin {
                    left: 12,
                    right: 6,
                    top: 6,
                    bottom: 6,
                },
                |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(aurora_i18n::tr!("blender-live-title").ui_upper())
                                .size(10.5)
                                .color(p.muted),
                        )
                        .selectable(false),
                    );
                    undo_row(live, ui, p, &text);
                },
            );
        });
}

/// How far above the window's bottom the world's toast sits: clear of the
/// toolbar and the chat bar.
const WORLD_TOAST_ABOVE: f32 = 84.0;
const WORLD_TOAST_WIDTH: f32 = 420.0;

/// What the toast says, while it is shown.
fn undo_text(live: &Live, ctx: &egui::Context) -> Option<String> {
    use super::objects::Action;
    let undo = live.undo.as_ref()?;
    let now = std::time::Instant::now();
    if undo.expired(now) {
        return None;
    }
    ctx.request_repaint_after(objects_undo_left(undo, now));
    let name = live
        .snapshot
        .as_ref()
        .and_then(|s| s.sources.iter().find(|s| s.id == undo.source))
        .map_or_else(String::new, |s| s.name.clone());
    Some(match undo.action {
        Action::Derez => aurora_i18n::tr!("blender-live-undo-derez", name = name.as_str()),
        Action::Detach => aurora_i18n::tr!("blender-live-undo-detach", name = name.as_str()),
        Action::Drop => aurora_i18n::tr!("blender-live-undo-drop", name = name.as_str()),
        Action::Attach(point) => {
            let point = live
                .attach_choices
                .iter()
                .find(|choice| choice.0 == point)
                .map_or("", |choice| choice.2.as_str());
            aurora_i18n::tr!("blender-live-undo-attach", name = name.as_str(), point = point)
        }
        _ => return None,
    })
}

/// The toast's text and its Undo button.
fn undo_row(live: &mut Live, ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::flat_button(ui, p, aurora_i18n::tr!("blender-live-undo")).clicked() {
                live.undo_requested = true;
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(text).size(12.5).color(p.ink)).wrap());
            });
        });
    });
}

fn objects_undo_left(undo: &super::objects::Undo, now: std::time::Instant) -> std::time::Duration {
    super::objects::Undo::SHOWN.saturating_sub(now.saturating_duration_since(undo.at))
}

/// A short muted paragraph.
pub(super) fn note(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(11.5).color(p.muted)).wrap());
}

/// How long ago `at` was, as the rows and the summary write it, and whether
/// it is fresh (under five seconds: the time shows in teal).
fn ago(at: std::time::Instant) -> (String, bool) {
    let seconds = at.elapsed().as_secs();
    let text = if seconds < 60 {
        aurora_i18n::tr!("blender-live-ago-seconds", count = seconds)
    } else if seconds < 3600 {
        aurora_i18n::tr!("blender-live-ago-minutes", count = seconds / 60)
    } else {
        aurora_i18n::tr!("blender-live-ago-hours", count = seconds / 3600)
    };
    (text, seconds < 5)
}

/// A warning: the amber triangle and what it means, then the plug-in's own
/// reason, muted, wrapped to the room.
fn warning_line(ui: &mut egui::Ui, p: &Palette, lead: &str, reason: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
        crate::ui::sheet::icon_at(ui, "alert-triangle-filled", rect.center() + Vec2::new(0.0, 1.0), 12.0, p.amber);
        let font = egui::FontId::proportional(11.0);
        let mut job = egui::text::LayoutJob::default();
        job.append(lead, 0.0, egui::TextFormat::simple(font.clone(), p.amber));
        if !reason.is_empty() {
            job.append(" · ", 0.0, egui::TextFormat::simple(font.clone(), p.muted));
            job.append(reason, 0.0, egui::TextFormat::simple(font, p.muted));
        }
        ui.add(egui::Label::new(job).wrap());
    });
}
