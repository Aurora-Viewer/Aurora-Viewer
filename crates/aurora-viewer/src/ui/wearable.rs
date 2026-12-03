// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llpaneleditwearable.cpp, newview/llpaneleditwearable.h,
//   newview/lltexturectrl.cpp, newview/lltexturectrl.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/panel_edit_wearable.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLPanelEditWearable: native texture, tint and visual-parameter controls
//! shared by skin, hair, eyes and the system clothing layers.
use super::widgets::{self, ActionKind};
use crate::{
    shape_editor::Draft,
    theme::Palette,
    wearable_editor::{self as editor, State},
    world::World,
};
use egui::{RichText, Vec2};
use std::collections::HashMap;
use uuid::Uuid;

pub enum Action {
    Save(Option<String>),
    Appearance(super::shape::AppearanceAction),
}

fn group_label(group: &str) -> &'static str {
    match group {
        "skin_color" => aurora_i18n::tr!("wearable-group-skin-color"),
        "skin_facedetail" => aurora_i18n::tr!("wearable-group-skin-face"),
        "skin_makeup" => aurora_i18n::tr!("wearable-group-skin-makeup"),
        "skin_bodydetail" => aurora_i18n::tr!("wearable-group-skin-body"),
        "hair_color" => aurora_i18n::tr!("wearable-group-hair-color"),
        "hair_style" => aurora_i18n::tr!("wearable-group-hair-style"),
        "hair_eyebrows" => aurora_i18n::tr!("wearable-group-hair-eyebrows"),
        "hair_facial" => aurora_i18n::tr!("wearable-group-hair-facial"),
        _ => aurora_i18n::tr!("wearable-parameters"),
    }
}

/// Inventory carried over a texture row, swatch and slot button alike
/// (LLTextureCtrl::handleDragAndDrop, indra/newview/lltexturectrl.cpp): a
/// violet outline and the copy cursor when the slot takes it, a dim outline
/// and the refused cursor otherwise. Released there, it gives the texture,
/// which `State::set_texture` checks again (and explains a refusal).
fn texture_drop(ui: &egui::Ui, p: &Palette, world: &World, draft: &Draft, slot: u32, row: egui::Rect) -> Option<Uuid> {
    let carried = crate::ui::inventory::drag::carried_ids(ui.ctx())?;
    if !ui.rect_contains_pointer(row) {
        return None;
    }
    // One texture per slot (ACCEPT_YES_SINGLE): a selection gives none.
    let texture = match carried[..] {
        [id] => editor::dragged_texture(world, id),
        _ => None,
    };
    let allowed = texture.is_some_and(|texture| editor::accepts_texture(world, draft, slot, texture));
    ui.painter().rect_stroke(
        row.expand(2.0),
        ui.visuals().widgets.inactive.corner_radius,
        egui::Stroke::new(1.0, if allowed { p.violet_light } else { p.muted_dim }),
        egui::StrokeKind::Outside,
    );
    crate::ui::inventory::drag::feedback(
        ui.ctx(),
        if allowed {
            egui::CursorIcon::Copy
        } else {
            egui::CursorIcon::NotAllowed
        },
    );
    if !ui.input(|i| i.pointer.button_released(egui::PointerButton::Primary)) {
        return None;
    }
    egui::DragAndDrop::clear_payload(ui.ctx());
    texture
}

/// `AURORA_DEMO_WEARABLE=<type>:drag|drop` carries a texture onto a row.
fn demo_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("AURORA_DEMO").as_deref() == Ok("1")
            && std::env::var("AURORA_DEMO_WEARABLE").is_ok_and(|mode| mode.ends_with(":drag") || mode.ends_with(":drop"))
    })
}

fn demo_row_id() -> egui::Id {
    egui::Id::unique("wearable_texture_demo_row")
}

/// Where the first texture row was drawn, for the demo pointer.
pub(crate) fn demo_row(ctx: &egui::Context) -> Option<egui::Rect> {
    ctx.data(|d| d.get_temp(demo_row_id()))
}

pub fn show(
    ctx: &egui::Context,
    p: &Palette,
    world: &mut World,
    st: &mut State,
    images: &HashMap<Uuid, egui::TextureHandle>,
    controls: super::shape::AppearanceControls,
) -> Vec<Action> {
    if !st.open {
        return Vec::new();
    }
    let mut actions = Vec::new();
    let mut open = true;
    let mut changed = false;
    let mut cancel = false;
    let mut choose = None;
    let mut dropped = None;
    let mut import = false;
    let mut export = false;
    let modify = st.draft.as_ref().is_some_and(|draft| draft.can_modify(world));
    if let Some((message, imported)) = st.xml.poll(st.draft.as_mut(), modify, &world.avatar_lib.shape_params) {
        st.message = message;
        changed |= imported;
    }
    if let Some(message) = st.xml_export.poll() {
        st.message = message;
    }
    let mut floater = widgets::Floater::new(
        "wearable_editor",
        aurora_i18n::tr!("wearable-title"),
        egui::pos2(28.0, 64.0),
        Vec2::new(420.0, 700.0),
    );
    floater.min_size = Vec2::new(340.0, 380.0);
    floater.show(ctx, p, &mut open, |ui| {
        let male = crate::physics_editor::male(world);
        let Some(draft) = &mut st.draft else {
            if st.loading.is_some() {
                ui.label(aurora_i18n::tr!("wearable-loading"));
            }
            if !st.message.is_empty() {
                ui.label(RichText::new(&st.message).color(p.warn));
            }
            return;
        };
        let busy = draft.pending.is_some();
        let picking = st.picker.open;
        let modify = draft.can_modify(world);
        let local = editor::has_local_textures(world, draft);
        let unsaved = editor::unsaved(world, draft, st.name.as_deref());
        let copy = draft.can_copy(world) && (modify || !unsaved) && !picking;
        let import_enabled = modify && !busy && !picking && !st.xml.busy();
        let export_enabled = draft.can_export_xml(world) && !picking && !st.xml_export.busy();
        // the item's name, a title that a click turns into a field when the
        // item may be renamed (panel_edit_wearable.xml `description`)
        (import, export) = super::shape::editable_name_row(
            ui,
            p,
            None,
            16.0,
            &mut st.name_edit,
            &mut st.name,
            editor::current_name(world, draft),
            editor::can_rename(world, draft) && !busy && !picking,
            import_enabled,
            export_enabled,
        );
        actions.extend(
            super::shape::appearance_controls(ui, p, controls)
                .into_iter()
                .map(Action::Appearance),
        );
        if !modify {
            ui.label(RichText::new(aurora_i18n::tr!("wearable-readonly")).color(p.warn));
        }
        if !st.message.is_empty() {
            ui.label(RichText::new(&st.message).color(p.warn));
        }
        if st.preview.error {
            ui.label(RichText::new(aurora_i18n::tr!("wearable-preview-unavailable")).color(p.warn));
        }
        if local {
            ui.label(RichText::new(aurora_i18n::tr!("wearable-local-preview")).color(p.muted));
        }
        let rest = ui.available_rect_before_wrap();
        ui.allocate_rect(rest, egui::Sense::hover());
        let mut footer = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rest)
                .layout(egui::Layout::bottom_up(egui::Align::Min)),
        );
        if busy {
            footer.label(aurora_i18n::tr!("wearable-saving"));
        }
        footer.add_enabled_ui(!busy, |ui| {
            ui.horizontal(|ui| {
                let size = Vec2::new((ui.available_width() - ui.spacing().item_spacing.x * 2.0) / 3.0, 30.0);
                // Cancel apart on the left, the two saves together with Save,
                // the window's primary action, on the right
                if widgets::action_button_if(ui, p, "restore", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size, true).clicked() {
                    cancel = true;
                }
                let save = widgets::action_button_if(
                    ui,
                    p,
                    "device-floppy-filled",
                    aurora_i18n::tr!("common-save-as"),
                    ActionKind::Flat,
                    size,
                    copy,
                );
                if save.clicked() {
                    // onSaveAsButtonClicked: the prompt starts from the name field
                    st.copy_name = Some(st.name.clone().unwrap_or_else(|| editor::current_name(world, draft).to_owned()));
                }
                let save = widgets::action_button_if(
                    ui,
                    p,
                    "device-floppy-filled",
                    aurora_i18n::tr!("common-save"),
                    ActionKind::Primary,
                    size,
                    modify && editor::unsaved(world, draft, st.name.as_deref()) && !picking,
                );
                if cfg!(test) {
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(egui::Id::unique("wearable_save_button"), save.rect));
                }
                if save.clicked() {
                    actions.push(Action::Save(None));
                }
            });
        });
        footer.add_space(8.0);
        let mut controls = footer.new_child(
            egui::UiBuilder::new()
                .max_rect(footer.available_rect_before_wrap())
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        crate::ui::scroll_area::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(&mut controls, |ui| {
                ui.add_enabled_ui(modify && !busy, |ui| {
                    if let Some(channels) = editor::color_params(draft.edited.kind) {
                        let mut color: [u8; 4] = [0, 0, 0, 255];
                        for (value, id) in color.iter_mut().zip(channels) {
                            *value = (draft.edited.params.get(&id).copied().unwrap_or(1.0).clamp(0.0, 1.0) * 255.0).round() as u8;
                        }
                        ui.horizontal(|ui| {
                            ui.label(aurora_i18n::tr!("wearable-tint"));
                            if widgets::color_button(ui, p, "wearable_tint", &mut color, false).changed() {
                                for (value, id) in color.into_iter().zip(channels) {
                                    draft.edited.params.insert(id, f32::from(value) / 255.0);
                                }
                                changed = true;
                            }
                        });
                    }
                    widgets::section_header(ui, p, "photo-filled", aurora_i18n::tr!("wearable-textures"));
                    for &slot in editor::slots(draft.edited.kind) {
                        let texture = draft.edited.textures.get(&slot).copied().unwrap_or_default();
                        let row = ui.horizontal(|ui| {
                            let enabled = ui.is_enabled();
                            let swatch = crate::build::ui::texture_swatch(
                                ui,
                                p,
                                images,
                                &mut st.wanted_images,
                                (!texture.is_nil() && texture != crate::scene::avatar::IMG_DEFAULT_AVATAR).then_some(texture),
                                "",
                                48.0,
                                false,
                                enabled,
                            )
                            .on_hover_text(aurora_i18n::tr!("wearable-choose-texture"));
                            if cfg!(test) {
                                ui.ctx()
                                    .data_mut(|data| data.insert_temp(egui::Id::unique(("wearable_swatch", slot)), swatch.rect));
                            }
                            if swatch.clicked() {
                                choose = Some(slot);
                            }
                            if ui.button(editor::slot_label(slot)).clicked() {
                                choose = Some(slot);
                            }
                            if draft.edited.kind == 13 {
                                let mut invisible = texture == crate::scene::avatar::IMG_INVISIBLE;
                                if widgets::checkbox(ui, p, &mut invisible, aurora_i18n::tr!("wearable-invisible")).changed() {
                                    if invisible {
                                        st.alpha_previous.insert(slot, texture);
                                    }
                                    draft.edited.textures.insert(
                                        slot,
                                        if invisible {
                                            crate::scene::avatar::IMG_INVISIBLE
                                        } else {
                                            st.alpha_previous.remove(&slot).unwrap_or(aurora_prim::te::BLANK_TEXTURE)
                                        },
                                    );
                                    changed = true;
                                }
                            }
                        });
                        if (cfg!(test) || demo_enabled()) && editor::slots(draft.edited.kind).first() == Some(&slot) {
                            ui.ctx().data_mut(|d| d.insert_temp(demo_row_id(), row.response.rect));
                        }
                        if let Some(texture) = texture_drop(ui, p, world, draft, slot, row.response.rect) {
                            dropped = Some((slot, texture));
                        }
                    }
                    let sex = if male { 2 } else { 1 };
                    let mut groups = Vec::new();
                    for param in editor::catalog::PARAMS
                        .iter()
                        .filter(|param| param.kind == draft.edited.kind && param.sex & sex != 0)
                    {
                        if !groups.contains(&param.group) {
                            groups.push(param.group);
                        }
                    }
                    for group in groups {
                        let response = widgets::collapsing_forced(
                            ui,
                            p,
                            ("wearable_group", group),
                            group_label(group),
                            false,
                            Some(st.group == group),
                            |ui| {
                                let mut params: Vec<_> = editor::catalog::PARAMS
                                    .iter()
                                    .filter(|param| param.kind == draft.edited.kind && param.group == group && param.sex & sex != 0)
                                    .collect();
                                params.sort_by(|a, b| a.order.total_cmp(&b.order).then(a.id.cmp(&b.id)));
                                for param in params {
                                    let value = draft
                                        .edited
                                        .params
                                        .get(&param.id)
                                        .copied()
                                        .unwrap_or(param.default)
                                        .clamp(param.min, param.max);
                                    let mut percent = if param.max > param.min {
                                        (value - param.min) / (param.max - param.min) * 100.0
                                    } else {
                                        0.0
                                    };
                                    ui.label(param.label());
                                    // Always-clamped sliders round stored percentages
                                    // on every paint. That dirties fractional defaults
                                    // and can restart the bake debounce indefinitely.
                                    if ui
                                        .add(widgets::restricted_number(
                                            egui::Slider::new(&mut percent, 0.0..=100.0)
                                                .clamping(egui::SliderClamping::Edits)
                                                .fixed_decimals(0),
                                            widgets::TextPolicy::Decimal,
                                        ))
                                        .changed()
                                    {
                                        let next = param.min + percent / 100.0 * (param.max - param.min);
                                        if draft.edited.params.get(&param.id) != Some(&next) {
                                            draft.edited.params.insert(param.id, next);
                                            changed = true;
                                        }
                                    }
                                }
                            },
                        );
                        if response.header.clicked() {
                            st.group = if st.group == group { String::new() } else { group.into() };
                        }
                    }
                });
            });
    });
    if import && let Some(draft) = &st.draft {
        st.message.clear();
        st.xml.start(ctx, draft);
    }
    if export && let Some(draft) = &st.draft {
        st.message.clear();
        let allowed = draft.can_export_xml(world);
        if let Err(message) = st.xml_export.start(ctx, draft, allowed, &world.avatar_lib.shape_params) {
            st.message = message;
        }
    }
    if let Some(slot) = choose {
        st.open_picker(world, slot);
    }
    if let Some(texture) = st.picker.show(ctx, p, world, images) {
        changed |= st.finish_picker(world, Some(texture));
    } else if !st.picker.open {
        if st.picker.cancelled() {
            changed |= st.finish_picker(world, None);
        } else {
            st.dismiss_picker();
        }
    } else if let Some(texture) = st.picker.take_preview() {
        changed |= st.preview_picker(world, texture);
    }
    if let Some((slot, texture)) = dropped
        && st.set_texture(world, slot, texture)
    {
        st.dismiss_picker();
        changed = true;
    }
    st.wanted_images.extend(st.picker.wanted_images.drain());
    if changed {
        st.changed(world);
    }
    if cancel {
        st.close(world);
        return actions;
    }
    if !open {
        st.dismiss_picker();
        if st.draft.as_ref().is_some_and(|draft| draft.pending.is_some()) {
            return actions;
        }
        if st.unsaved(world) {
            st.close_confirmation = true;
        } else {
            st.close(world);
        }
    }
    if let Some(name) = &mut st.copy_name {
        let mut accepted = false;
        let mut dismissed = false;
        widgets::Modal::new(egui::Id::unique("wearable_save_as")).show(ctx, |ui| {
            ui.label(aurora_i18n::tr!("common-save-as"));
            widgets::restricted_text_field(ui, true, name, widgets::TextPolicy::PrintableNoPipe, |b, _| {
                egui::TextEdit::singleline(b)
            });
            ui.horizontal(|ui| {
                accepted =
                    widgets::default_button(ui.add_enabled(!name.trim().is_empty(), egui::Button::new(aurora_i18n::tr!("common-save"))))
                        .clicked();
                dismissed = ui.button(aurora_i18n::tr!("common-cancel")).clicked();
            });
        });
        if accepted {
            actions.push(Action::Save(st.copy_name.take()));
        }
        if dismissed {
            st.copy_name = None;
        }
    }
    if st.close_confirmation {
        let mut discard = false;
        let picking = st.picker.open;
        widgets::Modal::new(egui::Id::unique("wearable_unsaved")).show(ctx, |ui| {
            ui.label(aurora_i18n::tr!("wearable-unsaved"));
            ui.horizontal(|ui| {
                if widgets::default_button(ui.add_enabled(!picking, egui::Button::new(aurora_i18n::tr!("common-save")))).clicked() {
                    st.close_after_save = true;
                    st.close_confirmation = false;
                    actions.push(Action::Save(None));
                }
                if ui.button(aurora_i18n::tr!("wearable-discard")).clicked() {
                    discard = true;
                }
                if ui.button(aurora_i18n::tr!("common-cancel")).clicked() {
                    st.close_confirmation = false;
                }
            });
        });
        if discard {
            st.close(world);
        }
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, world: &mut World, state: &mut State, events: Vec<egui::Event>) -> Vec<Action> {
        draw(ctx, world, state, events).0
    }

    fn draw(ctx: &egui::Context, world: &mut World, state: &mut State, events: Vec<egui::Event>) -> (Vec<Action>, egui::FullOutput) {
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 900.0))),
                events,
                ..Default::default()
            },
            |ui| {
                actions = show(
                    ui.ctx(),
                    &crate::theme::Theme::default().palette(),
                    world,
                    state,
                    &HashMap::new(),
                    crate::ui::shape::AppearanceControls { camera: true, pose: true },
                );
            },
        );
        output.textures_delta.clear();
        (actions, output)
    }

    fn click(ctx: &egui::Context, world: &mut World, state: &mut State, pos: egui::Pos2) {
        for pressed in [true, false] {
            frame(
                ctx,
                world,
                state,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
    }

    fn label(ctx: &egui::Context, world: &mut World, state: &mut State, text: &str) -> egui::Pos2 {
        let (_, output) = draw(ctx, world, state, Vec::new());
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(label) if label.galley.text() == text => Some(label.pos + label.galley.size() * 0.5),
                _ => None,
            })
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap_or_else(|| {
                panic!(
                    "missing label: {text}; kind {:?}, unsaved {}",
                    state.draft.as_ref().map(|draft| draft.edited.kind),
                    state.close_confirmation
                )
            })
    }

    #[test]
    fn picker_selections_preview_immediately_and_cancel_close_or_ok_finish_the_transaction() {
        let first = Uuid::from_u128(154801);
        let second = Uuid::from_u128(154802);
        for kind in (1..=14).chain([16]) {
            for local in [false, true] {
                let (mut world, mut state, id) = crate::wearable_editor::tests::fixture(kind);
                let root = world.inventory.root;
                world.inventory.folders.insert(
                    root,
                    crate::world::inventory::Folder {
                        info: aurora_net::inventory::InvFolder {
                            id: root,
                            name: "Picker inventory".into(),
                            type_default: -1,
                            ..Default::default()
                        },
                        children: Vec::new(),
                        items: Vec::new(),
                        state: crate::world::inventory::FetchState::Fetched,
                        library: false,
                    },
                );
                for (asset, name) in [(first, "Picker A"), (second, "Picker B")] {
                    if local {
                        world.local_assets.insert(asset, (name.into(), false));
                    } else {
                        let mut image = world.inventory.items[&id].clone();
                        image.id = Uuid::from_u128(asset.as_u128() + 100);
                        image.parent = world.inventory.root;
                        image.asset_id = asset;
                        image.asset_type = 0;
                        image.inv_type = 0;
                        image.name = name.into();
                        world.inventory.add_items(vec![image]);
                    }
                }
                let original = state.draft.as_ref().expect("draft").edited.textures.clone();
                let slot = editor::slots(kind)[0];
                let ctx = egui::Context::default();
                crate::theme::Theme::default().apply(&ctx, 1.0);
                for finish in [0, 1, 2] {
                    let before_idle = state.draft.as_ref().expect("draft").edited.params.clone();
                    let generation = state.preview.test_generation();
                    for _ in 0..3 {
                        frame(&ctx, &mut world, &mut state, Vec::new());
                    }
                    assert_eq!(
                        state.draft.as_ref().expect("draft").edited.params,
                        before_idle,
                        "kind {kind}, local {local}: idle controls cannot edit parameters"
                    );
                    assert_eq!(
                        state.preview.test_generation(),
                        generation,
                        "kind {kind}, local {local}: idle controls cannot starve the bake worker"
                    );
                    let row = demo_row(&ctx).expect("texture row");
                    click(&ctx, &mut world, &mut state, egui::pos2(row.left() + 12.0, row.center().y));
                    assert!(state.picker.open);
                    let pos = label(
                        &ctx,
                        &mut world,
                        &mut state,
                        if local {
                            aurora_i18n::tr!("picker-local-tab")
                        } else {
                            aurora_i18n::tr!("picker-inventory-tab")
                        },
                    );
                    click(&ctx, &mut world, &mut state, pos);
                    for (name, texture) in [("Picker A", first), ("Picker B", second)] {
                        let pos = label(&ctx, &mut world, &mut state, name);
                        click(&ctx, &mut world, &mut state, pos);
                        assert!(state.picker.open, "a single selection keeps the picker open");
                        assert_eq!(
                            state.draft.as_ref().expect("draft").edited.textures[&slot],
                            texture,
                            "kind {kind}, local {local}"
                        );
                    }
                    let pos = if finish == 1 {
                        let rect = ctx
                            .memory(|memory| memory.area_rect(egui::Id::unique("texture_picker")))
                            .expect("picker window");
                        egui::pos2(rect.right() - 18.0, rect.top() + 18.0)
                    } else {
                        label(
                            &ctx,
                            &mut world,
                            &mut state,
                            if finish == 0 {
                                aurora_i18n::tr!("common-cancel")
                            } else {
                                aurora_i18n::tr!("common-ok")
                            },
                        )
                    };
                    click(&ctx, &mut world, &mut state, pos);
                    assert!(!state.picker.open);
                    assert!(state.picker_slot.is_none());
                    if finish != 0 {
                        assert_eq!(state.draft.as_ref().expect("draft").edited.textures[&slot], second);
                        assert!(state.draft.as_ref().expect("draft").dirty());
                    } else {
                        assert_eq!(state.draft.as_ref().expect("draft").edited.textures, original);
                        assert!(!state.draft.as_ref().expect("draft").dirty());
                    }
                }
                // Closing the editor itself must retain the draft and ask, including
                // when its texture picker is still open. No implicit inventory save.
                {
                    let draft = state.draft.as_mut().expect("draft");
                    draft.edited = draft.original.clone();
                }
                state.changed(&mut world);
                state.open_picker(&world, slot);
                assert!(state.preview_picker(&world, second));
                state.changed(&mut world);
                let rect = ctx
                    .memory(|memory| memory.area_rect(egui::Id::unique("wearable_editor")))
                    .expect("editor");
                click(&ctx, &mut world, &mut state, egui::pos2(rect.right() - 18.0, rect.top() + 18.0));
                assert!(state.open);
                assert!(state.close_confirmation, "kind {kind}, local {local} keeps its unsaved warning");
                assert!(state.picker_slot.is_none());
                assert_eq!(state.draft.as_ref().expect("draft").edited.textures[&slot], second);
                assert_eq!(state.draft.as_ref().expect("draft").original.textures, original);
                assert!(state.draft.as_ref().expect("draft").pending.is_none());
                let pos = label(&ctx, &mut world, &mut state, aurora_i18n::tr!("common-cancel"));
                click(&ctx, &mut world, &mut state, pos);
                assert!(!state.close_confirmation);
                assert!(state.draft.as_ref().expect("draft").dirty());
                // Let the old modal layer and the editor's animation retire
                // before sending another pointer press to its title bar.
                for _ in 0..20 {
                    frame(&ctx, &mut world, &mut state, Vec::new());
                }
                let rect = ctx
                    .memory(|memory| memory.area_rect(egui::Id::unique("wearable_editor")))
                    .expect("editor");
                click(&ctx, &mut world, &mut state, egui::pos2(rect.right() - 18.0, rect.top() + 18.0));
                assert!(
                    state.close_confirmation,
                    "kind {kind}, local {local} asks again after cancelling the close"
                );
                let pos = label(&ctx, &mut world, &mut state, aurora_i18n::tr!("wearable-discard"));
                click(&ctx, &mut world, &mut state, pos);
                assert!(!state.open);
                assert!(state.draft.is_none());
            }
        }
    }

    #[test]
    fn empty_wearable_slots_share_the_build_editors_visible_crossed_swatches() {
        let (mut world, mut state, _) = crate::wearable_editor::tests::fixture(14);
        let draft = state.draft.as_mut().expect("draft");
        draft.edited.textures.insert(26, Uuid::nil());
        draft.edited.textures.insert(27, crate::scene::avatar::IMG_DEFAULT_AVATAR);
        draft.edited.textures.remove(&28);
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        for _ in 0..3 {
            frame(&ctx, &mut world, &mut state, Vec::new());
        }
        let (_, output) = draw(&ctx, &mut world, &mut state, Vec::new());
        for slot in [26u32, 27, 28] {
            let rect: egui::Rect = ctx
                .data(|data| data.get_temp(egui::Id::unique(("wearable_swatch", slot))))
                .expect("swatch");
            assert_eq!(rect.size(), Vec2::splat(48.0));
            for points in [[rect.left_top(), rect.right_bottom()], [rect.right_top(), rect.left_bottom()]] {
                assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::LineSegment { points: actual, stroke } if *actual == points && stroke.width > 0.0)), "empty slot {slot} has a visible cross");
            }
        }
    }

    /// Carry `item` onto the first texture row (or `offset` from its
    /// corner), then release it there.
    fn drop_on(ctx: &egui::Context, world: &mut World, state: &mut State, item: Uuid, offset: Option<Vec2>) {
        // The row moves down while a message shows above it.
        frame(ctx, world, state, Vec::new());
        let row = demo_row(ctx).expect("first texture row");
        let pos = offset.map_or(row.center(), |offset| row.right_bottom() + offset);
        egui::DragAndDrop::set_payload(ctx, crate::ui::inventory::InvDrag(item));
        frame(ctx, world, state, vec![egui::Event::PointerMoved(pos)]);
        frame(
            ctx,
            world,
            state,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                },
            ],
        );
        egui::DragAndDrop::clear_payload(ctx);
    }

    /// An inventory texture released on a slot's row sets it, like the
    /// picker (#1291), whatever its rights (a no-copy, no-transfer texture
    /// too, as init_texture_ctrl's PERM_NONE filter allows); a folder, a
    /// read-only layer or a release beside the row leave the slot as it was.
    #[test]
    fn an_inventory_texture_dropped_on_a_texture_row_sets_the_slot() {
        use crate::world::inventory::actions::{COPY, MODIFY, TRANSFER};
        let (mut world, mut state, id) = crate::wearable_editor::tests::fixture(4);
        let slot = editor::slots(4)[0];
        let (item, asset) = (Uuid::from_u128(54001), Uuid::from_u128(54002));
        let mut texture = world.inventory.items[&id].clone();
        texture.id = item;
        texture.asset_id = asset;
        texture.asset_type = 0;
        texture.inv_type = 0;
        world.inventory.add_items(vec![texture]);
        let ctx = egui::Context::default();
        for _ in 0..3 {
            frame(&ctx, &mut world, &mut state, Vec::new());
        }
        let slot_texture = |state: &State| state.draft.as_ref().expect("draft").edited.textures.get(&slot).copied();
        let before = slot_texture(&state);

        drop_on(&ctx, &mut world, &mut state, item, Some(Vec2::new(40.0, 40.0)));
        let root = world.inventory.root;
        drop_on(&ctx, &mut world, &mut state, root, None);
        assert_eq!(slot_texture(&state), before, "beside the row, or a folder");

        world.inventory.items.get_mut(&item).expect("texture").owner_mask &= !(COPY | TRANSFER);
        world.inventory.items.get_mut(&id).expect("layer").owner_mask &= !MODIFY;
        drop_on(&ctx, &mut world, &mut state, item, None);
        assert_eq!(slot_texture(&state), before, "read-only layer");
        world.inventory.items.get_mut(&id).expect("layer").owner_mask |= MODIFY;

        drop_on(&ctx, &mut world, &mut state, item, None);
        assert_eq!(slot_texture(&state), Some(asset));
        assert!(state.draft.as_ref().expect("draft").dirty());
        assert!(state.message.is_empty());
    }

    #[test]
    fn tattoo_texture_swatch_opens_a_picker_with_local_files_enabled() {
        let (mut world, mut state, _) = crate::wearable_editor::tests::fixture(14);
        let ctx = egui::Context::default();
        for _ in 0..3 {
            frame(&ctx, &mut world, &mut state, Vec::new());
        }
        let row = demo_row(&ctx).expect("tattoo texture row");
        let pos = egui::pos2(row.left() + 12.0, row.center().y);
        for pressed in [true, false] {
            frame(
                &ctx,
                &mut world,
                &mut state,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        assert!(state.picker.open);
        assert!(state.picker.allow_local);
        assert_eq!(state.picker_slot, Some(26));
    }

    #[test]
    fn all_wearable_editors_keep_the_save_button_reachable_and_click_only_when_modifiable() {
        for scale in [1.0, 1.5] {
            for kind in (1..=14).chain(std::iter::once(16)) {
                let (mut world, mut state, id) = crate::wearable_editor::tests::fixture(kind);
                state
                    .draft
                    .as_mut()
                    .expect("draft")
                    .edited
                    .textures
                    .insert(editor::slots(kind)[0], Uuid::from_u128(777));
                world.local_assets.insert(Uuid::from_u128(777), ("Local texture".into(), false));
                let ctx = egui::Context::default();
                ctx.set_zoom_factor(scale);
                for _ in 0..3 {
                    assert!(frame(&ctx, &mut world, &mut state, Vec::new()).is_empty());
                }
                let rect = ctx
                    .data_mut(|data| data.get_temp::<egui::Rect>(egui::Id::unique("wearable_save_button")))
                    .expect("save button");
                assert!(
                    ctx.content_rect().contains_rect(rect),
                    "save outside the screen at scale {scale}, type {kind}"
                );
                let click = |pressed| {
                    vec![
                        egui::Event::PointerMoved(rect.center()),
                        egui::Event::PointerButton {
                            pos: rect.center(),
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ]
                };
                assert!(frame(&ctx, &mut world, &mut state, click(true)).is_empty());
                assert!(matches!(
                    &frame(&ctx, &mut world, &mut state, click(false))[..],
                    [Action::Save(None)]
                ));
                world.inventory.items.get_mut(&id).expect("item").owner_mask &= !crate::world::inventory::actions::MODIFY;
                let _ = frame(&ctx, &mut world, &mut state, Vec::new());
                assert!(frame(&ctx, &mut world, &mut state, click(true)).is_empty());
                assert!(frame(&ctx, &mut world, &mut state, click(false)).is_empty());
            }
        }
    }

    /// The item's name (panel_edit_wearable.xml `description`): on an item
    /// the agent may rename, a title that a click turns into a field with
    /// the name selected. Enter keeps what was typed as an unsaved change,
    /// Escape gives that edit up without closing the window, and Save sends
    /// the name even while the field is still open, also when the closed
    /// name wraps the title row. A no-modify item keeps a plain title that
    /// takes no click.
    #[test]
    fn the_name_title_renames_through_save_and_a_no_modify_item_keeps_a_plain_title() {
        let key = |key| {
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }]
        };
        let (mut world, mut state, id) = crate::wearable_editor::tests::fixture(4);
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        for _ in 0..3 {
            frame(&ctx, &mut world, &mut state, Vec::new());
        }
        let probe = |ctx: &egui::Context| -> (egui::Rect, bool) {
            ctx.data(|data| data.get_temp(egui::Id::unique("appearance_item_name")))
                .expect("item name")
        };
        let (title, editable) = probe(&ctx);
        assert!(editable);
        let open = |world: &mut World, state: &mut State| {
            click(&ctx, world, state, title.center());
            frame(&ctx, world, state, Vec::new());
            assert!(state.name_edit.editing(), "the click opened the field");
        };
        open(&mut world, &mut state);
        frame(&ctx, &mut world, &mut state, vec![egui::Event::Text("Blue shirt".into())]);
        assert_eq!(state.name.as_deref(), Some("Blue shirt"), "the click selected the whole name");
        frame(&ctx, &mut world, &mut state, vec![egui::Event::Text("|".into())]);
        assert_eq!(state.name.as_deref(), Some("Blue shirt"), "the inventory's characters only");
        frame(&ctx, &mut world, &mut state, key(egui::Key::Enter));
        frame(&ctx, &mut world, &mut state, Vec::new());
        assert!(!state.name_edit.editing(), "Enter shows the title again");
        assert!(state.unsaved(&world), "the typed name is an unsaved change");
        label(&ctx, &mut world, &mut state, "Blue shirt");

        open(&mut world, &mut state);
        frame(&ctx, &mut world, &mut state, vec![egui::Event::Text("Other".into())]);
        frame(&ctx, &mut world, &mut state, key(egui::Key::Escape));
        frame(&ctx, &mut world, &mut state, Vec::new());
        assert!(!state.name_edit.editing());
        assert_eq!(state.name.as_deref(), Some("Blue shirt"), "Escape gave this edit up");
        assert!(state.open && !state.close_confirmation, "Escape left the window alone");

        // Save pressed while the field is still open, with a name long enough
        // that the closed title, in any language, sends Import and Export to
        // a row of their own: the press closes the field and the release must
        // still reach Save.
        const LONG: &str = "Green shirt with long sleeves and a collar";
        let import = aurora_i18n::tr!("appearance-xml-import-button");
        open(&mut world, &mut state);
        frame(&ctx, &mut world, &mut state, vec![egui::Event::Text(LONG.into())]);
        let one_row = label(&ctx, &mut world, &mut state, &import).y;
        let save: egui::Rect = ctx
            .data(|data| data.get_temp(egui::Id::unique("wearable_save_button")))
            .expect("save button");
        let press = |pressed| {
            vec![
                egui::Event::PointerMoved(save.center()),
                egui::Event::PointerButton {
                    pos: save.center(),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]
        };
        assert!(frame(&ctx, &mut world, &mut state, press(true)).is_empty());
        assert!(matches!(
            &frame(&ctx, &mut world, &mut state, press(false))[..],
            [Action::Save(None)]
        ));
        assert!(!state.name_edit.editing());
        assert!(
            label(&ctx, &mut world, &mut state, &import).y > one_row,
            "the closed title took the buttons' room"
        );
        let Some(aurora_net::NetCommand::SaveWearable { rename, .. }) = state.save(&world, None) else {
            panic!("save")
        };
        assert_eq!(rename.as_deref(), Some(LONG));

        let (mut world, mut state, _) = crate::wearable_editor::tests::fixture(4);
        world.inventory.items.get_mut(&id).expect("shirt").owner_mask &= !crate::world::inventory::actions::MODIFY;
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        for _ in 0..3 {
            frame(&ctx, &mut world, &mut state, Vec::new());
        }
        let (title, editable) = probe(&ctx);
        assert!(!editable, "no field without the right to rename");
        click(&ctx, &mut world, &mut state, title.center());
        frame(&ctx, &mut world, &mut state, Vec::new());
        assert!(!state.name_edit.editing(), "a plain title takes no click");
        label(&ctx, &mut world, &mut state, "Wearable 4");
        assert!(state.name.is_none());
    }

    #[test]
    fn picker_finish_with_blank_texture_on_tattoo_layer_succeeds_without_error() {
        let (world, mut state, _) = crate::wearable_editor::tests::fixture(14);
        let slot = editor::slots(14)[0];
        state.open_picker(&world, slot);
        assert!(state.picker.open);
        let changed = state.finish_picker(&world, Some(aurora_prim::te::BLANK_TEXTURE));
        assert!(changed);
        assert!(state.message.is_empty());
        assert_eq!(
            state.draft.as_ref().unwrap().edited.textures.get(&slot),
            Some(&aurora_prim::te::BLANK_TEXTURE)
        );
    }
}
