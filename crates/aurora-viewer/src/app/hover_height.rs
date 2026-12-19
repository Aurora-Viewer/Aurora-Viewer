use super::App;
use crate::world::hover_height::Posture;

impl App {
    pub(super) fn update_hover_height(&mut self) {
        if self.demo
            && let Ok(mode) = std::env::var("AURORA_DEMO_GROUND_SIT")
        {
            if self.frame_count == 600 {
                // Left to Preferences afterwards, to compare both ways.
                self.settings.ground_avatar_feet = true;
                self.settings.ground_sit_height = crate::demo::ground_sit::correction(&mode);
                self.panels.chat = false;
                self.panels.people = false;
                self.panels.perf = false;
            }
            if self.frame_count == 700 {
                // A side view of the settled sit, after the sit's own camera.
                self.camera
                    .demo_orbit(std::f32::consts::FRAC_PI_2, 0.3, Some(3.5), &self.settings.camera);
            }
            crate::demo::ground_sit::tick(&mut self.world, &mut self.scene, self.frame_count, &mode);
        }
        if self.demo {
            if let Ok(mode) = std::env::var("AURORA_DEMO_GROUNDING") {
                crate::demo::grounding::tick(&mut self.world, &mut self.scene, self.frame_count, &mode);
                if mode.contains("-transition") {
                    match self.frame_count {
                        660 | 720 => self.settings.ground_avatar_feet = mode.contains("-legacy"),
                        666 | 750 => self.settings.ground_avatar_feet = !mode.contains("-legacy"),
                        _ => {}
                    }
                }
                if self.frame_count == 600 {
                    self.settings.ground_avatar_feet = !mode.ends_with("-off") && !mode.contains("-legacy");
                    self.settings.ground_feet_while_moving = mode.contains("-moving");
                    self.settings.ground_feet_max_height = crate::settings::DEFAULT_GROUND_FEET_HEIGHT;
                    self.panels.chat = false;
                    self.panels.people = false;
                    self.panels.perf = false;
                    let yaw = if mode.contains("-front") { std::f32::consts::PI } else { 1.0 };
                    self.camera.demo_orbit(yaw, 0.45, Some(5.0), &self.settings.camera);
                }
                if mode.contains("-range") && self.frame_count == 900 {
                    self.settings.ground_feet_max_height = 1.0;
                }
            }
            let mode = std::env::var("AURORA_DEMO_HOVER_HEIGHT").ok();
            if let Some(region) = self.world.main_region.and_then(|handle| self.world.regions.get_mut(&handle)) {
                region.avatar_hover_height = mode.as_deref() != Some("unsupported");
                // Demo commands are intercepted by App::send, never HTTP.
                if !region.caps.contains_key("AgentPreferences") {
                    std::sync::Arc::make_mut(&mut region.caps).insert("AgentPreferences".into(), String::new());
                }
            }
            if let Some(mode) = mode.as_deref() {
                crate::demo::auto_hover::tick(&mut self.world, &mut self.scene, self.frame_count, mode);
                if self.frame_count == 600 {
                    self.hover_height_ui.open = true;
                    self.panels.chat = false;
                    self.panels.people = false;
                    self.panels.perf = false;
                    self.settings.camera.hover_affects_camera = mode == "camera";
                    if mode.starts_with("auto-") {
                        self.settings.auto_hover_height = mode != "auto-static-off";
                        self.settings.auto_hover_offset = 0.0;
                        // Frame the feet after login has reset the camera.
                        self.camera.demo_orbit(0.0, 0.3, Some(5.0), &self.settings.camera);
                    }
                    if let Ok(value) = mode.parse::<f32>() {
                        self.world.hover_height.preview(value);
                        self.world.hover_height.commit();
                    }
                }
                if mode == "auto-offset" {
                    match self.frame_count {
                        700 => self.settings.auto_hover_offset = 0.05,
                        860 => self.settings.auto_hover_offset = -0.03,
                        _ => {}
                    }
                }
                if mode == "auto-state" {
                    match self.frame_count {
                        700 | 840 => {
                            self.settings.auto_hover_height = false;
                            self.world.hover_height.preview(0.0);
                            self.world.hover_height.commit();
                        }
                        740 | 880 => self.settings.auto_hover_height = true,
                        _ => {}
                    }
                }
                if matches!(mode, "auto-ik" | "auto-ik-moving" | "auto-ik-others") {
                    if self.frame_count == 600 {
                        self.settings.ground_avatar_feet = true;
                        self.settings.ground_feet_while_moving = mode == "auto-ik-moving";
                        if mode == "auto-ik-others" {
                            self.hover_height_ui.open = false;
                            self.settings
                                .render_exceptions
                                .retain(|(id, _)| id != &crate::demo::DEMO_LOUP.to_string());
                            self.settings.render_exceptions.push((crate::demo::DEMO_LOUP.to_string(), 2));
                            self.camera.demo_orbit(1.0, 0.25, Some(6.0), &self.settings.camera);
                        }
                    }
                    if mode == "auto-ik-others" {
                        match self.frame_count {
                            660 | 840 => self.settings.ground_avatar_feet = false,
                            720 => self.settings.ground_avatar_feet = true,
                            _ => {}
                        }
                    }
                    match self.frame_count {
                        720 => self.settings.auto_hover_height = false,
                        840 => self.settings.auto_hover_height = true,
                        _ => {}
                    }
                }
                if matches!(mode, "auto-ik-perf" | "auto-ik-perf-off" | "auto-ik-budget") && self.frame_count == 600 {
                    self.settings.ground_avatar_feet = mode != "auto-ik-perf-off";
                    self.settings.ground_feet_while_moving = true;
                    self.settings.ground_feet_max_height = crate::settings::DEFAULT_GROUND_FEET_HEIGHT;
                    self.settings.auto_hover_height = false;
                    self.settings.max_avatars = 100;
                    self.settings.max_complexity = 0;
                    self.settings.complexity_mode = 0;
                    self.hover_height_ui.open = false;
                    if mode == "auto-ik-budget" {
                        self.settings.ground_feet_max_avatars = crate::settings::DEFAULT_GROUND_FEET_AVATARS;
                    }
                    let origin = self.world.agent.position;
                    let residents: Vec<_> = self
                        .world
                        .objects
                        .avatars()
                        .filter(|(_, avatar)| {
                            avatar.key.local_id >= 100_000
                                && avatar.key.local_id < 125_600
                                && (avatar.key.local_id - 100_000).is_multiple_of(64)
                        })
                        .map(|(index, avatar)| (index, (avatar.key.local_id - 100_000) / 64))
                        .collect();
                    for (index, serial) in residents {
                        let angle = serial as f32 * 2.399_963_1;
                        let radius = 5.0 + (serial % 8) as f32 * 1.5;
                        let position = origin + glam::Vec3::new(angle.cos() * radius, angle.sin() * radius, 0.0);
                        let floor = crate::demo::floor_at(position.x, position.y);
                        if let Some(avatar) = self.world.objects.get_mut(index) {
                            avatar.position = position.with_z(floor + 0.84);
                            avatar.foot_plane = Some(glam::Vec4::new(0.0, 0.0, 1.0, floor + 0.05));
                        }
                    }
                    self.camera.set_view(
                        origin + glam::Vec3::new(-6.0, -2.0, 6.0),
                        origin + glam::Vec3::new(12.0, 2.0, 0.0),
                        &mut self.world.agent,
                        &self.settings.camera,
                    );
                    log::info!(
                        "foot IK benchmark ready: mode={mode} crowd={}",
                        crate::demo::crowd_count().unwrap_or(0)
                    );
                }
                if mode == "auto-ik-budget" {
                    match self.frame_count {
                        900 => self.settings.ground_feet_max_avatars = 0,
                        1100 => self.settings.ground_feet_max_avatars = 12,
                        1300 => self.settings.ground_feet_max_avatars = crate::settings::DEFAULT_GROUND_FEET_AVATARS,
                        _ => {}
                    }
                }
                // A separate ground height, then the sit shortcut: the avatar
                // floats 0.5 m above its ground pose, and stands back at 0.
                if mode == "sit-ground" {
                    match self.frame_count {
                        600 => {
                            self.world.hover_height.set_separate(Posture::OnGround, true);
                            self.world.hover_height.preview_seated(Posture::OnGround, 0.5);
                            self.world.hover_height.commit_seated(Posture::OnGround);
                            self.camera.demo_orbit(1.0, 0.3, Some(5.0), &self.settings.camera);
                        }
                        660 | 900 => self.sit_stand_shortcut(),
                        _ => {}
                    }
                }
                // An own crouching height of -0.3 m, then the real crouch key:
                // held from 660 to 900 (tapped twice with the crouch toggle).
                if mode == "crouch" {
                    let key = crate::keybinds::Input::key(winit::keyboard::KeyCode::PageDown);
                    let toggle = self.settings.crouch_toggle;
                    match self.frame_count {
                        600 => {
                            self.world.hover_height.set_separate(Posture::Crouching, true);
                            self.world.hover_height.preview_seated(Posture::Crouching, -0.3);
                            self.world.hover_height.commit_seated(Posture::Crouching);
                            self.camera.demo_orbit(1.0, 0.3, Some(5.0), &self.settings.camera);
                        }
                        660 | 900 => {
                            if !toggle && self.frame_count == 900 {
                                self.down.remove(&key);
                            } else {
                                self.down.insert(key);
                            }
                        }
                        662 | 902 if toggle => {
                            self.down.remove(&key);
                        }
                        _ => {}
                    }
                }
                if matches!(mode, "cycle" | "camera") {
                    match self.frame_count {
                        720 => self.world.hover_height.preview(0.4),
                        780 => self.world.hover_height.commit(),
                        960 => {
                            self.world.hover_height.preview(0.0);
                            self.world.hover_height.commit();
                        }
                        _ => {}
                    }
                }
            }
        }
        let crouch_sent = std::mem::take(&mut self.crouch_sent);
        self.world.hover_height.set_crouch_glide(self.settings.crouch_hover_glide);
        let agent = &self.world.agent;
        let walking = !agent.flying && self.movement_runtime.state == crate::movement::State::Ground;
        let airborne = self.world.animations.get(&self.world.agent_id).is_some_and(|playing| {
            playing.iter().any(|a| {
                matches!(
                    crate::ao::State::from_motion(a.id),
                    Some(crate::ao::State::Falling | crate::ao::State::Jumping | crate::ao::State::PreJumping)
                )
            })
        });
        // Without its own height a crouch is no posture: nothing to glide,
        // send or show (the window stays on its tab).
        let crouching = self.world.hover_height.seated(Posture::Crouching).separate
            && crate::world::hover_height::crouching(crouch_sent, walking, airborne, self.world.script_controls.down_grabbed());
        self.world
            .hover_height
            .set_posture(Posture::of(agent.ground_sit, agent.seated, crouching));
        // Automatic ground hover: a completed ground-sit solve joins the
        // on-ground height that is sent, so every viewer sees the sit on
        // the ground; the next solve then measures from there.
        if let Some((solve, change)) = self.scene.own_ground_sit_solution(&self.world) {
            let limit = crate::settings::ground_sit_limit(self.settings.ground_sit_max_height);
            self.world.hover_height.apply_ground_solve(solve, change, limit);
        }
        let region = self.world.hover_height_target();
        if let Some(command) = self.world.hover_height.next_update(region) {
            self.send(command);
        }
    }
}
