//! The game files DOOM plays: one folder per game under the viewer's data
//! folder, with its file, its saved games and its settings. They are the
//! user's own files, copied in, or Freedoom, downloaded when the user asks
//! (`aurora_updater::freedoom`). The viewer holds none.

use super::SLOTS;
use aurora_updater::{Cancel, Failure, Progress, freedoom};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

/// The game played last, kept in the folder: no setting, it only means
/// something beside these files.
const LAST: &str = "last-played.txt";
/// No game file of the engine is near this (the largest is 29 MB).
const MAX_FILE: u64 = 256 * 1024 * 1024;

/// Why a chosen file is not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not a game file at all, or an add-on to one ("PWAD").
    NotAGame,
    Unreadable,
}

#[derive(Clone, Copy, Debug, Default)]
pub enum Download {
    #[default]
    Idle,
    Running(Progress),
    Failed,
}

enum Event {
    Progress(Progress),
    Downloaded(Result<(), Failure>),
    /// The name of the game copied in; `None`: no file chosen.
    Added(Option<Result<String, Refused>>),
}

pub struct Files {
    root: PathBuf,
    /// The folder was read: not before the user asks for DOOM.
    looked: bool,
    /// The names of the games: their folder, and their file without `.wad`.
    games: Vec<String>,
    chosen: Option<String>,
    pub download: Download,
    cancel: Cancel,
    /// The system's dialog is open, or its file being copied.
    pub adding: bool,
    pub refused: Option<Refused>,
    tx: crossbeam_channel::Sender<Event>,
    rx: crossbeam_channel::Receiver<Event>,
}

fn find(root: &Path) -> Vec<String> {
    let mut games: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| root.join(name).join(format!("{name}.wad")).is_file())
        .collect();
    games.sort();
    games
}

/// A name the engine opens on every system: its file's, in ASCII.
fn game_name(path: &Path) -> String {
    let name: String = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(32)
        .collect();
    if name.is_empty() { "game".to_owned() } else { name }
}

/// Copies the user's game file into a folder of its own.
fn add(root: &Path, path: &Path) -> Result<String, Refused> {
    let unreadable = |e: std::io::Error| {
        log::warn!("doom: the game file cannot be copied: {e}");
        Refused::Unreadable
    };
    let mut file = std::fs::File::open(path).map_err(unreadable)?;
    let mut magic = [0u8; 4];
    if file.metadata().map_err(unreadable)?.len() > MAX_FILE || file.read_exact(&mut magic).is_err() || &magic != b"IWAD" {
        return Err(Refused::NotAGame);
    }
    let (name, there) = free_name(root, path).map_err(unreadable)?;
    if there {
        // (it may be running: Windows would not replace it)
        return Ok(name);
    }
    let folder = root.join(&name);
    std::fs::create_dir_all(&folder).map_err(unreadable)?;
    // a copy cut short never passes for the game
    let (part, whole) = (folder.join("copy.part"), folder.join(format!("{name}.wad")));
    std::fs::copy(path, &part)
        .and_then(|_| std::fs::rename(&part, &whole))
        .map_err(|e| {
            let _ = std::fs::remove_file(&part);
            unreadable(e)
        })?;
    Ok(name)
}

/// The two files hold the same bytes.
fn same(a: &Path, b: &Path) -> std::io::Result<bool> {
    let (a, b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (BufReader::with_capacity(1 << 18, a), BufReader::with_capacity(1 << 18, b));
    loop {
        let (left, right) = (a.fill_buf()?, b.fill_buf()?);
        let length = left.len().min(right.len());
        if length == 0 {
            return Ok(left.len() == right.len());
        }
        if left[..length] != right[..length] {
            return Ok(false);
        }
        a.consume(length);
        b.consume(length);
    }
}

/// The name of its file, numbered when another game has it already: it would
/// take its place, and its saved games. `true` when this very game is there.
fn free_name(root: &Path, path: &Path) -> std::io::Result<(String, bool)> {
    let first = game_name(path);
    let mut name = first.clone();
    for number in 2.. {
        let taken = root.join(&name).join(format!("{name}.wad"));
        if !taken.is_file() {
            break;
        }
        if same(&taken, path)? {
            return Ok((name, true));
        }
        name = format!("{first}-{number}");
    }
    Ok((name, false))
}

/// The names of the saved games of a game file: the user's, and the one the
/// game makes by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedGames {
    pub slots: [Option<String>; SLOTS],
    pub autosave: Option<String>,
}

/// The names in the saved games of `folder` (P_WriteSaveGameHeader,
/// p_saveg.c: 24 bytes, ended by a zero).
fn saved_games(folder: &Path) -> SavedGames {
    let name = |slot: usize| {
        let mut name = [0u8; 24];
        std::fs::File::open(folder.join(".savegame").join(format!("doomsav{slot}.dsg")))
            .and_then(|mut file| file.read_exact(&mut name))
            .ok()?;
        let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
        Some(String::from_utf8_lossy(&name[..end]).into_owned())
    };
    SavedGames {
        slots: std::array::from_fn(name),
        autosave: name(aurora_doom::AUTOSAVE.into()),
    }
}

impl Files {
    /// Reads nothing: `wake` does, the first time DOOM is asked for.
    pub fn new(root: PathBuf) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Self {
            chosen: None,
            looked: false,
            root,
            games: Vec::new(),
            download: Download::Idle,
            cancel: Cancel::default(),
            adding: false,
            refused: None,
            tx,
            rx,
        }
    }

    /// Finds the game files; `false` when that was done already.
    pub fn wake(&mut self) -> bool {
        if std::mem::replace(&mut self.looked, true) {
            return false;
        }
        self.chosen = std::fs::read_to_string(self.root.join(LAST)).ok().map(|s| s.trim().to_owned());
        self.look();
        true
    }

    /// DOOM was asked for since the viewer started.
    pub fn awake(&self) -> bool {
        self.looked
    }

    fn look(&mut self) {
        self.games = find(&self.root);
    }

    pub fn games(&self) -> &[String] {
        &self.games
    }

    /// The game the button plays: the last one played, or the first there is.
    pub fn chosen(&self) -> Option<&str> {
        self.chosen
            .as_ref()
            .filter(|c| self.games.contains(c))
            .or_else(|| self.games.first())
            .map(String::as_str)
    }

    pub fn choose(&mut self, name: &str) {
        self.chosen = Some(name.to_owned());
        if let Err(e) = std::fs::write(self.root.join(LAST), name) {
            log::warn!("doom: the choice of the game is not kept: {e}");
        }
    }

    pub fn folder(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// The saved games of the game file `name`.
    pub fn saved_games(&self, name: &str) -> SavedGames {
        saved_games(&self.folder(name))
    }

    /// "Download Freedoom": asked by the user, with its size in the window.
    pub fn download(&mut self, runtime: &tokio::runtime::Handle) {
        if matches!(self.download, Download::Running(_)) {
            return;
        }
        log::info!("doom: downloading Freedoom");
        self.download = Download::Running(Progress {
            received: 0,
            total: freedoom::SIZE,
            preparing: false,
        });
        self.cancel = Cancel::default();
        let (root, cancel, tx) = (self.root.clone(), self.cancel.clone(), self.tx.clone());
        runtime.spawn(async move {
            let progress = tx.clone();
            let result = freedoom::install(&root, &cancel, move |p| {
                let _ = progress.send(Event::Progress(p));
            })
            .await;
            let _ = tx.send(Event::Downloaded(result));
        });
    }

    /// The user stops the download: nothing of it stays.
    pub fn stop_download(&mut self) {
        self.cancel.cancel();
    }

    /// "Choose a game file…": the system's dialog, then the copy, on a thread.
    pub fn choose_file(&mut self) {
        if std::mem::replace(&mut self.adding, true) {
            return;
        }
        self.refused = None;
        let (root, tx) = (self.root.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title(aurora_i18n::tr!("doom-choose-dialog"))
                .add_filter(aurora_i18n::tr!("doom-game-files"), &["wad", "WAD"])
                .pick_file();
            let _ = tx.send(Event::Added(picked.map(|path| add(&root, &path))));
        });
    }

    /// Each frame; `true` when the game files are not the same any more.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(event) = self.rx.try_recv() {
            changed |= !matches!(event, Event::Progress(_));
            match event {
                Event::Progress(p) => self.download = Download::Running(p),
                Event::Downloaded(result) => {
                    // (stopped by the user: no failure)
                    let done = result.is_ok() || self.cancel.check().is_err();
                    self.download = if done { Download::Idle } else { Download::Failed };
                    self.look();
                }
                Event::Added(added) => {
                    self.adding = false;
                    self.look();
                    match added {
                        Some(Ok(name)) => self.choose(&name),
                        Some(Err(why)) => self.refused = Some(why),
                        None => {}
                    }
                }
            }
        }
        changed
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> PathBuf {
        let root = std::env::temp_dir().join(format!("aurora-doom-files-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("folder");
        root
    }

    #[test]
    fn a_game_file_is_copied_under_a_plain_name_and_an_add_on_is_refused() {
        let root = folder();
        let own = root.join("DOOM é (1).WAD");
        std::fs::write(&own, b"IWAD the rest").expect("fixture");
        assert_eq!(add(&root, &own), Ok("doom1".to_owned()));
        assert_eq!(add(&root, &own), Ok("doom1".to_owned()), "the same file again");
        let (elsewhere, folder) = (root.join("elsewhere"), root.join("doom1"));
        std::fs::create_dir_all(&elsewhere).expect("fixture");
        std::fs::write(elsewhere.join("doom1.wad"), b"IWAD another game").expect("fixture");
        assert_eq!(add(&root, &elsewhere.join("doom1.wad")), Ok("doom1-2".to_owned()));
        assert_eq!(std::fs::read(folder.join("doom1.wad")).expect("the first one"), b"IWAD the rest");
        std::fs::remove_dir_all(root.join("doom1-2")).expect("removed");
        let other = root.join("mod.wad");
        std::fs::write(&other, b"PWAD the rest").expect("fixture");
        assert_eq!(add(&root, &other), Err(Refused::NotAGame));
        std::fs::write(&other, b"IW").expect("fixture");
        assert_eq!(add(&root, &other), Err(Refused::NotAGame));
        assert_eq!(add(&root, &root.join("absent.wad")), Err(Refused::Unreadable));

        let mut files = Files::new(root.clone());
        assert!(files.games().is_empty() && !files.awake(), "nothing is read before it is asked for");
        assert!(files.wake() && !files.wake(), "once");
        assert_eq!(files.games(), ["doom1"]);
        assert_eq!(files.chosen(), Some("doom1"), "the only one");
        std::fs::create_dir_all(root.join("freedoom1")).expect("fixture");
        std::fs::write(root.join("freedoom1/freedoom1.wad"), b"IWAD").expect("fixture");
        files.look();
        files.choose("freedoom1");
        let again = || {
            let mut files = Files::new(root.clone());
            files.wake();
            files.chosen().map(str::to_owned)
        };
        assert_eq!(again().as_deref(), Some("freedoom1"), "kept for the next session");
        std::fs::remove_dir_all(root.join("freedoom1")).expect("removed");
        assert_eq!(again().as_deref(), Some("doom1"), "a game that is gone");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_saved_games_are_listed_by_their_name() {
        let root = folder();
        std::fs::create_dir_all(root.join(".savegame")).expect("fixture");
        let mut save = b"E1M3".to_vec();
        save.resize(60, 0);
        std::fs::write(root.join(".savegame/doomsav2.dsg"), &save).expect("fixture");
        std::fs::write(root.join(".savegame/doomsav3.dsg"), b"cut").expect("fixture");
        let SavedGames { slots, autosave } = saved_games(&root);
        assert_eq!(autosave, None);
        assert_eq!(slots[2].as_deref(), Some("E1M3"));
        assert_eq!(slots.iter().flatten().count(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
