// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaterim.cpp, newview/fsfloaterim.h,
//   newview/llavatarlist.cpp, newview/llfloaterimsession.cpp,
//   newview/llfloaterimsession.h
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

/// How many frames the selection noted by a dragged row stays the drag's:
/// the row notes it again each frame it is dragged, and the release comes
/// the frame after. An older one is another drag's, or its list closed.
const CHOSEN_FRAMES: u64 = 1;

/// The residents chosen in the list a drag started from.
#[derive(Clone, Default)]
struct DragChosen {
    person: Uuid,
    chosen: Vec<Uuid>,
    frame: u64,
}

impl PersonDrag {
    /// The row being dragged tells its list's selection: a drop on a
    /// conversation brings every resident chosen with it (#6395), as the
    /// reference viewers drag one DAD_PERSON per selected resident
    /// (LLAvatarList::handleHover, indra/newview/llavatarlist.cpp,
    /// originally LGPL 2.1).
    pub fn note_chosen(response: &egui::Response, person: Uuid, chosen: &[Uuid]) {
        if !response.dragged() {
            return;
        }

        let ctx = &response.ctx;
        let noted = DragChosen {
            person,
            chosen: chosen.to_vec(),
            frame: ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT),
        };
        ctx.data_mut(|d| d.insert_temp(chosen_key(), noted));
    }

    /// The residents a drop of this drag adds to a conversation, `peer`
    /// being the other resident of a private one. The drop spends the
    /// noted selection: a later drag starts without it.
    pub fn residents(self, ctx: &egui::Context, peer: Option<Uuid>) -> Vec<Uuid> {
        let noted: Option<DragChosen> = ctx.data_mut(|d| d.remove_temp(chosen_key()));

        brought(self.0, noted.as_ref(), ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT), peer)
    }
}

fn chosen_key() -> egui::Id {
    egui::Id::unique("person_drag_chosen")
}

/// The residents chosen with `person` when its row noted them for this
/// drag, else `person` alone: dragged while not chosen, from a list
/// without a selection, or a selection noted for an earlier drag.
///
/// `peer`, the resident a private conversation is with, is left out of
/// those who come along: one already there would refuse them all
/// (`World::invite_to_conversation`). Dragged themselves, they stay.
fn brought(person: Uuid, noted: Option<&DragChosen>, frame: u64, peer: Option<Uuid>) -> Vec<Uuid> {
    let mut residents = match noted {
        Some(n) if n.person == person && n.chosen.contains(&person) && frame.saturating_sub(n.frame) <= CHOSEN_FRAMES => n.chosen.clone(),
        _ => vec![person],
    };
    residents.retain(|id| *id == person || Some(*id) != peer);

    residents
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
        let noted = |person, chosen: &[Uuid], frame| DragChosen {
            person,
            chosen: chosen.to_vec(),
            frame,
        };

        // noted while dragged, released the frame after
        assert_eq!(brought(a, Some(&noted(a, &[a, b, c], 10)), 11, None), [a, b, c]);
        assert_eq!(brought(a, None, 10, None), [a]);

        // dragged while not among the chosen
        assert_eq!(brought(c, Some(&noted(c, &[a, b], 10)), 10, None), [c]);

        // another resident's drag
        assert_eq!(brought(b, Some(&noted(a, &[a, b], 10)), 10, None), [b]);
    }

    /// A selection its list stopped noting (the list closed during the
    /// drag, or an earlier drag of the same resident) brings no one else.
    #[test]
    fn a_selection_no_longer_noted_is_not_brought() {
        let [a, b] = [1, 2].map(Uuid::from_u128);
        let noted = DragChosen {
            person: a,
            chosen: vec![a, b],
            frame: 10,
        };

        assert_eq!(brought(a, Some(&noted), 10 + CHOSEN_FRAMES, None), [a, b]);
        assert_eq!(brought(a, Some(&noted), 12, None), [a]);
    }

    /// Dropped on a private conversation, the chosen residents leave out
    /// the one it is with: the others are still added. That resident
    /// dragged onto their own conversation is left for the refusal.
    #[test]
    fn the_resident_of_a_private_conversation_is_left_out() {
        let [a, b, c] = [1, 2, 3].map(Uuid::from_u128);
        let noted = |person| DragChosen {
            person,
            chosen: vec![a, b, c],
            frame: 10,
        };

        assert_eq!(brought(b, Some(&noted(b)), 11, Some(a)), [b, c]);
        assert_eq!(brought(a, Some(&noted(a)), 11, Some(a)), [a, b, c]);
        assert_eq!(brought(b, None, 11, Some(a)), [b]);
    }
}
