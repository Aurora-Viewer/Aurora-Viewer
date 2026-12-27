// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llviewermenufile.cpp, newview/llfloatermodelpreview.cpp,
//   newview/llfloaterperms.cpp, llinventory/llinventory.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llviewerassetupload.cpp
//     Copyright (C) 2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llfloaterimagepreview.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The import window (human design, 2026-11-28; mockup reviewed over five
//! rounds): the queue on the left, grouped by where the files came from,
//! the selected item's settings in the middle, a full-height preview on the
//! right, and under the first two a footer that calculates the price, then
//! uploads after an inline confirmation.
//!
//! The upload itself, its order and its messages stay the Second Life viewer's
//! (llviewermenufile.cpp, llviewerassetupload.cpp, LLFloaterModelPreview's
//! separate calculate and upload steps): this module only lays them out.

use super::*;

/// The queue column, the least the middle keeps, and the preview's default
/// and least width.
const QUEUE: f32 = 272.0;
/// The least and most width of the footer's Options button while the queue is
/// folded to its rail (`options_width`); otherwise it is as wide as the
/// queue's content.
const COMPOSITION: f32 = 144.0;
const COMPOSITION_MOST: f32 = 200.0;
const MIDDLE_LEAST: f32 = 460.0;
pub(super) const PREVIEW: f32 = 430.0;
const PREVIEW_LEAST: f32 = 240.0;
const FOOTER: f32 = 58.0;
/// The price's own row over Options at the queue's foot, while the preview
/// is expanded (`Imports::preview_expanded`).
const PRICE_ROW: f32 = 86.0;
/// A message's line over the price, in that room.
const MESSAGE_ROW: f32 = 24.0;
/// How long the settings column takes to step aside, or to come back.
const EXPAND_TIME: f32 = 0.24;
/// The grip on the preview's left edge.
const HANDLE: f32 = 16.0;
pub(super) const SIZE: Vec2 = Vec2::new(1340.0, 840.0);
pub(super) const MIN_SIZE: Vec2 = Vec2::new(QUEUE_LEAST + MIDDLE_LEAST + PREVIEW_LEAST, 600.0);
const PREVIEW_WIDTH: &str = "import_preview_width";
/// The queue's own width (human request, 2026-12-04): dragged at its right
/// edge between its least and most, or folded to a rail of thumbnails when
/// dragged below half way to its least.
const QUEUE_WIDTH: &str = "import_queue_width";
const QUEUE_RAIL: f32 = 64.0;
const QUEUE_LEAST: f32 = 220.0;
const QUEUE_MOST: f32 = 440.0;

/// The queue's category switch: everything or one type. The local previews
/// are rows of their type (human design, 2026-12-04: Try it on took the
/// place of their category).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Category {
    All,
    Type(Choice),
}

const TYPES: [(Choice, &str); 5] = [
    (Choice::Mesh, "cube-3d-sphere"),
    (Choice::Texture, "photo-filled"),
    (Choice::Material, "droplet-filled"),
    (Choice::Sound, "file-music-filled"),
    (Choice::Animation, "run"),
];

fn category(imports: &Imports) -> Category {
    let shown: Vec<usize> = (0..5).filter(|&i| imports.type_filters[i]).collect();
    match shown.as_slice() {
        [one] => TYPES
            .iter()
            .find(|(choice, _)| Imports::type_index(*choice) == Some(*one))
            .map_or(Category::All, |(choice, _)| Category::Type(*choice)),
        _ => Category::All,
    }
}

fn set_category(imports: &mut Imports, category: Category) {
    match category {
        Category::All => {
            imports.choice = Choice::Bulk;
            imports.type_filters = [true; 5];
        }
        Category::Type(choice) => {
            imports.choice = Choice::Bulk;
            imports.type_filters = [false; 5];
            if let Some(index) = Imports::type_index(choice) {
                imports.type_filters[index] = true;
            }
        }
    }
    imports.active = None;
    imports.reconcile_active();
}

/// The type icon of an entry, the same everywhere in the window.
pub(super) fn type_icon(entry: &Entry) -> &'static str {
    choice_icon(Imports::type_choice(entry))
}

/// The icon of a kind of file, as the queue's rows show it.
fn choice_icon(choice: Choice) -> &'static str {
    match choice {
        Choice::Texture => "photo-filled",
        Choice::Sound => "file-music-filled",
        Choice::Animation => "run",
        Choice::Material => "droplet-filled",
        Choice::Mesh => "cube-3d-sphere",
        _ => "file-description-filled",
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ctx: &egui::Context,
    p: &Palette,
    imports: &mut Imports,
    prefs: &mut Preferences,
    world: &crate::world::World,
    inventory_prefs: &crate::ui::inventory::InventoryPreferences,
    prices: &Prices,
    actions: &mut Vec<Action>,
) {
    imports.sync_image_limits(prefs);
    let mut open = imports.open;
    let busy = imports.busy() || imports.confirm;
    // no balance in the title bar (human request, 2026-12-05): the footer
    // gives the balance after the upload beside its price
    // Options open from the footer's button under the queue, no longer from
    // a gear in the title bar (human request, round 14 grid test)
    let mut floater = Floater::new(WINDOW, aurora_i18n::tr!("import-window-title").to_owned(), IMPORT_POSITION, SIZE).flush_body();
    // the preview column shown or hidden on the Settings page (human
    // request, 2026-12-05): the window gives its room back, or takes it
    // (`AURORA_DEMO_IMPORT_PREVIEW=0` hides it for a demo capture, the
    // setting left alone: docs/TESTING.md)
    let with_preview = prefs.preview_column(imports.demo_started);
    floater.min_size = if with_preview {
        MIN_SIZE
    } else {
        MIN_SIZE - Vec2::new(PREVIEW_LEAST, 0.0)
    };
    preview_room(ctx, with_preview);
    floater.show(ctx, p, &mut open, |ui| {
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, egui::Sense::hover());
        let preview_least = if with_preview { PREVIEW_LEAST } else { 0.0 };
        // the preview expanded (its button, Esc back): only over an item
        // shown, and never while the footer asks or uploads, which need
        // its whole width (human request, 2026-12-21)
        // `AURORA_DEMO_IMPORT_PREVIEW=expanded` opens it expanded once, for
        // a demo capture (docs/TESTING.md)
        let demo_key = egui::Id::unique("import_demo_expanded");
        if imports.demo_started
            && imports.active.is_some()
            && !ui.data(|d| d.get_temp::<bool>(demo_key).unwrap_or(false))
            && std::env::var("AURORA_DEMO_IMPORT_PREVIEW").is_ok_and(|w| w.trim() == "expanded")
        {
            ui.data_mut(|d| d.insert_temp(demo_key, true));
            imports.preview_expanded = true;
        }
        // only a mesh's preview has the button that expands it
        let mesh = imports
            .active
            .and_then(|id| imports.entries.iter().find(|e| e.id == id))
            .is_some_and(|e| matches!(e.source, Some(Source::Mesh(_))));
        if !(with_preview && mesh && imports.tab != Tab::Permissions && !busy) {
            imports.preview_expanded = false;
        }
        imports.window_layer = Some(ui.layer_id());
        if imports.takes_escape(ui.ctx()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            imports.preview_expanded = false;
        }
        let expanded = expand_amount(ui, imports.preview_expanded);
        let mut queue_target = queue_width(ui, full, preview_least);
        if imports.preview_expanded {
            // the price needs the queue's room under it: not its rail
            queue_target = queue_target.max(QUEUE_LEAST);
        }
        let (slid, shown) = queue_slide(ui, queue_target);
        // never past its limits under a drag (human request, 2026-12-04)
        let queue_w = slid;
        let preview_w = if with_preview {
            let width = preview_width(ui, full, queue_w);
            ui.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_SHOWN_WIDTH), width));
            width
        } else {
            0.0
        };
        // expanded, the preview takes the settings' room and the price
        // moves over Options at the queue's foot
        let settings_w = (full.width() - queue_w - preview_w).max(0.0);
        let shown_w = preview_w + settings_w * expanded;
        // (a message stands over the price)
        let message =
            !imports.message.is_empty() || expanded > 0.0 && !imports.busy() && balance_too_low(world.balance, imports.total(prices));
        let price_row = PRICE_ROW + if message { MESSAGE_ROW } else { 0.0 };
        let footer_h = FOOTER + price_row * expanded;
        let left = egui::Rect::from_min_size(full.min, Vec2::new(queue_w, full.height() - footer_h));
        let right = egui::Rect::from_min_max(egui::pos2(full.right() - shown_w, full.top()), full.max);
        let middle = egui::Rect::from_min_max(egui::pos2(left.right(), full.top()), egui::pos2(right.left(), left.bottom()));
        let footer = egui::Rect::from_min_max(egui::pos2(full.left(), left.bottom()), egui::pos2(right.left(), full.bottom()));
        // laid out at its own width while it steps aside, cut at the room
        // left (`queue_slide`'s way)
        let settings_laid = egui::Rect::from_min_size(middle.min, Vec2::new(settings_w, middle.height()));
        // Try it on at the foot of the settings, above the footer (human
        // request, 2026-12-04): the preview column stays the 3D view alone,
        // so that it can be hidden one day
        let tried = imports
            .active
            .filter(|_| imports.tab != Tab::Permissions && expanded <= 0.0)
            .filter(|id| imports.entries.iter().any(|e| e.id == *id && try_band::offered(e)));
        // the window's own glass under every column (human request,
        // 2026-12-04): no background of its own
        // no top margin: the queue's top row and the first card start where
        // the preview's panel does (human request, round 14 grid test)
        let margin = if queue_target <= QUEUE_RAIL {
            egui::Margin {
                left: 6,
                right: 6,
                top: COLUMN_TOP,
                bottom: 12,
            }
        } else {
            egui::Margin {
                left: 10,
                right: 10,
                top: COLUMN_TOP,
                bottom: 12,
            }
        };
        // laid out at the width it is going to, cut at the width it has, and
        // fading in while it slides (`queue_slide`)
        let laid = egui::Rect::from_min_size(left.min, Vec2::new(queue_target, left.height()));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("import_queue_column")
                .max_rect(laid - margin)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        child.set_clip_rect(left.intersect(ui.clip_rect()));
        child.set_opacity(shown);
        queue(&mut child, p, imports, prices, busy, !prefs.use_import_bar, actions);
        // close to the columns beside it (human request, 2026-12-04), the
        // queue's top margin
        let settings_margin = egui::Margin {
            left: 8,
            right: 8,
            top: COLUMN_TOP,
            bottom: 12,
        };
        let mut settings = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("import_settings_column")
                .max_rect(egui::Rect::from_min_max(settings_laid.min, egui::pos2(settings_laid.right(), middle.bottom())) - settings_margin)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        settings.set_clip_rect(middle.intersect(ui.clip_rect()));
        settings.set_opacity(1.0 - expanded);
        if expanded >= 1.0 {
            settings.disable();
        }
        {
            let ui = &mut settings;
            let height = ui.available_height();
            if imports.tab == Tab::Permissions {
                defaults_page(ui, p, imports, prefs, busy);
            } else {
                let mut scroll = crate::ui::scroll_area::ScrollArea::vertical()
                    .id_salt("import_settings")
                    .auto_shrink([false, false])
                    .max_height(height);
                // demo captures of the lower cards (docs/TESTING.md)
                if imports.demo_started
                    && let Some(offset) = std::env::var("AURORA_DEMO_IMPORT_SCROLL")
                        .ok()
                        .and_then(|value| value.parse::<f32>().ok())
                {
                    scroll = scroll.vertical_scroll_offset(offset);
                }
                // a card that asked to keep its place (hold_place): this
                // pass starts scrolled by what moved it
                let scroll_key = egui::Id::unique("import_settings_scroll");
                if let Some(moved) = ui.data_mut(|data| data.remove_temp::<f32>(egui::Id::unique(SETTINGS_HOLD)))
                    && let Some(state) = ui
                        .data(|data| data.get_temp::<egui::Id>(scroll_key))
                        .and_then(|id| egui::scroll_area::State::load(ui.ctx(), id))
                {
                    scroll = scroll.vertical_scroll_offset((state.clamped_offset().y - moved).max(0.0));
                }
                let output = scroll.show(ui, |ui| {
                    ui.set_max_width((ui.available_width() - ui.spacing().item_spacing.x).max(0.0));
                    // nothing chosen: the window's one message (`empty_message`)
                    if imports.active.is_some() {
                        inspector::details(ui, p, imports, prefs, prices, actions, busy);
                        destination(ui, p, imports, prefs, world, inventory_prefs, busy);
                    }
                    // the last card scrolls clear of the dock floating there
                    // and of the fade above it
                    if tried.is_some() {
                        ui.add_space(try_band::CLEAR);
                    }
                });
                ui.data_mut(|data| data.insert_temp(scroll_key, output.id));
            }
        }
        // the preview's figures, in the footer while it is hidden
        let figures = (!with_preview)
            .then(|| imports.active.and_then(|id| imports.entries.iter().find(|e| e.id == id)))
            .flatten()
            .map(|entry| figures(imports, entry, prices));
        // Options under the queue, as wide as the queue's content
        // (human request, 2026-12-05); its own width while it is a rail
        let (footer_margin, summary_width) = if queue_target <= QUEUE_RAIL {
            let word = aurora_i18n::tr!("import-options");
            (egui::Margin::symmetric(16, 10), options_width(ui, word))
        } else {
            let footer_margin = egui::Margin {
                left: margin.left,
                right: 16,
                top: 10,
                bottom: 10,
            };
            (footer_margin, (queue_w - margin.sum().x).max(COMPOSITION))
        };
        if expanded > 0.5 {
            // the price over Options, as wide as the queue
            let (price, options) = footer.split_top_bottom_at_y(footer.bottom() - FOOTER);
            let price_margin = egui::Margin {
                top: 6,
                bottom: 0,
                right: footer_margin.left,
                ..footer_margin
            };
            column(ui, "import_footer", price, price_margin, |ui| {
                auto_quotes(imports, world, actions);
                footer_bar(ui, p, imports, world, prices, None, summary_width, true, actions);
            });
            column(ui, "import_footer_options", options, footer_margin, |ui| {
                ui.horizontal_centered(|ui| options_button(ui, p, imports, summary_width));
            });
        } else {
            column(ui, "import_footer", footer, footer_margin, |ui| {
                auto_quotes(imports, world, actions);
                footer_bar(ui, p, imports, world, prices, figures, summary_width, false, actions);
            });
        }
        if with_preview {
            ui.ctx()
                .data_mut(|data| data.insert_temp(egui::Id::unique("import_preview_column"), right));
            column(ui, "import_preview_column", right, egui::Margin::ZERO, |ui| {
                preview_column::show(ui, p, imports, prefs, prices, actions);
            });
            // (its width is the settings' room while expanded: no grip)
            if expanded <= 0.0 {
                preview_edge(ui, p, full, queue_w, preview_w);
            }
        }
        // after the columns: it floats over the settings cards
        if let Some(id) = tried {
            let band = egui::Rect::from_min_max(egui::pos2(middle.left(), middle.bottom() - try_band::HEIGHT), middle.max);
            try_band::show(ui, p, imports, id, band, actions);
        }
        if imports.active.is_none() && imports.tab != Tab::Permissions {
            let beside = egui::Rect::from_min_max(egui::pos2(left.right(), full.top()), egui::pos2(full.right(), left.bottom()));
            empty_message(ui, p, imports, beside);
        }
        queue_edge(ui, p, full, left, queue_target, preview_w);
    });
    if imports.open && !open {
        imports.window_closed();
    }
    imports.open = open;
}

/// What the window says while nothing is chosen, once, centred in what the
/// queue leaves, whether the preview column shows or not (human request,
/// 2026-12-14: the queue, the settings and the preview each said it).
fn empty_message(ui: &mut egui::Ui, p: &Palette, imports: &Imports, rect: egui::Rect) {
    let nothing = imports.entries.iter().all(|e| !Imports::listed(e)) && imports.pending_files.is_none();
    let (title, body) = if nothing {
        (Some(aurora_i18n::tr!("import-empty-title")), aurora_i18n::tr!("import-empty-add"))
    } else if imports.visible_indices().is_empty() {
        (None, aurora_i18n::tr!("import-queue-empty"))
    } else {
        (None, aurora_i18n::tr!("import-empty"))
    };
    let width = (rect.width() - 48.0).clamp(160.0, 340.0);
    // centred on its height, measured the frame before (first frame: a guess)
    let key = egui::Id::unique("import_empty_message_height");
    let height = ui
        .data(|d| d.get_temp::<f32>(key))
        .unwrap_or(if title.is_some() { 90.0 } else { 20.0 });
    let top = rect.center().y - height / 2.0;
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("import_empty_message")
            .max_rect(egui::Rect::from_min_max(
                egui::pos2(rect.center().x - width / 2.0, top),
                egui::pos2(rect.center().x + width / 2.0, rect.bottom()),
            ))
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    child.spacing_mut().item_spacing.y = 8.0;
    if let Some(title) = title {
        widgets::glyph(&mut child, "file-upload-filled", p.violet_light, 32.0);
        child.label(RichText::new(title).size(15.0).strong().color(p.ink));
    }
    child.add(
        egui::Label::new(RichText::new(body).size(12.5).color(p.muted))
            .halign(egui::Align::Center)
            .wrap(),
    );
    let used = child.min_rect().height();
    if (used - height).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(key, used));
        ui.ctx().request_repaint();
    }
}

/// The settings column's scroll, moved by what a card asked to keep its
/// place (see [`hold_place`]).
const SETTINGS_HOLD: &str = "import_settings_hold";

/// Keeps a card of the settings column where it was on screen when a click
/// in it changes the height of what sits above it (the checks card gaining
/// or losing a tip, the Land impact card its "before your changes" line):
/// the column scrolls by the difference, in a pass that is never shown
/// (human request, 2026-11-30). `top` is the card's top this pass,
/// `pressed` whether a click in it changed something. A column scrolled to
/// its top cannot go higher: what is left of the difference shows.
pub(super) fn hold_place(ui: &egui::Ui, key: egui::Id, top: f32, pressed: bool) {
    if let Some(was) = ui.data(|data| data.get_temp::<f32>(key)) {
        ui.data_mut(|data| data.remove::<f32>(key));
        let moved = was - top;
        if moved.abs() > 0.5 && !pressed {
            ui.data_mut(|data| *data.get_temp_mut_or_default::<f32>(egui::Id::unique(SETTINGS_HOLD)) += moved);
            ui.ctx().request_discard("an import card keeps its place");
            return;
        }
    }
    if pressed {
        ui.data_mut(|data| data.insert_temp(key, top));
    }
}

/// The three figures of an entry: what matters most for its type.
pub(super) fn figures(imports: &Imports, entry: &Entry, prices: &Prices) -> [(String, String, bool); 3] {
    let fee = |cost: Option<i32>| match cost {
        Some(0) => (aurora_i18n::tr!("import-free").to_owned(), false),
        Some(cost) => (format!("L$ {cost}"), false),
        None => (aurora_i18n::tr!("import-not-calculated").to_owned(), true),
    };
    let cost = imports.entry_cost(entry, prices);
    let options = imports.options(entry);
    let (fee_text, fee_muted) = fee(cost);
    let fee_label = aurora_i18n::tr!("import-figure-fee").to_owned();
    match &entry.source {
        Some(Source::Mesh(draft)) => {
            // the Land impact card's figure: `resource_cost`, or the
            // heaviest weight when an answer leaves it out; an answer
            // without the weights leaves it not calculated (the fee stays)
            let impact = draft
                .quote
                .as_ref()
                .and_then(|quote| crate::imports::land_impact::Weights::from_quote(&quote.data))
                .map(|weights| (aurora_i18n::number(weights.land_impact, 1), false))
                .unwrap_or_else(|| (aurora_i18n::tr!("import-not-calculated").to_owned(), true));
            let triangles: usize = draft.scene.models.iter().map(|m| m.triangles()).sum();
            [
                (impact.0, aurora_i18n::tr!("import-land-impact").to_owned(), impact.1),
                (fee_text, fee_label, fee_muted),
                (
                    aurora_i18n::number(triangles as f64, 0),
                    aurora_i18n::tr!("import-figure-triangles").to_owned(),
                    false,
                ),
            ]
        }
        Some(Source::Texture(image) | Source::Stored(image, _)) => {
            let (w, h) = import_texture::dimensions(image.width, image.height, options);
            let alpha = if image.components < 4 {
                aurora_i18n::tr!("import-figure-alpha-none")
            } else if entry.empty_alpha {
                aurora_i18n::tr!("import-figure-alpha-opaque")
            } else {
                aurora_i18n::tr!("import-figure-alpha-used")
            };
            [
                (format!("{w} × {h}"), aurora_i18n::tr!("import-figure-uploads-as").to_owned(), false),
                (fee_text, fee_label, fee_muted),
                (alpha.to_owned(), aurora_i18n::tr!("import-figure-alpha").to_owned(), false),
            ]
        }
        Some(Source::Material { value, images }) => [
            (
                crate::imports::maps::assigned(value, images).to_string(),
                aurora_i18n::tr!("import-figure-maps").to_owned(),
                false,
            ),
            (fee_text, fee_label, fee_muted),
            (
                alpha_name(value.alpha_mode).to_owned(),
                aurora_i18n::tr!("import-figure-transparency").to_owned(),
                false,
            ),
        ],
        // the length kept, how Second Life plays it, and the fee (round 12)
        Some(Source::Sound(sound)) => [
            (
                format!("{} s", aurora_i18n::number(f64::from(entry.sound.options.duration(sound)), 2)),
                aurora_i18n::tr!("import-figure-length").to_owned(),
                false,
            ),
            (
                aurora_i18n::tr!("import-figure-mono").to_owned(),
                aurora_i18n::tr!("import-figure-in-second-life").to_owned(),
                false,
            ),
            (fee_text, fee_label, fee_muted),
        ],
        Some(Source::Animation { animation, .. }) => [
            (
                format!("{:.1} s", animation.duration),
                aurora_i18n::tr!("import-figure-length").to_owned(),
                false,
            ),
            (fee_text, fee_label, fee_muted),
            (
                animation.base_priority.to_string(),
                aurora_i18n::tr!("import-figure-priority").to_owned(),
                false,
            ),
        ],
        None => [
            (String::new(), String::new(), true),
            (fee_text, fee_label, fee_muted),
            (String::new(), String::new(), true),
        ],
    }
}

/// The checks card's state a demo capture asks for (`AURORA_DEMO_IMPORT_CHECKS`,
/// docs/TESTING.md): `answered` fixes the open tips once, `analyzing` shows
/// the shape as still being checked.
pub(super) fn demo_checks(imports: &Imports) -> Option<String> {
    imports
        .demo_started
        .then(|| std::env::var("AURORA_DEMO_IMPORT_CHECKS").ok())
        .flatten()
        .map(|mode| mode.trim().to_owned())
}

/// Where the entry goes (human request, 2026-12-05, mockup G): its name in a
/// large field whose ring fills toward the 63 character limit; the folder as
/// a path bar, each part opening the folders beside it and + those inside it,
/// where a new folder is only planned (marked NEW, made when it goes up, as
/// the loose files' folder of `folders::SourceRoots`); the description folded
/// until asked for; then what the next owner may do as three tiles, the line
/// their inventory will show and one sentence. The folders and the rights are
/// the same as before (folders, permissions): only their face is new.
fn destination(
    ui: &mut egui::Ui,
    p: &Palette,
    imports: &mut Imports,
    prefs: &mut Preferences,
    world: &crate::world::World,
    inventory_prefs: &crate::ui::inventory::InventoryPreferences,
    busy: bool,
) {
    let Some(index) = imports.active.and_then(|id| imports.entries.iter().position(|e| e.id == id)) else {
        return;
    };
    // a local preview goes nowhere: "Add to the upload" makes its draft
    if imports.entries[index].local {
        return;
    }
    let entry = &imports.entries[index];
    let kind = entry.source.as_ref().map(Source::kind);
    let icon = type_icon(entry);
    let id = entry.id;
    let loose = entry.source_folders.is_empty();
    let editable = !busy && matches!(entry.status, Status::Ready);
    let crumbs = crumbs(imports, entry, &world.inventory);
    // the name and the description go into the upload: a change retires a
    // mesh's quote, as the details column does for its own settings
    let words = (entry.name.clone(), entry.description.clone());
    let open_id = ui.make_persistent_id("import_inventory_open");
    let mut open = ui.data_mut(|data| data.get_persisted::<bool>(open_id)).unwrap_or(true);
    egui::Frame::new()
        .fill(crate::imports::ui::type_cards::card_face(p))
        .stroke(crate::imports::ui::type_cards::card_stroke(p))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // the shared header (coherence mockup, board 3): its title, the
            // folder it lands in, the chevron at the right end; the name
            // under it stays to edit while the card is folded (human
            // request, 2026-12-06)
            let path = crumbs.iter().map(|crumb| crumb.name.as_str()).collect::<Vec<_>>().join(" › ");
            let header = super::type_cards::card_header(ui, p, aurora_i18n::tr!("import-in-inventory"), &path, None, None, Some(open));
            if header.clicked() {
                open = !open;
                ui.data_mut(|data| data.insert_persisted(open_id, open));
            }
            ui.add_space(6.0);
            if let Some(entry) = imports.entries.get_mut(index) {
                ui.add_enabled_ui(editable, |ui| name_field(ui, p, icon, &mut entry.name));
            }
            super::type_cards::reveal(ui, open_id.with("body"), open, |ui| {
                ui.add_space(4.0);
                folder_bar(ui, p, imports, prefs, world, inventory_prefs, &crumbs, loose, busy);
                ui.add_space(12.0);
                if let Some(entry) = imports.entries.get_mut(index) {
                    description(ui, p, &mut entry.description, id, editable);
                }
                if let Some(kind) = kind.filter(|_| !busy) {
                    ui.add_space(14.0);
                    let name = imports.entries.get(index).map(|e| e.name.clone()).unwrap_or_default();
                    next_owner(ui, p, prefs, kind, icon, &name);
                }
            });
        });
    ui.add_space(8.0);
    if let Some(entry) = imports.entries.get_mut(index)
        && words != (entry.name.clone(), entry.description.clone())
    {
        if let Some(Source::Mesh(draft)) = &mut entry.source {
            draft.invalidate_quote();
        }
        entry.preview_generation += 1;
    }
}

/// The longest inventory name (LLInventoryItem's 63 bytes, as the field has
/// always cut it).
const NAME_LIMIT: usize = 63;
/// The name, after the type's icon: nothing beside it (human request,
/// 2026-12-05); the field stops at the limit by itself. A shade lighter
/// than the other fields (human request, 2026-12-06): it heads the card.
fn name_field(ui: &mut egui::Ui, p: &Palette, icon: &str, name: &mut String) {
    egui::Frame::new()
        .fill(p.bar)
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(12, 0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(36.0);
            ui.horizontal_centered(|ui| {
                let (badge, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                paint_icon(ui, icon, badge, p.violet_light);
                ui.add_space(2.0);
                let width = ui.available_width().max(40.0);
                crate::ui::widgets::restricted_text_field(ui, true, name, crate::ui::widgets::TextPolicy::PrintableNoPipe, |b, _| {
                    egui::TextEdit::singleline(b)
                        .font(egui::FontId::proportional(14.0))
                        .frame(egui::Frame::NONE)
                        .desired_width(width)
                        .char_limit(NAME_LIMIT)
                })
                .on_hover_text(aurora_i18n::tr!("import-name-help"));
            });
        });
}

/// One part of the path bar: a folder that exists (with its id), or one the
/// upload will make (NEW).
struct Crumb {
    id: Option<Uuid>,
    name: String,
    new: bool,
    /// One of the folders the upload path plans under the destination (an
    /// existing one when it is already there): not a destination to choose
    /// from, since the planned path follows it.
    planned: bool,
}

impl Crumb {
    /// The folder a click on it chooses among its neighbours: an existing
    /// one that is not planned.
    fn choosable(&self) -> Option<Uuid> {
        self.id.filter(|_| !self.planned)
    }
}

/// The folders the entry lands in, from the top of the inventory down: the
/// existing ones, then those its upload path plans under the destination. A
/// pinned entry (`imports::pinned`) follows no plan: its own folder's path.
fn crumbs(imports: &Imports, entry: &Entry, inventory: &crate::world::inventory::Inventory) -> Vec<Crumb> {
    let (base, planned) = if imports.folders.active() && !imports.is_pinned(entry) {
        (imports.folders.destination, entry.upload_path.clone().unwrap_or_default())
    } else {
        (entry.folder, Vec::new())
    };
    let mut crumbs: Vec<Crumb> = crate::world::inventory::actions::ancestors(inventory, base)
        .filter(|id| inventory.folders.contains_key(id))
        .map(|id| Crumb {
            id: Some(id),
            name: crate::ui::inventory::folder_name(inventory, id),
            new: false,
            planned: false,
        })
        .collect();
    crumbs.reverse();
    for depth in 0..planned.len() {
        let id = imports.folders.resolved(&planned[..=depth], inventory);
        crumbs.push(Crumb {
            id,
            name: planned[depth].clone(),
            new: id.is_none(),
            planned: true,
        });
    }
    crumbs
}

/// The folders an upload may go into, under `parent`, in the inventory's
/// own order.
fn child_folders(ctx: &egui::Context, inventory: &crate::world::inventory::Inventory, parent: Uuid) -> Vec<Uuid> {
    let order = crate::ui::inventory::view::picker_order(ctx, inventory);
    order
        .children(parent)
        .iter()
        .copied()
        .filter(|id| {
            inventory
                .folders
                .get(id)
                .is_some_and(|folder| folder.info.parent == parent && !folder.library)
                && crate::world::inventory::actions::destination(inventory, *id)
        })
        .collect()
}

/// The path bar shows at most this many parts, the first ones folded into "…".
const CRUMBS_SHOWN: usize = 4;

/// The folder line: "Folder" with the default's note or the way back to
/// it, the path bar, and for files from folders how they are arranged.
#[allow(clippy::too_many_arguments)]
fn folder_bar(
    ui: &mut egui::Ui,
    p: &Palette,
    imports: &mut Imports,
    prefs: &mut Preferences,
    world: &crate::world::World,
    inventory_prefs: &crate::ui::inventory::InventoryPreferences,
    crumbs: &[Crumb],
    loose: bool,
    busy: bool,
) {
    let inventory = &world.inventory;
    let mut chosen: Option<Uuid> = None;
    let mut make_in: Option<Uuid> = None;
    let mut planned_name: Option<Option<String>> = None;
    ui.horizontal(|ui| {
        ui.label(RichText::new(aurora_i18n::tr!("import-dest-folder")).size(12.0).color(p.muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if prefs.use_default_folders {
                ui.label(RichText::new(aurora_i18n::tr!("import-dest-default")).small().color(p.violet_light));
            } else if action_button_if(
                ui,
                p,
                "arrow-back-up",
                aurora_i18n::tr!("import-dest-back-default"),
                ActionKind::Flat,
                Vec2::new(0.0, 22.0),
                !busy,
            )
            .clicked()
            {
                prefs.use_default_folders = true;
            }
        });
    });
    ui.add_space(2.0);
    let shown = crumbs.len().min(CRUMBS_SHOWN);
    let tail = &crumbs[crumbs.len() - shown..];
    // the deepest folder that can be chosen: + opens the folders inside it
    // (a planned folder is not one: the planned path would be added under
    // the folder chosen in it)
    let deepest = crumbs.iter().rev().find_map(Crumb::choosable);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(2.0, 4.0);
        if crumbs.len() > shown {
            ui.label(RichText::new("…").color(p.muted));
            chevron(ui, p);
        }
        for (index, crumb) in tail.iter().enumerate() {
            if index > 0 {
                chevron(ui, p);
            }
            let last = index + 1 == tail.len();
            ui.push_id(("crumb", index), |ui| {
                let planned_loose = crumb.new && loose && imports.folders.roots.loose.as_deref() == Some(crumb.name.as_str());
                let response = crumb_button(
                    ui,
                    p,
                    Some(&crumb.name),
                    crumb.new,
                    last,
                    !busy && (crumb.choosable().is_some() || planned_loose),
                );
                if crumb.new {
                    response.clone().on_hover_text(aurora_i18n::tr!("import-dest-new", count = 1));
                }
                if let Some(id) = crumb.choosable() {
                    // the folders beside it; the top of the inventory lists its own
                    let parent = inventory
                        .folders
                        .get(&id)
                        .map(|folder| folder.info.parent)
                        .filter(|parent| inventory.folders.contains_key(parent))
                        .unwrap_or(id);
                    if index == 0 && imports.demo_mode == "destination" {
                        demo_open(ui, &response);
                    }
                    crate::ui::menu::dropdown(&response, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                        ui.set_min_width(220.0);
                        let title = crate::ui::inventory::folder_name(inventory, parent);
                        crate::ui::menu::heading(ui, p, &aurora_i18n::tr!("import-dest-in", folder = title));
                        for child in child_folders(ui.ctx(), inventory, parent) {
                            let name = crate::ui::inventory::folder_name(inventory, child);
                            // the checked one changes nothing: the
                            // destination stays, planned folders included
                            if crate::ui::menu::check(ui, p, "folder-filled", &name, child == id, true) && child != id {
                                chosen = Some(child);
                            }
                        }
                    });
                } else if planned_loose {
                    planned_menu(p, &response, &crumb.name, &mut planned_name);
                }
            });
        }
        if let Some(deepest) = deepest {
            chevron(ui, p);
            let inside = child_folders(ui.ctx(), inventory, deepest);
            let label = if inside.is_empty() {
                aurora_i18n::tr!("import-dest-new-folder")
            } else {
                aurora_i18n::tr!("import-dest-into")
            };
            let response = crumb_button(ui, p, None, false, false, !busy).on_hover_text(label);
            crate::ui::menu::dropdown(&response, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                ui.set_min_width(220.0);
                let title = crate::ui::inventory::folder_name(inventory, deepest);
                crate::ui::menu::heading(ui, p, &aurora_i18n::tr!("import-dest-inside", folder = title));
                for child in inside {
                    let name = crate::ui::inventory::folder_name(inventory, child);
                    if crate::ui::menu::item(ui, p, "folder-filled", &name) {
                        chosen = Some(child);
                    }
                }
                // files from a folder are wrapped in their own: a new one
                // here is for loose files
                if loose && crate::ui::menu::item(ui, p, "folder-plus", aurora_i18n::tr!("import-dest-new-folder-here")) {
                    make_in = Some(deepest);
                }
            });
        }
    });
    if let Some(folder) = chosen.or(make_in) {
        prefs.use_default_folders = false;
        prefs.batch_folder = folder;
    }
    if make_in.is_some() {
        imports.set_loose_folder(Some(aurora_i18n::tr!("import-dest-new-folder-name")));
    }
    if let Some(name) = planned_name {
        imports.set_loose_folder(name.as_deref());
    }
    if !prefs.use_default_folders {
        arrangement(ui, p, imports, prefs, busy);
    }
    imports.sync_destinations(prefs, world, inventory_prefs);
}

/// The small arrow between two parts of the path bar.
fn chevron(ui: &mut egui::Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(12.0, 30.0), egui::Sense::hover());
    paint_icon(
        ui,
        "chevron-right",
        egui::Rect::from_center_size(rect.center(), Vec2::splat(12.0)),
        p.muted_dim,
    );
}

/// One part of the path bar: a folder's name with its menu's chevron (the
/// last one in bold), or with no name the + at its end.
fn crumb_button(ui: &mut egui::Ui, p: &Palette, name: Option<&str>, new: bool, last: bool, enabled: bool) -> egui::Response {
    let font = egui::FontId::proportional(13.0);
    let ink = if last || (name.is_none() && enabled) { p.ink } else { p.muted };
    let galley = name.map(|name| {
        let format = if last {
            crate::ui::widgets::bold_format(ui, font.clone(), ink)
        } else {
            egui::TextFormat::simple(font.clone(), ink)
        };
        let mut job = egui::text::LayoutJob::default();
        job.append(name, 0.0, format);
        ui.painter().layout_job(job)
    });
    let tag = new.then(|| {
        ui.painter().layout_no_wrap(
            aurora_i18n::tr!("import-dest-new-tag").to_owned(),
            egui::FontId::proportional(9.5),
            p.violet_pale,
        )
    });
    let pad = 8.0;
    let icon = 15.0;
    let mut width = pad + icon + pad;
    if let Some(galley) = &galley {
        width += 6.0 + galley.size().x + 6.0 + 10.0 - pad;
    }
    if let Some(tag) = &tag {
        width += tag.size().x + 10.0 + 6.0;
    }
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(width, 30.0),
        if enabled { egui::Sense::click() } else { egui::Sense::hover() },
    );
    let radius = ui.visuals().widgets.inactive.corner_radius;
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    if open || (response.hovered() && enabled) {
        ui.painter().rect_filled(rect, radius, p.raised.lerp_to_gamma(p.ink, 0.08));
    } else if name.is_some() {
        ui.painter().rect_filled(rect, radius, p.raised);
    }
    let mut x = rect.left() + pad;
    let middle = rect.center().y;
    let glyph = if name.is_some() { "folder-filled" } else { "plus" };
    let glyph_ink = match (name.is_some(), last) {
        (true, true) => p.violet_light,
        (true, false) => p.muted_dim,
        (false, _) => p.muted,
    };
    paint_icon(
        ui,
        glyph,
        egui::Rect::from_min_size(egui::pos2(x, middle - icon * 0.5), Vec2::splat(icon)),
        glyph_ink,
    );
    x += icon + 6.0;
    if let Some(galley) = galley {
        let size = galley.size();
        ui.painter().galley(egui::pos2(x, middle - size.y * 0.5), galley, ink);
        x += size.x + 6.0;
    }
    if let Some(tag) = tag {
        let size = tag.size();
        let pill = egui::Rect::from_min_size(egui::pos2(x, middle - size.y * 0.5 - 2.0), size + Vec2::new(10.0, 4.0));
        ui.painter().rect_filled(pill, radius, p.violet.gamma_multiply(0.35));
        ui.painter().galley(pill.center() - size * 0.5, tag, p.violet_pale);
        x = pill.right() + 6.0;
    }
    if name.is_some() && enabled {
        paint_icon(
            ui,
            "chevron-down",
            egui::Rect::from_min_size(egui::pos2(x, middle - 5.0), Vec2::splat(10.0)),
            p.muted_dim,
        );
    }
    response
}

/// The menu of the folder the upload will make for loose files: its name,
/// edited in place, or not making it at all. `planned` becomes
/// `Some(Some(name))` for a new name and `Some(None)` to drop the folder.
fn planned_menu(p: &Palette, response: &egui::Response, name: &str, planned: &mut Option<Option<String>>) {
    let buffer_key = response.id.with("name");
    crate::ui::menu::dropdown(response, p, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        ui.set_min_width(240.0);
        crate::ui::menu::heading(ui, p, aurora_i18n::tr!("import-dest-new-folder-heading"));
        let mut buffer = ui
            .data(|data| data.get_temp::<String>(buffer_key))
            .unwrap_or_else(|| name.to_owned());
        let edit = egui::Frame::new()
            .fill(p.field)
            .corner_radius(ui.visuals().widgets.inactive.corner_radius)
            .inner_margin(egui::Margin::symmetric(8, 5))
            .show(ui, |ui| {
                crate::ui::widgets::restricted_text_field(
                    ui,
                    true,
                    &mut buffer,
                    crate::ui::widgets::TextPolicy::PrintableNoPipe,
                    |b, ui| {
                        egui::TextEdit::singleline(b)
                            .frame(egui::Frame::NONE)
                            .desired_width(ui.available_width())
                            .char_limit(NAME_LIMIT)
                    },
                )
            })
            .inner;
        let commit = edit.lost_focus() && !buffer.trim().is_empty() && buffer.trim() != name;
        ui.data_mut(|data| data.insert_temp(buffer_key, buffer.clone()));
        if commit {
            *planned = Some(Some(buffer.trim().to_owned()));
            ui.data_mut(|data| data.remove::<String>(buffer_key));
        }
        ui.add_space(4.0);
        if crate::ui::menu::item(ui, p, "x", aurora_i18n::tr!("import-dest-new-folder-drop")) {
            *planned = Some(None);
            ui.data_mut(|data| data.remove::<String>(buffer_key));
        }
    });
}

/// For the demo captures: the menu of the first part opens by itself once.
fn demo_open(ui: &egui::Ui, response: &egui::Response) {
    let once = egui::Id::unique("import_destination_demo_opened");
    if !ui.data(|data| data.get_temp::<bool>(once).unwrap_or(false)) {
        ui.data_mut(|data| data.insert_temp(once, true));
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(response));
    }
}

/// How the files are arranged in the chosen folder: files from folders get
/// their own folder's name and Structure, loose files the folder they may
/// be gathered in (Create folder), each only when the queue has such files.
fn arrangement(ui: &mut egui::Ui, p: &Palette, imports: &mut Imports, prefs: &mut Preferences, busy: bool) {
    let from_disk = !imports.source_roots().is_empty();
    if !from_disk && !source_root::has_loose(imports) {
        return;
    }
    let layout = prefs.folder_layout.unwrap_or(folders::Layout::Flat);
    let mut selected_layout = layout;
    ui.add_space(8.0);
    ui.add_enabled_ui(!busy, |ui| {
        source_root::show(ui, p, imports, prefs);
        if !from_disk {
            return;
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(aurora_i18n::tr!("import-folders-arrange")).size(12.0).color(p.muted));
            let layouts = [folders::Layout::Mirror, folders::Layout::Type, folders::Layout::Flat];
            let mut index = layouts.iter().position(|l| *l == selected_layout).unwrap_or(0);
            let labels = layouts.map(|l| (layout_label(l), false));
            if widgets::segmented(ui, p, &mut index, &labels) {
                selected_layout = layouts[index];
            }
        });
    });
    if from_disk && (selected_layout != layout || prefs.folder_layout.is_none()) {
        prefs.folder_layout = Some(selected_layout);
    }
}

/// The description: "Add a description" until it is asked for or has text,
/// then its field with the count of its 127 characters.
fn description(ui: &mut egui::Ui, p: &Palette, text: &mut String, id: Uuid, editable: bool) {
    let open_key = egui::Id::unique(("import_description_open", id));
    let focus_key = egui::Id::unique(("import_description_focus", id));
    let open = !text.is_empty() || ui.data(|data| data.get_temp::<bool>(open_key)).unwrap_or(false);
    if !open {
        if action_button_if(
            ui,
            p,
            "plus",
            aurora_i18n::tr!("import-description-add"),
            ActionKind::Flat,
            Vec2::new(0.0, 24.0),
            editable,
        )
        .clicked()
        {
            ui.data_mut(|data| {
                data.insert_temp(open_key, true);
                data.insert_temp(focus_key, true);
            });
        }
        return;
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new(aurora_i18n::tr!("import-description")).size(12.0).color(p.muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(format!("{} / 127", text.len())).size(12.0).color(p.muted_dim));
        });
    });
    ui.add_enabled_ui(editable, |ui| {
        egui::Frame::new()
            .fill(p.field)
            .corner_radius(ui.visuals().window_corner_radius)
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let response =
                    crate::ui::widgets::restricted_text_field(ui, true, text, crate::ui::widgets::TextPolicy::PrintableNoPipe, |b, ui| {
                        egui::TextEdit::singleline(b)
                            .hint_text(aurora_i18n::tr!("import-description-hint"))
                            .frame(egui::Frame::NONE)
                            .desired_width(ui.available_width())
                            .char_limit(127)
                    });
                if ui.data_mut(|data| data.remove_temp::<bool>(focus_key)).unwrap_or(false) {
                    response.request_focus();
                }
            });
    });
}

/// The height of a right's tile.
const RIGHT_TILE: f32 = 74.0;

/// What the next owner may do, for every upload of this type: a tile per
/// right, the line their inventory will show (the rights letters of
/// Aurora's inventory rows) and the same in one sentence.
fn next_owner(ui: &mut egui::Ui, p: &Palette, prefs: &mut Preferences, kind: Kind, icon: &str, name: &str) {
    let mut row = prefs.next_owner_for(kind);
    let before = row;
    ui.horizontal(|ui| {
        ui.label(RichText::new(aurora_i18n::tr!("import-next-owner")).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(egui::Label::new(RichText::new(rights_note(kind)).size(12.0).color(p.muted_dim)).truncate());
        });
    });
    ui.add_space(6.0);
    let gap = 8.0;
    let width = ((ui.available_width() - 2.0 * gap) / 3.0).floor();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        right_tile(
            ui,
            p,
            width,
            (
                "pencil-filled",
                aurora_i18n::tr!("common-modify"),
                aurora_i18n::tr!("import-right-modify-means"),
            ),
            &mut row.modify,
            false,
        );
        right_tile(
            ui,
            p,
            width,
            (
                "copy-filled",
                aurora_i18n::tr!("common-copy-2"),
                aurora_i18n::tr!("import-right-copy-means"),
            ),
            &mut row.copy,
            false,
        );
        // LLFloaterPermsDefault::onCommitCopy: no copy means transfer
        let transfer = right_tile(
            ui,
            p,
            width,
            (
                "arrows-exchange",
                aurora_i18n::tr!("common-transfer"),
                aurora_i18n::tr!("import-right-transfer-means"),
            ),
            &mut row.transfer,
            !before.copy,
        );
        if !before.copy {
            transfer.on_hover_text(aurora_i18n::tr!("import-transfer-forced"));
        }
    });
    if !row.copy {
        row.transfer = true;
    }
    ui.add_space(8.0);
    egui::Frame::new()
        .fill(p.field)
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(aurora_i18n::tr!("import-their-inventory"))
                        .size(12.0)
                        .color(p.muted_dim),
                );
                ui.add_space(4.0);
                let (glyph, _) = ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
                paint_icon(ui, icon, glyph, p.muted);
                let mut label = crate::ui::widgets::name_with_suffix(name, "", egui::FontId::proportional(13.0), p.ink);
                let mask = next_mask(row);
                crate::ui::inventory::permissions::Permissions::new(mask, mask).append_suffix(ui, &mut label, p);
                ui.add(egui::Label::new(label).truncate());
            });
        });
    ui.add_space(4.0);
    ui.label(RichText::new(rights_sentence(row)).size(12.0).color(p.muted));
    if row != before {
        prefs.permissions_by_type.set(kind, row);
    }
}

/// The permission bits of a next owner's rights.
fn next_mask(row: permissions::NextOwner) -> u32 {
    use aurora_net::build::perm;
    [(row.modify, perm::MODIFY), (row.copy, perm::COPY), (row.transfer, perm::TRANSFER)]
        .into_iter()
        .filter(|(on, _)| *on)
        .fold(0, |mask, (_, bit)| mask | bit)
}

/// The rights in one sentence: one per set the grid accepts (without copy,
/// transfer stays on).
fn rights_sentence(row: permissions::NextOwner) -> &'static str {
    match (row.modify, row.copy, row.transfer) {
        (true, true, true) => aurora_i18n::tr!("import-rights-sentence-all"),
        (true, true, false) => aurora_i18n::tr!("import-rights-sentence-copy-modify"),
        (false, true, false) => aurora_i18n::tr!("import-rights-sentence-copy"),
        (false, true, true) => aurora_i18n::tr!("import-rights-sentence-copy-transfer"),
        (true, false, _) => aurora_i18n::tr!("import-rights-sentence-modify-transfer"),
        (false, false, _) => aurora_i18n::tr!("import-rights-sentence-transfer"),
    }
}

/// One right as a tile: its icon, name and what it allows, lit with a check
/// when given, a lock when it cannot be taken away.
fn right_tile(
    ui: &mut egui::Ui,
    p: &Palette,
    width: f32,
    (icon, name, meaning): (&str, &str, &str),
    on: &mut bool,
    locked: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(width, RIGHT_TILE),
        if locked { egui::Sense::hover() } else { egui::Sense::click() },
    );
    if response.clicked() {
        *on = !*on;
    }
    let lit = *on;
    let hovered = response.hovered() && !locked;
    let radius = ui.visuals().window_corner_radius;
    let face = if lit {
        p.violet.gamma_multiply(if hovered { 0.24 } else { 0.16 })
    } else if hovered {
        p.raised.lerp_to_gamma(p.ink, 0.08)
    } else {
        p.raised
    };
    let painter = ui.painter();
    painter.rect_filled(rect, radius, face);
    if lit {
        painter.rect_stroke(
            rect,
            radius,
            crate::ui::widgets::border_stroke(p, egui::Stroke::new(1.0, p.violet_light.gamma_multiply(0.5))),
            egui::StrokeKind::Inside,
        );
    }
    let left = rect.left() + 10.0;
    paint_icon(
        ui,
        icon,
        egui::Rect::from_min_size(egui::pos2(left, rect.top() + 10.0), Vec2::splat(18.0)),
        if lit { p.violet_pale } else { p.muted_dim },
    );
    let room = rect.width() - 20.0;
    let title = ui.painter().layout(
        name.to_owned(),
        egui::FontId::new(13.0, crate::ui::fonts::semibold(ui.ctx())),
        if lit { p.ink } else { p.muted },
        room,
    );
    ui.painter().galley(egui::pos2(left, rect.top() + 34.0), title, p.ink);
    let line = ui
        .painter()
        .layout(meaning.to_owned(), egui::FontId::proportional(11.0), p.muted, room);
    ui.painter().galley(egui::pos2(left, rect.top() + 52.0), line, p.muted);
    let badge = egui::Rect::from_min_size(egui::pos2(rect.right() - 27.0, rect.top() + 9.0), Vec2::splat(18.0));
    if lit && !locked {
        ui.painter()
            .rect_filled(badge, ui.visuals().widgets.inactive.corner_radius, p.violet);
        paint_icon(ui, "check", badge.shrink(3.0), p.on_accent);
    } else if locked {
        ui.painter()
            .rect_filled(badge, ui.visuals().widgets.inactive.corner_radius, p.field);
        paint_icon(ui, "lock-filled", badge.shrink(4.0), p.muted);
    }
    response
}

/// The room left of the Options button's word, its gear in it, and right of it.
pub(super) const OPTIONS_LEFT: f32 = 36.5;
pub(super) const OPTIONS_RIGHT: f32 = 10.0;

/// The Options button in a short row: its word whole in this language and
/// letter size, the rest left to the message and the price.
pub(super) fn options_width(ui: &egui::Ui, word: &str) -> f32 {
    let font = egui::FontId::proportional(13.0);
    let word = ui.painter().layout_no_wrap(word.to_owned(), font, egui::Color32::PLACEHOLDER);
    (OPTIONS_LEFT + word.size().x + OPTIONS_RIGHT + 1.0)
        .ceil()
        .clamp(COMPOSITION, COMPOSITION_MOST)
}

/// Options, at the foot of the queue (human request, round 14 grid test:
/// moved from the title bar's gear, kept plain): the gear and its name, the
/// face on hover; lit while the options are open, and a press goes back to
/// the list.
fn options_button(ui: &mut egui::Ui, p: &Palette, imports: &mut Imports, width: f32) {
    let open = imports.tab == Tab::Permissions;
    let height = 34.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::click());
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique("import_options_button"), rect));
    let response = response.on_hover_text(if open {
        aurora_i18n::tr!("import-defaults-back")
    } else {
        aurora_i18n::tr!("import-defaults-open")
    });
    let hovered = response.hovered();
    let radius = ui.visuals().window_corner_radius;
    // nothing at rest, the gear and the word alone (human request, round 14
    // grid test: a face, then an outline, were too much); the face on
    // hover, the violet tint while the options are open
    let face = match (open, hovered) {
        (true, false) => Some(p.bar.lerp_to_gamma(p.violet, 0.16)),
        (true, true) => Some(p.bar.lerp_to_gamma(p.violet, 0.24)),
        (false, true) => Some(ui.visuals().widgets.hovered.weak_bg_fill),
        (false, false) => None,
    };
    if let Some(face) = face {
        ui.painter().rect_filled(rect, radius, face);
    }
    let gear = egui::Rect::from_center_size(egui::pos2(rect.left() + 20.0, rect.center().y), Vec2::splat(15.0));
    let gear_color = match (open, hovered) {
        (true, _) => p.violet_light,
        (false, true) => p.ink,
        (false, false) => p.muted,
    };
    paint_icon(ui, "settings-filled", gear, gear_color);
    let left = rect.left() + OPTIONS_LEFT;
    widgets::paint_elided(
        ui,
        aurora_i18n::tr!("import-options"),
        egui::pos2(left, rect.center().y),
        (rect.right() - OPTIONS_RIGHT - left).max(0.0),
        egui::FontId::proportional(13.0),
        p.ink,
    );
    if response.clicked() {
        imports.tab = if open { Tab::Batch } else { Tab::Permissions };
    }
}

/// Whose rights the tiles change: the type's, for every upload of it.
fn rights_note(kind: Kind) -> &'static str {
    match kind {
        Kind::Texture | Kind::Snapshot => aurora_i18n::tr!("import-rights-texture"),
        Kind::Sound => aurora_i18n::tr!("import-rights-sound"),
        Kind::Animation => aurora_i18n::tr!("import-rights-animation"),
        Kind::Mesh => aurora_i18n::tr!("import-rights-mesh"),
        Kind::Material => aurora_i18n::tr!("import-rights-material"),
    }
}

/// The upload defaults (the gear in the title bar): next-owner rights per
/// type, the payment line, in the settings column.
fn defaults_page(ui: &mut egui::Ui, p: &Palette, imports: &mut Imports, prefs: &mut Preferences, busy: bool) {
    ui.horizontal(|ui| {
        ui.set_min_height(32.0);
        ui.label(RichText::new(aurora_i18n::tr!("import-defaults-title")).size(16.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let back = widgets::action_button(
                ui,
                p,
                "arrow-left",
                aurora_i18n::tr!("import-defaults-back"),
                ActionKind::Flat,
                Vec2::new(0.0, 30.0),
            );
            if back.clicked() {
                imports.tab = Tab::Batch;
            }
        });
    });
    ui.add_space(6.0);
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("import_defaults")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_width((ui.available_width() - ui.spacing().item_spacing.x).max(0.0));
            permission_panel::page(ui, p, imports, prefs, busy);
        });
}

/// One column of the window, laid out in its own rect and cut at its edges,
/// so that a long name never widens the window (as the AO window's).
fn column(ui: &mut egui::Ui, salt: &str, rect: egui::Rect, margin: egui::Margin, body: impl FnOnce(&mut egui::Ui)) {
    let inner = rect - margin;
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(salt)
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    body(&mut child);
}

/// The preview's width while it was last shown, given back to the window
/// when it is hidden.
const PREVIEW_SHOWN_WIDTH: &str = "import_preview_shown_width";

/// The window's width follows the preview column: hidden on the Settings
/// page, the window narrows by the width it had; shown again, it widens by
/// the width it is given back.
fn preview_room(ctx: &egui::Context, with_preview: bool) {
    let key = egui::Id::unique("import_preview_was_shown");
    let was = ctx.data(|d| d.get_temp::<bool>(key));
    ctx.data_mut(|d| d.insert_temp(key, with_preview));
    if was.is_none_or(|was| was == with_preview) {
        return;
    }
    let Some(size) = widgets::floater_expanded_size(ctx, WINDOW) else {
        return;
    };
    let saved = ctx.data_mut(|d| d.get_persisted::<f32>(egui::Id::unique(PREVIEW_WIDTH)));
    let room = if with_preview {
        saved.unwrap_or(PREVIEW).max(PREVIEW_LEAST)
    } else {
        ctx.data(|d| d.get_temp::<f32>(egui::Id::unique(PREVIEW_SHOWN_WIDTH)))
            .or(saved)
            .unwrap_or(PREVIEW)
    };
    let width = if with_preview { size.x + room } else { size.x - room };
    widgets::size_floater(ctx, WINDOW, Vec2::new(width.max(MIN_SIZE.x - PREVIEW_LEAST), size.y));
}

/// The preview column's width: the one dragged at its left edge (kept with
/// the window's layout), narrowed with the window but never folded away.
fn preview_width(ui: &egui::Ui, full: egui::Rect, queue: f32) -> f32 {
    let most = (full.width() - queue - MIDDLE_LEAST).max(PREVIEW_LEAST);
    // demo captures of a narrow preview (docs/TESTING.md)
    let demo = std::env::var("AURORA_DEMO_IMPORT_PREVIEW").ok().and_then(|w| w.parse::<f32>().ok());
    let saved = demo.or_else(|| ui.data_mut(|d| d.get_persisted::<f32>(egui::Id::unique(PREVIEW_WIDTH))));
    saved.unwrap_or(PREVIEW).clamp(PREVIEW_LEAST, most)
}

/// The grip on the preview's left edge: a drag widens or narrows the
/// preview, a double-click goes back to its default width.
fn preview_edge(ui: &mut egui::Ui, p: &Palette, full: egui::Rect, queue: f32, width: f32) {
    let id = egui::Id::unique(PREVIEW_WIDTH);
    let most = (full.width() - queue - MIDDLE_LEAST).max(PREVIEW_LEAST);
    let x = full.right() - width;
    let edge = egui::Rect::from_center_size(egui::pos2(x, full.center().y), Vec2::new(HANDLE, full.height()));
    let response = ui
        .interact(edge, id, egui::Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    if response.double_clicked() {
        ui.data_mut(|d| d.remove::<f32>(id));
    } else if response.dragged() && response.drag_delta().x != 0.0 {
        let width = (width - response.drag_delta().x).clamp(PREVIEW_LEAST, most);
        ui.data_mut(|d| d.insert_persisted(id, width));
        ui.ctx().request_repaint();
    }
    // the AO window's grip: no line at rest, a violet one brightest under
    // the pointer while it is hovered or dragged
    let lit = ui.ctx().animate_bool(id.with("lit"), response.hovered() || response.dragged());
    if lit > 0.0 {
        let pointer = response.hover_pos().or(response.interact_pointer_pos()).map(|at| at.y);
        let held = ui.data_mut(|d| {
            let held = d.get_temp_mut_or(id.with("y"), full.center().y);
            if let Some(y) = pointer {
                *held = y;
            }
            *held
        });
        crate::ui::ao::glow_line(ui, x, full.y_range(), held, p.violet_light.gamma_multiply(lit));
    }
}

/// The queue column's width: the one dragged at its right edge, or the
/// rail; never so wide that the middle loses its least.
fn queue_width(ui: &egui::Ui, full: egui::Rect, preview_least: f32) -> f32 {
    // demo captures of a narrow or folded queue (docs/TESTING.md)
    let demo = std::env::var("AURORA_DEMO_IMPORT_QUEUE").ok().and_then(|w| w.parse::<f32>().ok());
    let saved = demo.or_else(|| ui.data_mut(|d| d.get_persisted::<f32>(egui::Id::unique(QUEUE_WIDTH))));
    let width = saved.unwrap_or(QUEUE);
    if width <= QUEUE_RAIL {
        return QUEUE_RAIL;
    }
    let most = (full.width() - preview_least - MIDDLE_LEAST).clamp(QUEUE_LEAST, QUEUE_MOST);
    width.clamp(QUEUE_LEAST, most)
}

/// How long the queue takes to fold to its rail or to open from it.
const QUEUE_SLIDE: f64 = 0.16;

/// The queue's width on screen and its content's opacity: the dragged width
/// at once, but a fold to the rail or an unfold from it slides there, eased,
/// with the new layout fading in, instead of jumping (human request,
/// 2026-12-04).
fn queue_slide(ui: &egui::Ui, target: f32) -> (f32, f32) {
    #[derive(Clone, Copy)]
    struct Slide {
        from: f32,
        target: f32,
        since: f64,
        shown: f32,
    }
    let id = egui::Id::unique("import_queue_slide");
    let now = ui.input(|i| i.time);
    let rail = |w: f32| w <= QUEUE_RAIL;
    let mut slide = ui.data(|d| d.get_temp::<Slide>(id)).unwrap_or(Slide {
        from: target,
        target,
        since: now - QUEUE_SLIDE,
        shown: target,
    });
    if rail(slide.target) != rail(target) {
        slide = Slide {
            from: slide.shown,
            target,
            since: now,
            shown: slide.shown,
        };
    } else {
        slide.target = target;
    }
    let t = (((now - slide.since) / QUEUE_SLIDE) as f32).clamp(0.0, 1.0);
    // ease out: quick at first, settling softly
    let eased = 1.0 - (1.0 - t).powi(3);
    slide.shown = if t >= 1.0 {
        target
    } else {
        slide.from + (target - slide.from) * eased
    };
    ui.data_mut(|d| d.insert_temp(id, slide));
    if t < 1.0 {
        ui.ctx().request_repaint();
    }
    (slide.shown, 0.6 + 0.4 * eased)
}

/// How far the preview has expanded, from 0 (the settings beside it) to 1
/// (the settings set aside), easing both ways; at once with Reduce
/// animations (`theme::apply_motion` sets the style's animation time to 0).
fn expand_amount(ui: &egui::Ui, expanded: bool) -> f32 {
    let time = if ui.style().animation_time > 0.0 { EXPAND_TIME } else { 0.0 };
    let t = ui
        .ctx()
        .animate_bool_with_time(egui::Id::unique("import_preview_expand"), expanded, time);
    t * t * (3.0 - 2.0 * t)
}

/// Where a drag of the queue's edge to `wanted` settles: the rail below half
/// way to the least width, else between the least and the most.
fn queue_snap(wanted: f32, most: f32) -> f32 {
    if wanted < (QUEUE_RAIL + QUEUE_LEAST) * 0.5 {
        QUEUE_RAIL
    } else {
        wanted.clamp(QUEUE_LEAST, most)
    }
}

/// The grip on the queue's right edge, as the preview's: a drag widens,
/// narrows or folds the queue to its rail, a double-click goes back to its
/// default width. The footer under it follows.
fn queue_edge(ui: &mut egui::Ui, p: &Palette, full: egui::Rect, left: egui::Rect, width: f32, preview: f32) {
    let id = egui::Id::unique(QUEUE_WIDTH);
    let most = (full.width() - preview - MIDDLE_LEAST).clamp(QUEUE_LEAST, QUEUE_MOST);
    let x = left.right();
    let edge = egui::Rect::from_center_size(egui::pos2(x, left.center().y), Vec2::new(HANDLE, left.height()));
    let response = ui
        .interact(edge, id.with("grip"), egui::Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    if response.double_clicked() {
        ui.data_mut(|d| d.remove::<f32>(id));
    } else if response.dragged() {
        // read before the context's data lock: `drag_delta` takes the
        // context's input, and inside `data_mut` that is a deadlock
        let delta = response.drag_delta().x;
        let started = response.drag_started();
        // the pointer's own place, kept from the drag's start (the first
        // move included), so a fold and an unfold follow the hand
        let wanted = ui.data_mut(|d| {
            let wanted = d.get_temp_mut_or(id.with("drag"), width);
            if started {
                *wanted = width;
            }
            *wanted += delta;
            *wanted
        });
        let snapped = queue_snap(wanted, most);
        // held at its limits: no give past them (human request, 2026-12-04)
        ui.data_mut(|d| d.insert_persisted(id, snapped));
        ui.ctx().request_repaint();
    }
    #[cfg(test)]
    ui.data_mut(|d| d.insert_temp(egui::Id::unique("import_queue_edge"), egui::pos2(x, left.center().y)));
    let lit = ui.ctx().animate_bool(id.with("lit"), response.hovered() || response.dragged());
    if lit > 0.0 {
        let pointer = response.hover_pos().or(response.interact_pointer_pos()).map(|at| at.y);
        let held = ui.data_mut(|d| {
            let held = d.get_temp_mut_or(id.with("y"), left.center().y);
            if let Some(y) = pointer {
                *held = y;
            }
            *held
        });
        crate::ui::ao::glow_line(ui, x, left.y_range(), held, p.violet_light.gamma_multiply(lit));
    }
}

// ---------------------------------------------------------------- queue --

/// A group of the queue: the objects live from Blender, a kit (the files of
/// one folder), or the single files.
struct Group {
    label: String,
    extra: String,
    live: bool,
    kit: bool,
    /// The local previews of their own: shown in this viewer, not uploaded.
    local: bool,
    rows: Vec<usize>,
    /// The objects LiveMesh streams that no row holds yet (indices into
    /// `Imports::live.streamed`): listed dimmed, with Add.
    streamed: Vec<usize>,
}

fn groups(imports: &Imports) -> Vec<Group> {
    let mut live = Vec::new();
    let mut kits: Vec<(String, Vec<usize>)> = Vec::new();
    let mut single = Vec::new();
    let mut local = Vec::new();
    for index in imports.visible_indices() {
        let entry = &imports.entries[index];
        if entry.local {
            local.push(index);
        } else if entry.from_live {
            live.push(index);
        } else if let Some(folder) = entry.source_folders.first() {
            match kits.iter_mut().find(|(name, _)| name == folder) {
                Some((_, rows)) => rows.push(index),
                None => kits.push((folder.clone(), vec![index])),
            }
        } else {
            single.push(index);
        }
    }
    let mut out = Vec::new();
    let meshes_shown = Imports::type_index(Choice::Mesh).is_some_and(|i| imports.type_filters[i]);
    let streamed: Vec<usize> = if meshes_shown {
        imports
            .live
            .streamed
            .iter()
            .enumerate()
            .filter(|(_, s)| imports.live_row(s.id).is_none())
            .map(|(index, _)| index)
            .collect()
    } else {
        Vec::new()
    };
    if !live.is_empty() || !streamed.is_empty() {
        out.push(Group {
            label: aurora_i18n::tr!("import-group-live").to_owned(),
            extra: String::new(),
            live: true,
            kit: false,
            local: false,
            rows: live,
            streamed,
        });
    }
    for (name, rows) in kits {
        out.push(Group {
            extra: aurora_i18n::tr!("import-group-kit-count", count = rows.len()),
            label: name,
            live: false,
            kit: true,
            local: false,
            rows,
            streamed: Vec::new(),
        });
    }
    if !single.is_empty() {
        // alone, the single files need no heading under the queue's own
        let label = if out.is_empty() {
            ""
        } else {
            aurora_i18n::tr!("import-group-single")
        };
        out.push(Group {
            label: label.to_owned(),
            extra: String::new(),
            live: false,
            kit: false,
            local: false,
            rows: single,
            streamed: Vec::new(),
        });
    }
    // last: shown in the world in this viewer only, never paid for
    if !local.is_empty() {
        out.push(Group {
            label: aurora_i18n::tr!("import-group-local").to_owned(),
            extra: String::new(),
            live: false,
            kit: false,
            local: true,
            rows: local,
            streamed: Vec::new(),
        });
    }
    out
}

/// The queue column: Add files and Folder (left out when the floating
/// import bar brings the files, Preferences › Build), the category switch,
/// then the rows.
fn queue(ui: &mut egui::Ui, p: &Palette, imports: &mut Imports, prices: &Prices, busy: bool, add: bool, actions: &mut Vec<Action>) {
    let can_choose = !busy && imports.pending_files.is_none();
    // folded to its rail: thumbnails only, the names in their tooltips
    let rail = ui.available_width() < QUEUE_LEAST - 40.0;
    if rail {
        if add {
            rail_add_buttons(ui, p, imports, can_choose, actions);
        }
    } else {
        if add {
            add_buttons(ui, p, imports, can_choose, actions);
            ui.add_space(10.0);
        }
        // the type strip as the top row takes Add files' place: its top on
        // the first card's top, its labels on the card title's line and the
        // preview's tools' (human choice, round 14 grid test)
        category_switch(ui, p, imports, if add { CATEGORY_STRIP } else { ADD_ROW });
    }
    imports.reconcile_active();
    let groups = groups(imports);
    let shown: usize = groups.iter().map(|group| group.rows.len()).sum();
    if rail {
        ui.add_space(8.0);
    } else {
        queue_heading(ui, p, imports, shown, can_choose, busy, actions);
    }
    if imports.pending_files.is_some() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(aurora_i18n::tr!("import-loading"));
        });
    }
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("import_queue")
        .max_height(ui.available_height())
        .min_scrolled_height(0.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // the rows shown in the world, found once for the whole list
            let shown = imports.shown_rows();
            for group in &groups {
                if rail {
                    rail_heading(ui, p, group);
                } else {
                    group_heading(ui, p, group);
                }
                for &index in &group.rows {
                    let shown = shown.contains(&imports.entries[index].id);
                    queue_row(ui, p, imports, index, prices, busy, rail, shown, actions);
                }
                for &index in &group.streamed {
                    streamed_row(ui, p, imports, index, busy, rail, actions);
                }
            }
        });
}

/// An object LiveMesh streams that is not in the queue (human design,
/// 2026-12-04): dimmed, with Add, which asks Blender for its levels. It costs
/// nothing until it is added and priced.
fn streamed_row(ui: &mut egui::Ui, p: &Palette, imports: &Imports, index: usize, busy: bool, rail: bool, actions: &mut Vec<Action>) {
    let Some(streamed) = imports.live.streamed.get(index) else { return };
    let asking = imports.live.asking.is_some_and(|ask| ask.source == streamed.id) || imports.live.wanted.contains(&streamed.id);
    if rail {
        // on the rail the thumbnail is the Add button
        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), 44.0),
            if busy || asking {
                egui::Sense::hover()
            } else {
                egui::Sense::click()
            },
        );
        let response = response.on_hover_text(format!("{}\n{}", streamed.name, aurora_i18n::tr!("import-live-add-help")));
        let radius = ui.visuals().widgets.inactive.corner_radius;
        if response.hovered() {
            ui.painter().rect_filled(rect, radius, p.raised.gamma_multiply(0.6));
        }
        let thumb = egui::Rect::from_center_size(rect.center(), Vec2::splat(32.0));
        ui.painter().rect_stroke(
            thumb,
            radius,
            crate::ui::widgets::border_stroke(p, egui::Stroke::new(1.0, p.teal.gamma_multiply(0.45))),
            egui::StrokeKind::Inside,
        );
        if asking {
            ui.put(thumb.shrink(8.0), egui::Spinner::new().size(14.0).color(p.teal));
        } else {
            paint_icon(ui, "plus", thumb.shrink(8.0), p.muted);
        }
        if response.clicked() {
            actions.push(Action::AskLive(streamed.id));
        }
        return;
    }
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), egui::Sense::hover());
    let radius = ui.visuals().widgets.inactive.corner_radius;
    if response.hovered() {
        ui.painter().rect_filled(rect, radius, p.raised.gamma_multiply(0.6));
    }
    let thumb = egui::Rect::from_min_size(rect.left_center() + Vec2::new(8.0, -16.0), Vec2::splat(32.0));
    ui.painter().rect_stroke(
        thumb,
        radius,
        crate::ui::widgets::border_stroke(p, egui::Stroke::new(1.0, p.teal.gamma_multiply(0.45))),
        egui::StrokeKind::Inside,
    );
    paint_icon(
        ui,
        "cube-3d-sphere",
        egui::Rect::from_center_size(thumb.center(), Vec2::splat(17.0)),
        p.muted,
    );
    // Add at the right end, or the spinner while Blender prepares it
    let end = if asking {
        let mark = egui::Rect::from_center_size(rect.right_center() - Vec2::new(16.0, 0.0), Vec2::splat(16.0));
        ui.put(mark, egui::Spinner::new().size(12.0).color(p.teal));
        mark.left()
    } else {
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("import_live_add", streamed.id))
                .max_rect(rect.shrink2(Vec2::new(8.0, 9.0)))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        let add = action_button_if(
            &mut child,
            p,
            "plus",
            aurora_i18n::tr!("import-live-add"),
            ActionKind::Flat,
            Vec2::new(0.0, 24.0),
            !busy,
        )
        .on_hover_text(aurora_i18n::tr!("import-live-add-help"));
        if add.clicked() {
            actions.push(Action::AskLive(streamed.id));
        }
        add.rect.left()
    };
    let text_left = thumb.right() + 9.0;
    let text_width = (end - 8.0 - text_left).max(10.0);
    widgets::paint_elided(
        ui,
        &streamed.name,
        egui::pos2(text_left, rect.center().y - 8.0),
        text_width,
        egui::FontId::proportional(13.0),
        p.muted,
    );
    let kind = if streamed.rigged {
        aurora_i18n::tr!("import-row-rigged")
    } else {
        aurora_i18n::tr!("import-row-static")
    };
    widgets::paint_elided(
        ui,
        &aurora_i18n::tr!(
            "import-row-mesh",
            kind = kind,
            triangles = aurora_i18n::number(streamed.triangles as f64, 0)
        ),
        egui::pos2(text_left, rect.center().y + 9.0),
        text_width,
        egui::FontId::proportional(11.5),
        p.muted_dim,
    );
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique(("import_live_row", streamed.id)), rect));
}

/// The rail's way in: Add files and Folder as two square buttons.
fn rail_add_buttons(ui: &mut egui::Ui, p: &Palette, imports: &Imports, can_choose: bool, actions: &mut Vec<Action>) {
    let primary = !imports.entries.iter().any(|entry| imports.choice.accepts(entry));
    let radius = ui.visuals().window_corner_radius;
    for (icon, tip, action, main) in [
        ("plus", aurora_i18n::tr!("import-add-files"), Action::Files, primary),
        ("folder-filled", aurora_i18n::tr!("import-add-folder-help"), Action::Folder, false),
    ] {
        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), 44.0),
            if can_choose { egui::Sense::click() } else { egui::Sense::hover() },
        );
        let response = response.on_hover_text(tip);
        // one bright violet button at a time, as the wide Add files
        let face = match (main, can_choose, response.hovered()) {
            (true, false, _) => p.violet.gamma_multiply(0.45),
            (true, true, true) => p.violet.lerp_to_gamma(p.violet_light, 0.25),
            (true, true, false) => p.violet,
            (false, true, true) => ui.visuals().widgets.hovered.weak_bg_fill,
            (false, true, false) => ui.visuals().widgets.inactive.weak_bg_fill,
            (false, false, _) => p.bar.lerp_to_gamma(p.raised, 0.6),
        };
        ui.painter().rect_filled(rect, radius, face);
        let ink = match (main, can_choose) {
            (true, _) => p.on_accent,
            (false, true) => p.ink,
            (false, false) => p.muted_dim,
        };
        paint_icon(ui, icon, egui::Rect::from_center_size(rect.center(), Vec2::splat(18.0)), ink);
        if response.clicked() {
            actions.push(action);
        }
        ui.add_space(4.0);
    }
}

/// A group's heading on the rail: its mark alone, the name in its tooltip.
fn rail_heading(ui: &mut egui::Ui, p: &Palette, group: &Group) {
    if group.label.is_empty() {
        return;
    }
    ui.add_space(6.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 14.0), egui::Sense::hover());
    response.on_hover_text(&group.label);
    let mark = egui::Rect::from_center_size(rect.center(), Vec2::splat(12.0));
    if group.live {
        ui.painter().circle_filled(mark.center(), 3.5, p.teal);
    } else if group.kit {
        paint_icon(ui, "folder-filled", mark, p.amber);
    } else if group.local {
        paint_icon(ui, widgets::local_texture::ICON, mark, p.muted);
    } else {
        ui.painter().circle_filled(mark.center(), 2.5, p.muted);
    }
}

/// The way in (human design, 2026-11-29): one large violet Add files, and
/// Folder beside it for a whole kit. Files can also be
/// dropped anywhere on the window.
/// The height of the Add files row, at the queue's top: the preview's tool
/// bar is centred on the same line.
pub(super) const ADD_ROW: f32 = 44.0;
/// The queue's and the settings' top margin: none, their first row starts
/// on the preview panel's top.
pub(super) const COLUMN_TOP: i8 = 0;
/// The height of the type strip under it (Add files' when it is the top row).
const CATEGORY_STRIP: f32 = 36.0;

fn add_buttons(ui: &mut egui::Ui, p: &Palette, imports: &Imports, can_choose: bool, actions: &mut Vec<Action>) {
    // as tall as the window's other rows of controls (human request,
    // 2026-12-06: the 64 px pair stood too tall over the queue)
    let height = ADD_ROW;
    let gap = 4.0;
    // Folder: its icon and its name side by side, as wide as they need
    let folder_font = egui::FontId::proportional(12.5);
    let folder_label = ui
        .painter()
        .layout_no_wrap(aurora_i18n::tr!("import-add-folder").to_owned(), folder_font, p.ink);
    let width = ui.available_width();
    // in a narrow queue Folder keeps its icon alone, for Add files to keep
    // its words (its name stays in the tooltip)
    let labelled_width = 12.0 + 18.0 + 6.0 + folder_label.size().x + 14.0;
    let labelled = width - labelled_width - gap >= 140.0;
    let folder_width = if labelled { labelled_width } else { height };
    // the split part at the right end of Add files: files of one kind only,
    // through that kind's picker (human request, 2026-12-06), like the
    // separate Upload entries of Firestorm's File menu
    let split_width = 26.0;
    let (row, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique("import_queue_top_row"), row));
    let main = egui::Rect::from_min_size(row.min, Vec2::new(width - folder_width - gap, height));
    let split = main.with_min_x(main.right() - split_width);
    let radius = ui.visuals().window_corner_radius;
    let sense = if can_choose { egui::Sense::click() } else { egui::Sense::hover() };
    let response = ui.interact(main.with_max_x(split.left()), ui.scope_id().with("import_add_files"), sense);
    let split_response = ui
        .interact(split, ui.scope_id().with("import_add_type"), sense)
        .on_hover_text(aurora_i18n::tr!("import-add-type"));
    // one bright violet button at a time (human rule, 2026-11-29): this one
    // while the queue is empty; once it holds something, the footer's
    // Calculate or Upload is the main action and this one turns neutral
    let primary = !imports.entries.iter().any(|entry| imports.choice.accepts(entry));
    let face_for = |hovered: bool| match (primary, can_choose, hovered) {
        (true, false, _) => p.violet.gamma_multiply(0.45),
        (true, true, true) => p.violet.lerp_to_gamma(p.violet_light, 0.25),
        (true, true, false) => p.violet,
        // the theme's button faces, as every other button (human request,
        // round 14 grid test: the dimmer face had no contrast on the glass)
        (false, true, true) => ui.visuals().widgets.hovered.weak_bg_fill,
        (false, true, false) => ui.visuals().widgets.inactive.weak_bg_fill,
        (false, false, _) => p.bar.lerp_to_gamma(p.raised, 0.6),
    };
    let face = face_for(response.hovered());
    let (ink, quiet) = if primary {
        (p.on_accent, p.on_accent.gamma_multiply(0.78))
    } else {
        (if can_choose { p.ink } else { p.muted_dim }, p.muted)
    };
    let painter = ui.painter();
    painter.rect_filled(main, radius, face);
    if split_response.hovered() {
        let mut corners = radius;
        corners.nw = 0;
        corners.sw = 0;
        painter.rect_filled(split, corners, face_for(true));
    }
    let badge = egui::Rect::from_min_size(main.min + Vec2::new(7.0, 7.0), Vec2::splat(height - 14.0));
    painter.rect_filled(badge, radius, if primary { p.panel.gamma_multiply(0.25) } else { p.field });
    paint_icon(ui, "plus", badge.shrink(7.0), if primary { ink } else { p.violet_light });
    let text_left = badge.right() + 10.0;
    let text_width = (split.left() - 4.0 - text_left).max(20.0);
    widgets::paint_elided(
        ui,
        aurora_i18n::tr!("import-add-files"),
        egui::pos2(text_left, main.center().y),
        text_width,
        egui::FontId::proportional(14.5),
        ink,
    );
    if response.clicked() {
        actions.push(Action::Files);
    }
    paint_icon(
        ui,
        "chevron-down",
        egui::Rect::from_center_size(split.center(), Vec2::splat(14.0)),
        if primary { quiet } else { p.muted },
    );
    crate::ui::menu::dropdown(&split_response, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(170.0);
        for (choice, label) in [
            (Choice::Texture, aurora_i18n::tr!("import-texture")),
            (Choice::Mesh, aurora_i18n::tr!("import-mesh")),
            (Choice::Animation, aurora_i18n::tr!("import-animation")),
            (Choice::Sound, aurora_i18n::tr!("import-sound")),
            (Choice::Material, aurora_i18n::tr!("import-material")),
        ] {
            if crate::ui::menu::item(ui, p, choice_icon(choice), label) {
                actions.push(Action::Choose(choice));
            }
        }
    });
    let rect = egui::Rect::from_min_size(egui::pos2(main.right() + gap, row.top()), Vec2::new(folder_width, height));
    let response = ui
        .interact(
            rect,
            ui.scope_id().with("import_add_folder"),
            if can_choose { egui::Sense::click() } else { egui::Sense::hover() },
        )
        .on_hover_text(aurora_i18n::tr!("import-add-folder-help"));
    let face = match (can_choose, response.hovered()) {
        (true, true) => ui.visuals().widgets.hovered.weak_bg_fill,
        (true, false) => ui.visuals().widgets.inactive.weak_bg_fill,
        (false, _) => p.bar.lerp_to_gamma(p.raised, 0.6),
    };
    ui.painter().rect_filled(rect, radius, face);
    let ink = if can_choose { p.ink } else { p.muted_dim };
    let icon_at = if labelled {
        egui::pos2(rect.left() + 12.0 + 9.0, rect.center().y)
    } else {
        rect.center()
    };
    paint_icon(ui, "folder-filled", egui::Rect::from_center_size(icon_at, Vec2::splat(18.0)), ink);
    if labelled {
        let label_at = egui::pos2(rect.left() + 12.0 + 18.0 + 6.0, rect.center().y - folder_label.size().y / 2.0);
        ui.painter().galley(label_at, folder_label, ink);
    }
    if response.clicked() {
        actions.push(Action::Folder);
    }
}

/// The queue's heading: its count, Clear (asked once: "Clear all 4?") and
/// Resume after a stop.
fn queue_heading(ui: &mut egui::Ui, p: &Palette, imports: &Imports, shown: usize, can_choose: bool, busy: bool, actions: &mut Vec<Action>) {
    let asking = egui::Id::unique("import_queue_clear_asking");
    let mut ask = ui.data(|data| data.get_temp::<bool>(asking)).unwrap_or(false);
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.label(
            RichText::new(aurora_i18n::tr!("import-queue-heading"))
                .small()
                .strong()
                .color(p.muted),
        );
        let galley = ui
            .painter()
            .layout_no_wrap(shown.to_string(), egui::FontId::proportional(10.5), p.ink);
        let (count, _) = ui.allocate_exact_size(galley.size() + Vec2::new(12.0, 4.0), egui::Sense::hover());
        ui.painter()
            .rect_filled(count, ui.visuals().widgets.inactive.corner_radius, p.raised);
        ui.painter().galley(count.min + Vec2::new(6.0, 2.0), galley, p.ink);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let any = imports.entries.iter().any(|entry| imports.cleared_by_clear(entry));
            if any && can_choose {
                let label = if ask {
                    aurora_i18n::tr!(
                        "import-queue-clear-ask",
                        count = imports.entries.iter().filter(|e| imports.cleared_by_clear(e)).count()
                    )
                } else {
                    aurora_i18n::tr!("import-queue-clear").to_owned()
                };
                let kind = if ask { ActionKind::Danger } else { ActionKind::Flat };
                let clear = action_button(ui, p, "trash-filled", &label, kind, Vec2::new(0.0, 22.0));
                #[cfg(test)]
                ui.ctx()
                    .data_mut(|data| data.insert_temp(egui::Id::unique("import_queue_clear"), clear.rect));
                if clear.clicked() {
                    if ask {
                        actions.extend(
                            imports
                                .entries
                                .iter()
                                .filter(|entry| imports.cleared_by_clear(entry))
                                .map(|entry| Action::Remove(entry.id)),
                        );
                    }
                    ask = !ask;
                }
            }
            if imports
                .entries
                .iter()
                .any(|e| imports.choice.accepts(e) && matches!(e.status, Status::Cancelled))
                && tool_button(ui, p, aurora_i18n::tr!("import-resume"), !busy).clicked()
            {
                actions.push(Action::Resume);
            }
        });
    });
    // a press anywhere else takes the question back
    if ask && ui.input(|i| i.pointer.any_pressed()) && !ui.rect_contains_pointer(ui.min_rect()) {
        ask = false;
    }
    ui.data_mut(|data| data.insert_temp(asking, ask));
    ui.add_space(4.0);
}

/// Everything and each type, as icons with their counts
/// on a sliding pill.
fn category_switch(ui: &mut egui::Ui, p: &Palette, imports: &mut Imports, height: f32) {
    let current = category(imports);
    let mut options: Vec<(Category, &str, String, usize)> = vec![(
        Category::All,
        "files-filled",
        aurora_i18n::tr!("import-category-all").to_owned(),
        imports.entries.iter().filter(|e| Imports::listed(e)).count(),
    )];
    // only the types in the queue (and the one chosen), so each is wide
    // enough for its icon and its count side by side
    for (choice, icon) in TYPES {
        let count = imports
            .entries
            .iter()
            .filter(|e| Imports::listed(e) && Imports::type_choice(e) == choice)
            .count();
        if count > 0 || current == Category::Type(choice) {
            options.push((Category::Type(choice), icon, choice.label().to_owned(), count));
        }
    }
    let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), egui::Sense::hover());
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique("import_category_strip"), bar));
    let radius = ui.visuals().widgets.inactive.corner_radius;
    // a recess of the glass (`widgets::recess`), no longer the
    // near-black field (human request, round 14 grid test), the chosen type
    // on the theme's button face, as Add files
    ui.painter().rect_filled(bar, radius, widgets::recess(p, p.panel));
    let inner = bar.shrink(2.0);
    let width = inner.width() / options.len() as f32;
    let selected = options.iter().position(|(c, ..)| *c == current).unwrap_or(0);
    let x = ui
        .ctx()
        .animate_value_with_time(ui.scope_id().with("import_category_pill"), selected as f32, 0.18);
    let pill = egui::Rect::from_min_size(egui::pos2(inner.left() + x * width, inner.top()), Vec2::new(width, inner.height()));
    // the chosen one raised, as the AO window's All slots | Essentials
    // (coherence mockup, board 3)
    ui.painter().rect_filled(pill, radius, ui.visuals().widgets.inactive.weak_bg_fill);
    for (index, (value, icon, label, count)) in options.into_iter().enumerate() {
        let rect = egui::Rect::from_min_size(
            egui::pos2(inner.left() + index as f32 * width, inner.top()),
            Vec2::new(width, inner.height()),
        );
        let response = ui
            .interact(rect, ui.scope_id().with(("import_category", index)), egui::Sense::click())
            .on_hover_text(&label);
        let on = index == selected;
        let ink = if on || response.hovered() { p.ink } else { p.muted };
        let font = if on {
            egui::FontId::new(12.5, crate::ui::fonts::semibold(ui.ctx()))
        } else {
            egui::FontId::proportional(12.5)
        };
        let figure = ui
            .painter()
            .layout_no_wrap(count.to_string(), egui::FontId::proportional(11.0), ink.gamma_multiply(0.75));
        let name = ui.painter().layout_no_wrap(label.clone(), font, ink);
        // the name and its count, as the AO's switch; the type's icon in
        // their place when the name does not fit its part
        let (lead, lead_w) = if name.size().x + 6.0 + figure.size().x + 12.0 <= width {
            (Some(name), 0.0)
        } else {
            (None, 15.0)
        };
        let lead_width = lead.as_ref().map_or(lead_w, |g| g.size().x);
        let total = lead_width + 6.0 + figure.size().x;
        let left = rect.center().x - total * 0.5;
        match lead {
            Some(name) => widgets::paint_row_text(ui.painter(), name, left, rect.center().y, ink),
            None => paint_icon(
                ui,
                icon,
                egui::Rect::from_min_size(egui::pos2(left, rect.center().y - 7.5), Vec2::splat(15.0)),
                ink,
            ),
        }
        widgets::paint_row_text(
            ui.painter(),
            figure,
            left + lead_width + 6.0,
            rect.center().y,
            ink.gamma_multiply(0.75),
        );
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &label));
        if response.clicked() && value != current {
            set_category(imports, value);
        }
    }
}

fn group_heading(ui: &mut egui::Ui, p: &Palette, group: &Group) {
    if group.label.is_empty() {
        return;
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let ink = if group.live { p.teal } else { p.muted };
        if group.live {
            widgets::status_dot(ui, p.teal);
        } else if group.kit {
            widgets::glyph(ui, "folder-filled", p.amber, 13.0);
        } else if group.local {
            widgets::glyph(ui, widgets::local_texture::ICON, p.muted, 13.0);
        }
        ui.label(RichText::new(group.label.to_uppercase()).small().strong().color(ink));
        if !group.extra.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(&group.extra).size(12.0).color(p.muted));
            });
        }
    });
}

/// The short line under an entry's name: its kind and what matters about it.
pub(super) fn row_detail(entry: &Entry, options: import_texture::Options) -> String {
    match &entry.source {
        Some(Source::Mesh(draft)) => {
            let triangles: usize = draft.scene.models.iter().map(|m| m.triangles()).sum();
            let kind = if draft.inspector.avatar.valid() {
                aurora_i18n::tr!("import-row-rigged")
            } else {
                aurora_i18n::tr!("import-row-static")
            };
            aurora_i18n::tr!("import-row-mesh", kind = kind, triangles = aurora_i18n::number(triangles as f64, 0))
        }
        Some(Source::Texture(image) | Source::Stored(image, _)) => {
            let (w, h) = import_texture::dimensions(image.width, image.height, options);
            if (w, h) == (image.width, image.height) {
                aurora_i18n::tr!("import-row-texture", width = w, height = h)
            } else {
                aurora_i18n::tr!(
                    "import-row-texture-resized",
                    from_w = image.width,
                    from_h = image.height,
                    width = w,
                    height = h
                )
            }
        }
        Some(Source::Material { value, images }) => {
            aurora_i18n::tr!("import-row-material", count = crate::imports::maps::assigned(value, images))
        }
        Some(Source::Sound(sound)) => aurora_i18n::tr!("import-row-sound", seconds = format!("{:.1}", sound.duration())),
        Some(Source::Animation { animation, bvh, .. }) => aurora_i18n::tr!(
            "import-row-animation",
            kind = if bvh.is_some() { "BVH" } else { "ANIM" },
            seconds = format!("{:.1}", animation.duration)
        ),
        None => status(entry),
    }
}

#[allow(clippy::too_many_arguments)]
fn queue_row(
    ui: &mut egui::Ui,
    p: &Palette,
    imports: &mut Imports,
    index: usize,
    prices: &Prices,
    busy: bool,
    rail: bool,
    shown: bool,
    actions: &mut Vec<Action>,
) {
    let cost = imports.entry_cost(&imports.entries[index], prices);
    let options = imports.options(&imports.entries[index]);
    let entry = &imports.entries[index];
    let id = entry.id;
    let local = entry.local;
    let selected = imports.active == Some(id);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), egui::Sense::click());
    let radius = ui.visuals().widgets.inactive.corner_radius;
    // selected: tinted with a violet edge, as the filter's pill; the one
    // solid violet face of the window is its main action
    if selected {
        ui.painter().rect_filled(rect, radius, p.bar.lerp_to_gamma(p.violet, 0.28));
        ui.painter().rect_stroke(
            rect,
            radius,
            crate::ui::widgets::border_stroke(p, egui::Stroke::new(1.0, p.violet_light.gamma_multiply(0.55))),
            egui::StrokeKind::Inside,
        );
    } else if response.hovered() {
        ui.painter().rect_filled(rect, radius, p.raised);
    }
    let on_face = |normal: egui::Color32| normal;
    // the thumbnail: the texture itself, else the type's icon
    let thumb = if rail {
        egui::Rect::from_center_size(rect.center(), Vec2::splat(32.0))
    } else {
        egui::Rect::from_min_size(rect.left_center() + Vec2::new(8.0, -16.0), Vec2::splat(32.0))
    };
    ui.painter()
        .rect_filled(thumb, radius, if selected { p.violet_light.gamma_multiply(0.35) } else { p.field });
    match (&entry.source, &entry.preview) {
        (Some(Source::Texture(_) | Source::Stored(..)), Some(texture)) => {
            ui.painter().image(
                texture.id(),
                thumb,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                widgets::PICTURE_TINT,
            );
        }
        _ => {
            if let Some(texture) = crate::ui::icons::global(type_icon(entry)) {
                let icon = egui::Rect::from_center_size(thumb.center(), Vec2::splat(17.0));
                ui.painter().image(
                    texture.id(),
                    icon,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    on_face(p.violet_light),
                );
            }
        }
    }
    if entry.from_live {
        ui.painter().circle_filled(thumb.right_top() + Vec2::new(-4.0, 4.0), 3.5, p.teal);
    }
    // shown in the world in this viewer (Try it on): a violet dot
    if shown {
        ui.painter()
            .circle_filled(thumb.right_bottom() + Vec2::new(-4.0, -4.0), 3.5, p.violet_light);
    }
    // the mark at the right end: ready, waiting, under way, done, refused;
    // under the pointer, an × that takes the row out of the queue. On the
    // rail: a small mark on the thumbnail's corner, Remove in the menu
    let mark = if rail {
        egui::Rect::from_center_size(thumb.left_bottom() + Vec2::new(1.0, -1.0), Vec2::splat(12.0))
    } else {
        egui::Rect::from_center_size(rect.right_center() - Vec2::new(16.0, 0.0), Vec2::splat(16.0))
    };
    let remove = ui
        .interact(
            mark.expand(4.0),
            ui.scope_id().with(("import_row_remove", id)),
            if rail { egui::Sense::hover() } else { egui::Sense::click() },
        )
        .on_hover_text(aurora_i18n::tr!("common-remove"));
    if remove.clicked() && !busy {
        actions.push(Action::Remove(id));
    }
    if !busy && !rail && (response.hovered() || remove.hovered()) {
        let color = if remove.hovered() { on_face(p.ink) } else { on_face(p.muted) };
        paint_icon(ui, "x", mark, color);
    } else {
        match &entry.status {
            // a check waiting for an answer: the AO's amber triangle, as on
            // "Checked for you" (coherence mockup, board 3)
            Status::Ready if !crate::imports::checks::open(entry, imports.sound_limit, prices).is_empty() => {
                paint_icon(ui, "alert-triangle-filled", mark, on_face(p.warn));
            }
            // it may be in the inventory already: the tooltip says so
            Status::Ready if entry.unsure.is_some() => paint_icon(ui, "alert-triangle-filled", mark, on_face(p.warn)),
            // a local preview is never uploaded: its eye, not a tick
            Status::Ready if local => paint_icon(ui, widgets::local_texture::ICON, mark, on_face(p.muted)),
            Status::Ready | Status::Done(_) => paint_icon(ui, "circle-check-filled", mark, on_face(p.success)),
            Status::Error(_) => paint_icon(ui, "alert-triangle-filled", mark, on_face(p.danger)),
            Status::Preparing | Status::Uploading => {
                ui.put(mark, egui::Spinner::new().size(12.0).color(on_face(p.violet_light)));
            }
            Status::Cancelled => paint_icon(ui, "circle-dashed", mark, on_face(p.muted)),
        }
    }
    // on the rail: the thumbnail alone, its name in the tooltip
    if !rail {
        let price = match (&entry.source, cost) {
            _ if local => String::new(),
            (_, Some(0)) => aurora_i18n::tr!("import-free").to_owned(),
            (_, Some(cost)) => format!("L$ {cost}"),
            (Some(Source::Mesh(_)), None) => "L$ –".to_owned(),
            _ => String::new(),
        };
        let price_galley = ui
            .painter()
            .layout_no_wrap(price, egui::FontId::proportional(11.5), on_face(p.muted));
        let price_pos = egui::pos2(
            mark.left() - 6.0 - price_galley.size().x,
            rect.center().y - price_galley.size().y / 2.0,
        );
        let text_left = thumb.right() + 9.0;
        let text_width = (price_pos.x - 6.0 - text_left).max(10.0);
        // one line each, cut with an ellipsis: a long name never runs into its
        // detail (the whole name is in the row's tooltip)
        widgets::paint_elided(
            ui,
            &entry.name,
            egui::pos2(text_left, rect.center().y - 8.0),
            text_width,
            egui::FontId::proportional(13.0),
            on_face(p.ink),
        );
        widgets::paint_elided(
            ui,
            &row_detail(entry, options),
            egui::pos2(text_left, rect.center().y + 9.0),
            text_width,
            egui::FontId::proportional(11.5),
            on_face(p.muted),
        );
        ui.painter().galley(price_pos, price_galley, on_face(p.muted));
    }
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique(("import_queue_row", id)), rect));
    let hover = format!("{}\n{}\n{}", entry.name, entry.path.display(), status(entry));
    let response = response.on_hover_text(hover);
    if response.clicked() {
        imports.active = Some(id);
        imports.tab = Tab::Batch;
        if matches!(imports.entries[index].source, Some(Source::Animation { .. })) {
            actions.push(Action::Play(id, true));
        }
    }
    response.context_menu(|ui| {
        let entry = &mut imports.entries[index];
        let can_pick = !busy && matches!(entry.status, Status::Ready | Status::Error(_));
        if entry.local {
            // its upload is a draft of its own, the preview stays
            ui.add_enabled_ui(!busy && matches!(entry.status, Status::Ready), |ui| {
                if crate::ui::menu::item(ui, p, "file-upload-filled", aurora_i18n::tr!("import-local-add-to-upload")) {
                    actions.push(Action::StageLocal(id));
                    ui.close();
                }
            });
        }
        if !entry.local {
            ui.add_enabled_ui(can_pick, |ui| {
                if crate::ui::menu::check(
                    ui,
                    p,
                    "file-upload-filled",
                    aurora_i18n::tr!("import-include-in-upload"),
                    entry.selected,
                    true,
                ) {
                    entry.selected = !entry.selected;
                    ui.close();
                }
            });
        }
        if crate::ui::menu::item(ui, p, "refresh", aurora_i18n::tr!("import-reload")) && !busy && !entry.from_live {
            actions.push(Action::Reload(id));
            ui.close();
        }
        if crate::ui::menu::item(ui, p, "trash-filled", aurora_i18n::tr!("common-remove")) && !busy {
            actions.push(Action::Remove(id));
            ui.close();
        }
    });
    ui.add_space(2.0);
}

pub(super) fn paint_icon(ui: &egui::Ui, name: &str, rect: egui::Rect, color: egui::Color32) {
    if let Some(texture) = crate::ui::icons::global(name) {
        ui.painter().image(
            texture.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            color,
        );
    }
}

// --------------------------------------------------------------- footer --

/// What the footer shows: the list with its price (or "not calculated
/// yet") and its button, the inline payment question, the upload under way,
/// or what the last upload did.
/// Sends the price request a one-press fix asked for (`Draft::auto_quote`)
/// once its shape is rebuilt and the window could ask: the folders valid,
/// the entry not reloading. A shape Second Life would refuse (bad
/// triangles) drops the request: its tip says why. Signed out, nothing can
/// ask: the requests are dropped and the card says to press Calculate price.
/// The rows the preview scheduler gives jobs: the active row and the quick
/// preview's. Another row's `preview_not_before` waits for nothing.
fn previewed(imports: &Imports) -> [Option<Uuid>; 2] {
    [imports.active_ids().next(), imports.quick_preview().map(|(_, shown)| shown)]
}

/// What the footer says is under way for the selected meshes: a price
/// asked, a shape being made (its bad triangles checked), and either for
/// a row not shown (the shown row's cards spin for their own work). A
/// preview's delay counts only for a row that gets preview jobs.
pub(super) fn mesh_work(imports: &Imports, selected: &[&Entry]) -> (bool, bool, bool) {
    let previewed = previewed(imports);
    let waits = |e: &Entry| e.preview_pending || e.preview_not_before.is_some() && previewed.contains(&Some(e.id));
    let calculating = selected
        .iter()
        .any(|e| matches!(&e.source, Some(Source::Mesh(draft)) if draft.quote.is_none() && draft.pending.is_some()));
    let checking = selected.iter().any(|e| {
        matches!(&e.source, Some(Source::Mesh(draft))
            if draft.quote.is_none() && draft.prepared.is_none() && (draft.pending.is_some() || waits(e)))
    });
    let shown = imports.active.filter(|_| imports.tab != Tab::Permissions);
    let busy_elsewhere = selected.iter().any(|e| {
        Some(e.id) != shown
            && matches!(&e.source, Some(Source::Mesh(draft))
                if draft.quote.is_none() && (draft.pending.is_some() || draft.prepared.is_none() && waits(e)))
    });
    (calculating, checking, busy_elsewhere)
}

fn auto_quotes(imports: &mut Imports, world: &crate::world::World, actions: &mut Vec<Action>) {
    let connected = imports.demo_started || world.login.is_some();
    if !connected {
        for entry in &mut imports.entries {
            if let Some(Source::Mesh(draft)) = &mut entry.source {
                draft.auto_quote = false;
            }
        }
        return;
    }
    // the meshes' folders only, as Calculate price checks them (a texture
    // of the queue without a folder kept the card asking for ever: round 14
    // grid test); with no valid folder, the card says to press Calculate
    // price, which says why
    if !imports.with_choice(Choice::Mesh, |imports| imports.folder_plan_valid(world)) {
        for entry in &mut imports.entries {
            if let Some(Source::Mesh(draft)) = &mut entry.source
                && std::mem::take(&mut draft.auto_quote)
            {
                log::info!("import fee: {} not asked by itself, its folder plan is not valid", entry.name);
            }
        }
        return;
    }
    // a row not shown gets no preview job, so its preview's delay never
    // ends: the quote worker prepares its geometry itself (and keeps the
    // bad-triangle check), so it waits only for a job already running
    let shown = previewed(imports);
    for entry in &mut imports.entries {
        let waiting = entry.preview_not_before.is_some() && shown.contains(&Some(entry.id));
        let settled = !entry.reloading && !entry.preview_pending && !waiting;
        let id = entry.id;
        let Some(Source::Mesh(draft)) = &mut entry.source else {
            continue;
        };
        if !draft.auto_quote || !settled || draft.pending.is_some() {
            continue;
        }
        draft.auto_quote = false;
        if draft.quote.is_none() && draft.prepared.as_ref().is_none_or(|prepared| prepared.degenerate_triangles == 0) {
            log::info!("import fee: {} asked by itself after a fix", entry.name);
            actions.push(Action::Quote(id));
        }
    }
}

/// Whether the upload costs more than the balance. Not while the balance is
/// not known yet: Upload all is greyed then too, but not for that.
fn balance_too_low(balance: Option<i32>, total: Option<i32>) -> bool {
    matches!((balance, total), (Some(balance), Some(cost)) if cost > 0 && balance < cost)
}

fn footer_bar(
    ui: &mut egui::Ui,
    p: &Palette,
    imports: &mut Imports,
    world: &crate::world::World,
    prices: &Prices,
    figures: Option<[(String, String, bool); 3]>,
    summary_width: f32,
    price_only: bool,
    actions: &mut Vec<Action>,
) {
    let connected = imports.demo_started || world.login.is_some();
    let busy = imports.busy();
    // (as wide as the queue under the price while the preview is expanded)
    let size = Vec2::new(if price_only { ui.available_width() } else { 0.0 }, 34.0);
    let selected: Vec<&Entry> = imports
        .entries
        .iter()
        .filter(|e| imports.choice.accepts(e) && e.selected && matches!(e.status, Status::Ready))
        .collect();
    let count = selected.len();
    // each selected mesh: its id, quoted, ready to be quoted
    let meshes: Vec<(Uuid, bool, bool)> = selected
        .iter()
        .filter_map(|e| match &e.source {
            // a mesh never shown has no shape yet (only the shown row's
            // preview makes it): the price request makes it on its worker
            // and stops at bad triangles (`quote_mesh`); a shape being made
            // right now is waited for
            Some(Source::Mesh(draft)) => Some((
                e.id,
                draft.quote.is_some(),
                draft.pending.is_none()
                    && match &draft.prepared {
                        Some(prepared) => prepared.degenerate_triangles == 0,
                        None => !e.preview_pending,
                    },
            )),
            _ => None,
        })
        .collect();
    // a selected mesh whose shape is still being made (its bad triangles
    // checked): the price waits for it; the shown item's cards already spin
    // for its work (Land impact for its price, "Checked for you" for its
    // shape): the footer spins only for an item off screen, a batch's (one
    // spinner per job, round 14 grid test)
    let (calculating, checking, busy_elsewhere) = mesh_work(imports, &selected);
    let checking = checking || demo_checks(imports).as_deref() == Some("analyzing");
    // checked drafts the category strip hides: Upload all takes them too,
    // so it always asks first and says how many
    // (one pass: a folder can queue thousands of rows)
    let mut shown_rows = vec![false; imports.entries.len()];
    for i in imports.visible_indices() {
        if let Some(shown) = shown_rows.get_mut(i) {
            *shown = true;
        }
    }
    let hidden_names: Vec<String> = imports
        .entries
        .iter()
        .zip(&shown_rows)
        .filter(|(e, shown)| imports.choice.accepts(e) && e.selected && matches!(e.status, Status::Ready) && !**shown)
        .map(|(e, _)| e.name.clone())
        .collect();
    let hidden = hidden_names.len();
    let total = imports.total(prices);
    let unquoted: Vec<Uuid> = meshes.iter().filter(|(_, quoted, _)| !quoted).map(|(id, ..)| *id).collect();
    ui.horizontal_centered(|ui| {
        if imports.confirm {
            // The Second Life viewer asks before each paid upload; the question
            // is inline here instead of a dialog.
            ui.vertical(|ui| {
                // an unknown fee is said so, never shown as L$0
                match total {
                    Some(cost) => ui.label(RichText::new(aurora_i18n::tr!("import-pay-question", cost = cost, count = count)).strong()),
                    None => ui.label(RichText::new(aurora_i18n::tr!("import-pay-unknown")).strong().color(p.warn)),
                };
                // the sounds cut in pieces, each paid (the quick question
                // says it too)
                let pieces = imports
                    .estimate(prices)
                    .and_then(|estimate| estimate.sound_pieces)
                    .map(|count| aurora_i18n::tr!("import-confirm-sound-pieces", count = count));
                let mut notes = Vec::new();
                if let Some(pieces) = &pieces {
                    notes.push(pieces.as_str());
                }
                if imports.has_shared_textures() {
                    notes.push(aurora_i18n::tr!("import-confirm-shared-textures"));
                }
                // each one named, so nothing hidden is paid for unseen
                let hidden_note = (hidden > 0).then(|| {
                    const NAMED: usize = 5;
                    let mut names = hidden_names[..hidden.min(NAMED)].join(", ");
                    if hidden > NAMED {
                        names = format!(
                            "{names}, {}",
                            aurora_i18n::tr!("import-confirm-hidden-more", count = hidden - NAMED)
                        );
                    }
                    aurora_i18n::tr!("import-confirm-hidden", count = hidden, names = names)
                });

                if imports.folders.active() && !imports.folder_plan_ready(world) {
                    notes.push(aurora_i18n::tr!("import-folders-auto-create"));
                }
                // the LiveMesh snapshot: from here on, the rows no longer
                // follow Blender (`imports::live`)
                if imports
                    .entries
                    .iter()
                    .any(|e| e.selected && e.live_source.is_some() && imports.choice.accepts(e))
                {
                    notes.push(aurora_i18n::tr!("import-confirm-live-snapshot"));
                }
                if !notes.is_empty() {
                    ui.label(RichText::new(notes.join(" ")).size(12.0).color(p.muted));
                }
                // the hidden drafts on a line of their own; past five, every
                // name is under the pointer
                if let Some(note) = &hidden_note {
                    let line = ui.label(RichText::new(note).size(12.0).color(p.muted));
                    let line = if hidden > 5 {
                        line.on_hover_text(hidden_names.join("\n"))
                    } else {
                        line
                    };
                    #[cfg(test)]
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(egui::Id::unique("import_confirm_hidden"), line.rect));
                    #[cfg(not(test))]
                    let _ = line;
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = match total {
                    Some(cost) => aurora_i18n::tr!("import-pay-and-upload", cost = cost),
                    None => aurora_i18n::tr!("import-upload").to_owned(),
                };
                if ui
                    .add_enabled_ui(total.is_some(), |ui| {
                        action_button(ui, p, "file-upload-filled", &label, ActionKind::Primary, size)
                    })
                    .inner
                    .clicked()
                {
                    actions.push(start_action(imports.choice));
                    imports.confirm = false;
                }
                if flat_button(ui, p, aurora_i18n::tr!("import-not-now")).clicked() {
                    imports.confirm = false;
                }
            });
            return;
        }
        if busy {
            ui.spinner();
            let (done, all) = imports.upload_progress();
            let current = imports
                .entries
                .iter()
                .find(|e| matches!(e.status, Status::Uploading | Status::Preparing))
                .map(|e| e.name.clone())
                .unwrap_or_default();
            ui.label(
                RichText::new(aurora_i18n::tr!(
                    "import-uploading-count",
                    done = (done + 1).min(all.max(1)),
                    all = all.max(1)
                ))
                .strong(),
            );
            // the bar beside the button, on the line of the text; the name
            // takes the room they leave, cut short rather than under the bar
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if flat_button(ui, p, aurora_i18n::tr!("import-cancel-remaining")).clicked() {
                    actions.push(Action::Cancel);
                }
                let fraction = if all == 0 { 0.0 } else { done as f32 / all as f32 };
                let width = (ui.available_width() - 120.0).clamp(60.0, 220.0);
                widgets::progress(ui, p, "import_upload_progress", fraction, width, "", None);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(current).color(p.muted)).truncate());
                });
            });
            return;
        }
        // Options, at the queue's foot whatever it holds (on its own row
        // under the price while the preview is expanded)
        if !price_only {
            options_button(ui, p, imports, summary_width);
        }
        // an empty queue: no L$ 0 nor a grey Upload all under the window's
        // one message (human request, 2026-12-14)
        if imports.message.is_empty()
            && imports.spent == 0
            && imports.pending_files.is_none()
            && imports.entries.iter().all(|e| !Imports::listed(e))
        {
            return;
        }
        // what went wrong, drawn last, in the room the button and the price
        // leave; else why Upload all is greyed when the balance is too low:
        // the reference viewers leave their button on and say it once
        // pressed (ErrorCannotAffordUpload, LLFloaterImagePreview::onBtnOK,
        // indra/newview/llfloaterimagepreview.cpp, originally LGPL 2.1)
        let message = if !imports.message.is_empty() {
            Some(imports.message.clone())
        } else if balance_too_low(world.balance, total) {
            Some(aurora_i18n::tr!("import-insufficient-balance").to_owned())
        } else {
            None
        };
        if message.is_none() && count == 0 && imports.spent > 0 && !price_only {
            let (mark, _) = ui.allocate_exact_size(Vec2::splat(18.0), egui::Sense::hover());
            paint_icon(ui, "circle-check-filled", mark, p.success);
            ui.label(RichText::new(aurora_i18n::tr!("import-done-line", cost = imports.spent)).strong());
        }
        // beside the button, or over it as wide as the queue while the
        // preview is expanded
        let layout = if price_only {
            egui::Layout::bottom_up(egui::Align::Min).with_cross_justify(true)
        } else {
            egui::Layout::right_to_left(egui::Align::Center)
        };
        ui.with_layout(layout, |ui| {
            if !unquoted.is_empty() {
                let can = connected
                    && !calculating
                    && imports.folder_plan_valid(world)
                    && meshes.iter().filter(|(_, quoted, _)| !quoted).all(|(.., ready)| *ready);
                let label = if calculating {
                    aurora_i18n::tr!("import-calculating")
                } else {
                    aurora_i18n::tr!("import-calculate-price")
                };
                let help = if checking && !calculating {
                    aurora_i18n::tr!("import-check-analyzing-detail")
                } else {
                    aurora_i18n::tr!("import-calculate-help")
                };
                let button = action_button_if(ui, p, "coin-filled", label, ActionKind::Primary, size, can).on_hover_text(help);
                if button.clicked() {
                    // asked by hand: the answer covers more than a fix, so
                    // nothing to compare it with
                    for entry in imports.entries.iter_mut().filter(|e| unquoted.contains(&e.id)) {
                        if let Some(Source::Mesh(draft)) = &mut entry.source {
                            draft.fix_baseline = None;
                            draft.priced_by_hand = true;
                            draft.auto_quote = false;
                        }
                    }
                    // a price already asked this frame (a fix's own,
                    // `auto_quotes`) is asked once: a second request would
                    // retire the first
                    let asked: std::collections::HashSet<Uuid> = actions
                        .iter()
                        .filter_map(|action| match action {
                            Action::Quote(id) => Some(*id),
                            _ => None,
                        })
                        .collect();
                    actions.extend(unquoted.iter().filter(|id| !asked.contains(id)).map(|id| Action::Quote(*id)));
                }
                // something is happening: a spinner beside it while the
                // shape is checked or the price asked (human request,
                // 2026-12-07)
                if (checking || calculating) && busy_elsewhere {
                    ui.add_space(4.0);
                    let (spin, response) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::hover());
                    egui::Spinner::new().size(18.0).color(p.violet_light).paint_at(ui, spin);
                    response.on_hover_text(if calculating {
                        aurora_i18n::tr!("import-calculating")
                    } else {
                        aurora_i18n::tr!("import-check-analyzing")
                    });
                }
            } else {
                let can_upload = connected
                    && !mesh_blocked(imports, connected, world.agent_id)
                    && imports.pending_files.is_none()
                    && imports.folder_plan_valid(world)
                    && count > 0
                    && total.is_some_and(|cost| cost == 0 || world.balance.is_some_and(|b| b >= cost));
                let upload = action_button_if(
                    ui,
                    p,
                    "file-upload-filled",
                    aurora_i18n::tr!("import-upload-all"),
                    // nothing to send: Add files is the main action then
                    if count > 0 { ActionKind::Primary } else { ActionKind::Flat },
                    size,
                    can_upload,
                );
                #[cfg(test)]
                ui.ctx()
                    .data_mut(|data| data.insert_temp(egui::Id::unique("import_upload_action"), (upload.rect, ui.clip_rect(), can_upload)));
                if upload.clicked() {
                    if total != Some(0) || hidden > 0 || (imports.folders.active() && !imports.folder_plan_ready(world)) {
                        imports.confirm = true;
                    } else {
                        actions.push(start_action(imports.choice));
                    }
                }
            }
            ui.add_space(10.0);
            // the price and the line under it, centred as one block on the
            // button beside them (human request, 2026-12-05)
            let strong = egui::FontId::new(17.0, crate::ui::fonts::semibold(ui.ctx()));
            let body = egui::TextStyle::Body.resolve(ui.style());
            let small = egui::TextStyle::Small.resolve(ui.style());
            let lines: Vec<(String, egui::FontId, egui::Color32)> = match total {
                // the total alone: no balance after it (human decision,
                // 2026-12-06)
                Some(cost) => vec![(format!("L$ {cost}"), strong, p.ink)],
                None if !unquoted.is_empty() => vec![
                    (
                        aurora_i18n::tr!("import-not-calculated").to_string(),
                        egui::FontId::new(body.size, crate::ui::fonts::semibold(ui.ctx())),
                        p.muted,
                    ),
                    (aurora_i18n::tr!("import-not-calculated-help").to_string(), small, p.muted),
                ],
                None => vec![(price_label(imports, prices, connected, world.agent_id), body.clone(), p.muted)],
            };
            let Some(message) = message else {
                price_block(ui, lines, size.y, ui.available_width());
                // the preview's three figures while it is hidden, when the row
                // has room for them beside the queue's summary
                if let Some(figures) = figures {
                    footer_figures(ui, p, &figures);
                }
                return;
            };
            // a price always shows; why there is none gives way to a message
            // the row has no room for beside it
            let wide = |text: &str, font: &egui::FontId| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), p.ink).size().x;
            let needed = lines.iter().map(|(text, font, _)| wide(text, font)).fold(0.0, f32::max) + wide(&message, &body);
            // the message's sign, where the row has no room for its words
            let sign = 18.0;
            let words = wide("nnnnnnnn", &body);
            if total.is_some() || needed + 2.0 * ui.spacing().item_spacing.x < ui.available_width() {
                let room = ui.available_width() - sign - ui.spacing().item_spacing.x;
                price_block(ui, lines, size.y, room.max(0.0));
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let label = if ui.available_width() < words {
                    let (rect, response) = ui.allocate_exact_size(Vec2::splat(sign), egui::Sense::hover());
                    paint_icon(ui, "alert-triangle-filled", rect, p.danger);
                    response.on_hover_text(&message)
                } else {
                    // (egui shows a shortened label whole under the pointer)
                    ui.add(egui::Label::new(RichText::new(&message).color(p.danger)).truncate())
                };
                #[cfg(test)]
                ui.ctx()
                    .data_mut(|data| data.insert_temp(egui::Id::unique("import_footer_message"), label.rect));
                #[cfg(not(test))]
                let _ = label;
            });
        });
    });
}

/// Lines right-aligned and centred together on a row of `height`, the
/// strong line's capitals and the small line's tight under it. A line wider
/// than `room` is cut short, and whole under the pointer.
fn price_block(ui: &mut egui::Ui, lines: Vec<(String, egui::FontId, egui::Color32)>, height: f32, room: f32) {
    let gap = 1.0;
    let galleys: Vec<_> = lines
        .into_iter()
        .map(|(text, font, color)| {
            let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(room);
            ui.painter().layout_job(job)
        })
        .collect();
    let width = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max);
    let tall = galleys.iter().map(|g| g.size().y).sum::<f32>() + gap * galleys.len().saturating_sub(1) as f32;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height.max(tall)), egui::Sense::hover());
    if galleys.iter().any(|galley| galley.elided) {
        let whole: Vec<_> = galleys.iter().map(|galley| galley.text()).collect();
        response.on_hover_text(whole.join("\n"));
    }
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique("import_footer_price"), rect));
    let mut y = rect.center().y - tall / 2.0;
    for galley in galleys {
        let at = egui::pos2(rect.right() - galley.size().x, y);
        y += galley.size().y + gap;
        ui.painter().galley(at, galley, egui::Color32::PLACEHOLDER);
    }
}

/// The selected item's figures (land impact and triangles for a mesh),
/// each its value over its name, as the preview's caption shows them; the
/// fee is the price beside them. Left out when the footer has no room for
/// them beside the queue's summary.
fn footer_figures(ui: &mut egui::Ui, p: &Palette, figures: &[(String, String, bool); 3]) {
    let value_font = egui::FontId::new(12.5, crate::ui::fonts::semibold(ui.ctx()));
    let label_font = egui::FontId::proportional(10.0);
    // the fee is known by its name, not its place: a sound's comes last,
    // after Mono
    let fee_label = aurora_i18n::tr!("import-figure-fee");
    let cells: Vec<_> = figures
        .iter()
        .filter(|(_, label, _)| label != fee_label)
        .map(|(value, label, quiet)| {
            let value = ui
                .painter()
                .layout_no_wrap(value.clone(), value_font.clone(), if *quiet { p.muted } else { p.ink });
            let label = ui.painter().layout_no_wrap(label.to_uppercase(), label_font.clone(), p.muted);
            let width = value.size().x.max(label.size().x);
            (value, label, width)
        })
        .collect();
    let gap = 18.0;
    let needed = cells.iter().map(|(.., w)| w + gap).sum::<f32>() + 8.0;
    // what is left of the row once the summary (`composition`), the
    // price and its button are laid out
    if ui.available_width() < needed {
        return;
    }
    ui.add_space(8.0);
    for (value, label, width) in cells.into_iter().rev() {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 34.0), egui::Sense::hover());
        ui.painter().galley(rect.left_top() + Vec2::new(0.0, 2.0), value, p.ink);
        ui.painter()
            .galley(egui::pos2(rect.left(), rect.bottom() - label.size().y - 2.0), label, p.muted);
        ui.add_space(gap);
    }
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique("import_footer_figures"), figures[0].0.clone()));
}

/// A batch folder layout's name.
fn layout_label(layout: crate::imports::folders::Layout) -> &'static str {
    use crate::imports::folders::Layout;
    match layout {
        Layout::Mirror => aurora_i18n::tr!("import-folders-mirror"),
        Layout::Type => aurora_i18n::tr!("import-folders-type"),
        Layout::Flat => aurora_i18n::tr!("import-folders-flat"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::imports::ui::try_band::tests::Fixture;

    fn queue_width_now(f: &Fixture) -> Option<f32> {
        f.ctx().data_mut(|d| d.get_persisted::<f32>(egui::Id::unique(QUEUE_WIDTH)))
    }

    /// Drags the queue's edge by `dx` in steps, through real pointer events.
    fn drag_edge(f: &mut Fixture, dx: f32) {
        f.frame(Vec::new());
        let start = f
            .ctx()
            .data(|d| d.get_temp::<egui::Pos2>(egui::Id::unique("import_queue_edge")))
            .expect("the queue's edge");
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Default::default(),
        };
        f.frame(vec![egui::Event::PointerMoved(start)]);
        f.frame(vec![button(start, true)]);
        let mut at = start;
        for _ in 0..10 {
            at.x += dx / 10.0;
            f.frame(vec![egui::Event::PointerMoved(at)]);
        }
        f.frame(vec![button(at, false)]);
    }

    #[test]
    fn the_queue_edge_drags_wider_and_folds_to_the_rail_and_back() {
        let mut f = Fixture::new();
        // (a drag once froze the viewer: `drag_delta` read inside the data
        // lock)
        let near = |got: Option<f32>, want: f32| got.is_some_and(|w| (w - want).abs() <= 10.0);
        drag_edge(&mut f, 80.0);
        assert!(
            near(queue_width_now(&f), QUEUE + 80.0),
            "wider by the drag: {:?}",
            queue_width_now(&f)
        );
        drag_edge(&mut f, -400.0);
        assert_eq!(queue_width_now(&f), Some(QUEUE_RAIL), "folded below half way to the least");
        drag_edge(&mut f, 50.0);
        assert_eq!(queue_width_now(&f), Some(QUEUE_RAIL), "still a rail short of half way");
        drag_edge(&mut f, 200.0);
        assert!(
            near(queue_width_now(&f), QUEUE_RAIL + 200.0),
            "unfolded with the hand: {:?}",
            queue_width_now(&f)
        );
    }

    #[test]
    fn a_fold_to_the_rail_slides_there_instead_of_jumping() {
        let ctx = egui::Context::default();
        let at = |time: f64, target: f32| {
            let mut out = (0.0, 0.0);
            let output = ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ui| out = queue_slide(ui, target),
            );
            let _ = crate::ui::login::test_output(output);
            out
        };
        assert_eq!(at(0.0, 300.0), (300.0, 1.0), "a width of its own: no slide");
        assert_eq!(at(0.1, 280.0).0, 280.0, "a drag between widths follows the hand at once");
        // folded: from 280 down to the rail over QUEUE_SLIDE, never past it
        let (start, fade) = at(1.0, QUEUE_RAIL);
        assert_eq!(start, 280.0);
        assert!(fade < 0.7, "the rail's layout fades in");
        let mut last = start;
        for step in 1..=10 {
            let (w, _) = at(1.0 + QUEUE_SLIDE * f64::from(step) / 10.0, QUEUE_RAIL);
            assert!(w < last || w == QUEUE_RAIL, "step {step}: {w} after {last}");
            assert!(w >= QUEUE_RAIL);
            if step < 10 {
                assert!(last - w < 120.0, "no jump: {last} → {w}");
            }
            last = w;
        }
        assert_eq!(at(2.0, QUEUE_RAIL), (QUEUE_RAIL, 1.0));
        // unfolded halfway through: it turns back from where it is
        at(3.0, 260.0);
        let (mid, _) = at(3.0 + QUEUE_SLIDE / 2.0, 260.0);
        assert!(mid > QUEUE_RAIL && mid < 260.0);
        let (back, _) = at(3.0 + QUEUE_SLIDE / 2.0 + 0.01, QUEUE_RAIL);
        assert!((back - mid).abs() < 20.0, "turning back starts from {mid}, not from 260: {back}");
    }

    #[test]
    fn a_drag_settles_on_the_rail_or_between_the_least_and_the_most() {
        assert_eq!(queue_snap(100.0, QUEUE_MOST), QUEUE_RAIL);
        assert_eq!(queue_snap(150.0, QUEUE_MOST), QUEUE_LEAST);
        assert_eq!(queue_snap(300.0, QUEUE_MOST), 300.0);
        assert_eq!(queue_snap(900.0, QUEUE_MOST), QUEUE_MOST);
    }

    /// The folder plan leaves a pinned file alone (`imports::pinned`): its
    /// path is its own folder's, not the batch's.
    #[test]
    fn a_pinned_file_shows_its_own_folder() {
        let [root, batch, pin] = [1, 2, 3].map(Uuid::from_u128);
        let mut inventory = crate::world::inventory::Inventory {
            root,
            ..Default::default()
        };
        inventory.created_folders(
            [(root, Uuid::nil()), (batch, root), (pin, root)]
                .map(|(id, parent)| aurora_net::inventory::InvFolder {
                    id,
                    parent,
                    name: "Folder".into(),
                    ..Default::default()
                })
                .into(),
        );
        let mut imports = Imports::default();
        imports.folders.enabled = true;
        imports.folders.destination = batch;
        let mut entry = Entry::new("kiss.png".into(), Err("fixture".into()), Default::default());
        entry.folder = pin;
        let shown = |imports: &Imports| crumbs(imports, &entry, &inventory).last().and_then(|crumb| crumb.id);
        assert_eq!(shown(&imports), Some(batch), "an unpinned file follows the plan");

        imports.pinned.insert(entry.id, pin);

        assert_eq!(shown(&imports), Some(pin));
        assert_eq!(imports.folders.destination, batch);
    }

    /// A folder of the planned path, even one already there, is no
    /// destination to choose: its path would be planned again under it.
    #[test]
    fn a_planned_folder_is_not_a_destination_to_choose() {
        let id = Uuid::new_v4();
        let crumb = |id: Option<Uuid>, planned: bool| Crumb {
            id,
            name: "Pack".into(),
            new: id.is_none(),
            planned,
        };
        assert_eq!(crumb(Some(id), false).choosable(), Some(id));
        assert_eq!(crumb(Some(id), true).choosable(), None, "already there, planned");
        assert_eq!(crumb(None, true).choosable(), None);
    }
}
