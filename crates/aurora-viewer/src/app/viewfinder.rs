// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lljoystickbutton.cpp, newview/lljoystickbutton.h,
//   newview/lltoolpie.cpp, newview/lltoolpie.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The photo viewfinder in the app (`ui::viewfinder`, the logic in
//! `snapshot::viewfinder`): the depth under the AF point asked of the
//! renderer and the hunt it starts, the avatar's face the focus takes, the
//! beep, the two-stage shutter, the keys and the wheel while it shows, and
//! the frame it draws over the world.

use super::App;
use crate::dof::{self, PhotoFocus};
use crate::keybinds::{Action as Bind, Input, Mods};
use crate::settings::PhotoWindowStyle;
use crate::snapshot::viewfinder::{self as vf, AfArea, Event, Phase, Subject};
use crate::ui::snapshot::Action;
use crate::ui::viewfinder::{CamMode, Dial, Frame, Keys, Out, Preset};
use aurora_render::Renderer;
use egui::{Pos2, Rect, Vec2};
use std::time::Instant;
use winit::keyboard::KeyCode;

impl super::snapshot::Snapshots {
    /// Only the ordinary viewfinder owns the saved composition, never a
    /// separate outfit portrait or a temporary camera owner.
    fn vf_remember_framing(&mut self, blocked: bool, origin: Option<(u32, u32)>, camera: &crate::camera::Camera, avatar: glam::Vec3) {
        if blocked {
            return;
        }
        let Some(origin) = origin else {
            return;
        };
        // where the camera goes, not a view on the way: the photo mode may
        // close while it still glides to the shot taken back
        let (eye, at) = camera.framing();
        self.view_kept = (!camera.mouselook()).then(|| vf::KeptView {
            eye: crate::camera::presets::to_global(origin, eye),
            at: crate::camera::presets::to_global(origin, at),
            avatar: crate::camera::presets::to_global(origin, avatar),
            fov: camera.fov_y,
            free: camera.free().is_some(),
            seat: camera.seat(),
        });
        self.roll_kept = camera.roll;
    }

    /// Record a tilt input immediately: the viewfinder may close before the
    /// next frame. Tilt from a different camera owner is not kept.
    fn vf_set_roll(&mut self, blocked: bool, camera: &mut crate::camera::Camera, degrees: f32) {
        camera.roll = degrees.clamp(-vf::ROLL_MAX, vf::ROLL_MAX).to_radians();
        if !blocked {
            self.roll_kept = camera.roll;
        }
    }

    /// Opening an outfit's square viewfinder must not restore an ordinary shot.
    fn vf_saved_framing(&self, outfit: bool) -> Option<vf::KeptView> {
        if outfit { None } else { self.view_kept }
    }
}

/// Closing levels either viewfinder without changing the saved composition.
/// Return the ordinary preference and rebase any retained flycam lens.
fn vf_close_framing(camera: &mut crate::camera::Camera, settings: &mut crate::settings::Settings, rlva: &crate::world::rlva::Rlva) -> bool {
    camera.roll = 0.0;
    let Some(fov) = settings.photo_fov_before.take() else {
        return false;
    };
    let photo_fov = settings.camera.fov;
    let changed = (photo_fov - fov).abs() > 1e-6;
    let returned = if changed { fov } else { photo_fov };
    // A force may have arrived since the last camera update.
    camera.discard_flycam_lens_for_rlva_force(rlva);
    camera.close_photo_framing_lens(photo_fov, returned);
    settings.camera.fov = returned;
    changed
}

/// The logout ends the photo panel as well as its temporary lens. A later
/// login-screen frame must not start another viewfinder session.
fn vf_finish_session(
    camera: &mut crate::camera::Camera,
    settings: &mut crate::settings::Settings,
    panel: &mut bool,
    rlva: &crate::world::rlva::Rlva,
) {
    *panel = false;
    if settings.photo_fov_before.is_some() {
        vf_close_framing(camera, settings, rlva);
    }
}

impl App {
    /// End the temporary lens before replacing the camera at logout.
    pub(super) fn vf_end_session(&mut self) {
        if self.viewfinder_on() || self.settings.photo_fov_before.is_some() {
            // Dispose of the temporary cameras before the account's camera
            // is replaced; a later portrait or Studio frame must not restore it.
            self.close_outfit_portrait();
            self.studio_photo_session = None;
            vf_finish_session(&mut self.camera, &mut self.settings, &mut self.panels.snapshot, &self.world.rlva);
        }
    }

    /// The photo mode shows the viewfinder (Preferences › Aurora › Photo
    /// mode › Viewfinder).
    pub(super) fn viewfinder_on(&self) -> bool {
        self.panels.snapshot && self.photo_style() == PhotoWindowStyle::Aurora
    }

    /// HUDs show (and take clicks): every one of them while they are wanted
    /// (`huds_wanted`), else those RLVa locks, alone (`World::kept_huds`);
    /// in the viewfinder the photo's own choice, so that the screen shows
    /// what the photo will hold; none while the Director's track plays
    /// with "Hide HUDs" (a HUD locked by RLVa still shows).
    pub(super) fn huds_shown(&self) -> bool {
        (self.huds_wanted() || self.world.rlva_has_locked_hud())
            && (!self.viewfinder_on() || self.settings.snapshot.huds)
            && !self.director_hides_huds()
    }

    /// The user's choice: Show HUDs and, in immersive mode, its button
    /// (#1190).
    pub(super) fn huds_wanted(&self) -> bool {
        self.settings.show_huds && (!self.interface.immersive || self.settings.immersive_huds)
    }

    fn vf_now(&self) -> f64 {
        self.egui_ctx.input(|i| i.time)
    }

    /// The AF point in window pixels: the crosshair in mouselook, else the
    /// point chosen (the screen's centre at first).
    fn vf_point_px(&self, renderer: &Renderer) -> (f32, f32) {
        let (w, h) = renderer.size();
        let at = match self.snapshots.vf.point {
            Some(p) if !self.camera.mouselook() => p,
            _ => Pos2::new(0.5, 0.5),
        };
        (at.x * w as f32, at.y * h as f32)
    }

    fn vf_open_view(&self) -> vf::OpenView {
        let temporary_owner = self.outfit_photo_mode()
            || self.avatar_studio.active
            || self.studio_photo_session.is_some()
            || self.director.free
            || self.director_playing();
        vf::OpenView::current(
            &self.camera,
            self.world.scripted_camera.has_active(),
            temporary_owner,
            &self.world.rlva,
        )
    }

    fn vf_framing_blocked(&self) -> bool {
        self.vf_open_view().held()
    }

    /// While the viewfinder shows: its view, for the next opening once it
    /// closes. None in mouselook: the view is the avatar's aim, which a
    /// later opening outside mouselook could not take.
    pub(super) fn vf_keep_view(&mut self) {
        if !self.viewfinder_on() || self.settings.photo_fov_before.is_none() {
            return;
        }
        let blocked = self.vf_framing_blocked();
        self.snapshots
            .vf_remember_framing(blocked, self.world.main_origin(), &self.camera, self.world.agent.position);
    }

    /// The viewfinder opens: the camera goes back to the view it had when
    /// it last closed (`vf_keep_view`), with its field of view, flown by
    /// the free camera again if it was. Not in mouselook, nor while RLVa
    /// holds the camera or forces its lens, nor past the draw distance (as
    /// for a place preset), nor once the avatar has moved away from where
    /// it stood (#4604, `vf::KEPT_VIEW_MOVE_MAX`), nor when a vehicle or
    /// script locks the camera (#5098), unless the shot was composed on the
    /// seat we are still on (#6937), or while Director or Avatar Studio owns
    /// the view. Ordinary camera movement does not discard kept framing (#6239,
    /// #6185, #7051). The outfit's square viewfinder frames its own camera.
    /// Returns whether the view was restored (its tilt follows it:
    /// `vf::tilt_back`).
    fn vf_view_back(&mut self) -> bool {
        let Some(kept) = self.snapshots.vf_saved_framing(self.outfit_photo_mode()) else {
            return false;
        };
        if !self.in_world() || self.camera.mouselook() {
            return false;
        }
        let Some(origin) = self.world.main_origin() else {
            return false;
        };
        let reach = self.settings.draw_distance.max(64.0);
        let open = self.vf_open_view();
        let Some((eye, at)) = kept.restore(origin, self.world.agent.position, reach, open) else {
            log::info!("viewfinder: the camera stays where it is");
            return false;
        };
        let shown = vf::KeptView::shown(eye, at, self.camera.position, self.camera.target);
        let was_gliding = self.camera.cancel_photo_framing_zoom();
        if shown
            && !was_gliding
            && (!kept.free || self.camera.free().is_some())
            && self
                .camera
                .photo_framing_lens_matches(kept.fov, &self.settings.camera, self.view_aspect(), &self.world)
        {
            return true;
        }
        // Starting the saved free camera may clear the handed-back lens.
        // Take its value before changing either the mode or the preference.
        let return_lens = self.camera.photo_framing_return_lens(self.settings.camera.fov);
        if kept.fov.is_finite() {
            self.settings.camera.fov = kept.fov;
        }
        if kept.free && self.camera.free().is_none() {
            self.snapshots.ui.free.on = true;
            self.photo_free_camera();
        }
        let refocus = was_gliding || self.camera.photo_framing_has_object_zoom();
        match self.camera.free_mut() {
            Some(free) => *free = crate::camera::FreeCamera::from_view(eye, at),
            None if shown && !refocus => {}
            None => self.camera.set_view(eye, at, &mut self.world.agent, &self.settings.camera),
        }
        self.camera.reset_photo_framing_lens(return_lens);
        log::info!(
            "viewfinder: view back at {eye:.1?}{}",
            if self.camera.free().is_some() { " (free camera)" } else { "" }
        );
        true
    }

    /// Each frame, before it is laid out: the depth that came back under
    /// the AF point, the hunt, the lens in AF-C and MF, the histogram.
    pub(super) fn viewfinder_frame(&mut self, renderer: &mut Renderer) {
        self.camera_presets_demo(renderer.size());
        // the focal length is the photo's: the view's own comes back when
        // the viewfinder closes
        // the depth of field on, once, for the profiles that saved it off
        // when that was the default; the user's choice after that stays
        if self.viewfinder_on() && !self.settings.snapshot.viewfinder.dof_defaulted {
            self.settings.snapshot.viewfinder.dof_defaulted = true;
            self.settings.snapshot.dof.enabled = true;
            self.settings.save();
            log::info!("viewfinder: depth of field on (first opening)");
        }
        match (self.viewfinder_on(), self.settings.photo_fov_before) {
            (true, None) => {
                self.settings.photo_fov_before = Some(self.settings.camera.fov);
                // "Keep the framing" off: the photo mode opens on the camera
                // as it is (the framing is still noted, for when it is on)
                let keep = self.settings.snapshot.viewfinder.keep_framing;
                let view_back = keep && self.vf_view_back();
                // the tilt it had when it closed, with its view only
                if let Some(roll) = vf::tilt_back(view_back, self.camera.roll, self.snapshots.roll_kept) {
                    self.camera.roll = roll;
                    log::info!("viewfinder: tilt back to {:.1}°", roll.to_degrees());
                }
            }
            (false, Some(fov)) => {
                // Closing the viewfinder levels the view (so does a
                // teleport's arrival, Camera::on_teleport_arrival); ordinary
                // camera controls also own roll while the viewfinder is
                // closed. The ordinary photo's tilt is recorded while
                // open, including tilt inputs between frames.
                if vf_close_framing(&mut self.camera, &mut self.settings, &self.world.rlva) {
                    self.settings.save();
                    log::info!("viewfinder: field of view back to {:.1}°", fov.to_degrees());
                }
            }
            // Framing is recorded after the final camera update, not here
            // where the rendered lens still belongs to the preceding frame.
            (true, Some(_)) | (false, None) => {}
        }
        if !self.viewfinder_on() {
            let v = &mut self.snapshots.vf;
            v.ae_lock = false;
            v.countdown = None;
            v.pad = Default::default();
            if v.menu || v.help || v.drawer || v.presets || v.light || v.pressed || v.pick.is_some() {
                v.menu = false;
                v.help = false;
                v.drawer = false;
                v.presets = false;
                v.light = false;
                v.preset_form.picking = false;
                v.pressed = false;
                v.pending_shot = false;
                v.pick = None;
            }
            return;
        }
        let now = self.vf_now();
        if let Some(end) = self.snapshots.vf.countdown {
            let left = end - now;
            if left <= 0.0 {
                self.snapshots.vf.countdown = None;
                self.vf_fire(renderer);
            } else {
                // a beep a second, two a second for the last two
                let step = if left <= 2.0 { 0.5 } else { 1.0 };
                let slot = (left / step).ceil() as i64;
                if self.snapshots.vf_tick_slot != Some((slot, step.to_bits())) {
                    self.snapshots.vf_tick_slot = Some((slot, step.to_bits()));
                    if self.settings.snapshot.viewfinder.beep {
                        self.vf_play(VfSound::Tick);
                    }
                }
            }
        }
        if self.settings.snapshot.viewfinder.display == vf::Display::Full {
            renderer.histogram_request = Some(self.photo_exposure());
        }
        // the shutter pressed, then released (a quick click: both in one
        // frame, the release after the press)
        if std::mem::take(&mut self.snapshots.vf.half_press) {
            self.vf_half_press(renderer);
        }
        if std::mem::take(&mut self.snapshots.vf.release) {
            self.vf_release(renderer);
        }
        let eye = self.camera.position;
        let at = self.camera.target - self.camera.position;
        // the depth asked by a click or the shutter
        if let Some(ticket) = self.snapshots.vf.pick
            && let Some(answer) = renderer.take_pick(ticket)
        {
            self.snapshots.vf.pick = None;
            // (asked in another region: a border crossed meanwhile)
            let asked = self.snapshots.vf.pick_origin.zip(self.world.main_origin());
            let answer = answer.map(|p| p + asked.map_or(glam::Vec3::ZERO, |(from, to)| vf::origin_shift(from, to)));
            let avatar = answer
                .filter(|_| self.settings.snapshot.viewfinder.area == AfArea::Avatar)
                .and_then(|hit| self.vf_avatar_at(hit));
            if std::mem::take(&mut self.snapshots.vf.adding) {
                // an avatar's face on the Avatar area, else the point itself
                let subject = match (avatar, answer) {
                    (Some((id, _)), _) => Some(Subject::Avatar(id)),
                    (None, Some(hit)) => Some(Subject::Point(hit)),
                    (None, None) => None,
                };
                self.vf_group_toggle(subject, eye, at, now);
            } else {
                let mut target = answer.map_or(vf::FAR, |p| dof::distance_along(eye, at, p));
                self.snapshots.vf.subjects.clear();
                self.snapshots.vf.last_point = answer;
                if let Some((id, head)) = avatar {
                    self.snapshots.vf.subjects.push(Subject::Avatar(id));
                    self.snapshots.vf.last_point = None;
                    target = dof::distance_along(eye, at, head);
                }
                if std::mem::take(&mut self.snapshots.vf.recheck) && self.snapshots.vf.af.holds(target) {
                    self.vf_lock_kept(renderer);
                } else {
                    log::info!("viewfinder: focus asked at {target:.2} m");
                    self.snapshots.vf.af.hunt(target, now);
                }
            }
        }
        if self.photo_demo_group() {
            self.vf_demo_group(eye, at, now);
        }
        // locked on avatars: the lens stays on their heads as they (or the
        // camera) move, like a camera's subject tracking; a group's zone
        // follows its nearest and farthest subjects
        self.snapshots.vf.zone = None;
        if self.settings.snapshot.dof.focus == PhotoFocus::Click && !self.snapshots.vf.subjects.is_empty() {
            let distances = self.vf_subject_distances(eye, at);
            let zone = vf::group_zone(&distances);
            self.snapshots.vf.zone = zone;
            if let Some(target) = zone.map(|z| z.middle).or(distances.first().copied()) {
                self.snapshots.vf.af.follow(target, now);
            }
        }
        match self.settings.snapshot.dof.focus {
            PhotoFocus::Manual => {
                let d = self.settings.snapshot.dof.distance;
                self.snapshots.vf.af.manual(d);
            }
            PhotoFocus::Pointer => {
                let over_ui = self.interface_under_cursor();
                let (x, y) = if self.camera.mouselook() {
                    let (w, h) = renderer.size();
                    (w as f32 * 0.5, h as f32 * 0.5)
                } else {
                    self.cursor_pos
                };
                if !over_ui && let Some(p) = renderer.hover_pick(x, y) {
                    let (w, h) = renderer.size();
                    if !self.camera.mouselook() {
                        self.snapshots.vf.point = Some(Pos2::new(x / w.max(1) as f32, y / h.max(1) as f32));
                    }
                    self.snapshots.vf.af.track(dof::distance_along(eye, at, p), now);
                }
            }
            PhotoFocus::Click => {}
        }
        match self.snapshots.vf.af.update(now) {
            Some(Event::Locked) => {
                log::info!("viewfinder: locked at {:.2} m", self.snapshots.vf.af.distance());
                if self.settings.snapshot.viewfinder.beep {
                    self.vf_beep();
                }
                if std::mem::take(&mut self.snapshots.vf.pending_shot) {
                    self.vf_shoot(renderer);
                }
            }
            Some(Event::Failed) => {
                log::info!("viewfinder: focus failed (closer than {} m)", vf::MIN_FOCUS);
                let lost = std::mem::take(&mut self.snapshots.vf.pending_shot);
                let text = if lost {
                    aurora_i18n::tr!("photo-vf-no-photo")
                } else {
                    aurora_i18n::tr!("photo-vf-too-close")
                };
                self.snapshots.vf.say(text, true, now);
            }
            None => {}
        }
    }

    /// The avatar whose body holds `hit` (a column from its feet to above
    /// its head), and the point of its head the lens takes (`vf_head`).
    fn vf_avatar_at(&self, hit: glam::Vec3) -> Option<(uuid::Uuid, glam::Vec3)> {
        let now = Instant::now();
        self.world
            .objects
            .avatars()
            .filter_map(|(_, o)| {
                let head = self.scene.head_world(&self.world, &o.full_id, now)?;
                let across = (hit.truncate() - head.truncate()).length();
                let inside = across < 0.6 && hit.z > head.z - 1.9 && hit.z < head.z + 0.35;
                inside.then_some((across, o.full_id))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .and_then(|(_, id)| Some((id, self.vf_head(&id, now)?)))
    }

    /// Where the lens takes a subject: an avatar's face (`vf_head`; None
    /// once it is gone), or the point.
    pub(super) fn vf_subject_at(&self, s: &Subject, now: Instant) -> Option<glam::Vec3> {
        match s {
            Subject::Avatar(id) => self.vf_head(id, now),
            Subject::Point(p) => Some(*p),
        }
    }

    /// The subjects' distances along the view axis (`eye`, `at`); the
    /// avatars gone (left the region, no head) leave the group.
    fn vf_subject_distances(&mut self, eye: glam::Vec3, at: glam::Vec3) -> Vec<f32> {
        let now = Instant::now();
        let mut subjects = std::mem::take(&mut self.snapshots.vf.subjects);
        let mut distances = Vec::with_capacity(subjects.len());
        subjects.retain(|s| match self.vf_subject_at(s, now) {
            Some(h) => {
                distances.push(dof::distance_along(eye, at, h));
                true
            }
            None => false,
        });
        self.snapshots.vf.subjects = subjects;
        distances
    }

    /// Shift + click answered: the avatar or the point under it joins the
    /// group focus, or leaves it if it was in, and the lens hunts the
    /// group's middle (the beep once it is sharp). A group started after a
    /// click alone on a point keeps that point. The sky: the group stays
    /// as it is.
    fn vf_group_toggle(&mut self, subject: Option<Subject>, eye: glam::Vec3, at: glam::Vec3, now: f64) {
        let Some(subject) = subject else {
            self.snapshots.vf.say(aurora_i18n::tr!("photo-vf-group-sky"), true, now);
            return;
        };
        let v = &mut self.snapshots.vf;
        if v.subjects.is_empty()
            && let Some(first) = v.last_point.take()
        {
            v.subjects.push(Subject::Point(first));
        }
        let added = vf::toggle_subject(&mut v.subjects, subject, eye);
        let name = match subject {
            Subject::Avatar(id) => self.vf_name(&id),
            Subject::Point(_) => aurora_i18n::tr!("photo-vf-group-point").to_owned(),
        };
        let distances = self.vf_subject_distances(eye, at);
        let count = distances.len();
        if added && count >= 2 {
            let text = aurora_i18n::tr!("photo-vf-group-added", name = name.as_str(), count = count);
            self.snapshots.vf.say(text, false, now);
        } else if !added {
            let text = aurora_i18n::tr!("photo-vf-group-removed", name = name.as_str());
            self.snapshots.vf.say(text, false, now);
        }
        let Some(target) = vf::group_zone(&distances).map(|z| z.middle).or(distances.first().copied()) else {
            // the last one out: the lens stays where it is
            self.snapshots.vf.af.idle();
            return;
        };
        log::info!("viewfinder: group focus, {count} subject(s), lens at {target:.2} m");
        self.snapshots.vf.af.hunt(target, now);
    }

    /// The demo's group (AURORA_DEMO_SNAPSHOT=viewfinder-group): the other
    /// avatars in view within 25 m added one by one, as Shift + clicks on
    /// them would.
    fn vf_demo_group(&mut self, eye: glam::Vec3, at: glam::Vec3, now: f64) {
        let wall = Instant::now();
        let half_fov = self.settings.camera.fov * 0.5;
        let dir = at.normalize_or_zero();
        let ids: Vec<uuid::Uuid> = self
            .world
            .objects
            .avatars()
            .filter(|(_, o)| o.full_id != self.world.agent_id)
            .filter_map(|(_, o)| Some((o.full_id, self.vf_head(&o.full_id, wall)?)))
            .filter(|(_, h)| {
                let to = *h - eye;
                to.length() < 25.0 && dir.dot(to.normalize_or_zero()) > (half_fov * 0.8).cos()
            })
            .map(|(id, _)| id)
            .collect();
        log::info!("viewfinder demo: {} avatar(s) added to the focus", ids.len());
        for id in ids {
            self.vf_group_toggle(Some(Subject::Avatar(id)), eye, at, now);
        }
    }

    /// What the lens takes on an avatar's head: its nearer eye, or the back
    /// of its head from behind (`vf::face_focus`).
    fn vf_head(&self, id: &uuid::Uuid, now: Instant) -> Option<glam::Vec3> {
        let face = self.scene.face_world(&self.world, id, now)?;
        Some(vf::face_focus(self.camera.position, face.head, face.forward, face.eyes))
    }

    /// The name the AF frame shows over an avatar's head: its display name
    /// as the name preferences make it, else the name of its object.
    fn vf_name(&self, id: &uuid::Uuid) -> String {
        let name = self.world.social.display_name_of(id);
        if name == "…" {
            self.world.avatar_name(id).unwrap_or(name)
        } else {
            name
        }
    }

    /// The two beeps of a locked focus (`snapshot::viewfinder::beep_wav`),
    /// on the interface channel.
    fn vf_beep(&mut self) {
        self.vf_play(VfSound::Beep);
    }

    /// One of the viewfinder's sounds, made on first use.
    fn vf_play(&mut self, sound: VfSound) {
        if !self.settings.audio.ui_sounds {
            return;
        }
        let Some(engine) = self.audio_engine.as_ref() else {
            return;
        };
        let (slot, make, gain): (&mut Option<aurora_audio::SoundClip>, fn() -> Vec<u8>, f32) = match sound {
            VfSound::Beep => (&mut self.snapshots.beep, vf::beep_wav, 0.6),
            VfSound::Tick => (&mut self.snapshots.tick, vf::tick_wav, 0.45),
            VfSound::Click => (&mut self.snapshots.click, vf::click_wav, 0.5),
        };
        if slot.is_none() {
            match aurora_audio::SoundClip::decode(&make()) {
                Ok(clip) => *slot = Some(clip),
                Err(e) => {
                    log::warn!("viewfinder: sound not made: {e}");
                    return;
                }
            }
        }
        if let Some(clip) = slot.as_ref() {
            engine.play_clip(aurora_audio::Channel::Ui, clip, gain);
        }
    }

    /// Focus where the AF point is (a click moved it, or the shutter is
    /// half-pressed): the depth under it, then the hunt.
    fn vf_focus(&mut self, renderer: &mut Renderer) {
        if self.settings.snapshot.dof.focus != PhotoFocus::Click {
            return;
        }
        let (x, y) = self.vf_point_px(renderer);
        if let Some(old) = self.snapshots.vf.pick.take() {
            renderer.forget_pick(old);
        }
        self.snapshots.vf.pick = Some(renderer.request_pick(x, y));
        self.snapshots.vf.pick_origin = self.world.main_origin();
        self.snapshots.vf.recheck = false;
        self.snapshots.vf.adding = false;
        self.snapshots.vf.hinted = true;
    }

    /// A new press found the lens still on its subject: no hunt (it would
    /// blur the frame for nothing), the beep again, and the photo if it
    /// was waiting for the focus.
    fn vf_lock_kept(&mut self, renderer: &Renderer) {
        let now = self.vf_now();
        log::info!("viewfinder: lock kept at {:.2} m", self.snapshots.vf.af.distance());
        self.snapshots.vf.af.confirm(now);
        if self.settings.snapshot.viewfinder.beep {
            self.vf_beep();
        }
        if std::mem::take(&mut self.snapshots.vf.pending_shot) {
            self.vf_shoot(renderer);
        }
    }

    /// The photo: at once, or when the self-timer has counted down.
    fn vf_shoot(&mut self, renderer: &Renderer) {
        let secs = self.settings.snapshot.viewfinder.timer;
        if secs == 0 {
            self.vf_fire(renderer);
            return;
        }
        if self.snapshots.vf.countdown.is_none() {
            let now = self.vf_now();
            log::info!("viewfinder: self-timer, {secs} s");
            self.snapshots.vf.countdown = Some(now + f64::from(secs));
            self.snapshots.vf.hinted = true;
            self.snapshots.vf_tick_slot = None;
        }
    }

    /// The photo, with the shutter's blackout.
    fn vf_fire(&mut self, renderer: &Renderer) {
        let now = self.vf_now();
        let v = &mut self.snapshots.vf;
        v.flash_at = Some(now);
        v.hinted = true;
        log::info!("viewfinder: shutter");
        self.photo_action(Action::Take, renderer);
    }

    /// The shutter pressed half way: in AF-S the lens focuses, and the beep
    /// says when it is sharp. Already locked, the lock holds while its
    /// subject is in the frame: the avatar followed, else the same depth
    /// under the AF point; something else there, it focuses again.
    fn vf_half_press(&mut self, renderer: &mut Renderer) {
        let v = &self.snapshots.vf;
        if v.countdown.is_some() {
            self.snapshots.vf.countdown = None;
            let now = self.vf_now();
            self.snapshots.vf.say(aurora_i18n::tr!("photo-vf-timer-cancelled"), false, now);
            return;
        }
        if v.menu || v.help || v.pressed {
            return;
        }
        self.snapshots.vf.pressed = true;
        if self.settings.snapshot.dof.focus != PhotoFocus::Click {
            return;
        }
        let v = &self.snapshots.vf;
        let locked = v.af.phase == Phase::Lock;
        // the avatars followed are dropped as they leave the frame
        // (`viewfinder_ui`)
        if locked && !v.subjects.is_empty() {
            self.vf_lock_kept(renderer);
            return;
        }
        self.vf_focus(renderer);
        self.snapshots.vf.recheck = locked;
    }

    /// The shutter released: the photo, at once or once the lens has
    /// locked (focus priority); none after a failed focus.
    fn vf_release(&mut self, renderer: &Renderer) {
        if !std::mem::take(&mut self.snapshots.vf.pressed) {
            return;
        }
        let v = &mut self.snapshots.vf;
        let hunting = v.af.phase == Phase::Hunt || v.pick.is_some();
        if self.settings.snapshot.dof.focus == PhotoFocus::Click && hunting {
            v.pending_shot = true;
        } else if v.af.phase == Phase::Fail {
            let now = self.vf_now();
            self.snapshots.vf.say(aurora_i18n::tr!("photo-vf-no-photo"), true, now);
        } else {
            self.vf_shoot(renderer);
        }
    }

    /// A press of the left button in the world while the viewfinder shows:
    /// the AF point moves there and focuses; a menu open closes instead;
    /// Ctrl alone passes the click to the world; a HUD or a poser handle
    /// under the pointer keeps it. With Shift in AF-S, the avatar (Avatar
    /// area) or the point there joins the group
    /// focus, or leaves it. True when taken.
    pub(super) fn viewfinder_click(&mut self) -> bool {
        // Alt + click (focus the camera), Ctrl + Alt (orbit), Ctrl + Alt +
        // Shift (pan) and the Controls window's object view stay the
        // camera's: the photographer frames with them
        if !self.viewfinder_on() || self.camera.mouselook() || self.alt || self.object_view {
            return false;
        }
        let poser_owns = self.ik_editor.open && self.ik_editor.poser_owns_pointer();
        // not over the part a poser's Ctrl + click opens (nor a handle):
        // passed to the world as a plain click, the press would act on the
        // avatar under it and move the camera; the poser check below keeps it
        if self.ctrl && !self.shift && !poser_owns {
            // The viewfinder's interaction shortcut acts like an ordinary
            // left click (LLToolPie::handleMouseDown, indra/newview/lltoolpie.cpp).
            // Object actions and HUDs reject Ctrl, so consume it before the
            // press; the deferred pick keeps these normalized modifiers.
            self.ctrl = false;
            self.on_left_press();
            self.ctrl = true;
            return true;
        }
        let v = &mut self.snapshots.vf;
        if v.menu || v.help {
            v.menu = false;
            v.help = false;
            return true;
        }
        if !self.build.selection.is_empty() {
            self.build.deselect_all(&self.world);
            self.flush_build();
        }
        // A poser handle, IK manipulator or shown HUD under the pointer keeps the press
        // (#1389): the Legacy Viewer's snapshot floater takes no scene
        // clicks, so a HUD's poses and the poser stay usable while framing.
        // The world's press path then decides between the two, as outside
        // the viewfinder.
        if (self.ik_editor.open && self.ik_editor.manipulator_owns_pointer())
            || (self.huds_shown() && self.scene.hud_pick(&self.world, self.cursor_pos, false).is_some())
        {
            return false;
        }
        let Some(mut gfx) = self.gfx.take() else {
            return true;
        };
        let add = self.shift && self.settings.snapshot.dof.focus == PhotoFocus::Click;
        let (w, h) = gfx.renderer.size();
        self.snapshots.vf.point = Some(Pos2::new(self.cursor_pos.0 / w.max(1) as f32, self.cursor_pos.1 / h.max(1) as f32));
        if !add {
            self.snapshots.vf.subjects.clear();
        }
        self.snapshots.vf.hinted = true;
        self.vf_focus(&mut gfx.renderer);
        self.snapshots.vf.adding = add;
        self.gfx = Some(gfx);
        true
    }

    /// The wheel while the viewfinder shows: alone it zooms the camera as
    /// outside the viewfinder (Ctrl or Shift alone keep their camera
    /// heights); Ctrl + Shift tilts the camera a degree a notch; with Alt it
    /// drives the underlined value of the bottom bar, with Alt + Shift the
    /// aperture, with Alt + Ctrl the exposure. True when taken.
    pub(super) fn viewfinder_wheel(&mut self, steps: f32) -> bool {
        let tilt = self.ctrl && self.shift && !self.alt;
        if !self.viewfinder_on() || steps == 0.0 || !(self.alt || tilt) {
            return false;
        }
        let v = &self.snapshots.vf;
        if v.menu || v.help {
            return true;
        }
        let dir = if steps > 0.0 { 1 } else { -1 };
        if tilt {
            let roll = vf::step_roll(self.camera.roll.to_degrees(), dir);
            let blocked = self.vf_framing_blocked();
            self.snapshots.vf_set_roll(blocked, &mut self.camera, roll);
            return true;
        }
        let dial = if self.shift {
            Dial::Aperture
        } else if self.ctrl {
            Dial::Exposure
        } else {
            v.dial
        };
        self.vf_adjust(dial, dir);
        true
    }

    fn vf_adjust(&mut self, dial: Dial, dir: i32) {
        let now = self.vf_now();
        let s = &mut self.settings.snapshot;
        match dial {
            Dial::Focal => {
                let mm = crate::snapshot::focal_of_fov(self.settings.camera.fov);
                let next = vf::step_focal(mm, dir, crate::ui::snapshot::FOCAL_RANGE);
                self.settings.camera.fov = crate::snapshot::fov_of_focal(next);
            }
            // past the last stop, all sharp (the photo's depth of field off), and back
            Dial::Aperture => {
                (s.dof.enabled, s.dof.f_number) = vf::turn_aperture(s.dof.enabled, s.dof.f_number, dir);
            }
            Dial::Exposure => {
                let base = self.settings.exposure;
                let ev = vf::ev_of(self.snapshots.ui.light.exposure.unwrap_or(base), base) + dir as f32 / 3.0;
                let e = vf::exposure_at(ev, base);
                self.snapshots.ui.light.exposure = if (e - base).abs() < 1e-4 { None } else { Some(e) };
            }
            Dial::Distance => {
                // direct manual focus: from where the lens is
                if s.dof.focus != PhotoFocus::Manual {
                    s.dof.distance = self.snapshots.vf.af.distance().min(200.0);
                    s.dof.focus = PhotoFocus::Manual;
                    self.snapshots.vf.dial = Dial::Distance;
                    self.snapshots.vf.say(aurora_i18n::tr!("photo-vf-direct-manual"), false, now);
                }
                let d = vf::step_distance(s.dof.distance, dir);
                s.dof.distance = d.min(200.0);
            }
        }
        self.settings.save();
    }

    /// AF-S, AF-C, MF in turn.
    fn vf_cycle_af(&mut self) {
        let next = match self.settings.snapshot.dof.focus {
            PhotoFocus::Click => PhotoFocus::Pointer,
            PhotoFocus::Pointer => PhotoFocus::Manual,
            PhotoFocus::Manual => PhotoFocus::Click,
        };
        self.vf_set_af(next);
    }

    fn vf_set_af(&mut self, focus: PhotoFocus) {
        let s = &mut self.settings.snapshot;
        if s.dof.focus == focus {
            return;
        }
        s.dof.focus = focus;
        let v = &mut self.snapshots.vf;
        match s.dof.focus {
            PhotoFocus::Manual => {
                s.dof.distance = v.af.distance().clamp(vf::MIN_FOCUS, 200.0);
                v.dial = Dial::Distance;
            }
            _ => {
                if v.dial == Dial::Distance {
                    v.dial = Dial::Focal;
                }
                v.af.idle();
            }
        }
        v.subjects.clear();
        v.last_point = None;
        self.settings.save();
    }

    fn vf_toggle_area(&mut self) {
        let next = match self.settings.snapshot.viewfinder.area {
            AfArea::Avatar => AfArea::Point,
            AfArea::Point => AfArea::Avatar,
        };
        self.vf_set_area(next);
    }

    fn vf_set_area(&mut self, area: AfArea) {
        self.settings.snapshot.viewfinder.area = area;
        self.snapshots.vf.subjects.clear();
        self.snapshots.vf.last_point = None;
        self.settings.save();
    }

    /// What the camera pad drives: the viewer's camera, the free camera,
    /// or the avatar's eyes.
    fn vf_camera(&mut self, mode: CamMode) {
        match mode {
            CamMode::Orbit => {
                if self.camera.free().is_some() {
                    self.snapshots.ui.free.on = false;
                    self.photo_free_camera();
                }
                if self.camera.mouselook() {
                    self.toggle_mouselook();
                }
            }
            CamMode::Free => {
                if self.camera.mouselook() {
                    self.toggle_mouselook();
                }
                self.snapshots.ui.free.on = true;
                self.photo_free_camera();
            }
            CamMode::First => self.vf_first_person(true),
        }
    }

    /// The camera pad this frame (`dt` seconds): the eyes' look and focal
    /// length in the first person view; around the avatar, the rates of the
    /// camera keys it holds (orbit right, left, over, under, zoom in, out,
    /// pan left, right, up, down, like `CameraKeys`). The free camera takes
    /// it in `photo_free_move` (`free_pad`).
    pub(super) fn viewfinder_pad(&mut self, dt: f32) -> Option<[f32; 10]> {
        if !self.viewfinder_on() {
            return None;
        }
        let pad = self.snapshots.vf.pad;
        if self.camera.free().is_some() {
            // the free camera reads the pad itself (`free_pad`)
            return None;
        }
        if self.camera.mouselook() {
            // look around (about 90° a second at full tilt), the rocker on
            // the focal length
            let a = &mut self.world.agent;
            a.yaw -= pad.orbit.x * 1.6 * dt;
            a.pitch = (a.pitch - pad.orbit.y * 1.2 * dt).clamp(-1.5, 1.5);
            if pad.rocker != 0.0 {
                let mm = crate::snapshot::focal_of_fov(self.settings.camera.fov);
                let range = crate::ui::snapshot::FOCAL_RANGE;
                let next = (mm * (-pad.rocker * 0.9 * dt).exp()).clamp(*range.start(), *range.end());
                self.settings.camera.fov = crate::snapshot::fov_of_focal(next);
            }
            return None;
        }
        // pushed right, the camera goes round to the left, as the Controls
        // window's orbit stick (LLJoystickCameraRotate::onHeldDown)
        let pos = |v: f32| v.max(0.0);
        Some([
            pos(-pad.orbit.x) * PAD_TURN,
            pos(pad.orbit.x) * PAD_TURN,
            pos(-pad.orbit.y) * PAD_TURN,
            pos(pad.orbit.y) * PAD_TURN,
            pos(-pad.rocker),
            pos(pad.rocker),
            pos(-pad.pan.x) * PAD_PAN,
            pos(pad.pan.x) * PAD_PAN,
            pos(-pad.pan.y) * PAD_PAN,
            pos(pad.pan.y) * PAD_PAN,
        ])
    }

    /// The first person view (mouselook) on or off.
    fn vf_first_person(&mut self, on: bool) {
        if on != self.camera.mouselook() {
            if on && self.camera.free().is_some() {
                self.snapshots.ui.free.on = false;
                self.photo_free_camera();
            }
            self.toggle_mouselook();
        }
    }

    /// A key while the viewfinder shows; true when it is the viewfinder's.
    /// Enter is the shutter (held: the focus); Tab (and Q when no shortcut
    /// of the viewer has it) the quick menu, I the display, N the AF mode,
    /// V the AF area, G the guide, H or F1 the help, 1 to 5 the focal
    /// lengths. The letters only when no shortcut of the viewer uses the
    /// key: the movement keys stay the camera's and the avatar's.
    pub(super) fn viewfinder_key(&mut self, code: KeyCode, logical: &winit::keyboard::Key, pressed: bool, repeat: bool) -> bool {
        let mods = self.mods();
        let letter = match logical {
            winit::keyboard::Key::Character(c) => c.to_lowercase(),
            _ => String::new(),
        };
        let Some(which) = viewfinder_action(
            !self.viewfinder_on() || mods.ctrl || mods.alt,
            self.vf_key_bound(code),
            code,
            &letter,
        ) else {
            return false;
        };
        if which == '\n' {
            if pressed && !repeat {
                if let Some(mut gfx) = self.gfx.take() {
                    self.vf_half_press(&mut gfx.renderer);
                    self.gfx = Some(gfx);
                }
            } else if !pressed && let Some(gfx) = self.gfx.take() {
                self.vf_release(&gfx.renderer);
                self.gfx = Some(gfx);
            }
            return true;
        }
        if !pressed || repeat {
            return true;
        }
        let v = &mut self.snapshots.vf;
        let s = &mut self.settings.snapshot;
        match which {
            'q' => {
                v.menu = !v.menu;
                v.help = false;
            }
            'h' => {
                v.help = !v.help;
                v.menu = false;
            }
            'i' => {
                s.viewfinder.display = s.viewfinder.display.next();
                self.settings.save();
            }
            'g' => {
                s.guide = crate::ui::viewfinder::next_guide(s.guide);
                self.settings.save();
            }
            'n' => self.vf_cycle_af(),
            'v' => self.vf_toggle_area(),
            'l' => {
                v.ae_lock = !v.ae_lock;
                let text = if v.ae_lock {
                    aurora_i18n::tr!("photo-vf-ael-on")
                } else {
                    aurora_i18n::tr!("photo-vf-ael-off")
                };
                let now = self.vf_now();
                self.snapshots.vf.say(text, false, now);
            }
            d => {
                let i = d.to_digit(10).unwrap_or(3) as usize;
                let mm = vf::FOCAL_PRESETS[i.clamp(1, 5) - 1];
                self.settings.camera.fov = crate::snapshot::fov_of_focal(mm);
                self.settings.save();
            }
        }
        true
    }

    /// B in the viewfinder, when no shortcut of the viewer uses that key,
    /// or the Nearby Chat / Conversations shortcut: open or close chat
    /// over photo mode (`photo_chat_key`).
    pub(super) fn photo_chat_decision(&self, code: KeyCode, logical: &winit::keyboard::Key, mods: Mods) -> PhotoChatKey {
        let input = Input::key(code);
        let shortcut = matches!(
            self.settings.keybinds.triggered(&input, mods),
            Some(Bind::NearbyChat | Bind::Conversations)
        );
        let letter = match logical {
            winit::keyboard::Key::Character(c) => c.to_lowercase(),
            _ => String::new(),
        };
        let plain = self.viewfinder_on() && !mods.ctrl && !mods.alt && !self.vf_key_bound(code) && letter == "b";
        let viewfinder_key = viewfinder_action(
            !self.viewfinder_on() || mods.ctrl || mods.alt,
            self.vf_key_bound(code),
            code,
            &letter,
        )
        .is_some();
        photo_chat_key(
            self.photo_full_frame(),
            self.snapshots.photo_chat,
            self.snapshots.photo_chat && self.egui_ctx.egui_wants_keyboard_input(),
            shortcut || plain,
            plain,
            viewfinder_key,
        )
    }

    /// The keys the help names for chat: B when it is free, and the Nearby
    /// Chat shortcut (Ctrl+H by default).
    pub(super) fn photo_chat_keys_label(&self) -> String {
        let shortcut = self.settings.keybinds.get(Bind::NearbyChat)[0]
            .as_ref()
            .map(|b| b.label())
            .unwrap_or_default();
        let letter = self.viewfinder_on() && !self.vf_key_bound(KeyCode::KeyB);
        match (letter, shortcut.is_empty()) {
            (true, false) => format!("B / {shortcut}"),
            (true, true) => "B".to_owned(),
            _ => shortcut,
        }
    }

    /// Open chat over photo mode and give the nearby field the keyboard.
    /// The Conversations window's own open flag is left as it was.
    pub(super) fn open_photo_chat(&mut self) {
        self.snapshots.photo_chat = true;
        self.chat_ui.focus_nearby_for_photo();
    }

    /// Close chat over photo mode and give the keyboard back to the viewfinder.
    pub(super) fn close_photo_chat(&mut self) {
        if !self.snapshots.photo_chat {
            return;
        }
        self.snapshots.photo_chat = false;
        self.chat_ui.let_keyboard_go();
        self.egui_ctx.memory_mut(|m| m.stop_text_input());
    }

    pub(super) fn toggle_photo_chat(&mut self) {
        if self.snapshots.photo_chat {
            self.close_photo_chat();
        } else {
            self.open_photo_chat();
        }
    }

    /// Leaving photo mode drops the overlay (`photo_chat_stays`).
    pub(super) fn settle_photo_chat(&mut self) {
        if !photo_chat_stays(self.photo_full_frame(), self.snapshots.photo_chat, false) {
            self.close_photo_chat();
        }
    }

    /// A shortcut of the viewer uses this key alone.
    fn vf_key_bound(&self, code: KeyCode) -> bool {
        let input = Input::key(code);
        let kb = &self.settings.keybinds;
        kb.triggered(&input, Mods::default()).is_some() || !kb.held_actions_of(&input).is_empty()
    }

    /// The keys the help names: the AF mode's, the menu's (Q too when no
    /// shortcut of the viewer has it) and the first person's.
    fn vf_keys(&self) -> (String, String, Option<String>) {
        let kb = &self.settings.keybinds;
        let q_taken = [
            Bind::Forward,
            Bind::Back,
            Bind::Left,
            Bind::Right,
            Bind::StrafeLeft,
            Bind::StrafeRight,
            Bind::Up,
            Bind::Down,
            Bind::Fly,
            Bind::Mouselook,
        ]
        .iter()
        .flat_map(|a| kb.get(*a))
        .flatten()
        .any(|b| !b.ctrl && !b.alt && !b.shift && b.label() == "Q");
        let menu = if q_taken { "Tab".to_owned() } else { "Q / Tab".to_owned() };
        let first = kb.get(Bind::Mouselook)[0].as_ref().map(|b| b.label());
        ("N".to_owned(), menu, first)
    }

    /// The viewfinder over the world (the interface hidden): the overlay,
    /// the AF point on the face it holds, and what it asks.
    pub(super) fn viewfinder_ui(
        &mut self,
        ctx: &egui::Context,
        p: &crate::theme::Palette,
        projector: &crate::ui::hud::Projector,
        renderer: &Renderer,
        view: &crate::ui::snapshot::View,
    ) {
        let now = self.vf_now();
        let screen = ctx.content_rect();
        let window = renderer.size();
        let photo = self.photo_size(window);
        // the AF point: the subject's face, else the point chosen
        let mut point = match self.snapshots.vf.point {
            Some(f) if !self.camera.mouselook() => Pos2::new(screen.left() + f.x * screen.width(), screen.top() + f.y * screen.height()),
            _ => screen.center(),
        };
        let wall = Instant::now();
        let face_of = |app: &App, id: &uuid::Uuid| -> Option<Rect> {
            let head = app.scene.head_world(&app.world, id, wall)?;
            // mHead sits at the base of the skull: the face is above it
            let (top, _) = projector.project(head + glam::Vec3::Z * 0.25)?;
            let (bottom, _) = projector.project(head - glam::Vec3::Z * 0.06)?;
            // the head's height along its own axis on screen, which the
            // camera's tilt turns: the box holds the face turned with it
            let axis = top - bottom;
            let h = axis.length().clamp(18.0, 400.0);
            let up = if axis.length() > 0.5 {
                axis / axis.length()
            } else {
                Vec2::new(0.0, -1.0)
            };
            let (w, h) = (h * 0.82, h);
            Some(Rect::from_center_size(
                top + (bottom - top) * 0.5,
                Vec2::new(w * up.y.abs() + h * up.x.abs(), w * up.x.abs() + h * up.y.abs()),
            ))
        };
        let area_avatar = self.settings.snapshot.viewfinder.area == AfArea::Avatar;
        let mut face = None;
        let mut group = Vec::new();
        let mut points = Vec::new();
        let mut held = false;
        if self.settings.snapshot.dof.focus != PhotoFocus::Manual {
            // the subjects out of the frame are dropped; the first one left
            // holds the AF point, the others their own boxes and brackets
            let mut subjects = std::mem::take(&mut self.snapshots.vf.subjects);
            subjects.retain(|s| {
                let first = !held;
                let kept = match s {
                    Subject::Avatar(id) => face_of(self, id).map(|r| {
                        if first {
                            point = r.center();
                            face = Some((r, true, self.vf_name(id)));
                        } else {
                            group.push((r, self.vf_name(id)));
                        }
                    }),
                    Subject::Point(at) => projector.project(*at).map(|(at, _)| {
                        if first {
                            point = at;
                        } else {
                            points.push(at);
                        }
                    }),
                };
                held |= kept.is_some();
                kept.is_some()
            });
            self.snapshots.vf.subjects = subjects;
        }
        if area_avatar && self.settings.snapshot.dof.focus != PhotoFocus::Manual && !held {
            // the face nearest the AF point, detected
            face = self
                .world
                .objects
                .avatars()
                // (not those the photo's isolation leaves out)
                .filter(|(idx, _)| crate::snapshot::isolate::object_visible(&self.world, *idx))
                .filter_map(|(_, o)| Some((face_of(self, &o.full_id)?, o.full_id)))
                .map(|(r, id)| (r.center().distance(point), r, id))
                .filter(|(d, _, _)| *d < 120.0)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, r, id)| (r, false, self.vf_name(&id)));
        }
        // the zone kept sharp, as the renderer blurs it
        let s = &self.settings;
        let mm = crate::snapshot::focal_of_fov(s.camera.fov);
        let lens = s.snapshot.dof.applied(&s.dof).0;
        // a group's zone from its nearest subject to its farthest
        let lens_at = self.snapshots.vf.af.distance();
        let zone = self.snapshots.vf.zone.filter(|_| held).map(|z| z.at(lens_at));
        let (near, far) = zone.unwrap_or((lens_at, lens_at));
        let k = dof::coc_scale(
            dof::focal_length_at(&lens, s.camera.fov),
            lens.f_number,
            near,
            s.camera.fov,
            window.1,
        );
        let sharp = vf::sharp_zone(k, near, far);
        let ev = vf::ev_of(self.photo_exposure(), s.exposure);
        let dir = (self.camera.target - self.camera.position).normalize_or_zero();
        let pitch = dir.z.clamp(-1.0, 1.0).asin().to_degrees();
        let review = self.photo_reel_card();
        let (af_key, menu_key, first_key) = self.vf_keys();
        let chat_key = self.photo_chat_keys_label();
        let (isolate_rows, isolate_hover) = self.photo_isolate_rows();
        // an object anchor holds the object the camera is on, until one is
        // chosen in the scene
        let form = &mut self.snapshots.vf.preset_form;
        if self.snapshots.vf.presets && form.object.is_none() && !form.picking {
            form.object = self.camera.focus_object_id();
        }
        let preset_object = self.snapshots.vf.preset_form.object.map(|id| self.photo_isolate_name(&id).0);
        let first_allowed = self.settings.camera.enable_mouselook;
        // (the stack only opens the quick view: no destination, no clock)
        let no_time = |_: i64| String::new();
        let reel = self.snapshots.reel.view(&[], &no_time);
        let frame = Frame {
            now,
            photo,
            window,
            fps: self.perf.fps,
            focal_mm: mm,
            ev,
            sharp,
            point,
            face,
            group,
            points,
            zone,
            pitch,
            histogram: renderer.histogram.as_deref(),
            still: self.settings.reduce_motion,
            review: review.as_ref(),
            first_person: self.camera.mouselook(),
            first_person_allowed: first_allowed,
            base_exposure: self.settings.exposure,
            roll: self.camera.roll.to_degrees(),
            free_camera: self.camera.free().is_some(),
            keys: Keys {
                menu: &menu_key,
                af_mode: &af_key,
                first_person: first_key.as_deref().filter(|_| first_allowed),
                chat: &chat_key,
            },
            chat: self.snapshots.photo_chat,
            isolation: &self.world.photo_isolation,
            isolate_rows: &isolate_rows,
            isolate_hover,
            presets: &self.settings.camera_shots,
            preset_object,
            posing: self.ik_editor.open && self.ik_editor.posing(),
            reel: &reel,
            placed: self.placed_view(),
        };
        // the demo aims at the own avatar's face, then shoots
        let (aim, shoot) = self.photo_demo_viewfinder();
        if aim && let Some(r) = face_of(self, &self.world.agent_id) {
            let c = r.center();
            self.snapshots.vf.point = Some(Pos2::new(
                (c.x - screen.left()) / screen.width(),
                (c.y - screen.top()) / screen.height(),
            ));
            self.snapshots.vf.half_press = true;
            log::info!("viewfinder demo: half-press on the own avatar's face");
        }
        if shoot {
            self.snapshots.vf.release = true;
            log::info!("viewfinder demo: release");
        }
        let mut v = std::mem::take(&mut self.snapshots.vf);
        let mut panel = std::mem::take(&mut self.snapshots.ui);
        let outs = v.show(
            ctx,
            p,
            &mut self.settings.snapshot,
            &mut panel,
            &mut self.settings.camera.fov,
            crate::camera::DEFAULT_FOV,
            &frame,
            view,
        );
        drop(frame);
        self.snapshots.vf = v;
        self.snapshots.ui = panel;
        let blocked = self.vf_framing_blocked();
        for o in outs {
            match o {
                Out::Panel(a) => self.photo_action(a, renderer),
                // (the frame holds the renderer: the next one asks the depth)
                Out::HalfPress => self.snapshots.vf.half_press = true,
                Out::Release => {
                    if self.snapshots.vf.half_press {
                        self.snapshots.vf.release = true;
                    } else {
                        self.vf_release(renderer);
                    }
                }
                Out::Cancel => self.snapshots.vf.pressed = false,
                Out::FirstPerson(on) => self.vf_first_person(on),
                Out::SetAf(focus) => self.vf_set_af(focus),
                Out::SetArea(area) => self.vf_set_area(area),
                Out::Camera(mode) => self.vf_camera(mode),
                Out::Roll(deg) => self.snapshots.vf_set_roll(blocked, &mut self.camera, deg),
                Out::Detent => {
                    if self.settings.snapshot.viewfinder.beep {
                        self.vf_play(VfSound::Click);
                    }
                }
                Out::Isolate(o) => self.photo_isolate_out(o, ctx.pixels_per_point()),
                Out::Preset(o) => self.vf_preset(o, ctx.pixels_per_point()),
                Out::Chat => self.toggle_photo_chat(),
                Out::Poser => {
                    if self.ik_editor.toggle_poser(ctx) {
                        let window = self.ik_editor.poser_window(&self.settings.poser);
                        crate::ui::widgets::open_floater(ctx, window, &mut self.ik_editor.open);
                    }
                }
                Out::Reel(a) => self.photo_reel_action(a, renderer),
                Out::Exit => self.panels.snapshot = false,
            }
        }
        self.placed_handles(ctx, p, projector);
    }
}

impl App {
    /// What the camera presets panel asks (`ppp`: pixels per point).
    fn vf_preset(&mut self, o: Preset, ppp: f32) {
        use super::photo_isolate::Pick;
        let now = self.vf_now();
        match o {
            Preset::Apply(i) => {
                let name = self.settings.camera_shots.get(i).map(|s| s.name.clone()).unwrap_or_default();
                match self.apply_camera_preset(i) {
                    Ok(()) => self
                        .snapshots
                        .vf
                        .say(aurora_i18n::tr!("camera-preset-applied", name = name.as_str()), false, now),
                    Err(text) => self.snapshots.vf.say(text, true, now),
                }
            }
            Preset::Delete(i) => self.delete_camera_preset(i),
            Preset::Save { name, include } => {
                let object = self.snapshots.vf.preset_form.object;
                match self.save_camera_preset(name.clone(), include, object) {
                    Ok(()) => self
                        .snapshots
                        .vf
                        .say(aurora_i18n::tr!("camera-preset-saved", name = name.as_str()), false, now),
                    Err(text) => self.snapshots.vf.say(text, true, now),
                }
            }
            Preset::Click(at) => self.snapshots.isolate_point = Some(((at.x * ppp, at.y * ppp), Pick::Anchor)),
            Preset::Hover(at) => {
                if self.snapshots.isolate_point.is_none() {
                    self.snapshots.isolate_point = Some(((at.x * ppp, at.y * ppp), Pick::Hover));
                }
            }
        }
    }
}

/// The pad's Turn and Slide sticks at full tilt, as a share of the orbit
/// and pan keys' rates: framing wants smaller moves than the keys give.
const PAD_TURN: f32 = 0.6;
const PAD_PAN: f32 = 0.4;

/// What the pad gives the free camera, in the axes of the Controls window's
/// free camera joysticks (`App::controls_free`): `fly` x right, y forward;
/// `look` x right, y up; `rise` up.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct FreePad {
    pub fly: Vec2,
    pub look: Vec2,
    pub rise: f32,
}

/// The pad of the Free mode: Look turns the view where it is dragged, Glide
/// slides the camera sideways and raises or lowers it, and the rocker flies
/// forward when pushed up, back when pushed down. (The pad's sticks are
/// right and down positive, its rocker up negative.)
pub(super) fn free_pad(pad: crate::ui::viewfinder::Pad) -> FreePad {
    FreePad {
        fly: Vec2::new(pad.pan.x, -pad.rocker),
        look: Vec2::new(pad.orbit.x, -pad.orbit.y),
        rise: -pad.pan.y,
    }
}

#[cfg(test)]
mod free_pad_tests {
    use super::{FreePad, free_pad};
    use crate::ui::viewfinder::Pad;
    use egui::Vec2;

    #[test]
    fn the_free_pad_looks_glides_and_flies_where_it_is_pushed() {
        assert_eq!(free_pad(Pad::default()), FreePad::default());
        // Look dragged right and up: the view turns right and up
        let look = free_pad(Pad {
            orbit: Vec2::new(1.0, -0.5),
            ..Pad::default()
        });
        assert_eq!((look.look, look.fly, look.rise), (Vec2::new(1.0, 0.5), Vec2::ZERO, 0.0));
        // Glide dragged left and down: slides left and sinks, no turn
        let glide = free_pad(Pad {
            pan: Vec2::new(-1.0, 0.75),
            ..Pad::default()
        });
        assert_eq!((glide.fly, glide.rise, glide.look), (Vec2::new(-1.0, 0.0), -0.75, Vec2::ZERO));
        // the rocker pushed up flies forward, down flies back
        for (rocker, forward) in [(-1.0, 1.0), (0.5, -0.5)] {
            let fly = free_pad(Pad { rocker, ..Pad::default() });
            assert_eq!((fly.fly, fly.look, fly.rise), (Vec2::new(0.0, forward), Vec2::ZERO, 0.0));
        }
    }
}

/// The viewfinder's sounds (`snapshot::viewfinder`).
#[derive(Debug, Clone, Copy)]
enum VfSound {
    /// The focus locked: two beeps.
    Beep,
    /// The self-timer: one beep.
    Tick,
    /// A lens ring's detent.
    Click,
}

/// What a key does while a dialog (any modal: a pose request…) is open over
/// the photo mode, which reads its keys through egui.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BehindDialog {
    /// Enter pressed: the dialog's key (it answers the dialog), so it must
    /// not also take a photo nor reach anything else.
    Answer,
    /// Enter let go: the shutter's half press ends without a photo, as a
    /// cancel does, so the next press focuses again instead of firing with
    /// the old focus.
    ReleaseShutter,
    /// Any other key: not the viewfinder's (its menu, help, AF and lens wait
    /// behind the dialog), but its usual handling, as outside the photo
    /// mode: a push-to-talk or movement key let go must still be heard.
    Usual,
}

/// What a key does for chat drawn over photo mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PhotoChatKey {
    /// The viewfinder and the usual shortcuts keep the key.
    Pass,
    /// Open or close the chat window. Not also a viewfinder key.
    Toggle,
    /// The chat field has the keyboard: the viewfinder's key waits
    /// (Enter sends the line, a letter or a digit types).
    Yield,
}

/// Chat over the full-frame photo view (the viewfinder or the strip).
///
/// `toggle_key` is the nearby-chat or conversations shortcut, or the
/// viewfinder's B when no shortcut of the viewer uses it. `plain_letter`
/// is that B: while the field is focused it types, it does not close the
/// window. `viewfinder_key` is the shutter, a viewfinder letter or a digit.
pub(super) fn photo_chat_key(
    photo_mode: bool,
    open: bool,
    field_focused: bool,
    toggle_key: bool,
    plain_letter: bool,
    viewfinder_key: bool,
) -> PhotoChatKey {
    if !photo_mode {
        return PhotoChatKey::Pass;
    }
    // A focused field keeps the shutter, the viewfinder's letters and B
    // (it types). A shortcut with a modifier still toggles, as the other
    // Ctrl shortcuts do while typing.
    if open && field_focused && (viewfinder_key || plain_letter) {
        return PhotoChatKey::Yield;
    }
    if toggle_key { PhotoChatKey::Toggle } else { PhotoChatKey::Pass }
}

/// The chat window is painted over photo mode. A capture that includes the
/// interface leaves it out, as `photo_ui` leaves out the photo window
/// (`capturing.interface`).
pub(super) fn photo_chat_drawn(open: bool, capture_includes_interface: bool) -> bool {
    open && !capture_includes_interface
}

/// Chat stays up only while photo mode does, and while its window was not
/// closed. Leaving photo mode or closing the window gives the viewfinder's
/// keys back.
pub(super) fn photo_chat_stays(photo_mode: bool, open: bool, window_closed: bool) -> bool {
    photo_mode && open && !window_closed
}

/// The viewfinder's own key, or None when it is not (`viewfinder_key`).
/// Enter is the shutter even when a shortcut uses it. Tab, F1 and the
/// digits too. The letters only when `bound` is false: a shortcut of the
/// viewer keeps the key. B is not one of them (chat, `photo_chat_key`).
pub(super) fn viewfinder_action(blocked: bool, bound: bool, code: KeyCode, letter: &str) -> Option<char> {
    if blocked {
        return None;
    }
    if matches!(code, KeyCode::Enter | KeyCode::NumpadEnter) {
        return Some('\n');
    }
    match code {
        KeyCode::Tab => Some('q'),
        KeyCode::F1 => Some('h'),
        KeyCode::Digit1 | KeyCode::Numpad1 => Some('1'),
        KeyCode::Digit2 | KeyCode::Numpad2 => Some('2'),
        KeyCode::Digit3 | KeyCode::Numpad3 => Some('3'),
        KeyCode::Digit4 | KeyCode::Numpad4 => Some('4'),
        KeyCode::Digit5 | KeyCode::Numpad5 => Some('5'),
        _ if !bound => letter
            .chars()
            .next()
            .filter(|c| matches!(c, 'q' | 'i' | 'n' | 'v' | 'g' | 'h' | 'l')),
        _ => None,
    }
}

/// `BehindDialog` for a key, or None when the viewfinder handles it as
/// usual (no viewfinder, or no dialog open over it).
pub(super) fn behind_dialog(viewfinder_on: bool, dialog_open: bool, shutter: bool, pressed: bool) -> Option<BehindDialog> {
    if !viewfinder_on || !dialog_open {
        return None;
    }
    Some(match (shutter, pressed) {
        (true, true) => BehindDialog::Answer,
        (true, false) => BehindDialog::ReleaseShutter,
        (false, _) => BehindDialog::Usual,
    })
}

impl App {
    /// The photo mode's keys while a dialog is open over it
    /// (`behind_dialog`), the shutter's release applied.
    pub(super) fn viewfinder_behind_dialog(&mut self, code: KeyCode, pressed: bool) -> Option<BehindDialog> {
        let dialog = self.egui_ctx.memory(|m| m.top_modal_layer()).is_some();
        let shutter = matches!(code, KeyCode::Enter | KeyCode::NumpadEnter);
        let behind = behind_dialog(self.viewfinder_on(), dialog, shutter, pressed);
        if behind == Some(BehindDialog::ReleaseShutter) {
            self.snapshots.vf.pressed = false;
        }
        behind
    }
}

#[cfg(test)]
mod photo_chat_tests {
    use super::{PhotoChatKey, photo_chat_drawn, photo_chat_key, photo_chat_stays};

    #[test]
    fn chat_toggles_in_photo_mode_and_yields_the_viewfinder_keys_while_typing() {
        // outside photo mode the keys stay what they are
        assert_eq!(photo_chat_key(false, true, true, true, true, true), PhotoChatKey::Pass);
        // closed: B, or the nearby-chat shortcut, opens the window
        assert_eq!(photo_chat_key(true, false, false, true, true, false), PhotoChatKey::Toggle);
        assert_eq!(photo_chat_key(true, false, false, true, false, false), PhotoChatKey::Toggle);
        // open, the field not focused: the shortcut still toggles, and the
        // shutter and the letters stay the viewfinder's
        assert_eq!(photo_chat_key(true, true, false, true, false, false), PhotoChatKey::Toggle);
        assert_eq!(photo_chat_key(true, true, false, false, false, true), PhotoChatKey::Pass);
        // focused: Enter, the letters and the digits type or send; B types;
        // the shortcut (Ctrl+H) still closes the window
        assert_eq!(photo_chat_key(true, true, true, false, false, true), PhotoChatKey::Yield);
        assert_eq!(photo_chat_key(true, true, true, true, true, false), PhotoChatKey::Yield);
        assert_eq!(photo_chat_key(true, true, true, true, false, false), PhotoChatKey::Toggle);
    }

    #[test]
    fn chat_is_left_out_of_a_capture_and_closes_with_photo_mode() {
        assert!(!photo_chat_drawn(false, false));
        assert!(photo_chat_drawn(true, false), "open chat is drawn over the live view");
        assert!(
            !photo_chat_drawn(true, true),
            "a capture that includes the interface leaves the window out"
        );
        assert!(photo_chat_stays(true, true, false));
        assert!(!photo_chat_stays(false, true, false), "leaving photo mode closes chat");
        assert!(!photo_chat_stays(true, true, true), "closing the window closes chat");
        assert!(!photo_chat_stays(true, false, false));
    }

    #[test]
    fn the_viewfinder_keeps_its_letters_and_b_is_free_for_chat() {
        use super::viewfinder_action;
        use winit::keyboard::KeyCode;
        assert_eq!(viewfinder_action(false, false, KeyCode::Enter, ""), Some('\n'));
        assert_eq!(viewfinder_action(false, false, KeyCode::KeyQ, "q"), Some('q'));
        assert_eq!(viewfinder_action(false, false, KeyCode::KeyH, "h"), Some('h'));
        assert_eq!(viewfinder_action(false, false, KeyCode::KeyI, "i"), Some('i'));
        assert_eq!(viewfinder_action(false, false, KeyCode::KeyG, "g"), Some('g'));
        assert_eq!(viewfinder_action(false, false, KeyCode::KeyN, "n"), Some('n'));
        assert_eq!(viewfinder_action(false, false, KeyCode::KeyV, "v"), Some('v'));
        assert_eq!(viewfinder_action(false, false, KeyCode::KeyL, "l"), Some('l'));
        assert_eq!(viewfinder_action(false, false, KeyCode::Digit3, "3"), Some('3'));
        // B is the chat toggle, not a viewfinder key, so the two do not collide
        assert_eq!(viewfinder_action(false, false, KeyCode::KeyB, "b"), None);
        // a shortcut of the viewer keeps a letter; Ctrl blocks the shutter
        assert_eq!(viewfinder_action(false, true, KeyCode::KeyQ, "q"), None);
        assert_eq!(viewfinder_action(true, false, KeyCode::Enter, ""), None);
    }
}

#[cfg(test)]
mod behind_dialog_tests {
    use super::{BehindDialog, behind_dialog};

    #[test]
    fn a_dialog_over_the_photo_mode_takes_enter_lets_the_shutter_go_and_leaves_other_keys_their_usual_handling() {
        // no dialog, or no photo mode: the viewfinder's own keys as usual
        for (on, dialog) in [(true, false), (false, true), (false, false)] {
            for shutter in [true, false] {
                for pressed in [true, false] {
                    assert_eq!(behind_dialog(on, dialog, shutter, pressed), None);
                }
            }
        }
        // a dialog over the photo mode: Enter answers it, no photo
        assert_eq!(behind_dialog(true, true, true, true), Some(BehindDialog::Answer));
        // Enter let go behind it: the half press ends, no photo
        assert_eq!(behind_dialog(true, true, true, false), Some(BehindDialog::ReleaseShutter));
        // any other key, pressed or let go (push to talk, movement): its
        // usual handling, only the viewfinder's own actions skipped
        assert_eq!(behind_dialog(true, true, false, true), Some(BehindDialog::Usual));
        assert_eq!(behind_dialog(true, true, false, false), Some(BehindDialog::Usual));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use glam::Vec3;

    #[test]
    fn outfit_square_viewfinder_preserves_the_ordinary_shot_and_tilt() {
        let origin = (256_000, 512_000);
        let mut agent = crate::agent::AgentState::default();
        let settings = crate::camera::CameraSettings::default();
        for free in [false, true] {
            let mut snapshots = super::super::snapshot::Snapshots::default();
            let mut camera = Camera::default();
            camera.roll = 20.0_f32.to_radians();
            camera.fov_y = 0.6;
            if free {
                camera.start_free(&mut agent, &settings);
            }
            snapshots.vf_remember_framing(false, Some(origin), &camera, agent.position);
            let saved = snapshots.vf_saved_framing(false).expect("ordinary shot");
            let (eye, at, roll) = (camera.position, camera.target, camera.roll);
            assert_eq!(saved.free, free);
            assert_eq!(saved.fov, 0.6);
            assert_eq!(snapshots.roll_kept, roll);

            // Close the ordinary shot, then frame an outfit with a different
            // eye, target and lens, as the outfit portrait session does.
            let mut photo_settings = crate::settings::Settings {
                camera: settings.clone(),
                photo_fov_before: Some(settings.fov),
                ..Default::default()
            };
            vf_close_framing(&mut camera, &mut photo_settings, &Default::default());
            assert_eq!(camera.roll, 0.0);
            assert!(photo_settings.photo_fov_before.is_none());
            camera.end_free(&settings);
            camera.position = Vec3::new(131.0, 128.0, 26.0);
            camera.target = Vec3::new(128.0, 128.0, 26.0);
            camera.fov_y = 0.9;
            assert!(snapshots.vf_saved_framing(true).is_none(), "the square keeps its own framing");
            assert_eq!(vf::tilt_back(false, camera.roll, snapshots.roll_kept), None);
            camera.roll = -0.25;
            snapshots.vf_remember_framing(true, Some(origin), &camera, agent.position);
            photo_settings.photo_fov_before = Some(settings.fov);
            vf_close_framing(&mut camera, &mut photo_settings, &Default::default());
            assert_eq!(camera.roll, 0.0);
            assert_eq!(snapshots.vf_saved_framing(false), Some(saved));
            assert_eq!(snapshots.roll_kept, roll);

            // The ordinary shot is still available with its original lens,
            // free-camera choice and orientation, even after moving the view.
            let restored = snapshots.vf_saved_framing(false).expect("saved framing");
            let open = vf::OpenView {
                locked: false,
                seat: None,
                owned: false,
            };
            assert_eq!(restored.restore(origin, agent.position, 64.0, open), Some((eye, at)));
            assert_eq!(vf::tilt_back(true, camera.roll, snapshots.roll_kept), Some(roll));

            // A new ordinary shot can replace it, including a level tilt.
            snapshots.vf_remember_framing(false, Some(origin), &camera, agent.position);
            let next = snapshots.vf_saved_framing(false).expect("new ordinary shot");
            assert_ne!(next, saved);
            assert!(!next.free);
            assert_eq!(next.fov, 0.9);
            assert_eq!(snapshots.roll_kept, 0.0);
        }
    }

    #[test]
    fn temporary_camera_owners_neither_restore_nor_replace_ordinary_framing() {
        let mut snapshots = super::super::snapshot::Snapshots::default();
        let mut camera = Camera::default();
        let origin = (256_000, 512_000);
        let avatar = Vec3::new(128.0, 128.0, 25.0);
        camera.position = avatar + Vec3::new(3.0, 0.0, 2.0);
        camera.target = avatar;
        camera.roll = 0.2;
        camera.fov_y = 0.7;
        snapshots.vf_remember_framing(
            vf::OpenView::current(&camera, false, false, &Default::default()).held(),
            Some(origin),
            &camera,
            avatar,
        );
        let saved = snapshots.vf_saved_framing(false).expect("ordinary shot");
        let roll = snapshots.roll_kept;

        let mut agent = crate::agent::AgentState::default();
        let settings = crate::camera::CameraSettings::default();
        for owner in 0..4 {
            let (scripted, director) = (owner == 2, owner == 3);
            if owner == 0 {
                // A sampled track is an owner even when Director is not playing.
                camera.set_track_view(Some(crate::camera::track::Pose::from_angles(avatar, 0.0, 0.0, 0.5, 0.9)));
            } else if owner == 1 {
                camera.start_flycam(&settings, false);
            }
            let open = vf::OpenView::current(&camera, scripted, director, &Default::default());
            assert!(open.held());
            assert!(saved.restore(origin, avatar, 64.0, open).is_none());
            // The owner has published a different pose and lens.
            camera.position = avatar + Vec3::new(10.0, 2.0, 5.0);
            camera.target = avatar;
            camera.fov_y = 0.9;
            camera.roll = 0.4;
            snapshots.vf_remember_framing(open.held(), Some(origin), &camera, avatar);
            snapshots.vf_set_roll(open.held(), &mut camera, -10.0);
            assert_eq!(snapshots.vf_saved_framing(false), Some(saved));
            assert_eq!(snapshots.roll_kept, roll);
            camera.set_track_view(None);
            camera.clear_flycam();
        }

        // A real ordinary free camera is still eligible after handback.
        camera.start_free(&mut agent, &settings);
        let open = vf::OpenView::current(&camera, false, false, &Default::default());
        assert!(!open.held());
        assert!(saved.restore(origin, avatar, 64.0, open).is_some());
        snapshots.vf_remember_framing(open.held(), Some(origin), &camera, avatar);
        assert!(snapshots.vf_saved_framing(false).expect("new ordinary shot").free);
    }

    #[test]
    fn viewfinder_framing_is_not_restored_or_recorded_in_avatar_studio() {
        let mut snapshots = super::super::snapshot::Snapshots::default();
        let mut camera = Camera::default();
        let origin = (256_000, 512_000);
        let avatar = Vec3::new(128.0, 128.0, 25.0);
        let mut agent = crate::agent::AgentState::default();
        agent.position = avatar;
        let settings = crate::camera::CameraSettings::default();
        let rlva = crate::world::rlva::Rlva::default();
        camera.position = avatar + Vec3::new(8.0, 2.0, 3.0);
        camera.target = avatar;
        camera.fov_y = 0.7;
        camera.roll = 0.2;
        snapshots.vf_remember_framing(false, Some(origin), &camera, avatar);
        let saved = snapshots.vf_saved_framing(false).expect("ordinary shot");
        let roll = snapshots.roll_kept;

        let mut studio = crate::avatar_studio::Studio::default();
        studio.enter(0.7, 1.8);
        let view = studio.view(avatar - Vec3::Z * 0.9, 1.5);
        let session = crate::avatar_studio::PhotoSession::enter(&mut camera, &agent, &settings, view);
        let open = vf::OpenView::current(&camera, false, studio.active, &rlva);
        assert!(open.held());
        assert!(saved.restore(origin, avatar, 64.0, open).is_none());
        snapshots.vf_remember_framing(open.held(), Some(origin), &camera, avatar);
        snapshots.vf_set_roll(open.held(), &mut camera, -10.0);
        assert_eq!(snapshots.vf_saved_framing(false), Some(saved));
        assert_eq!(snapshots.roll_kept, roll);
        session.restore(&mut camera, &mut agent);
        let ordinary = vf::OpenView::current(&camera, false, false, &rlva);
        assert!(saved.restore(origin, avatar, 64.0, ordinary).is_some());
        assert_eq!(camera.roll, roll);
    }

    #[test]
    fn viewfinder_framing_does_not_retain_an_rlva_forced_angle() {
        let mut snapshots = super::super::snapshot::Snapshots::default();
        let mut camera = Camera::default();
        let origin = (256_000, 512_000);
        let avatar = Vec3::new(128.0, 128.0, 25.0);
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent.position = avatar;
        let settings = crate::camera::CameraSettings {
            fov: 1.0,
            ..Default::default()
        };
        camera.position = avatar + Vec3::new(3.0, 0.0, 2.0);
        camera.target = avatar;
        camera.fov_y = 0.7;
        snapshots.vf_remember_framing(false, Some(origin), &camera, avatar);
        let saved = snapshots.vf_saved_framing(false).expect("ordinary shot");
        world.rlva.configure(true);
        let command = crate::world::rlva::Command::parse("setcam_fov:0.8=force").expect("force command");
        assert!(world.rlva.camera_force(uuid::Uuid::from_u128(1), &command));
        assert!(!world.rlva.camera_preset_locked(uuid::Uuid::nil()));
        let frame = crate::camera::FrameInput {
            dt: 1.0 / 60.0,
            now: std::time::Instant::now(),
            steering: false,
            build_mode: false,
            edit_tracking: None,
            eye_offset: None,
            eye_midpoint: None,
            follow_joint_offset: None,
            head_offset: None,
            draw_distance: 128.0,
            region_width: 256.0,
            aspect: 1.0,
        };
        camera.update(&mut world, &settings, &frame);
        assert!((camera.fov_y - 0.8).abs() < 1e-6);
        let open = vf::OpenView::current(&camera, false, false, &world.rlva);
        assert!(open.held());
        assert!(saved.restore(origin, avatar, 64.0, open).is_none());
        snapshots.vf_remember_framing(open.held(), Some(origin), &camera, avatar);
        assert_eq!(snapshots.vf_saved_framing(false), Some(saved));

        world.rlva.user_chose_fov();
        let open = vf::OpenView::current(&camera, false, false, &world.rlva);
        assert!(!open.held());
        let kept = snapshots.vf_saved_framing(false).expect("ordinary shot");
        assert_eq!(kept.fov, 0.7);
        assert!(kept.restore(origin, avatar, 64.0, open).is_some());
    }

    #[test]
    fn viewfinder_framing_does_not_restore_a_displaced_lens_when_a_force_arrives_before_close() {
        let mut camera = Camera::default();
        let mut settings = crate::settings::Settings {
            camera: crate::camera::CameraSettings {
                fov: 0.6,
                ..Default::default()
            },
            photo_fov_before: Some(1.0),
            ..Default::default()
        };
        camera.reset_photo_framing_lens(Some((1.0, 0.9)));
        let mut rlva = crate::world::rlva::Rlva::default();
        rlva.configure(true);
        let command = crate::world::rlva::Command::parse("setcam_fov:0.8=force").expect("force command");
        assert!(rlva.camera_force(uuid::Uuid::from_u128(1), &command));
        // No camera update between the arrival of the force and closure.
        assert!(vf_close_framing(&mut camera, &mut settings, &rlva));
        rlva.user_chose_fov();
        assert_eq!(settings.camera.fov, 1.0);
        assert!(camera.photo_framing_return_lens(1.0).is_none());
    }

    #[test]
    fn viewfinder_framing_logout_closes_panel_and_releases_lens_hold() {
        let mut camera = Camera::default();
        let mut settings = crate::settings::Settings {
            camera: crate::camera::CameraSettings {
                fov: 0.6,
                ..Default::default()
            },
            photo_fov_before: Some(1.0),
            ..Default::default()
        };
        let mut panel = true;
        vf_finish_session(&mut camera, &mut settings, &mut panel, &Default::default());
        assert!(!panel);
        assert!(settings.photo_fov_before.is_none());
        assert_eq!(settings.camera.fov, 1.0);
        settings.camera.fov = 0.9;
        assert_eq!(settings.to_saved_holding(None).camera.fov, 0.9);
    }

    #[test]
    fn tilt_input_is_kept_even_when_the_viewfinder_closes_before_the_next_frame() {
        let mut snapshots = super::super::snapshot::Snapshots::default();
        let mut camera = Camera::default();
        let origin = (256_000, 512_000);
        let avatar = Vec3::new(128.0, 128.0, 25.0);

        camera.roll = 20.0_f32.to_radians();
        snapshots.vf_remember_framing(false, Some(origin), &camera, avatar);
        let saved = snapshots.vf_saved_framing(false).expect("ordinary shot");
        let degrees = vf::step_roll(camera.roll.to_degrees(), 1);
        snapshots.vf_set_roll(false, &mut camera, degrees);
        let last_roll = camera.roll;
        assert_eq!(degrees, 21.0);
        // No vf_remember_framing call between this input and closing.
        vf_close_framing(&mut camera, &mut crate::settings::Settings::default(), &Default::default());
        assert_eq!(camera.roll, 0.0);
        assert_eq!(snapshots.vf_saved_framing(false), Some(saved));
        assert_eq!(vf::tilt_back(true, camera.roll, snapshots.roll_kept), Some(last_roll));

        // An outfit tilt input followed by an immediate close must not
        // replace the saved ordinary tilt.
        let degrees = vf::step_roll(camera.roll.to_degrees(), -1);
        snapshots.vf_set_roll(true, &mut camera, degrees);
        assert_eq!(camera.roll, (-1.0_f32).to_radians());
        vf_close_framing(&mut camera, &mut crate::settings::Settings::default(), &Default::default());
        assert_eq!(snapshots.vf_saved_framing(false), Some(saved));
        assert_eq!(vf::tilt_back(true, camera.roll, snapshots.roll_kept), Some(last_roll));

        // The pad's explicit zero must also be saved immediately.
        camera.roll = last_roll;
        snapshots.vf_set_roll(false, &mut camera, 0.0);
        vf_close_framing(&mut camera, &mut crate::settings::Settings::default(), &Default::default());
        assert_eq!(snapshots.roll_kept, 0.0);
        assert_eq!(vf::tilt_back(true, camera.roll, snapshots.roll_kept), None);
    }

    #[test]
    fn viewfinder_framing_keeps_the_rendered_lens_of_the_last_open_frame() {
        let mut snapshots = super::super::snapshot::Snapshots::default();
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent.position = Vec3::new(128.0, 128.0, 25.0);
        let mut camera = Camera::default();
        let normal = crate::camera::CameraSettings::default();
        let photo = crate::camera::CameraSettings {
            fov: normal.fov * 0.65,
            ..normal.clone()
        };
        let origin = Some((256_000, 512_000));
        let frame = crate::camera::FrameInput {
            dt: 1.0 / 60.0,
            now: std::time::Instant::now(),
            steering: false,
            build_mode: false,
            edit_tracking: None,
            eye_offset: None,
            eye_midpoint: None,
            follow_joint_offset: None,
            head_offset: None,
            draw_distance: 128.0,
            region_width: 256.0,
            aspect: 1.0,
        };
        camera.start_free(&mut world.agent, &normal);
        camera.update(&mut world, &normal, &frame);
        let mut photo_settings = crate::settings::Settings {
            camera: photo.clone(),
            photo_fov_before: Some(normal.fov),
            ..Default::default()
        };
        snapshots.vf_remember_framing(false, origin, &camera, world.agent.position);
        let previous = snapshots.vf_saved_framing(false).expect("ordinary shot").fov;
        // A lens shortcut changes the preference before the camera update.
        assert_ne!(previous, photo.fov);
        camera.update(&mut world, &photo, &frame);
        let displayed = camera.fov_y;
        assert!((displayed - photo.fov).abs() < 1e-6);
        snapshots.vf_remember_framing(false, origin, &camera, world.agent.position);
        // Close before another open frame can record the lens.
        assert!(vf_close_framing(&mut camera, &mut photo_settings, &Default::default()));
        assert_eq!(photo_settings.camera.fov, normal.fov);
        assert!(photo_settings.photo_fov_before.is_none());
        camera.update(&mut world, &normal, &frame);
        assert_eq!(snapshots.vf_saved_framing(false).expect("ordinary shot").fov, displayed);
        // The next square portrait may render a different lens but cannot
        // change the ordinary composition.
        snapshots.vf_remember_framing(true, origin, &camera, world.agent.position);
        assert_eq!(snapshots.vf_saved_framing(false).expect("ordinary shot").fov, displayed);
    }

    #[test]
    fn viewfinder_framing_saves_ordinary_preference_even_without_a_closing_frame() {
        let ordinary = crate::camera::CameraSettings::default().fov;
        let temporary = ordinary * 0.6;
        let mut settings = crate::settings::Settings {
            camera: crate::camera::CameraSettings {
                fov: temporary,
                ..Default::default()
            },
            photo_fov_before: Some(ordinary),
            ..Default::default()
        };

        // Settings::save and save_then both use this projection, including
        // the final write at shutdown without another viewfinder frame.
        let saved = settings.to_saved_holding(None);
        assert_eq!(saved.camera.fov, ordinary);
        assert!(saved.photo_fov_before.is_none());
        assert_eq!(settings.camera.fov, temporary);
        assert_eq!(settings.photo_fov_before, Some(ordinary));

        let mut camera = Camera::default();
        assert!(vf_close_framing(&mut camera, &mut settings, &Default::default()));
        assert_eq!(settings.camera.fov, ordinary);
        assert!(settings.photo_fov_before.is_none());
        // A later ordinary lens edit must persist normally.
        settings.camera.fov = ordinary * 0.9;
        assert_eq!(settings.to_saved_holding(None).camera.fov, settings.camera.fov);
    }

    /// AV-5096: the photo mode closed while the camera still travels to the
    /// kept shot: the shot stays the one composed, not the view on the way.
    #[test]
    fn closing_during_the_glide_keeps_the_shot_the_camera_goes_to() {
        let mut snapshots = super::super::snapshot::Snapshots::default();
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let avatar = Vec3::new(128.0, 128.0, 25.0);
        world.agent.position = avatar;
        let settings = crate::camera::CameraSettings::default();
        assert!(settings.smoothing > 0.0, "the glide is on by default");
        let origin = (256_000, 512_000);
        let mut camera = Camera::default();
        let run = |camera: &mut Camera, world: &mut crate::world::World, frames: u32| {
            for _ in 0..frames {
                let frame = crate::camera::FrameInput {
                    dt: 1.0 / 60.0,
                    now: std::time::Instant::now(),
                    steering: false,
                    build_mode: false,
                    edit_tracking: None,
                    eye_offset: None,
                    eye_midpoint: None,
                    follow_joint_offset: None,
                    head_offset: None,
                    draw_distance: 128.0,
                    region_width: 256.0,
                    aspect: 1.0,
                };
                camera.update(world, &settings, &frame);
            }
        };
        let kept_at = |snapshots: &super::super::snapshot::Snapshots| {
            let kept = snapshots.vf_saved_framing(false).expect("a kept shot");
            kept.back(origin, avatar, 64.0).expect("the avatar stayed")
        };
        run(&mut camera, &mut world, 300);

        // composed, the camera at rest: what is shown is what is kept
        let (eye, at) = (avatar + Vec3::new(5.0, 4.0, 3.0), avatar + Vec3::Z);
        camera.set_view(eye, at, &mut world.agent, &settings);
        run(&mut camera, &mut world, 300);
        snapshots.vf_remember_framing(false, Some(origin), &camera, avatar);
        let (kept_eye, kept_target) = kept_at(&snapshots);
        assert!(kept_eye.distance(camera.position) < 1e-3 && kept_target.distance(camera.target) < 1e-3);
        assert!(kept_eye.distance(eye) < 0.01 && kept_target.distance(at) < 0.01);

        // the normal camera back behind the avatar, then the shot taken back
        // and the photo mode closed a few frames later
        camera.handle_reset_view(&mut world.agent, &settings);
        run(&mut camera, &mut world, 300);
        camera.set_view(kept_eye, kept_target, &mut world.agent, &settings);
        for _ in 0..4 {
            run(&mut camera, &mut world, 1);
            snapshots.vf_remember_framing(false, Some(origin), &camera, avatar);
        }
        assert!(camera.position.distance(eye) > 0.5, "the camera is there already");
        let (kept_eye, kept_target) = kept_at(&snapshots);
        assert!(
            kept_eye.distance(eye) < 0.01 && kept_target.distance(at) < 0.01,
            "kept {kept_eye:?} looking at {kept_target:?}, not {eye:?} looking at {at:?}"
        );

        // another view chosen on the way is the one kept
        let other = avatar + Vec3::new(-4.0, 6.0, 2.0);
        camera.set_view(other, at, &mut world.agent, &settings);
        run(&mut camera, &mut world, 4);
        snapshots.vf_remember_framing(false, Some(origin), &camera, avatar);
        assert!(kept_at(&snapshots).0.distance(other) < 0.01);

        // the free camera has no glide: where it is
        camera.start_free(&mut world.agent, &settings);
        let flown = avatar + Vec3::new(1.0, -7.0, 4.0);
        *camera.free_mut().expect("the free camera") = crate::camera::FreeCamera::from_view(flown, at);
        run(&mut camera, &mut world, 1);
        snapshots.vf_remember_framing(false, Some(origin), &camera, avatar);
        assert!(kept_at(&snapshots).0.distance(flown) < 0.01);
    }

    #[test]
    fn outfit_square_viewfinder_does_not_create_an_ordinary_shot() {
        let mut snapshots = super::super::snapshot::Snapshots::default();
        let mut camera = Camera::default();
        camera.roll = 0.25;
        snapshots.vf_remember_framing(true, Some((256_000, 512_000)), &camera, Vec3::new(128.0, 128.0, 25.0));
        vf_close_framing(&mut camera, &mut crate::settings::Settings::default(), &Default::default());
        assert!(snapshots.vf_saved_framing(false).is_none());
        assert_eq!(snapshots.roll_kept, 0.0);
        assert_eq!(camera.roll, 0.0);
    }
}
