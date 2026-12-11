// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llpaneleditwearable.cpp, newview/llpaneleditwearable.h,
//   newview/llscrollingpanelparambase.cpp, newview/llscrollingpanelparambase.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The physics layer editor: panel_edit_physics.xml's accordion (one tab
//! open at a time) and LLScrollingPanelParamBase's 0–100 sliders, with dual
//! `Aurora (Enhanced)` and `Legacy fallback` profile menus (#1786) and the
//! shape editor's surfaces, footer and dialogs.
use super::widgets::{self, ActionKind};
use crate::{
    physics_editor::{self as editor, Profile, State},
    theme::Palette,
    world::World,
};
use egui::{RichText, Vec2};
use std::collections::BTreeMap;

pub enum Action {
    Save(Option<String>),
    Retry,
}

/// `physics_on`: Preferences › Graphics › Avatar physics, without which the
/// preview cannot move.
pub fn show(
    ctx: &egui::Context,
    p: &Palette,
    world: &mut World,
    st: &mut State,
    profiles: &BTreeMap<String, Vec<(i32, f32)>>,
    physics_on: bool,
) -> Vec<Action> {
    if !st.open {
        return Vec::new();
    }
    let mut actions = Vec::new();
    let had_confirmation = st.close_confirmation;
    let had_copy = st.copy_name.is_some();
    let mut changed = false;
    let mut open = true;
    let mut close = false;
    let mut revert = false;
    let mut import = false;
    let mut export = false;
    let modify = st.draft.as_ref().is_some_and(|draft| draft.can_modify(world));
    let active_profile = st.profile;
    let editable_profile = active_profile == Profile::Aurora || modify;
    if let Some((message, imported)) = st.xml.poll_with(st.draft.as_mut(), editable_profile, |archetype, draft| {
        editor::apply_xml_in(
            archetype,
            draft,
            &st.aurora_original,
            &mut st.aurora_edited,
            active_profile,
            &world.avatar_lib.shape_params,
        )
    }) {
        st.message = message;
        changed |= imported;
    }
    if let Some(message) = st.xml_export.poll() {
        st.message = message;
    }
    let mut floater = widgets::Floater::new(
        "physics_editor",
        aurora_i18n::tr!("physics-title"),
        egui::pos2(28.0, 28.0),
        Vec2::new(390.0, 764.0),
    )
    .help(aurora_i18n::tr!("physics-help"));
    floater.min_size = Vec2::new(320.0, 420.0);
    floater.show(ctx, p, &mut open, |ui| {
        let male = editor::male(world);
        if st.draft.is_some() {
            let (item_name, busy, modify, copy, export_ok, legacy_dirty) = {
                let draft = st.draft.as_ref().expect("draft");
                (
                    draft.item.name.clone(),
                    draft.pending.is_some(),
                    draft.can_modify(world),
                    draft.can_copy(world),
                    draft.can_export_xml(world),
                    draft.dirty(),
                )
            };
            let aurora_dirty = st.aurora_dirty();
            let can_edit_tab = !busy && (st.profile == Profile::Aurora || modify);
            let can_save = !busy && ((legacy_dirty && modify) || (!legacy_dirty && aurora_dirty));

            widgets::surface(ui, p, |ui| {
                ui.set_min_width(ui.available_width());
                (import, export) = super::shape::name_row(
                    ui,
                    p,
                    Some("shirt-filled"),
                    RichText::new(&item_name).strong().size(15.0).color(p.ink),
                    can_edit_tab && !st.xml.busy(),
                    (st.profile == Profile::Aurora || export_ok) && !st.xml_export.busy(),
                );
                ui.add_space(4.0);
                let mut tab_idx = match st.profile {
                    Profile::Aurora => 0,
                    Profile::Legacy => 1,
                };
                // Both tabs are always enabled (`true`) so both profiles can be edited independently.
                if widgets::stretched_tabs(
                    ui,
                    p,
                    &mut tab_idx,
                    &[
                        (aurora_i18n::tr!("physics-profile-aurora"), true),
                        (aurora_i18n::tr!("physics-profile-legacy"), true),
                    ],
                ) {
                    st.profile = if tab_idx == 0 { Profile::Aurora } else { Profile::Legacy };
                    if st.profile == Profile::Legacy && st.group == Some(editor::SOFT_DEFORM_GROUP) {
                        st.group = editor::visible_groups(male).first().copied();
                    }
                    changed = true;
                }
                ui.add_space(2.0);
                let hint = match st.profile {
                    Profile::Aurora => aurora_i18n::tr!("physics-profile-aurora-hint"),
                    Profile::Legacy => aurora_i18n::tr!("physics-profile-legacy-hint"),
                };
                ui.label(RichText::new(hint).size(11.5).color(p.muted));
                if can_edit_tab {
                    ui.add_space(2.0);
                    let copy_label = match st.profile {
                        Profile::Aurora => aurora_i18n::tr!("physics-copy-from-legacy"),
                        Profile::Legacy => aurora_i18n::tr!("physics-copy-from-aurora"),
                    };
                    let btn_w = widgets::action_button_fit(ui, "copy", copy_label).min(ui.available_width());
                    if widgets::action_button(ui, p, "copy", copy_label, ActionKind::Flat, Vec2::new(btn_w, 22.0)).clicked() {
                        st.copy_profile(st.profile);
                        changed = true;
                    }
                }
                if !physics_on {
                    ui.add_space(4.0);
                    ui.label(RichText::new(aurora_i18n::tr!("physics-preview-off")).size(12.0).color(p.warn));
                }
                if st.profile == Profile::Legacy && !modify {
                    ui.add_space(4.0);
                    ui.label(RichText::new(aurora_i18n::tr!("physics-readonly")).size(12.0).color(p.warn));
                }
            });
            ui.add_space(4.0);
            // the save controls stay at the bottom (LLPanelEditWearable),
            // laid out first so their height is reserved
            let rest = ui.available_rect_before_wrap();
            ui.allocate_rect(rest, egui::Sense::hover());
            let mut footer = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rest)
                    .layout(egui::Layout::bottom_up(egui::Align::Min)),
            );
            if busy {
                footer.label(RichText::new(aurora_i18n::tr!("physics-saving")).color(p.muted));
            }
            footer.add_enabled_ui(!busy, |ui| {
                ui.horizontal(|ui| {
                    let size = Vec2::new((ui.available_width() - 16.0) / 3.0, 30.0);
                    if widgets::action_button_if(
                        ui,
                        p,
                        "copy-filled",
                        aurora_i18n::tr!("common-save-as"),
                        ActionKind::Flat,
                        size,
                        copy,
                    )
                    .clicked()
                    {
                        st.copy_name = Some(item_name.clone());
                    }
                    if widgets::action_button_if(ui, p, "restore", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size, true)
                        .clicked()
                    {
                        revert = true;
                        close = true;
                    }
                    if widgets::action_button_if(
                        ui,
                        p,
                        "device-floppy",
                        aurora_i18n::tr!("common-save"),
                        ActionKind::Primary,
                        size,
                        can_save,
                    )
                    .clicked()
                    {
                        actions.push(Action::Save(None));
                    }
                });
            });
            if !st.message.is_empty() {
                footer.add_space(6.0);
                footer.label(RichText::new(&st.message).size(12.0).color(p.warn));
            }
            footer.add_space(4.0);
            let mut controls = footer.new_child(
                egui::UiBuilder::new()
                    .max_rect(footer.available_rect_before_wrap())
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            let ui = &mut controls;
            let available = ui.available_height().max(0.0);
            let profile = st.profile;
            egui::ScrollArea::vertical()
                .id_salt("physics_parameters")
                .max_height(available)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for group in editor::visible_groups_for(profile, male) {
                        let section = widgets::collapsing_forced(
                            ui,
                            p,
                            ("physics_group", group),
                            editor::group_label(group),
                            false,
                            Some(st.group == Some(group)),
                            |ui| {
                                ui.add_enabled_ui(can_edit_tab, |ui| {
                                    for param in editor::visible_params_for(profile, group, male) {
                                        changed |= slider(ui, p, st, profile, param);
                                    }
                                });
                            },
                        );
                        // single_expansion: opening a tab closes the others
                        if section.header.clicked() {
                            st.group = (st.group != Some(group)).then_some(group);
                        }
                    }
                });
        } else {
            ui.label(
                RichText::new(if st.loading.is_some() {
                    aurora_i18n::tr!("physics-loading")
                } else {
                    &st.message
                })
                .color(p.muted),
            );
            if st.loading.is_none()
                && widgets::action_button(
                    ui,
                    p,
                    "refresh",
                    aurora_i18n::tr!("shape-retry"),
                    ActionKind::Flat,
                    Vec2::new(120.0, 30.0),
                )
                .clicked()
            {
                actions.push(Action::Retry);
            }
        }
    });
    if import && let Some(draft) = &st.draft {
        st.message.clear();
        st.xml.start(ctx, draft);
    }
    if export && let Some(draft) = &st.draft {
        st.message.clear();
        let allowed = st.profile == Profile::Aurora || draft.can_export_xml(world);
        let weights = st.profile_weights(st.profile);
        let name = draft.item.name.clone();
        let kind = draft.edited.kind;
        if let Err(message) = st
            .xml_export
            .start_parts(ctx, &name, kind, &weights, allowed, &world.avatar_lib.shape_params, None)
        {
            st.message = message;
        }
    }
    if revert {
        st.revert(world);
    } else if changed {
        st.changed(world);
    }
    if !open || (!had_confirmation && !had_copy && ctx.input(|i| i.key_pressed(egui::Key::Escape))) || close {
        if st.draft.as_ref().is_some_and(|d| d.pending.is_some()) {
            st.open = true;
        } else if st.dirty() {
            st.close_confirmation = true;
        } else {
            st.close(world, profiles);
        }
    }
    if st.copy_name.is_some() {
        let mut confirmed = false;
        let mut cancel = false;
        let response = widgets::Modal::new(egui::Id::unique("physics_copy_name")).show(ctx, |ui| {
            ui.set_width(350.0);
            ui.label(RichText::new(aurora_i18n::tr!("physics-save-as")).strong().size(17.0));
            if let Some(name) = &mut st.copy_name {
                ui.add(
                    egui::TextEdit::singleline(name)
                        .hint_text(aurora_i18n::tr!("physics-copy-name"))
                        .desired_width(f32::INFINITY),
                );
            }
            ui.horizontal(|ui| {
                if widgets::flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                    cancel = true;
                }
                if ui
                    .add_enabled_ui(st.copy_name.as_ref().is_some_and(|n| !n.trim().is_empty()), |ui| {
                        widgets::primary_button_sized(ui, p, aurora_i18n::tr!("common-save"), Vec2::new(140.0, 30.0))
                    })
                    .inner
                    .clicked()
                {
                    confirmed = true;
                }
            });
        });
        if had_copy && response.should_close() {
            cancel = true;
        }
        if confirmed {
            actions.push(Action::Save(st.copy_name.clone()));
        }
        if cancel {
            st.copy_name = None;
        }
    }
    if st.close_confirmation {
        let mut discard = false;
        let mut cancel = false;
        let mut save = false;
        let response = widgets::Modal::new(egui::Id::unique("physics_unsaved")).show(ctx, |ui| {
            ui.set_width(350.0);
            ui.label(RichText::new(aurora_i18n::tr!("physics-close-title")).strong().size(17.0));
            crate::ui::widgets::dialog_text(ui, aurora_i18n::tr!("shape-close-message"));
            ui.horizontal(|ui| {
                discard = widgets::flat_button(ui, p, aurora_i18n::tr!("shape-discard")).clicked();
                cancel = widgets::flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked();
                save = widgets::primary_button_sized(ui, p, aurora_i18n::tr!("common-save"), Vec2::new(120.0, 30.0)).clicked();
            });
        });
        if had_confirmation && response.should_close() {
            cancel = true;
        }
        if discard {
            st.close(world, profiles);
        }
        if cancel {
            st.close_confirmation = false;
        }
        if save {
            st.close_confirmation = false;
            st.close_after_save = true;
            actions.push(Action::Save(None));
        }
    }
    actions
}

/// One parameter: its name, a 0–100 slider and the value
/// (LLScrollingPanelParamBase::weightToPercent) in `profile`. True when it changed.
fn slider(ui: &mut egui::Ui, p: &Palette, st: &mut State, profile: Profile, param: &editor::Param) -> bool {
    let mut changed = false;
    ui.push_id((profile as u8, param.id), |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(param.label()).strong().color(p.ink));
        let old = st.value_in(profile, param);
        let mut percent = (old - param.min) / (param.max - param.min) * 100.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(100.0);
            let a = ui.add(egui::Slider::new(&mut percent, 0.0..=100.0).show_value(false));
            let b = ui.add_sized(
                Vec2::new(62.0, 22.0),
                egui::DragValue::new(&mut percent)
                    .range(0.0..=100.0)
                    .speed(0.1)
                    .custom_formatter(|value, _| aurora_i18n::number(value, 1))
                    .custom_parser(aurora_i18n::parse_number),
            );
            if a.changed() || b.changed() {
                st.set_in(profile, param, param.min + (param.max - param.min) * percent / 100.0);
                changed = true;
            }
        });
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics_editor::tests::fixture;

    fn frame(ctx: &egui::Context, world: &mut World, state: &mut State, events: Vec<egui::Event>) -> egui::FullOutput {
        let profiles = BTreeMap::new();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 800.0))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            let _ = show(ui.ctx(), &crate::theme::Theme::default().palette(), world, state, &profiles, true);
        });
        output.textures_delta.clear();
        output
    }

    fn texts(output: &egui::FullOutput) -> Vec<String> {
        output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    fn text_center(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        output.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect().center()),
            _ => None,
        })
    }

    fn click_at(ctx: &egui::Context, world: &mut World, state: &mut State, pos: egui::Pos2) {
        frame(ctx, world, state, vec![egui::Event::PointerMoved(pos)]);
        frame(
            ctx,
            world,
            state,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }],
        );
        frame(
            ctx,
            world,
            state,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
        );
    }

    #[test]
    fn clicking_both_profile_tabs_switches_and_edits_aurora_and_legacy_independently() {
        let (mut world, mut state, _) = fixture();
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let original = state.draft.as_ref().expect("draft").edited.params.clone();
        let mut output = Default::default();
        for _ in 0..6 {
            output = frame(&ctx, &mut world, &mut state, Vec::new());
        }
        let shown = texts(&output);
        assert!(shown.iter().any(|t| t == aurora_i18n::tr!("physics-profile-aurora")));
        assert!(shown.iter().any(|t| t == aurora_i18n::tr!("physics-profile-legacy")));
        for group in 0..8 {
            assert!(
                shown.iter().any(|t| t == editor::group_label(group)),
                "{}",
                editor::group_label(group)
            );
        }
        assert!(shown.iter().any(|t| t == aurora_i18n::tr!("physics-max-effect")), "first tab open");
        assert!(
            !shown.iter().any(|t| t == aurora_i18n::tr!("physics-breast-mass")),
            "advanced closed"
        );
        assert_eq!(state.draft.as_ref().expect("draft").edited.params, original);

        // Simulate actual mouse click on "Legacy fallback" tab and verify it switches and hides Soft contact deformation!
        let legacy_pos = text_center(&output, aurora_i18n::tr!("physics-profile-legacy")).expect("legacy tab");
        click_at(&ctx, &mut world, &mut state, legacy_pos);
        assert_eq!(state.profile, Profile::Legacy, "clicking Legacy fallback tab switches profile");
        let legacy_shown = texts(&frame(&ctx, &mut world, &mut state, Vec::new()));
        assert!(
            !legacy_shown.iter().any(|t| t == editor::group_label(editor::SOFT_DEFORM_GROUP)),
            "Soft contact deformation group is hidden on Legacy fallback"
        );

        let breast = editor::param_by_id(10003).expect("breast");
        state.set_in(Profile::Legacy, breast, 0.75);
        state.changed(&mut world);

        // Simulate actual mouse click back on "Aurora (Enhanced)" tab and set a different slider value!
        let output = frame(&ctx, &mut world, &mut state, Vec::new());
        let aurora_pos = text_center(&output, aurora_i18n::tr!("physics-profile-aurora")).expect("aurora tab");
        click_at(&ctx, &mut world, &mut state, aurora_pos);
        assert_eq!(state.profile, Profile::Aurora, "clicking Aurora (Enhanced) tab switches back");

        // Click "Soft contact deformation" accordion header and verify all 4 cushion sliders render!
        let output = frame(&ctx, &mut world, &mut state, Vec::new());
        let soft_pos = text_center(&output, editor::group_label(editor::SOFT_DEFORM_GROUP)).expect("soft deform header");
        click_at(&ctx, &mut world, &mut state, soft_pos);
        assert_eq!(state.group, Some(editor::SOFT_DEFORM_GROUP));
        let mut soft_out = Default::default();
        for _ in 0..10 {
            soft_out = frame(&ctx, &mut world, &mut state, Vec::new());
        }
        let soft_shown = texts(&soft_out);
        for id in [30001, 30002, 30003, 30004] {
            let lbl = editor::aurora_soft_param_by_id(id).expect("soft param").label();
            assert!(soft_shown.iter().any(|t| t == lbl), "missing slider label: {lbl}");
        }

        state.set_in(Profile::Aurora, breast, 2.55);
        state.changed(&mut world);

        assert!((state.value_in(Profile::Legacy, breast) - 0.75).abs() < 1e-6);
        assert!((state.value_in(Profile::Aurora, breast) - 2.55).abs() < 1e-6);
    }

    #[test]
    fn escape_on_a_dirty_layer_asks_before_closing() {
        let (mut world, mut state, _) = fixture();
        let ctx = egui::Context::default();
        let breast = editor::param_by_id(10003).expect("param");
        state.set_in(Profile::Aurora, breast, 1.0);
        state.changed(&mut world);
        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(&ctx, &mut world, &mut state, Vec::new());
        frame(&ctx, &mut world, &mut state, vec![escape]);
        assert!(state.open && state.close_confirmation);
        assert!(state.dirty(), "the draft stays");
    }
}
