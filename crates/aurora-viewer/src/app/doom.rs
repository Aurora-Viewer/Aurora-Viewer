//! DOOM in the app (`crate::doom`): who has the keys and the mouse.
//!
//! While the game plays, every key and button is its own and the avatar
//! stands still; the cursor is hidden and held, as for a camera drag
//! (cursor_hold.rs). Escape always gives the controls back, whatever the
//! game shows. So does anything that takes the user elsewhere: the window
//! losing the focus, a text field, a teleport, the exit question, a headset.

use super::App;
use crate::ui::doom::Choice;
use std::time::Instant;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

/// `AURORA_DEMO_DOOM` (demo only), for the screenshots: `play` starts a new
/// game, `pause` gives the controls back a few seconds later, `files` opens
/// the window of the game files.
#[derive(Clone, Copy, PartialEq)]
enum Scenario {
    Play,
    Pause,
    Files,
}

fn scenario() -> Option<Scenario> {
    match std::env::var("AURORA_DEMO_DOOM").ok()?.as_str() {
        "play" => Some(Scenario::Play),
        "pause" => Some(Scenario::Pause),
        "files" => Some(Scenario::Files),
        _ => None,
    }
}

/// The frames of the demo the scenario begins and pauses at.
const DEMO_FROM: u64 = 300;
const DEMO_PAUSE: u64 = 500;

impl App {
    /// The toolbar's DOOM button: the game takes the controls, started first
    /// if it has to be; without a game file, its window asks for one.
    pub(super) fn toggle_doom(&mut self) {
        if self.doom.playing() {
            self.doom.pause();
            return;
        }
        if !self.in_world() || !(self.doom.running() || self.start_doom()) {
            self.doom.window = true;
            return;
        }
        self.doom.window = false;
        super::release_world_keyboard(&self.egui_ctx, &mut self.chat_ui, MouseButton::Left);
        egui::Popup::close_all(&self.egui_ctx);
        // a key held now is let go in the game, not in the world
        self.down.clear();
        self.doom.play();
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
        match choice {
            Choice::Play => {
                if !self.doom.playing() {
                    self.toggle_doom();
                }
            }
            Choice::NewGame(skill) => {
                if self.doom.running() || self.start_doom() {
                    self.doom.new_game(skill);
                }
                self.doom_choice(Choice::Play);
            }
            Choice::Load(slot) => {
                if self.doom.running() || self.start_doom() {
                    self.doom.load(slot);
                }
                self.doom_choice(Choice::Play);
            }
            Choice::Save(slot) => self.doom.save(slot),
            Choice::End => self.doom.end(),
            Choice::Files => self.doom.window = true,
            Choice::PlayFile(name) => {
                if self.doom.files.chosen() != Some(name.as_str()) {
                    self.doom.end();
                }
                self.doom.files.choose(&name);
                self.doom_choice(Choice::Play);
            }
            Choice::Download => self.doom.files.download(self.net.runtime()),
            Choice::ChooseFile => self.doom.files.choose_file(),
        }
    }

    /// Each frame, before the interface.
    pub(super) fn doom_frame(&mut self) {
        let scenario = self.demo.then(scenario).flatten();
        if let Some(scenario) = scenario {
            if !self.doom.demo_started && self.frame_count >= DEMO_FROM {
                self.doom.demo_started = true;
                self.doom_choice(if scenario == Scenario::Files {
                    Choice::Files
                } else {
                    Choice::NewGame(2)
                });
            }
            if scenario == Scenario::Pause && self.frame_count >= DEMO_PAUSE {
                self.doom.pause();
            }
        }
        self.doom.files.poll();
        if let Some(aurora_doom::End::Failed(_)) = self.doom.poll(&self.egui_ctx) {
            // its window says why
            self.doom.window = true;
        }
        let elsewhere = !self.in_world()
            || self.world.teleporting
            || self.exit_prompt.open
            || self.vr_camera.is_some()
            || self.egui_ctx.text_edit_focused()
            // (a demo's window is seldom the one in front)
            || !self.focused && scenario.is_none();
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
    pub(super) fn doom_window_event(&mut self, event: &WindowEvent) -> bool {
        if !self.doom.playing() || self.exit_prompt.open {
            return false;
        }
        match event {
            WindowEvent::KeyboardInput { event: key, .. } => {
                self.last_input = Instant::now();
                let PhysicalKey::Code(code) = key.physical_key else {
                    return true;
                };
                let down = key.state == ElementState::Pressed;
                if code == KeyCode::Escape {
                    if down {
                        self.doom.pause();
                    }
                } else {
                    self.doom.key(code, &key.logical_key, down);
                }
                true
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.last_input = Instant::now();
                let down = *state == ElementState::Pressed;
                match button {
                    MouseButton::Left => self.doom.fire(down),
                    MouseButton::Right => self.doom.open(down),
                    _ => {}
                }
                true
            }
            WindowEvent::MouseWheel { .. } | WindowEvent::Ime(_) => true,
            _ => false,
        }
    }
}
