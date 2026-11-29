// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/chatbar_as_cmdline.cpp
//     Copyright (c) 2010, Modular Systems
//     3-clause BSD
//   newview/fsareasearch.cpp
//     Copyright (c) 2012 Techwolf Lupindo
//     originally LGPL 2.1 only
//   newview/llagent.cpp, newview/llagent.h, newview/llviewermenu.cpp,
//   newview/llvoavatar.cpp, newview/llvoavatar.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvactions.cpp, newview/rlvcommon.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1 only
//   newview/rlvhandler.cpp, newview/rlvhandler.h
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! RlvHandler::onSitOrStand and forced sit/ground-sit transitions
//! (rlvhandler.cpp and rlvactions.cpp, originally LGPL 2.1).
use super::{super::World, Rlva};
use aurora_net::{NetCommand, control};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Seat {
    Standing,
    Ground,
    Object(Uuid),
}

#[derive(Default)]
pub struct Sitting {
    previous: Option<Seat>,
    sit_actor: Uuid,
    stand_actor: Uuid,
    pending_ground: Option<Uuid>,
    /// The ground sit a stand just released (m_fPendingGroundSit): sent
    /// as RlvHandler::onSitOrStand sends it, without asking RLVa again.
    released_ground: Option<Uuid>,
    /// A sit asked by a path that records no @standtp origin: the `/siton`
    /// chat command (chatbar_as_cmdline.cpp) and the area search's Sit
    /// (FSPanelAreaSearchList::sitOnObject, fsareasearch.cpp) send
    /// AgentRequestSit without RlvHandler::setSitSource.
    pub(crate) no_sit_source: bool,
}

impl Sitting {
    /// Whether `actor`'s ground sit is the one a stand just released.
    pub(super) fn ground_released(&self, actor: Uuid) -> bool {
        self.released_ground == Some(actor)
    }
}

impl Rlva {
    /// Called only after the common action guard accepts the command. An
    /// unsuccessful request must not immediately report a sit or a stand.
    pub fn note_sit_command(&mut self, command: &NetCommand, actor: Uuid) {
        if !self.enabled() {
            return;
        }
        let (sit, stand) = match command {
            NetCommand::RequestSit { .. } => (true, false),
            NetCommand::OneShotControl(flags) => (flags & control::SIT_ON_GROUND != 0, flags & control::STAND_UP != 0),
            _ => return,
        };
        if stand {
            self.sitting.stand_actor = actor;
            self.sitting.sit_actor = Uuid::nil();
        } else if sit {
            self.sitting.released_ground = None;
            self.sitting.sit_actor = actor;
            self.sitting.stand_actor = Uuid::nil();
        }
    }
}

impl World {
    fn rlva_seat(&self) -> Option<Seat> {
        if self.agent.ground_sit {
            return Some(Seat::Ground);
        }
        if !self.agent.seated {
            return Some(Seat::Standing);
        }
        self.objects
            .index_of_uuid(&self.agent_id)
            .and_then(|i| self.objects.get(i))
            .and_then(|o| self.objects.parent_of(o))
            .and_then(|i| self.objects.get(i))
            .map(|o| Seat::Object(o.full_id))
    }

    /// getsitid reports the seat's root linkset, whereas notifications name
    /// the actual parent prim. Both remain independent of location privacy.
    /// Ground-sitting, the root is the avatar itself: @getsitid replies
    /// with our own id (gAgentAvatarp->getRoot() under isSitting(),
    /// RLV_BHVR_GETSITID in RlvHandler::processReplyCommand, rlvhandler.cpp).
    pub(crate) fn rlva_sit_id(&self) -> Uuid {
        if !self.agent.seated {
            return if self.agent.ground_sit { self.agent_id } else { Uuid::nil() };
        }
        let Some(mut index) = self
            .objects
            .index_of_uuid(&self.agent_id)
            .and_then(|i| self.objects.get(i))
            .and_then(|o| self.objects.parent_of(o))
        else {
            return Uuid::nil();
        };
        for _ in 0..64 {
            let Some(o) = self.objects.get(index) else { return Uuid::nil() };
            if o.parent_id == 0 {
                return o.full_id;
            }
            let Some(parent) = self.objects.parent_of(o) else {
                return Uuid::nil();
            };
            index = parent;
        }
        Uuid::nil()
    }

    pub(super) fn rlva_force_ground_sit(&mut self, actor: Uuid) -> Option<NetCommand> {
        if self.rlva.has_except("sit", actor) || (self.agent.is_sitting() && self.rlva.has_except("unsit", actor)) || self.agent.ground_sit
        {
            return None;
        }
        if self.agent.seated {
            self.rlva.sitting.pending_ground = Some(actor);
            Some(NetCommand::OneShotControl(control::STAND_UP))
        } else {
            self.rlva.sitting.pending_ground = None;
            Some(NetCommand::OneShotControl(control::SIT_ON_GROUND))
        }
    }

    /// Observe confirmed avatar state, not intent. Keep the previous seat
    /// through missing parent updates, and emit removals before additions.
    /// Leaving a seat, for the ground, another seat or nothing, is a stand
    /// (LLVOAvatar::getOffObject → sitDown(false) → RlvHandler::onSitOrStand,
    /// indra/newview/llvoavatar.cpp and rlvhandler.cpp): under @standtp it
    /// returns where the last recorded sit was asked, whenever that place
    /// was recorded; otherwise it releases a ground sit a force left
    /// pending, which waits for the next stand when @standtp took this one.
    pub fn rlva_sitting_tick(&mut self) -> Vec<(Uuid, NetCommand)> {
        if !self.rlva.enabled() {
            return Vec::new();
        }
        let Some(current) = self.rlva_seat() else { return Vec::new() };
        self.rlva.sitting.released_ground = None;
        let mut commands = Vec::new();
        if let Some(previous) = self.rlva.sitting.previous
            && previous != current
        {
            if previous != Seat::Standing {
                if self.rlva.has("standtp")
                    && let Some(origin) = self.rlva.stand_origin.take()
                {
                    self.rlva.stand_return = Some(origin);
                } else if let Some(actor) = self.rlva.sitting.pending_ground.take() {
                    self.rlva.sitting.released_ground = Some(actor);
                    commands.push((actor, NetCommand::OneShotControl(control::SIT_ON_GROUND)));
                }
                let actor = std::mem::take(&mut self.rlva.sitting.stand_actor);
                let legal = !self.rlva.has_except("unsit", actor);
                self.rlva_sit_notice("unsat", previous, legal);
            }
            if current != Seat::Standing {
                let actor = std::mem::take(&mut self.rlva.sitting.sit_actor);
                let legal = !self.rlva.has_except("sit", actor);
                self.rlva_sit_notice("sat", current, legal);
            }
        }
        self.rlva.sitting.previous = Some(current);
        commands
    }

    /// The @standtp return a stand left (RlvUtil::forceTp, rlvcommon.cpp,
    /// on the next idle): to where the sit was asked, facing where the
    /// camera looks (LLAgent::teleportViaLocationLookAt with no look-at,
    /// llagent.cpp). The send boundary lets it through whatever the
    /// teleport locks (RlvUtil::isForceTp).
    pub fn rlva_stand_return_command(&self, camera_at: glam::Vec3) -> Option<NetCommand> {
        self.rlva.stand_return.map(|(handle, position)| NetCommand::TeleportTo {
            handle,
            position,
            look_at: camera_at,
        })
    }

    fn rlva_sit_notice(&mut self, verb: &str, seat: Seat, legal: bool) {
        let legal = if legal { "legally" } else { "illegally" };
        let text = match seat {
            Seat::Standing => return,
            Seat::Ground => format!("{verb} ground {legal}"),
            Seat::Object(id) => format!("{verb} object {legal} {id}"),
        };
        self.rlva.notify(&text);
    }
}

#[cfg(test)]
mod tests {
    use super::super::Command;
    use super::*;
    const A: Uuid = Uuid::from_u128(1);
    const B: Uuid = Uuid::from_u128(2);
    const ROOT: Uuid = Uuid::from_u128(101);
    const CHILD: Uuid = Uuid::from_u128(102);

    fn world() -> World {
        let mut w = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            w.apply(event);
        }
        for (id, local, parent) in [(ROOT, 31001, 0), (CHILD, 31002, 31001)] {
            let mut o = crate::demo::outfit_attachment(&aurora_net::AttachRequest {
                item_id: id,
                owner_id: w.agent_id,
                point: 1,
                add: true,
                flags: 0,
                group_mask: 0,
                everyone_mask: 0,
                next_owner_mask: 0,
                name: String::new(),
                desc: String::new(),
            });
            o.local_id = local;
            o.parent_id = parent;
            o.state = 0;
            o.name_values.clear();
            w.objects.upsert(w.main_region.unwrap(), o);
        }
        w.rlva.configure(true);
        restrict(&mut w, A, "notify:123=n");
        notices(&mut w);
        w.rlva_sitting_tick();
        w
    }

    fn restrict(w: &mut World, actor: Uuid, text: &str) {
        w.rlva.process(actor, Command::parse(text).unwrap());
    }
    fn seated(w: &mut World, on: bool) {
        w.agent.seated = on;
        w.agent.ground_sit = false;
        let own = w.objects.index_of_uuid(&w.agent_id).unwrap();
        w.objects.get_mut(own).unwrap().parent_id = if on { 31002 } else { 0 };
    }
    fn notices(w: &mut World) -> Vec<String> {
        std::mem::take(&mut w.rlva.out)
            .into_iter()
            .filter_map(|c| match c {
                NetCommand::ChatReply { message, .. } => Some(message),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn rlva_ground_sit_waits_for_the_stand_and_preserves_actors_in_both_notifications() {
        let mut w = world();
        seated(&mut w, true);
        w.rlva_sitting_tick();
        notices(&mut w);
        restrict(&mut w, A, "sit=n");
        restrict(&mut w, A, "unsit=n");
        notices(&mut w);
        let stand = w.rlva_force_ground_sit(A).unwrap();
        assert!(matches!(stand, NetCommand::OneShotControl(control::STAND_UP)));
        assert!(w.rlva_allows_command(&stand, A));
        w.rlva.note_sit_command(&stand, A);
        assert!(w.rlva_sitting_tick().is_empty());
        assert!(notices(&mut w).is_empty(), "the request is not a confirmed stand");
        seated(&mut w, false);
        let ground = w.rlva_sitting_tick();
        assert!(matches!(&ground[..], [(actor, NetCommand::OneShotControl(control::SIT_ON_GROUND))] if *actor == A));
        assert_eq!(notices(&mut w), [format!("/unsat object legally {CHILD}")]);
        w.rlva.note_sit_command(&ground[0].1, A);
        w.agent.ground_sit = true;
        assert!(w.rlva_sitting_tick().is_empty());
        assert_eq!(notices(&mut w), ["/sat ground legally"]);
        w.agent.ground_sit = false;
        w.rlva_sitting_tick();
        assert_eq!(notices(&mut w), ["/unsat ground illegally"]);
    }

    /// #2738: a sit asked by hand while @standtp is held records where the
    /// avatar stood, like a forced one (handle_object_sit, llviewermenu.cpp;
    /// RlvForceHandler<RLV_BHVR_SIT>, rlvhandler.cpp), and standing up brings
    /// it back there. A lock that comes once seated has nothing to return
    /// to, and a ground sit records nothing, as in the Legacy Viewer.
    #[test]
    fn rlva_standtp_returns_from_a_sit_asked_by_hand_or_by_a_script() {
        use crate::world::rlva::Boundary;
        let now = std::time::Instant::now();
        let sit = |w: &mut World, actor: Uuid| {
            let mut sit = NetCommand::RequestSit {
                handle: w.main_region.unwrap(),
                target: ROOT,
                offset: glam::Vec3::ZERO,
            };
            assert_eq!(w.rlva_send_boundary(&mut sit, actor), Boundary::Send);
            w.rlva_note_sent(&mut sit, actor, now);
        };
        for actor in [Uuid::nil(), A] {
            let mut w = world();
            restrict(&mut w, A, "standtp=n");
            let origin = (w.main_region.unwrap(), w.agent.position);
            sit(&mut w, actor);
            assert_eq!(w.rlva.stand_origin, Some(origin), "{actor}");
            w.rlva_sitting_tick();
            assert!(w.rlva.stand_return.is_none(), "the sit is not answered yet");
            seated(&mut w, true);
            // the seat carries the avatar away
            w.agent.position += glam::Vec3::X * 20.0;
            w.rlva_sitting_tick();
            assert!(w.rlva.stand_return.is_none());
            seated(&mut w, false);
            w.rlva_sitting_tick();
            assert_eq!(w.rlva.stand_return, Some(origin), "{actor}: back where the sit was asked");
            assert!(w.rlva.stand_origin.is_none());
        }
        // seated first, locked after: no place was recorded
        let mut w = world();
        sit(&mut w, Uuid::nil());
        seated(&mut w, true);
        restrict(&mut w, A, "standtp=n");
        w.rlva_sitting_tick();
        seated(&mut w, false);
        w.rlva_sitting_tick();
        assert!(w.rlva.stand_origin.is_none() && w.rlva.stand_return.is_none());
        // a ground sit records nothing either
        let mut ground = NetCommand::OneShotControl(control::SIT_ON_GROUND);
        assert_eq!(w.rlva_send_boundary(&mut ground, Uuid::nil()), Boundary::Send);
        w.rlva_note_sent(&mut ground, Uuid::nil(), now);
        assert!(w.rlva.stand_origin.is_none());
    }

    /// RlvHandler::onSitOrStand (rlvhandler.cpp): the ground sit a force
    /// left pending goes at the stand without asking RLVa again, a lock set
    /// meanwhile by another object included; a @standtp return takes that
    /// stand and the ground sit waits for the next one.
    #[test]
    fn rlva_delayed_ground_sit_goes_at_the_stand_unless_standtp_took_it() {
        let mut w = world();
        seated(&mut w, true);
        w.rlva_sitting_tick();
        let stand = w.rlva_force_ground_sit(A).unwrap();
        w.rlva.note_sit_command(&stand, A);
        restrict(&mut w, B, "sit=n");
        seated(&mut w, false);
        let ground = w.rlva_sitting_tick();
        assert!(matches!(&ground[..], [(actor, NetCommand::OneShotControl(control::SIT_ON_GROUND))] if *actor == A));
        assert!(
            w.rlva_allows_command(&ground[0].1, A),
            "m_fPendingGroundSit is not asked again, @sit=n of another object or not"
        );
        assert!(!w.rlva_allows_command(&ground[0].1, Uuid::nil()), "only that one");
        w.rlva.note_sit_command(&ground[0].1, A);
        assert!(!w.rlva_allows_command(&ground[0].1, A), "once sent, the release is spent");
        restrict(&mut w, B, "clear");
        assert!(w.rlva_sitting_tick().is_empty());
        // a @standtp return takes the stand: the ground sit waits
        seated(&mut w, true);
        w.rlva_sitting_tick();
        w.rlva_force_ground_sit(A);
        restrict(&mut w, B, "standtp=n");
        w.rlva.stand_origin = Some((42, glam::Vec3::ZERO));
        seated(&mut w, false);
        assert!(w.rlva_sitting_tick().is_empty());
        assert_eq!(w.rlva.stand_return, Some((42, glam::Vec3::ZERO)));
        w.rlva.stand_return = None;
        seated(&mut w, true);
        w.rlva_sitting_tick();
        seated(&mut w, false);
        assert!(
            matches!(
                &w.rlva_sitting_tick()[..],
                [(_, NetCommand::OneShotControl(control::SIT_ON_GROUND))]
            ),
            "the next stand releases it"
        );
        // disabling RLVa drops it
        seated(&mut w, true);
        w.rlva_sitting_tick();
        w.rlva_force_ground_sit(A);
        w.rlva.configure(false);
        seated(&mut w, false);
        assert!(w.rlva_sitting_tick().is_empty());
        assert!(w.rlva.sitting.pending_ground.is_none());
    }

    #[test]
    fn rlva_sit_distance_uses_world_axis_offsets_on_rotated_linked_seats() {
        use glam::{Quat, Vec3};
        let mut w = world();
        let root = w.objects.index_of_uuid(&ROOT).unwrap();
        let child = w.objects.index_of_uuid(&CHILD).unwrap();
        let now = std::time::Instant::now();
        w.objects.get_mut(root).unwrap().position = Vec3::new(128.0, 128.0, 30.0);
        w.objects.get_mut(root).unwrap().rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        w.objects.get_mut(child).unwrap().position = Vec3::new(0.0, -3.0, 0.0);
        let (position, _, _) = crate::scene::Scene::object_transform_unshifted(&w, child, now).unwrap();
        w.agent.position = position + Vec3::X * 2.0;
        for restriction in ["sittp=n", "fartouch=n"] {
            restrict(&mut w, A, restriction);
            for (offset, allowed) in [(Vec3::X, true), (-Vec3::X, false), (Vec3::X * 0.5, false), (Vec3::ZERO, false)] {
                let request = NetCommand::RequestSit {
                    handle: w.main_region.unwrap(),
                    target: CHILD,
                    offset,
                };
                assert_eq!(w.rlva_allows_command(&request, Uuid::nil()), allowed, "{restriction}: {offset:?}");
                assert!(w.rlva_allows_command(&request, A), "forced sit retains its distance exception");
            }
            restrict(&mut w, A, "clear");
        }
    }

    #[test]
    fn rlva_sit_queries_use_root_ids_and_forced_object_sits_obey_their_own_locks() {
        let mut w = world();
        let request = NetCommand::RequestSit {
            handle: w.main_region.unwrap(),
            target: CHILD,
            offset: glam::Vec3::ZERO,
        };
        assert!(w.rlva_allows_command(&request, A), "force bypasses distance only");
        restrict(&mut w, A, "sit=n");
        assert!(!w.rlva_allows_command(&request, A));
        assert!(!w.rlva_allows_command(&NetCommand::OneShotControl(control::SIT_ON_GROUND), Uuid::nil()));
        assert!(
            w.rlva_allows_command(&NetCommand::OneShotControl(control::SIT_ON_GROUND), A),
            "ground-sit force has the reference's actor exception"
        );
        notices(&mut w);
        seated(&mut w, true);
        w.rlva_sitting_tick();
        assert_eq!(w.rlva_sit_id(), ROOT);
        assert_eq!(notices(&mut w), [format!("/sat object illegally {CHILD}")]);
        restrict(&mut w, A, "clear");
        restrict(&mut w, A, "unsit=n");
        assert!(
            !w.rlva_allows_command(&request, A),
            "forced object sit cannot switch seats under its own unsit lock"
        );
        notices(&mut w);
        restrict(&mut w, A, &format!("sit:{}=force", Uuid::nil()));
        assert!(matches!(&w.rlva_pending()[..], [(actor, NetCommand::OneShotControl(control::STAND_UP))] if *actor == A));
        seated(&mut w, false);
        assert!(w.rlva_sit_id().is_nil());
        restrict(&mut w, A, "unsit=force");
        assert!(w.rlva_pending().is_empty(), "standing already is a no-op");
        restrict(&mut w, A, "sitground=n");
        assert!(!w.rlva.has("sitground"), "sitground is force-only in the reference dictionary");
    }
}
