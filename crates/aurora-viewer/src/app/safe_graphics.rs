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

fn backup_path() -> std::path::PathBuf {
    crate::settings::config_dir().join(FILE)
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
/// Windows waits up to 2 s for a file another program holds: the login
/// card's Use writes it on a save thread ([`queue_backup`]); the forced
/// safe graphics wait for it (`safe_graphics_forced` says why). Every
/// write and removal of the file goes through the settings' save queue
/// ([`queue_path`]), so they land in the order they were asked: a Use's
/// write still under way never brings back a file removed after it.
fn write_backup(path: &std::path::Path, backup: &Backup) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(backup).map_err(std::io::Error::other)?;
    crate::atomic_file::write(path, &bytes)
}

/// The login card's state between frames.
#[derive(Default)]
pub(super) struct Job {
    /// The Use choice waiting for its backup (`poll_safe_graphics`), and the
    /// settings it keeps aside, as they were at the click.
    pending: Option<(std::sync::mpsc::Receiver<std::io::Result<()>>, Backup)>,
    /// The forced safe graphics could not keep the settings aside, and the
    /// ones kept before stay: Restore gives back those older ones, and the
    /// card says so (`SafeGraphics::Older`).
    older: bool,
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

/// What the forced safe graphics did with the settings ([`keep_aside_in_turn`]).
#[derive(Debug)]
enum Forced {
    /// Settings were kept aside already, and stay ([`keeps_aside`]).
    KeptAlready,
    /// Kept aside now; `replaced`: over settings kept before.
    Written { replaced: bool },
    /// Not written; `kept`: settings kept before are still there (the
    /// write replaces the file whole or not at all).
    Failed { error: std::io::Error, kept: bool },
}

/// The forced safe graphics' backup, on the save queue ([`queue_path`]) and
/// waited for: whether settings are kept aside already is read there too,
/// after every write or removal of the file asked before (a Use's write, a
/// Stay's removal), with no bound but those saves' own (atomic_file.rs).
/// `on_potato`: the Potato level would change nothing ([`potato_changes_nothing`]).
fn keep_aside_in_turn(queue: &std::path::Path, path: &std::path::Path, on_potato: bool, backup: Backup) -> Forced {
    queue_keep_aside(queue, path, on_potato, backup)
        .recv()
        .unwrap_or_else(|_| Forced::Failed {
            error: std::io::Error::other("the save was dropped"),
            kept: false,
        })
}

/// [`keep_aside_in_turn`] without the wait: the receiver answers.
fn queue_keep_aside(queue: &std::path::Path, path: &std::path::Path, on_potato: bool, backup: Backup) -> std::sync::mpsc::Receiver<Forced> {
    let (tx, rx) = std::sync::mpsc::channel();
    let job_path = path.to_owned();
    crate::saves::in_turn(queue, move || {
        let kept = job_path.exists();
        let forced = if !keeps_aside(kept, on_potato) {
            Forced::KeptAlready
        } else {
            match write_backup(&job_path, &backup) {
                Ok(()) => Forced::Written { replaced: kept },
                Err(error) => Forced::Failed {
                    error,
                    kept: job_path.exists(),
                },
            }
        };
        let _ = tx.send(forced);
    });
    rx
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

/// The file removed, from a save thread of [`queue_path`].
fn remove_now(path: &std::path::Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log::warn!("{FILE} not removed ({e})"),
    }
}

fn read_backup(path: &std::path::Path) -> Option<Backup> {
    let bytes = std::fs::read(path).ok()?;
    match serde_json::from_slice(&bytes) {
        Ok(backup) => Some(backup),
        Err(e) => {
            // a later version may have changed the level's values: the
            // safe graphics stay, nothing to restore
            log::warn!("{FILE} not read ({e}): nothing to restore");
            None
        }
    }
}

/// The card to show at start: an offer after GPU trouble, else the way
/// back while settings are kept aside, said as `--safe`'s when it asked
/// (`asked`), or as older settings when `--safe` could not keep the current
/// ones over them (`older`). `AURORA_DEMO_SAFE_GRAPHICS=offer|active|asked|older`
/// shows each in demo.
pub(super) fn at_start(trouble: bool, kept: bool, asked: bool, older: bool, demo: Option<&str>) -> Option<SafeGraphics> {
    match demo {
        Some("offer") => return Some(SafeGraphics::Offer),
        Some("active") => return Some(SafeGraphics::Active),
        Some("asked") => return Some(SafeGraphics::Asked),
        Some("older") => return Some(SafeGraphics::Older),
        _ => {}
    }
    // `--safe` applied them already: an offer's Use would keep the Potato
    // level aside in place of the user's settings
    if asked && kept {
        Some(if older { SafeGraphics::Older } else { SafeGraphics::Asked })
    } else if trouble {
        Some(SafeGraphics::Offer)
    } else {
        kept.then_some(SafeGraphics::Active)
    }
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

/// Whether the safe graphics forced (after GPU losses, or by `--safe`) keep
/// the current settings aside (`kept`: settings are kept aside already;
/// `on_potato`: [`potato_changes_nothing`]). With none kept, always: even on
/// the Potato level, the Weather quality and the saved profile the level
/// changes are the user's. With some kept, only when the Potato level would
/// change something: a level, a Weather quality or a saved profile chosen
/// by hand since ([`left_by_hand`]), which Restore would otherwise undo;
/// when it would not, they stay (the user's own, from before the safe
/// graphics).
fn keeps_aside(kept: bool, on_potato: bool) -> bool {
    !kept || !on_potato
}

/// The login card once the safe graphics are forced: the way back whenever
/// settings are kept aside, now or from before, even when the forced write
/// failed over them (a Use overtaken by the forced ones wrote them, and its
/// own answer is dropped; an offer's Use would replace them by the Potato
/// level). `--safe`'s own card stays. `older`: the settings kept aside are
/// older than the ones the Potato level replaced ([`older_after_forced`]),
/// which the card says, ahead of the rest.
/// Nothing kept aside: the card as it was.
fn card_after_forced(card: Option<SafeGraphics>, forced: &Forced, older: bool) -> Option<SafeGraphics> {
    match forced {
        Forced::Failed { kept: false, .. } => card,
        _ if older => Some(SafeGraphics::Older),
        Forced::Written { .. } => Some(SafeGraphics::Active),
        Forced::KeptAlready | Forced::Failed { kept: true, .. } => match card {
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
        Forced::Written { .. } => false,
        Forced::KeptAlready => older,
    }
}

impl App {
    pub(super) fn safe_graphics_at_start(&mut self) {
        let trouble = crate::crash::take_gpu_trouble();
        if trouble {
            log::warn!("the last session ended with the graphics card in trouble: safe graphics offered");
        }
        let path = backup_path();
        let mut kept = path.exists();
        if left_by_hand(kept, Preset::matching(&self.settings)) {
            log::info!("safe graphics left by hand: the settings kept aside dropped");
            remove_backup(&queue_path(), path);
            kept = false;
        }
        let demo = std::env::var_os("AURORA_DEMO").and_then(|_| std::env::var("AURORA_DEMO_SAFE_GRAPHICS").ok());
        self.login_form.safe_graphics = at_start(trouble, kept, crate::cli::get().safe, self.safe_graphics.older, demo.as_deref());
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
    /// never leaves the Potato level with nothing to restore. Its outcome is
    /// waited for here, not answered later like the Use choice's, for the
    /// login card and the log: no frame is drawn meanwhile (`--safe` runs
    /// before the renderer opens; after GPU losses, between the lost
    /// renderer and the new one, while the old window stays on screen).
    fn safe_graphics_forced(&mut self, why: &str) {
        // a Use still waiting for its backup is overtaken: its answer would
        // apply the level again and bring its card back after a Restore
        self.safe_graphics.pending = None;
        let forced = keep_aside_in_turn(
            &queue_path(),
            &backup_path(),
            potato_changes_nothing(&self.settings),
            Backup::read(&self.settings),
        );
        match &forced {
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
            Forced::KeptAlready => log::info!("safe graphics on {why} (settings kept aside already)"),
        }
        self.safe_graphics.older = older_after_forced(&forced, self.safe_graphics.older);
        self.login_form.safe_graphics = card_after_forced(self.login_form.safe_graphics, &forced, self.safe_graphics.older);
        Preset::Potato.apply(&mut self.settings);
        self.settings.save();
        self.snapshots.settings_changed = true;
    }

    pub(super) fn safe_graphics_choice(&mut self, choice: Choice) {
        let (queue, path) = (queue_path(), backup_path());
        match choice {
            Choice::Use => {
                if self.safe_graphics.pending.is_some() {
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
                self.login_form.safe_graphics = None;
            }
            Choice::Restore => {
                self.safe_graphics = Job::default();
                crate::saves::wait_for(&queue, crate::saves::BEFORE_READ);
                if let Some(backup) = read_backup(&path) {
                    backup.write(&mut self.settings);
                    log::info!("graphics settings restored from {FILE}");
                }
                // the file goes once the settings it gave back are on the
                // disk, in turn after them: if they cannot be saved, it
                // stays, and the card offers it again at the next start
                self.settings.save_then(move || remove_now(&path));
                self.snapshots.settings_changed = true;
                self.login_form.safe_graphics = None;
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
    /// its turn on the queue, unless a newer one replaced it.
    pub(super) fn poll_safe_graphics(&mut self) {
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
        // same, but nothing to restore, so no card but trouble's offer
        assert_eq!(at_start(false, false, true, false, None), None);
        assert_eq!(at_start(true, false, true, false, None), Some(SafeGraphics::Offer));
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
        assert!(older_after_forced(&Forced::KeptAlready, true), "kept as they were");
        assert!(!older_after_forced(&Forced::KeptAlready, false));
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
            assert_eq!(card_after_forced(card, &Forced::KeptAlready, true), Some(SafeGraphics::Older));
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
        let on_potato = |s: &crate::settings::Settings| keeps_aside(true, potato_changes_nothing(s));
        let mut settings = crate::settings::Settings::default();
        Preset::Potato.apply(&mut settings);
        assert!(!on_potato(&settings), "on Potato as it left them: what was kept aside stays");
        // nothing kept aside: the Weather quality and the saved profile
        // Potato changes are kept even on that level
        assert!(keeps_aside(false, potato_changes_nothing(&settings)));
        for level in [Preset::Low, Preset::Medium, Preset::High, Preset::Deluxe] {
            let mut settings = crate::settings::Settings::default();
            level.apply(&mut settings);
            assert!(on_potato(&settings), "{level:?}");
            assert!(keeps_aside(false, potato_changes_nothing(&settings)), "{level:?}");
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
        let forced = queue_keep_aside(&queue, &path, false, newer.clone());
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
        // the safe graphics forced on Potato while a Stay's removal waits:
        // the file is found removed, and the settings are kept aside again
        // (the Weather quality and profile Potato changes), not lost to the
        // removal that lands after the check
        write_backup(&path, &older).expect("written");
        Preset::Potato.apply(&mut settings);
        let on_potato = Backup::read(&settings);
        let go = held(path.clone(), older.clone());
        remove_backup(&queue, path.clone());
        let forced = queue_keep_aside(&queue, &path, true, on_potato.clone());
        go.send(()).unwrap();
        let forced = forced.recv_timeout(Duration::from_secs(10)).expect("answered");
        assert!(matches!(forced, Forced::Written { replaced: false }), "{forced:?}");
        assert_eq!(read_backup(&path), Some(on_potato.clone()));
        // nothing ahead, settings kept aside on Potato: they stay
        let forced = keep_aside_in_turn(&queue, &path, true, newer);
        assert!(matches!(forced, Forced::KeptAlready), "{forced:?}");
        assert_eq!(read_backup(&path), Some(on_potato));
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
        let kept = Forced::KeptAlready;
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
        // nothing kept aside: nothing to restore, the card as it was
        let older = older_after_forced(&failed(false), false);
        assert_eq!(card_after_forced(None, &failed(false), older), None);
        assert_eq!(
            card_after_forced(Some(SafeGraphics::Offer), &failed(false), older),
            Some(SafeGraphics::Offer)
        );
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
}
