// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfeaturemanager.cpp, newview/llfeaturemanager.h,
//   newview/llstartup.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The safe graphics after the graphics card stopped answering. When the
//! last session ended with the GPU in trouble (stalled, lost, or the window
//! frozen: `crash::take_gpu_trouble`), the login screen offers to start
//! with the Potato level. Nothing changes without the user's click: the
//! settings it replaces are kept aside (`graphics-before-safe.json`: the
//! level's values, and the Weather quality and saved profile a level
//! changes too) and the same card then offers them back. The
//! Legacy Viewer's equivalent is its safe start (`--safe`:
//! `LLFeatureManager::setSafe`, the "safe" feature mask applied in
//! indra/newview/llfeaturemanager.cpp, and the DisplaySetToSafe notice of
//! llstartup.cpp); it is only chosen by hand, never offered after a
//! stall, and leaves no way back but setting each option again.

use super::*;
use crate::graphics_presets::{Preset, Values};
use crate::ui::login::safe_graphics_notice::{Choice, SafeGraphics};

const FILE: &str = "graphics-before-safe.json";
/// Beside the file while the settings it keeps are older than the ones the
/// forced safe graphics replaced ([`Job::older`]): a write over them that
/// failed leaves this mark, so that the card still says so after a restart
/// (CodeRabbit on #6669). Every write of the file removes it, and every
/// removal of the file (Restore, Stay, a level set back by hand) takes it
/// along: it never outlives the settings it is about. An empty file of the
/// viewer's own, never a field of `settings.json`.
const OLDER: &str = "graphics-before-safe.older";

fn backup_path() -> std::path::PathBuf {
    crate::settings::config_dir().join(FILE)
}

/// The mark of [`OLDER`] beside the file at `path`.
fn older_mark(path: &std::path::Path) -> std::path::PathBuf {
    path.with_file_name(OLDER)
}

/// Beside the file: the lock the viewers of one user take, on a save
/// thread, around every write and removal of the file and of its mark of
/// [`OLDER`], and around a check of the file that decides one ([`locked`]).
/// The save queue orders them within one viewer only; two viewers share the
/// file, and Restore removed a backup another viewer had kept aside between
/// its check and the removal (CodeRabbit on #6669). An empty file of the
/// viewer's own, never removed: one removed while another viewer waits on
/// it would let a third lock a new one beside it.
const LOCK: &str = "graphics-before-safe.lock";

/// How long a step waits for another viewer's lock ([`locked`]): a write
/// holds it for a flush, and up to 2 s on Windows while another program
/// holds the file (atomic_file.rs). Shorter in the tests, which wait for it
/// to pass.
const LOCK_WAIT: Duration = if cfg!(test) {
    Duration::from_millis(500)
} else {
    Duration::from_secs(3)
};

/// `step` run under the lock of [`LOCK`] beside the file at `path`, from a
/// save thread, never the frame: the lock is tried again every few
/// milliseconds, [`LOCK_WAIT`] at most, so a viewer that holds it longer (or
/// a folder that refuses the lock file) never stops the save queue. Without
/// the lock, the step does not run, and the error says why: never a write
/// or a removal of the file or its mark without it (CodeRabbit on #6669).
/// The caller takes it as the step failing, through its own failure path:
/// a write refused, a removal that leaves the file for the next start.
fn locked<T>(path: &std::path::Path, step: impl FnOnce() -> T) -> std::io::Result<T> {
    let _lock = lock_between_viewers(path, LOCK_WAIT)?;
    Ok(step())
}

/// The lock of [`LOCK`] beside `path`, held until the file returned is
/// dropped; an error once `wait` has passed, or when it cannot be taken.
fn lock_between_viewers(path: &std::path::Path, wait: Duration) -> std::io::Result<std::fs::File> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_file_name(LOCK))?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) => {}
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        }
        let left = wait.saturating_sub(start.elapsed());
        if left.is_zero() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("{LOCK} held by another viewer for over {wait:?}"),
            ));
        }
        std::thread::sleep(left.min(Duration::from_millis(20)));
    }
}

/// Whether the file at `path` keeps older settings than the ones the
/// forced safe graphics replaced ([`OLDER`]); read on the save queue, or at
/// start before anything was queued.
fn kept_older(path: &std::path::Path) -> bool {
    path.exists() && older_mark(path).exists()
}

/// The mark of [`OLDER`] left, from a save thread of [`queue_path`]. Not
/// written: the card says so for this session only, the log tells.
fn mark_older(path: &std::path::Path) {
    if let Err(e) = crate::atomic_file::write(&older_mark(path), b"") {
        log::warn!("{OLDER} not written ({e}): the card says the settings kept aside are older for this session only");
    }
}

/// The mark of [`OLDER`] removed, from a save thread of [`queue_path`]. One
/// that stays makes the card say the settings kept aside are older when
/// they are not: the cautious side.
fn forget_older(path: &std::path::Path) {
    match std::fs::remove_file(older_mark(path)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log::warn!("{OLDER} not removed ({e})"),
    }
}

/// The save queue (saves.rs) every write and removal of the file, and the
/// forced safe graphics' check of it, go through: the settings' own, so that
/// they and the file land in the order asked (a read of the file waits for
/// it first, `saves::wait_for`). The file is written before the Potato level is saved, and removed
/// only once the settings Restore gave back are saved. The steps are queued
/// in turn (`saves::in_turn`): a newer save of the settings never drops them.
fn queue_path() -> std::path::PathBuf {
    crate::settings::Settings::path()
}

/// What the Potato level replaces: its values, and what `Preset::apply`
/// changes beside them (the Weather quality, the saved profile selected), so
/// that Restore puts back all of it. A file written before these two holds
/// the values alone: the Weather quality stays as it is then, and no profile
/// is selected, as after the Potato level.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Backup {
    #[serde(flatten)]
    values: Values,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    weather_quality: Option<crate::weather::WeatherQuality>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    saved_profile: Option<String>,
    /// The saved profile's entry then: profiles have no id but their name,
    /// so the same name holding the same entry is how Restore knows it is
    /// still that profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    saved_profile_entry: Option<crate::graphics_presets::saved::Saved>,
}

impl Backup {
    /// What to keep aside of `s`: the user's own values, never those a test
    /// variable of this launch holds, nor those the viewer holds for a while
    /// (a photo's quality, the draw distance steps, Autotune).
    fn read(s: &crate::settings::Settings) -> Backup {
        Self::live(&s.own())
    }

    /// The values `s` draws with.
    fn live(s: &crate::settings::Settings) -> Backup {
        let saved_profile = s.graphics_saved_active.clone();
        Backup {
            values: Values::read(s),
            weather_quality: Some(s.weather.quality),
            saved_profile_entry: saved_profile.as_ref().and_then(|name| s.graphics_saved.get(name)).cloned(),
            saved_profile,
        }
    }

    fn write(self, s: &mut crate::settings::Settings) {
        let Backup {
            values,
            weather_quality,
            saved_profile,
            saved_profile_entry,
        } = self;
        s.choose(|s| {
            values.write(s);
            if let Some(quality) = weather_quality {
                s.weather.quality = quality;
            }
            // the profile selected then, only if it is still that one: a
            // profile deleted since, another saved under its name, or the same
            // saved over since, is not selected (Preferences would show it
            // changed and save over it); the values come back all the same
            s.graphics_saved_active = saved_profile
                .clone()
                .filter(|name| saved_profile_entry.is_some() && s.graphics_saved.get(name) == saved_profile_entry.as_ref());
        });
    }
}

/// Replaces the file whole or not at all (`atomic_file::write`): a write that
/// fails midway leaves the settings kept aside before, never a cut file
/// that restores nothing. The write flushes the file to the disk, and on
/// Windows waits up to 2 s for a file another program holds: it runs on a
/// save thread, for the login card's Use as for the forced safe graphics
/// ([`queue_keep_aside`]), and the frame takes the answer later
/// (`poll_safe_graphics`). Every
/// write, read and removal of the file goes through the settings' save
/// queue ([`queue_path`]), so they land in the order they were asked: a
/// write still under way never brings back a file removed after it. Once
/// written, the file holds the current settings: no longer older ones
/// ([`OLDER`]). Each write is a publication of its own ([`Kept::id`]).
fn write_backup(path: &std::path::Path, backup: &Backup) -> std::io::Result<()> {
    let kept = Kept {
        backup: backup.clone(),
        id: Some(uuid::Uuid::new_v4().as_u64_pair().0),
    };
    let bytes = serde_json::to_vec_pretty(&kept).map_err(std::io::Error::other)?;
    crate::atomic_file::write(path, &bytes)?;
    forget_older(path);
    see(path, Seen::Write(Box::new(kept)));
    Ok(())
}

/// The write of the file the login card is about, on the save thread's
/// side ([`see`]), so that a removal queued after a decision targets what
/// that decision read: the write found by the read the start decides from
/// (`App::safe_graphics_at_start`, handed over by [`note_found`]) or by
/// the forced safe graphics' check ([`check_and_keep_aside`]), then the
/// writes this viewer makes, in the order asked; none, or a file that
/// could not be read then. Stay and a level set back by hand remove only
/// that write ([`remove_now`]): another viewer of the user may have kept its
/// own settings aside since the decision, while the removal waited on the
/// save queue (Codex and CodeRabbit on #6669: the target was read again on
/// the save queue after the start had decided). Restore's read never
/// changes it (CodeRabbit on #6669): a
/// read refused for a moment would lose the write the card is about, and
/// a read whose Restore is not applied (the settings changed meanwhile,
/// forced safe graphics overtook it) would point Stay at another viewer's
/// write; a Restore applied removes the write it read itself
/// ([`remove_restored`]).
#[derive(Debug, Clone, PartialEq)]
enum Seen {
    None,
    Write(Box<Kept>),
    Unread,
}

/// [`Seen`] per file (one in the viewer, one per folder in the tests).
fn seen_files() -> std::sync::MutexGuard<'static, std::collections::HashMap<std::path::PathBuf, Seen>> {
    static SEEN: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, Seen>>> = std::sync::OnceLock::new();
    SEEN.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What this viewer saw of the file at `path` now, from its save thread.
fn see(path: &std::path::Path, seen: Seen) {
    seen_files().insert(path.to_owned(), seen);
}

/// The file at `path` as it is, for [`Seen`].
fn read_seen(path: &std::path::Path) -> Seen {
    match load_kept(path) {
        Ok(kept) => Seen::Write(Box::new(kept)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Seen::None,
        Err(_) => Seen::Unread,
    }
}

/// At start, on the save queue ([`queue_path`]), before any removal it
/// asks: the write the start's read found (`found`), which its decision
/// and its card are about. Never read again there: another viewer may
/// have written the file since.
fn note_found(queue: &std::path::Path, path: std::path::PathBuf, found: Seen) {
    crate::saves::in_turn(queue, move || see(&path, found));
}

/// The file as written: the settings kept aside, and which write of the
/// file it is (`id`, a random number each write draws). Two viewers of one
/// user share the file, and may keep the same settings aside one after the
/// other: Restore removes the file only while it is still the write it
/// read, not one with the same settings written since (CodeRabbit on
/// #6669, [`remove_restored`]). A file written before the id holds none,
/// and is told by its settings; a version that does not know the key
/// ignores it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Kept {
    #[serde(flatten)]
    backup: Backup,
    #[serde(default, rename = "published", skip_serializing_if = "Option::is_none")]
    id: Option<u64>,
}

/// The login card's state between frames.
#[derive(Default)]
pub(super) struct Job {
    /// The steps the save queue has not answered yet ([`Waiting`]).
    waiting: Option<Waiting>,
    /// The forced safe graphics could not keep the settings aside, and the
    /// ones kept before stay: Restore gives back those older ones, and the
    /// card says so (`SafeGraphics::Older`), after a restart too ([`OLDER`]).
    older: bool,
    /// The user's own values at the click of the Use or Restore under way
    /// ([`own_beside_live`]).
    own_at_click: Option<Box<Backup>>,
}

/// The user's own values ([`Backup::read`]) where a test variable of this
/// launch, or the viewer for a while, may hold others; `None` without either:
/// they are those drawn with.
fn own_beside_live(s: &crate::settings::Settings) -> Option<Box<Backup>> {
    match s.own() {
        std::borrow::Cow::Owned(own) => Some(Box::new(Backup::live(&own))),
        std::borrow::Cow::Borrowed(_) => None,
    }
}

/// Whether the user changed the graphics settings since the click of a Use
/// or a Restore: what is drawn with (`live`, then) or their own values
/// (`own`, then). With a test variable's Low over a saved High, High chosen
/// changes only the first, and Low only the second.
fn changed_since(s: &crate::settings::Settings, live: &Backup, own: Option<&Backup>) -> bool {
    Backup::live(s) != *live || own.is_some_and(|own| Backup::read(s) != *own)
}

/// What the safe graphics asked of the file on the settings' save queue
/// ([`queue_path`]) and the frame has not taken back yet: every step that
/// writes, checks or reads the file runs there, in the order asked, after
/// the saves asked before it, and answers through a channel and a repaint;
/// the frame never waits for the disk ([`Job::settle`]). The login card is
/// hidden until the answers settle it: a card drawn meanwhile would say
/// what the file has not decided yet (an offer whose Use would keep the
/// Potato level aside, a way back to settings not kept or being restored).
struct Waiting {
    /// One per choice or forced safe graphics, in the order asked: the save
    /// queue answers them in that order.
    steps: std::collections::VecDeque<Step>,
    /// The card they settle from: as it was before the first of them, then
    /// as each answer left it.
    card: Option<SafeGraphics>,
    /// Whether settings are kept aside after the last keep-aside answered.
    kept: bool,
    /// The last keep-aside: the Potato level changed nothing
    /// ([`Forced::Unchanged`]).
    unchanged: bool,
    /// The start's card waits for them (`--safe` runs before it): whether
    /// the last session ended with the graphics card in trouble.
    start: Option<bool>,
}

/// A step of [`Waiting`].
enum Step {
    /// A Use on settings the Potato level would not change: whether
    /// settings are kept aside, read on the save queue ([`queue_check`]);
    /// `asked`: `--safe` started this session ([`use_on_potato`]).
    Check {
        answer: std::sync::mpsc::Receiver<bool>,
        asked: bool,
    },
    /// The forced safe graphics' backup of the settings before their Potato
    /// level, which is applied already and stays whatever the answer
    /// ([`keep_aside`]).
    KeepAside { answer: std::sync::mpsc::Receiver<Forced> },
    /// The login card's Use: the user's settings at the click written to
    /// the file ([`queue_backup`]), with what was drawn then (`at_click`,
    /// [`Backup::live`]) to see a change since ([`changed_since`]); the Potato level
    /// applies only once they are, so no save of the settings (another
    /// option, the one at exit) ever holds it without them. `overtaken`:
    /// forced safe graphics asked since, which settle the card and keep
    /// their own level.
    Use {
        answer: std::sync::mpsc::Receiver<std::io::Result<()>>,
        at_click: Box<Backup>,
        overtaken: bool,
    },
    /// Restore's read of the file ([`queue_restore`]), with what was drawn
    /// at the click (`at_click`, [`Backup::live`]). `overtaken`: forced safe graphics
    /// asked since, whose Potato level the restored settings would undo.
    Restore {
        answer: std::sync::mpsc::Receiver<Restored>,
        at_click: Box<Backup>,
        overtaken: bool,
    },
}

/// Whether settings are kept aside once the forced safe graphics' backup
/// answered: all but a write that failed with none kept before, and none
/// needed.
fn kept_after(forced: &Forced) -> bool {
    !matches!(forced, Forced::Failed { kept: false, .. } | Forced::Unchanged)
}

/// What the frame does with the settings once [`Job::settle`] took the
/// answers in.
#[derive(Debug, Default, PartialEq)]
struct Settled {
    /// The login card was settled: a repaint shows it.
    shown: bool,
    /// The settings changed: they are saved.
    save: Option<Save>,
}

#[derive(Debug, PartialEq)]
enum Save {
    /// A Use applied the Potato level once its backup was written.
    Plain,
    /// Restore gave the settings kept aside back: the file goes once they
    /// are on the disk, in turn after them (`Settings::save_then`). If they
    /// cannot be saved, it stays, and the card offers it again at the next
    /// start. The settings it gave back: the file goes only while it still
    /// holds that write of them ([`remove_restored`]).
    ThenRemoveBackup(Box<Kept>),
}

/// The card once every answer is in, checked against the level now: a card
/// that says the safe graphics are on is not shown once the user set
/// another level in Preferences while the answers were on their way (the
/// settings kept aside stay, and the next start lets them go,
/// [`left_by_hand`]).
fn shown_on(card: Option<SafeGraphics>, level: Option<Preset>) -> Option<SafeGraphics> {
    let says_on = matches!(
        card,
        Some(SafeGraphics::Active | SafeGraphics::Asked | SafeGraphics::Older | SafeGraphics::NotKept | SafeGraphics::Unread)
    );
    if says_on && level != Some(Preset::Potato) { None } else { card }
}

impl Job {
    /// `step` asked on the save queue: the login card (`card`) is hidden
    /// until the answers settle it, from the card as it was. Forced safe
    /// graphics overtake the steps asked before them: a Use's answer no
    /// longer applies the level nor shows its card, and a Restore's answer
    /// no longer restores (it would undo the forced Potato level).
    fn queued(&mut self, step: Step, card: &mut Option<SafeGraphics>) {
        let shown = card.take();
        let forced = matches!(step, Step::KeepAside { .. });
        let waiting = self.waiting.get_or_insert_with(|| Waiting {
            steps: std::collections::VecDeque::new(),
            card: shown,
            kept: false,
            unchanged: false,
            start: None,
        });
        if forced {
            for earlier in &mut waiting.steps {
                match earlier {
                    Step::KeepAside { .. } | Step::Check { .. } => {}
                    Step::Use { overtaken, .. } | Step::Restore { overtaken, .. } => *overtaken = true,
                }
            }
        }
        waiting.steps.push_back(step);
    }

    /// A step still unanswered: the card's choices then are ignored (the
    /// card is hidden meanwhile). A Use while forced safe graphics wait
    /// would keep the Potato level aside in place of the user's settings.
    fn busy(&self) -> bool {
        self.waiting.is_some()
    }

    /// The login card's Keep, or the dismissal of `NotKept`: the card the
    /// steps hid is not shown again, so their answers settle from no card
    /// (the way back, when settings are kept aside).
    fn declined(&mut self) {
        if let Some(waiting) = &mut self.waiting {
            waiting.card = None;
        }
    }

    /// The answers arrived so far, taken in the order asked; once none is
    /// left, the login card is shown again (`card`): as they left it, or
    /// the start's card when it waited for them (`start_card`: [`at_start`]
    /// with whether the last session ended in GPU trouble, whether settings
    /// are kept aside, whether they are older, and whether the Potato level
    /// changed nothing: then no card, as `--safe` changed nothing and kept
    /// nothing), checked against the level now ([`shown_on`]).
    fn settle(
        &mut self,
        settings: &mut crate::settings::Settings,
        card: &mut Option<SafeGraphics>,
        start_card: impl FnOnce(bool, bool, bool, bool) -> Option<SafeGraphics>,
    ) -> Settled {
        let mut settled = Settled::default();
        let Some(waiting) = &mut self.waiting else {
            return settled;
        };
        while let Some(step) = waiting.steps.front() {
            match step {
                Step::Check { answer, asked } => {
                    let kept = match answer.try_recv() {
                        Ok(kept) => kept,
                        Err(std::sync::mpsc::TryRecvError::Empty) => return settled,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
                    };
                    waiting.card = use_on_potato(kept, *asked, self.older && kept);
                }
                Step::KeepAside { answer } => {
                    let outcome = match answer.try_recv() {
                        Ok(outcome) => outcome,
                        Err(std::sync::mpsc::TryRecvError::Empty) => return settled,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            log::warn!("safe graphics: the check of {FILE} was dropped");
                            Forced::Failed {
                                error: std::io::Error::other("the save was dropped"),
                                kept: false,
                            }
                        }
                    };
                    self.older = older_after_forced(&outcome, self.older);
                    waiting.card = card_after_forced(waiting.card, &outcome, self.older);
                    waiting.kept = kept_after(&outcome);
                    waiting.unchanged = matches!(outcome, Forced::Unchanged);
                }
                Step::Use {
                    answer,
                    at_click,
                    overtaken,
                } => {
                    let written = match answer.try_recv() {
                        Ok(written) => written,
                        Err(std::sync::mpsc::TryRecvError::Empty) => return settled,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(std::io::Error::other("the save was dropped")),
                    };
                    match written {
                        // the forced ones after it found its file, and
                        // settle the card
                        _ if *overtaken => {}
                        Err(e) => {
                            // never replace settings that could not be kept
                            log::warn!("safe graphics not applied: {FILE} not written ({e})");
                            waiting.card = None;
                        }
                        // CodeRabbit on #6669: the backup it wrote was
                        // removed here, and with it the one it replaced:
                        // it stays, the user's own settings of a moment ago
                        // (the next start lets it go once the level is not
                        // Potato, [`left_by_hand`])
                        Ok(()) if changed_since(settings, at_click, self.own_at_click.as_deref()) => {
                            log::info!("safe graphics not applied: the graphics settings changed while {FILE} was written");
                            waiting.card = None;
                        }
                        Ok(()) => {
                            Preset::Potato.apply(settings);
                            log::info!("safe graphics on: Potato level, the settings before kept in {FILE}");
                            self.older = false;
                            waiting.card = Some(SafeGraphics::Active);
                            // after the backup, on the same queue
                            settled.save = Some(Save::Plain);
                        }
                    }
                }
                Step::Restore {
                    answer,
                    at_click,
                    overtaken,
                } => {
                    let restored = match answer.try_recv() {
                        Ok(restored) => restored,
                        Err(std::sync::mpsc::TryRecvError::Empty) => return settled,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => Restored::Unread(std::io::Error::other("the read was dropped")),
                    };
                    if *overtaken {
                        log::info!("graphics settings not restored: the safe graphics were forced meanwhile");
                    } else if changed_since(settings, at_click, self.own_at_click.as_deref()) {
                        // the card as it was: the file is still there
                        log::info!("graphics settings not restored: they changed while {FILE} was read");
                    } else {
                        match restored {
                            Restored::Done(kept) => {
                                kept.backup.clone().write(settings);
                                log::info!("graphics settings restored from {FILE}");
                                self.older = false;
                                waiting.card = None;
                                settled.save = Some(Save::ThenRemoveBackup(kept));
                            }
                            Restored::Gone => {
                                // nothing removed: whoever removed it took
                                // its mark of older settings along
                                // ([`remove_now`]), and another viewer may
                                // have kept settings aside since
                                // (CodeRabbit on #6669)
                                log::info!("nothing to restore: {FILE} removed meanwhile");
                                self.older = false;
                                waiting.card = None;
                            }
                            Restored::Unread(e) => {
                                // nothing changed: the file and the way
                                // back stay, and the card says why
                                log::warn!("graphics settings not restored: {FILE} not read ({e}), kept for another try");
                                waiting.card = Some(SafeGraphics::Unread);
                            }
                        }
                    }
                }
            }
            waiting.steps.pop_front();
        }
        let Some(waiting) = self.waiting.take() else {
            return settled;
        };
        let shown = match waiting.start {
            Some(trouble) => {
                self.older = waiting.kept && self.older;
                start_card(trouble, waiting.kept, self.older, waiting.unchanged)
            }
            None => waiting.card,
        };
        *card = shown_on(shown, Preset::matching(settings));
        settled.shown = true;
        settled
    }
}

/// What the forced safe graphics did with the settings ([`queue_keep_aside`]).
#[derive(Debug)]
enum Forced {
    /// Settings were kept aside already, and stay: the Potato level would
    /// change nothing ([`potato_changes_nothing`]), so the ones kept are the
    /// user's own, from before the safe graphics; `older`: older than the
    /// ones replaced by forced safe graphics before, in this session or an
    /// earlier one ([`OLDER`]).
    KeptAlready { older: bool },
    /// None kept aside, and none written: the Potato level would change
    /// nothing, so a backup would hold it as the user's settings, for
    /// Restore to give back.
    Unchanged,
    /// Kept aside now; `replaced`: over settings kept before.
    Written { replaced: bool },
    /// Not written; `kept`: settings kept before are still there (the
    /// write replaces the file whole or not at all).
    Failed { error: std::io::Error, kept: bool },
}

/// The backup of the settings the Potato level replaces, on the save queue
/// ([`queue_path`]): whether settings are kept aside already is read there
/// too, after every write or removal of the file asked before, and the
/// outcome is logged there (`why`: what asked for it). Nothing waits for
/// it: the receiver answers, and `done` runs once it has (a repaint, so the
/// frame takes the answer, [`Job::settle`]). `on_potato`: the Potato level
/// would change nothing ([`potato_changes_nothing`]), from the settings
/// before it is applied. The caller saves the Potato level next, on the
/// same queue, whatever the answer.
fn queue_keep_aside(
    queue: &std::path::Path,
    path: &std::path::Path,
    on_potato: bool,
    backup: Backup,
    why: &'static str,
    done: impl FnOnce() + Send + 'static,
) -> std::sync::mpsc::Receiver<Forced> {
    let (tx, rx) = std::sync::mpsc::channel();
    let job_path = path.to_owned();
    crate::saves::in_turn(queue, move || {
        let forced = if on_potato {
            // the Potato level changes nothing: nothing is written, the
            // check alone needs no lock
            check_and_keep_aside(&job_path, on_potato, &backup)
        } else {
            locked(&job_path, || check_and_keep_aside(&job_path, on_potato, &backup)).unwrap_or_else(|error| {
                // nothing written without the lock: a write refused, the
                // settings kept before (if any) stay, older ones; their
                // mark needs the lock too, so the card says so for this
                // session only; the card is then about the write this read
                // found, which Stay removes once the lock is free
                let found = read_seen(&job_path);
                let kept = found != Seen::None;
                see(&job_path, found);
                if kept {
                    log::warn!("{OLDER} not written ({error}): the card says the settings kept aside are older for this session only");
                }
                Forced::Failed { error, kept }
            })
        };
        log_forced(why, &forced);
        let _ = tx.send(forced);
        done();
    });
    rx
}

/// [`queue_keep_aside`]'s step, on its save thread, under the lock between
/// the viewers ([`locked`]): the check of the file and its write or mark.
fn check_and_keep_aside(job_path: &std::path::Path, on_potato: bool, backup: &Backup) -> Forced {
    // the read this check decides from is the write the card is then
    // about, unless it writes its own
    let found = read_seen(job_path);
    let kept = found != Seen::None;
    see(job_path, found);
    // the Potato level changes nothing: what is kept stays (a level,
    // Weather quality or saved profile chosen by hand since an earlier
    // safe session makes it change something, and replaces it, so that
    // Restore gives back what was chosen last)
    if on_potato && kept {
        Forced::KeptAlready {
            older: kept_older(job_path),
        }
    } else if on_potato {
        Forced::Unchanged
    } else {
        match write_backup(job_path, backup) {
            Ok(()) => Forced::Written { replaced: kept },
            Err(error) => Forced::Failed {
                kept: kept_after_failure(job_path),
                error,
            },
        }
    }
}

/// The forced safe graphics' outcome in the log, from the save thread: there
/// even when no frame follows (a recovery that fails closes the viewer).
fn log_forced(why: &str, forced: &Forced) {
    match forced {
        // the level was set by hand since they were kept aside: they are
        // stale, the level chosen since is what Restore gives back
        Forced::Written { replaced: true } => {
            log::info!("safe graphics {why}: the settings kept aside replaced by the level set since");
        }
        Forced::Written { replaced: false } => {
            log::info!("safe graphics {why}: Potato level, the settings before kept in {FILE}");
        }
        Forced::Failed { error, kept } => log::warn!(
            "safe graphics {why}: {FILE} not written ({error}), the Potato level applied all the same{}",
            if *kept { "; the settings kept before stay" } else { "" }
        ),
        Forced::KeptAlready { older } => log::info!(
            "safe graphics on {why} (settings kept aside already{})",
            if *older { ", older than the ones replaced since" } else { "" }
        ),
        Forced::Unchanged => log::info!("safe graphics on {why} (the Potato level changes nothing: nothing kept aside)"),
    }
}

/// After a forced write of the file that failed, on its save thread: whether
/// settings kept before stay (the write replaces the file whole or not at
/// all). They are older than the ones the Potato level replaces: the mark
/// of [`OLDER`] says so, until they are replaced, restored or dropped.
fn kept_after_failure(path: &std::path::Path) -> bool {
    let kept = path.exists();
    if kept {
        mark_older(path);
    }
    kept
}

/// The file removed on the save queue ([`queue_path`]): after a write of it
/// still under way.
fn remove_backup(queue: &std::path::Path, path: std::path::PathBuf) {
    crate::saves::in_turn(queue, move || remove_now(&path));
}

/// The file removed, from a save thread of [`queue_path`], and its mark
/// of [`OLDER`] with it, under the lock between the viewers ([`locked`]),
/// only while it is still the write this viewer saw last ([`Seen`]): a
/// write another viewer made since, or a file that cannot be read (now or
/// when it was seen), stays, with its mark; the next start offers it again
/// or lets it go.
fn remove_now(path: &std::path::Path) {
    if let Err(e) = locked(path, || remove_if_seen(path)) {
        log::warn!("{FILE} not removed ({e}): kept, the next start offers it again or lets it go");
    }
}

/// [`remove_now`]'s check and removal, under the lock.
fn remove_if_seen(path: &std::path::Path) {
    let seen = seen_files().get(path).cloned();
    match (read_seen(path), seen) {
        (Seen::None, _) => remove_unlocked(path),
        (Seen::Write(now), Some(Seen::Write(seen))) if now == seen => remove_unlocked(path),
        // two reads that failed say nothing of which write it is: kept,
        // for a later version to read or another try
        (Seen::Unread, _) => log::warn!("{FILE} kept: not read before its removal"),
        _ => log::info!("{FILE} kept: written by another viewer since this one saw it"),
    }
}

/// [`remove_now`] within a step that holds the lock.
fn remove_unlocked(path: &std::path::Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {
            // the log says it only once it is so
            log::info!("the settings kept aside dropped ({FILE} removed)");
            forget_older(path);
            see(path, Seen::None);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            forget_older(path);
            see(path, Seen::None);
        }
        Err(e) => log::warn!("{FILE} not removed ({e})"),
    }
}

/// The file removed once the settings Restore gave back are saved, from a
/// save thread of [`queue_path`], only while it is still the write Restore
/// read (`restored`, its [`Kept::id`]; its settings, for a file written
/// before the id): two viewers of one user share it, and the other may have
/// kept its own settings aside since this one read it, the same ones
/// included (CodeRabbit on #6669). Another write, or a file that cannot be
/// read, stays: the
/// next start offers it back, or lets it go once the level is not Potato
/// ([`left_by_hand`]). The check and the removal hold the lock between the
/// viewers ([`locked`]): another viewer's write waits for both.
fn remove_restored(path: &std::path::Path, restored: &Kept) {
    if let Err(e) = locked(path, || remove_if_restored(path, restored)) {
        log::warn!("{FILE} not removed after Restore ({e}): kept, the next start lets it go once the level is not Potato");
    }
}

/// [`remove_restored`]'s check and removal, under the lock.
fn remove_if_restored(path: &std::path::Path, restored: &Kept) {
    match load_kept(path) {
        // the same id and settings, or no id on either and the same settings
        Ok(kept) if kept == *restored => remove_unlocked(path),
        Ok(_) => log::info!("{FILE} kept: written again since Restore read it"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log::warn!("{FILE} kept: not read again before its removal ({e})"),
    }
}

/// The file read whole, again for an instant while another program holds
/// it (`atomic_file::read_published`): no file is `NotFound`, and a file
/// that could not be read (held longer) or understood (a later version's)
/// is another error, never taken for no file.
fn load_kept(path: &std::path::Path) -> std::io::Result<Kept> {
    let bytes = match crate::atomic_file::read_published(path) {
        crate::atomic_file::Published::Bytes(bytes) => bytes,
        crate::atomic_file::Published::Absent => return Err(std::io::ErrorKind::NotFound.into()),
        crate::atomic_file::Published::Refused(e) => return Err(e),
    };
    serde_json::from_slice(&bytes).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// `backup` written to `path` by the save thread of `queue` ([`queue_path`]),
/// after the saves asked before; the receiver says how it went, and `done`
/// runs once it has (a repaint, so the frame takes the answer).
fn queue_backup(
    queue: &std::path::Path,
    path: std::path::PathBuf,
    backup: Backup,
    done: impl FnOnce() + Send + 'static,
) -> std::sync::mpsc::Receiver<std::io::Result<()>> {
    let (tx, rx) = std::sync::mpsc::channel();
    crate::saves::in_turn(queue, move || {
        // without the lock, a write refused: the Use applies nothing
        let _ = tx.send(locked(&path, || write_backup(&path, &backup)).unwrap_or_else(Err));
        done();
    });
    rx
}

/// What Restore found in the file ([`restore_read`]).
#[derive(Debug)]
enum Restored {
    /// The settings kept aside, read whole: they come back, and the file
    /// goes once they are saved.
    Done(Box<Kept>),
    /// No file any more (removed meanwhile): nothing to restore.
    Gone,
    /// The file is there but could not be read (another program holds it)
    /// or understood (a later version wrote it): nothing changed, and the
    /// file stays, for Restore to try again or a later version to read
    /// (CodeRabbit on #6669: it was removed, as if nothing were kept).
    Unread(std::io::Error),
}

/// Restore's read of the file, on its save thread ([`queue_restore`]).
fn restore_read(path: &std::path::Path) -> Restored {
    match load_kept(path) {
        Ok(kept) => Restored::Done(Box::new(kept)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Restored::Gone,
        Err(e) => Restored::Unread(e),
    }
}

/// Restore's read on the save queue ([`queue_path`]), after the writes and
/// removals of the file asked before it, off the frame (the read waits
/// for a file another program holds); `done` runs once it answered.
fn queue_restore(
    queue: &std::path::Path,
    path: std::path::PathBuf,
    done: impl FnOnce() + Send + 'static,
) -> std::sync::mpsc::Receiver<Restored> {
    let (tx, rx) = std::sync::mpsc::channel();
    crate::saves::in_turn(queue, move || {
        let _ = tx.send(restore_read(&path));
        done();
    });
    rx
}

/// The card to show at start: an offer after GPU trouble (`trouble`, as
/// [`offered`] has it: never when the Potato level would change nothing), else the way
/// back while settings are kept aside, said as `--safe`'s when it asked
/// (`asked`), or as older settings when forced safe graphics (`--safe`, GPU
/// losses, now or in an earlier session) could not keep the current ones
/// over them (`older`). `--safe` that could keep nothing aside says so
/// (`SafeGraphics::NotKept`), with no offer.
/// `AURORA_DEMO_SAFE_GRAPHICS=offer|active|asked|older|unread|not-kept`
/// shows each in demo (`unread`: as after a Restore that could not read
/// the file).
pub(super) fn at_start(trouble: bool, kept: bool, asked: bool, older: bool, demo: Option<&str>) -> Option<SafeGraphics> {
    match demo {
        Some("offer") => return Some(SafeGraphics::Offer),
        Some("active") => return Some(SafeGraphics::Active),
        Some("asked") => return Some(SafeGraphics::Asked),
        Some("older") => return Some(SafeGraphics::Older),
        Some("unread") => return Some(SafeGraphics::Unread),
        Some("not-kept") => return Some(SafeGraphics::NotKept),
        _ => {}
    }
    let way_back = |or| Some(if older { SafeGraphics::Older } else { or });
    // `--safe` applied them already: an offer's Use would keep the Potato
    // level aside in place of the user's settings
    if asked && kept {
        way_back(SafeGraphics::Asked)
    } else if asked {
        // `--safe` (the start's card waits for its backup) could keep
        // nothing aside
        Some(SafeGraphics::NotKept)
    } else if trouble {
        Some(SafeGraphics::Offer)
    } else if kept {
        way_back(SafeGraphics::Active)
    } else {
        None
    }
}

/// Whether the start offers the safe graphics: after GPU trouble, unless
/// the Potato level would change nothing of what it replaces (`on_potato`:
/// [`potato_changes_nothing`]). Its Use would then keep the Potato level
/// aside as the user's settings, over the ones kept before if any, for
/// Restore to give back. Without the offer, the start shows the way back
/// while settings are kept aside, else no card: whether an earlier
/// session's forced safe graphics could keep nothing (`SafeGraphics::NotKept`)
/// is not known after a restart, and on that level the user has nothing
/// to put back either way.
fn offered(trouble: bool, on_potato: bool) -> bool {
    trouble && !on_potato
}

/// The Use choice on settings the Potato level would not change (set in
/// Preferences while the offer was shown, or an offer forced in demo):
/// nothing is written, since the backup would hold the Potato level as the
/// user's settings, over the ones kept before if any, for Restore to give
/// back. Whether settings are kept aside (`kept`) comes from one read on the
/// save queue, which is also the write the card is about ([`queue_check`]).
/// The card it leaves: the way back while settings are kept aside, as the
/// start says it (`asked`: `--safe`; `older`), else none: nothing was
/// tried, so nothing failed to be kept.
fn use_on_potato(kept: bool, asked: bool, older: bool) -> Option<SafeGraphics> {
    if kept { at_start(false, true, asked, older, None) } else { None }
}

/// The Use choice on settings the Potato level would not change
/// ([`use_on_potato`]): one read of the file on the save queue
/// ([`queue_path`]), after the writes and removals asked before it, says
/// whether settings are kept aside and is the write the card is then about
/// ([`Seen`]; Codex on #6669: the card came from `exists()` on the frame,
/// and Stay had no write to remove). `done` runs once it answered.
fn queue_check(queue: &std::path::Path, path: std::path::PathBuf, done: impl FnOnce() + Send + 'static) -> std::sync::mpsc::Receiver<bool> {
    let (tx, rx) = std::sync::mpsc::channel();
    crate::saves::in_turn(queue, move || {
        let found = read_seen(&path);
        let kept = found != Seen::None;
        see(&path, found);
        let _ = tx.send(kept);
        done();
    });
    rx
}

/// Settings are kept aside, but the level is no longer Potato: the user set
/// their graphics back by hand in Preferences (#3631). The way back has
/// nothing left to offer, and would replace what they chose since.
fn left_by_hand(kept: bool, level: Option<Preset>) -> bool {
    kept && level != Some(Preset::Potato)
}

/// Whether the Potato level would change nothing of what it replaces in `s`
/// (`Preset::apply`): its values, the Weather quality and the saved profile
/// selected, as the safe graphics left them. Compared exactly, on a copy the
/// level is applied to: `Preset::matching` rounds the values as the page
/// shows them and leaves out those of an effect switched off, which the
/// level still writes.
fn potato_changes_nothing(s: &crate::settings::Settings) -> bool {
    let mut after = s.clone();
    Preset::Potato.apply(&mut after);
    Backup::live(&after) == Backup::live(s)
}

/// The login card once the safe graphics are forced: the way back whenever
/// settings are kept aside, now or from before, even when the forced write
/// failed over them (a Use overtaken by the forced ones wrote them, and its
/// own answer is dropped; an offer's Use would replace them by the Potato
/// level). `--safe`'s own card stays. `older`: the settings kept aside are
/// older than the ones the Potato level replaced ([`older_after_forced`]),
/// which the card says, ahead of the rest.
/// Nothing kept aside: the card says so (`SafeGraphics::NotKept`), whatever
/// it was: the Potato level is on already, so an offer's Use would keep it
/// aside as the user's settings, and Restore would give it back.
fn card_after_forced(card: Option<SafeGraphics>, forced: &Forced, older: bool) -> Option<SafeGraphics> {
    match forced {
        Forced::Failed { kept: false, .. } => Some(SafeGraphics::NotKept),
        // nothing changed and nothing to give back: no card, but an earlier
        // word that the settings could not be kept aside, which stays true
        Forced::Unchanged => card.filter(|c| *c == SafeGraphics::NotKept),
        _ if older => Some(SafeGraphics::Older),
        Forced::Written { .. } => Some(SafeGraphics::Active),
        Forced::KeptAlready { .. } | Forced::Failed { kept: true, .. } => match card {
            Some(SafeGraphics::Asked) => card,
            _ => Some(SafeGraphics::Active),
        },
    }
}

/// Whether the settings kept aside are older than the ones the forced safe
/// graphics replaced (`older`: they were before): a write that failed over
/// settings kept before leaves those; one that went through keeps the
/// current ones; with settings kept already, as they were.
fn older_after_forced(forced: &Forced, older: bool) -> bool {
    match forced {
        Forced::Failed { kept, .. } => *kept,
        Forced::Written { .. } | Forced::Unchanged => false,
        // the mark, or this session's word when the mark was not written
        Forced::KeptAlready { older: marked } => *marked || older,
    }
}

/// The forced safe graphics but the save of the settings, which the caller
/// asks next, on the same queue: the backup queued ([`queue_keep_aside`],
/// `files`: the save queue and the file), from the settings before the
/// Potato level, then the level applied at once, whatever the backup's
/// answer will be. The login card waits for that answer, hidden
/// ([`Job::queued`]).
fn keep_aside(
    settings: &mut crate::settings::Settings,
    job: &mut Job,
    card: &mut Option<SafeGraphics>,
    files: (&std::path::Path, &std::path::Path),
    why: &'static str,
    done: impl FnOnce() + Send + 'static,
) {
    let (queue, path) = files;
    // read before the level is applied: what it replaces in the file, the
    // user's own settings where a test variable gives this launch others,
    // or the viewer holds others for a while
    let on_potato = potato_changes_nothing(&settings.own());
    let answer = queue_keep_aside(queue, path, on_potato, Backup::read(settings), why, done);
    job.queued(Step::KeepAside { answer }, card);
    // the draw distance steps end here: at 64 m, the level's own distance,
    // they would climb on to the user's, and a save before the next frame
    // would write that one over the level's
    settings.draw_stepping = None;
    Preset::Potato.apply(settings);
}

/// Photo quality and its switch off, the user's own values back; whether
/// either was on. After two GPU losses, whatever "Disable photo quality
/// after a crash" says: with the switch left on, an open photo window would
/// raise everything over the Potato level at the next frame, and one more
/// loss closes the viewer.
fn end_photo_quality(s: &mut crate::settings::Settings) -> bool {
    let switched_on = std::mem::take(&mut s.snapshot.quality);
    let Some(mut held) = s.photo_held.take() else {
        return switched_on;
    };
    held.sync(s);
    held.restore(s);
    true
}

/// The login card's Use but the save of the settings, which the caller asks
/// when this returns true (`files`: the save queue and the file). The user's
/// settings are written to the file, and the Potato level applies once they
/// are on the disk ([`Job::settle`]). A user already on Potato has nothing to
/// keep aside ([`use_on_potato`]; `asked`: `--safe`): a backup would replace
/// the settings kept before by the Potato level. A test variable may still
/// have this launch draw with more: the level then applies at once.
fn use_safe_graphics(
    settings: &mut crate::settings::Settings,
    job: &mut Job,
    card: &mut Option<SafeGraphics>,
    files: (&std::path::Path, &std::path::Path),
    asked: bool,
    done: impl FnOnce() + Send + 'static,
) -> bool {
    let (queue, path) = files;
    if potato_changes_nothing(&settings.own()) {
        log::info!("safe graphics: the settings are on the Potato level already, the ones kept aside stay");
        let answer = queue_check(queue, path.to_owned(), done);
        job.queued(Step::Check { answer, asked }, card);
        let drawn_with_more = !potato_changes_nothing(settings);
        if drawn_with_more {
            Preset::Potato.apply(settings);
        }
        return drawn_with_more;
    }
    let answer = queue_backup(queue, path.to_owned(), Backup::read(settings), done);
    let use_it = Step::Use {
        answer,
        at_click: Box::new(Backup::live(settings)),
        overtaken: false,
    };
    job.own_at_click = own_beside_live(settings);
    job.queued(use_it, card);
    false
}

/// The login card's Restore: the file read on the save queue, after the
/// saves of it asked before; the settings come back when it answers
/// ([`Job::settle`]).
fn restore_kept(
    settings: &crate::settings::Settings,
    job: &mut Job,
    card: &mut Option<SafeGraphics>,
    files: (&std::path::Path, &std::path::Path),
    done: impl FnOnce() + Send + 'static,
) {
    let (queue, path) = files;
    let restore = Step::Restore {
        answer: queue_restore(queue, path.to_owned(), done),
        at_click: Box::new(Backup::live(settings)),
        overtaken: false,
    };
    job.own_at_click = own_beside_live(settings);
    job.queued(restore, card);
}

/// `poll` (the answers taken in: whether a step is still unanswered) until
/// none is, `budget` at most, at exit: the time spent, and whether every
/// step answered. The save thread answers through channels that only a poll
/// reads, so it is asked again every few milliseconds; `nap` waits between
/// two polls (the exit's: the save queue's wait, which writes the steps
/// itself when no thread can start).
fn settle_within(budget: Duration, mut poll: impl FnMut() -> bool, mut nap: impl FnMut(Duration)) -> (Duration, bool) {
    let start = Instant::now();
    loop {
        if !poll() {
            return (start.elapsed(), true);
        }
        let left = budget.saturating_sub(start.elapsed());
        if left.is_zero() {
            return (start.elapsed(), false);
        }
        nap(left.min(Duration::from_millis(10)));
    }
}

/// The exit's wait between two polls ([`settle_within`]): the steps on the
/// settings' queue, written on the caller when the system gives no thread
/// (the exit's last resort, [`crate::saves::wait`]); a short sleep once the
/// queue is empty, for the answer to be read.
fn exit_nap(queue: &std::path::Path, time: Duration) {
    if crate::saves::wait_for_at_exit(queue, time) {
        std::thread::sleep(time.min(Duration::from_millis(1)));
    }
}

/// `AURORA_DEMO_SAFE_GRAPHICS`, in demo only ([`at_start`]).
fn demo_card() -> Option<String> {
    std::env::var_os("AURORA_DEMO").and_then(|_| std::env::var("AURORA_DEMO_SAFE_GRAPHICS").ok())
}

/// The start's card ([`at_start`]) with this session's `--safe` and demo;
/// `unchanged`: `--safe`'s Potato level changed nothing and kept nothing
/// ([`Forced::Unchanged`]), so there is nothing to say nor offer.
fn start_card(trouble: bool, kept: bool, older: bool, unchanged: bool) -> Option<SafeGraphics> {
    let asked = crate::cli::get().safe && !unchanged;
    at_start(trouble && !unchanged, kept, asked, older, demo_card().as_deref())
}

impl App {
    pub(super) fn safe_graphics_at_start(&mut self) {
        let trouble = crate::crash::take_gpu_trouble();
        if trouble {
            log::warn!("the last session ended with the graphics card in trouble");
        }
        if let Some(waiting) = &mut self.safe_graphics.waiting {
            // `--safe`'s backup still on the save queue: the card once it
            // answers, from what it found (the Potato level is applied, so
            // nothing was set back by hand); usually before the first frame
            waiting.start = Some(trouble);
            self.poll_safe_graphics();
            return;
        }
        let path = backup_path();
        // the one read the start decides from (as the settings' own load
        // reads its file), and the write its cleanup and card are about
        let found = read_seen(&path);
        let mut kept = found != Seen::None;
        note_found(&queue_path(), path.clone(), found);
        // (the user's own level: a test variable's is not one left by hand)
        if left_by_hand(kept, Preset::matching(&self.settings.own())) {
            log::info!("safe graphics left by hand: the settings kept aside to be dropped");
            remove_backup(&queue_path(), path.clone());
            kept = false;
        }
        // older settings kept aside by an earlier session's forced safe
        // graphics
        self.safe_graphics.older = kept && (self.safe_graphics.older || kept_older(&path));
        let offer = offered(trouble, potato_changes_nothing(&self.settings));
        if trouble {
            if offer {
                log::info!("safe graphics offered");
            } else {
                log::info!("safe graphics not offered: the Potato level would change nothing");
            }
        }
        self.login_form.safe_graphics = start_card(offer, kept, self.safe_graphics.older, false);
    }

    /// A second GPU loss within a few minutes (gpu_recovery.rs): the Potato
    /// level, the settings before kept aside as the login card's choice does,
    /// so it offers them back. Settings already kept aside stay as they are
    /// while the level is still Potato (the first ones are the user's).
    /// Photo quality goes off with it ([`end_photo_quality`]).
    pub(super) fn safe_graphics_after_losses(&mut self) {
        if end_photo_quality(&mut self.settings) {
            log::info!("photo quality: switched off, the graphics card was lost twice within minutes");
            self.snapshots.photo_quality_ended();
        }
        self.safe_graphics_forced("after GPU losses");
    }

    /// `--safe` (cli.rs), before the renderer opens: the Potato level as
    /// after GPU losses, without the login card's click, since graphics that
    /// leave the window black leave nothing to click (#2637). The login
    /// card then offers the settings kept aside back.
    pub(super) fn safe_graphics_from_command_line(&mut self) {
        self.safe_graphics_forced("asked on the command line (--safe)");
    }

    /// Unlike the login card's Use, the Potato level stays even when the
    /// settings could not be kept aside: these graphics are what keeps the
    /// viewer open (a third GPU loss closes it) or the window drawn (`--safe`
    /// after graphics that leave it black), and the user has no card to
    /// decline them.
    ///
    /// The backup lands before the Potato level is saved: both go through
    /// the settings' save queue, in that order ([`queue_path`]), so a crash
    /// between the two (this path follows two GPU losses within minutes)
    /// never leaves the Potato level with nothing to restore. Nothing waits
    /// for the backup here: the level applies at once, and the save thread's
    /// answer settles the login card later (`poll_safe_graphics`, a frame
    /// later at most), the card hidden meanwhile ([`Waiting`]).
    fn safe_graphics_forced(&mut self, why: &'static str) {
        let ctx = self.egui_ctx.clone();
        keep_aside(
            &mut self.settings,
            &mut self.safe_graphics,
            &mut self.login_form.safe_graphics,
            (&queue_path(), &backup_path()),
            why,
            move || ctx.request_repaint(),
        );
        // in turn after the backup, on the same queue
        self.settings.save();
        self.snapshots.settings_changed = true;
    }

    pub(super) fn safe_graphics_choice(&mut self, choice: Choice) {
        let (queue, path) = (queue_path(), backup_path());
        // (the card is hidden while a step waits: a choice then is one
        // drawn before it)
        if self.safe_graphics.busy() && matches!(choice, Choice::Use | Choice::Restore) {
            return;
        }
        let ctx = self.egui_ctx.clone();
        let repaint = move || ctx.request_repaint();
        match choice {
            Choice::Use => {
                let asked = crate::cli::get().safe;
                let (job, card) = (&mut self.safe_graphics, &mut self.login_form.safe_graphics);
                if use_safe_graphics(&mut self.settings, job, card, (&queue, &path), asked, repaint) {
                    self.settings.save();
                    self.snapshots.settings_changed = true;
                }
            }
            Choice::Keep => {
                log::info!("safe graphics declined");
                self.safe_graphics.declined();
                self.login_form.safe_graphics = None;
            }
            Choice::Dismiss => {
                self.safe_graphics.declined();
                self.login_form.safe_graphics = None;
            }
            Choice::Restore => {
                let (job, card) = (&mut self.safe_graphics, &mut self.login_form.safe_graphics);
                restore_kept(&self.settings, job, card, (&queue, &path), repaint);
            }
            Choice::Stay => {
                self.safe_graphics = Job::default();
                remove_backup(&queue, path);
                log::info!("safe graphics kept; the settings kept aside to be dropped");
                self.login_form.safe_graphics = None;
            }
        }
    }

    /// At exit, before the settings' last save: the answers of a Use or a
    /// Restore chosen just before quitting, which the frame has not taken
    /// yet, are taken now, so that the settings saved are the ones they give
    /// (CodeRabbit on #6669: a Restore left the Potato level saved, its file
    /// for the next start). Waits only while a step is unanswered, `budget`
    /// at most: the exit's own wait for the saves, which takes what this one
    /// spent (returned), so the exit stays bounded (#3466). An answer that
    /// does not come by then applies nothing: Potato stays saved, a Use
    /// never applies without its backup, and the file Restore was reading
    /// stays (it goes only once the settings it gave back are saved), so the
    /// next start offers it again.
    pub(super) fn settle_safe_graphics_before_exit(&mut self, budget: Duration) -> Duration {
        let queue = queue_path();
        let (spent, answered) = settle_within(
            budget,
            || {
                self.poll_safe_graphics();
                self.safe_graphics.busy()
            },
            |time| exit_nap(&queue, time),
        );
        if !answered {
            log::warn!(
                "safe graphics: no answer from the save queue within {budget:?} at exit; nothing applied, {FILE} kept for the next start"
            );
        }
        spent
    }

    /// The answers of the save queue taken in ([`Job::settle`]): the login
    /// card they leave, shown with a repaint, and the settings they change
    /// saved.
    pub(super) fn poll_safe_graphics(&mut self) {
        let settled = self
            .safe_graphics
            .settle(&mut self.settings, &mut self.login_form.safe_graphics, start_card);
        match settled.save {
            Some(Save::Plain) => {
                self.settings.save();
                self.snapshots.settings_changed = true;
            }
            Some(Save::ThenRemoveBackup(restored)) => {
                let path = backup_path();
                self.settings.save_then(move || remove_restored(&path, &restored));
                self.snapshots.settings_changed = true;
            }
            None => {}
        }
        if settled.shown {
            self.egui_ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The settings' refused writes in the tests, kept apart from the
    /// viewer's own (`Settings::save_then`).
    static SETTINGS_OWED: crate::save_retry::OwedFiles =
        crate::save_retry::OwedFiles::new("aurora-test-safe-graphics-settings", "settings");

    fn read_backup(path: &std::path::Path) -> Option<Backup> {
        load_kept(path).ok().map(|kept| kept.backup)
    }

    /// The forced safe graphics ([`keep_aside`]).
    fn force(
        settings: &mut crate::settings::Settings,
        job: &mut Job,
        card: &mut Option<SafeGraphics>,
        files: (&std::path::Path, &std::path::Path),
        why: &'static str,
        done: impl FnOnce() + Send + 'static,
    ) {
        keep_aside(settings, job, card, files, why, done);
    }

    /// The login card's Use, as the App asks it: the backup queued, the
    /// card hidden until it answers.
    fn choose(
        job: &mut Job,
        settings: &crate::settings::Settings,
        card: &mut Option<SafeGraphics>,
        files: (&std::path::Path, &std::path::Path),
        done: impl FnOnce() + Send + 'static,
    ) {
        let at_click = Backup::read(settings);
        let answer = queue_backup(files.0, files.1.to_owned(), at_click.clone(), done);
        job.queued(
            Step::Use {
                answer,
                at_click: Box::new(at_click),
                overtaken: false,
            },
            card,
        );
    }

    /// The forced safe graphics' backup, its answer waited for.
    fn keep_aside_now(queue: &std::path::Path, path: &std::path::Path, on_potato: bool, backup: Backup) -> Forced {
        queue_keep_aside(queue, path, on_potato, backup, "in a test", || {})
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the save thread answers")
    }

    #[test]
    fn the_card_offers_after_trouble_then_the_way_back() {
        assert_eq!(at_start(false, false, false, false, None), None);
        assert_eq!(at_start(true, false, false, false, None), Some(SafeGraphics::Offer));
        // new trouble while already on the safe graphics: offered again
        assert_eq!(at_start(true, true, false, false, None), Some(SafeGraphics::Offer));
        assert_eq!(at_start(false, true, false, false, None), Some(SafeGraphics::Active));
        assert_eq!(at_start(false, false, false, false, Some("active")), Some(SafeGraphics::Active));
        assert_eq!(at_start(false, false, false, false, Some("other")), None);
    }

    /// #2637: `--safe` starts on the safe graphics with no click, and the
    /// card says so, with the way back, after GPU trouble too (they are on
    /// already: no offer to take them again).
    #[test]
    fn a_safe_start_says_it_was_asked() {
        assert_eq!(at_start(false, true, true, false, None), Some(SafeGraphics::Asked));
        assert_eq!(at_start(true, true, true, false, None), Some(SafeGraphics::Asked));
        // the settings could not be kept aside: the Potato level all the
        // same, nothing to restore, and no offer (its Use would keep the
        // Potato level aside): the card says so
        assert_eq!(at_start(false, false, true, false, None), Some(SafeGraphics::NotKept));
        assert_eq!(at_start(true, false, true, false, None), Some(SafeGraphics::NotKept));
        assert_eq!(at_start(false, false, false, false, Some("not-kept")), Some(SafeGraphics::NotKept));
        assert_eq!(at_start(false, false, false, false, Some("asked")), Some(SafeGraphics::Asked));
    }

    /// CodeRabbit on #6669: `--safe` could not keep the current settings
    /// aside over older ones, and its card said they were kept, while
    /// Restore gave back the older ones: the card now says so.
    #[test]
    fn a_safe_start_over_older_settings_says_they_are_older() {
        let failed = |kept| Forced::Failed {
            error: std::io::Error::other("refused"),
            kept,
        };
        assert!(older_after_forced(&failed(true), false));
        assert!(!older_after_forced(&failed(false), true), "nothing kept: nothing older");
        assert!(!older_after_forced(&Forced::Written { replaced: true }, true));
        assert!(older_after_forced(&Forced::KeptAlready { older: false }, true), "kept as they were");
        assert!(!older_after_forced(&Forced::KeptAlready { older: false }, false));
        assert_eq!(at_start(false, true, true, true, None), Some(SafeGraphics::Older));
        assert_eq!(at_start(true, true, true, true, None), Some(SafeGraphics::Older));
        assert_eq!(at_start(false, true, true, false, None), Some(SafeGraphics::Asked));
        assert_eq!(at_start(false, false, false, false, Some("older")), Some(SafeGraphics::Older));
        // after GPU losses too, whatever the card was
        for card in [
            None,
            Some(SafeGraphics::Offer),
            Some(SafeGraphics::Active),
            Some(SafeGraphics::Asked),
        ] {
            assert_eq!(card_after_forced(card, &failed(true), true), Some(SafeGraphics::Older));
            assert_eq!(
                card_after_forced(card, &Forced::KeptAlready { older: false }, true),
                Some(SafeGraphics::Older)
            );
        }
    }

    /// #3631: the card came back at every start once the graphics were set
    /// back in Preferences, and its Restore would have undone that choice.
    #[test]
    fn graphics_set_back_by_hand_end_the_way_back() {
        let mut settings = crate::settings::Settings::default();
        Preset::Potato.apply(&mut settings);
        assert!(
            !left_by_hand(true, Preset::matching(&settings)),
            "still on the safe graphics: the card stays"
        );
        Preset::High.apply(&mut settings);
        assert!(left_by_hand(true, Preset::matching(&settings)));
        assert!(left_by_hand(true, None), "a custom level counts as the user's own");
        assert!(!left_by_hand(false, Preset::matching(&settings)), "nothing kept aside");
        // new trouble still offers the safe graphics
        assert_eq!(at_start(true, false, false, false, None), Some(SafeGraphics::Offer));
    }

    #[test]
    fn the_settings_kept_aside_come_back_as_they_were() {
        use crate::weather::WeatherQuality;
        let mut settings = crate::settings::Settings::default();
        Preset::Deluxe.apply(&mut settings);
        settings.weather.quality = WeatherQuality::Medium;
        let profile = crate::graphics_presets::saved::Saved::capture(&settings);
        settings.graphics_saved.insert("Jane Doe's quality".into(), profile);
        settings.graphics_saved_active = Some("Jane Doe's quality".into());
        let before = Backup::read(&settings);
        let dir = std::env::temp_dir().join(format!("aurora-safe-graphics-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(FILE);
        std::fs::write(&path, serde_json::to_vec(&before).unwrap()).unwrap();
        Preset::Potato.apply(&mut settings);
        assert_eq!(Preset::matching(&settings), Some(Preset::Potato));
        assert_eq!(settings.weather.quality, WeatherQuality::Low);
        assert_eq!(settings.graphics_saved_active, None);
        read_backup(&path).expect("kept values").write(&mut settings);
        assert_eq!(Values::read(&settings), before.values);
        // what Potato changes beside the level's values comes back too
        assert_eq!(settings.weather.quality, WeatherQuality::Medium);
        assert_eq!(settings.graphics_saved_active.as_deref(), Some("Jane Doe's quality"));
        // a profile deleted since is not selected again
        Preset::Potato.apply(&mut settings);
        settings.graphics_saved.clear();
        read_backup(&path).expect("kept values").write(&mut settings);
        assert_eq!(settings.graphics_saved_active, None);
        // nor another one saved under its name since: the values come back,
        // the new profile is not selected
        Preset::Potato.apply(&mut settings);
        let other = crate::graphics_presets::saved::Saved::capture(&settings);
        settings.graphics_saved.insert("Jane Doe's quality".into(), other);
        read_backup(&path).expect("kept values").write(&mut settings);
        assert_eq!(Values::read(&settings), before.values);
        assert_eq!(settings.graphics_saved_active, None);
        // a backup that names the profile without its entry selects none
        let mut unnamed = before.clone();
        unnamed.saved_profile_entry = None;
        Preset::Potato.apply(&mut settings);
        settings
            .graphics_saved
            .insert("Jane Doe's quality".into(), before.saved_profile_entry.clone().expect("entry"));
        unnamed.write(&mut settings);
        assert_eq!(settings.graphics_saved_active, None);
        // a file a later version cannot read restores nothing
        std::fs::write(&path, b"{\"draw_distance\": \"far\"}").unwrap();
        assert_eq!(read_backup(&path), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A backup written before the Weather quality and the saved profile
    /// were kept (the level's values alone) still restores the level, and
    /// leaves those two as they are.
    #[test]
    fn a_backup_of_the_values_alone_still_restores_them() {
        use crate::weather::WeatherQuality;
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        let values = Values::read(&settings);
        let backup: Backup = serde_json::from_slice(&serde_json::to_vec(&values).unwrap()).expect("values alone");
        assert_eq!(backup.values, values);
        assert_eq!((backup.weather_quality, backup.saved_profile.as_deref()), (None, None));
        assert_eq!(backup.saved_profile_entry, None);
        Preset::Potato.apply(&mut settings);
        backup.write(&mut settings);
        assert_eq!(Preset::matching(&settings), Some(Preset::High));
        assert_eq!(settings.weather.quality, WeatherQuality::Low, "not in the file: left as it is");
    }

    /// A launch with `AURORA_GRAPHICS_PRESET`: what the safe graphics keep
    /// aside, compare and give back is the user's own.
    #[test]
    fn a_test_variables_level_is_never_taken_for_the_users() {
        let (dir, queue, path) = files();
        let mut own = crate::settings::Settings::default();
        Preset::High.apply(&mut own);
        let mut settings = own.clone();
        settings.hold_over(|s| Preset::Potato.apply(s));
        assert!(potato_changes_nothing(&settings), "nothing to offer: drawn with Potato");
        assert_eq!(Preset::matching(&settings.own()), Some(Preset::High), "the level in the file");
        // forced: the file takes Potato, the user's level is kept aside
        let (mut job, mut card) = (Job::default(), None);
        let (done, woke) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        woke.recv_timeout(std::time::Duration::from_secs(10)).expect("written");
        assert_eq!(Preset::matching(&settings.to_saved()), Some(Preset::Potato));
        let kept = read_backup(&path).expect("kept aside");
        assert_eq!(kept, Backup::read(&own));
        // given back over another variable's level: the user's again
        settings.hold_over(|s| Preset::Low.apply(s));
        kept.write(&mut settings);
        assert_eq!(Backup::read(&settings), Backup::read(&own));
        assert_eq!(Backup::live(&settings), Backup::read(&own));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `own` in each state where the viewer draws with other values for a
    /// while: a photo's quality, the draw distance steps, Autotune.
    fn held_for_a_while(own: &crate::settings::Settings) -> [(&'static str, crate::settings::Settings); 3] {
        use crate::settings::{autotune, draw_stepping};
        let mut photo = own.clone();
        photo.photo_held = Some(crate::snapshot::quality::boost(&mut photo));
        let mut stepped = own.clone();
        let (steps, first) = draw_stepping::start(None, own.draw_distance, Duration::from_secs(20), Instant::now());
        (stepped.draw_stepping, stepped.draw_distance) = (Some(steps), first);
        let mut tuned = own.clone();
        let mut hold = autotune::Hold::new(&tuned);
        let lower = autotune::Tuned {
            draw_distance: 48.0,
            max_avatars: 2,
        };
        hold.write(&mut tuned, lower);
        tuned.autotune_hold = Some(hold);
        for held in [&photo, &stepped, &tuned] {
            assert_ne!(held.draw_distance, own.draw_distance, "drawn with another");
        }
        [("photo quality", photo), ("draw distance steps", stepped), ("Autotune", tuned)]
    }

    /// The safe graphics, forced or chosen (Use), while the viewer holds
    /// other values than the user's for a while: the user's own are kept
    /// aside, and Restore gives those back, never a photo's 512 m or the
    /// first step's 32 m.
    #[test]
    fn values_held_for_a_while_are_never_kept_aside() {
        let mut own = crate::settings::Settings::default();
        Preset::High.apply(&mut own);
        (own.draw_distance, own.max_complexity) = (200.0, 123_000);
        for (what, held) in held_for_a_while(&own) {
            for forced in [true, false] {
                let (dir, queue, path) = files();
                let mut settings = held.clone();
                let (mut job, mut card) = (Job::default(), None);
                let (done, woke) = woken();
                if forced {
                    force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
                } else {
                    assert!(!use_safe_graphics(&mut settings, &mut job, &mut card, (&queue, &path), false, done));
                }
                woke.recv_timeout(Duration::from_secs(10)).expect("written");
                job.settle(&mut settings, &mut card, safe_start);
                assert_eq!(card, Some(SafeGraphics::Active), "{what}, forced {forced}");
                let kept = read_backup(&path).expect("kept aside");
                assert_eq!(kept, Backup::read(&own), "{what}, forced {forced}");
                // given back at the next start
                let mut next = crate::settings::Settings::default();
                Preset::Potato.apply(&mut next);
                kept.write(&mut next);
                assert_eq!(Values::read(&next), Values::read(&own), "{what}, forced {forced}");
                std::fs::remove_dir_all(dir).unwrap();
            }
        }
    }

    /// A graphics level chosen while the draw distance climbs, and the safe
    /// graphics forced before the next frame's step has seen it: the level's
    /// own distance is saved and kept aside, not the one the steps climbed
    /// to, also over an Autotune.
    #[test]
    fn a_level_chosen_during_the_steps_is_kept_aside_as_chosen() {
        use crate::settings::{autotune, draw_stepping};
        let mut high = crate::settings::Settings::default();
        Preset::High.apply(&mut high);
        for tuned in [false, true] {
            let mut settings = crate::settings::Settings::default();
            Preset::Medium.apply(&mut settings);
            settings.draw_distance = 256.0;
            if tuned {
                let mut hold = autotune::Hold::new(&settings);
                let to = autotune::Tuned {
                    draw_distance: 100.0,
                    max_avatars: settings.max_avatars,
                };
                hold.write(&mut settings, to);
                settings.autotune_hold = Some(hold);
            }
            let (steps, first) = draw_stepping::start(None, settings.draw_distance, Duration::from_secs(20), Instant::now());
            (settings.draw_stepping, settings.draw_distance) = (Some(steps), first);
            Preset::High.apply(&mut settings);
            assert_eq!(settings.to_saved().draw_distance, high.draw_distance, "in the file, tuned {tuned}");
            let (dir, queue, path) = files();
            let (mut job, mut card) = (Job::default(), None);
            let (done, woke) = woken();
            force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
            woke.recv_timeout(Duration::from_secs(10)).expect("written");
            let kept = read_backup(&path).expect("kept aside");
            assert_eq!(kept.values, Values::read(&high), "tuned {tuned}");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    /// The safe graphics forced while the draw distance climbs, at 64 m, the
    /// Potato level's own distance: the steps end, and the file has the
    /// level's distance at once, or the next start would find the level left
    /// by hand and drop the settings kept aside.
    #[test]
    fn the_draw_distance_steps_end_with_the_forced_safe_graphics() {
        use crate::settings::draw_stepping::Stepping;
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        let (user, step) = (256.0, 64.0);
        settings.draw_stepping = Some(Stepping {
            user,
            step,
            next: Instant::now(),
        });
        settings.draw_distance = step;
        let (mut job, mut card) = (Job::default(), None);
        let (done, woke) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        woke.recv_timeout(Duration::from_secs(10)).expect("written");
        assert_eq!(settings.draw_stepping, None);
        let saved = settings.to_saved();
        assert_eq!(saved.draw_distance, step);
        assert!(!left_by_hand(true, Preset::matching(&saved)));
        assert_eq!(read_backup(&path).expect("kept aside").values.draw_distance, user);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Two GPU losses with Photo quality on, whole or lowered for want of
    /// video memory: nothing is left for it to raise again over the Potato
    /// level, its switch is off, also where the user keeps it on after a
    /// crash, and the settings kept aside are the user's own.
    #[test]
    fn photo_quality_ends_with_the_safe_graphics_after_losses() {
        use crate::snapshot::quality;
        let mut own = crate::settings::Settings::default();
        Preset::Low.apply(&mut own);
        (own.snapshot.quality, own.snapshot.quality_off_after_crash) = (true, false);
        for lowered in [false, true] {
            let (dir, queue, path) = files();
            let mut settings = own.clone();
            let mut held = quality::boost(&mut settings);
            if lowered {
                let steps = quality::ladder(held.photo(&settings));
                held.retarget(&mut settings, steps[steps.len() - 1]);
            }
            settings.photo_held = Some(held);
            assert!(end_photo_quality(&mut settings));
            let (mut job, mut card) = (Job::default(), None);
            let (done, woke) = woken();
            force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
            woke.recv_timeout(Duration::from_secs(10)).expect("written");
            assert_eq!(settings.photo_held, None, "lowered {lowered}");
            assert!(!settings.snapshot.quality, "lowered {lowered}");
            assert_eq!(Preset::matching(&settings), Some(Preset::Potato), "lowered {lowered}");
            assert_eq!(read_backup(&path).expect("kept aside"), Backup::read(&own), "lowered {lowered}");
            std::fs::remove_dir_all(dir).unwrap();
        }
        // the photo window closed: the switch goes off all the same
        let mut closed = own.clone();
        assert!(end_photo_quality(&mut closed) && !closed.snapshot.quality);
        assert_eq!(Values::read(&closed), Values::read(&own));
        assert!(!end_photo_quality(&mut closed), "off already");
    }

    /// A user on Potato since earlier safe graphics: values the viewer holds
    /// for a while are no change of theirs, and the settings kept aside then
    /// stay.
    #[test]
    fn values_held_for_a_while_never_replace_the_settings_kept_aside() {
        let mut high = crate::settings::Settings::default();
        Preset::High.apply(&mut high);
        let mut own = crate::settings::Settings::default();
        Preset::Potato.apply(&mut own);
        for (what, held) in held_for_a_while(&own) {
            for forced in [true, false] {
                let (dir, queue, path) = files();
                write_backup(&path, &Backup::read(&high)).unwrap();
                let mut settings = held.clone();
                let (mut job, mut card) = (Job::default(), None);
                let (done, woke) = woken();
                if forced {
                    force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
                } else {
                    use_safe_graphics(&mut settings, &mut job, &mut card, (&queue, &path), false, done);
                }
                woke.recv_timeout(Duration::from_secs(10)).expect("checked");
                job.settle(&mut settings, &mut card, safe_start);
                assert_eq!(read_backup(&path), Some(Backup::read(&high)), "{what}, forced {forced}");
                assert_eq!(card, Some(SafeGraphics::Active), "{what}, forced {forced}");
                std::fs::remove_dir_all(dir).unwrap();
            }
        }
    }

    /// A launch with `AURORA_GRAPHICS_PRESET=low`, High saved: a level chosen
    /// while the save queue is busy with a Use or a Restore is a newer choice,
    /// also High, which leaves the user's own values as they were, and Low,
    /// which leaves what is drawn with as it was.
    #[test]
    fn the_users_own_level_chosen_over_a_variables_cancels_use_and_restore() {
        let (dir, queue, path) = files();
        let mut own = crate::settings::Settings::default();
        Preset::High.apply(&mut own);
        for restoring in [false, true] {
            if restoring {
                let mut medium = crate::settings::Settings::default();
                Preset::Medium.apply(&mut medium);
                write_backup(&path, &Backup::read(&medium)).unwrap();
            }
            for chosen in [None, Some(Preset::High), Some(Preset::Low)] {
                let mut settings = own.clone();
                settings.hold_over(|s| Preset::Low.apply(s));
                let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Offer));
                let go = hold(&queue);
                let (done, woke) = woken();
                if restoring {
                    restore_kept(&settings, &mut job, &mut card, (&queue, &path), done);
                } else {
                    assert!(!use_safe_graphics(&mut settings, &mut job, &mut card, (&queue, &path), false, done));
                }
                if let Some(level) = chosen {
                    let live = Backup::live(&settings);
                    level.apply(&mut settings);
                    let same = (Backup::live(&settings) == live, Backup::read(&settings) == Backup::read(&own));
                    assert_eq!(same, (level == Preset::Low, level == Preset::High), "one side alone changed");
                }
                go.send(()).unwrap();
                woke.recv_timeout(std::time::Duration::from_secs(10)).expect("the frame is woken");
                let settled = job.settle(&mut settings, &mut card, safe_start);
                let level = chosen.unwrap_or(if restoring { Preset::Medium } else { Preset::Potato });
                let what = format!("restoring {restoring}, chosen {chosen:?}");
                assert_eq!(settled.save.is_none(), chosen.is_some(), "{what}");
                assert_eq!(Preset::matching(&settings), Some(level), "drawn with, {what}");
                assert_eq!(Preset::matching(&settings.to_saved()), Some(level), "saved, {what}");
                if !restoring {
                    assert_eq!(read_backup(&path), Some(Backup::read(&own)), "the user's own kept aside, {what}");
                }
            }
        }
        assert!(crate::saves::wait_for(&queue, std::time::Duration::from_secs(10)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A user on Potato since an earlier Use, in a launch a test variable
    /// draws with more: Use never writes their Potato level over the settings
    /// that Use kept aside.
    #[test]
    fn use_over_a_variables_level_never_keeps_the_users_potato_aside() {
        let (dir, queue, path) = files();
        let mut high = crate::settings::Settings::default();
        Preset::High.apply(&mut high);
        for kept in [false, true] {
            if kept {
                write_backup(&path, &Backup::read(&high)).unwrap();
            }
            let mut settings = crate::settings::Settings::default();
            Preset::Potato.apply(&mut settings);
            settings.hold_over(|s| Preset::Medium.apply(s));
            let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Offer));
            let (done, woke) = woken();
            assert!(use_safe_graphics(&mut settings, &mut job, &mut card, (&queue, &path), false, done));
            woke.recv_timeout(std::time::Duration::from_secs(10)).expect("the frame is woken");
            assert!(job.settle(&mut settings, &mut card, safe_start).shown);
            assert_eq!(Preset::matching(&settings), Some(Preset::Potato), "this launch too");
            assert_eq!(Preset::matching(&settings.to_saved()), Some(Preset::Potato));
            assert_eq!(read_backup(&path), kept.then(|| Backup::read(&high)), "nothing written");
            assert_eq!(card, kept.then_some(SafeGraphics::Active), "the way back to what is kept");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The safe graphics forced (GPU losses, `--safe`) keep the settings
    /// aside unless the Potato level would change nothing of them: a level,
    /// a Weather quality or a saved profile set by hand after an earlier
    /// safe session replaces the settings kept then, so that Restore gives
    /// back what was chosen since, not the older one.
    #[test]
    fn forced_safe_graphics_keep_a_level_set_by_hand_aside() {
        use crate::weather::WeatherQuality;
        let on_potato = |s: &crate::settings::Settings| !potato_changes_nothing(s);
        let mut settings = crate::settings::Settings::default();
        Preset::Potato.apply(&mut settings);
        assert!(!on_potato(&settings), "on Potato as it left them: nothing to keep aside");
        for level in [Preset::Low, Preset::Medium, Preset::High, Preset::Deluxe] {
            let mut settings = crate::settings::Settings::default();
            level.apply(&mut settings);
            assert!(on_potato(&settings), "{level:?}");
        }
        // only the Weather quality chosen since, on Potato
        let mut weather = settings.clone();
        weather.weather.quality = WeatherQuality::High;
        assert!(on_potato(&weather), "a Weather quality set by hand");
        // a saved profile with the Potato level's values, selected since
        let mut profile = settings.clone();
        let saved = crate::graphics_presets::saved::Saved::capture(&profile);
        profile.graphics_saved.insert("Jane Doe's light".into(), saved);
        profile.graphics_saved_active = Some("Jane Doe's light".into());
        assert_eq!(Preset::matching(&profile), Some(Preset::Potato));
        assert!(on_potato(&profile), "a saved profile selected by hand");
        // a value the level page rounds, or one of an effect switched off:
        // the level still matches, but Potato would write over it
        let mut rounded = settings.clone();
        rounded.draw_distance += 0.2;
        assert_eq!(Preset::matching(&rounded), Some(Preset::Potato));
        assert!(on_potato(&rounded), "a value the level page rounds");
        let mut hidden = settings.clone();
        assert!(!hidden.bloom, "Potato switches the bloom off");
        hidden.bloom_strength += 0.5;
        assert_eq!(Preset::matching(&hidden), Some(Preset::Potato));
        assert!(on_potato(&hidden), "the strength of an effect switched off");
    }

    /// The login card's Use, a step on the save queue like the forced safe
    /// graphics: the settings at the click written there, and the Potato
    /// level applied only once they are, so no save of the settings meanwhile
    /// (another option, the one at exit) holds it without them; a backup
    /// refused changes nothing. CodeRabbit on #6669: a level chosen in
    /// Preferences before the answer cancelled the Use, and the cancellation
    /// removed the backup it had just written over the one kept before,
    /// leaving none: the backup now stays.
    #[test]
    fn use_applies_the_potato_level_once_the_backup_is_written() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        let high = Backup::read(&settings);
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Offer));
        let go = hold(&queue);
        let (done, woke) = woken();
        choose(&mut job, &settings, &mut card, (&queue, &path), done);
        assert_eq!(card, None, "the card hidden until the backup answers");
        assert!(job.busy(), "another Use or a Restore meanwhile is ignored");
        assert_eq!(job.settle(&mut settings, &mut card, safe_start), Settled::default());
        assert_eq!(Backup::read(&settings), high, "nothing applied before the backup");
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        let settled = job.settle(&mut settings, &mut card, safe_start);
        assert_eq!(
            settled,
            Settled {
                shown: true,
                save: Some(Save::Plain)
            }
        );
        assert_eq!(Preset::matching(&settings), Some(Preset::Potato));
        assert_eq!(card, Some(SafeGraphics::Active));
        assert_eq!(read_backup(&path), Some(high.clone()));
        // the scene of the finding: settings kept aside before, a Weather
        // quality chosen on Potato, Use, then Medium in Preferences before
        // the answer: nothing applied, Medium stays, and the backup the Use
        // wrote stays too
        settings.weather.quality = crate::weather::WeatherQuality::High;
        let at_click = Backup::read(&settings);
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Offer));
        let go = hold(&queue);
        let (done, woke) = woken();
        choose(&mut job, &settings, &mut card, (&queue, &path), done);
        Preset::Medium.apply(&mut settings);
        let medium = Backup::read(&settings);
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        let settled = job.settle(&mut settings, &mut card, safe_start);
        assert_eq!(settled, Settled { shown: true, save: None });
        assert_eq!(card, None);
        assert_eq!(Backup::read(&settings), medium, "the level chosen since stays");
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert_eq!(read_backup(&path), Some(at_click), "a backup is left");
        // refused (a folder that cannot hold the file): nothing changes
        let missing = dir.join("missing").join(FILE);
        Preset::High.apply(&mut settings);
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Offer));
        let (done, woke) = woken();
        choose(&mut job, &settings, &mut card, (&queue, &missing), done);
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        let settled = job.settle(&mut settings, &mut card, safe_start);
        assert_eq!(settled, Settled { shown: true, save: None });
        assert_eq!(Backup::read(&settings), high, "nothing replaced");
        assert_eq!(card, None);
        assert!(!older_mark(&missing).exists(), "nothing replaced: no older mark");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A Use's write still under way when the safe graphics are forced, or
    /// when the card's Restore or Stay removes the file: what is asked after
    /// it lands after it, so the older backup never replaces the newer one
    /// nor comes back once removed.
    #[test]
    fn the_backup_writes_and_removals_land_in_the_order_asked() {
        use std::time::Duration;
        let dir = std::env::temp_dir().join(format!("aurora-safe-graphics-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let (queue, path) = (dir.join("settings.json"), dir.join(FILE));
        let mut settings = crate::settings::Settings::default();
        Preset::Deluxe.apply(&mut settings);
        let older = Backup::read(&settings);
        Preset::High.apply(&mut settings);
        let newer = Backup::read(&settings);
        // a Use's write under way, held until the test lets it go
        let held = |path: std::path::PathBuf, backup: Backup| {
            let (started_tx, started_rx) = std::sync::mpsc::channel();
            let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
            crate::saves::in_turn(&queue, move || {
                let _ = started_tx.send(());
                let _ = go_rx.recv_timeout(Duration::from_secs(10));
                write_backup(&path, &backup).expect("written");
            });
            started_rx.recv_timeout(Duration::from_secs(10)).expect("under way");
            go_tx
        };
        let go = held(path.clone(), older.clone());
        // the forced safe graphics' backup, asked meanwhile on a level set
        // by hand: it finds the Use's and replaces it
        let forced = queue_keep_aside(&queue, &path, false, newer.clone(), "in a test", || {});
        go.send(()).unwrap();
        let forced = forced.recv_timeout(Duration::from_secs(10)).expect("answered");
        assert!(matches!(forced, Forced::Written { replaced: true }), "{forced:?}");
        assert_eq!(read_backup(&path), Some(newer.clone()), "the newer backup lands last");
        // Restore or Stay while a write is under way: the file stays removed
        let go = held(path.clone(), newer.clone());
        remove_backup(&queue, path.clone());
        go.send(()).unwrap();
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert!(!path.exists(), "a removed backup does not come back");
        // the safe graphics forced on a level set by hand while a Stay's
        // removal waits: the file is found removed, and the settings are
        // kept aside again, not lost to the removal that lands after the
        // check
        write_backup(&path, &older).expect("written");
        let go = held(path.clone(), older.clone());
        remove_backup(&queue, path.clone());
        let forced = queue_keep_aside(&queue, &path, false, newer.clone(), "in a test", || {});
        go.send(()).unwrap();
        let forced = forced.recv_timeout(Duration::from_secs(10)).expect("answered");
        assert!(matches!(forced, Forced::Written { replaced: false }), "{forced:?}");
        assert_eq!(read_backup(&path), Some(newer.clone()));
        // nothing ahead, settings kept aside on Potato: they stay
        Preset::Potato.apply(&mut settings);
        let on_potato = Backup::read(&settings);
        let forced = keep_aside_now(&queue, &path, true, on_potato.clone());
        assert!(matches!(forced, Forced::KeptAlready { older: false }), "{forced:?}");
        assert_eq!(read_backup(&path), Some(newer));
        // none kept, on Potato: nothing written (it would hold the Potato
        // level as the user's settings)
        std::fs::remove_file(&path).unwrap();
        let forced = keep_aside_now(&queue, &path, true, on_potato);
        assert!(matches!(forced, Forced::Unchanged), "{forced:?}");
        assert!(!path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Restore lets the settings kept aside go only once the settings they
    /// gave back are saved, in turn after the saves under way: a save that
    /// fails keeps them, for the card to offer them again at the next start.
    #[test]
    fn restore_removes_the_backup_only_once_the_settings_are_saved() {
        use std::time::Duration;
        let dir = std::env::temp_dir().join(format!("aurora-safe-graphics-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let (queue, path) = (dir.join("settings.json"), dir.join(FILE));
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        write_backup(&path, &Backup::read(&settings)).expect("written");
        // a save of the settings under way, held until the test lets it go
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        crate::saves::replace(queue.clone(), move || {
            let _ = started_tx.send(());
            let _ = go_rx.recv_timeout(Duration::from_secs(10));
        });
        started_rx.recv_timeout(Duration::from_secs(10)).expect("under way");
        let removed = path.clone();
        settings
            .clone()
            .write_in_turn(&SETTINGS_OWED, queue.clone(), move || remove_now(&removed));
        // a newer save of the settings asked meanwhile does not drop it
        crate::saves::replace(queue.clone(), || {});
        assert!(path.exists(), "kept while the settings are not saved");
        go_tx.send(()).unwrap();
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert!(queue.exists(), "the settings given back are saved");
        assert!(!path.exists(), "then the file goes");
        // the settings cannot be saved (their folder is a file): it stays
        write_backup(&path, &Backup::read(&settings)).expect("written");
        let blocked = path.join("settings.json");
        let removed = path.clone();
        // (its own owed writes: one refused stays owed, and would refuse
        // the others' too)
        static BLOCKED: crate::save_retry::OwedFiles = crate::save_retry::OwedFiles::new("aurora-test-safe-graphics-blocked", "settings");
        settings.write_in_turn(&BLOCKED, blocked.clone(), move || remove_now(&removed));
        assert!(crate::saves::wait_for(&blocked, Duration::from_secs(10)));
        assert!(read_backup(&path).is_some(), "kept for the next start");
        // its retry ends before the folder goes
        BLOCKED.finish_within(Duration::from_secs(10));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Codex on #6669: the safe graphics forced while a Use's backup was
    /// under way, on Potato already, found its backup kept and dropped the
    /// Use's answer, which would have shown the way back: the card was left
    /// empty, with settings kept aside and no Restore.
    #[test]
    fn forced_safe_graphics_show_the_way_back_whenever_settings_are_kept() {
        let kept = Forced::KeptAlready { older: false };
        // a Use overtaken (card hidden meanwhile), or an offer still shown
        assert_eq!(card_after_forced(None, &kept, false), Some(SafeGraphics::Active));
        assert_eq!(
            card_after_forced(Some(SafeGraphics::Offer), &kept, false),
            Some(SafeGraphics::Active)
        );
        assert_eq!(
            card_after_forced(Some(SafeGraphics::Active), &kept, false),
            Some(SafeGraphics::Active)
        );
        // `--safe`'s card says it was asked
        assert_eq!(
            card_after_forced(Some(SafeGraphics::Asked), &kept, false),
            Some(SafeGraphics::Asked)
        );
        for replaced in [false, true] {
            let written = Forced::Written { replaced };
            assert_eq!(card_after_forced(None, &written, false), Some(SafeGraphics::Active));
            assert_eq!(
                card_after_forced(Some(SafeGraphics::Offer), &written, false),
                Some(SafeGraphics::Active)
            );
        }
        // not written over settings kept before (a Use's, overtaken): they
        // stay, and so does the way back, said as older settings
        let failed = |kept| Forced::Failed {
            error: std::io::Error::other("refused"),
            kept,
        };
        let older = older_after_forced(&failed(true), false);
        assert_eq!(card_after_forced(None, &failed(true), older), Some(SafeGraphics::Older));
        assert_eq!(
            card_after_forced(Some(SafeGraphics::Asked), &failed(true), older),
            Some(SafeGraphics::Older)
        );
        // nothing kept aside: nothing to restore, and the card says so
        // (forced_safe_graphics_that_keep_nothing_leave_no_offer)
        let older = older_after_forced(&failed(false), false);
        assert_eq!(card_after_forced(None, &failed(false), older), Some(SafeGraphics::NotKept));
    }

    /// CodeRabbit on #6669: forced safe graphics that could not keep the
    /// current settings aside over older ones said so for that session
    /// only; after a restart, a `--safe` start on Potato kept the older ones
    /// and its card said the user's settings were kept. The mark beside the
    /// file carries the word across the restart, until the file is
    /// replaced, restored or dropped.
    #[test]
    fn the_older_settings_warning_outlives_a_restart() {
        use std::time::Duration;
        let dir = std::env::temp_dir().join(format!("aurora-safe-graphics-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let (queue, path) = (dir.join("settings.json"), dir.join(FILE));
        let mut settings = crate::settings::Settings::default();
        Preset::Deluxe.apply(&mut settings);
        let older = Backup::read(&settings);
        write_backup(&path, &older).expect("written");
        assert!(!kept_older(&path), "kept as they were: not older");
        // the forced write over them failed: they stay, marked older
        assert!(kept_after_failure(&path));
        assert!(kept_older(&path));
        assert_eq!(read_backup(&path), Some(older.clone()), "the file is not touched");
        // the next session starts with `--safe` on Potato (no word of its
        // own yet): the older ones stay, and the card still says so
        Preset::Potato.apply(&mut settings);
        let forced = keep_aside_now(&queue, &path, potato_changes_nothing(&settings), Backup::read(&settings));
        assert!(matches!(forced, Forced::KeptAlready { older: true }), "{forced:?}");
        let word = older_after_forced(&forced, false);
        assert!(word);
        assert_eq!(card_after_forced(None, &forced, word), Some(SafeGraphics::Older));
        assert_eq!(at_start(false, true, true, word, None), Some(SafeGraphics::Older));
        // or without `--safe`: the way back says so too
        assert_eq!(at_start(false, true, false, kept_older(&path), None), Some(SafeGraphics::Older));
        // replaced: no longer older
        Preset::Medium.apply(&mut settings);
        let forced = keep_aside_now(&queue, &path, potato_changes_nothing(&settings), Backup::read(&settings));
        assert!(matches!(forced, Forced::Written { replaced: true }), "{forced:?}");
        assert!(!kept_older(&path) && !older_mark(&path).exists());
        // restored or dropped: the mark goes with the file
        assert!(kept_after_failure(&path));
        remove_backup(&queue, path.clone());
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert!(!path.exists() && !older_mark(&path).exists());
        // a mark left alone (its file removed by an older build) says
        // nothing, and the next write takes it away
        mark_older(&path);
        assert!(!kept_older(&path));
        write_backup(&path, &older).expect("written");
        assert!(!kept_older(&path) && !older_mark(&path).exists());
        // nothing kept when the write failed: no mark
        std::fs::remove_file(&path).unwrap();
        assert!(!kept_after_failure(&path));
        assert!(!older_mark(&path).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CodeRabbit on #6669: Restore after a read of the file that failed
    /// saved the safe graphics as they were and removed the file, losing
    /// the settings kept aside. They come back only from a file read whole;
    /// otherwise nothing changes and the file stays for another try.
    #[test]
    fn restore_keeps_the_file_it_could_not_read() {
        let dir = std::env::temp_dir().join(format!("aurora-safe-graphics-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(FILE);
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        let kept = Backup::read(&settings);
        Preset::Potato.apply(&mut settings);
        let potato = Backup::read(&settings);
        // no file: nothing to restore
        assert!(matches!(restore_read(&path), Restored::Gone));
        assert_eq!(Backup::read(&settings), potato);
        // a file this version cannot understand (a later one's): kept
        let later = b"{\"draw_distance\": \"far\"}";
        std::fs::write(&path, later).unwrap();
        assert!(matches!(restore_read(&path), Restored::Unread(_)));
        assert_eq!(Backup::read(&settings), potato, "nothing changed");
        assert_eq!(std::fs::read(&path).unwrap(), later, "the file stays");
        // a file that cannot be read (here a folder in its place)
        let unreadable = dir.join("unreadable");
        std::fs::create_dir(&unreadable).unwrap();
        assert!(matches!(restore_read(&unreadable), Restored::Unread(_)));
        assert_eq!(Backup::read(&settings), potato, "nothing changed");
        // read whole: the settings come back
        write_backup(&path, &kept).expect("written");
        let Restored::Done(read) = restore_read(&path) else {
            panic!("read whole")
        };
        read.backup.clone().write(&mut settings);
        assert_eq!(Backup::read(&settings), kept);
        assert_eq!(at_start(false, false, false, false, Some("unread")), Some(SafeGraphics::Unread));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A backup replaces the older one whole, and one that cannot be written
    /// leaves the older one as it was (the caller then applies the forced
    /// Potato level all the same).
    #[test]
    fn a_backup_not_written_leaves_the_older_one() {
        let dir = std::env::temp_dir().join(format!("aurora-safe-graphics-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(FILE);
        let mut settings = crate::settings::Settings::default();
        Preset::Deluxe.apply(&mut settings);
        write_backup(&path, &Backup::read(&settings)).expect("written");
        Preset::High.apply(&mut settings);
        let older = Backup::read(&settings);
        write_backup(&path, &older).expect("replaced");
        assert_eq!(read_backup(&path), Some(older.clone()), "the newer backup replaces the older whole");
        // the folder refuses the new file: the write fails before anything
        // is replaced (Unix only: Windows ignores a read-only folder)
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            Preset::Medium.apply(&mut settings);
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
            // (root creates files in a read-only folder: nothing to check)
            let probe = dir.join("probe");
            let folder_refuses = std::fs::File::create(&probe).is_err();
            let refused = write_backup(&path, &Backup::read(&settings));
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
            if !folder_refuses {
                let _ = std::fs::remove_file(&probe);
                eprintln!("the folder did not refuse new files: skipped");
            } else {
                // a write in place would go through: the existing file
                // stays writable in a read-only folder
                assert!(refused.is_err(), "the backup is written through a new file, not in place");
                assert_eq!(read_backup(&path), Some(older));
                let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
                assert_eq!(left, [std::ffi::OsString::from(FILE)], "no temporary file left");
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The save thread of `queue` held until the test lets it go (the
    /// sender), as a save of the settings under way: what is asked after it
    /// waits.
    fn hold(queue: &std::path::Path) -> std::sync::mpsc::Sender<()> {
        use std::time::Duration;
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        crate::saves::in_turn(queue, move || {
            let _ = started_tx.send(());
            let _ = go_rx.recv_timeout(Duration::from_secs(10));
        });
        started_rx.recv_timeout(Duration::from_secs(10)).expect("under way");
        go_tx
    }

    /// A temporary folder: the settings' save queue and the file in it.
    fn files() -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("aurora-safe-graphics-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let (queue, path) = (dir.join("settings.json"), dir.join(FILE));
        (dir, queue, path)
    }

    /// A woken frame: `done` for [`force`], and the receiver that says so.
    fn woken() -> (impl FnOnce() + Send + 'static, std::sync::mpsc::Receiver<()>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (
            move || {
                let _ = tx.send(());
            },
            rx,
        )
    }

    /// The start's card as `--safe` sees it, no demo.
    fn safe_start(trouble: bool, kept: bool, older: bool, unchanged: bool) -> Option<SafeGraphics> {
        at_start(trouble && !unchanged, kept, !unchanged, older, None)
    }

    /// CodeRabbit on #6669: the forced safe graphics (`--safe`, GPU losses)
    /// waited on the event loop for their backup, only to set the login card
    /// and the log. The Potato level now applies at once, the backup still
    /// lands before the settings are saved (same queue, asked first), and the
    /// card, hidden meanwhile, is settled when the save thread answers.
    #[test]
    fn forced_safe_graphics_apply_at_once_and_settle_the_card_later() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        let before = Backup::read(&settings);
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Offer));
        // a save of the settings under way: the backup waits behind it
        let go = hold(&queue);
        let (done, woke) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        assert_eq!(Preset::matching(&settings), Some(Preset::Potato), "applied with no wait");
        assert_eq!(card, None, "the card hidden until the backup answers");
        assert!(!job.settle(&mut settings, &mut card, safe_start).shown, "no answer yet");
        assert_eq!(card, None);
        assert!(job.busy(), "a Use meanwhile is ignored");
        // the Potato level's save, asked next: it finds the backup written
        let (saved_tx, saved_rx) = std::sync::mpsc::channel();
        let backup = path.clone();
        crate::saves::replace(queue.clone(), move || {
            let _ = saved_tx.send(read_backup(&backup));
        });
        go.send(()).unwrap();
        let found = saved_rx.recv_timeout(Duration::from_secs(10)).expect("saved");
        assert_eq!(found, Some(before.clone()), "the backup lands before the Potato level is saved");
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        assert!(job.settle(&mut settings, &mut card, safe_start).shown);
        assert_eq!(card, Some(SafeGraphics::Active), "the way back, a frame later");
        assert!(!job.busy() && !job.older);
        assert!(!job.settle(&mut settings, &mut card, safe_start).shown, "settled once");
        // the backup cannot be written (no such folder): the Potato level
        // applies all the same, and the card says nothing was kept
        let mut settings = crate::settings::Settings::default();
        Preset::Medium.apply(&mut settings);
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Offer));
        let (done, woke) = woken();
        let missing = dir.join("missing").join(FILE);
        force(&mut settings, &mut job, &mut card, (&queue, &missing), "in a test", done);
        assert_eq!(Preset::matching(&settings), Some(Preset::Potato), "applied though not kept");
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        assert!(job.settle(&mut settings, &mut card, safe_start).shown);
        assert_eq!(card, Some(SafeGraphics::NotKept), "nothing kept aside: no offer, no way back");
        assert!(!job.older);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `--safe` runs before the start's card: the card waits for its
    /// backup's answer and is the start's (Asked), not the forced ones'
    /// (Active); with nothing kept aside, it says so (NotKept), no offer.
    #[test]
    fn a_safe_start_card_waits_for_its_backup() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        let (mut job, mut card) = (Job::default(), None);
        let go = hold(&queue);
        let (done, woke) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        // the start, before the answer
        job.waiting.as_mut().expect("waiting").start = Some(true);
        assert!(!job.settle(&mut settings, &mut card, safe_start).shown);
        assert_eq!(card, None);
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        assert!(job.settle(&mut settings, &mut card, safe_start).shown);
        assert_eq!(card, Some(SafeGraphics::Asked), "said as asked, after trouble too");
        // over older settings it could not replace: said as older
        mark_older(&path);
        let (mut job, mut card) = (Job::default(), None);
        let (done, woke) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        job.waiting.as_mut().expect("waiting").start = Some(false);
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        assert!(job.settle(&mut settings, &mut card, safe_start).shown);
        assert_eq!(card, Some(SafeGraphics::Older));
        assert!(job.older);
        // nothing could be kept aside: the card says so, after trouble too
        for (trouble, expected) in [(true, Some(SafeGraphics::NotKept)), (false, Some(SafeGraphics::NotKept))] {
            Preset::High.apply(&mut settings);
            let (mut job, mut card) = (Job::default(), None);
            let (done, woke) = woken();
            let missing = dir.join("missing").join(FILE);
            force(&mut settings, &mut job, &mut card, (&queue, &missing), "in a test", done);
            job.waiting.as_mut().expect("waiting").start = Some(trouble);
            woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
            assert!(job.settle(&mut settings, &mut card, safe_start).shown);
            assert_eq!(card, expected, "trouble: {trouble}");
            assert!(!job.older);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The login card's Restore, as the App asks it: the read queued, the
    /// card hidden until it answers.
    fn restore(
        job: &mut Job,
        settings: &crate::settings::Settings,
        card: &mut Option<SafeGraphics>,
        files: (&std::path::Path, &std::path::Path),
        done: impl FnOnce() + Send + 'static,
    ) {
        let answer = queue_restore(files.0, files.1.to_owned(), done);
        let at_click = Box::new(Backup::read(settings));
        job.queued(
            Step::Restore {
                answer,
                at_click,
                overtaken: false,
            },
            card,
        );
    }

    /// The forced safe graphics while a Use, another forced one, Keep or
    /// Stay is under way: they overtake a Use (its failure no longer puts
    /// its settings back over their Potato level), the answers settle in
    /// the order asked, and no answer comes after Stay to bring a card or a
    /// removed backup back.
    #[test]
    fn forced_safe_graphics_unanswered_meet_the_card_choices() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        let high = Backup::read(&settings);
        // a Use under way, then forced safe graphics twice: the Use's backup
        // stays (the second and third find it, on Potato)
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Offer));
        let go = hold(&queue);
        choose(&mut job, &settings, &mut card, (&queue, &path), || {});
        let (done, woke) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        let (done, woke2) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        assert_eq!(job.waiting.as_ref().map(|w| w.steps.len()), Some(3));
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        woke2.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        assert!(job.settle(&mut settings, &mut card, safe_start).shown);
        assert_eq!(card, Some(SafeGraphics::Active));
        assert_eq!(read_backup(&path), Some(high.clone()));
        // a Use refused, overtaken by forced safe graphics: their Potato
        // level stays, and the card says nothing could be kept
        let (missing_dir, missing_queue, _) = files();
        let missing = missing_dir.join("missing").join(FILE);
        let mut lost = crate::settings::Settings::default();
        Preset::Medium.apply(&mut lost);
        let (mut job, mut lost_card) = (Job::default(), Some(SafeGraphics::Offer));
        let go = hold(&missing_queue);
        choose(&mut job, &lost, &mut lost_card, (&missing_queue, &missing), || {});
        let (done, woke) = woken();
        force(&mut lost, &mut job, &mut lost_card, (&missing_queue, &missing), "in a test", done);
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        let settled = job.settle(&mut lost, &mut lost_card, safe_start);
        assert_eq!(settled, Settled { shown: true, save: None });
        assert_eq!(Preset::matching(&lost), Some(Preset::Potato));
        assert_eq!(lost_card, Some(SafeGraphics::NotKept));
        std::fs::remove_dir_all(missing_dir).unwrap();
        // Keep on the card they hid: they settle from no card, the way back
        Preset::Low.apply(&mut settings);
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Offer));
        let go = hold(&queue);
        let (done, woke) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        job.declined();
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        assert!(job.settle(&mut settings, &mut card, safe_start).shown);
        assert_eq!(card, Some(SafeGraphics::Active));
        // Stay while the forced backup is unanswered: its removal lands
        // after the backup, and the late answer brings no card back
        let (mut job, mut card) = (Job::default(), None);
        Preset::High.apply(&mut settings);
        let go = hold(&queue);
        let (done, woke) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        job = Job::default();
        remove_backup(&queue, path.clone());
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert!(!path.exists(), "removed after the forced backup, not before");
        assert!(!job.settle(&mut settings, &mut card, safe_start).shown);
        assert_eq!(card, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CodeRabbit on #6669: Restore waited on the frame for the save queue
    /// (up to 3 s) and then read the file there (up to 1 s while another
    /// program holds it). The read now runs on the save queue, after the
    /// writes asked before it, and the frame takes the answer: the settings
    /// back and the file removed once they are saved, the file kept when it
    /// cannot be read, nothing restored over settings changed meanwhile or
    /// over forced safe graphics asked since. A file another viewer of the
    /// user kept aside after the read is never removed.
    #[test]
    fn restore_reads_the_file_on_the_save_queue() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        let high = Backup::read(&settings);
        write_backup(&path, &high).expect("written");
        let high_kept = load_kept(&path).expect("read");
        Preset::Potato.apply(&mut settings);
        // a save under way: the read waits behind it, the frame does not
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Active));
        let go = hold(&queue);
        let (done, woke) = woken();
        restore(&mut job, &settings, &mut card, (&queue, &path), done);
        assert_eq!(card, None, "hidden until the file is read");
        assert!(job.busy());
        assert_eq!(job.settle(&mut settings, &mut card, safe_start), Settled::default());
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        let settled = job.settle(&mut settings, &mut card, safe_start);
        assert_eq!(
            settled,
            Settled {
                shown: true,
                save: Some(Save::ThenRemoveBackup(Box::new(high_kept.clone())))
            }
        );
        assert_eq!(Backup::read(&settings), high, "the settings kept aside are back");
        assert_eq!(card, None);
        // the App saves them, then the file goes
        let (removed, restored) = (path.clone(), high_kept.clone());
        settings
            .clone()
            .write_in_turn(&SETTINGS_OWED, queue.clone(), move || remove_restored(&removed, &restored));
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert!(!path.exists());
        // another viewer of the user kept its own settings aside after the
        // read: they stay
        let mut other = crate::settings::Settings::default();
        Preset::Low.apply(&mut other);
        write_backup(&path, &Backup::read(&other)).expect("written");
        let (removed, restored) = (path.clone(), high_kept.clone());
        settings
            .clone()
            .write_in_turn(&SETTINGS_OWED, queue.clone(), move || remove_restored(&removed, &restored));
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert_eq!(read_backup(&path), Some(Backup::read(&other)), "not the one restored: kept");
        std::fs::remove_file(&path).unwrap();
        // the file cannot be understood (a later version's): it stays, and
        // the card says so
        Preset::Potato.apply(&mut settings);
        let potato = Backup::read(&settings);
        std::fs::write(&path, b"{\"draw_distance\": \"far\"}").unwrap();
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Active));
        let (done, woke) = woken();
        restore(&mut job, &settings, &mut card, (&queue, &path), done);
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        let settled = job.settle(&mut settings, &mut card, safe_start);
        assert_eq!(settled, Settled { shown: true, save: None });
        assert_eq!(card, Some(SafeGraphics::Unread));
        assert_eq!(Backup::read(&settings), potato, "nothing changed");
        assert!(path.exists(), "kept for another try");
        // settings changed while the file was read: nothing restored over
        // them, the way back as it was
        write_backup(&path, &high).expect("written");
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Active));
        let go = hold(&queue);
        let (done, woke) = woken();
        restore(&mut job, &settings, &mut card, (&queue, &path), done);
        settings.weather.quality = crate::weather::WeatherQuality::High;
        let changed = Backup::read(&settings);
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        let settled = job.settle(&mut settings, &mut card, safe_start);
        assert_eq!(settled, Settled { shown: true, save: None });
        assert_eq!(Backup::read(&settings), changed);
        assert_eq!(card, Some(SafeGraphics::Active));
        assert!(path.exists());
        // forced safe graphics asked while the read waits: their Potato
        // level stays, and the file with it
        Preset::Potato.apply(&mut settings);
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Active));
        let go = hold(&queue);
        restore(&mut job, &settings, &mut card, (&queue, &path), || {});
        let (done, woke) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        let settled = job.settle(&mut settings, &mut card, safe_start);
        assert_eq!(settled, Settled { shown: true, save: None });
        assert_eq!(Preset::matching(&settings), Some(Preset::Potato));
        assert_eq!(card, Some(SafeGraphics::Active));
        assert_eq!(read_backup(&path), Some(high.clone()), "kept, for the way back");
        // no file any more: nothing restored, and the card goes; a file
        // another viewer kept aside since the read stays
        std::fs::remove_file(&path).unwrap();
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Active));
        let (done, woke) = woken();
        restore(&mut job, &settings, &mut card, (&queue, &path), done);
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        write_backup(&path, &high).expect("written");
        let settled = job.settle(&mut settings, &mut card, safe_start);
        assert_eq!(settled, Settled { shown: true, save: None });
        assert_eq!(card, None);
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert!(path.exists(), "not removed: it is not the file read");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CodeRabbit on #6669: two viewers of one user share the file, and
    /// Restore's check of it and its removal could fall either side of the
    /// other viewer's write. Every write and removal takes the lock between
    /// the viewers: the check waits for the other's write, sees its
    /// settings, and keeps them.
    #[test]
    fn restore_never_removes_a_backup_another_viewer_writes() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        let high = Backup::read(&settings);
        write_backup(&path, &high).expect("written");
        // the other viewer holds the lock: the removal waits for it (or,
        // on a test machine slow enough to pass the wait, gives up: the
        // file stays either way, so nothing here hangs on timing)
        let other = lock_between_viewers(&path, Duration::ZERO).expect("the lock is free");
        let (removed, restored) = (path.clone(), load_kept(&path).expect("read"));
        crate::saves::in_turn(&queue, move || remove_restored(&removed, &restored));
        assert!(path.exists());
        // it keeps its own settings aside, then lets the lock go
        let mut low = crate::settings::Settings::default();
        Preset::Low.apply(&mut low);
        write_backup(&path, &Backup::read(&low)).expect("written");
        drop(other);
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert_eq!(read_backup(&path), Some(Backup::read(&low)), "the other viewer's backup stays");
        // CodeRabbit on #6669: the other viewer keeps the same settings
        // aside again between Restore's read and its cleanup: another
        // write of them, which stays
        let read = load_kept(&path).expect("read");
        write_backup(&path, &Backup::read(&low)).expect("written");
        let again = load_kept(&path).expect("read");
        assert_eq!(again.backup, read.backup, "the same settings");
        let (removed, restored) = (path.clone(), read);
        crate::saves::in_turn(&queue, move || remove_restored(&removed, &restored));
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert_eq!(
            load_kept(&path).ok(),
            Some(again.clone()),
            "the identical backup published since stays"
        );
        // the write Restore read goes, under the lock
        let (removed, restored) = (path.clone(), again);
        crate::saves::in_turn(&queue, move || remove_restored(&removed, &restored));
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert!(!path.exists());
        // a file an earlier version wrote, without the id: told by its
        // settings, as before
        std::fs::write(&path, serde_json::to_vec_pretty(&high).unwrap()).unwrap();
        let read = load_kept(&path).expect("read");
        assert_eq!(read.id, None);
        let (removed, restored) = (path.clone(), read);
        crate::saves::in_turn(&queue, move || remove_restored(&removed, &restored));
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert!(!path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Codex on #6669: Stay's removal, or a level set back by hand's at
    /// start, waited on the save queue while another viewer of the user
    /// kept its own settings aside, then removed them. A removal now takes
    /// only the write this viewer saw last.
    #[test]
    fn stay_never_removes_a_backup_another_viewer_writes_meanwhile() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        write_backup(&path, &Backup::read(&settings)).expect("written");
        // Stay, behind a save under way; the other viewer writes meanwhile
        let go = hold(&queue);
        remove_backup(&queue, path.clone());
        let mut low = crate::settings::Settings::default();
        Preset::Low.apply(&mut low);
        let other = Kept {
            backup: Backup::read(&low),
            id: Some(7),
        };
        crate::atomic_file::write(&path, &serde_json::to_vec_pretty(&other).unwrap()).unwrap();
        go.send(()).unwrap();
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert_eq!(load_kept(&path).ok(), Some(other), "the other viewer's backup stays");
        // once this viewer has seen it (the next start), it goes
        note_found(&queue, path.clone(), read_seen(&path));
        remove_backup(&queue, path.clone());
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert!(!path.exists());
        // a file this viewer cannot read (a later version's), seen so and
        // still so: two failed reads do not make it the same write, so it
        // stays
        std::fs::write(&path, b"{\"draw_distance\": \"far\"}").unwrap();
        note_found(&queue, path.clone(), read_seen(&path));
        remove_backup(&queue, path.clone());
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert!(path.exists(), "an unreadable file is kept");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CodeRabbit on #6669: the start read the file and decided, then the
    /// save queue read it again for the target of the start's cleanup and
    /// of Stay: a write another viewer made in between was removed. The
    /// target is the write the start's own read found.
    #[test]
    fn the_start_removes_only_the_write_it_read() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        write_backup(&path, &Backup::read(&settings)).expect("written");
        // the start reads X and decides to drop it (a level set back by
        // hand); another viewer publishes Y before the queued steps run
        let go = hold(&queue);
        let found = read_seen(&path);
        assert!(matches!(found, Seen::Write(_)));
        let mut low = crate::settings::Settings::default();
        Preset::Low.apply(&mut low);
        let other = Kept {
            backup: Backup::read(&low),
            id: Some(7),
        };
        crate::atomic_file::write(&path, &serde_json::to_vec_pretty(&other).unwrap()).unwrap();
        note_found(&queue, path.clone(), found);
        remove_backup(&queue, path.clone());
        go.send(()).unwrap();
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert_eq!(load_kept(&path).ok(), Some(other.clone()), "Y stays");
        // Stay on the card the start showed: the same target, Y stays
        remove_backup(&queue, path.clone());
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert_eq!(load_kept(&path).ok(), Some(other), "Y still stays");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Codex on #6669: forced safe graphics that could not have the lock
    /// decided from `exists()` and recorded nothing, so the card's Stay had
    /// no target and the backup came back at the next start. The card is
    /// about the write that read found.
    #[test]
    fn forced_safe_graphics_without_the_lock_still_let_stay_drop_the_backup() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        // a backup from an earlier session: this viewer has seen nothing
        let mut high = crate::settings::Settings::default();
        Preset::High.apply(&mut high);
        let earlier = Kept {
            backup: Backup::read(&high),
            id: Some(9),
        };
        crate::atomic_file::write(&path, &serde_json::to_vec_pretty(&earlier).unwrap()).unwrap();
        let held = lock_between_viewers(&path, Duration::ZERO).expect("the lock is free");
        let mut medium = crate::settings::Settings::default();
        Preset::Medium.apply(&mut medium);
        let forced = keep_aside_now(&queue, &path, false, Backup::read(&medium));
        assert!(matches!(forced, Forced::Failed { kept: true, .. }), "{forced:?}");
        drop(held);
        // Stay on the card that says so, once the lock is free
        remove_backup(&queue, path.clone());
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert!(!path.exists(), "the backup the card was about is dropped");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CodeRabbit on #6669: a Restore read refused for a moment (another
    /// program held the file) lost the write Stay removes, so Stay then
    /// kept the same file. Restore's read no longer changes it.
    #[test]
    fn a_restore_read_refused_for_a_moment_keeps_what_stay_removes() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        write_backup(&path, &Backup::read(&settings)).expect("written");
        // a read refused for a moment (the file another program's), then
        // the same file again: Stay removes it
        let written = std::fs::read(&path).unwrap();
        std::fs::write(&path, b"{\"draw_distance\": \"far\"}").unwrap();
        assert!(matches!(restore_read(&path), Restored::Unread(_)));
        std::fs::write(&path, &written).unwrap();
        remove_backup(&queue, path.clone());
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert!(!path.exists(), "the same write: removed");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CodeRabbit on #6669: a Restore read whose Restore is not applied
    /// pointed Stay at the write it read, another viewer's: Stay still
    /// takes only the write this viewer saw, which is gone.
    #[test]
    fn a_restore_not_applied_never_retargets_stay() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        write_backup(&path, &Backup::read(&settings)).expect("written");
        let mut low = crate::settings::Settings::default();
        Preset::Low.apply(&mut low);
        let other = Kept {
            backup: Backup::read(&low),
            id: Some(7),
        };
        crate::atomic_file::write(&path, &serde_json::to_vec_pretty(&other).unwrap()).unwrap();
        assert!(matches!(restore_read(&path), Restored::Done(_)));
        remove_backup(&queue, path.clone());
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert_eq!(load_kept(&path).ok(), Some(other), "the other viewer's backup stays");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CodeRabbit on #6669: a lock another viewer held past the wait let the
    /// step go on without it. Now nothing touches the file or its mark
    /// without the lock: the step fails as it would on the disk's refusal (a
    /// write refused, a removal that leaves the file for the next start),
    /// and the save queue goes on.
    #[test]
    fn without_the_lock_between_viewers_nothing_is_touched() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        let high = Backup::read(&settings);
        write_backup(&path, &high).expect("written");
        let high_kept = load_kept(&path).expect("read");
        let held = lock_between_viewers(&path, Duration::ZERO).expect("the lock is free");
        assert!(
            lock_between_viewers(&path, Duration::from_millis(50)).is_err(),
            "given up after the wait"
        );
        let mut medium = crate::settings::Settings::default();
        Preset::Medium.apply(&mut medium);
        let medium = Backup::read(&medium);
        // a Use: its write refused, nothing applied
        let written = queue_backup(&queue, path.clone(), medium.clone(), || {})
            .recv_timeout(Duration::from_secs(10))
            .expect("the save thread answers");
        assert!(written.is_err());
        // forced safe graphics: a write refused over the settings kept
        // before, which stay, older (no mark without the lock)
        let forced = keep_aside_now(&queue, &path, false, medium.clone());
        assert!(matches!(forced, Forced::Failed { kept: true, .. }), "{forced:?}");
        assert!(!older_mark(&path).exists());
        // Stay's removal, and Restore's: the file stays
        remove_backup(&queue, path.clone());
        let (removed, restored) = (path.clone(), high_kept);
        crate::saves::in_turn(&queue, move || remove_restored(&removed, &restored));
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert_eq!(read_backup(&path), Some(high.clone()), "untouched");
        // nothing kept before: a write refused with none kept
        std::fs::remove_file(&path).unwrap();
        let forced = keep_aside_now(&queue, &path, false, medium);
        assert!(matches!(forced, Forced::Failed { kept: false, .. }), "{forced:?}");
        assert!(!path.exists());
        drop(held);
        assert!(lock_between_viewers(&path, Duration::ZERO).is_ok(), "free again");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CodeRabbit on #6669: a Restore chosen just before quitting, whose
    /// answer the frame had not taken, was dropped at exit, and its answer
    /// was not taken during the exit's wait for the saves either. The exit
    /// takes it within that wait; one that does not come in time applies
    /// nothing and keeps the file.
    #[test]
    fn a_restore_answered_during_the_exit_wait_is_taken() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        let high = Backup::read(&settings);
        write_backup(&path, &high).expect("written");
        let high_kept = load_kept(&path).expect("read");
        Preset::Potato.apply(&mut settings);
        let potato = Backup::read(&settings);
        // the queue answers after the exit began waiting
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Active));
        let go = hold(&queue);
        restore(&mut job, &settings, &mut card, (&queue, &path), || {});
        let late = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            go.send(()).unwrap();
        });
        let mut save = None;
        let (_, answered) = settle_within(
            Duration::from_secs(10),
            || {
                let settled = job.settle(&mut settings, &mut card, safe_start);
                save = save.take().or(settled.save);
                job.busy()
            },
            |time| exit_nap(&queue, time),
        );
        late.join().unwrap();
        assert!(answered);
        assert_eq!(save, Some(Save::ThenRemoveBackup(Box::new(high_kept))));
        assert_eq!(Backup::read(&settings), high, "the settings saved at exit are the ones restored");
        // no answer within the wait: nothing applied, the file stays
        Preset::Potato.apply(&mut settings);
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Active));
        let go = hold(&queue);
        restore(&mut job, &settings, &mut card, (&queue, &path), || {});
        let (spent, answered) = settle_within(
            Duration::from_millis(50),
            || {
                assert_eq!(job.settle(&mut settings, &mut card, safe_start), Settled::default());
                job.busy()
            },
            |time| exit_nap(&queue, time),
        );
        assert!(!answered);
        assert!(spent >= Duration::from_millis(50));
        assert_eq!(Backup::read(&settings), potato, "nothing applied");
        go.send(()).unwrap();
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert_eq!(read_backup(&path), Some(high), "kept for the next start");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CodeRabbit on #6669: an answer that came after the user set another
    /// level in Preferences (a `--safe` start's, a forced one's) still showed
    /// a card saying the safe graphics are on. The card is checked against
    /// the level once the answers are in.
    #[test]
    fn a_late_answer_shows_no_safe_card_once_another_level_is_set() {
        use std::time::Duration;
        for card in [
            SafeGraphics::Active,
            SafeGraphics::Asked,
            SafeGraphics::Older,
            SafeGraphics::NotKept,
            SafeGraphics::Unread,
        ] {
            assert_eq!(shown_on(Some(card), Some(Preset::Medium)), None, "{card:?}");
            assert_eq!(shown_on(Some(card), None), None, "{card:?}: a custom level");
            assert_eq!(shown_on(Some(card), Some(Preset::Potato)), Some(card));
        }
        assert_eq!(shown_on(Some(SafeGraphics::Offer), Some(Preset::Medium)), Some(SafeGraphics::Offer));
        // `--safe`'s answer, Medium chosen before it came
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        let (mut job, mut card) = (Job::default(), None);
        let go = hold(&queue);
        let (done, woke) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        job.waiting.as_mut().expect("waiting").start = Some(false);
        Preset::Medium.apply(&mut settings);
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        assert!(job.settle(&mut settings, &mut card, safe_start).shown);
        assert_eq!(card, None, "Medium stays, and no card says otherwise");
        assert_eq!(Preset::matching(&settings), Some(Preset::Medium));
        assert!(path.exists(), "the settings kept aside stay, for the next start to let go");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The forced safe graphics could not keep the settings aside, and none
    /// were kept before: the Potato level is on, and an offer still shown
    /// would keep it aside as the user's settings on Use, for Restore to
    /// give back. The card says nothing was kept, with no Use and no Restore.
    #[test]
    fn forced_safe_graphics_that_keep_nothing_leave_no_offer() {
        use std::time::Duration;
        let failed = Forced::Failed {
            error: std::io::Error::other("refused"),
            kept: false,
        };
        for card in [
            None,
            Some(SafeGraphics::Offer),
            Some(SafeGraphics::Active),
            Some(SafeGraphics::Asked),
            Some(SafeGraphics::Older),
            Some(SafeGraphics::Unread),
        ] {
            assert_eq!(card_after_forced(card, &failed, false), Some(SafeGraphics::NotKept), "{card:?}");
        }
        // after GPU losses on the login screen, the offer of the last
        // session's trouble shown: the backup cannot be written
        let (dir, queue, _) = files();
        let missing = dir.join("missing").join(FILE);
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Offer));
        let (done, woke) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &missing), "in a test", done);
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        assert!(job.settle(&mut settings, &mut card, safe_start).shown);
        assert_eq!(card, Some(SafeGraphics::NotKept));
        assert_eq!(Preset::matching(&settings), Some(Preset::Potato), "the safe graphics stay on");
        assert!(!missing.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A start after GPU trouble on settings the Potato level would not
    /// change (an earlier session's forced safe graphics that kept nothing,
    /// or the user's own Potato level): no offer, whose Use would keep the
    /// Potato level aside as the user's settings; the way back when
    /// settings are kept aside, else no card.
    #[test]
    fn no_offer_when_the_potato_level_would_change_nothing() {
        let mut settings = crate::settings::Settings::default();
        Preset::Potato.apply(&mut settings);
        let on_potato = potato_changes_nothing(&settings);
        assert!(on_potato);
        assert!(!offered(true, on_potato));
        assert_eq!(at_start(offered(true, on_potato), false, false, false, None), None);
        // settings kept aside: the way back, never an offer over them
        assert_eq!(
            at_start(offered(true, on_potato), true, false, false, None),
            Some(SafeGraphics::Active)
        );
        assert_eq!(
            at_start(offered(true, on_potato), true, false, true, None),
            Some(SafeGraphics::Older)
        );
        // anything the level would change: offered, as before
        for change in [Preset::Low, Preset::High] {
            let mut settings = crate::settings::Settings::default();
            change.apply(&mut settings);
            assert!(offered(true, potato_changes_nothing(&settings)), "{change:?}");
        }
        let mut weather = settings.clone();
        weather.weather.quality = crate::weather::WeatherQuality::High;
        assert!(offered(true, potato_changes_nothing(&weather)), "a Weather quality set by hand");
        assert_eq!(at_start(offered(true, false), false, false, false, None), Some(SafeGraphics::Offer));
        // no trouble: nothing offered either way
        assert!(!offered(false, false));
    }

    /// Codex on #6669: an offer still shown once the settings are the
    /// Potato level (set in Preferences meanwhile, or the demo's offer after
    /// `--safe`) kept the Potato level aside on Use, over the settings kept
    /// before, for Restore to give back. Use now writes nothing then, and
    /// leaves the way back to what is kept, or no card.
    #[test]
    fn use_on_the_potato_level_keeps_nothing_aside() {
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        assert!(!potato_changes_nothing(&settings), "Use goes on");
        Preset::Low.apply(&mut settings);
        assert!(!potato_changes_nothing(&settings), "Use goes on");
        Preset::Potato.apply(&mut settings);
        assert!(potato_changes_nothing(&settings));
        assert_eq!(use_on_potato(true, false, false), Some(SafeGraphics::Active));
        assert_eq!(use_on_potato(true, false, true), Some(SafeGraphics::Older));
        assert_eq!(use_on_potato(true, true, false), Some(SafeGraphics::Asked));
        assert_eq!(use_on_potato(false, false, false), None, "nothing kept: no card");
        assert_eq!(use_on_potato(false, false, true), None, "no older word without a file");
        // a Weather quality the level would change: Use goes on
        settings.weather.quality = crate::weather::WeatherQuality::High;
        assert!(!potato_changes_nothing(&settings));
    }

    /// Codex on #6669: a Use on settings the Potato level would not change
    /// decided its card from `exists()` on the frame and recorded nothing,
    /// so Stay on that card had no write to remove and the backup another
    /// viewer had kept aside came back at the next start. One read on the
    /// save queue decides the card and is the write Stay removes.
    #[test]
    fn use_on_the_potato_level_then_stay_drops_the_backup_it_found() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        // another viewer kept settings aside; this one has seen nothing
        let mut high = crate::settings::Settings::default();
        Preset::High.apply(&mut high);
        let other = Kept {
            backup: Backup::read(&high),
            id: Some(11),
        };
        crate::atomic_file::write(&path, &serde_json::to_vec_pretty(&other).unwrap()).unwrap();
        let mut settings = crate::settings::Settings::default();
        Preset::Potato.apply(&mut settings);
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Offer));
        let (done, woke) = woken();
        let answer = queue_check(&queue, path.clone(), done);
        job.queued(Step::Check { answer, asked: false }, &mut card);
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        assert!(job.settle(&mut settings, &mut card, safe_start).shown);
        assert_eq!(card, Some(SafeGraphics::Active), "the way back to what was found");
        assert_eq!(read_backup(&path), Some(Backup::read(&high)), "nothing written");
        // Stay on that card: the write the check found goes
        remove_backup(&queue, path.clone());
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert!(!path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Codex on #6669: forced safe graphics on settings the Potato level
    /// would not change, with none kept aside (an earlier session's forced
    /// ones that could keep nothing, then a `--safe` start), wrote those
    /// Potato settings aside, and the card offered them back as the user's.
    /// Nothing is written now, and no card says otherwise.
    #[test]
    fn forced_safe_graphics_on_potato_with_nothing_kept_write_nothing() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::Potato.apply(&mut settings);
        // `--safe`: no card at start, after trouble too
        for trouble in [false, true] {
            let (mut job, mut card) = (Job::default(), None);
            let (done, woke) = woken();
            force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
            job.waiting.as_mut().expect("waiting").start = Some(trouble);
            woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
            assert!(job.settle(&mut settings, &mut card, safe_start).shown);
            assert_eq!(card, None, "trouble: {trouble}");
            assert!(!path.exists(), "nothing written");
            assert!(!job.older);
        }
        // after GPU losses: an offer shown goes (its Use would keep the
        // Potato level aside), the word that nothing could be kept stays
        for (before, after) in [
            (Some(SafeGraphics::Offer), None),
            (None, None),
            (Some(SafeGraphics::NotKept), Some(SafeGraphics::NotKept)),
        ] {
            let (mut job, mut card) = (Job::default(), before);
            let (done, woke) = woken();
            force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
            woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
            assert!(job.settle(&mut settings, &mut card, safe_start).shown);
            assert_eq!(card, after, "{before:?}");
            assert!(!path.exists(), "nothing written");
        }
        assert!(!kept_after(&Forced::Unchanged));
        assert!(!older_after_forced(&Forced::Unchanged, true));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
