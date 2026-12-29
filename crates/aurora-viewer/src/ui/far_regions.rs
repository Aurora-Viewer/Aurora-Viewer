//! Saved regions (Preferences › Graphics › Far terrain): the regions this PC
//! keeps for the far terrain on the grid we are on, when each was seen, how
//! much room it takes, and Forget, which deletes it so that it is saved
//! anew at the next visit (a region kept while it was still loading).
//! Aurora's own, like the far terrain: nothing to compare with in Firestorm.

use super::widgets;
use crate::far_terrain::Cell;
use crate::far_terrain::saved::Listing;
use crate::theme::Palette;
use crate::world::worldmap::SimInfo;
use aurora_i18n::tr;
use egui::{RichText, Vec2};
use std::collections::HashMap;

/// (not "far_regions": a first build let that window grow wider than the
/// screen, and the size it kept stays with its name)
pub const WINDOW: &str = "far_saved_regions";

const ROW: f32 = 28.0;
/// The widths of the columns right of the name.
const KEPT: f32 = 120.0;
const DAY: f32 = 90.0;
const SIZE: f32 = 60.0;

/// A cell of `width`, its text from the left, cut short when it is longer.
fn column(ui: &mut egui::Ui, width: f32, label: egui::Label) {
    ui.allocate_ui_with_layout(
        Vec2::new(width.max(0.0), ROW),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_width(width.max(0.0));
            ui.add(label.truncate());
        },
    );
}

#[derive(Default)]
pub struct FarRegionsUi {
    pub listing: Listing,
    filter: String,
    /// The region whose Forget was pressed once, and the grid listed then:
    /// a second press deletes it (not the region at the same place of
    /// another grid, listed since).
    confirm: Option<(String, Cell)>,
}

/// What the Saved regions window lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listed<'a> {
    /// Not logged in: nothing.
    Offline,
    /// The region we are on has not said which grid it is on (OpenSim,
    /// `far_terrain::grid_sure`): nothing, as the name would be the login
    /// grid's.
    Unsure,
    /// The regions saved for this grid.
    Grid(&'a str),
}

/// `names`: the world map's regions, by their place on the grid; `place`:
/// what is listed; `restricted`: RLVa hides the
/// location or the maps (`@showloc`, `@showworldmap`, `@showminimap`), and
/// the list, which names the places visited, the latest first, is not shown
/// (stricter than the far terrain itself, which only the maps hide).
/// Returns the regions forgotten.
pub fn show(
    ctx: &egui::Context,
    p: &Palette,
    open: &mut bool,
    state: &mut FarRegionsUi,
    names: &HashMap<(u32, u32), SimInfo>,
    place: Listed<'_>,
    restricted: bool,
) -> Vec<Cell> {
    let mut forgot = Vec::new();
    widgets::Floater::new(WINDOW, tr!("far-regions-title"), egui::pos2(480.0, 120.0), Vec2::new(520.0, 560.0))
        .help(tr!("far-regions-maps-help"))
        .show(ctx, p, open, |ui| {
            let grid = match place {
                Listed::Grid(grid) => grid,
                Listed::Offline => {
                    ui.label(RichText::new(tr!("far-regions-offline")).color(p.muted));
                    return;
                }
                Listed::Unsure => {
                    ui.label(RichText::new(tr!("far-regions-unsure")).color(p.muted));
                    return;
                }
            };
            if restricted {
                ui.label(RichText::new(tr!("rlva-blocked")).color(p.muted));
                return;
            }
            let listing = &state.listing;
            if listing.reading {
                ui.label(RichText::new(tr!("far-regions-reading")).color(p.muted));
                return;
            }
            if listing.regions.is_empty() {
                ui.label(RichText::new(tr!("far-regions-maps-none", grid = grid)).color(p.muted));
                return;
            }
            ui.label(tr!(
                "far-regions-summary",
                count = listing.regions.len() as i64,
                size = super::monitor::fmt::bytes(listing.bytes() as f64)
            ));
            ui.add_space(6.0);
            let width = ui.available_width();
            widgets::search_field(ui, p, &mut state.filter, tr!("far-regions-search"), width);
            ui.add_space(6.0);
            let name = |cell: Cell| {
                names
                    .get(&cell)
                    .map_or_else(|| format!("{}, {}", cell.0, cell.1), |s| s.name.clone())
            };
            let filter = state.filter.trim().to_lowercase();
            let shown: Vec<usize> = (0..listing.regions.len())
                .filter(|&i| filter.is_empty() || name(listing.regions[i].cell).to_lowercase().contains(&filter))
                .collect();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let mut forget = None;
            crate::ui::scroll_area::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show_rows(ui, ROW, shown.len(), |ui, range| {
                    for &i in &shown[range] {
                        let region = &listing.regions[i];
                        // (from the right: the columns and Forget, then the
                        // name in what is left, so that a row never asks for
                        // more than the window's width)
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW), egui::Sense::hover());
                        let mut row = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(rect)
                                .layout(egui::Layout::right_to_left(egui::Align::Center)),
                        );
                        let ui = &mut row;
                        let sure = state.confirm.as_ref().is_some_and(|(g, c)| g == grid && *c == region.cell);
                        let (label, kind) = if sure {
                            (tr!("far-regions-forget-sure"), widgets::ActionKind::Danger)
                        } else {
                            (tr!("far-regions-forget"), widgets::ActionKind::FlatDanger)
                        };
                        if widgets::action_button(ui, p, "trash-filled", label, kind, Vec2::new(0.0, 22.0)).clicked() {
                            if sure {
                                forget = Some(region.cell);
                            } else {
                                state.confirm = Some((grid.to_owned(), region.cell));
                            }
                        }
                        let kept = if region.objects {
                            tr!("far-regions-land-objects")
                        } else {
                            tr!("far-regions-land")
                        };
                        let size = RichText::new(super::monitor::fmt::bytes(region.bytes as f64)).color(p.muted);
                        column(ui, SIZE, egui::Label::new(size));
                        column(ui, DAY, egui::Label::new(super::notification_center::day_label(region.seen, now)));
                        column(ui, KEPT, egui::Label::new(RichText::new(kept).color(p.muted)));
                        let rest = ui.available_width();
                        column(ui, rest, egui::Label::new(name(region.cell)));
                    }
                });
            if let Some(cell) = forget {
                state.listing.forget(cell);
                state.confirm = None;
                forgot.push(cell);
            }
        });
    forgot
}
