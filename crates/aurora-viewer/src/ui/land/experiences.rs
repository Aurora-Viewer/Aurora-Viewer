// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llpanelexperiencelisteditor.cpp,
//   newview/llpanelexperiencelisteditor.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Experiences" (LLPanelLandExperiences with two LLPanelExperienceListEditor:
//! allowed and blocked experiences, sent as access lists
//! AL_ALLOW_EXPERIENCE / AL_BLOCK_EXPERIENCE). The classic list shows the name
//! only, as the Legacy Viewer's list does; the Aurora Manage section and the
//! experience pickers add the muted creator line (see `describe`).

use super::{Dialog, LandUi, View};
use crate::theme::Palette;
use crate::world::World;
use crate::world::land::powers;
use aurora_net::land::{AL_ALLOW_EXPERIENCE, AL_BLOCK_EXPERIENCE, PARCEL_MAX_EXPERIENCE_LIST};
use egui::{FontId, RichText, Vec2};
use uuid::Uuid;

pub(super) fn show(ui: &mut egui::Ui, p: &Palette, s: &mut LandUi, v: &View, world: &mut World) {
    if v.parcel.is_none() {
        super::no_selection(ui, p);
        return;
    }
    let editable = v.can(powers::LAND_OPTIONS);
    let sel = world.land.sel.clone();
    let (allowed, blocked) = sel.as_ref().map_or((Vec::new(), Vec::new()), |s| {
        (s.allowed_experiences.clone(), s.blocked_experiences.clone())
    });
    let half_h = (ui.available_height() - 10.0) / 2.0;
    for (kind, list, title, help) in [
        (
            AL_ALLOW_EXPERIENCE,
            &allowed,
            aurora_i18n::tr!("ui-land-experiences-allowed-experiences"),
            aurora_i18n::tr!("ui-land-experiences-only-experiences-defined-for-the-parcel-are-allowed-allowed"),
        ),
        (
            AL_BLOCK_EXPERIENCE,
            &blocked,
            aurora_i18n::tr!("ui-land-experiences-blocked-experiences"),
            aurora_i18n::tr!("ui-land-experiences-any-resident-experience-can-be-blocked-blocked-experiences-cannot"),
        ),
    ] {
        let selected = if kind == AL_ALLOW_EXPERIENCE {
            &mut s.allowed_exp_sel
        } else {
            &mut s.blocked_exp_sel
        };
        if selected.is_some_and(|id| !list.contains(&id)) {
            *selected = None;
        }
        let mut remove = None;
        let mut add = false;
        // The classic Legacy list shows the name only (LLPanelExperienceListEditor).
        let rows: Vec<(Uuid, String)> = list
            .iter()
            .map(|id| {
                let name = world
                    .land
                    .experience_name(id)
                    .unwrap_or_else(|| aurora_i18n::tr!("common-loading").to_owned());
                (*id, name)
            })
            .collect();
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), half_h),
            egui::Layout::left_to_right(egui::Align::Min),
            |ui| {
                let list_w = 300.0;
                ui.allocate_ui_with_layout(Vec2::new(list_w + 90.0, half_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).size(12.0).color(p.ink));
                        // ExperiencesCounter
                        ui.label(
                            RichText::new(aurora_i18n::tr!(
                                "status-parcel-max-experience-list-max",
                                value0 = format!("{}", list.len()),
                                PARCEL_MAX_EXPERIENCE_LIST = format!("{}", PARCEL_MAX_EXPERIENCE_LIST)
                            ))
                            .size(12.0)
                            .color(p.muted),
                        );
                    });
                    ui.horizontal_top(|ui| {
                        let list_h = half_h - 30.0;
                        egui::Frame::new().fill(p.field).show(ui, |ui| {
                            ui.set_width(list_w);
                            ui.set_max_width(list_w);
                            ui.set_min_height(list_h);
                            crate::ui::scroll_area::ScrollArea::vertical()
                                .id_salt(("land_xp", kind))
                                .max_height(list_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.set_width(list_w - 12.0);
                                        if rows.is_empty() {
                                            ui.label(RichText::new(aurora_i18n::tr!("status-empty")).size(12.0).color(p.muted));
                                        }
                                        for (id, name) in &rows {
                                            let (rect, r) = ui.allocate_exact_size(Vec2::new(list_w - 12.0, 20.0), egui::Sense::click());
                                            let fill = if *selected == Some(*id) {
                                                p.violet.gamma_multiply(0.6)
                                            } else if r.hovered() {
                                                p.raised
                                            } else {
                                                p.field
                                            };
                                            ui.painter().rect_filled(rect, 0.0, fill);
                                            ui.painter().text(
                                                rect.left_center() + Vec2::new(6.0, 0.0),
                                                egui::Align2::LEFT_CENTER,
                                                name,
                                                FontId::proportional(12.0),
                                                p.ink,
                                            );
                                            if r.clicked() {
                                                *selected = Some(*id);
                                            }
                                        }
                                    });
                                });
                        });
                        ui.vertical(|ui| {
                            ui.set_min_width(90.0);
                            if super::button(ui, p, aurora_i18n::tr!("common-add-2"), can_add(editable, list.len())).clicked() {
                                add = true;
                            }
                            if super::button(ui, p, aurora_i18n::tr!("common-delete"), editable && selected.is_some()).clicked() {
                                remove = *selected;
                            }
                            // checkButtonsEnabled: Profile with one experience
                            // selected, even read only
                            if super::button(ui, p, aurora_i18n::tr!("common-profile-2"), selected.is_some()).clicked()
                                && let Some(id) = *selected
                            {
                                world.experiences.open_profile(id);
                            }
                        });
                    });
                });
                ui.add_space(8.0);
                ui.add(egui::Label::new(RichText::new(help).size(12.0).color(p.muted)).wrap());
            },
        );
        if let Some(id) = remove {
            remove_experience(world, kind, id);
            *selected = None;
        }
        if add {
            open_picker(s, world, kind);
        }
    }
}

/// LLPanelExperienceListEditor::checkButtonsEnabled: Add needs the right to
/// change the parcel's options (setReadonly from LLPanelLandExperiences::
/// refresh, GP_LAND_OPTIONS). Firestorm leaves Add on with a full list and
/// lets the server refuse the extra entry; both styles grey it at
/// PARCEL_MAX_EXPERIENCE_LIST instead, as the counter already shows the limit.
pub(super) fn can_add(editable: bool, count: usize) -> bool {
    editable && count < PARCEL_MAX_EXPERIENCE_LIST
}

/// LLPanelExperienceListEditor::onAdd: a fresh experience picker for this
/// list (the previous one is replaced, like mPicker.markDead), with the
/// rating filter at the agent's preferred maturity.
pub(super) fn open_picker(s: &mut LandUi, world: &mut World, kind: u32) {
    let maturity = world.maturity.preferred.unwrap_or(42);
    world.land.experience_search = None;
    s.dialog = Some(Dialog::ExperiencePicker(super::dialogs::ExperiencePicker::new(kind, maturity)));
}

/// The two lines of an experience's row in the Aurora Manage section and the
/// experience pickers: its name and its creator's display name. The details
/// are asked once when unknown. An empty name, and one whose details could
/// not be read, shows untitled, as LLPanelExperienceListEditor::onExperienceDetails
/// does (ExperienceNameUntitled, indra/newview/llpanelexperiencelisteditor.cpp).
///
/// The creator line is Aurora's: the Legacy Viewer's lists, including About
/// Land's classic list, show the name only, and two experiences with the same
/// name cannot be told apart without their creator. The classic list keeps
/// the Legacy Viewer's name-only rows; this helper is not used there.
pub(super) fn describe(world: &mut World, id: Uuid) -> (String, Option<String>) {
    let Some(owner) = world
        .land
        .experience(&id)
        .map(|d| (!d.invalid()).then_some(d.owner).filter(|o| !o.is_nil()))
    else {
        return (aurora_i18n::tr!("common-loading").into(), None);
    };
    let name = world
        .land
        .experience_name(&id)
        .unwrap_or_else(|| aurora_i18n::tr!("common-loading").into());
    (name, owner.and_then(|owner| super::creator_name(world, owner)))
}

/// experienceRemoved: EXPERIENCE_KEY_TYPE_NONE, then the list goes out.
pub(super) fn remove_experience(world: &mut World, kind: u32, id: Uuid) {
    if let Some(sel) = world.land.sel.as_mut() {
        sel.allowed_experiences.retain(|x| *x != id);
        sel.blocked_experiences.retain(|x| *x != id);
        sel.revision += 1;
        world.land.send_lists(kind);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn add_needs_land_options_and_room_in_the_list() {
        assert!(can_add(true, 0));
        assert!(can_add(true, PARCEL_MAX_EXPERIENCE_LIST - 1));
        assert!(!can_add(true, PARCEL_MAX_EXPERIENCE_LIST));
        assert!(!can_add(false, 0));
    }

    #[test]
    fn add_opens_a_fresh_picker_for_the_list() {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.maturity.preferred = Some(13);
        let mut s = LandUi::default();
        open_picker(&mut s, &mut world, AL_BLOCK_EXPERIENCE);
        let Some(Dialog::ExperiencePicker(picker)) = &s.dialog else {
            panic!("no experience picker");
        };
        assert_eq!(picker.kind, AL_BLOCK_EXPERIENCE);
        assert_eq!(picker.maturity, 13);
        assert!(picker.query.is_empty());
        assert!(world.land.experience_search.is_none());
    }
}
