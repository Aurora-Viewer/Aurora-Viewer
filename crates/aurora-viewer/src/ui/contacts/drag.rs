// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloateraddtocontactset.cpp,
//   newview/fsfloatercontactsetconfiguration.cpp,
//   newview/fspanelcontactsets.cpp
//     (C) 2013 Cinder Roxley @ Second Life
//     Boost Software License 1.0
//   newview/lggcontactsets.cpp
//     Copyright (C) 2011 Greg Hendrickson (LordGregGreg Back)
//     originally LGPL 2.1 or later
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Local contact-set assignment from the shared resident drag payload.

use super::*;
use crate::ui::call_invite::PersonDrag;

/// A resident's name dragged onto a contact set. A response that already
/// takes drags is used as it is: `Response::interact` registers it again
/// over its whole rect (egui 0.37), and the rect of a link that wraps covers
/// the names and links before it on its first row (#6100).
pub(crate) fn person_source(response: &egui::Response, id: Uuid) {
    if id.is_nil() {
        return;
    }
    if response.sense.senses_drag() {
        response.dnd_set_drag_payload(PersonDrag(id));
    } else {
        response.interact(Sense::click_and_drag()).dnd_set_drag_payload(PersonDrag(id));
    }
}

/// A contact set that takes the residents dropped on it; in a list whose
/// rows can be chosen together, a resident dropped while chosen brings the
/// others chosen with them.
pub(crate) fn set_target_with(response: &egui::Response, set: &str, chosen: &[Uuid]) {
    // Asking egui to release the wrong payload type would consume an
    // inventory item dragged through the same UI. Check before taking it.
    if ContactSets::is_internal(set) || !egui::DragAndDrop::has_payload_of_type::<PersonDrag>(&response.ctx) {
        return;
    }
    if response.dnd_hover_payload::<PersonDrag>().is_some() {
        response.ctx.set_cursor_icon(egui::CursorIcon::Copy);
    }
    if let Some(person) = response.dnd_release_payload::<PersonDrag>()
        && !person.0.is_nil()
    {
        context::request(
            &response.ctx,
            CtxAction::ContactSet(SetEdit::Add {
                set: set.to_owned(),
                ids: dropped(person.0, chosen),
            }),
        );
    }
}

/// The residents a drop of `person` adds: the ones chosen with them when
/// they are among them, else them alone.
fn dropped(person: Uuid, chosen: &[Uuid]) -> Vec<Uuid> {
    if chosen.contains(&person) { chosen.to_vec() } else { vec![person] }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn button(at: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    fn target(ctx: &egui::Context, events: Vec<egui::Event>, set: &str) -> (egui::Rect, bool) {
        let mut result = (egui::Rect::NOTHING, false);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(300.0, 200.0))),
                events,
                ..Default::default()
            },
            |ui| {
                let response = ui.allocate_response(Vec2::new(120.0, 40.0), Sense::hover());
                set_target_with(&response, set, &[]);
                result = (
                    response.rect,
                    egui::DragAndDrop::has_payload_of_type::<crate::ui::inventory::InvDrag>(ctx),
                );
            },
        );
        // This headless interaction test does not render font-atlas uploads.
        output.textures_delta.clear();
        result
    }

    #[test]
    fn a_resident_dropped_while_chosen_brings_the_others_chosen() {
        let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        assert_eq!(dropped(a, &[a, b]), [a, b]);
        assert_eq!(dropped(c, &[a, b]), [c]);
        assert_eq!(dropped(a, &[]), [a]);
    }

    #[test]
    fn contact_set_drop_accepts_residents_but_leaves_inventory_and_internal_sets_alone() {
        let ctx = egui::Context::default();
        let id = Uuid::from_u128(13);
        let rect = target(&ctx, Vec::new(), "Friends").0;
        let at = rect.center();
        target(&ctx, vec![egui::Event::PointerMoved(at), button(at, true)], "Friends");
        egui::DragAndDrop::set_payload(&ctx, PersonDrag(id));
        target(&ctx, vec![button(at, false)], "Friends");
        let requests = context::take_requests(&ctx);
        assert!(matches!(&requests[..], [CtxAction::ContactSet(SetEdit::Add {set,ids})] if set == "Friends" && ids == &[id]));
        target(&ctx, vec![button(at, true)], "Friends");
        egui::DragAndDrop::set_payload(&ctx, crate::ui::inventory::InvDrag(id));
        assert!(target(&ctx, vec![button(at, false)], "Friends").1);
        assert!(context::take_requests(&ctx).is_empty());
        target(&ctx, vec![button(at, true)], "All Sets");
        egui::DragAndDrop::set_payload(&ctx, PersonDrag(id));
        target(&ctx, vec![button(at, false)], "All Sets");
        assert!(context::take_requests(&ctx).is_empty());
    }
}
