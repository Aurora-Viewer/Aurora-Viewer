//! Unified and type-specific windows share the existing per-asset inspectors.

use super::*;

/// The queue is an Aurora addition to the Legacy Viewer's material editor
/// (floater_material_editor.xml); keep its width with each window's layout.
fn queue_width(ui: &mut egui::Ui, window: Choice, height: f32) -> (f32, bool) {
    let available = ui.available_width();
    let gap = ui.spacing().item_spacing.x * 2.0 + 1.0;
    let usable = (available - gap).max(1.0);
    let minimum = 176.0_f32.min(usable * 0.4);
    let maximum = (usable - 320.0).max(minimum);
    let default = (available - 840.0).clamp(176.0, 228.0).clamp(minimum, maximum);
    let key = egui::Id::unique(window.window_id()).with("queue_width");
    let mut width = ui
        .ctx()
        .data_mut(|data| data.get_persisted::<f32>(key))
        .filter(|width| width.is_finite())
        .unwrap_or(default)
        .clamp(minimum, maximum);
    let start = ui.next_widget_position();
    let handle = egui::Rect::from_center_size(
        egui::pos2(start.x + width + ui.spacing().item_spacing.x + 0.5, start.y + height * 0.5),
        Vec2::new(8.0, height),
    );
    let response = ui
        .interact(handle, key.with("resize"), egui::Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
        .on_hover_text(aurora_i18n::tr!("import-queue-resize"));
    #[cfg(test)]
    ui.ctx().data_mut(|data| data.insert_temp(key.with("handle"), handle));
    let origin_key = key.with("drag_origin");
    if response.double_clicked() {
        ui.ctx().data_mut(|data| data.remove::<f32>(key));
        width = default;
    } else if response.dragged()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        // Anchor to the press, so repeated layout passes cannot apply a delta twice.
        let origin = ui.ctx().data(|data| data.get_temp::<Vec2>(origin_key)).unwrap_or_else(|| {
            let origin = Vec2::new(width, ui.input(|input| input.pointer.press_origin()).unwrap_or(pointer).x);
            ui.ctx().data_mut(|data| data.insert_temp(origin_key, origin));
            origin
        });
        width = (origin.x + pointer.x - origin.y).clamp(minimum, maximum);
        ui.ctx().data_mut(|data| data.insert_persisted(key, width));
    }
    if !ui.input(|input| input.pointer.primary_down()) {
        ui.ctx().data_mut(|data| data.remove::<Vec2>(origin_key));
    }
    (width, response.hovered() || response.dragged())
}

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
    let window = imports.window_choice();
    let unified = window == Choice::Bulk;
    let window_id = egui::Id::unique(window.window_id());
    if imports.demo_started && !imports.launcher_open && imports.preview_zoom.is_none() {
        ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, window_id));
    }
    let (size, min_size) = dimensions(window);
    let title = if unified {
        aurora_i18n::tr!("import-window-title").to_owned()
    } else {
        aurora_i18n::tr!("import-type-title", type = window.label())
    };
    let offset = window.window_index().map_or(0.0, |index| 24.0 * index as f32);
    let mut floater = Floater::new(window.window_id(), title, IMPORT_POSITION + Vec2::splat(offset), size).steady_size();
    floater.min_size = min_size;
    floater.show(ctx, p, &mut open, |ui| {
        let height = ui.available_height().max(100.0);
        let (files_width, resizing_queue) = queue_width(ui, window, height);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(Vec2::new(files_width, height), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(files_width);
                queue::show(ui, p, imports, height, busy, actions);
            });
            let (separator, _) = ui.allocate_exact_size(Vec2::new(1.0, height), egui::Sense::hover());
            let stroke = if resizing_queue {
                widgets::border_stroke(p, egui::Stroke::new(1.0, p.violet_light))
            } else {
                widgets::divider_stroke(p)
            };
            ui.painter().vline(separator.center().x, separator.y_range(), stroke);
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width().max(1.0), height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    let (bounds, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), egui::Sense::hover());
                    let mut right = ui.new_child(egui::UiBuilder::new().id_salt("import_right_pane").max_rect(bounds));
                    right.set_clip_rect(bounds.intersect(ui.clip_rect()));
                    let ui = &mut right;
                    let mut tab = if unified {
                        imports.tab as usize
                    } else {
                        usize::from(imports.tab == Tab::Permissions)
                    };
                    let unified_tabs = [
                        (aurora_i18n::tr!("import-tab-batch"), true),
                        (aurora_i18n::tr!("import-tab-folder"), true),
                        (aurora_i18n::tr!("import-tab-permissions"), true),
                    ];
                    let type_tabs = [
                        (aurora_i18n::tr!("import-tab-batch"), true),
                        (aurora_i18n::tr!("import-tab-permissions"), true),
                    ];
                    let tabs: &[(&str, bool)] = if unified { &unified_tabs } else { &type_tabs };
                    widgets::tabs(ui, p, &mut tab, tabs);
                    imports.tab = match (unified, tab) {
                        (true, 1) => Tab::Folder,
                        (true, 2) | (false, 1) => Tab::Permissions,
                        _ => Tab::Batch,
                    };
                    widgets::divider(ui, p);
                    if imports.tab != Tab::Permissions {
                        folder_panel::destination_row(ui, p, imports, prefs, world, inventory_prefs, busy);
                        widgets::divider(ui, p);
                    }
                    let remaining = egui::Rect::from_min_max(ui.next_widget_position(), bounds.max);
                    let has_footer = imports.tab != Tab::Permissions;
                    let footer_key = window_id.with("tab_footer_height");
                    let footer_height = if has_footer {
                        ctx.data(|data| data.get_temp::<f32>(footer_key))
                            .unwrap_or(52.0)
                            .min((remaining.height() - 100.0).max(0.0))
                    } else {
                        0.0
                    };
                    let content =
                        egui::Rect::from_min_max(remaining.min, egui::pos2(remaining.right(), remaining.bottom() - footer_height));
                    let mut content_ui = ui.new_child(egui::UiBuilder::new().id_salt("import_tab_content").max_rect(content));
                    content_ui.set_clip_rect(content.intersect(ui.clip_rect()));
                    let height = content.height();
                    {
                        let ui = &mut content_ui;
                        match imports.tab {
                            Tab::Folder => {
                                egui::ScrollArea::vertical()
                                    .id_salt("import_folders_tab")
                                    .max_height(height)
                                    .show(ui, |ui| {
                                        folder_panel::show(ui, p, imports, world, height.max(500.0), busy);
                                    });
                            }
                            Tab::Permissions => {
                                egui::ScrollArea::both()
                                    .id_salt("import_permissions_tab")
                                    .max_height(height)
                                    .show(ui, |ui| {
                                        ui.add_enabled_ui(!busy, |ui| permission_panel::show(ui, p, prefs));
                                    });
                            }
                            Tab::Batch => {
                                let mesh_inspector = imports
                                    .active
                                    .and_then(|id| imports.entries.iter().find(|e| e.id == id))
                                    .is_some_and(|entry| !entry.local && matches!(entry.source, Some(Source::Mesh(_))));
                                // the details stay in their column: while the scroll bar
                                // slides in, rows a frame behind its strip would otherwise
                                // widen the window a little each frame
                                let column = egui::Rect::from_min_max(ui.next_widget_position(), ui.max_rect().max);
                                let mut column_ui = ui.new_child(
                                    egui::UiBuilder::new()
                                        .max_rect(column)
                                        .layout(egui::Layout::top_down(egui::Align::Min)),
                                );
                                column_ui.set_clip_rect(column.intersect(ui.clip_rect()));
                                if mesh_inspector {
                                    // Mesh owns a bounded viewport between its header and summary.
                                    // An outer scroll bar would feed its width back into that layout.
                                    details(&mut column_ui, p, imports, prefs, prices, actions, busy);
                                } else {
                                    egui::ScrollArea::vertical()
                                        .id_salt("import_details")
                                        .max_height(height)
                                        .show(&mut column_ui, |ui| details(ui, p, imports, prefs, prices, actions, busy));
                                }
                                ui.allocate_rect(column_ui.min_rect().intersect(column), egui::Sense::hover());
                            }
                        }
                    }
                    if has_footer {
                        let footer_rect = egui::Rect::from_min_max(egui::pos2(remaining.left(), content.bottom()), remaining.max);
                        let mut footer_ui = ui.new_child(egui::UiBuilder::new().id_salt("import_tab_footer").max_rect(footer_rect));
                        footer_ui.set_clip_rect(footer_rect.intersect(ui.clip_rect()));
                        let measured = footer::show(&mut footer_ui, p, imports, prefs, world, prices, actions);
                        ctx.data_mut(|data| data.insert_temp(footer_key, measured));
                    }
                },
            );
        });
    });
    if imports.open && !open {
        imports.cancel_file_picker(window);
    }
    imports.open = open;
}

/// The selected entry's settings, by its type: the body of the details
/// column, shared by the import window and the type windows.
pub(super) fn details(
    ui: &mut egui::Ui,
    p: &Palette,
    imports: &mut Imports,
    prefs: &mut Preferences,
    prices: &Prices,
    actions: &mut Vec<Action>,
    busy: bool,
) {
    let live = imports.active.and_then(|id| imports.live_status(id));
    let column = prefs.preview_column(imports.demo_started);
    let (play_request, possible) = (imports.play_request, imports.own_stage_possible);
    // read before the entry is borrowed from the queue
    let demo = studio::demo_checks(imports);
    if let Some(entry) = imports.active.and_then(|id| imports.entries.iter_mut().find(|e| e.id == id)) {
        apply_preview_colors(&mut entry.view, p, prefs);
        let metadata = (entry.name.clone(), entry.description.clone(), entry.folder);
        let preview_generation = entry.preview_generation;
        let preview_error = entry.preview_error.clone();
        // a local preview's refresh switch is in the try band at the foot
        // of the settings column (try_band), beside the other ways to show it
        // The footer only says that a file has an error: its reason is here.
        if let Status::Error(error) = &entry.status
            && *error != imports.message
        {
            ui.add(egui::Label::new(egui::RichText::new(error).size(12.0).color(p.danger)).wrap());
        }
        if let Status::Done(item) = entry.status
            && flat_button(ui, p, aurora_i18n::tr!("import-open-inventory")).clicked()
        {
            actions.push(Action::Open(item));
        }
        if entry.source.is_some()
            && matches!(entry.status, Status::Error(_))
            && tool_button(ui, p, aurora_i18n::tr!("import-restore-draft"), !busy).clicked()
        {
            actions.push(Action::RestoreDraft(entry.id));
        }
        ui.add_enabled_ui(!busy && matches!(entry.status, Status::Ready), |ui| {
            // the preview column hidden: its model and player come here, at
            // the top (human request, 2026-12-05)
            if !column && matches!(entry.source, Some(Source::Animation { .. })) {
                let active = entry.player.request.is_some() && entry.player.request == play_request;
                super::animation_controls::preview_card(ui, p, entry, prefs, active, possible, actions);
            }
            // and the sound's player, compact (human request, 2026-12-06)
            if !column && let Some(Source::Sound(source)) = &entry.source {
                sound_panel::preview_card(ui, p, entry.id, source, &mut entry.sound, actions);
            }
            if entry.source.is_some() && !entry.local {
                if demo.as_deref() == Some("answered") && entry.checks.fixed.is_empty() && entry.checks.skipped.is_empty() {
                    for check in crate::imports::checks::open(entry, imports.sound_limit, prices) {
                        crate::imports::checks::fix(entry, check, prefs.limit_texture_size, actions);
                    }
                }
                let demo_analyzing = demo.as_deref() == Some("analyzing");
                type_cards::checks_card(ui, p, entry, imports.sound_limit, prices, prefs, actions, demo_analyzing);
            }
            if matches!(entry.source, Some(Source::Texture(_))) {
                type_cards::texture(ui, p, entry, prefs, prices, actions);
            } else if matches!(entry.source, Some(Source::Material { .. })) {
                material_panel::cards(ui, p, entry, prefs, actions);
            } else if matches!(entry.source, Some(Source::Mesh(_))) {
                if let Some(status) = &live {
                    live_card::show(ui, p, entry, status, actions);
                } else if entry.from_live {
                    ui.add(egui::Label::new(egui::RichText::new(aurora_i18n::tr!("blender-live-upload-materials")).small()).wrap());
                    ui.add_space(6.0);
                }
                let preparing = entry.preview_pending || entry.preview_not_before.is_some();
                mesh_panel::cards(ui, p, entry, prefs, actions, preparing);
            } else if let Some(source) = &mut entry.source {
                match source {
                    Source::Sound(sound) => {
                        sound_panel::show(ui, p, entry.id, &entry.name, sound, &mut entry.sound, imports.sound_limit, actions)
                    }
                    Source::Animation { animation, bvh, bytes } => {
                        let before = (
                            animation.base_priority,
                            animation.looping,
                            animation.loop_in,
                            animation.loop_out,
                            animation.ease_in,
                            animation.ease_out,
                            animation.hand_pose,
                            animation.emote_name.clone(),
                        );
                        let mut header = super::animation::metadata(animation);
                        type_cards::animation(ui, p, &mut header, bvh.as_ref(), animation.joints.len());
                        let changed = before
                            != (
                                header.base_priority,
                                header.looping,
                                header.loop_in,
                                header.loop_out,
                                header.ease_in,
                                header.ease_out,
                                header.hand_pose,
                                header.emote_name.clone(),
                            );
                        if changed {
                            if animation.hand_pose != header.hand_pose || animation.emote_name != header.emote_name {
                                entry.model = None;
                                entry.preview_generation += 1;
                                entry.preview_error = None;
                            }
                            let current = Arc::make_mut(animation);
                            header.joints = std::mem::take(&mut current.joints);
                            if current.base_priority != header.base_priority {
                                if bvh.is_some() {
                                    for joint in &mut header.joints {
                                        joint.priority = header.base_priority;
                                    }
                                } else {
                                    // A native file's joints keep their own
                                    // priorities and move with the base one,
                                    // as the upload does.
                                    match aurora_assets::native_joint_priorities(bytes.as_slice(), header.base_priority) {
                                        Ok(priorities) => {
                                            for (joint, priority) in header.joints.iter_mut().zip(priorities) {
                                                joint.priority = priority;
                                            }
                                        }
                                        Err(error) => log::warn!("animation import: joint priorities: {error}"),
                                    }
                                }
                            }
                            *current = header;
                        }
                        if changed && entry.player.bound.is_some() {
                            actions.push(Action::Play(entry.id, true));
                        }
                    }
                    Source::Texture(_) | Source::Material { .. } | Source::Mesh(_) => {}
                }
            }
        });
        if metadata != (entry.name.clone(), entry.description.clone(), entry.folder) {
            if let Some(Source::Mesh(draft)) = &mut entry.source {
                draft.invalidate_quote();
            }
            entry.preview_generation += 1;
        }
        if entry.preview_generation != preview_generation
            && let Some(error) = preview_error
            && imports.message == error
            && entry.preview_error.is_none()
        {
            imports.message.clear();
        }
        if entry.local && matches!(entry.source, Some(Source::Mesh(_))) {
            local_settings(ui, p, prefs);
        }
    } else {
        ui.vertical_centered(|ui| {
            ui.add_space(70.0);
            ui.label(RichText::new(aurora_i18n::tr!("import-empty")).color(p.muted));
        });
    }
}

pub(super) fn dimensions(choice: Choice) -> (Vec2, Vec2) {
    match choice {
        Choice::Texture => (Vec2::new(820.0, 700.0), Vec2::new(740.0, 580.0)),
        Choice::Sound => (Vec2::new(780.0, 680.0), Vec2::new(740.0, 580.0)),
        Choice::Animation => (Vec2::new(900.0, 740.0), Vec2::new(840.0, 640.0)),
        Choice::Material => (Vec2::new(720.0, 790.0), Vec2::new(620.0, 660.0)),
        Choice::Mesh => (Vec2::new(1040.0, 780.0), Vec2::new(1020.0, 650.0)),
        Choice::Local => (Vec2::new(1040.0, 780.0), Vec2::new(900.0, 650.0)),
        Choice::Bulk => (Vec2::new(1160.0, 820.0), Vec2::new(1060.0, 650.0)),
    }
}

fn local_settings(ui: &mut egui::Ui, p: &Palette, prefs: &mut Preferences) {
    fold(ui, p, aurora_i18n::tr!("import-local-settings"), false, |ui| {
        ui.horizontal_wrapped(|ui| {
            checkbox(ui, p, &mut prefs.local_assume_meters, aurora_i18n::tr!("import-local-meters"));
            checkbox(ui, p, &mut prefs.local_mesh_auto_reload, aurora_i18n::tr!("import-local-live"));
            ui.add(
                egui::DragValue::new(&mut prefs.local_reload_seconds)
                    .range(0.1..=3600.0)
                    .suffix(" s"),
            );
        });
    });
}
