//! The viewer's side of the game: its process, the last picture it drew, and
//! the commands it is sent. Reading and writing the pipes, and waiting for
//! the process to end, happen on threads of their own: nothing here blocks
//! the viewer's window, whatever the game does.

use crate::moving::Moving;
use crate::wire::{self, Command, FromGame, Picture, Status};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Time the process has to end once it says nothing more, before it is
/// stopped. (One that hangs ends itself: `LAST_WORDS`, engine.rs.)
const GOODBYE: Duration = Duration::from_secs(2);

/// How the game ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// From its own menu, or asked by the viewer.
    Quit,
    /// With an error: the engine's last line.
    Failed(String),
}

#[derive(Default)]
struct Shared {
    /// The last picture, until the viewer takes it.
    picture: Option<Picture>,
    /// What moves in the level, until the viewer takes it.
    moving: Option<Option<Moving>>,
    status: Status,
    end: Option<End>,
}

/// A running game. Dropping it ends it.
pub struct Game {
    commands: Sender<Command>,
    shared: Arc<Mutex<Shared>>,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    // the threads only store whole values: what they left is usable
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Game {
    /// Starts `program` (the viewer's own executable) as the game's process,
    /// in `folder`, which holds the game file `file` and receives the saved
    /// games. The engine opens `file` by its name alone, so that the folder
    /// can have any name. `sound` takes the game's stereo; `changed` is
    /// called for each picture and at the end. Both run on another thread.
    pub fn start(
        program: &Path,
        folder: &Path,
        file: &str,
        mut sound: impl FnMut(&[f32]) + Send + 'static,
        changed: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self> {
        let mut command = std::process::Command::new(program);
        command
            .arg(crate::ARGUMENT)
            .arg(file)
            .current_dir(folder)
            // the folders of game files the engine would look in
            .env_remove("DOOMWADDIR")
            .env_remove("DOOMWADPATH")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn()?;
        let (Some(mut stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            return Err(std::io::Error::other("the game has no pipes"));
        };
        let shared = Arc::new(Mutex::new(Shared::default()));

        let (commands, to_send) = channel::<Command>();
        std::thread::Builder::new().name("doom-keys".into()).spawn(move || {
            for command in to_send {
                if command.write(&mut stdin).is_err() {
                    return;
                }
            }
            // the viewer let go of the game
            let _ = Command::Quit.write(&mut stdin);
        })?;
        let messages = std::thread::Builder::new().name("doom-log".into()).spawn(move || {
            let mut last = String::new();
            // (an error may name a damaged piece of the game file: no UTF-8)
            for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line);
                let line = line.trim();
                if !line.is_empty() {
                    log::debug!("doom: {line}");
                    line.clone_into(&mut last);
                }
            }
            last
        })?;
        let state = shared.clone();
        std::thread::Builder::new().name("doom-picture".into()).spawn(move || {
            let mut from = BufReader::with_capacity(128 * 1024, stdout);
            loop {
                match wire::read_from_game(&mut from) {
                    Ok(FromGame::Picture(picture)) => {
                        let mut state = lock(&state);
                        state.status = picture.status;
                        state.picture = Some(picture);
                        drop(state);
                        changed();
                    }
                    Ok(FromGame::Sound(samples)) => sound(&samples),
                    Ok(FromGame::Moving(moving)) => {
                        lock(&state).moving = Some(moving);
                        changed();
                    }
                    Err(_) => break,
                }
            }
            drop(from);
            let ended = finish(&mut child);
            let last = messages.join().unwrap_or_default();
            lock(&state).end = Some(if ended {
                End::Quit
            } else {
                log::warn!("doom: the game stopped: {last}");
                End::Failed(last)
            });
            changed();
        })?;
        Ok(Self { commands, shared })
    }

    /// Never waits; a game that ended ignores it.
    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    /// The picture drawn since the last call.
    pub fn take_picture(&self) -> Option<Picture> {
        lock(&self.shared).picture.take()
    }

    /// What moved since the last call, after `Command::Table(true)`:
    /// `Some(None)` outside a level.
    pub fn take_moving(&self) -> Option<Option<Moving>> {
        lock(&self.shared).moving.take()
    }

    pub fn status(&self) -> Status {
        lock(&self.shared).status
    }

    /// How it ended, once it has.
    pub fn end(&self) -> Option<End> {
        lock(&self.shared).end.clone()
    }
}

/// Waits for the process, and stops it if it does not end: true when it ended
/// without an error.
fn finish(child: &mut Child) -> bool {
    let since = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if since.elapsed() < GOODBYE => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}
