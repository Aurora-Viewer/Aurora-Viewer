// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaterim.cpp, newview/fsfloaterim.h,
//   newview/llfloaterimsession.cpp, newview/llfloaterimsession.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Adding residents to a conversation (FSFloaterIM::addSessionParticipants,
//! llfloaterimsession.cpp / fsfloaterim.cpp, originally LGPL 2.1): from the
//! call strip's "Add" (the resident picker, several at once) or a resident
//! dragged onto the conversation. A conference invites them; a
//! conversation with one resident asks first (ConfirmAddingChatParticipants)
//! and becomes a new conference.

use super::avatar_picker::AvatarPicker;
use super::widgets::{self, ActionKind, action_button};
use crate::theme::Palette;
use crate::world::World;
use crate::world::calls::AddOutcome;
use egui::RichText;
use uuid::Uuid;

/// A resident dragged from a list (Contacts, People), dropped on a
/// conversation to add them (the DAD_PERSON drop of LLFloaterIMSession).
#[derive(Debug, Clone, Copy)]
pub struct PersonDrag(pub Uuid);

/// How long the selection noted by a dragged row stays the drag's: the row
/// notes it again each frame it is dragged, so an older one is another
/// drag's.
const CHOSEN_FRESH: f64 = 0.5;

/// The residents chosen in the list a drag started from.
#[derive(Clone)]
struct DragChosen {
    person: Uuid,
    chosen: Vec<Uuid>,
    at: f64,
}

impl PersonDrag {
    /// The row being dragged tells its list's selection: a drop on a
    /// conversation brings every resident chosen with it (#6395), as the
    /// reference viewers drag one DAD_PERSON per selected resident.
    pub fn note_chosen(response: &egui::Response, person: Uuid, chosen: &[Uuid]) {
        if !response.dragged() {
            return;
        }

        let ctx = &response.ctx;
        let noted = DragChosen {
            person,
            chosen: chosen.to_vec(),
            at: ctx.input(|i| i.time),
        };
        ctx.data_mut(|d| d.insert_temp(chosen_key(), noted));
    }

    /// The residents a drop of this drag adds.
    pub fn residents(self, ctx: &egui::Context) -> Vec<Uuid> {
        let noted: Option<DragChosen> = ctx.data(|d| d.get_temp(chosen_key()));

        brought(self.0, noted.as_ref(), ctx.input(|i| i.time))
    }
}

fn chosen_key() -> egui::Id {
    egui::Id::unique("person_drag_chosen")
}

/// The residents chosen with `person` when its row noted them for this
/// drag, else `person` alone: dragged while not chosen, from a list
/// without a selection, or a selection noted for an earlier drag.
fn brought(person: Uuid, noted: Option<&DragChosen>, now: f64) -> Vec<Uuid> {
    match noted {
        Some(n) if n.person == person && n.chosen.contains(&person) && now - n.at <= CHOSEN_FRESH => n.chosen.clone(),
        _ => vec![person],
    }
}

#[derive(Default)]
pub struct CallInviteUi {
    picker: AvatarPicker,
    /// The conversation the picker adds to.
    target: Option<Uuid>,
    /// A conversation with one resident and the residents to add, waiting
    /// for the confirmation.
    confirm: Option<(Uuid, Vec<Uuid>)>,
}

impl CallInviteUi {
    /// "Add" of a conversation: the resident picker, several at once.
    pub fn pick_for(&mut self, conversation: Uuid) {
        self.target = Some(conversation);
        self.picker.open("call_invite_picker", true);
    }

    /// Residents to add to a conversation (picked or dropped).
    pub fn add(&mut self, world: &mut World, conversation: Uuid, residents: Vec<Uuid>) {
        if let AddOutcome::Confirm(agents) = world.invite_to_conversation(conversation, residents) {
            self.confirm = Some((conversation, agents));
        }
    }

    /// The picker and the confirmation. Returns the conversation with one
    /// resident that the confirmed addition closed (its conference took over).
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, world: &mut World) -> Option<Uuid> {
        if let Some(ids) = self.picker.show(ctx, p, world)
            && let Some(conversation) = self.target.take()
        {
            self.add(world, conversation, ids);
        }
        if !self.picker.open {
            self.target = None;
        }
        let (other, agents) = self.confirm.clone()?;
        let mut answer = None;
        let response = widgets::Modal::new(egui::Id::unique("call_invite_confirm")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-call-invite-confirm-title"))
                    .size(17.0)
                    .strong()
                    .color(p.ink),
            );
            ui.add_space(6.0);
            crate::ui::widgets::dialog_text(ui, aurora_i18n::tr!("ui-call-invite-confirm-text"));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let size = egui::Vec2::new(0.0, 26.0);
                if action_button(ui, p, "user-plus", aurora_i18n::tr!("common-ok"), ActionKind::Primary, size).clicked() {
                    answer = Some(true);
                }
                if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                    answer = Some(false);
                }
            });
        });
        if response.should_close() {
            answer.get_or_insert(false);
        }
        match answer {
            Some(true) => {
                self.confirm = None;
                world.convert_to_conference(other, agents);
                Some(other)
            }
            Some(false) => {
                self.confirm = None;
                None
            }
            None => None,
        }
    }
}

#[cfg(test)]
mod drag_tests {
    use super::*;

    /// #6395: the residents chosen with the one dragged come along; one
    /// dragged while not chosen, or a selection left by an earlier drag,
    /// brings them alone.
    #[test]
    fn a_dragged_resident_brings_the_others_chosen() {
        let [a, b, c] = [1, 2, 3].map(Uuid::from_u128);
        let noted = |person, chosen: &[Uuid], at| DragChosen {
            person,
            chosen: chosen.to_vec(),
            at,
        };

        assert_eq!(brought(a, Some(&noted(a, &[a, b, c], 10.0)), 10.1), [a, b, c]);
        assert_eq!(brought(a, None, 10.0), [a]);

        // dragged while not among the chosen
        assert_eq!(brought(c, Some(&noted(c, &[a, b], 10.0)), 10.0), [c]);

        // another resident's drag, or an old one of the same resident
        assert_eq!(brought(b, Some(&noted(a, &[a, b], 10.0)), 10.0), [b]);
        assert_eq!(brought(a, Some(&noted(a, &[a, b], 10.0)), 10.0 + CHOSEN_FRESH + 0.1), [a]);
    }
}
