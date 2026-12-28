//! Follow window and bounded recovery through the ordinary teleport path.
use super::*;
use crate::autopilot;

pub(super) struct Recovery {
    leader: uuid::Uuid,
    started: Instant,
    pub arrived: bool,
    accepted_lure: bool,
}

/// Where a recovery teleport beside the leader would go.
struct RecoveryTeleport {
    /// The region it lands in: a large region's own handle, not its interior
    /// 256 m slot, so the region's flags and estate rights are the ones read.
    region: aurora_net::RegionHandle,
    /// The handle sent in the request: the 256 m slot, or our region.
    request: aurora_net::RegionHandle,
    position: Vec3,
    /// The destination is in our own region (no progress screen).
    here: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum RecoveryStep {
    Cancel,
    Wait,
    Resume,
}

/// What a recovery at its arrival point (`RecoveryStep::Resume`) does next.
#[derive(Debug, PartialEq, Eq)]
enum FollowResume {
    /// The leader is targetable again: resume the follow from here.
    Follow,
    /// An accepted lure with the option on whose leader is still unresolved
    /// after arrival: move to the two-minute missing-target wait instead of
    /// letting the 30-second recovery deadline drop the follow intent.
    MissingTargetWait,
    /// Nothing to do: "Teleport if stuck" keeps its bounded recovery, which
    /// the step above ends at the 30-second deadline.
    None,
}

fn follow_resume(accepted_lure: bool, targetable: bool, auto_accept_enabled: bool) -> FollowResume {
    if targetable {
        FollowResume::Follow
    } else if accepted_lure && auto_accept_enabled {
        FollowResume::MissingTargetWait
    } else {
        FollowResume::None
    }
}

pub(super) fn follow_wait_timed_out(now: Instant, since: Option<Instant>) -> bool {
    since.is_some_and(|s| now.saturating_duration_since(s) >= Duration::from_secs(120))
}

impl Recovery {
    fn step(
        &self,
        now: Instant,
        teleporting: bool,
        failed: bool,
        cancelled: bool,
        auto_accept_enabled: bool,
    ) -> RecoveryStep {
        // An accepted-lure teleport can stay in progress longer than the
        // 30-second window: while it runs (or its late arrival completes),
        // the deadline pauses so the follow is not dropped mid-teleport —
        // but only while the auto-accept option stays on, the one case that
        // wants the wait (a disabled option invalidates it, and a late
        // arrival then resumes the bounded deadline instead of keeping the
        // recovery alive forever). Failures and manual cancellation still
        // cancel, "Teleport if stuck" keeps the bounded deadline, and a lure
        // teleport that ends without a successful arrival is still bounded
        // by it.
        let arrived = self.arrived && !teleporting;
        let timed_out = now.saturating_duration_since(self.started) >= Duration::from_secs(30)
            && (!self.accepted_lure || !auto_accept_enabled);
        if cancelled || failed || timed_out {
            RecoveryStep::Cancel
        } else if arrived {
            RecoveryStep::Resume
        } else {
            RecoveryStep::Wait
        }
    }
}

impl App {
    pub(super) fn follow_window(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        let Some(id) = self.world.following_avatar else {
            self.world.teleport_invites.clear_pending_follow_lure();
            return;
        };
        let name = self
            .world
            .person_name(&id)
            .unwrap_or_else(|| aurora_i18n::tr!("common-follow").into());
        // The same landing as the recovery below: direct teleport must be
        // allowed there for the switch to mean anything.
        let teleport_allowed = autopilot::avatar_target(&self.world, id, self.pelvis_to_foot() * 2.0)
            .and_then(|target| self.follow_recovery_teleport(&target))
            .is_none_or(|tp| self.world.allows_direct_teleport(tp.region, self.second_life()));
        let actions = self.follow_ui.show(
            ctx,
            p,
            &name,
            self.follow_recovery.is_some(),
            teleport_allowed,
            &mut self.settings.follow,
        );
        if actions.stop {
            self.stop_autopilot(true);
        } else if actions.changed
            && let Some(ap) = &mut self.autopilot
        {
            ap.set_follow_distance(self.settings.follow.distance, self.world.agent.position);
        }
        if actions.save {
            self.settings.save();
        }
    }

    pub(super) fn recover_blocked_follow(&mut self) -> bool {
        let Some(ap) = &self.autopilot else { return false };
        if !self.settings.follow.teleport_if_stuck || !ap.can_recover() {
            return false;
        }
        let Some(leader) = ap.leader else { return false };
        let Some(target) = autopilot::avatar_target(&self.world, leader, self.pelvis_to_foot() * 2.0) else {
            return false;
        };
        let Some(tp) = self.follow_recovery_teleport(&target) else {
            return false;
        };
        if !self.world.allows_direct_teleport(tp.region, self.second_life()) {
            log::info!("follow recovery: direct teleport is off at the destination and we cannot manage its estate");
            self.world.system_notice(
                aurora_i18n::tr!("follow-teleport-if-stuck-stopped"),
                crate::world::notice_topics::Topic::Warning,
            );
            return false;
        }
        if !self.request_user_teleport(
            NetCommand::TeleportTo {
                handle: tp.request,
                position: tp.position,
                look_at: self.camera.forward(),
            },
            self.world.person_name(&leader).unwrap_or_default(),
            !tp.here,
        ) {
            return false;
        }
        // begin_teleport stops the old pilot. Local demo arrivals can already
        // be complete when the synchronous request returns.
        self.follow_recovery = Some(Recovery {
            leader,
            started: Instant::now(),
            arrived: !self.world.teleporting,
            accepted_lure: false,
        });
        self.world.following_avatar = Some(leader);
        self.follow_ui.open = true;
        true
    }

    /// The recovery teleport beside `target`, from our position and the
    /// follow settings: the same landing for the switch and for the request.
    fn follow_recovery_teleport(&self, target: &autopilot::AvatarTarget) -> Option<RecoveryTeleport> {
        let (origin, main) = (self.world.main_origin()?, self.world.main_region?);
        let destination = autopilot::follow_recovery_position(self.world.agent.position, target, self.settings.follow)?;
        let size = self
            .world
            .main()
            .map_or((256.0, 256.0), |r| (r.heightmap.size_x as f32, r.heightmap.size_y as f32));
        let (slot, position) = autopilot::teleport_destination(origin, size, destination, 0.0);
        let here = slot == origin;
        let request = if here { main } else { aurora_net::origin_to_handle(slot.0, slot.1) };
        Some(RecoveryTeleport {
            region: self.world.containing_region(request, position),
            request,
            position,
            here,
        })
    }

    /// Keep cancellation live while teleporting/loading the precise target.
    /// No repeated requests on failures, missing targets or blocked arrivals.
    pub(super) fn resume_follow_recovery(&mut self, cancelled: bool) -> bool {
        let Some(recovery) = &self.follow_recovery else { return false };
        match recovery.step(
            Instant::now(),
            self.world.teleporting,
            self.world.tp_failed,
            cancelled,
            self.settings.follow.auto_accept_teleport_from_followed,
        ) {
            RecoveryStep::Cancel => self.stop_autopilot(true),
            RecoveryStep::Wait => {}
            RecoveryStep::Resume => {
                let leader = recovery.leader;
                let accepted_lure = recovery.accepted_lure;
                let targetable = autopilot::avatar_target(&self.world, leader, self.pelvis_to_foot() * 2.0).is_some();
                match follow_resume(accepted_lure, targetable, self.settings.follow.auto_accept_teleport_from_followed) {
                    FollowResume::Follow => {
                        self.travel_to_avatar(leader, true);
                        if let Some(ap) = &mut self.autopilot {
                            ap.recovered(if ap.flying {
                                self.world.agent.server_pos
                            } else {
                                self.world.agent.position
                            });
                        }
                    }
                    FollowResume::MissingTargetWait => {
                        // Arrived, but leader not targetable yet: wait for
                        // reappearance (the lure path, option on).
                        self.follow_recovery = None;
                        self.keep_follow_intent_for_missing_target(leader);
                    }
                    FollowResume::None => {
                        // Bounded: with the option off (or for "Teleport if
                        // stuck") the step above ends this recovery at its
                        // 30-second deadline instead of waiting forever.
                    }
                }
            }
        }
        true
    }

    pub(super) fn process_follow_lure_auto_accept(&mut self) {
        let Some(leader) = self.world.following_avatar else {
            self.world.teleport_invites.clear_pending_follow_lure();
            return;
        };
        let busy = self.world.teleporting;
        let Some(invite) = self.world.teleport_invites.pending_follow_lure_invite(
            self.world.teleport_invites.follow_session,
            Some(leader),
            self.settings.follow.auto_accept_teleport_from_followed,
            busy,
        ) else {
            if let Some(pending) = self.world.teleport_invites.pending_follow_lure {
                let valid_session = pending.follow_session == self.world.teleport_invites.follow_session;
                let valid_leader = Some(pending.from) == Some(leader);
                let enabled = self.settings.follow.auto_accept_teleport_from_followed;
                if !valid_session || !valid_leader || !enabled {
                    self.world.teleport_invites.clear_pending_follow_lure();
                }
            }
            return;
        };
        let Some(cmd) = self.world.teleport_invites.follow_lure_accept_command(invite) else {
            self.world.teleport_invites.clear_pending_follow_lure();
            return;
        };
        let name = self.world.person_name(&leader).unwrap_or_default();
        if self.request_follow_lure_teleport(cmd, name, leader) {
            let _ = self.world.answer_teleport_invite(invite, true);
            self.world.teleport_invites.clear_pending_follow_lure();
        } else {
            self.world.teleport_invites.clear_pending_follow_lure();
        }
    }

    fn request_follow_lure_teleport(&mut self, command: NetCommand, dest: String, leader: uuid::Uuid) -> bool {
        if !self.user_teleport_allowed(&command) {
            return false;
        }
        let follow_session = self.world.teleport_invites.follow_session;
        self.begin_teleport_for_follow(dest, true, leader, follow_session);
        self.send(command);
        true
    }

    fn begin_teleport_for_follow(&mut self, dest: String, show_progress: bool, leader: uuid::Uuid, follow_session: u64) {
        self.portal_journey = None;
        self.drop_clicks();
        self.stop_autopilot(true);
        if self.hud_drag.is_some() {
            self.on_left_release();
        }
        self.release_object_hold();
        self.tp_dest = Some(dest);
        self.media.on_teleport();
        self.world.begin_teleport(show_progress);
        self.send_animation_stops();
        // Keep follow intent/recovery for the accepted lure from the followed
        // avatar: on arrival with the leader still unresolved, the recovery
        // moves to the missing-target wait (`follow_resume`), not the 30-second
        // deadline. "Teleport if stuck" keeps `accepted_lure: false`.
        self.world.teleport_invites.follow_session = follow_session;
        self.follow_recovery = Some(Recovery {
            leader,
            started: Instant::now(),
            arrived: !self.world.teleporting,
            accepted_lure: true,
        });
        self.world.following_avatar = Some(leader);
        self.follow_ui.open = true;
        self.follow_ui.target_missing = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follow_wait_times_out_after_two_minutes() {
        let now = Instant::now();
        assert!(!follow_wait_timed_out(now, None));
        assert!(!follow_wait_timed_out(now + Duration::from_secs(119), Some(now)));
        assert!(follow_wait_timed_out(now + Duration::from_secs(120), Some(now)));
    }

    /// Delayed leader resolution after an accepted-lure arrival: while the
    /// leader stays unresolved the recovery moves to the two-minute wait
    /// instead of the 30-second deadline dropping the follow, and the moment
    /// the leader becomes targetable the follow resumes.
    #[test]
    fn an_accepted_lure_waits_for_a_delayed_leader_after_arrival() {
        // Arrived, leader still unresolved, option on: wait for it.
        assert_eq!(follow_resume(true, false, true), FollowResume::MissingTargetWait);
        // Leader resolves later (after the 30-second deadline would have hit):
        // the wait resumes the follow.
        assert_eq!(follow_resume(true, true, true), FollowResume::Follow);
        // Option off: no wait, the bounded recovery ends at its deadline.
        assert_eq!(follow_resume(true, false, false), FollowResume::None);
        // "Teleport if stuck" (not a lure) never moves to the wait.
        assert_eq!(follow_resume(false, false, true), FollowResume::None);
    }

    /// An accepted lure still in progress past the 30-second deadline keeps
    /// its recovery (a slow teleport), and its later arrival is processed;
    /// failure, manual cancellation still cancel, and "Teleport if stuck"
    /// keeps the bounded deadline.
    #[test]
    fn an_accepted_lure_survives_a_slow_teleport_and_resumes_on_arrival() {
        let now = Instant::now();
        let mut recovery = Recovery {
            leader: uuid::Uuid::from_u128(8),
            started: now,
            arrived: false,
            accepted_lure: true,
        };
        let late = now + Duration::from_secs(31);
        // Still in progress at 31 seconds: the wait stays alive.
        assert_eq!(recovery.step(late, true, false, false, true), RecoveryStep::Wait);
        // A failure or a manual cancellation during the wait still cancels.
        assert_eq!(recovery.step(late, false, true, false, true), RecoveryStep::Cancel);
        assert_eq!(recovery.step(late, true, false, true, true), RecoveryStep::Cancel);
        // Disabling the option mid-wait ends it: the deadline no longer pauses.
        assert_eq!(recovery.step(late, true, false, false, false), RecoveryStep::Cancel);
        // The slow arrival after the deadline (AgentMovementComplete marks
        // it arrived): processed, not expired, while the option stays on.
        recovery.arrived = true;
        assert_eq!(recovery.step(late, false, false, false, true), RecoveryStep::Resume);
        // Option off at arrival: the deadline is restored, so the recovery
        // ends at its 30-second bound instead of hanging on "recovering".
        assert_eq!(recovery.step(late, false, false, false, false), RecoveryStep::Cancel);
        // "Teleport if stuck" keeps the bounded deadline while in progress.
        let stuck = Recovery {
            accepted_lure: false,
            ..recovery
        };
        assert_eq!(stuck.step(late, true, false, false, true), RecoveryStep::Cancel);
    }

    #[test]
    fn follow_recovery_waits_for_arrival_and_cancels_on_failure_timeout_or_user_input() {
        let now = Instant::now();
        let mut recovery = Recovery {
            leader: uuid::Uuid::from_u128(7),
            started: now,
            arrived: false,
            accepted_lure: false,
        };
        assert_eq!(recovery.step(now, true, false, false, true), RecoveryStep::Wait);
        assert_eq!(recovery.step(now, false, false, false, true), RecoveryStep::Wait);
        recovery.arrived = true;
        assert_eq!(recovery.step(now, true, false, false, true), RecoveryStep::Wait);
        assert_eq!(recovery.step(now, false, false, false, true), RecoveryStep::Resume);
        assert_eq!(recovery.step(now, false, true, false, true), RecoveryStep::Cancel);
        assert_eq!(recovery.step(now, true, false, true, true), RecoveryStep::Cancel);
        assert_eq!(
            recovery.step(now + Duration::from_secs(30), false, false, false, true),
            RecoveryStep::Cancel
        );
    }
}
