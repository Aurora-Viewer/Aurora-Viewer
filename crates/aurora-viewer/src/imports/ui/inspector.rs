//! The selected row's settings, by its type: the body of the import window's
//! settings column.

use super::*;

/// The selected entry's settings, by its type: the body of the settings
/// column.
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
    // the row whose bind is still running holds no request yet: Stop
    // cancels it all the same
    let binding = imports.play_request.and(imports.play_owner);
    // read before the entry is borrowed from the queue
    let demo = studio::demo_checks(imports);
    if let Some(entry) = imports.active.and_then(|id| imports.entries.iter_mut().find(|e| e.id == id)) {
        apply_preview_colors(&mut entry.view, p, prefs);
        let metadata = (entry.name.clone(), entry.description.clone(), entry.folder);
        let preview_generation = entry.preview_generation;
        let preview_error = entry.preview_error.clone();
        // a local preview's refresh switch is in the try band at the foot
        // of the settings column (try_band), beside the other ways to show it
        // The footer only says that a file has an error: its reason is here,
        // and so is an upload's doubt, kept once the row is put back.
        let said = match &entry.status {
            Status::Error(error) => Some(error),
            Status::Ready => entry.unsure.as_ref(),
            _ => None,
        };
        if let Some(error) = said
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
                let active = entry.player.request.is_some() && entry.player.request == play_request || binding == Some(entry.id);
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
            if matches!(entry.source, Some(Source::Texture(_) | Source::Stored(..))) {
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
                // Reset settings replaces the draft: an edit or a file
                // chosen meanwhile would go with it
                let resetting = entry.resetting;
                ui.add_enabled_ui(!resetting, |ui| mesh_panel::cards(ui, p, entry, prefs, actions, preparing));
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
                    Source::Texture(_) | Source::Stored(..) | Source::Material { .. } | Source::Mesh(_) => {}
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
