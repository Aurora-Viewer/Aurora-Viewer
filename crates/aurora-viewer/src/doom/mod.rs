//! DOOM in the viewer, for the fun of it: id Software's free engine plays in
//! a process of its own (`aurora-doom`) and the viewer shows its picture,
//! plays its sounds and, while the user asks for it, sends it the keys and
//! the mouse. Nobody else in the region sees or hears any of it, and nothing
//! of it is sent to the grid.
//!
//! The toolbar's DOOM button gives the game the controls and Escape always
//! gives them back (`app/doom.rs`); the game waits meanwhile. Its picture,
//! its window and its button's menu are in `ui/doom.rs`.
//!
//! The level can also stand on the ground as a model (`table`,
//! `scene/doom_table.rs`), where the game is played from above.
//!
//! Aurora's own: the Legacy Viewer has no such game.

pub mod files;
pub mod keys;
pub mod table;

use aurora_doom::{Command, End, Game, Status};
use files::{Files, SavedGames};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use winit::keyboard::KeyCode;

/// Time the list of saved games waits after a save: the game writes it.
const SAVED: Duration = Duration::from_millis(400);
/// The same after the game ended: it saves itself first.
const ENDED: Duration = Duration::from_millis(1500);
/// Time the viewer's window has to get the focus when the game begins.
const FOCUS: Duration = Duration::from_secs(1);
/// Saved games the game offers.
pub const SLOTS: usize = 6;

pub struct Doom {
    pub files: Files,
    game: Option<Game>,
    /// The controls are the game's since then. `None`: it is paused, or there
    /// is no game.
    playing: Option<Instant>,
    /// The viewer's window had the focus since then.
    focused: bool,
    /// What each key held was sent as, to let go of the same.
    held: HashMap<KeyCode, u8>,
    firing: bool,
    opening: bool,
    /// What is left of the mouse's turns, smaller than a step.
    turned: f64,
    /// The Escape that gave the controls back is still held.
    pub escape_held: bool,
    pub picture: Option<egui::TextureHandle>,
    /// The window of the game files is open.
    pub window: bool,
    /// The last line of a game that ended with an error.
    pub failure: Option<String>,
    /// The names of the saved games of the game file in use.
    pub saved: SavedGames,
    saved_due: Option<Instant>,
    /// The scenario of AURORA_DEMO_DOOM has begun.
    pub demo_started: bool,
    pub table: table::Table,
    /// The game file that plays.
    file: std::path::PathBuf,
    /// The game was asked what moves in its level.
    told: bool,
}

impl Doom {
    /// Reads, starts and keeps nothing: most people never ask for it.
    pub fn new() -> Self {
        Self {
            files: Files::new(crate::settings::doom_dir()),
            saved: SavedGames::default(),
            game: None,
            playing: None,
            focused: false,
            held: HashMap::new(),
            firing: false,
            opening: false,
            turned: 0.0,
            escape_held: false,
            picture: None,
            window: false,
            failure: None,
            saved_due: None,
            demo_started: false,
            table: Default::default(),
            file: Default::default(),
            told: false,
        }
    }

    /// The user asked for DOOM: its files are looked for, once.
    pub fn wake(&mut self) {
        if self.files.wake() {
            self.read_saved();
        }
    }

    /// DOOM was asked for since the viewer started: until then nothing of it
    /// runs, not even each frame.
    pub fn awake(&self) -> bool {
        self.files.awake()
    }

    /// The game file that runs, or the one the button would play.
    fn current(&self) -> Option<&str> {
        if self.running() {
            self.file.file_stem()?.to_str()
        } else {
            self.files.chosen()
        }
    }

    /// `name` is the game file that runs.
    pub fn runs(&self, name: &str) -> bool {
        self.running() && self.current() == Some(name)
    }

    fn read_saved(&mut self) {
        self.saved = self.current().map(|name| self.files.saved_games(name)).unwrap_or_default();
    }

    /// The controls are the game's.
    pub fn playing(&self) -> bool {
        self.playing.is_some()
    }

    /// For how long the game has had the controls.
    pub fn playing_for(&self) -> Option<Duration> {
        self.playing.map(|since| since.elapsed())
    }

    /// The user went to another window. The viewer's has a moment to get the
    /// focus when the game begins: its button may be in a window of its own.
    pub fn left(&mut self, focused: bool) -> bool {
        self.focused |= focused;
        !focused && self.playing.is_some_and(|since| self.focused || since.elapsed() > FOCUS)
    }

    pub fn running(&self) -> bool {
        self.game.is_some()
    }

    pub fn status(&self) -> Status {
        self.game.as_ref().map(Game::status).unwrap_or_default()
    }

    /// The level on the table: the game file it comes from and its name there.
    pub fn table_level(&self) -> Option<(&std::path::Path, String)> {
        let (now, ..) = self.table.moments()?;
        let status = Status {
            episode: now.episode,
            map: now.map,
            ..self.status()
        };
        Some((&self.file, level_name(&status)))
    }

    /// Starts the chosen game file, paused; `false` when there is none, or
    /// when its process cannot start.
    pub fn start(&mut self, mut sink: aurora_audio::PcmSink, ctx: &egui::Context) -> bool {
        let Some(chosen) = self.files.chosen().map(str::to_owned) else {
            return false;
        };
        let (folder, file) = (self.files.folder(&chosen), format!("{chosen}.wad"));
        let ctx = ctx.clone();
        let started = std::env::current_exe().and_then(|program| {
            Game::start(
                &program,
                &folder,
                &file,
                move |samples| {
                    sink.push(samples, 2);
                },
                move || ctx.request_repaint(),
            )
        });
        match started {
            Ok(game) => {
                log::info!("doom: {file} started");
                game.send(Command::Pause(true));
                self.game = Some(game);
                self.file = folder.join(&file);
                self.told = false;
                self.failure = None;
                self.read_saved();
                true
            }
            Err(e) => {
                log::warn!("doom: {file} cannot start: {e}");
                self.failure = Some(e.to_string());
                false
            }
        }
    }

    /// Gives the game the controls: it goes on.
    pub fn play(&mut self) {
        if self.game.is_some() && self.playing.is_none() {
            self.send(Command::Pause(false));
            self.playing = Some(Instant::now());
            self.focused = false;
        }
    }

    /// Takes the controls back: every key it holds is let go, and it waits.
    pub fn pause(&mut self) {
        if self.playing.take().is_none() {
            return;
        }
        for (_, code) in std::mem::take(&mut self.held) {
            self.send(Command::Key {
                code,
                character: 0,
                down: false,
            });
        }
        if std::mem::take(&mut self.firing) {
            self.send(Command::Mouse { buttons: 0, right: 0 });
        }
        if self.opening {
            self.open(false);
        }
        self.send(Command::Pause(true));
        self.read_saved();
    }

    /// Ends the game: its process saves its options and the game, then goes.
    pub fn end(&mut self) {
        self.pause();
        if self.game.take().is_some() {
            self.saved_due = Some(Instant::now() + ENDED);
        }
        self.picture = None;
        self.table.stop_placing(true);
        self.table.tell(None);
    }

    pub fn new_game(&self, skill: u8) {
        self.send(Command::NewGame { skill, episode: 1, map: 1 });
    }

    pub fn load(&self, slot: u8) {
        self.send(Command::Load { slot });
    }

    /// Saves under the name of the level, which the list then shows.
    pub fn save(&mut self, slot: u8) {
        self.send(Command::Save {
            slot,
            name: level_name(&self.status()),
        });
        self.saved_due = Some(Instant::now() + SAVED);
    }

    fn send(&self, command: Command) {
        if let Some(game) = &self.game {
            game.send(command);
        }
    }

    /// A key of the keyboard, while the controls are the game's; `false` for
    /// the release of one it was not given. One held since before the game
    /// had them does nothing until it is pressed again.
    pub fn key(&mut self, code: KeyCode, logical: &winit::keyboard::Key, down: bool, repeat: bool) -> bool {
        if down {
            if repeat && !self.held.contains_key(&code) {
                return true;
            }
            let Some((sent, character)) = keys::key(code, logical) else {
                return true;
            };
            // (a key that repeats is sent again: the game's menus follow it)
            let sent = *self.held.entry(code).or_insert(sent);
            self.send(Command::Key {
                code: sent,
                character,
                down: true,
            });
            return true;
        }
        let Some(code) = self.held.remove(&code) else {
            return false;
        };
        self.send(Command::Key {
            code,
            character: 0,
            down: false,
        });
        true
    }

    /// The left button fires; `false` for the release of a press that was not
    /// the game's (also below).
    pub fn fire(&mut self, down: bool) -> bool {
        if !std::mem::replace(&mut self.firing, down) && !down {
            return false;
        }
        self.send(Command::Mouse {
            buttons: u8::from(down),
            right: 0,
        });
        true
    }

    /// The right button opens doors, like the space bar.
    pub fn open(&mut self, down: bool) -> bool {
        if !std::mem::replace(&mut self.opening, down) && !down {
            return false;
        }
        self.send(Command::Key {
            code: aurora_doom::key::USE,
            character: 0,
            down,
        });
        true
    }

    /// The mouse turns the player; it never walks them.
    /// (A slow mouse moves by less than a step at a time.)
    pub fn turn(&mut self, right: f64) {
        let right = steps(&mut self.turned, right);
        if right != 0 {
            self.send(Command::Mouse {
                buttons: u8::from(self.firing),
                right,
            });
        }
    }

    /// Each frame: the last picture, and how the game ended once it has.
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<End> {
        if self.files.poll() {
            self.read_saved();
        }
        if self.saved_due.is_some_and(|at| Instant::now() >= at) {
            self.saved_due = None;
            self.read_saved();
        }
        let game = self.game.as_ref()?;
        let wanted = self.table.place.is_some();
        if wanted != self.told {
            self.told = wanted;
            game.send(Command::Table(wanted));
        }
        if let Some(moving) = game.take_moving()
            && wanted
        {
            self.table.tell(moving);
        }
        if let Some(picture) = game.take_picture() {
            let size = [aurora_doom::WIDTH, aurora_doom::HEIGHT];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, &picture.rgba());
            match &mut self.picture {
                Some(texture) => texture.set(image, egui::TextureOptions::NEAREST),
                None => self.picture = Some(ctx.load_texture("doom", image, egui::TextureOptions::NEAREST)),
            }
        }
        let end = game.end()?;
        if let End::Failed(line) = &end {
            self.failure = Some(line.clone());
        }
        self.end();
        Some(end)
    }
}

/// The whole steps of a turn; the rest stays in `left` for the next one.
fn steps(left: &mut f64, right: f64) -> i16 {
    let whole = (*left + right).clamp(-4000.0, 4000.0);
    *left = whole.fract();
    whole.trunc() as i16
}

/// "E1M3", "MAP07": the levels' own names, the same in every language.
fn level_name(status: &Status) -> String {
    if status.maps_only {
        format!("MAP{:02}", status.map)
    } else {
        format!("E{}M{}", status.episode, status.map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_game_is_named_after_its_level() {
        let status = Status {
            episode: 1,
            map: 3,
            ..Default::default()
        };
        assert_eq!(level_name(&status), "E1M3");
        let numbered = Status {
            map: 7,
            maps_only: true,
            ..status
        };
        assert_eq!(level_name(&numbered), "MAP07");
    }

    #[test]
    fn only_what_was_pressed_in_the_game_is_let_go_in_it() {
        let mut doom = Doom::new();
        let w = winit::keyboard::Key::Character("w".into());
        assert!(
            !doom.fire(false) && !doom.open(false) && !doom.key(KeyCode::KeyW, &w, false, false),
            "held before it"
        );
        assert!(doom.fire(true) && doom.fire(false) && !doom.fire(false));
        assert!(doom.open(true) && doom.open(false) && !doom.open(false));
        assert!(doom.key(KeyCode::KeyW, &w, true, true), "held before it, it repeats");
        assert!(!doom.key(KeyCode::KeyW, &w, false, false), "and is let go elsewhere");
        assert!(
            doom.key(KeyCode::KeyW, &w, true, false) && doom.key(KeyCode::KeyW, &w, true, true),
            "it repeats"
        );
        assert!(doom.key(KeyCode::KeyW, &w, false, false) && !doom.key(KeyCode::KeyW, &w, false, false));
    }

    #[test]
    fn a_slow_mouse_turns_too() {
        let mut left = 0.0;
        assert_eq!([0.375; 3].map(|right| steps(&mut left, right)), [0, 0, 1]);
        assert_eq!([-0.375; 4].map(|right| steps(&mut left, right)), [0, 0, -1, 0]);
        assert_eq!(steps(&mut left, 1e9), 4000);
    }

    #[test]
    fn without_a_game_nothing_takes_the_controls() {
        let mut doom = Doom::new();
        assert!(!doom.awake(), "nothing is looked for before it is asked for");
        doom.play();
        assert!(!doom.playing() && !doom.running());
        doom.key(KeyCode::KeyW, &winit::keyboard::Key::Character("w".into()), true, false);
        doom.pause();
        assert!(doom.poll(&egui::Context::default()).is_none());
    }
}
