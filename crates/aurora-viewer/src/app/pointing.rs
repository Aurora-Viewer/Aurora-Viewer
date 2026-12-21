// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagentcamera.cpp, newview/llagentcamera.h,
//   newview/llgiveinventory.cpp, newview/llgiveinventory.h,
//   newview/llselectmgr.cpp, newview/llselectmgr.h,
//   newview/lltooldraganddrop.cpp, newview/lltooldraganddrop.h,
//   newview/llvoavatarself.cpp, newview/llvoavatarself.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Armin Weatherwax (Kokua viewer, private point-at),
//     Tankmaster Finesmith (its Firestorm import) and Ansariel Hiller
//     (FS:Ansariel, private point-at)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

use super::App;
use crate::world::{lookat, pointat};
use aurora_net::NetCommand;
use glam::DVec3;
use std::time::Instant;
use uuid::Uuid;

impl App {
    /// LLSelectMgr::updatePointAt / LLAgentCamera::setPointAt. The remote
    /// viewer starts its editing motion from the point-at effect itself.
    pub(super) fn update_pointing(&mut self) {
        if self.demo
            && let Ok(mode) = std::env::var("AURORA_DEMO_POINTING")
        {
            if self.frame_count == 600 {
                self.settings.ao.accounts.entry(self.world.agent_id).or_default().enabled = false;
                self.settings.bridge.entry(self.world.agent_id).or_default().enabled = false;
                self.release_native_movelock();
            }
            crate::demo::pointing::tick(
                &mut self.world,
                &mut self.scene,
                &mut self.build,
                &mut self.settings.build,
                self.frame_count,
                &mode,
            );
            if self.frame_count == 600 {
                self.settings.lookat.private_point_at = false;
                self.camera.demo_orbit(2.6, 0.2, Some(5.0), &self.settings.camera);
                if mode.starts_with("remote")
                    && let Some(idx) = self.world.objects.index_of_uuid(&crate::demo::DEMO_LOUP)
                    && let Some((at, _, _)) = crate::scene::Scene::object_transform(&self.world, idx, Instant::now(), 0)
                {
                    self.camera.set_view(
                        at + glam::Vec3::new(-4.0, -3.0, 1.5),
                        at,
                        &mut self.world.agent,
                        &self.settings.camera,
                    );
                }
                self.panels.people = false;
                self.panels.chat = false;
                self.panels.inventory = false;
                self.panels.ao = false;
            }
            if self.frame_count == 840 && mode == "private" {
                self.settings.lookat.private_point_at = true;
            }
        }
        if self.demo
            && let Ok(mode) = std::env::var("AURORA_DEMO_BEAMS")
        {
            crate::demo::beams::tick(&mut self.world, &mut self.build, &mut self.settings.build, self.frame_count, &mode);
            if self.frame_count == 600 {
                if let Some(style) = crate::demo::beams::style(&mode) {
                    self.settings.beams.style = style;
                }
                self.panels.people = false;
                self.panels.chat = false;
                self.panels.inventory = false;
                self.panels.appearance = false;
                if let Some((avatar, cube)) = crate::demo::beams::view(&self.world, &mode) {
                    // from the side, both in view; in `self`, right of the
                    // Build window
                    let mid = (avatar + cube) * 0.5;
                    let side = (cube - avatar).cross(glam::Vec3::Z).normalize_or_zero();
                    let eye = mid - side * 4.0 + glam::Vec3::Z;
                    let right = (mid - eye).cross(glam::Vec3::Z).normalize_or_zero();
                    let look = if mode == "self" { mid - right * 1.2 } else { mid };
                    self.camera.set_view(eye, look, &mut self.world.agent, &self.settings.camera);
                }
            }
        }
        let now = Instant::now();
        let selected = self.build.pointing_target(&self.world, now);
        let previous = self.world.point_at.own.target;
        if let Some(t) = selected {
            self.set_look_at(lookat::SELECT, t.object, t.offset);
        } else if previous.kind != 0 || self.world.look_at.own.target.kind == lookat::SELECT {
            self.set_look_at(lookat::CLEAR, None, DVec3::ZERO);
        }
        let vr_point = if selected.is_none()
            && self.vr_avatar_tracking_active()
            && !self.settings.lookat.private_point_at
            && let Some(pose) = self.vr_head_pose.filter(|p| p.matches(self.world.main_region, self.vr_revision))
            && let Some(origin) = self.world.main_origin()
        {
            vr_point_at_target(&pose, self.vr_ui_menu_hit, origin)
        } else {
            None
        };
        let target = selected.or(vr_point).filter(|_| !self.settings.lookat.private_point_at);
        let points = &mut self.world.point_at;
        // A released grab must yield to a selection's lower priority.
        if previous.kind == pointat::GRAB && target.is_none_or(|t| t.kind != pointat::GRAB) {
            points.set(None, now);
        }
        points.set(target, now);
        // Never emit edit tractor-beam particles for VR hand gestures.
        let beam_target = selected.filter(|_| !self.settings.lookat.private_point_at && !self.settings.lookat.private_edit_beam);
        self.update_own_beam(beam_target, now);
        let own = &mut self.world.point_at.own;
        if own.needs_send {
            let cmd = NetCommand::PointAt {
                effect: own.effect,
                target: own.target.object.unwrap_or_default(),
                offset: own.target.offset.to_array(),
                kind: own.target.kind,
                duration: own.duration,
            };
            own.sent(now);
            self.send(cmd);
        }
    }

    /// The one-second beam at what we give to or drop into (LLGiveInventory::
    /// doGiveInventoryItem, LLToolDragAndDrop::dropObject / dropInventory /
    /// dropScript): to the `target` object, or to the global `position` when
    /// it is nil. A give to an avatar not in view has no beam (its object is
    /// not found).
    pub(super) fn fire_beam(&mut self, target: Uuid, position: DVec3) {
        if !target.is_nil() && self.world.objects.index_of_uuid(&target).is_none() {
            return;
        }
        let me = self.world.agent_id;
        let send = self
            .world
            .beams
            .give(me, target, position, self.settings.beams.color, Instant::now());
        self.send(NetCommand::Beam {
            effect: send.effect,
            target: send.target,
            position: send.position.to_array(),
            color: send.color,
            duration: send.duration,
        });
    }

    /// LLVOAvatarSelf::idleUpdateTractorBeam: while editing or grabbing, the
    /// beam follows the point-at and is sent every 0.25 s, unless
    /// PrivatePointAtTarget or Aurora's Hide Editing Beam suppresses it.
    /// Hide Editing Beam also removes an existing local beam immediately.
    fn update_own_beam(&mut self, target: Option<lookat::Target>, now: Instant) {
        if self.settings.lookat.private_edit_beam {
            self.world.beams.hide_own(self.world.agent_id);
        } else {
            let me = self.world.agent_id;
            let aim = target
                .and_then(|t| self.scene.look_target_pos(&self.world, me, &t, now))
                .zip(self.world.main_origin())
                .map(|(p, (mx, my))| DVec3::new(f64::from(p.x) + mx as f64, f64::from(p.y) + my as f64, f64::from(p.z)));
            let color = self.settings.beams.color;
            if let Some(send) = self.world.beams.update_own(me, aim, color, now) {
                self.send(NetCommand::Beam {
                    effect: send.effect,
                    target: send.target,
                    position: send.position.to_array(),
                    color: send.color,
                    duration: send.duration,
                });
            }
        }
        let objects = &self.world.objects;
        self.world.beams.forget(now, |id| objects.index_of_uuid(id).is_some());
    }
}

/// Converts tracked VR controller gestures into a Second Life `PointAt` target
/// so nearby viewers animate the avatar's arm via `LLEditingMotion` without
/// overriding head `LookAt` gaze or emitting edit beams.
fn vr_point_at_target(
    pose: &aurora_render::HeadPose,
    pointing_at_vr_ui: bool,
    main_origin: (u32, u32),
) -> Option<lookat::Target> {
    let (mx, my) = (main_origin.0 as f64, main_origin.1 as f64);
    let to_global = |p: glam::Vec3| DVec3::new(mx + p.x as f64, my + p.y as f64, p.z as f64);

    if let Some(left) = pose.hands[0]
        && left.position.is_finite()
        && (left.position.z > pose.position.z - 0.52 || (left.trigger > 0.45 && !pointing_at_vr_ui))
    {
        return Some(lookat::Target {
            kind: pointat::SELECT,
            object: None,
            offset: to_global(left.position),
        });
    }

    if let Some(right) = pose.hands[1]
        && right.aim_origin.is_finite()
        && right.aim_dir.is_finite()
        && right.trigger > 0.45
        && !pointing_at_vr_ui
    {
        let dir = right.aim_dir.normalize_or(glam::Vec3::X);
        let pt = right.aim_origin + dir * 2.5;
        return Some(lookat::Target {
            kind: pointat::SELECT,
            object: None,
            offset: to_global(pt),
        });
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_render::{HeadPose, TrackedHand};
    use glam::{Quat, Vec3};

    fn test_pose(hands: [Option<TrackedHand>; 2]) -> HeadPose {
        HeadPose {
            rotation: Quat::IDENTITY,
            world_rotation: Quat::IDENTITY,
            position: Vec3::new(10.0, 20.0, 1.7),
            rig_position: Vec3::new(10.0, 20.0, 1.7),
            hands,
            generation: 1,
            origin: Some(1),
            revision: 0,
            sampled: Instant::now(),
            mode: aurora_render::stereo_view::RigMode::FirstPerson,
        }
    }

    fn hand(pos: Vec3, trigger: f32) -> TrackedHand {
        TrackedHand {
            position: pos,
            rotation: Quat::IDENTITY,
            aim_origin: pos,
            aim_dir: Vec3::X,
            trigger,
            squeeze: 0.0,
            fingers: [0.0; 5],
        }
    }

    #[test]
    fn vr_point_at_maps_raised_left_and_right_trigger_and_skips_ui() {
        let origin = (1000, 2000);
        // Both hands lowered, no trigger -> None.
        let lowered = test_pose([
            Some(hand(Vec3::new(10.0, 20.2, 0.9), 0.0)),
            Some(hand(Vec3::new(10.0, 19.8, 0.9), 0.0)),
        ]);
        assert!(vr_point_at_target(&lowered, false, origin).is_none());

        // Left hand raised above threshold -> targets left hand in global coords.
        let left_raised = test_pose([
            Some(hand(Vec3::new(10.3, 20.2, 1.4), 0.0)),
            Some(hand(Vec3::new(10.0, 19.8, 0.9), 0.0)),
        ]);
        let t = vr_point_at_target(&left_raised, false, origin).expect("left point target");
        assert_eq!(t.kind, pointat::SELECT);
        assert!(t.object.is_none());
        assert!((t.offset.x - 1010.3).abs() < 1e-4);
        assert!((t.offset.y - 2020.2).abs() < 1e-4);
        assert!((t.offset.z - 1.4).abs() < 1e-4);

        // Right trigger held outside VR UI -> ray target 2.5 m ahead.
        let right_trig = test_pose([
            Some(hand(Vec3::new(10.0, 20.2, 0.9), 0.0)),
            Some(hand(Vec3::new(10.2, 19.8, 1.2), 0.9)),
        ]);
        let rt = vr_point_at_target(&right_trig, false, origin).expect("right point target");
        assert_eq!(rt.kind, pointat::SELECT);
        assert!((rt.offset.x - 1012.7).abs() < 1e-4);
        assert!((rt.offset.y - 2019.8).abs() < 1e-4);
        assert!((rt.offset.z - 1.2).abs() < 1e-4);

        // Right trigger while pointing at VR menu -> suppressed.
        assert!(vr_point_at_target(&right_trig, true, origin).is_none());
    }
}
