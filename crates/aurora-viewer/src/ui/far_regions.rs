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

pub const WINDOW: &str = "far_regions";

const ROW: f32 = 28.0;

#[derive(Default)]
pub struct FarRegionsUi {
    pub listing: Listing,
    filter: String,
    /// The region whose Forget was pressed once: a second press deletes it.
    confirm: Option<Cell>,
}

/// `names`: the world map's regions, by their place on the grid; `place`:
/// the grid's name, None when not logged in. Returns the regions forgotten.
pub fn show(
    ctx: &egui::Context,
    p: &Palette,
    open: &mut bool,
    state: &mut FarRegionsUi,
    names: &HashMap<(u32, u32), SimInfo>,
    place: Option<&str>,
) -> Vec<Cell> {
    let mut forgot = Vec::new();
    widgets::Floater::new(WINDOW, tr!("far-regions-title"), egui::pos2(480.0, 120.0), Vec2::new(520.0, 560.0))
        .help(tr!("far-regions-help"))
        .show(ctx, p, open, |ui| {
            let Some(grid) = place else {
                ui.label(RichText::new(tr!("far-regions-offline")).color(p.muted));
                return;
            };
            let listing = &state.listing;
            if listing.reading {
                ui.label(RichText::new(tr!("far-regions-reading")).color(p.muted));
                return;
            }
            if listing.regions.is_empty() {
                ui.label(RichText::new(tr!("far-regions-none", grid = grid)).color(p.muted));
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
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show_rows(ui, ROW, shown.len(), |ui, range| {
                    for &i in &shown[range] {
                        let region = &listing.regions[i];
                        ui.horizontal(|ui| {
                            ui.set_height(ROW);
                            let kept = if region.objects {
                                tr!("far-regions-land-objects")
                            } else {
                                tr!("far-regions-land")
                            };
                            let width = (ui.available_width() - 330.0).max(80.0);
                            ui.add_sized([width, ROW], egui::Label::new(name(region.cell)).truncate());
                            ui.add_sized([110.0, ROW], egui::Label::new(RichText::new(kept).color(p.muted)).truncate());
                            ui.add_sized(
                                [90.0, ROW],
                                egui::Label::new(super::notification_center::day_label(region.seen, now)).truncate(),
                            );
                            ui.add_sized(
                                [56.0, ROW],
                                egui::Label::new(RichText::new(super::monitor::fmt::bytes(region.bytes as f64)).color(p.muted)),
                            );
                            let sure = state.confirm == Some(region.cell);
                            let (label, kind) = if sure {
                                (tr!("far-regions-forget-sure"), widgets::ActionKind::Danger)
                            } else {
                                (tr!("far-regions-forget"), widgets::ActionKind::FlatDanger)
                            };
                            if widgets::action_button(ui, p, "trash-filled", label, kind, Vec2::new(0.0, 22.0)).clicked() {
                                if sure {
                                    forget = Some(region.cell);
                                } else {
                                    state.confirm = Some(region.cell);
                                }
                            }
                        });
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
