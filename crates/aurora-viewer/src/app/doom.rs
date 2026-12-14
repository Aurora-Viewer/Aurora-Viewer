//! DOOM in the app (`crate::doom`): who has the keys and the mouse.
//!
//! While the game plays, every key and button is its own and the avatar
//! stands still; the cursor is hidden and held, as for a camera drag
//! (cursor_hold.rs). Escape always gives the controls back, whatever the
//! game shows. So does anything that takes the user elsewhere: the window
//! losing the focus, a text field, a teleport, the exit question, a headset.
//!
//! Tab goes from the marine's eyes to the table and back: the level as a
//! model on the ground (doom/table.rs), played from above.

use super::App;
use crate::ui::doom::Choice;
use glam::Vec3;
use std::time::{Duration, Instant};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

/// `AURORA_DEMO_DOOM` (demo only), for the screenshots: `play` starts a new
/// game, `pause` gives the controls back a few seconds later, `files` opens
/// the window of the game files, `table` plays from above, and `diorama`
/// does too, then gives the controls back: the model seen by the avatar.
#[derive(Clone, Copy, PartialEq)]
enum Scenario {
    Play,
    Pause,
    Files,
    Table,
    Diorama,
}

fn scenario() -> Option<Scenario> {
    match std::env::var("AURORA_DEMO_DOOM").ok()?.as_str() {
        "play" => Some(Scenario::Play),
        "pause" => Some(Scenario::Pause),
        "files" => Some(Scenario::Files),
        "table" => Some(Scenario::Table),
        "diorama" => Some(Scenario::Diorama),
        _ => None,
    }
}

/// The frames of the demo the scenario begins and pauses at.
const DEMO_FROM: u64 = 300;
const DEMO_PAUSE: u64 = 500;

/// Time the viewer's window has to get the focus when the game begins.
const FOCUS: Duration = Duration::from_secs(1);

/// How far the table can be placed with the mouse (m), and how much a notch
/// of the wheel turns it (radians).
const PLACE_REACH: f32 = 64.0;
const PLACE_TURN: f32 = std::f32::consts::PI / 12.0;

/// The notches of the wheel, or what a touchpad's scroll is worth.
fn wheel_steps(delta: &MouseScrollDelta) -> f32 {
    match delta {
        MouseScrollDelta::LineDelta(_, y) => *y,
        MouseScrollDelta::PixelDelta(at) => at.y as f32 / 60.0,
    }
}

impl App {
    /// The toolbar's DOOM button: the game takes the controls, started first
    /// if it has to be; without a game file, its window asks for one.
    pub(super) fn toggle_doom(&mut self) {
        self.doom.wake();
        if self.doom.playing() {
            self.doom.pause();
            return;
        }
        if !self.ready_doom() {
            return;
        }
        self.doom.window = false;
        // (its window may be one of the system's own, outside the viewer's)
        if !self.focused
            && let Some(g) = &self.gfx
        {
            g.window.focus_window();
        }
        // the avatar stands still, also one that walks by itself
        self.stop_autopilot(true);
        self.doom.table.stop_placing(true);
        if self.doom.table.above && self.doom.table.place.is_none() {
            self.put_doom_table();
        }
        super::release_world_keyboard(&self.egui_ctx, &mut self.chat_ui, MouseButton::Left);
        egui::Popup::close_all(&self.egui_ctx);
        // a key held now is let go in the game, not in the world
        self.down.clear();
        self.doom.play();
    }

    /// The game runs, started now if it has to be; its window says why it
    /// does not.
    fn ready_doom(&mut self) -> bool {
        let ready = self.in_world() && (self.doom.running() || self.start_doom());
        if !ready {
            self.doom.window = true;
        }
        ready
    }

    fn start_doom(&mut self) -> bool {
        let sink = self
            .audio_engine
            .as_ref()
            .map_or_else(aurora_audio::PcmSink::null, |e| e.game_sink(aurora_audio::Channel::Media));
        self.doom.start(sink, &self.egui_ctx)
    }

    /// What its button's menu or its window asked.
    pub(super) fn doom_choice(&mut self, choice: Choice) {
        self.doom.wake();
        match choice {
            Choice::Look => {}
            Choice::Play => {
                if !self.doom.playing() {
                    self.toggle_doom();
                }
            }
            Choice::NewGame(skill) => {
                if self.ready_doom() {
                    self.doom.new_game(skill);
                    self.doom_choice(Choice::Play);
                }
            }
            Choice::Load(slot) => {
                if self.ready_doom() {
                    self.doom.load(slot);
                    self.doom_choice(Choice::Play);
                }
            }
            Choice::Save(slot) => self.doom.save(slot),
            Choice::End => self.doom.end(),
            Choice::Files => self.doom.window = true,
            Choice::PlayFile(name) => {
                // (a file added meanwhile is chosen already, and does not run)
                if !self.doom.runs(&name) {
                    self.doom.end();
                }
                self.doom.files.choose(&name);
                self.doom_choice(Choice::Play);
            }
            Choice::Download => self.doom.files.download(self.net.runtime()),
            Choice::StopDownload => self.doom.files.stop_download(),
            Choice::ChooseFile => self.doom.files.choose_file(),
            Choice::View { above } => {
                self.doom.table.above = above;
                if above && self.doom.table.place.is_none() {
                    self.put_doom_table();
                }
                self.doom_choice(Choice::Play);
            }
            Choice::PutTable => self.put_doom_table(),
            Choice::PlaceTable => {
                self.doom.pause();
                self.doom.table.start_placing();
            }
            Choice::TableSize(size) => self.doom.table.resize(size),
            Choice::RemoveTable => self.doom.table.remove(),
        }
    }

    /// The table on the ground ahead of the avatar, its level's south on
    /// their side.
    fn put_doom_table(&mut self) {
        let agent = &self.world.agent;
        let heading = agent.yaw;
        let ahead = Vec3::new(heading.cos(), heading.sin(), 0.0);
        let spot = agent.position + ahead * (self.doom.table.size() * 0.5 + 1.0);
        // what lies there, within a step of the avatar's feet (as the cat's,
        // app/spinning_cat.rs)
        let feet = agent.position.z - self.pelvis_to_foot();
        let above = Vec3::new(spot.x, spot.y, agent.position.z + 0.5);
        let surface = self
            .scene
            .creation_surface(&self.world, (above, -Vec3::Z), 4.0, &mut Vec::new())
            .map(|(point, _)| point.z)
            .filter(|z| (feet - 1.0..=feet + 1.0).contains(z));
        self.doom.table.stop_placing(true);
        self.doom.table.put(Vec3::new(spot.x, spot.y, surface.unwrap_or(feet)), heading);
    }

    /// The table follows the cursor over the world until a click.
    fn place_doom_table(&mut self) {
        if !self.doom.table.placing() || self.ui_takes_pointer() {
            return;
        }
        let ray = self.build.cam.ray(self.cursor_pos.0, self.cursor_pos.1);
        if let Some((point, _)) = self.scene.creation_surface(&self.world, ray, PLACE_REACH, &mut Vec::new()) {
            self.doom.table.follow_cursor(point, self.world.agent.yaw);
        }
    }

    /// The game is played from above now: the model is there and the game
    /// shows its level, not a menu nor the end of one.
    pub(super) fn doom_above(&self) -> bool {
        let status = self.doom.status();
        self.doom_takes_view() && status.level && !status.menu && self.doom_extent().is_some()
    }

    /// The camera may go over the table: not while RLVa holds the view
    /// (`camera_view_held`), as for the Director's track. The game is then
    /// played through the marine's eyes.
    fn doom_takes_view(&self) -> bool {
        self.doom.playing() && self.doom.table.above && !self.world.rlva.camera_view_held()
    }

    fn doom_extent(&self) -> Option<crate::scene::doom_table::Extent> {
        let (_, level) = self.doom.table_level()?;
        self.scene.doom_table.extent(&level)
    }

    /// The camera of who plays from above, after the Director's.
    pub(super) fn doom_table_view(&mut self, dt: f32) {
        // (the menus of the game are its picture over the same view)
        if !self.doom_takes_view() {
            self.doom.table.leave_view();
            return;
        }
        let extent = self.doom_extent();
        if let Some(view) = self.doom.table.view(extent, self.settings.camera.fov, dt) {
            self.camera.set_track_view(Some(view));
        }
    }

    /// What the scene draws of the table, before the frame's lists are built.
    pub(super) fn doom_table_frame(&mut self, renderer: &mut aurora_render::Renderer) {
        let level = self.doom.table_level();
        let stage = match (self.doom.table.place, &level, self.doom.table.moments()) {
            (Some(place), Some((file, level)), Some((now, before, between))) if self.in_world() => Some(crate::scene::doom_table::Stage {
                file,
                level,
                now,
                before,
                between,
                place,
                eye: self.camera.position,
            }),
            _ => None,
        };
        if stage.is_none() && self.doom.running() && self.doom.table.place.is_some() {
            // between two levels: the game file and its pictures stay
            self.scene.doom_table.hide();
        } else {
            self.scene.doom_table.update(renderer, stage.as_ref());
        }
    }

    /// Each frame, before the interface.
    pub(super) fn doom_frame(&mut self) {
        let scenario = self.demo.then(scenario).flatten();
        if !self.doom.awake() && scenario.is_none() {
            return;
        }
        if let Some(scenario) = scenario {
            if !self.doom.demo_started && self.frame_count >= DEMO_FROM {
                self.doom.demo_started = true;
                self.doom.table.above = matches!(scenario, Scenario::Table | Scenario::Diorama);
                self.doom_choice(if scenario == Scenario::Files {
                    Choice::Files
                } else {
                    Choice::NewGame(2)
                });
            }
            if matches!(scenario, Scenario::Pause | Scenario::Diorama) && self.frame_count == DEMO_PAUSE {
                self.doom.pause();
            }
        }
        if let Some(aurora_doom::End::Failed(_)) = self.doom.poll(&self.egui_ctx) {
            // its window says why
            self.doom.window = true;
        }
        if !self.in_world() && self.doom.running() {
            // logged out: it saves itself and goes
            self.doom.end();
        }
        if !self.in_world() || self.world.teleporting || self.doom.table.left_behind(self.world.agent.position) {
            self.doom.table.remove();
        }
        self.place_doom_table();
        let elsewhere = !self.in_world()
            || self.world.teleporting
            || self.exit_prompt.open
            || self.vr_camera.is_some()
            || self.egui_ctx.text_edit_focused()
            // (a demo's window is seldom the one in front,
            // nor, for a moment, the one its own window gave the focus back to)
            || !self.focused && scenario.is_none() && self.doom.playing_for().is_some_and(|t| t > FOCUS);
        if self.doom.playing() && elsewhere {
            self.doom.pause();
        }
        if self.doom.playing() {
            if self.focused && !self.cursor_hold.held() {
                self.hold_drag_cursor(self.cursor_pos);
                self.doom_holds_cursor = self.cursor_hold.held();
            }
        } else if std::mem::take(&mut self.doom_holds_cursor) && !self.mouselook_capture_enabled() {
            self.release_cursor(false);
        }
    }

    /// The events the game takes; `true` when nobody else may see this one.
    /// What was pressed before it had the controls is let go where it was
    /// pressed: a camera drag, a held object, the microphone's button.
    pub(super) fn doom_window_event(&mut self, event: &WindowEvent) -> bool {
        if self.exit_prompt.open {
            return false;
        }
        if !self.doom.playing() {
            return self.doom_escape_held(event) || self.doom.table.placing() && self.doom_placing_event(event);
        }
        match event {
            WindowEvent::KeyboardInput { event: key, .. } => {
                self.last_input = Instant::now();
                let PhysicalKey::Code(code) = key.physical_key else {
                    return true;
                };
                let down = key.state == ElementState::Pressed;
                // (Command with a key is the system's: quit, close, hide)
                if cfg!(target_os = "macos") && down && self.command {
                    return false;
                }
                if code == KeyCode::Escape {
                    if down {
                        self.doom.pause();
                        self.doom.escape_held = true;
                    }
                    down
                } else if code == KeyCode::Tab {
                    // (Alt and Tab go to another window)
                    if down && !key.repeat && !self.mods().alt {
                        let above = !self.doom.table.above;
                        self.doom_choice(Choice::View { above });
                    }
                    down
                } else {
                    self.doom.key(code, &key.logical_key, down)
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.last_input = Instant::now();
                let down = *state == ElementState::Pressed;
                match button {
                    MouseButton::Left => self.doom.fire(down),
                    MouseButton::Right => self.doom.open(down),
                    _ => down,
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.doom_above() {
                    self.doom.table.zoom(wheel_steps(delta));
                }
                true
            }
            WindowEvent::Ime(_) => true,
            _ => false,
        }
    }

    /// The Escape that gave the controls back is the game's until it is let
    /// go: it closes nothing else meanwhile.
    fn doom_escape_held(&mut self, event: &WindowEvent) -> bool {
        if !self.doom.escape_held {
            return false;
        }
        match event {
            WindowEvent::KeyboardInput { event: key, .. } if key.physical_key == PhysicalKey::Code(KeyCode::Escape) => {
                // (one pressed again was let go elsewhere)
                self.doom.escape_held = key.state == ElementState::Pressed && key.repeat;
                self.doom.escape_held || key.state == ElementState::Released
            }
            WindowEvent::Focused(false) => {
                self.doom.escape_held = false;
                false
            }
            _ => false,
        }
    }

    /// The table follows the cursor: a click leaves it there, the wheel
    /// turns it, Escape puts it back.
    fn doom_placing_event(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::KeyboardInput { event: key, .. }
                if key.state == ElementState::Pressed && key.physical_key == PhysicalKey::Code(KeyCode::Escape) =>
            {
                self.doom.table.stop_placing(false);
                true
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if !self.ui_takes_pointer() => {
                // (nowhere yet: the cursor was over nothing so far)
                if self.doom.table.place.is_some() {
                    self.doom.table.stop_placing(true);
                }
                true
            }
            WindowEvent::MouseWheel { delta, .. } if !self.ui_takes_pointer() => {
                self.doom.table.turn(wheel_steps(delta) * PLACE_TURN);
                true
            }
            _ => false,
        }
    }
}
