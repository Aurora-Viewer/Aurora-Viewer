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
    fn read(s: &crate::settings::Settings) -> Backup {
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
        values.write(s);
        if let Some(quality) = weather_quality {
            s.weather.quality = quality;
        }
        // the profile selected then, only if it is still that one: a
        // profile deleted since, another saved under its name, or the same
        // saved over since, is not selected (Preferences would show it
        // changed and save over it); the values come back all the same
        s.graphics_saved_active =
            saved_profile.filter(|name| saved_profile_entry.is_some() && s.graphics_saved.get(name) == saved_profile_entry.as_ref());
    }
}

/// Replaces the file whole or not at all (`atomic_file::write`): a write that
/// fails midway leaves the settings kept aside before, never a cut file
/// that restores nothing. The write flushes the file to the disk, and on
/// Windows waits up to 2 s for a file another program holds: it runs on a
/// save thread, for the login card's Use ([`queue_backup`]) as for the
/// forced safe graphics ([`queue_keep_aside`]), and the frame takes the
/// answer later (`poll_safe_graphics`). Every
/// write and removal of the file goes through the settings' save queue
/// ([`queue_path`]), so they land in the order they were asked: a Use's
/// write still under way never brings back a file removed after it. Once
/// written, the file holds the current settings: no longer older ones
/// ([`OLDER`]).
fn write_backup(path: &std::path::Path, backup: &Backup) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(backup).map_err(std::io::Error::other)?;
    crate::atomic_file::write(path, &bytes)?;
    forget_older(path);
    Ok(())
}

/// The login card's state between frames.
#[derive(Default)]
pub(super) struct Job {
    /// The Use choice waiting for its backup (`poll_safe_graphics`), and the
    /// settings it keeps aside, as they were at the click.
    pending: Option<(std::sync::mpsc::Receiver<std::io::Result<()>>, Backup)>,
    /// The forced safe graphics whose backup is still on the save queue.
    forced: Option<ForcedPending>,
    /// The forced safe graphics could not keep the settings aside, and the
    /// ones kept before stay: Restore gives back those older ones, and the
    /// card says so (`SafeGraphics::Older`), after a restart too ([`OLDER`]).
    older: bool,
}

/// The forced safe graphics (`--safe`, GPU losses) whose backup the save
/// queue has not answered yet ([`queue_keep_aside`]). The Potato level is
/// applied already; the login card is hidden until the answers settle it
/// ([`Job::settle_forced`]): a card drawn meanwhile would say what the
/// backup has not decided yet (an offer whose Use would keep the Potato
/// level aside, a way back to settings not kept).
struct ForcedPending {
    /// One per forced safe graphics, in the order asked: the save queue
    /// answers them in that order.
    answers: std::collections::VecDeque<std::sync::mpsc::Receiver<Forced>>,
    /// The card they settle from: as it was before the first of them, then
    /// as each answer left it.
    card: Option<SafeGraphics>,
    /// Whether settings are kept aside after the last answer settled.
    kept: bool,
    /// The last answer: the Potato level changed nothing ([`Forced::Unchanged`]).
    unchanged: bool,
    /// The start's card waits for them (`--safe` runs before it): whether
    /// the last session ended with the graphics card in trouble.
    start: Option<bool>,
}

/// Whether settings are kept aside once the forced safe graphics' backup
/// answered: all but a write that failed with none kept before, and none
/// needed.
fn kept_after(forced: &Forced) -> bool {
    !matches!(forced, Forced::Failed { kept: false, .. } | Forced::Unchanged)
}

impl Job {
    /// The forced safe graphics' backup queued (`answer`): a Use still waiting
    /// for its own is overtaken (its answer would apply the level again and
    /// bring its card back after a Restore), and the login card (`card`) is
    /// hidden until the answers settle it, from the card as it was.
    fn forced_queued(&mut self, answer: std::sync::mpsc::Receiver<Forced>, card: &mut Option<SafeGraphics>) {
        self.pending = None;
        let shown = card.take();
        match &mut self.forced {
            Some(forced) => forced.answers.push_back(answer),
            None => {
                self.forced = Some(ForcedPending {
                    answers: std::collections::VecDeque::from([answer]),
                    card: shown,
                    kept: false,
                    unchanged: false,
                    start: None,
                });
            }
        }
    }

    /// A backup still unanswered, the Use's or the forced safe graphics':
    /// a Use then is ignored (the card is hidden meanwhile). One while forced
    /// safe graphics wait would keep the Potato level aside in place of the
    /// user's settings.
    fn busy(&self) -> bool {
        self.pending.is_some() || self.forced.is_some()
    }

    /// The login card's Keep: the card the forced safe graphics hid is
    /// declined, so their answers settle from no card (the way back, when
    /// settings are kept aside).
    fn declined(&mut self) {
        if let Some(forced) = &mut self.forced {
            forced.card = None;
        }
    }

    /// A choice that sets the card itself (Restore's word that the file
    /// could not be read): forced safe graphics still unanswered (the save
    /// queue was waited for, [`saves::BEFORE_READ`](crate::saves::BEFORE_READ),
    /// and did not answer) no longer set it when they do.
    fn acted(&mut self) {
        self.forced = None;
    }

    /// The forced safe graphics' answers arrived so far, taken in order:
    /// [`older_after_forced`] and [`card_after_forced`] as each one leaves
    /// them. Once none is left, the login card is shown again (`card`): as
    /// they left it, or the start's card when it waited for them
    /// (`start_card`: [`at_start`] with whether the last session ended in GPU
    /// trouble, whether settings are kept aside, whether they are older, and
    /// whether the Potato level changed nothing: then no card, as `--safe`
    /// changed nothing and kept nothing).
    /// Whether the card was settled (the frame repaints to show it).
    fn settle_forced(
        &mut self,
        card: &mut Option<SafeGraphics>,
        start_card: impl FnOnce(bool, bool, bool, bool) -> Option<SafeGraphics>,
    ) -> bool {
        let Some(forced) = &mut self.forced else {
            return false;
        };
        while let Some(answer) = forced.answers.front() {
            let outcome = match answer.try_recv() {
                Ok(outcome) => outcome,
                Err(std::sync::mpsc::TryRecvError::Empty) => return false,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    log::warn!("safe graphics: the check of {FILE} was dropped, the Potato level applied all the same");
                    Forced::Failed {
                        error: std::io::Error::other("the save was dropped"),
                        kept: false,
                    }
                }
            };
            forced.answers.pop_front();
            self.older = older_after_forced(&outcome, self.older);
            forced.card = card_after_forced(forced.card, &outcome, self.older);
            forced.kept = kept_after(&outcome);
            forced.unchanged = matches!(outcome, Forced::Unchanged);
        }
        let Some(forced) = self.forced.take() else {
            return false;
        };
        *card = match forced.start {
            Some(trouble) => {
                self.older = forced.kept && self.older;
                start_card(trouble, forced.kept, self.older, forced.unchanged)
            }
            None => forced.card,
        };
        true
    }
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
        let _ = tx.send(write_backup(&path, &backup));
        done();
    });
    rx
}

/// What the Use choice did once its backup was written or refused.
#[derive(Debug, PartialEq)]
enum UseOutcome {
    /// The Potato level, over the settings kept aside.
    Applied,
    /// Nothing changed: the settings could not be kept aside.
    Refused,
    /// Nothing changed: the graphics settings changed while their backup
    /// was written (Preferences), so it holds older ones than the Potato
    /// level would replace. The caller takes the backup back.
    Changed,
}

/// The Use choice once its backup is written or refused: the Potato level
/// only over the settings that are kept aside (`kept`, read at the click).
fn use_after_backup(settings: &mut crate::settings::Settings, written: std::io::Result<()>, kept: &Backup) -> UseOutcome {
    match written {
        Err(e) => {
            // never replace settings that could not be kept
            log::warn!("safe graphics not applied: {FILE} not written ({e})");
            UseOutcome::Refused
        }
        Ok(()) if Backup::read(settings) != *kept => {
            log::info!("safe graphics not applied: the graphics settings changed while {FILE} was written");
            UseOutcome::Changed
        }
        Ok(()) => {
            Preset::Potato.apply(settings);
            log::info!("safe graphics on: Potato level, the settings before kept in {FILE}");
            UseOutcome::Applied
        }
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

/// The forced safe graphics' backup, on the save queue ([`queue_path`]):
/// whether settings are kept aside already is read there too, after every
/// write or removal of the file asked before (a Use's write, a Stay's
/// removal), and the outcome is logged there (`why`: what forced them).
/// Nothing waits for it: the receiver answers, and `done` runs once it has
/// (a repaint, so the frame takes the answer, [`Job::settle_forced`]).
/// `on_potato`: the Potato level would change nothing
/// ([`potato_changes_nothing`]), from the settings before it is applied.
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
        let kept = job_path.exists();
        // the Potato level changes nothing: what is kept stays (a level,
        // Weather quality or saved profile chosen by hand since an earlier
        // safe session makes it change something, and replaces it, so that
        // Restore gives back what was chosen last)
        let forced = if on_potato && kept {
            Forced::KeptAlready {
                older: kept_older(&job_path),
            }
        } else if on_potato {
            Forced::Unchanged
        } else {
            match write_backup(&job_path, &backup) {
                Ok(()) => Forced::Written { replaced: kept },
                Err(error) => Forced::Failed {
                    kept: kept_after_failure(&job_path),
                    error,
                },
            }
        };
        log_forced(why, &forced);
        let _ = tx.send(forced);
        done();
    });
    rx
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

/// The file removed in its turn on `queue` if it still holds `backup`: a
/// Use cancelled takes back what it wrote, never a newer backup.
fn remove_backup_if(queue: &std::path::Path, path: std::path::PathBuf, backup: Backup) {
    crate::saves::in_turn(queue, move || {
        if read_backup(&path).as_ref() == Some(&backup) {
            remove_now(&path);
        }
    });
}

/// The file removed, from a save thread of [`queue_path`], and its mark
/// of [`OLDER`] with it; a file that stays keeps its mark.
fn remove_now(path: &std::path::Path) {
    match std::fs::remove_file(path) {
        Ok(()) => forget_older(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => forget_older(path),
        Err(e) => log::warn!("{FILE} not removed ({e})"),
    }
}

/// The file read whole, again for an instant while another program holds
/// it (`atomic_file::read_published`): no file is `NotFound`, and a file
/// that could not be read (held longer) or understood (a later version's)
/// is another error, never taken for no file.
fn load_backup(path: &std::path::Path) -> std::io::Result<Backup> {
    let bytes = match crate::atomic_file::read_published(path) {
        crate::atomic_file::Published::Bytes(bytes) => bytes,
        crate::atomic_file::Published::Absent => return Err(std::io::ErrorKind::NotFound.into()),
        crate::atomic_file::Published::Refused(e) => return Err(e),
    };
    serde_json::from_slice(&bytes).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

fn read_backup(path: &std::path::Path) -> Option<Backup> {
    load_backup(path).ok()
}

/// What Restore found in the file ([`restore_into`]).
#[derive(Debug)]
enum Restored {
    /// The settings kept aside are back: the file can go once they are saved.
    Done,
    /// No file any more (removed meanwhile): nothing to restore.
    Gone,
    /// The file is there but could not be read (another program holds it)
    /// or understood (a later version wrote it): nothing changed, and the
    /// file stays, for Restore to try again or a later version to read
    /// (CodeRabbit on #6669: it was removed, as if nothing were kept).
    Unread(std::io::Error),
}

/// Restore's read of the file: the settings kept aside written back into
/// `settings` only when the whole file was read.
fn restore_into(path: &std::path::Path, settings: &mut crate::settings::Settings) -> Restored {
    match load_backup(path) {
        Ok(backup) => {
            backup.write(settings);
            Restored::Done
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Restored::Gone,
        Err(e) => Restored::Unread(e),
    }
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
/// back. The card it leaves (`Some`): the way back while settings are kept
/// aside (`kept`), as the start says it (`asked`: `--safe`; `older`), else
/// none. `None`: the Potato level changes something, and Use goes on.
fn use_on_potato(settings: &crate::settings::Settings, kept: bool, asked: bool, older: bool) -> Option<Option<SafeGraphics>> {
    potato_changes_nothing(settings).then(|| at_start(false, kept, asked, kept && older, None))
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
    Backup::read(&after) == Backup::read(s)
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
/// ([`Job::forced_queued`]).
fn force(
    settings: &mut crate::settings::Settings,
    job: &mut Job,
    card: &mut Option<SafeGraphics>,
    files: (&std::path::Path, &std::path::Path),
    why: &'static str,
    done: impl FnOnce() + Send + 'static,
) {
    let (queue, path) = files;
    // read before the level is applied: what it replaces
    let on_potato = potato_changes_nothing(settings);
    let answer = queue_keep_aside(queue, path, on_potato, Backup::read(settings), why, done);
    job.forced_queued(answer, card);
    Preset::Potato.apply(settings);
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
        if let Some(forced) = &mut self.safe_graphics.forced {
            // `--safe`'s backup still on the save queue: the card once it
            // answers, from what it found (the Potato level is applied, so
            // nothing was set back by hand); usually before the first frame
            forced.start = Some(trouble);
            self.settle_forced_safe_graphics();
            return;
        }
        let path = backup_path();
        let mut kept = path.exists();
        if left_by_hand(kept, Preset::matching(&self.settings)) {
            log::info!("safe graphics left by hand: the settings kept aside dropped");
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
    pub(super) fn safe_graphics_after_losses(&mut self) {
        self.safe_graphics_forced("after GPU losses");
    }

    /// `--safe` (cli.rs), before the renderer opens: the Potato level as
    /// after GPU losses, without the login card's click, since graphics that
    /// leave the window black leave nothing to click (#2637). The login
    /// card then offers the settings kept aside back.
    pub(super) fn safe_graphics_from_command_line(&mut self) {
        self.safe_graphics_forced("asked on the command line (--safe)");
    }

    /// Unlike the login card's Use, the Potato level applies even when the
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
    /// later at most), the card hidden meanwhile ([`ForcedPending`]).
    fn safe_graphics_forced(&mut self, why: &'static str) {
        let ctx = self.egui_ctx.clone();
        force(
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

    /// The forced safe graphics' answers arrived so far settled
    /// ([`Job::settle_forced`]); a repaint shows the card they leave.
    fn settle_forced_safe_graphics(&mut self) {
        if self.safe_graphics.settle_forced(&mut self.login_form.safe_graphics, start_card) {
            self.egui_ctx.request_repaint();
        }
    }

    pub(super) fn safe_graphics_choice(&mut self, choice: Choice) {
        let (queue, path) = (queue_path(), backup_path());
        match choice {
            Choice::Use => {
                if self.safe_graphics.busy() {
                    return;
                }
                // (the file's removals are all asked with the card hidden,
                // long before a click: read here, not on the queue)
                let card = use_on_potato(&self.settings, path.exists(), crate::cli::get().safe, self.safe_graphics.older);
                if let Some(card) = card {
                    log::info!("safe graphics not applied: the Potato level would change nothing, the settings kept aside stay");
                    self.login_form.safe_graphics = card;
                    return;
                }
                // the settings as they are at the click, written by a save
                // thread: the card goes until they are on the disk, then
                // comes back as the way back (`poll_safe_graphics`)
                let ctx = self.egui_ctx.clone();
                let kept = Backup::read(&self.settings);
                let rx = queue_backup(&queue, path, kept.clone(), move || ctx.request_repaint());
                self.safe_graphics.pending = Some((rx, kept));
                self.login_form.safe_graphics = None;
            }
            Choice::Keep => {
                log::info!("safe graphics declined");
                self.safe_graphics.declined();
                self.login_form.safe_graphics = None;
            }
            Choice::Restore => {
                crate::saves::wait_for(&queue, crate::saves::BEFORE_READ);
                // the forced safe graphics' answers are in by now (their
                // backup was on the same queue): taken first, so that their
                // word on older settings stands if the file cannot be read
                self.settle_forced_safe_graphics();
                match restore_into(&path, &mut self.settings) {
                    Restored::Done => {
                        self.safe_graphics = Job::default();
                        log::info!("graphics settings restored from {FILE}");
                        // the file goes once the settings it gave back are
                        // on the disk, in turn after them: if they cannot be
                        // saved, it stays, and the card offers it again at
                        // the next start
                        self.settings.save_then(move || remove_now(&path));
                        self.snapshots.settings_changed = true;
                        self.login_form.safe_graphics = None;
                    }
                    Restored::Gone => {
                        self.safe_graphics = Job::default();
                        log::info!("nothing to restore: {FILE} removed meanwhile");
                        // its mark of older settings, if any, goes with it
                        remove_backup(&queue, path);
                        self.login_form.safe_graphics = None;
                    }
                    Restored::Unread(e) => {
                        // nothing changed: the file and the way back stay,
                        // and the card says why
                        log::warn!("graphics settings not restored: {FILE} not read ({e}), kept for another try");
                        self.safe_graphics.acted();
                        self.login_form.safe_graphics = Some(SafeGraphics::Unread);
                    }
                }
            }
            Choice::Stay => {
                self.safe_graphics = Job::default();
                remove_backup(&queue, path);
                log::info!("safe graphics kept; the settings kept aside dropped");
                self.login_form.safe_graphics = None;
            }
        }
    }

    /// The Use choice's backup written or refused: the Potato level and the
    /// way back once the settings are kept aside, else nothing changed. The
    /// settings are saved only then, so `settings.json` never holds the
    /// Potato level before the backup is on the disk. Graphics changed in
    /// Preferences while it was written cancel it: the Potato level would
    /// replace settings the backup does not hold, so it is taken back, in
    /// its turn on the queue, unless a newer one replaced it. The forced
    /// safe graphics' answers are taken here too ([`Job::settle_forced`]).
    pub(super) fn poll_safe_graphics(&mut self) {
        self.settle_forced_safe_graphics();
        let Some((rx, _)) = &self.safe_graphics.pending else {
            return;
        };
        let written = match rx.try_recv() {
            Ok(written) => written,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(std::io::Error::other("the save was dropped")),
        };
        let Some((_, kept)) = self.safe_graphics.pending.take() else {
            return;
        };
        match use_after_backup(&mut self.settings, written, &kept) {
            UseOutcome::Applied => {
                self.safe_graphics.older = false;
                self.login_form.safe_graphics = Some(SafeGraphics::Active);
                self.settings.save();
                self.snapshots.settings_changed = true;
            }
            UseOutcome::Changed => remove_backup_if(&queue_path(), backup_path(), kept),
            UseOutcome::Refused => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// The login card's Use: the backup is written by a save thread, which
    /// says when it is on the disk; the Potato level applies only then, and
    /// a backup refused leaves the settings as they were.
    #[test]
    fn use_applies_the_potato_level_once_the_backup_is_written() {
        let dir = std::env::temp_dir().join(format!("aurora-safe-graphics-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let (queue, path) = (dir.join("settings.json"), dir.join(FILE));
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        let before = Backup::read(&settings);
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let rx = queue_backup(&queue, path.clone(), before.clone(), move || {
            let _ = done_tx.send(());
        });
        let written = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the save thread answers");
        done_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the frame is woken");
        assert!(written.is_ok(), "{written:?}");
        // complete before anything could restore it
        assert_eq!(read_backup(&path), Some(before.clone()));
        assert_eq!(use_after_backup(&mut settings, written, &before), UseOutcome::Applied);
        assert_eq!(Preset::matching(&settings), Some(Preset::Potato));
        // refused: nothing replaced
        let mut settings = crate::settings::Settings::default();
        Preset::High.apply(&mut settings);
        assert_eq!(
            use_after_backup(&mut settings, Err(std::io::Error::other("refused")), &before),
            UseOutcome::Refused
        );
        assert_eq!(Backup::read(&settings), before);
        // Medium chosen in Preferences while High was written: Medium stays
        // (the Potato level would replace it with nothing keeping it), and
        // the backup of High is taken back, unless a newer one replaced it
        Preset::Medium.apply(&mut settings);
        let medium = Backup::read(&settings);
        assert_eq!(use_after_backup(&mut settings, Ok(()), &before), UseOutcome::Changed);
        assert_eq!(Backup::read(&settings), medium);
        remove_backup_if(&queue, path.clone(), medium.clone());
        assert!(crate::saves::wait_for(&queue, std::time::Duration::from_secs(10)));
        assert_eq!(read_backup(&path), Some(before.clone()), "a backup it did not write stays");
        remove_backup_if(&queue, path.clone(), before.clone());
        assert!(crate::saves::wait_for(&queue, std::time::Duration::from_secs(10)));
        assert!(!path.exists(), "its own is taken back");
        // a folder that cannot hold the file: the save thread says so
        let rx = queue_backup(&queue, dir.join("missing").join(FILE), before, || {});
        let refused = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the save thread answers");
        assert!(refused.is_err(), "no such folder");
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
        settings.clone().write_in_turn(queue.clone(), move || remove_now(&removed));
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
        settings.write_in_turn(blocked.clone(), move || remove_now(&removed));
        assert!(crate::saves::wait_for(&blocked, Duration::from_secs(10)));
        assert!(read_backup(&path).is_some(), "kept for the next start");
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
        assert!(matches!(restore_into(&path, &mut settings), Restored::Gone));
        assert_eq!(Backup::read(&settings), potato);
        // a file this version cannot understand (a later one's): kept
        let later = b"{\"draw_distance\": \"far\"}";
        std::fs::write(&path, later).unwrap();
        assert!(matches!(restore_into(&path, &mut settings), Restored::Unread(_)));
        assert_eq!(Backup::read(&settings), potato, "nothing changed");
        assert_eq!(std::fs::read(&path).unwrap(), later, "the file stays");
        // a file that cannot be read (here a folder in its place)
        let unreadable = dir.join("unreadable");
        std::fs::create_dir(&unreadable).unwrap();
        assert!(matches!(restore_into(&unreadable, &mut settings), Restored::Unread(_)));
        assert_eq!(Backup::read(&settings), potato, "nothing changed");
        // read whole: the settings come back
        write_backup(&path, &kept).expect("written");
        assert!(matches!(restore_into(&path, &mut settings), Restored::Done));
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
        assert!(!job.settle_forced(&mut card, safe_start), "no answer yet");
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
        assert!(job.settle_forced(&mut card, safe_start));
        assert_eq!(card, Some(SafeGraphics::Active), "the way back, a frame later");
        assert!(!job.busy() && !job.older);
        assert!(!job.settle_forced(&mut card, safe_start), "settled once");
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
        assert!(job.settle_forced(&mut card, safe_start));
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
        job.forced.as_mut().expect("pending").start = Some(true);
        assert!(!job.settle_forced(&mut card, safe_start));
        assert_eq!(card, None);
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        assert!(job.settle_forced(&mut card, safe_start));
        assert_eq!(card, Some(SafeGraphics::Asked), "said as asked, after trouble too");
        // over older settings it could not replace: said as older
        mark_older(&path);
        let (mut job, mut card) = (Job::default(), None);
        let (done, woke) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        job.forced.as_mut().expect("pending").start = Some(false);
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        assert!(job.settle_forced(&mut card, safe_start));
        assert_eq!(card, Some(SafeGraphics::Older));
        assert!(job.older);
        // nothing could be kept aside: the card says so, after trouble too
        for (trouble, expected) in [(true, Some(SafeGraphics::NotKept)), (false, Some(SafeGraphics::NotKept))] {
            Preset::High.apply(&mut settings);
            let (mut job, mut card) = (Job::default(), None);
            let (done, woke) = woken();
            let missing = dir.join("missing").join(FILE);
            force(&mut settings, &mut job, &mut card, (&queue, &missing), "in a test", done);
            job.forced.as_mut().expect("pending").start = Some(trouble);
            woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
            assert!(job.settle_forced(&mut card, safe_start));
            assert_eq!(card, expected, "trouble: {trouble}");
            assert!(!job.older);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The forced safe graphics while a Use, another forced one, Keep,
    /// Restore or Stay is under way: a Use is overtaken, the answers settle
    /// in the order asked, and no answer comes after the user's own choice
    /// to change the card or bring a removed backup back.
    #[test]
    fn forced_safe_graphics_unanswered_meet_the_card_choices() {
        use std::time::Duration;
        let (dir, queue, path) = files();
        let mut settings = crate::settings::Settings::default();
        Preset::Deluxe.apply(&mut settings);
        let deluxe = Backup::read(&settings);
        // a Use under way, overtaken: its answer is dropped, and the forced
        // backup, on Deluxe, replaces the one it wrote
        let (mut job, mut card) = (Job::default(), None);
        let go = hold(&queue);
        let mut high = settings.clone();
        Preset::High.apply(&mut high);
        let rx = queue_backup(&queue, path.clone(), Backup::read(&high), || {});
        job.pending = Some((rx, Backup::read(&high)));
        let (done, woke) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        assert!(job.pending.is_none(), "the Use is overtaken");
        // and a second forced one meanwhile (on Potato now): settled after
        let (done, woke2) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        assert_eq!(job.forced.as_ref().map(|f| f.answers.len()), Some(2));
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        woke2.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        assert!(job.settle_forced(&mut card, safe_start));
        assert_eq!(card, Some(SafeGraphics::Active));
        assert_eq!(
            read_backup(&path),
            Some(deluxe.clone()),
            "the first forced backup, kept by the second"
        );
        // Keep on the card they hid: they settle from no card, the way back
        Preset::High.apply(&mut settings);
        let (mut job, mut card) = (Job::default(), Some(SafeGraphics::Offer));
        let go = hold(&queue);
        let (done, woke) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        job.declined();
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        assert!(job.settle_forced(&mut card, safe_start));
        assert_eq!(card, Some(SafeGraphics::Active));
        // Restore: it waits for the queue, so the answer is in; the settings
        // before the Potato level come back
        Preset::Medium.apply(&mut settings);
        let medium = Backup::read(&settings);
        let (mut job, mut card) = (Job::default(), None);
        let go = hold(&queue);
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", || {});
        go.send(()).unwrap();
        assert!(crate::saves::wait_for(&queue, Duration::from_secs(10)));
        assert!(job.settle_forced(&mut card, safe_start), "answered once the queue is done");
        assert!(matches!(restore_into(&path, &mut settings), Restored::Done));
        assert_eq!(Backup::read(&settings), medium);
        // Restore that could not read the file while the forced backup is
        // still unanswered (the queue held past the wait): its card stays
        let (mut job, mut card) = (Job::default(), None);
        let go = hold(&queue);
        let (done, woke) = woken();
        force(&mut settings, &mut job, &mut card, (&queue, &path), "in a test", done);
        job.acted();
        card = Some(SafeGraphics::Unread);
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
        assert!(!job.settle_forced(&mut card, safe_start));
        assert_eq!(card, Some(SafeGraphics::Unread), "not overwritten by the late answer");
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
        assert!(!job.settle_forced(&mut card, safe_start));
        assert_eq!(card, None);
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
        assert!(job.settle_forced(&mut card, safe_start));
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
        assert_eq!(use_on_potato(&settings, true, false, false), None, "Use goes on");
        Preset::Low.apply(&mut settings);
        assert_eq!(use_on_potato(&settings, false, false, false), None, "Use goes on");
        Preset::Potato.apply(&mut settings);
        assert_eq!(use_on_potato(&settings, true, false, false), Some(Some(SafeGraphics::Active)));
        assert_eq!(use_on_potato(&settings, true, false, true), Some(Some(SafeGraphics::Older)));
        assert_eq!(use_on_potato(&settings, true, true, false), Some(Some(SafeGraphics::Asked)));
        assert_eq!(use_on_potato(&settings, false, false, false), Some(None), "nothing kept: no card");
        assert_eq!(
            use_on_potato(&settings, false, false, true),
            Some(None),
            "no older word without a file"
        );
        // a Weather quality the level would change: Use goes on
        settings.weather.quality = crate::weather::WeatherQuality::High;
        assert_eq!(use_on_potato(&settings, true, false, false), None);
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
            job.forced.as_mut().expect("pending").start = Some(trouble);
            woke.recv_timeout(Duration::from_secs(10)).expect("the frame is woken");
            assert!(job.settle_forced(&mut card, safe_start));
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
            assert!(job.settle_forced(&mut card, safe_start));
            assert_eq!(card, after, "{before:?}");
            assert!(!path.exists(), "nothing written");
        }
        assert!(!kept_after(&Forced::Unchanged));
        assert!(!older_after_forced(&Forced::Unchanged, true));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
