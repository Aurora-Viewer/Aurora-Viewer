// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] llui/llfolderview.cpp, llui/llfolderview.h,
//   llui/llfolderviewitem.cpp, llui/llfolderviewitem.h,
//   newview/llinventoryfunctions.cpp, newview/llinventoryfunctions.h,
//   newview/llpanelcontents.cpp, newview/llpanelcontents.h,
//   newview/llpanelobjectinventory.cpp, newview/llpanelobjectinventory.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, contents locks and previews)
//   [Firestorm] newview/skins/default/xui/en/floater_tools.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Contents tab (LLPanelContents + LLPanelObjectInventory,
//! indra/newview/llpanelcontents.cpp / llpanelobjectinventory.cpp,
//! originally LGPL 2.1): the object's inventory with its buttons, filter,
//! item menu, and inventory items dropped on it.

use super::ContentsFilters;
use super::contents_selection;
use crate::build::BuildTool;
use crate::build::contents::{AT_LSL_TEXT, AT_NOTECARD, TaskInventory, item_renameable};
use crate::build::contents_drop;
use crate::theme::Palette;
use crate::ui::inventory::item_icon;
use crate::ui::inventory::permissions::{self, Permissions};
use crate::ui::{menu, widgets};
use crate::world::World;
use aurora_net::build::{TaskItem, perm};
use egui::{RichText, Vec2};
use uuid::Uuid;

/// The Contents list's filtered, ordered rows, kept between frames: rebuilt
/// only when the object, its listing (generation), the filter or the filters
/// change, so a large listing is not cloned and sorted on every frame.
#[derive(Default)]
pub struct Projection {
    object: Option<Uuid>,
    /// The listing's `generation` the order was built for.
    generation: u64,
    filter: String,
    filters: ContentsFilters,
    /// (item id, index in the listing) in list order.
    order: Vec<(Uuid, usize)>,
    /// The ids of `order`, for the selection's own copy.
    ids: Vec<Uuid>,
}

impl Projection {
    /// Rebuild the order when the object, the listing, the filter or the
    /// filters changed. `inv` is the object's listing, if it is known.
    fn ensure(&mut self, object: Uuid, inv: Option<&TaskInventory>, filter: &str, filters: ContentsFilters) {
        let generation = inv.map(|inv| inv.generation).unwrap_or(0);
        if self.object == Some(object) && self.generation == generation && self.filters == filters && self.filter == filter {
            return;
        }
        self.object = Some(object);
        self.generation = generation;
        self.filters = filters;
        self.filter.clear();
        self.filter.push_str(filter);
        self.order.clear();
        self.ids.clear();
        let Some(inv) = inv else { return };
        let mut indices: Vec<usize> = (0..inv.items.len())
            .filter(|&i| {
                let item = &inv.items[i];
                !item.is_folder
                    && filters.matches(item)
                    && (filter.is_empty() || crate::ui::inventory::view::matches_text(&searchable_name(item).to_uppercase(), filter, false))
            })
            .collect();
        // The key function runs once per item, not once per comparison.
        indices.sort_by_cached_key(|&i| crate::natural_order::key(&inv.items[i].name));
        self.order = indices.into_iter().map(|i| (inv.items[i].item_id, i)).collect();
        self.ids = self.order.iter().map(|(id, _)| *id).collect();
    }

    fn len(&self) -> usize {
        self.order.len()
    }

    /// A copy of the ordered ids, for the selection (it keeps its own).
    fn ids(&self) -> Vec<Uuid> {
        self.ids.clone()
    }

    /// (item id, index in the listing) of the row at `index`.
    fn at(&self, index: usize) -> Option<(Uuid, usize)> {
        self.order.get(index).copied()
    }

    /// The row of `id` in the order, if it is shown.
    fn position(&self, id: Uuid) -> Option<usize> {
        self.order.iter().position(|&(row, _)| row == id)
    }
}

/// Localized item name (LLTaskInvFVBridge::getDisplayName). Permissions are
/// displayed with the same compact suffix as the user's inventory.
fn display_name(i: &TaskItem) -> String {
    if i.asset_type == AT_LSL_TEXT && i.name.starts_with("New Script") {
        i.name.replacen("New Script", aurora_i18n::tr!("common-new-script"), 1)
    } else if i.asset_type == AT_NOTECARD && i.name.starts_with("New Notecard") {
        i.name.replacen("New Notecard", aurora_i18n::tr!("common-new-notecard"), 1)
    } else {
        i.name.clone()
    }
}

/// Keep Firestorm's restriction terms searchable after moving them to badges.
fn searchable_name(i: &TaskItem) -> String {
    let mut name = display_name(i);
    for (bit, suffix) in [
        (perm::COPY, aurora_i18n::tr!("build-ui-contents-no-copy")),
        (perm::MODIFY, aurora_i18n::tr!("build-ui-contents-no-modify")),
        (perm::TRANSFER, aurora_i18n::tr!("build-ui-contents-no-transfer")),
    ] {
        if i.owner_mask & bit == 0 {
            name.push_str(suffix);
        }
    }
    name
}

/// "Contents (N items)".
fn root_label(n: usize) -> String {
    aurora_i18n::tr!("contents-count", count = n)
}

pub fn show(ui: &mut egui::Ui, p: &Palette, tool: &mut BuildTool, world: &mut World) {
    let Some(idx) = tool.contents_target(world) else { return };
    let Some(object_id) = world.objects.get(idx).map(|o| o.full_id) else {
        return;
    };
    tool.request_contents(world, idx, false);
    // New Script and Reset Scripts ask to own the object or be in its
    // group (LLPanelContents::getState); deleting an item inside asks only
    // the object's modify right (LLTaskInvFVBridge::isItemRemovable, #3701)
    let editable = tool.contents_editable(world, idx);
    let removable = tool.contents_removable(world, idx);
    let single = tool.roots(world).len() == 1 || tool.sel_prims(world).len() == 1;
    // LLPanelContents::getState: the Lua choice only where the object's region runs SLua
    let lua_region = world
        .objects
        .get(idx)
        .and_then(|o| world.regions.get(&o.key.region))
        .is_some_and(|r| r.lua_scripts);
    let lua = lua_region && tool.ui.new_script_lua.unwrap_or(true);

    let font_size = if super::legacy::active(ui) { 11.0 } else { 12.0 };
    ui.scope(|ui| {
        // one line in every language where the words leave the room: beside the
        // buttons, the filters' icon and the choice of the language
        let gap = ui.spacing().item_spacing.x;
        let beside = 20.0 + if lua_region { script_language_width(ui) + gap } else { 0.0 };
        let labels = [
            aurora_i18n::tr!("common-new-script"),
            aurora_i18n::tr!("build-ui-contents-reset-scripts"),
            aurora_i18n::tr!("build-ui-contents-refresh"),
        ];
        let room = ui.available_width() - beside;
        let fitted = crate::ui::widgets::fit_buttons(ui, &labels, font_size, room);
        let font_size = fitted.unwrap_or(font_size);
        // else each button whole, on as many lines as they take
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        let line = |ui: &mut egui::Ui| {
            if ui
                .add_enabled(
                    editable && single,
                    egui::Button::new(RichText::new(aurora_i18n::tr!("common-new-script")).size(font_size)),
                )
                .clicked()
            {
                tool.new_script(world, idx, lua);
            }
            if lua_region {
                new_script_language(ui, tool, lua);
            }
            if ui
                .add_enabled(
                    editable && single,
                    egui::Button::new(RichText::new(aurora_i18n::tr!("build-ui-contents-reset-scripts")).size(font_size)),
                )
                .clicked()
            {
                tool.reset_scripts(world);
            }
            if ui
                .button(RichText::new(aurora_i18n::tr!("build-ui-contents-refresh")).size(font_size))
                .clicked()
            {
                tool.request_contents(world, idx, true);
            }
            let lit = tool.ui.contents_filters_open || tool.ui.contents_filters.active();
            if crate::ui::widgets::icon_toggle(
                ui,
                p,
                "adjustments-horizontal-filled",
                aurora_i18n::tr!("build-ui-contents-filters"),
                lit,
            ) {
                widgets::flip_floater(ui.ctx(), "build_contents_filters", &mut tool.ui.contents_filters_open);
            }
        };
        if fitted.is_some() {
            ui.horizontal(line);
        } else {
            ui.horizontal_wrapped(line);
        }
    });
    ui.horizontal(|ui| {
        // under New script, as floater_tools.xml stacks them; LLPanelContents::getState:
        // only where the region has CreateTaskInventoryItem
        if ui
            .add_enabled(
                editable && single && BuildTool::contents_create_cap(world, idx),
                egui::Button::new(RichText::new(aurora_i18n::tr!("common-new-notecard")).size(font_size)),
            )
            .clicked()
        {
            tool.new_notecard(world, idx);
        }
        if ui
            .button(RichText::new(aurora_i18n::tr!("common-rights")).size(font_size))
            .on_hover_text(aurora_i18n::tr!("build-ui-contents-change-content-permissions"))
            .clicked()
        {
            widgets::flip_floater(ui.ctx(), "bulk_perms", &mut tool.ui.bulk_perms_open);
        }
        let response = permissions::rights_button(ui, p, &mut tool.ui.contents_rights, 26.0);
        #[cfg(test)]
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::unique("contents-rights-button"), response.rect));
        #[cfg(not(test))]
        let _ = response;
        let width = ui.available_width();
        let search = crate::ui::widgets::search_text_edit(ui, p, &mut tool.ui.contents_filter, |edit| {
            edit.hint_text(aurora_i18n::tr!("build-ui-contents-enter-filter-text"))
                .desired_width(width)
        });
        #[cfg(test)]
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::unique("contents-search-field"), search.rect));
        #[cfg(not(test))]
        let _ = search;
    });
    let inv = tool.contents.objects.get(&object_id);
    let loading = inv.is_some_and(|inv| inv.loading && inv.items.is_empty());
    let item_count = inv.map(|inv| inv.items.iter().filter(|i| !i.is_folder).count()).unwrap_or(0);
    let filter = tool.ui.contents_filter.trim().to_uppercase();
    let filters = tool.ui.contents_filters;
    tool.ui.contents_projection.ensure(object_id, inv, &filter, filters);
    tool.ui
        .contents_selection
        .sync(object_id, tool.ui.contents_projection.ids(), ui.layer_id());
    let total = tool.ui.contents_projection.len();
    let owned = crate::build::task_inventory::owned(world, object_id, tool.props.get(&object_id));
    // Fill the bounded section viewport, including after a user resize.
    // The list also accepts inventory drops; only its frame margins sit outside it.
    let height = (ui.clip_rect().bottom() - ui.cursor().top() - 8.0).max(40.0);
    let frame = egui::Frame::new()
        .fill(p.field.gamma_multiply(0.72))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(4);
    let zone = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        widgets::inventory_spacing(ui);
        let background = ui.interact(
            egui::Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), height)),
            contents_selection::focus_id(object_id),
            egui::Sense::click(),
        );
        if background.clicked() {
            background.request_focus();
            tool.ui.contents_selection.items.clear();
        }
        // One row per item, the root folder first, at a fixed pitch: only the
        // rows in sight are built (ScrollArea::show_rows).
        let row_height = ui.spacing().interact_size.y;
        // Reveal a selection a cleared search left out of sight (row 0 is the
        // root folder).
        let selected_row = tool
            .ui
            .contents_selection
            .items
            .iter()
            .next()
            .and_then(|id| tool.ui.contents_projection.position(*id))
            .map(|index| index + 1);
        let area = crate::ui::widgets::search_scroll_to_row(
            ui,
            crate::ui::scroll_area::ScrollArea::both()
                .id_salt("task_contents_list")
                .max_width(ui.available_width())
                .max_height(height)
                .min_scrolled_height((height - ui.spacing().scroll.allocated_width()).max(40.0))
                .auto_shrink([false, false]),
            selected_row,
            row_height,
        );
        let pitch = row_height + ui.spacing().item_spacing.y;
        area.show_rows(ui, row_height, total + 1, |ui, rows| {
            let visible = rows.clone();
            for row in rows {
                if row == 0 {
                    let items = tool.contents.objects.get(&object_id).map(|inv| inv.items.as_slice()).unwrap_or(&[]);
                    root_row(ui, p, world, object_id, items, item_count, loading, owned);
                } else if let Some(item) = row_item(tool, object_id, row - 1) {
                    item_row(ui, p, tool, world, idx, object_id, &item, removable);
                }
            }
            // A renamer scrolled out of sight keeps its row drawn, so it keeps
            // the keyboard (as ui/inventory/rows.rs does).
            if let Some(item_id) = tool.ui.rename.as_ref().filter(|r| r.object == object_id).map(|r| r.item)
                && let Some(index) = tool.ui.contents_projection.position(item_id)
                && !visible.contains(&(index + 1))
                && let Some(item) = row_item(tool, object_id, index)
            {
                let top = row_top(ui.max_rect().top(), index + 1, visible.start, pitch);
                let rect = egui::Rect::from_min_size(egui::pos2(ui.max_rect().left(), top), egui::vec2(ui.max_rect().width(), row_height));
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                    item_row(ui, p, tool, world, idx, object_id, &item, removable);
                });
            }
            // The faint line along the items, under the root folder:
            // `egui::Ui::indent` drew it before the rows were virtualized
            // (as ui/inventory/rows.rs::guides does for the user inventory).
            if total > 0 && ui.visuals().indent_has_left_vline {
                let x = ui.max_rect().left() + 0.5 * ui.spacing().indent;
                let first = row_top(ui.max_rect().top(), 1, visible.start, pitch);
                let last = row_top(ui.max_rect().top(), total, visible.start, pitch);
                ui.painter().line_segment(
                    [egui::pos2(x, first), egui::pos2(x, last + row_height - 2.0)],
                    ui.visuals().widgets.noninteractive.bg_stroke,
                );
            }
        });
    });
    if ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|pos| !zone.response.rect.contains(pos)))
        && !egui::Popup::is_any_open(ui.ctx())
    {
        ui.memory_mut(|m| m.surrender_focus(contents_selection::focus_id(object_id)));
    }
    contents_selection::finish_if_hidden_or_blurred(ui.ctx(), tool, world);
    if demo_enabled() {
        ui.ctx().data_mut(|d| d.insert_temp(demo_zone_id(), zone.response.rect));
    }
    // egui's generic drop zone replaces the frame fill with a button color.
    // Keep the inventory surface and show a border while cargo is over it.
    if egui::DragAndDrop::has_any_payload(ui.ctx()) && zone.response.contains_pointer() {
        let carried = crate::ui::inventory::drag::carried_ids(ui.ctx());
        let ctrl = ui.input(|i| i.modifiers.ctrl);
        // Items, folders and selections alike (LLTaskCategoryBridge::dragOrDrop),
        // all of them accepted or none.
        let check = carried
            .as_ref()
            .map(|ids| tool.ui.contents_drop.check(world, ids, idx, ctrl, contents_drop::Target::Panel));
        let allowed = check.is_some_and(|c| c.is_ok());
        ui.painter().rect_stroke(
            zone.response.rect,
            ui.visuals().window_corner_radius,
            egui::Stroke::new(1.0, if allowed { p.violet_light } else { p.muted_dim }),
            egui::StrokeKind::Inside,
        );
        if carried.is_some() {
            crate::ui::inventory::drag::feedback(
                ui.ctx(),
                if allowed {
                    egui::CursorIcon::Copy
                } else {
                    egui::CursorIcon::NotAllowed
                },
            );
        }
        if let Some(ids) = carried
            && ui.input(|i| i.pointer.button_released(egui::PointerButton::Primary))
        {
            egui::DragAndDrop::clear_payload(ui.ctx());
            match contents_drop::plan(world, &ids, idx, ctrl, contents_drop::Target::Panel) {
                Ok(drops) => tool.drop_inventory(world, idx, drops),
                Err(reason) => tool.status = contents_drop::reason_text(reason).into(),
            }
        }
    }
}

/// Top of the list's row `row`, from the first row built (`first`, drawn at
/// `top`) and the rows' pitch. A row before the first one is above it.
fn row_top(top: f32, row: usize, first: usize, pitch: f32) -> f32 {
    top + (row as f32 - first as f32) * pitch
}

/// The item a virtualized row shows, cloned only while its row is built.
fn row_item(tool: &BuildTool, object_id: Uuid, index: usize) -> Option<TaskItem> {
    let (id, at) = tool.ui.contents_projection.at(index)?;
    let inv = tool.contents.objects.get(&object_id)?;
    inv.items.get(at).filter(|it| it.item_id == id).cloned()
}

/// The root "Contents" folder row (LLTaskCategoryBridge::startDrag): it
/// carries the whole contents onto an inventory folder, whatever the list's
/// filter shows. A fixed height keeps the virtualized rows' pitch.
#[allow(clippy::too_many_arguments)]
fn root_row(ui: &mut egui::Ui, p: &Palette, world: &World, object_id: Uuid, items: &[TaskItem], count: usize, loading: bool, owned: bool) {
    let row = ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), ui.spacing().interact_size.y),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.horizontal(|ui| {
                let open_icon = if loading { "folder-filled" } else { "folder-open-filled" };
                if let Some(t) = crate::ui::icons::global(open_icon) {
                    ui.add(egui::Image::new(&t).fit_to_exact_size(Vec2::splat(16.0)).tint(p.violet_light));
                }
                let title = if loading {
                    aurora_i18n::tr!("build-ui-contents-loading-contents").to_owned()
                } else {
                    root_label(count)
                };
                ui.add(egui::Label::new(RichText::new(title).size(13.0).color(p.ink)).selectable(false));
            })
            .response
            .rect
        },
    );
    let root = ui
        .interact(
            row.inner,
            egui::Id::unique(("task_contents_root", object_id)),
            egui::Sense::click_and_drag(),
        )
        .on_hover_ui(|ui| {
            ui.label(aurora_i18n::tr!("common-object-contents"));
            ui.label(aurora_i18n::tr!("contents-root-drag-tip"));
        });
    if !loading {
        crate::ui::inventory::task_drop::root_source(ui, &root, world, object_id, items, owned);
    }
}

/// `AURORA_DEMO_CONTENTS_DROP=panel…` carries inventory onto the list.
fn demo_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_DEMO").as_deref() == Ok("1") && std::env::var_os("AURORA_DEMO_CONTENTS_DROP").is_some())
}

fn demo_zone_id() -> egui::Id {
    egui::Id::unique("contents_drop_demo_zone")
}

/// Where the Contents list was drawn, for the demo pointer.
pub(crate) fn demo_zone(ctx: &egui::Context) -> Option<egui::Rect> {
    ctx.data(|d| d.get_temp(demo_zone_id()))
}

#[allow(clippy::too_many_arguments)]
fn item_row(
    ui: &mut egui::Ui,
    p: &Palette,
    tool: &mut BuildTool,
    world: &mut World,
    idx: usize,
    object_id: uuid::Uuid,
    item: &TaskItem,
    removable: bool,
) {
    // the seat held by RLVa takes nothing in and lets nothing out, but its
    // items keep their names and their scripts their switch
    let items_editable = removable || tool.contents_items_editable(world, idx);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        widgets::inventory_spacing(ui);
        // Items are indented under the root folder, as LLPanelObjectInventory does.
        ui.add_space(ui.spacing().indent);
        if let Some(t) = crate::ui::icons::global(item_icon(item.asset_type as i32, item.inv_type as i32, item.flags)) {
            let color = crate::ui::inventory::item_icon_color(item.asset_type as i32, item.inv_type as i32, p);
            ui.add(egui::Image::new(&t).fit_to_exact_size(Vec2::splat(16.0)).tint(color));
        } else {
            ui.add_space(16.0);
        }
        // renaming in place
        if contents_selection::rename_row(ui, tool, world, object_id, item.item_id) {
            return;
        }
        let running = tool.contents.running.get(&(object_id, item.item_id)).copied();
        let mut name = display_name(item);
        if item.asset_type == AT_LSL_TEXT && running.is_some_and(|r| !r.0) {
            name.push_str(aurora_i18n::tr!("build-ui-contents-stopped"));
        }
        let permissions = Permissions::new(item.owner_mask, item.next_owner_mask);
        let selected = tool.ui.contents_selection.object == Some(object_id) && tool.ui.contents_selection.items.contains(&item.item_id);
        // LLFolderViewItem::draw (Firestorm, indra/llui/llfolderviewitem.cpp) fills a
        // selected row while its panel has the keyboard, and draws the
        // highlight as an outline once focus has moved (another window, for
        // example). A filled row is the one Delete will act on.
        let focused = ui.memory(|m| m.has_focus(contents_selection::focus_id(object_id)));
        let r = ui
            .push_id(("task_item", object_id, item.item_id), |ui| {
                permissions.row_with_rights(ui, p, &name, selected && focused, tool.ui.contents_rights)
            })
            .inner
            .on_hover_ui(|ui| {
                ui.label(&name);
                if !item.description.is_empty() {
                    ui.label(&item.description);
                }
                widgets::divider(ui, p);
                ui.label(permissions.tooltip());
            });
        if r.clicked() || r.secondary_clicked() {
            tool.ui
                .contents_selection
                .select(ui, object_id, item.item_id, r.secondary_clicked());
        }
        if selected && !focused {
            ui.painter().rect_stroke(
                r.rect,
                ui.visuals().widgets.inactive.corner_radius,
                egui::Stroke::new(1.0, p.violet),
                egui::StrokeKind::Inside,
            );
        }
        widgets::reveal_search_selection(ui, &r, selected);
        if r.drag_started() && !selected {
            tool.ui.contents_selection.select(ui, object_id, item.item_id, false);
        }
        let item_modify = item_renameable(world, item);
        // The transfer rule and the clone are only needed under the pointer.
        if r.hovered() || r.dragged() || r.drag_started() || r.is_pointer_button_down_on() {
            // A selected row carries the whole selection (LLFolderView::startDrag).
            let dragged = if r.hovered() || r.drag_started() || r.dragged() {
                contents_selection::acted_on(tool, object_id, item)
            } else {
                vec![item.clone()]
            };
            crate::ui::inventory::task_drop::source(
                ui,
                &r,
                world,
                object_id,
                &dragged,
                crate::build::task_inventory::owned(world, object_id, tool.props.get(&object_id)),
            );
        }
        let script = item.asset_type == AT_LSL_TEXT;
        let preview =
            matches!(item.asset_type, 0 | 1 | 20) && item.to_inv_item().is_some_and(|it| tool.task_preview_offered(world, idx, &it));
        menu::context_menu(&r, p, |ui| {
            let taken = contents_selection::acted_on(tool, object_id, item);
            let transfers: Result<Vec<_>, _> = taken.iter().map(|it| tool.task_transfer_kind(world, object_id, it)).collect();
            let can_take = transfers.is_ok();
            // LLTaskInvFVBridge::buildContextMenu: RLVa keeps the item closed
            // (@viewnote, @viewscript, @viewtexture, a locked attachment).
            let closed = (script || item.asset_type == 7 || preview) && world.rlva_task_open_blocked(idx, i32::from(item.asset_type));
            let can_open = (script || item.asset_type == 7 || preview) && !closed;
            let no_open = if closed {
                aurora_i18n::tr!("rlva-blocked")
            } else if can_open {
                ""
            } else {
                aurora_i18n::tr!("build-ui-contents-opening-items-inside-an-object-is-not-available-yet")
            };
            if menu::item_tip(ui, p, "folder-open-filled", aurora_i18n::tr!("common-open"), can_open, no_open) {
                if script {
                    tool.ui.requests.push(super::Request::Script {
                        object: object_id,
                        item: item.item_id,
                    });
                } else {
                    tool.ui.open_notecard = Some((object_id, item.item_id));
                }
            }
            // Every selected item gets its own window (LLInventoryAction::doToSelected "task_properties";
            // the Legacy Viewer tabs them in one window, see item_properties::show).
            if menu::item(ui, p, "info-circle-filled", aurora_i18n::tr!("common-properties")) {
                tool.open_task_items_properties(object_id, &taken);
            }
            if menu::item_if(
                ui,
                p,
                "pencil-filled",
                aurora_i18n::tr!("common-rename"),
                items_editable && item_modify && tool.ui.contents_selection.items.len() == 1,
            ) {
                contents_selection::begin_rename(tool, world, object_id, item.item_id);
            }
            if menu::item_if(ui, p, "trash-filled", aurora_i18n::tr!("common-delete"), removable) {
                contents_selection::delete_selected(tool, world);
            }
            // a no-copy item leaves the object: the row says so
            let moves = transfers.as_ref().is_ok_and(|kinds| {
                kinds
                    .iter()
                    .any(|kind| matches!(kind, crate::build::task_inventory::TransferKind::Move { .. }))
            });
            let take = if moves {
                aurora_i18n::tr!("task-transfer-move-menu")
            } else {
                aurora_i18n::tr!("build-ui-contents-copy-to-inventory")
            };
            let take_tip = aurora_i18n::tr!("contents-copy-selection-tip");
            if menu::item_tip(ui, p, "briefcase-filled", take, can_take, take_tip) {
                tool.copy_contents_to_inventory(world, idx, &taken);
            }
            if item.asset_type == AT_LSL_TEXT {
                menu::separator(ui, p);
                let on = tool.script_running_for_menu(object_id, item.item_id);
                let (icon, label) = if on {
                    ("player-stop-filled", aurora_i18n::tr!("common-stop"))
                } else {
                    ("player-play-filled", aurora_i18n::tr!("build-ui-contents-run"))
                };
                if menu::item_if(ui, p, icon, label, items_editable) {
                    tool.set_script_running(world, idx, item.item_id, !on);
                }
            }
        });
        if r.double_clicked() {
            if script {
                tool.ui.requests.push(super::Request::Script {
                    object: object_id,
                    item: item.item_id,
                });
            } else if item.asset_type == 7 || preview {
                tool.ui.open_notecard = Some((object_id, item.item_id));
            } else if items_editable && item_modify {
                contents_selection::begin_rename(tool, world, object_id, item.item_id);
            }
        }
    });
}

/// The least width of the choice below.
const SCRIPT_LANGUAGE_WIDTH: f32 = 56.0;

fn script_language_label(lua: bool) -> &'static str {
    if lua {
        aurora_i18n::tr!("script-target-luau")
    } else {
        aurora_i18n::tr!("build-ui-contents-script-lsl")
    }
}

/// How wide the choice below gets, whichever language it shows: wider than its
/// least width where the interface's text is large (a drop-down writes in the
/// body's letters, a button in its own).
fn script_language_width(ui: &egui::Ui) -> f32 {
    let label = |lua| {
        egui::WidgetText::from(script_language_label(lua))
            .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body)
            .size()
            .x
    };
    let spacing = ui.spacing();
    let beside = spacing.icon_spacing + spacing.icon_width + 2.0 * spacing.button_padding.x;
    SCRIPT_LANGUAGE_WIDTH.max(label(false).max(label(true)) + beside)
}

/// The language of "New script" on a region with SLua (the `button new
/// script` combo of floater_tools.xml: LSL or Lua).
fn new_script_language(ui: &mut egui::Ui, tool: &mut BuildTool, lua: bool) {
    let mut chosen = lua;
    egui::ComboBox::from_id_salt("contents_new_script_language")
        .selected_text(script_language_label(lua))
        .width(SCRIPT_LANGUAGE_WIDTH)
        .show_ui(ui, |ui| {
            for option in [false, true] {
                ui.selectable_value(&mut chosen, option, script_language_label(option));
            }
        })
        .response
        .on_hover_text(aurora_i18n::tr!("build-ui-contents-script-language"));
    if chosen != lua {
        tool.ui.new_script_lua = Some(chosen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The room kept for the choice of the script language is what it takes,
    /// also where the interface's text is large.
    #[test]
    fn the_script_language_gets_the_room_it_takes() {
        for size in [10.0, 12.5, 18.0, 25.0] {
            let ctx = egui::Context::default();
            ctx.global_style_mut(|style| {
                style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(size));
            });
            let (mut kept, mut taken) = (0.0, 0.0_f32);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.horizontal(|ui| {
                    kept = script_language_width(ui);
                    for lua in [false, true] {
                        let left = ui.cursor().left();
                        ui.push_id(lua, |ui| new_script_language(ui, &mut BuildTool::default(), lua));
                        taken = taken.max(ui.min_rect().right() - left);
                    }
                });
            });
            out.textures_delta.clear();
            assert!((kept - taken).abs() < 1.0, "text of {size}: {kept} kept, {taken} taken");
        }
    }

    /// A row scrolled out by the top is placed above the first row built (a
    /// renamer there keeps the keyboard), one scrolled out by the bottom
    /// below it.
    #[test]
    fn a_row_out_of_sight_is_placed_from_the_first_row_built() {
        assert_eq!(row_top(100.0, 10, 10, 20.0), 100.0);
        assert_eq!(row_top(100.0, 12, 10, 20.0), 140.0);
        assert_eq!(row_top(100.0, 3, 10, 20.0), -40.0, "above the rows in sight");
    }

    /// The cached order keeps the natural sort, rebuilds on the filter and
    /// on a new listing (generation), so the list does not sort every frame.
    #[test]
    fn the_projection_orders_by_name_and_follows_the_filter_and_listing() {
        let object = uuid::Uuid::from_u128(9);
        let mut inv = TaskInventory::default();
        inv.generation = 1;
        inv.items = ["Pose 10", "Pose 2", "Pose 1"]
            .iter()
            .enumerate()
            .map(|(i, name)| TaskItem {
                item_id: uuid::Uuid::from_u128(1000 + i as u128),
                name: (*name).into(),
                owner_mask: perm::COPY | perm::MODIFY | perm::TRANSFER,
                ..Default::default()
            })
            .collect();
        let mut p = Projection::default();
        p.ensure(object, Some(&inv), "", ContentsFilters::default());
        assert_eq!(
            p.ids(),
            [1002, 1001, 1000].map(uuid::Uuid::from_u128),
            "natural order: Pose 1, 2, 10"
        );
        assert_eq!(p.len(), 3);
        assert_eq!(p.position(uuid::Uuid::from_u128(1000)), Some(2));
        // The filter rebuilds the order.
        p.ensure(object, Some(&inv), "POSE 2", ContentsFilters::default());
        assert_eq!(p.ids(), [uuid::Uuid::from_u128(1001)]);
        // A new listing (generation) rebuilds it: names and count changed.
        inv.generation += 1;
        inv.items = ["Beta", "Alpha"]
            .iter()
            .enumerate()
            .map(|(i, name)| TaskItem {
                item_id: uuid::Uuid::from_u128(2000 + i as u128),
                name: (*name).into(),
                owner_mask: perm::COPY | perm::MODIFY | perm::TRANSFER,
                ..Default::default()
            })
            .collect();
        p.ensure(object, Some(&inv), "", ContentsFilters::default());
        assert_eq!(p.ids(), [2001, 2000].map(uuid::Uuid::from_u128), "the new listing, sorted");
        assert_eq!(p.len(), 2);
    }

    #[test]
    fn double_click_opens_scripts_and_notecards_even_read_only_and_never_starts_renaming() {
        for (asset_type, editable) in [(7, true), (7, false), (AT_LSL_TEXT, true), (AT_LSL_TEXT, false)] {
            let ctx = egui::Context::default();
            let p = crate::theme::Theme::default().palette();
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            let mut tool = BuildTool::default();
            let object = uuid::Uuid::from_u128(1);
            let item = TaskItem {
                item_id: uuid::Uuid::from_u128(2),
                name: "Note".into(),
                asset_type,
                owner_mask: perm::COPY | perm::MODIFY | perm::TRANSFER,
                ..Default::default()
            };
            let mut time = 0.0;
            let mut frame = |events: Vec<egui::Event>, tool: &mut BuildTool| {
                time += 0.04;
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 400.0))),
                        time: Some(time),
                        focused: true,
                        events,
                        ..Default::default()
                    },
                    |ui| item_row(ui, &p, tool, &mut world, 0, object, &item, editable),
                );
                // This headless test inspects shapes without uploading textures.
                output.textures_delta.clear();
                output
            };
            let output = frame(Vec::new(), &mut tool);
            let pos = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::epaint::Shape::Text(t) if t.galley.text().starts_with("Note ") => Some(t.pos + t.galley.size() * 0.5),
                    _ => None,
                })
                .expect("note row");
            for _ in 0..2 {
                for pressed in [true, false] {
                    frame(
                        vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        &mut tool,
                    );
                }
            }
            if asset_type == AT_LSL_TEXT {
                assert!(tool.ui.open_notecard.is_none());
                assert_eq!(tool.ui.requests.len(), 1);
                assert!(matches!(
                    tool.ui.requests.first(),
                    Some(super::super::Request::Script { object: opened, item: opened_item })
                    if *opened == object && *opened_item == item.item_id
                ));
            } else {
                assert_eq!(tool.ui.open_notecard, Some((object, item.item_id)));
                assert!(tool.ui.requests.is_empty());
            }
            assert!(tool.ui.rename.is_none());
            assert_eq!(tool.ui.contents_selection.object, Some(object));
            assert_eq!(tool.ui.contents_selection.items, std::collections::HashSet::from([item.item_id]));
        }
    }

    #[test]
    fn labels() {
        assert_eq!(root_label(0), aurora_i18n::tr!("contents-count", count = 0));
        assert_eq!(root_label(3), aurora_i18n::tr!("contents-count", count = 3));
        let i = TaskItem {
            name: "New Script".into(),
            asset_type: AT_LSL_TEXT,
            owner_mask: perm::COPY | perm::MODIFY,
            ..Default::default()
        };
        assert_eq!(display_name(&i), aurora_i18n::tr!("common-new-script"));
        assert!(searchable_name(&i).contains(aurora_i18n::tr!("build-ui-contents-no-transfer")));
    }
}
