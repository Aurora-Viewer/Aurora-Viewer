// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/llpanelprofileclassifieds.cpp,
//   newview/llpanelprofileclassifieds.h, newview/llfloaterprofile.cpp
//     Copyright (C) 2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, RLVa @showloc on New)
//   [Firestorm] newview/skins/default/xui/en/panel_profile_classified.xml,
//   newview/skins/default/xui/en/panel_profile_classifieds.xml,
//   newview/skins/default/xui/en/floater_publish_classified.xml,
//   newview/skins/default/xui/en/notifications.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Our classifieds being created and edited (LLPanelProfileClassifieds,
//! LLPanelProfileClassified and LLPublishClassifiedFloater,
//! `newview/llpanelprofileclassifieds.cpp`, originally LGPL 2.1): the rules
//! both profile styles follow (name, price, balance, what is sent), then the
//! form and the price window of the classic style. The Aurora style draws its
//! own form in `aurora::tabs`.
//!
//! Firestorm keeps one edit panel per classified; a window here keeps
//! one edit, so another classified is edited once this one is saved,
//! published or dropped. Its listing fee of OpenSim grids is not read.

use super::{
    ByteLimited, ClassifiedEdit, PictureSlot, ProfileAction, Publish, TAB_CLASSIFIEDS, TabCtx, Window, classified_of, fit_utf8, new_pick,
};
use crate::theme::Palette;
use crate::ui::widgets::{self, ChoiceList as _, flat_button};
use crate::world::World;
use aurora_net::profile::{MINIMUM_PRICE_FOR_LISTING, classified_flags, location_text};
use aurora_net::{ClassifiedInfo, NetCommand};
use egui::{FontId, RichText, Vec2};
use std::collections::HashSet;
use uuid::Uuid;

/// Limits of the fields (panel_profile_classified.xml: max_length_bytes of
/// classified_name_edit, max_length of classified_desc_edit).
pub(super) const NAME_MAX_BYTES: usize = 30;
pub(super) const DESC_MAX: usize = 256;
/// MAX_AVATAR_CLASSIFIEDS.
const MAX_CLASSIFIEDS: usize = 100;

// ------------------------------------------------------------ shared rules

/// LLPanelProfileClassified::isValidName: a name, starting with a letter
/// from A to Z or a digit (isalnum of its first byte).
pub(super) fn name_error(name: &str) -> Option<&'static str> {
    // LLPanelProfileClassified::isValidName checks only the first byte on
    // Save. The field prevalidates new insertions separately; received
    // Unicode elsewhere in an existing title must not block other edits.
    match name.bytes().next() {
        None => Some(aurora_i18n::tr!("ui-profile-aurora-classified-blank-name")),
        Some(b) if !b.is_ascii_alphanumeric() => Some(aurora_i18n::tr!("ui-profile-aurora-classified-alphanumeric")),
        _ => None,
    }
}

/// LLPanelProfileClassified::onSaveClick: the balance pays the smallest fee,
/// checked before the price is asked (ClassifiedInsufficientFunds).
pub(super) fn funds_error(balance: Option<i32>) -> Option<&'static str> {
    (balance.unwrap_or(0) < MINIMUM_PRICE_FOR_LISTING).then(|| aurora_i18n::tr!("ui-profile-aurora-classified-no-funds"))
}

/// LLPanelProfileClassified::onSaveClick's checks of a new classified, on
/// every way to its price: a valid name, and the balance for the lowest price.
pub(super) fn publishable(name: &str, balance: Option<i32>) -> Result<(), String> {
    match name_error(name).or_else(|| funds_error(balance)) {
        Some(error) => Err(error.to_owned()),
        None => Ok(()),
    }
}

/// LLPanelProfileClassified::onPublishFloaterPublishClicked: the price
/// typed, at least the fee.
fn publish_price(text: &str) -> Result<i32, String> {
    match text.trim().parse::<i32>() {
        Ok(price) if price >= MINIMUM_PRICE_FOR_LISTING => Ok(price),
        _ => Err(aurora_i18n::tr!(
            "ui-profile-aurora-classified-min-price",
            price = MINIMUM_PRICE_FOR_LISTING
        )),
    }
}

/// The field of a classified's title: ASCII as it is typed (prevalidator),
/// 30 bytes at most.
pub(super) fn title_field(ui: &mut egui::Ui, name: &mut String, font: &FontId) {
    let typed = widgets::restricted_text_field(ui, true, name, widgets::TextPolicy::Ascii, |b, ui| {
        egui::TextEdit::singleline(b).desired_width(ui.available_width()).font(font.clone())
    });
    if typed.changed() {
        fit_utf8(name, NAME_MAX_BYTES);
    }
}

/// The classified being edited, from the server's
/// (LLPanelProfileClassified::setEditMode).
pub(super) fn edit_of(c: &ClassifiedInfo) -> ClassifiedEdit {
    ClassifiedEdit {
        id: c.id,
        name: c.name.clone(),
        desc: c.desc.clone(),
        snapshot: c.snapshot,
        category: c.category,
        mature: classified_flags::is_mature(c.flags),
        auto_renew: c.flags & classified_flags::AUTO_RENEW != 0,
        pos: c.pos_global,
        parcel: c.parcel,
        sim_name: c.sim_name.clone(),
        parcel_name: c.parcel_name.clone(),
        location: None,
        // The price it was listed at. The reference viewers never read it back
        // into the form (mPriceForListing): once the profile is opened again,
        // their edit sends the L$50 minimum whatever was paid. An edit does not
        // change the price, so ours sends the one the server gave.
        price: c.price,
    }
}

/// A new classified at our position (resetControls), its texts still empty.
pub(super) fn new_classified(world: &World) -> ClassifiedEdit {
    if world.rlva.has("showloc") {
        return ClassifiedEdit::default();
    }
    let here = new_pick(world);
    let (parcel_name, snapshot) = world
        .parcel
        .as_ref()
        .map_or((String::new(), Uuid::nil()), |pa| (pa.name.clone(), pa.snapshot_id));
    ClassifiedEdit {
        id: Uuid::nil(),
        snapshot,
        category: world.classified_categories().first().map_or(1, |(id, _)| *id),
        pos: here.pos,
        sim_name: world.region_name(),
        parcel_name,
        location: here.location,
        price: MINIMUM_PRICE_FOR_LISTING,
        ..Default::default()
    }
}

/// LLPanelProfileClassified::onSetLocationClick: our position, parcel and
/// region now; the simulator finds the parcel once it is saved. Nothing under
/// @showloc: a new classified has no place then, and it would empty the one of
/// a published classified.
pub(super) fn set_here(world: &World, e: &mut ClassifiedEdit) {
    if world.rlva.has("showloc") {
        return;
    }
    let n = new_classified(world);
    e.pos = n.pos;
    e.sim_name = n.sim_name;
    e.parcel_name = n.parcel_name;
    e.parcel = Uuid::nil();
    e.location = n.location;
}

/// "Publish" at the price asked: the new classified is sent with it, or the
/// reason it is refused stays with the price. Refused under @showloc, stricter
/// than the reference viewers, which only grey New: the restriction can come
/// while the form is open, and a new classified shows where we are.
pub(super) fn publish_new(world: &World, w: &mut Window, actions: &mut Vec<ProfileAction>) {
    let Some(publish) = &mut w.publish else {
        return;
    };
    if world.rlva.has("showloc") {
        publish.error = Some(aurora_i18n::tr!("rlva-blocked").to_owned());
        return;
    }
    let name = w.classified_edit.as_ref().map_or("", |(e, _)| e.name.as_str());
    match publishable(name, world.balance).and_then(|()| publish_price(&publish.price)) {
        Ok(price) => {
            w.publish = None;
            if let Some((e, _)) = w.classified_edit.take() {
                let c = classified_of(&ClassifiedEdit { price, ..e });
                w.classified_sel = Some(c.id);
                actions.push(ProfileAction::Net(NetCommand::ClassifiedUpdate(Box::new(c))));
            }
        }
        Err(e) => publish.error = Some(e),
    }
}

/// Saving with the window a classified not published yet: its price is asked in
/// the Classifieds tab, with what already refuses it.
pub(super) fn ask_price(w: &mut Window, balance: Option<i32>) {
    let name = w.classified_edit.as_ref().map_or("", |(e, _)| e.name.as_str());
    let error = publishable(name, balance).err();
    w.publish.get_or_insert_with(Publish::default).error = error;
    w.classified_sel = Some(Uuid::nil());
    w.tab = TAB_CLASSIFIEDS;
    w.confirm_close = false;
}

/// The title of the classified changed is refused (isValidName): it is not
/// saved with the window, whose Classifieds tab opens on the form and says why.
pub(super) fn title_refused(w: &mut Window) -> bool {
    let Some((e, base)) = &w.classified_edit else {
        return false;
    };
    let Some(error) = name_error(&e.name).filter(|_| e != base) else {
        return false;
    };
    w.classified_error = Some(error);
    w.classified_sel = Some(e.id);
    w.tab = TAB_CLASSIFIEDS;
    // (the closing question would hide it)
    w.confirm_close = false;
    true
}

/// The changes to a published classified, sent (sendUpdate). A new one goes
/// through `publish_new`.
pub(super) fn save_edit(w: &mut Window, actions: &mut Vec<ProfileAction>) {
    if let Some((e, base)) = &mut w.classified_edit
        && !e.id.is_nil()
        && e != base
    {
        e.location = None;
        *base = e.clone();
        actions.push(ProfileAction::Net(NetCommand::ClassifiedUpdate(Box::new(classified_of(e)))));
    }
}

// ----------------------------------------------------------- classic style

/// A new classified as the classic form opens on it
/// (LLPanelProfileClassified::onOpen): named after the parcel, or the region,
/// with the parcel's description; Moderate content is the first of its list.
fn classic_draft(world: &World) -> ClassifiedEdit {
    let here = new_pick(world);
    let (mut name, mut desc) = (here.name, here.desc);
    fit_utf8(&mut name, NAME_MAX_BYTES);
    fit_utf8(&mut desc, DESC_MAX);
    ClassifiedEdit {
        name,
        desc,
        mature: true,
        ..new_classified(world)
    }
}

/// The classified of this window not published yet.
pub(super) fn unpublished(w: &Window) -> bool {
    w.classified_edit.as_ref().is_some_and(|(e, _)| e.id.is_nil())
}

/// Unsaved changes to a classified other than `id`: they are finished first,
/// the window keeping one edit.
fn other_edit(w: &Window, id: Uuid) -> bool {
    w.classified_edit.as_ref().is_some_and(|(e, base)| e.id != id && e != base)
}

fn open_edit(w: &mut Window, e: ClassifiedEdit, base: ClassifiedEdit) {
    w.classified_sel = Some(e.id);
    w.classified_edit = Some((e, base));
    w.classified_error = None;
    w.publish = None;
    w.confirm_delete = None;
}

/// Leaves the edit without saving it; a new classified is dropped, the
/// server knows nothing of it.
pub(super) fn drop_edit(w: &mut Window) {
    if unpublished(w) {
        w.classified_sel = None;
        // (the closing question was about it)
        w.confirm_close = false;
    }
    w.classified_edit = None;
    w.classified_error = None;
    w.publish = None;
}

/// "New…" (LLPanelProfileClassifieds::onClickNewBtn), greyed at 100
/// classifieds and under @showloc (canAddNewClassified, updateButtons), and
/// until the list is there to be counted (processProperties).
pub(super) fn new_button(ui: &mut egui::Ui, world: &World, w: &mut Window) {
    let room = world
        .profiles
        .classified_lists
        .get(&w.id)
        .is_some_and(|l| l.len() < MAX_CLASSIFIEDS);
    let hidden_place = world.rlva.has("showloc");
    let busy = unpublished(w) || other_edit(w, Uuid::nil());
    let button = ui
        .add_enabled(
            !hidden_place && !busy && room,
            egui::Button::new(aurora_i18n::tr!("ui-profile-new-2")),
        )
        .on_hover_text(aurora_i18n::tr!("ui-profile-new-classified-help"));
    let button = match (hidden_place, busy) {
        (true, _) => button.on_disabled_hover_text(aurora_i18n::tr!("rlva-blocked")),
        (_, true) => button.on_disabled_hover_text(aurora_i18n::tr!("ui-profile-classified-finish-first")),
        _ => button,
    };
    if button.clicked() {
        open_edit(w, classic_draft(world), ClassifiedEdit::default());
    }
}

/// "Edit" of one of our classifieds (LLPanelProfileClassified::onEditClick).
pub(super) fn edit_button(ui: &mut egui::Ui, w: &mut Window, info: &ClassifiedInfo) {
    let button = ui
        .add_enabled(!other_edit(w, info.id), egui::Button::new(aurora_i18n::tr!("common-edit")))
        .on_disabled_hover_text(aurora_i18n::tr!("ui-profile-classified-finish-first"));
    if button.clicked() {
        let e = edit_of(info);
        open_edit(w, e.clone(), e);
    }
}

/// "Delete…" answered by yes: a new classified is only dropped, the server
/// knows nothing of it (callbackDeleteClassified).
pub(super) fn delete(w: &mut Window, id: Uuid, actions: &mut Vec<ProfileAction>) {
    if !id.is_nil() {
        actions.push(ProfileAction::Net(NetCommand::ClassifiedDelete(id)));
    }
    if w.classified_edit.as_ref().is_some_and(|(e, _)| e.id == id) {
        drop_edit(w);
    }
}

/// The classifieds of the left list: the server's, then our new one, the one
/// being edited under the title typed (onTitleChange).
pub(super) fn listed(w: &Window, world: &World) -> Vec<(Uuid, String)> {
    let mut items = world.profiles.classified_lists.get(&w.id).cloned().unwrap_or_default();
    if let Some((e, _)) = &w.classified_edit {
        match items.iter_mut().find(|(id, _)| *id == e.id) {
            Some(item) => item.1.clone_from(&e.name),
            None if e.id.is_nil() => items.push((e.id, e.name.clone())),
            None => {}
        }
    }
    items
}

/// AURORA_DEMO_PROFILE=self:classic:3:form / self:classic:3:publish.
pub(super) fn demo(w: &mut Window, world: &World) {
    match w.demo_classified {
        Some(false) => {
            let first = world.profiles.classified_lists.get(&w.id).and_then(|l| l.first());
            if let Some(c) = first.and_then(|(id, _)| world.profiles.classifieds.get(id)) {
                let e = edit_of(c);
                open_edit(w, e.clone(), e);
                w.demo_classified = None;
            }
        }
        Some(true) => {
            open_edit(w, classic_draft(world), ClassifiedEdit::default());
            w.publish = Some(Publish::default());
            w.demo_classified = None;
        }
        None => {}
    }
}

/// Our classified as a form (edit_panel of panel_profile_classified.xml),
/// scrolled in `height`, then below it Save and Cancel
/// (publish_layout_panel); a new one has Publish alone, and "Delete…" drops
/// it (LLPanelProfileClassified::updateButtons).
pub(super) fn form(
    ui: &mut egui::Ui,
    c: &TabCtx,
    w: &mut Window,
    height: f32,
    wanted_images: &mut HashSet<Uuid>,
    actions: &mut Vec<ProfileAction>,
    pick_picture: &mut Option<(PictureSlot, Uuid)>,
) {
    let p = c.p;
    // the texts stay as they were checked while their price is asked
    if w.publish.is_some() {
        ui.disable();
    }
    let error = if w.classified_error.is_some() { 20.0 } else { 0.0 };
    let foot = ui.spacing().interact_size.y + 3.0 * ui.spacing().item_spacing.y + 6.0 + error;
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt(("classified-form", w.classified_edit.as_ref().map(|(e, _)| e.id)))
        .max_height((height - foot).max(60.0))
        .auto_shrink([false, true])
        .show(ui, |ui| fields(ui, c, w, wanted_images, pick_picture));
    let Some((e, base)) = &w.classified_edit else {
        return;
    };
    let (creating, dirty) = (e.id.is_nil(), e != base);
    widgets::divider(ui, p);
    let (mut save, mut cancel) = (false, false);
    ui.horizontal(|ui| {
        if creating {
            save = ui.button(aurora_i18n::tr!("ui-profile-aurora-publish-ellipsis")).clicked();
        } else {
            save = ui.add_enabled(dirty, egui::Button::new(aurora_i18n::tr!("common-save"))).clicked();
            cancel = ui.button(aurora_i18n::tr!("common-cancel")).clicked();
        }
    });
    if let Some(error) = w.classified_error {
        ui.label(RichText::new(error).size(12.0).color(p.danger));
    }
    if save {
        save_clicked(w, c.world.balance, actions);
    }
    if cancel {
        drop_edit(w);
    }
}

/// The fields of the form.
fn fields(
    ui: &mut egui::Ui,
    c: &TabCtx,
    w: &mut Window,
    wanted_images: &mut HashSet<Uuid>,
    pick_picture: &mut Option<(PictureSlot, Uuid)>,
) {
    let (p, world) = (c.p, c.world);
    let window = w.id;
    let Some((e, _)) = w.classified_edit.as_mut() else {
        return;
    };
    let before = e.clone();
    let width = (ui.available_width() - 12.0).clamp(0.0, 280.0);
    ui.set_max_width(width);
    if !e.snapshot.is_nil() {
        wanted_images.insert(e.snapshot);
    }
    if widgets::picture(
        ui,
        p,
        c.images.get(&e.snapshot),
        Vec2::new(width, width * 161.0 / 260.0),
        "photo-filled",
        "",
    )
    .on_hover_text(aurora_i18n::tr!("ui-profile-click-change-image"))
    .clicked()
    {
        *pick_picture = Some((PictureSlot::Classified(window, e.id), e.snapshot));
    }
    let head = |ui: &mut egui::Ui, text: &str| {
        ui.label(RichText::new(text).size(12.0).strong().color(p.ink));
    };
    head(ui, aurora_i18n::tr!("ui-profile-aurora-title"));
    title_field(ui, &mut e.name, &FontId::proportional(12.5));
    head(ui, aurora_i18n::tr!("common-description"));
    description_field(ui, window, width, &mut e.desc);
    head(ui, aurora_i18n::tr!("ui-profile-location-2"));
    let place = match &e.location {
        Some(text) => text.clone(),
        None => location_text(&[&e.parcel_name, &e.sim_name], e.pos),
    };
    ui.add(egui::Label::new(RichText::new(world.rlva_filter_text(&place)).size(12.0).color(p.muted)).wrap());
    // greyed under @showloc like the button of a pick, stricter than the
    // reference viewers, whose classifieds have no test here: they would write
    // where we are in the form
    if ui
        .add_enabled(
            !world.rlva.has("showloc"),
            egui::Button::new(aurora_i18n::tr!("ui-profile-set-location")),
        )
        .on_disabled_hover_text(aurora_i18n::tr!("rlva-blocked"))
        .clicked()
    {
        set_here(world, e);
    }
    let row = |ui: &mut egui::Ui, label: &str, control: &mut dyn FnMut(&mut egui::Ui)| {
        ui.horizontal(|ui| {
            ui.add_sized([110.0, 16.0], egui::Label::new(RichText::new(label).size(12.0).color(p.muted)));
            control(ui);
        });
    };
    row(ui, aurora_i18n::tr!("common-category"), &mut |ui| {
        egui::ComboBox::from_id_salt(("classic-classified-category", window))
            .width(ui.available_width())
            .truncate()
            .selected_text(world.classified_category(e.category))
            .show_choices(ui, |ui| {
                for (id, name) in world.classified_categories() {
                    widgets::choice_value(ui, &mut e.category, id, name);
                }
            });
    });
    row(ui, aurora_i18n::tr!("ui-profile-content-type"), &mut |ui| {
        let moderate = aurora_i18n::tr!("ui-profile-aurora-content-moderate");
        let general = aurora_i18n::tr!("ui-profile-aurora-content-general");
        egui::ComboBox::from_id_salt(("classic-classified-content", window))
            .width(ui.available_width())
            .truncate()
            .selected_text(if e.mature { moderate } else { general })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut e.mature, true, moderate);
                ui.selectable_value(&mut e.mature, false, general);
            });
    });
    widgets::switch_labeled(ui, p, &mut e.auto_renew, aurora_i18n::tr!("ui-profile-aurora-renew-weekly"));
    if *e != before {
        w.classified_error = None;
    }
}

/// The description, 100 px high, 256 bytes at most.
fn description_field(ui: &mut egui::Ui, window: Uuid, width: f32, desc: &mut String) {
    const HEIGHT: f32 = 100.0;
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt(("classified_desc", window))
        .max_width(width)
        .max_height(HEIGHT)
        .show(ui, |ui| {
            // beside the scroll bar's strip once the text is longer
            let width = ui.available_width();
            let field = ui.add_sized(
                [width, HEIGHT],
                egui::TextEdit::multiline(&mut ByteLimited::new(desc, DESC_MAX))
                    .desired_width(width)
                    .font(FontId::proportional(12.5)),
            );
            widgets::text_drag_autoscroll(ui, &field);
        });
}

/// LLPanelProfileClassified::onSaveClick: the name, then for a new
/// classified the balance and its price; a published one is sent and its form
/// closes.
fn save_clicked(w: &mut Window, balance: Option<i32>, actions: &mut Vec<ProfileAction>) {
    let creating = unpublished(w);
    w.classified_error = w
        .classified_edit
        .as_ref()
        .and_then(|(e, _)| name_error(&e.name))
        .or_else(|| creating.then(|| funds_error(balance)).flatten());
    if w.classified_error.is_some() {
        return;
    }
    if creating {
        w.publish = Some(Publish::default());
    } else {
        save_edit(w, actions);
        drop_edit(w);
    }
}

/// LLPublishClassifiedFloater (floater_publish_classified.xml): the price of
/// a new classified, before it is published.
pub(super) fn price_dialog(ctx: &egui::Context, p: &Palette, world: &World, w: &mut Window, actions: &mut Vec<ProfileAction>) {
    if !unpublished(w) {
        w.publish = None;
    }
    let Some(publish) = &mut w.publish else {
        return;
    };
    let (mut confirmed, mut cancelled) = (false, false);
    let id = egui::Id::unique(("profile-publish-classified", w.id));
    // over the profile, whose form waits for the answer: a window could be
    // lost behind it
    let modal = widgets::Modal::new(id).show(ctx, |ui| {
        ui.set_width(300.0);
        ui.label(
            RichText::new(aurora_i18n::tr!("ui-profile-publish-classified-title"))
                .size(17.0)
                .color(p.ink),
        );
        ui.add_space(8.0);
        widgets::dialog_text(ui, aurora_i18n::tr!("ui-profile-publish-classified-text"));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-inventory-properties-price-l"))
                    .size(12.5)
                    .color(p.ink),
            );
            // max_val="999999"
            let typed = widgets::restricted_text_field(ui, true, &mut publish.price, widgets::TextPolicy::Digits, |b, _| {
                egui::TextEdit::singleline(b).desired_width(70.0).char_limit(6)
            });
            if typed.changed() {
                publish.error = None;
            }
        });
        if let Some(e) = &publish.error {
            ui.add(egui::Label::new(RichText::new(e).size(12.0).color(p.danger)).wrap());
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                cancelled = flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked();
                confirmed = widgets::primary_button_sized(
                    ui,
                    p,
                    aurora_i18n::tr!("ui-profile-aurora-publish-button"),
                    Vec2::new(100.0, ui.spacing().interact_size.y),
                )
                .clicked();
            });
        });
    });
    if confirmed {
        publish_new(world, w, actions);
        if w.publish.is_none() {
            // (the closing question was about it)
            w.confirm_close = false;
        }
    } else if cancelled || modal.should_close() {
        w.publish = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_classified_name_like_the_legacy_viewer() {
        assert!(name_error("").is_some());
        assert!(name_error("« Atelier »").is_some(), "punctuation first");
        assert!(name_error("Écoles").is_some(), "isalnum of the first byte: A to Z or a digit");
        assert!(name_error("Atelier ouvert").is_none());
        assert!(name_error("3 chalets").is_none());
        assert!(
            name_error("A 桜龍 Été").is_none(),
            "existing titles are checked by their first byte on Save"
        );
        // 30 bytes at most, never through a character
        let clipped = |text: &str, max| {
            let mut s = text.to_owned();
            fit_utf8(&mut s, max);
            s
        };
        assert_eq!(
            clipped("Cours de construction du samedi", NAME_MAX_BYTES),
            "Cours de construction du samed"
        );
        assert_eq!(clipped("ééééééééééééééééé", NAME_MAX_BYTES).len(), 30);
        assert_eq!(clipped("éééééééééééééééé!", 31).chars().count(), 15);
    }

    #[test]
    fn the_price_of_a_new_classified() {
        assert_eq!(publish_price("50"), Ok(50));
        assert_eq!(publish_price(" 120 "), Ok(120));
        assert!(publish_price("49").is_err());
        assert!(publish_price("cinquante").is_err());
        assert!(publish_price("").is_err());
        assert!(funds_error(None).is_some(), "a balance not received yet pays nothing");
        assert!(funds_error(Some(49)).is_some());
        assert!(funds_error(Some(50)).is_none());
    }

    #[test]
    fn a_classified_edit_keeps_its_flags() {
        let c = ClassifiedInfo {
            id: Uuid::from_u128(5),
            flags: classified_flags::AUTO_RENEW | classified_flags::QUERY_INC_MATURE,
            price: 75,
            ..Default::default()
        };
        let e = edit_of(&c);
        assert!(e.mature && e.auto_renew);
        let back = classified_of(&e);
        assert_eq!(back.id, c.id);
        assert_eq!(back.flags, c.flags);
        assert_eq!(back.price, 75, "an edit sends back what it cost");
        // a new one gets its id when sent
        let fresh = ClassifiedEdit::default();
        assert!(!classified_of(&fresh).id.is_nil());
    }

    #[test]
    fn a_new_classified_is_sent_only_at_a_price_that_pays_the_fee() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.balance = Some(1000);
        let mut w = Window::new(Uuid::from_u128(1));
        let mut actions = Vec::new();
        let draft = ClassifiedEdit {
            name: "Workshop".into(),
            ..Default::default()
        };
        open_edit(&mut w, draft, ClassifiedEdit::default());
        save_edit(&mut w, &mut actions);
        assert!(actions.is_empty(), "Save never publishes a new one");
        w.publish = Some(Publish {
            price: "49".into(),
            ..Default::default()
        });
        publish_new(&world, &mut w, &mut actions);
        assert!(actions.is_empty() && unpublished(&w));
        assert!(
            w.publish.as_ref().is_some_and(|p| p.error.is_some()),
            "the reason stays with the price"
        );
        w.publish.as_mut().unwrap().price = "120".into();
        // the restriction came with the form open
        world.agent_id = Uuid::from_u128(1);
        world.rlva.configure(true);
        world.rlva_console_input("@showloc=n");
        assert!(world.rlva.has("showloc"));
        publish_new(&world, &mut w, &mut actions);
        assert!(actions.is_empty() && unpublished(&w), "it would show where we are");
        assert_eq!(
            w.publish.as_ref().and_then(|p| p.error.as_deref()),
            Some(aurora_i18n::tr!("rlva-blocked"))
        );
        world.rlva_console_input("@showloc=y");
        // the title and the balance are checked again: a price asked in the
        // other look can come before the form's own check
        w.classified_edit.as_mut().unwrap().0.name.clear();
        publish_new(&world, &mut w, &mut actions);
        assert!(actions.is_empty() && unpublished(&w), "no title");
        assert_eq!(w.publish.as_ref().and_then(|p| p.error.as_deref()), name_error(""));
        w.classified_edit.as_mut().unwrap().0.name = "Workshop".into();
        world.balance = Some(49);
        publish_new(&world, &mut w, &mut actions);
        assert!(actions.is_empty() && unpublished(&w), "no money");
        assert_eq!(w.publish.as_ref().and_then(|p| p.error.as_deref()), funds_error(Some(49)));
        world.balance = Some(1000);
        publish_new(&world, &mut w, &mut actions);
        assert!(matches!(&actions[..], [ProfileAction::Net(NetCommand::ClassifiedUpdate(c))]
                if c.price == 120 && c.name == "Workshop" && w.classified_sel == Some(c.id)));
        assert!(w.publish.is_none() && w.classified_edit.is_none());
        publish_new(&world, &mut w, &mut actions);
        assert_eq!(actions.len(), 1, "paid once");
    }
}
