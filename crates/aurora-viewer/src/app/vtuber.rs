//! VTuber mode in the frame (`crate::vtuber`): the window, the trackers'
//! pose laid on our avatar in Avatar Studio, the studio's framing and its
//! key-colour background; or, in the world, the tracked joints laid over
//! what our avatar is doing there.

use super::App;
use crate::{
    ik_edit::poser::SubjectPose,
    theme::Palette,
    vtuber::{EyeSource, Place, ui::Action},
};
use std::sync::Arc;

impl App {
    /// With the other pose layers, each frame.
    pub(super) fn vtuber_pose(&mut self, dt: f32) {
        self.vtuber_demo();
        self.scene.tracked = None;
        if !self.panels.vtuber {
            // the window closed: the webcam and the microphone are let go
            self.vtuber.close();
            return;
        }
        let in_world = self.vtuber.asked_place(&self.settings.vtuber) == Place::World;
        if !in_world && !self.panels.avatar_studio && !self.avatar_studio.active {
            // the studio closed: the tracking ends with it, but the window can
            // still teach the voice
            self.vtuber.camera_out.stop();
            if self.vtuber.running() {
                self.vtuber.stop();
            }
            return;
        }
        if !self.vtuber.running() && self.avatar_studio.active && self.vtuber_camera_on() {
            // the camera alone: framed as the tracking would
            self.vtuber_frame();
        }
        if !self.vtuber.running() || !(self.avatar_studio.active || in_world) {
            return;
        }
        if self.avatar_studio.active && self.avatar_studio.animation_editor {
            // the editor poses the avatar; the tracking gives way to it
            self.vtuber.stop();
            return;
        }
        let mut settings = self.settings.vtuber.clone();
        if let Some(eyes) = self.vtuber.demo_eyes {
            settings.eyes = eyes;
        }
        let camera = (settings.eyes == EyeSource::Viewer)
            .then(|| self.vtuber_gaze(std::time::Instant::now()))
            .flatten();
        if !self.vtuber.update(&settings, camera, dt) {
            return;
        }
        if !self.avatar_studio.active {
            // (mouselook's view stands in the head: it stays steady)
            if self.in_world() && !self.camera.first_person_view() {
                self.scene.tracked = Some(self.vtuber.layer(&self.world.avatar_lib.rig));
            }
            return;
        }
        let id = self.world.agent_id;
        self.vtuber_frame();
        if self.vtuber.base.is_none() {
            // the avatar's shape, read while it is drawn without our layer
            if self.vtuber.base_wait > 0 {
                self.vtuber.base_wait -= 1;
            } else if let Some(frame) = crate::ik_edit::Frame::subject(&self.world, id) {
                self.vtuber.base = SubjectPose::capture(&self.world.avatar_lib.rig, &frame).map(Arc::new);
            }
            return;
        }
        if let Some(pose) = self.vtuber.pose(&self.world.avatar_lib.rig) {
            self.scene.poser.insert(id, pose);
        }
    }

    /// The studio's camera on the framing chosen, once per choice: the user's
    /// own orbit and zoom stay after it.
    fn vtuber_frame(&mut self) {
        let framing = self.settings.vtuber.framing;
        if self.vtuber.framed == Some(framing) {
            return;
        }
        let now = std::time::Instant::now();
        if let Some(head) = self.scene.joint_world(&self.world, &self.world.agent_id, "mHead", now) {
            self.avatar_studio.frame_vtuber(head.z - self.studio_floor_z(), framing);
            self.vtuber.framed = Some(framing);
        }
    }

    /// The camera that shows our avatar, from its eyes and in its own axes:
    /// the studio's, or in the world the one for OBS, else the viewer's.
    fn vtuber_gaze(&self, now: std::time::Instant) -> Option<glam::Vec3> {
        let camera = if self.avatar_studio.active {
            self.studio_view(1.0)?.eye
        } else {
            self.vtuber
                .world_camera_eye
                .filter(|_| self.vtuber_camera_on())
                .unwrap_or(self.camera.position)
        };
        self.scene.own_eyes_to(&self.world, camera, now)
    }

    /// The tracking poses the avatar: the studio keeps it animated, not in
    /// its T or A pose.
    pub(super) fn vtuber_tracking(&self) -> bool {
        self.panels.vtuber && self.vtuber.running()
    }

    /// The studio's flat background colour while the window is open (linear
    /// RGB), in place of its stage.
    pub(super) fn vtuber_key(&self) -> Option<[f32; 3]> {
        if !self.panels.vtuber || !self.avatar_studio.active {
            return None;
        }
        self.settings.vtuber.background.key().map(crate::director::linear)
    }

    pub(super) fn show_vtuber(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.panels.vtuber {
            // closed here, from the toolbar or a menu: the next opening brings
            // the studio again
            self.vtuber_studio_asked = false;
            return;
        }
        let in_world = self.vtuber.asked_place(&self.settings.vtuber) == Place::World;
        // opened from the toolbar or a menu: the studio comes with it
        if !in_world && !self.panels.avatar_studio && !self.avatar_studio.active && !self.vtuber.running() && !self.vtuber_studio_asked {
            self.panels.avatar_studio = true;
        }
        self.vtuber_studio_asked = true;
        self.vtuber.place = if in_world && !self.panels.avatar_studio && !self.avatar_studio.active {
            Place::World
        } else {
            Place::Studio
        };
        let before = self.settings.vtuber.clone();
        let mut open = self.panels.vtuber;
        let microphone = self.settings.audio.input_device.clone();
        // either slot brings the interface back
        let restore_keys = self
            .settings
            .keybinds
            .get(crate::keybinds::Action::ToggleUiFeature)
            .iter()
            .flatten()
            .next()
            .map(|b| b.label());
        let actions = crate::vtuber::ui::show(
            &mut self.vtuber,
            &mut self.settings.vtuber,
            &microphone,
            restore_keys.as_deref(),
            ctx,
            p,
            &mut open,
        );
        if !open {
            self.panels.vtuber = false;
            self.vtuber_studio_asked = false;
        }
        for action in actions {
            match action {
                Action::Start => {
                    self.vtuber_open_studio();
                    self.vtuber_close_animation_editor();
                    self.vtuber.start(&self.settings.vtuber, &self.settings.audio.input_device);
                }
                Action::Stop => self.vtuber.stop(),
                Action::Restart => {
                    self.vtuber.stop();
                    self.vtuber_close_animation_editor();
                    self.vtuber.start(&self.settings.vtuber, &self.settings.audio.input_device);
                }
                Action::Voice => self.vtuber.open_voice(&self.settings.vtuber, &self.settings.audio.input_device),
                Action::Recenter => self.vtuber.recenter(),
                Action::Reframe => {
                    self.vtuber.framed = None;
                    // (seen at once, with nothing tracked yet too)
                    if self.avatar_studio.active && !self.avatar_studio.animation_editor {
                        self.vtuber_frame();
                    }
                }
                Action::HideInterface => self.interface.ui_off = true,
                Action::Place(place) => {
                    self.vtuber.demo_place = None;
                    self.settings.vtuber.place = place;
                    self.vtuber.world_camera.cut();
                    self.vtuber_close_animation_editor();
                    self.panels.avatar_studio = place == Place::Studio;
                }
                Action::StartCamera => {
                    self.vtuber_open_studio();
                    self.vtuber.camera_out.start();
                }
                Action::StopCamera => self.vtuber.camera_out.stop(),
            }
        }
        // (a slider being dragged is saved once let go, when nothing changes
        // any more)
        self.vtuber.unsaved |= self.settings.vtuber != before;
        if self.vtuber.unsaved && (!open || !ctx.input(|i| i.pointer.any_down())) {
            self.vtuber.unsaved = false;
            self.settings.save();
        }
    }

    /// The camera for OBS is on: its pictures are drawn, whatever window is
    /// in front.
    pub(super) fn vtuber_camera_on(&self) -> bool {
        self.panels.vtuber
            && (self.avatar_studio.active || self.vtuber.asked_place(&self.settings.vtuber) == Place::World)
            && self.vtuber.camera_out.wanted()
    }

    /// The tracking and the camera start in the studio, unless the world was
    /// chosen.
    fn vtuber_open_studio(&mut self) {
        if self.vtuber.asked_place(&self.settings.vtuber) == Place::Studio {
            self.panels.avatar_studio = true;
        }
    }

    /// The studio's shot at the size sent to OBS, for the second camera's
    /// renderer: what the window shows, without the interface. In the world,
    /// a shot of our avatar from its front, with what is around it.
    pub(super) fn vtuber_camera_job(&mut self, now: std::time::Instant, dt: f32) -> Option<aurora_render::second_view::SecondViewJob> {
        if !self.vtuber_camera_on() || !self.in_world() || self.scene_paused() {
            return None;
        }
        if !self.avatar_studio.active {
            return self.vtuber_world_camera_job(now, dt);
        }
        let (size, read_back) = self.vtuber.camera_out.frame(self.settings.vtuber.camera_size, now)?;
        let view = self.studio_view(size[0] as f32 / size[1] as f32)?;
        Some(aurora_render::second_view::SecondViewJob {
            view: view.view,
            proj: view.proj,
            eye: view.eye,
            // (the projection's own: the photo window's shot has another)
            fov_y: 2.0 * (1.0 / view.proj.y_axis.y).atan(),
            size,
            fall_seen: self.fall_seen_at(view.eye),
            read_back,
        })
    }

    fn vtuber_world_camera_job(&mut self, now: std::time::Instant, dt: f32) -> Option<aurora_render::second_view::SecondViewJob> {
        // (a second view of the world: what stops the second camera stops it)
        if self.world.rlva.second_camera_blocked() || self.camera.first_person_view() {
            self.vtuber.world_camera.cut();
            self.vtuber.world_camera_eye = None;
            return None;
        }
        let subject = self.second_camera_subject(now)?;
        let settings = &self.settings.vtuber;
        let [width, height] = settings.camera_size.pixels();
        let aspect = width as f32 / height as f32;
        // followed on every frame, sent at the camera's own rate
        let wanted = crate::vtuber::world_shot(&subject, settings.framing, aspect);
        let shot = self.vtuber.world_camera.follow_shot(wanted, dt);
        self.vtuber.world_camera_eye = Some(shot.eye);
        let (size, read_back) = self.vtuber.camera_out.frame(settings.camera_size, now)?;
        Some(aurora_render::second_view::SecondViewJob {
            view: shot.view(),
            proj: shot.proj(aspect),
            eye: shot.eye,
            fov_y: shot.fov_y,
            size,
            fall_seen: self.fall_seen_at(shot.eye),
            read_back,
        })
    }

    /// The pictures the renderer read back, on to OBS.
    pub(super) fn vtuber_camera_pictures(&self, pictures: Vec<aurora_render::FilmFrame>) {
        for pixels in pictures.into_iter().filter_map(|p| p.pixels) {
            self.vtuber.camera_out.send(pixels);
        }
    }

    /// The tracking takes the avatar over from the Studio's animation
    /// editor: the editor closes, its animation kept, as its own button
    /// closes it.
    fn vtuber_close_animation_editor(&mut self) {
        if self.avatar_studio.animation_editor {
            self.avatar_studio.animation_editor = false;
            self.ik_editor.close_animation_editor_from_studio();
        }
    }

    /// AURORA_DEMO_VTUBER=<video file>: the window opens with Avatar
    /// Studio, the video plays as the webcam, and the tracking starts.
    fn vtuber_demo(&mut self) {
        if !self.demo {
            return;
        }
        let Some(video) = std::env::var_os("AURORA_DEMO_VTUBER") else {
            return;
        };
        if self.frame_count == 600 {
            self.vtuber.video = Some(video.into());
            self.vtuber.demo_source = match std::env::var("AURORA_DEMO_VTUBER_SOURCE").as_deref() {
                Ok("vmc") => Some(crate::vtuber::TrackingSource::Vmc),
                _ => None,
            };
            self.panels.vtuber = true;
            if std::env::var("AURORA_DEMO_VTUBER_PLACE").as_deref() == Ok("world") {
                self.vtuber.demo_place = Some(Place::World);
            } else {
                self.panels.avatar_studio = true;
            }
            let page = std::env::var("AURORA_DEMO_VTUBER_PAGE");
            self.vtuber.demo_section = match page.as_deref() {
                Ok("head") => Some(0),
                Ok("body") => Some(1),
                Ok("misc") => Some(2),
                _ => None,
            };
            self.vtuber.page = match page.as_deref() {
                Ok("tracking" | "head" | "body" | "misc") => crate::vtuber::ui::Page::Tracking,
                Ok("stream") => crate::vtuber::ui::Page::Stream,
                _ => crate::vtuber::ui::Page::Camera,
            };
            if std::env::var("AURORA_DEMO_VTUBER_EYES").as_deref() == Ok("viewer") {
                self.vtuber.demo_eyes = Some(EyeSource::Viewer);
            }
            if std::env::var_os("AURORA_DEMO_VTUBER_CAMERA").is_some() {
                self.vtuber.camera_out.start();
            }
            log::info!("vtuber demo: window and studio opened");
        }
        if self.frame_count == 760 && !self.vtuber.running() {
            self.vtuber.start(&self.settings.vtuber, &self.settings.audio.input_device);
        }
    }
}
