// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llmeshrepository.cpp
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llfloatermodelpreview.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The Land impact card: the three weights of the price answer side by
//! side, the one that sets the land impact lit, where it comes from, and a
//! one-press fix with its estimated gain (human design, round 7,
//! 2026-11-29; made compact as version H, 2026-12-05).
//!
//! The weights are the ones LLFloaterModelPreview shows after its fee
//! request (indra/newview/llfloatermodelpreview.cpp, originally LGPL 2.1);
//! the level shares follow LLMeshCostData (indra/newview/llmeshrepository.cpp,
//! originally LGPL 2.1), see `imports::land_impact`. A fix only changes a
//! setting the Levels and Collision cards already have.

use super::*;
use crate::imports::land_impact::{self, Sets, Weights};
use crate::ui::widgets::ActionKind;

/// A fix pressed in this card, kept so that it can be undone while the
/// figures are from before it. Fixes pressed one after the other stack:
/// Undo takes back the last one (human request, round 14 grid test).
#[derive(Clone, Copy, PartialEq)]
enum Applied {
    /// A level made lighter: its source, triangle limit and criterion
    /// before, and the triangles it kept then.
    Level {
        level: usize,
        source: mesh::LodSource,
        triangles: usize,
        error_mode: bool,
        kept: Option<usize>,
        /// What the fix left: source, triangle limit, criterion.
        left: (mesh::LodSource, usize, bool),
        /// The levels under it the fix pulled down with it (kept in order,
        /// `mesh::set_lod_target`): their limits before and after.
        pulled: [Option<(usize, usize)>; 4],
    },
    /// The collision shape before it became the Lowest level.
    Physics { source: i32, decompose: bool },
}

/// A fix the figures call for.
#[derive(Clone, Copy, PartialEq)]
enum Fix {
    /// Generate this level with a quarter of its triangles.
    Level { level: usize, triangles: usize, gain: f64 },
    /// Bump with the Lowest level.
    Physics,
}

/// The share of its triangles a lighter level keeps.
const LIGHTER: f64 = 0.25;

/// A tile's height: the number beside the tiles shares it.
const TILE: f32 = 54.0;

/// The card, compact (version H, human pick 2026-12-05): the number beside
/// a tile per weight, the heaviest lit; one sentence for where it comes
/// from; the Download tile opens one bar of the four levels; a fix on one
/// line. The foot is the (i) by the title. True when a fix changed a level
/// (the preview rebuilds).
pub(super) fn show(ui: &mut egui::Ui, p: &Palette, id: Uuid, draft: &mut mesh::Draft, triangles: usize, shaping: bool) -> bool {
    let memory = egui::Id::unique(("import_land_impact_fix", id));
    let mut applied: Vec<Applied> = ui.ctx().data(|data| data.get_temp(memory)).unwrap_or_default();
    let fresh = draft.quote.as_ref().map(|quote| &quote.data);
    // the fix stays undoable beside the figures it brought; Calculate price
    // pressed by hand since answers for more than the fix: nothing left to
    // undo then (its own signal: an Undo on the checks card clears the
    // baseline too, and leaves this card's fixes on)
    // and a change by hand to what a fix set is not undone over: the
    // history ends there (another level, an option, a failed price keep it)
    if !applied.is_empty() && (fresh.is_some() && draft.priced_by_hand || !still_left(draft, &applied)) {
        applied.clear();
        ui.ctx().data_mut(|data| data.remove::<Vec<Applied>>(memory));
    }
    let stale = fresh.is_none();
    // a one-press fix asks for the new figures itself (round 14, board 4)
    let asking = stale && (draft.auto_quote || draft.pending.is_some());
    let data = fresh.or(draft.previous_quote.as_ref()).cloned();
    let weights = data.as_ref().and_then(Weights::from_quote);
    let mut changed = false;
    // worn, a rigged mesh counts for nothing on the parcel (round 14 board 5)
    let worn = draft.inspector.avatar.valid() && draft.options.skin;
    card_hint_note(
        ui,
        p,
        aurora_i18n::tr!("import-li-card"),
        if worn { aurora_i18n::tr!("import-li-worn-note") } else { "" },
        aurora_i18n::tr!("import-li-figures"),
        |ui| {
            let (Some(data), Some(weights)) = (data.as_ref(), weights) else {
                ui.horizontal(|ui| {
                    number_block(ui, p, "?", true, None);
                    ui.add(egui::Label::new(RichText::new(aurora_i18n::tr!("import-li-not-yet")).small().color(p.muted)).wrap());
                });
                // a reply without the weights (no new fix is offered on it):
                // the fix still on keeps its Undo
                if let Some(done) = applied.last().copied() {
                    ui.add_space(4.0);
                    let words = applied_words(done);
                    if fix_line(ui, p, &words, &words, None, None, true).1 {
                        changed |= undo_last(draft, &mut applied);
                    }
                    remember(ui, memory, &applied);
                }
                return;
            };
            let radius = land_impact::radius(draft);
            let bytes = land_impact::quote_bytes(data);
            let shares = bytes.map(|bytes| land_impact::level_shares(bytes, radius));
            let sets = weights.sets();
            // the server counts 0.5 for each object the model goes up as
            let pieces = draft.scene.instances.len();
            let reason = match sets {
                Sets::Download => shares.map_or_else(
                    || aurora_i18n::tr!("import-li-reason-download").to_owned(),
                    |shares| {
                        let hot = heaviest(&shares);
                        let level = shares[hot];
                        if hot == 3 {
                            aurora_i18n::tr!("import-li-reason-near", level = lod_label(hot), to = metres(level.to))
                        } else {
                            aurora_i18n::tr!(
                                "import-li-reason-level",
                                level = lod_label(hot),
                                from = metres(level.from),
                                to = metres(level.to)
                            )
                        }
                    },
                ),
                Sets::Physics => aurora_i18n::tr!("import-li-reason-physics").to_owned(),
                Sets::Server if pieces > 1 => aurora_i18n::tr!("import-li-reason-pieces", count = pieces),
                Sets::Server => aurora_i18n::tr!("import-li-reason-server").to_owned(),
            };
            let exact = aurora_i18n::tr!("import-li-exactly", value = aurora_i18n::number(weights.land_impact, 2));
            let open_key = egui::Id::unique(("import_li_download_open", id));
            let mut open = ui.data(|data| data.get_temp::<bool>(open_key)).unwrap_or(false) && shares.is_some();
            ui.horizontal(|ui| {
                number_block(ui, p, &weights.rounded().to_string(), stale, Some(&exact));
                if tiles(ui, p, id, &weights, stale, shares.is_some(), open) {
                    open = !open;
                }
            });
            ui.data_mut(|data| data.insert_temp(open_key, open));
            if let Some(shares) = shares.as_ref().filter(|_| open) {
                ui.add_space(2.0);
                levels(ui, p, shares);
            }
            if asking {
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
                    // while the shape is made, "Checked for you" spins with
                    // its progress: here only what comes next
                    let words = if shaping {
                        super::super::studio::paint_icon(ui, "hourglass-filled", rect, p.muted);
                        aurora_i18n::tr!("import-li-asking-after-shape")
                    } else {
                        egui::Spinner::new().size(12.0).color(p.violet_light).paint_at(ui, rect);
                        aurora_i18n::tr!("import-li-asking")
                    };
                    ui.add(egui::Label::new(RichText::new(words).small().color(p.muted)).wrap());
                    if super::super::type_cards::tip_text_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                        // stops the request where it is: the figures stay
                        // from before, Calculate price asks again
                        if draft.pending.is_some() {
                            draft.invalidate();
                        }
                        draft.auto_quote = false;
                    }
                });
            } else if let Some(error) = draft.quote_error.as_deref().filter(|_| stale) {
                // the new figures could not be worked out: say why, beside
                // the fix's Undo, rather than ask for Calculate price again
                // (round 14 grid test: a second lighter Lowest left Exact fit
                // without a shape)
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
                    super::super::studio::paint_icon(ui, "alert-triangle-filled", rect, p.danger);
                    let words = if applied.is_empty() {
                        aurora_i18n::tr!("import-li-failed", error = error)
                    } else {
                        aurora_i18n::tr!("import-li-failed-fix", error = error)
                    };
                    ui.add(egui::Label::new(RichText::new(words).small().color(p.danger)).wrap());
                });
            } else if stale {
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
                    super::super::studio::paint_icon(ui, "refresh", rect, p.amber);
                    ui.add(egui::Label::new(RichText::new(aurora_i18n::tr!("import-li-stale")).small().color(p.amber)).wrap());
                });
            }
            // what the fix saved, once Second Life answered
            let saved = draft
                .fix_baseline
                .filter(|_| !stale)
                .map(|before| saved_words(before - weights.land_impact));
            ui.add_space(2.0);
            // a quiet line under the figures (human request, 2026-12-06)
            ui.add(egui::Label::new(RichText::new(reason).size(11.0).color(p.muted_dim)).wrap());
            let minimum = mesh::minimum_lod_triangles(&draft.scene);
            let fix = if stale {
                None
            } else {
                proposed(draft, &weights, bytes, radius, shares, triangles, minimum)
            };
            // a level the last press could not make lighter (its seams and
            // borders hold it) is not offered again: the press would change
            // nothing (round 14 grid test)
            let fix = fix.filter(|fix| match (fix, applied.last()) {
                (
                    Fix::Level { level, .. },
                    Some(Applied::Level {
                        level: was,
                        kept: Some(kept),
                        ..
                    }),
                ) if level == was => level_triangles(draft, *level, triangles).is_none_or(|now| (now as f64) < *kept as f64 * 0.9),
                _ => true,
            });
            // the same fix again, while the figures still call for it,
            // sits right of Undo; another fix keeps its own line
            let last = applied.last().copied();
            let again = fix.filter(|fix| last.is_some_and(|done| same_fix(*fix, done)));
            let mut pressed = None;
            if let Some(done) = last {
                ui.add_space(4.0);
                // the fix's name while the figures come and once they are
                // there; the old sentence only when nothing will ask (no
                // connection, or a change by hand since)
                let head = if asking || !stale || draft.quote_error.is_some() {
                    applied_words(done)
                } else {
                    aurora_i18n::tr!("import-li-fix-done").to_owned()
                };
                let more = again.map(|fix| (fix_words(fix).2, gain_words(fix)));
                let (more_pressed, undo_pressed) = fix_line(
                    ui,
                    p,
                    &head,
                    &applied_words(done),
                    saved.as_deref(),
                    more.as_ref().map(|(label, gain)| (label.as_str(), gain.as_deref())),
                    true,
                );
                if undo_pressed {
                    changed |= undo_last(draft, &mut applied);
                } else if more_pressed {
                    pressed = again;
                }
                if let Some(fix) = again {
                    collision_note(ui, p, draft, fix);
                }
            } else if let Some(saved) = saved.as_deref() {
                // a tip's fix: its Undo is in the checks card, the saving here
                ui.add_space(2.0);
                ui.add(egui::Label::new(RichText::new(saved).small().strong().color(p.success)).wrap());
            }
            if again.is_none()
                && let Some(fix) = fix
            {
                ui.add_space(4.0);
                let (head, detail, action) = fix_words(fix);
                let gain = gain_words(fix);
                if fix_line(ui, p, &head, &detail, gain.as_deref(), Some((&action, None)), false).0 {
                    pressed = Some(fix);
                }
                collision_note(ui, p, draft, fix);
            }
            if let Some(fix) = pressed {
                draft.one_press_fix();
                let done = apply(draft, fix, triangles);
                changed |= matches!(done, Applied::Level { .. });
                applied.push(done);
            }
            remember(ui, memory, &applied);
        },
    );
    changed
}

/// The fixes still on, kept for the next frame.
fn remember(ui: &egui::Ui, memory: egui::Id, applied: &[Applied]) {
    ui.ctx().data_mut(|data| {
        if applied.is_empty() {
            data.remove::<Vec<Applied>>(memory);
        } else {
            data.insert_temp(memory, applied.to_vec());
        }
    });
}

/// Undo of the last fix still on. True when a level changed.
fn undo_last(draft: &mut mesh::Draft, applied: &mut Vec<Applied>) -> bool {
    let Some(done) = applied.pop() else { return false };
    let changed = undo(draft, done);
    // the limits Undo put back may be capped under the levels as they are
    // now: the fixes still on are checked against those
    rebase_limits(draft, applied);
    if applied.is_empty() {
        draft.one_press_undo();
    } else {
        // the fixes still on keep the figures from before the first one
        draft.auto_quote = true;
    }
    changed
}

/// After an Undo: each triangle limit the fixes still on last wrote takes
/// the value the level has now. Undo may have put a limit back lower than
/// a fix left it (under a level above set lower by hand since), and that
/// is not a change by hand that ends the history. The values before each
/// fix stay, and the source and criterion are still checked as they were.
fn rebase_limits(draft: &mut mesh::Draft, applied: &mut [Applied]) {
    let mut seen = [false; 4];
    for done in applied.iter_mut().rev() {
        if let Applied::Level { level, left, pulled, .. } = done {
            let level = (*level).min(3);
            if !std::mem::replace(&mut seen[level], true) {
                left.1 = draft.lods[level].triangles;
            }
            for (lower, pulled) in pulled.iter_mut().enumerate() {
                if let Some((_, after)) = pulled
                    && !std::mem::replace(&mut seen[lower], true)
                {
                    *after = draft.lods[lower].triangles;
                }
            }
        }
    }
}

/// The land impact as the parcel counts it, large and alone (human
/// request, 2026-12-06): the exact figure on hover, dimmed while the
/// figures are from before a change.
fn number_block(ui: &mut egui::Ui, p: &Palette, number: &str, dim: bool, exact: Option<&str>) {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(62.0, TILE), egui::Sense::hover());
    let galley = ui.painter().layout_no_wrap(
        number.to_owned(),
        egui::FontId::new(40.0, crate::ui::fonts::semibold(ui.ctx())),
        if dim { p.muted_dim } else { p.ink },
    );
    // centred in its place (human request, 2026-12-06)
    let at = rect.center() - galley.size() / 2.0;
    ui.painter().galley(at, galley, p.ink);
    if let Some(exact) = exact {
        if dim {
            response.on_hover_text(format!("{exact}\n{}", aurora_i18n::tr!("import-li-stale")));
        } else {
            response.on_hover_text(exact);
        }
    }
}

/// The three weights as tiles: name over value and a thin bar, the one that
/// sets the land impact lit violet. The Download tile opens the levels'
/// bar when the answer has them. True when it was pressed.
fn tiles(ui: &mut egui::Ui, p: &Palette, id: Uuid, weights: &Weights, stale: bool, folds: bool, open: bool) -> bool {
    let tiles = [
        (
            Sets::Download,
            "download-filled",
            aurora_i18n::tr!("import-li-download"),
            aurora_i18n::tr!("import-li-download-help"),
            weights.download,
        ),
        (
            Sets::Physics,
            "bounce-right-filled",
            aurora_i18n::tr!("import-li-physics"),
            aurora_i18n::tr!("import-li-physics-help"),
            weights.physics,
        ),
        (
            Sets::Server,
            "cloud-filled",
            aurora_i18n::tr!("import-li-server"),
            aurora_i18n::tr!("import-li-server-help"),
            weights.server,
        ),
    ];
    let gap = 6.0;
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), TILE), egui::Sense::hover());
    let width = (row.width() - gap * 2.0) / 3.0;
    let most = weights.download.max(weights.physics).max(weights.server).max(0.5) * 1.15;
    let sets = weights.sets();
    let radius = ui.visuals().window_corner_radius;
    let small = ui.visuals().widgets.inactive.corner_radius;
    let strength = if stale { 0.5 } else { 1.0 };
    let mut pressed = false;
    for (index, (kind, icon, name, help, value)) in tiles.into_iter().enumerate() {
        let rect = egui::Rect::from_min_size(row.min + Vec2::new(index as f32 * (width + gap), 0.0), Vec2::new(width, TILE));
        let lit = kind == sets;
        let opens = folds && kind == Sets::Download;
        let sense = if opens { egui::Sense::click() } else { egui::Sense::hover() };
        let response = ui
            .interact(rect, egui::Id::unique(("import_li_tile", id, index)), sense)
            .on_hover_text(help);
        pressed |= opens && response.clicked();
        let painter = ui.painter();
        // quiet beside the number (human request, 2026-12-06): a light
        // tint for the one that sets it, no outline
        if lit {
            painter.rect_filled(rect, radius, p.violet.gamma_multiply(0.10 * strength));
        } else {
            painter.rect_filled(rect, radius, p.bar.gamma_multiply(0.6));
            if opens && open {
                painter.rect_stroke(
                    rect,
                    radius,
                    crate::ui::widgets::border_stroke(p, egui::Stroke::new(1.0, p.raised)),
                    egui::StrokeKind::Inside,
                );
            }
        }
        if opens && response.hovered() {
            painter.rect_filled(rect, radius, p.raised.gamma_multiply(0.25));
        }
        // the name's line
        let top = rect.top() + 15.0;
        let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + 10.0 + 6.0, top), Vec2::splat(12.0));
        super::super::studio::paint_icon(ui, icon, icon_rect, if lit { p.violet_light } else { p.muted_dim });
        let chevron = if opens { 18.0 } else { 0.0 };
        let name_left = icon_rect.right() + 5.0;
        widgets::paint_elided(
            ui,
            name,
            egui::pos2(name_left, top),
            (rect.right() - 10.0 - chevron - name_left).max(0.0),
            egui::FontId::proportional(11.5),
            p.muted_dim,
        );
        if opens {
            let at = egui::Rect::from_center_size(egui::pos2(rect.right() - 10.0 - 6.5, top), Vec2::splat(13.0));
            super::super::studio::paint_icon(
                ui,
                if open { "chevron-up" } else { "chevron-down" },
                at,
                if open || response.hovered() { p.violet_pale } else { p.muted_dim },
            );
        }
        // the value and its bar
        let bottom = rect.bottom() - 16.0;
        let painter = ui.painter();
        let figure = painter.layout_no_wrap(
            aurora_i18n::number(value, 2),
            egui::FontId::proportional(13.5),
            if lit { p.ink.gamma_multiply(0.9) } else { p.muted },
        );
        let value_width = figure.size().x;
        painter.galley(egui::pos2(rect.left() + 10.0, bottom - figure.size().y / 2.0), figure, p.ink);
        let track = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 10.0 + value_width + 8.0, bottom - 1.5),
            egui::pos2(rect.right() - 10.0, bottom + 1.5),
        );
        if track.width() > 8.0 {
            painter.rect_filled(track, small, p.raised);
            let fraction = (value / most).clamp(0.0, 1.0) as f32;
            let fill = track.with_max_x(track.left() + track.width() * fraction);
            if lit {
                let strength = strength * 0.75;
                gradient(
                    painter,
                    fill,
                    p.violet.gamma_multiply(strength),
                    p.violet_light.gamma_multiply(strength),
                );
            } else {
                painter.rect_filled(fill, small, p.raised.lerp_to_gamma(p.muted, 0.35));
            }
        }
    }
    pressed
}

/// A rectangle shaded from `left` to `right`.
fn gradient(painter: &egui::Painter, rect: egui::Rect, left: egui::Color32, right: egui::Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), left);
    mesh.colored_vertex(rect.right_top(), right);
    mesh.colored_vertex(rect.right_bottom(), right);
    mesh.colored_vertex(rect.left_bottom(), left);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

/// Where the download weight comes from: one bar of the four levels, High
/// first, the heaviest in gold, and each level's part and distances under
/// it.
fn levels(ui: &mut egui::Ui, p: &Palette, shares: &[land_impact::LevelShare; 4]) {
    let hot = heaviest(shares);
    let small = ui.visuals().widgets.inactive.corner_radius;
    // High first: the levels run from 3 (High) down to 0 (Lowest)
    let order = [3usize, 2, 1, 0];
    let shade = |index: usize| p.raised.lerp_to_gamma(p.muted, 0.25 + index as f32 * 0.2);
    egui::Frame::new()
        .fill(p.bar)
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(aurora_i18n::tr!("import-li-levels-head")).small().color(p.muted));
            let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 8.0), egui::Sense::hover());
            let gap = 2.0;
            let parts: Vec<f64> = order.iter().map(|level| shares[*level].share.max(0.015)).collect();
            let sum: f64 = parts.iter().sum();
            let room = bar.width() - gap * 3.0;
            let mut x = bar.left();
            for (index, level) in order.iter().enumerate() {
                let w = room * (parts[index] / sum) as f32;
                let rect = egui::Rect::from_min_size(egui::pos2(x, bar.top()), Vec2::new(w.max(1.0), bar.height()));
                ui.painter()
                    .rect_filled(rect, small, if *level == hot { p.amber } else { shade(index) });
                x += w + gap;
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (index, level) in order.iter().enumerate() {
                    let share = shares[*level];
                    let lit = *level == hot;
                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(7.0), egui::Sense::hover());
                    ui.painter().rect_filled(dot, small, if lit { p.amber } else { shade(index) });
                    let part = format!("{} {} %", lod_label(*level), aurora_i18n::number(share.share * 100.0, 0));
                    let text = RichText::new(part).small().color(if lit { p.amber } else { p.ink });
                    ui.label(if lit { text.strong() } else { text });
                    let range = if share.to - share.from < 0.05 {
                        aurora_i18n::tr!("import-li-range-never").to_owned()
                    } else {
                        aurora_i18n::tr!("import-li-range", from = metres(share.from), to = metres(share.to))
                    };
                    ui.label(RichText::new(range).small().color(p.muted_dim));
                    ui.add_space(8.0);
                }
            });
        });
}

/// The level with the largest part of the download weight.
fn heaviest(shares: &[land_impact::LevelShare; 4]) -> usize {
    (0..4).max_by(|a, b| shares[*a].share.total_cmp(&shares[*b].share)).unwrap_or(0)
}

/// The level that makes most of the download weight, and its part (0 to 1),
/// from the last price answer (or the one before a change): the Levels card
/// lights it in gold, tied to this card. None before a price answer, or when
/// no level holds half of it.
pub(super) fn hot_level(draft: &mesh::Draft) -> Option<(usize, f64)> {
    let data = draft.quote.as_ref().map(|quote| &quote.data).or(draft.previous_quote.as_ref())?;
    let shares = land_impact::level_shares(land_impact::quote_bytes(data)?, land_impact::radius(draft));
    let hot = heaviest(&shares);
    (shares[hot].share >= 0.5).then_some((hot, shares[hot].share))
}

fn metres(value: f64) -> String {
    aurora_i18n::number(value, if value < 10.0 { 1 } else { 0 })
}

/// The fix the figures call for, if a setting can lighten what sets the
/// land impact: the heaviest level that holds a quarter or more of the
/// download weight and can still be lightened with a gain (never High,
/// which is the model itself), or a collision shape other than the Lowest
/// level or the simple hull.
fn proposed(
    draft: &mesh::Draft,
    weights: &Weights,
    bytes: Option<[f64; 4]>,
    radius: f64,
    shares: Option<[land_impact::LevelShare; 4]>,
    triangles: usize,
    minimum: usize,
) -> Option<Fix> {
    match weights.sets() {
        Sets::Download => {
            let (bytes, shares) = (bytes?, shares?);
            // the heaviest level first; one already at its material floor,
            // or whose lightening saves too little, hands on to the next
            let mut levels: Vec<usize> = (0..3).filter(|level| shares[*level].share >= 0.25).collect();
            levels.sort_by(|a, b| shares[*b].share.total_cmp(&shares[*a].share));
            levels.into_iter().find_map(|level| {
                let now = level_triangles(draft, level, triangles)?;
                let target = ((now as f64 * LIGHTER).round() as usize).max(minimum);
                if target >= now {
                    return None;
                }
                let download = land_impact::download_after(weights.download, bytes, radius, level, target as f64 / now as f64);
                let after = download.max(weights.physics).max(weights.server);
                let gain = weights.land_impact - after;
                (gain >= 0.01).then_some(Fix::Level {
                    level,
                    triangles: target,
                    gain,
                })
            })
        }
        Sets::Physics => (!matches!(draft.options.physics_source, -1 | 0)).then_some(Fix::Physics),
        Sets::Server => None,
    }
}

fn fix_words(fix: Fix) -> (String, String, String) {
    match fix {
        Fix::Level { level, .. } => (
            aurora_i18n::tr!("import-li-fix-level", level = lod_label(level)),
            aurora_i18n::tr!("import-li-fix-level-detail").to_owned(),
            aurora_i18n::tr!("import-li-fix-level-action").to_owned(),
        ),
        Fix::Physics => (
            aurora_i18n::tr!("import-li-fix-physics").to_owned(),
            aurora_i18n::tr!("import-li-fix-physics-detail").to_owned(),
            aurora_i18n::tr!("import-li-fix-physics-action").to_owned(),
        ),
    }
}

/// The gain a fix promises, from the figures it was worked out on.
fn gain_words(fix: Fix) -> Option<String> {
    match fix {
        Fix::Level { gain, .. } => Some(aurora_i18n::tr!(
            "import-li-about",
            delta = format!("−{}", aurora_i18n::number(gain, 2))
        )),
        Fix::Physics => None,
    }
}

/// Whether a fix does again what a pressed one did: the same level made
/// lighter, so its button can sit beside that one's Undo.
fn same_fix(fix: Fix, done: Applied) -> bool {
    match (fix, done) {
        (Fix::Level { level, .. }, Applied::Level { level: was, .. }) => level == was,
        (Fix::Physics, Applied::Physics { .. }) => true,
        _ => false,
    }
}

fn applied_words(done: Applied) -> String {
    match done {
        Applied::Level { level, .. } => aurora_i18n::tr!("import-li-fix-level", level = lod_label(level)),
        Applied::Physics { .. } => aurora_i18n::tr!("import-li-fix-physics").to_owned(),
    }
}

/// What a one-press fix saved: the land impact before it minus now.
fn saved_words(saved: f64) -> String {
    if saved >= 0.005 {
        aurora_i18n::tr!("import-li-fix-less", delta = aurora_i18n::number(saved, 2))
    } else if saved <= -0.005 {
        aurora_i18n::tr!("import-li-fix-more", delta = aurora_i18n::number(-saved, 2))
    } else {
        aurora_i18n::tr!("import-li-fix-same").to_owned()
    }
}

/// A fix on one line: what it does (the detail on hover), its estimated
/// gain or what it saved, then Undo once pressed (`done`), and right of it
/// the fix's button with its gain on hover. Whether the fix's button and
/// Undo were pressed.
fn fix_line(
    ui: &mut egui::Ui,
    p: &Palette,
    head: &str,
    detail: &str,
    delta: Option<&str>,
    action: Option<(&str, Option<&str>)>,
    done: bool,
) -> (bool, bool) {
    let mut pressed = (false, false);
    egui::Frame::new()
        .fill(p.bar)
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin {
            left: 10,
            right: 6,
            top: 5,
            bottom: 5,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // one row as tall as its button: a right-to-left layout alone
            // would take all the height below it
            let row = Vec2::new(ui.available_width(), 26.0);
            ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some((label, gain)) = action {
                    // a suggestion, not the window's main action: neutral
                    let button = widgets::action_button(ui, p, "check", label, ActionKind::Flat, Vec2::new(0.0, 26.0));
                    let button = match gain {
                        Some(gain) => button.on_hover_text(gain),
                        None => button,
                    };
                    pressed.0 = button.clicked();
                }
                if done {
                    pressed.1 = tool_button(ui, p, aurora_i18n::tr!("import-check-undo"), true).clicked();
                }
                if let Some(delta) = delta {
                    ui.label(RichText::new(delta).strong().color(p.success));
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let (icon, colour) = if done {
                        ("circle-check-filled", p.success)
                    } else {
                        ("bulb-filled", p.amber)
                    };
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
                    super::super::studio::paint_icon(ui, icon, rect, colour);
                    let text = if done {
                        RichText::new(head).small().color(p.muted)
                    } else {
                        RichText::new(head).strong()
                    };
                    ui.add(egui::Label::new(text).truncate()).on_hover_text(detail);
                });
            });
        });
    pressed
}

/// When the collision shape is built from a level a fix changes, says that
/// the shape gets simpler with it, naming that level: the level made
/// lighter itself, one under it that comes down with it, or one that uses
/// the level above. The press changes more than the download weight.
fn collision_note(ui: &mut egui::Ui, p: &Palette, draft: &mesh::Draft, fix: Fix) {
    let Ok(collision) = usize::try_from(draft.options.physics_source) else {
        return;
    };
    if collision < 4 && fix_reaches(draft, fix)[collision] {
        ui.add_space(2.0);
        ui.add(
            egui::Label::new(
                RichText::new(aurora_i18n::tr!("import-li-fix-level-collision", level = lod_label(collision)))
                    .size(11.0)
                    .color(p.muted),
            )
            .wrap(),
        );
    }
}

/// The levels a fix would change, worked out as `apply` does it on a copy
/// of the levels: the one it makes lighter, those under it its new target
/// pulls down (`mesh::set_lod_target`), and those that use a changed level
/// above them.
fn fix_reaches(draft: &mesh::Draft, fix: Fix) -> [bool; 4] {
    let mut reached = [false; 4];
    let Fix::Level { level, triangles, .. } = fix else {
        return reached;
    };
    let mut lods = draft.lods.clone();
    if matches!(
        lods[level].source,
        mesh::LodSource::File | mesh::LodSource::Above | mesh::LodSource::Reliable
    ) {
        lods[level].source = mesh::LodSource::Legacy;
    }
    lods[level].error_mode = false;
    let whole = draft.scene.models.iter().map(|model| model.triangles()).sum();
    mesh::set_lod_target(&mut lods, level, triangles, whole, mesh::minimum_lod_triangles(&draft.scene));
    reached[level] = true;
    for lower in 0..level {
        reached[lower] = lods[lower].triangles != draft.lods[lower].triangles;
    }
    for lower in (0..3).rev() {
        if draft.lods[lower].source == mesh::LodSource::Above && reached[lower + 1] {
            reached[lower] = true;
        }
    }
    reached
}

/// Presses a fix and returns what it changed, for Undo.
fn apply(draft: &mut mesh::Draft, fix: Fix, model_triangles: usize) -> Applied {
    match fix {
        Fix::Level { level, triangles, .. } => {
            let kept = level_triangles(draft, level, model_triangles);
            let limits = draft.lods.each_ref().map(|lod| lod.triangles);
            let lod = &mut draft.lods[level];
            let mut before = Applied::Level {
                level,
                source: lod.source,
                triangles: lod.triangles,
                error_mode: lod.error_mode,
                kept,
                left: (lod.source, lod.triangles, lod.error_mode),
                pulled: [None; 4],
            };
            // generated by triangles; a level of its own file or of the one
            // above is generated the Legacy way
            if matches!(
                lod.source,
                mesh::LodSource::File | mesh::LodSource::Above | mesh::LodSource::Reliable
            ) {
                lod.source = mesh::LodSource::Legacy;
            }
            lod.error_mode = false;
            // set as a hand edit sets it: the levels under it that now ask
            // for more come down with it
            draft.set_lod_target(level, triangles);
            let lod = &draft.lods[level];
            if let Applied::Level { left, pulled, .. } = &mut before {
                *left = (lod.source, lod.triangles, lod.error_mode);
                for lower in 0..level {
                    let now = draft.lods[lower].triangles;
                    pulled[lower] = (now != limits[lower]).then_some((limits[lower], now));
                }
            }
            // the preview stays on the level the user chose (human request,
            // round 14 grid test)
            before
        }
        Fix::Physics => {
            let before = Applied::Physics {
                source: draft.options.physics_source,
                decompose: draft.options.decompose,
            };
            // the Lowest level, as the Second Life viewer's physics combo names it
            draft.options.physics_source = 0;
            draft.options.decompose = false;
            before
        }
    }
}

/// Whether what each fix set (the last one per level, and the collision)
/// is still as it left it.
fn still_left(draft: &mesh::Draft, applied: &[Applied]) -> bool {
    // each field of a level against the latest fix that wrote it: a pull
    // writes the triangle limit only, so the source and the criterion stay
    // checked against the fix that set them
    let mut seen_limit = [false; 4];
    let mut seen_rest = [false; 4];
    let mut physics = false;
    for done in applied.iter().rev() {
        match *done {
            Applied::Level { level, left, pulled, .. } => {
                let level = level.min(3);
                let lod = &draft.lods[level];
                let (source, triangles, error_mode) = left;
                if !std::mem::replace(&mut seen_limit[level], true) && lod.triangles != triangles {
                    return false;
                }
                if !std::mem::replace(&mut seen_rest[level], true) && (lod.source, lod.error_mode) != (source, error_mode) {
                    return false;
                }
                for (lower, pulled) in pulled.iter().enumerate() {
                    if let Some((_, after)) = pulled
                        && !std::mem::replace(&mut seen_limit[lower], true)
                        && draft.lods[lower].triangles != *after
                    {
                        return false;
                    }
                }
            }
            Applied::Physics { .. } => {
                if !std::mem::replace(&mut physics, true) && (draft.options.physics_source, draft.options.decompose) != (0, false) {
                    return false;
                }
            }
        }
    }
    true
}

/// Puts back what a fix changed. True when a level changed.
fn undo(draft: &mut mesh::Draft, done: Applied) -> bool {
    match done {
        Applied::Level {
            level,
            source,
            triangles,
            error_mode,
            pulled,
            ..
        } => {
            let lod = &mut draft.lods[level];
            lod.source = source;
            lod.triangles = triangles;
            lod.error_mode = error_mode;
            // the levels it pulled down go back, unless set by hand since
            for (lower, pulled) in pulled.into_iter().enumerate() {
                if let Some((before, after)) = pulled
                    && draft.lods[lower].triangles == after
                {
                    draft.lods[lower].triangles = before;
                }
            }
            // put back under the levels as they are now: a level above set
            // lower by hand since the fix stays a ceiling
            draft.fit_lod_targets();
            true
        }
        Applied::Physics { source, decompose } => {
            draft.options.physics_source = source;
            draft.options.decompose = decompose;
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fix reaches the level it sets, a level under it pulled down below
    /// its new target, and a level that uses one it reaches; not a level
    /// under it already lighter. The collision note names those levels.
    #[test]
    fn a_fix_reaches_its_level_the_levels_it_pulls_and_those_using_them() {
        let mut draft = crate::imports::tests::mesh_fixture();
        let triangles = draft.scene.models.iter().map(|model| model.triangles()).sum::<usize>();
        let minimum = mesh::minimum_lod_triangles(&draft.scene);
        for lod in &mut draft.lods {
            lod.source = mesh::LodSource::Legacy;
            lod.error_mode = false;
            lod.triangles = triangles;
        }
        let fix = Fix::Level {
            level: 2,
            triangles: minimum + 1,
            gain: 0.0,
        };
        assert_eq!(fix_reaches(&draft, fix), [true, true, true, false], "both pulled down");
        draft.lods[1].triangles = minimum;
        draft.lods[0].triangles = minimum;
        assert_eq!(fix_reaches(&draft, fix), [false, false, true, false], "already lighter");
        draft.lods[0].source = mesh::LodSource::Above;
        draft.lods[1].source = mesh::LodSource::Above;
        assert_eq!(fix_reaches(&draft, fix), [true, true, true, false], "the same mesh as Medium");
        assert_eq!(fix_reaches(&draft, Fix::Physics), [false; 4], "a collision fix sets no level");
    }

    /// A change by hand to what a fix set ends its Undo; a change elsewhere
    /// keeps it.
    #[test]
    fn a_hand_change_to_what_a_fix_set_ends_its_undo() {
        let mut draft = crate::imports::tests::mesh_fixture();
        let triangles = draft.scene.models.iter().map(|model| model.triangles()).sum::<usize>();
        let applied = vec![
            apply(
                &mut draft,
                Fix::Level {
                    level: 1,
                    triangles: 10,
                    gain: 0.0,
                },
                triangles,
            ),
            apply(&mut draft, Fix::Physics, triangles),
        ];
        assert!(still_left(&draft, &applied));
        draft.lods[2].triangles += 1;
        draft.options.scale = 2.0;
        assert!(still_left(&draft, &applied), "another level, an option: kept");
        draft.options.physics_source = 3;
        assert!(!still_left(&draft, &applied), "High chosen by hand over the Lowest");
        draft.options.physics_source = 0;
        draft.lods[1].triangles = 99;
        assert!(!still_left(&draft, &applied), "the level set by hand");
        // a fix pressed twice on one level: the last one is what counts
        let mut draft = crate::imports::tests::mesh_fixture();
        let twice = vec![
            apply(
                &mut draft,
                Fix::Level {
                    level: 1,
                    triangles: 10,
                    gain: 0.0,
                },
                triangles,
            ),
            apply(
                &mut draft,
                Fix::Level {
                    level: 1,
                    triangles: 5,
                    gain: 0.0,
                },
                triangles,
            ),
        ];
        assert!(still_left(&draft, &twice));
    }

    /// A fix keeps the generated levels in order, as a hand edit does: the
    /// level under the one made lighter comes down with it, and goes back
    /// with its Undo, unless set by hand since.
    #[test]
    fn a_fix_pulls_the_levels_under_it_down_and_undo_puts_them_back() {
        let mut draft = crate::imports::tests::mesh_fixture();
        let triangles = draft.scene.models.iter().map(|model| model.triangles()).sum::<usize>();
        for lod in &mut draft.lods {
            lod.source = mesh::LodSource::Legacy;
            lod.error_mode = false;
        }
        let minimum = mesh::minimum_lod_triangles(&draft.scene);
        let (high, low) = (triangles, (minimum + triangles) / 2);
        draft.lods[3].triangles = high;
        draft.lods[2].triangles = high;
        draft.lods[1].triangles = low;
        draft.lods[0].triangles = minimum;
        let fix = Fix::Level {
            level: 2,
            triangles: minimum + 1,
            gain: 0.0,
        };
        let done = apply(&mut draft, fix, triangles);
        assert_eq!(draft.lods[2].triangles, minimum + 1);
        assert_eq!(draft.lods[1].triangles, minimum + 1, "Low comes down with Medium");
        assert!(undo(&mut draft, done));
        assert_eq!((draft.lods[2].triangles, draft.lods[1].triangles), (high, low));
        let done = apply(&mut draft, fix, triangles);
        draft.lods[1].triangles = minimum;
        assert!(undo(&mut draft, done));
        assert_eq!(draft.lods[1].triangles, minimum, "set by hand since: kept");
    }

    /// A level generated by triangles, of `triangles`.
    fn generated(draft: &mut mesh::Draft, level: usize, triangles: usize) {
        let lod = &mut draft.lods[level];
        lod.source = mesh::LodSource::Legacy;
        lod.error_mode = false;
        lod.triangles = triangles;
    }

    /// A Low fix, then a Medium fix that pulls Low further down: Low is
    /// checked against the later fix, so both Undos stay; a hand change to
    /// Low after them still ends them.
    #[test]
    fn a_later_fix_that_pulls_an_earlier_fixed_level_down_keeps_both_undos() {
        // still_left compares the limits only: any numbers
        let mut draft = crate::imports::tests::mesh_fixture();
        generated(&mut draft, 3, 40);
        generated(&mut draft, 2, 30);
        generated(&mut draft, 1, 20);
        let low = Applied::Level {
            level: 1,
            source: mesh::LodSource::Legacy,
            triangles: 25,
            error_mode: false,
            kept: None,
            left: (mesh::LodSource::Legacy, 20, false),
            pulled: [None; 4],
        };
        // Medium to 10 pulled Low from 20 to 10
        generated(&mut draft, 2, 10);
        draft.lods[1].triangles = 10;
        let medium = Applied::Level {
            level: 2,
            source: mesh::LodSource::Legacy,
            triangles: 30,
            error_mode: false,
            kept: None,
            left: (mesh::LodSource::Legacy, 10, false),
            pulled: [None, Some((20, 10)), None, None],
        };
        let applied = vec![low, medium];
        assert!(still_left(&draft, &applied), "Low is as the Medium fix left it");
        draft.lods[1].triangles = 9;
        assert!(!still_left(&draft, &applied), "a hand change to Low ends them");
        draft.lods[1].triangles = 10;
        draft.lods[1].source = mesh::LodSource::Above;
        assert!(!still_left(&draft, &applied), "a hand change to Low's source ends them");
        draft.lods[1].source = mesh::LodSource::Legacy;
        draft.lods[1].error_mode = true;
        assert!(!still_left(&draft, &applied), "a hand change to Low's criterion ends them");
        draft.lods[1].error_mode = false;
        assert!(still_left(&draft, &applied), "Low as the fixes left it again");
    }

    /// An Undo that puts a pulled level back under a level above set lower
    /// by hand since leaves the earlier fix on that level undoable: its
    /// limit is the one Undo put back, its source and criterion still its.
    #[test]
    fn an_undo_capped_by_a_lower_level_above_keeps_the_earlier_undo() {
        let mut draft = crate::imports::tests::mesh_fixture();
        let whole = draft.scene.models.iter().map(|model| model.triangles()).sum::<usize>();
        assert!(whole >= 8, "a fixture with room for the levels: {whole}");
        let (high, low_fix, medium_fix, capped) = (whole, whole - 1, whole / 4, whole / 2);
        generated(&mut draft, 3, high);
        generated(&mut draft, 2, high);
        generated(&mut draft, 1, low_fix);
        let low = Applied::Level {
            level: 1,
            source: mesh::LodSource::File,
            triangles: high,
            error_mode: false,
            kept: None,
            left: (mesh::LodSource::Legacy, low_fix, false),
            pulled: [None; 4],
        };
        generated(&mut draft, 2, medium_fix);
        draft.lods[1].triangles = medium_fix;
        let medium = Applied::Level {
            level: 2,
            source: mesh::LodSource::Legacy,
            triangles: high,
            error_mode: false,
            kept: None,
            left: (mesh::LodSource::Legacy, medium_fix, false),
            pulled: [None, Some((low_fix, medium_fix)), None, None],
        };
        let mut applied = vec![low, medium];
        // High set lower by hand, above both fixed levels
        draft.lods[3].triangles = capped;
        assert!(still_left(&draft, &applied));
        assert!(undo_last(&mut draft, &mut applied));
        assert_eq!(draft.lods[2].triangles, capped, "Medium back under High");
        assert_eq!(draft.lods[1].triangles, capped, "Low back under Medium");
        assert!(still_left(&draft, &applied), "Low's own fix stays undoable");
        assert!(undo_last(&mut draft, &mut applied));
        assert_eq!(draft.lods[1].source, mesh::LodSource::File, "Low's file again");
    }

    /// Undo puts a level back under the levels as they are now: a level
    /// above set lower by hand since the fix stays its ceiling; with the
    /// level above unchanged, the old target comes back exactly.
    #[test]
    fn undo_keeps_a_level_under_the_one_above_as_it_is_now() {
        let mut draft = crate::imports::tests::mesh_fixture();
        let whole = draft.scene.models.iter().map(|model| model.triangles()).sum::<usize>();
        assert!(whole >= 4, "a fixture with room for a lower High");
        let fix = Applied::Level {
            level: 2,
            source: mesh::LodSource::Legacy,
            triangles: whole,
            error_mode: false,
            kept: None,
            left: (mesh::LodSource::Legacy, 1, false),
            pulled: [None; 4],
        };
        generated(&mut draft, 3, whole);
        generated(&mut draft, 2, 1);
        generated(&mut draft, 1, 1);
        let mut unchanged = draft.clone();
        undo(&mut unchanged, fix);
        assert_eq!(unchanged.lods[2].triangles, whole, "the old target, exactly");
        // High set lower by hand after the fix
        draft.lods[3].triangles = whole / 2;
        undo(&mut draft, fix);
        assert_eq!(draft.lods[2].triangles, whole / 2, "capped at High");
        assert_eq!(draft.lods[3].triangles, whole / 2, "High as set");
    }
}
