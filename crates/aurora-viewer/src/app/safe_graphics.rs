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
}

impl Backup {
    fn read(s: &crate::settings::Settings) -> Backup {
        Backup {
            values: Values::read(s),
            weather_quality: Some(s.weather.quality),
            saved_profile: s.graphics_saved_active.clone(),
        }
    }

    fn write(self, s: &mut crate::settings::Settings) {
        self.values.write(s);
        if let Some(quality) = self.weather_quality {
            s.weather.quality = quality;
        }
        // a profile deleted since is not selected again
        s.graphics_saved_active = self.saved_profile.filter(|name| s.graphics_saved.contains_key(name));
    }
}

/// Replaces the file whole or not at all (`atomic_file::write`): a write that
/// fails midway leaves the settings kept aside before, never a cut file
/// that restores nothing.
fn write_backup(path: &std::path::Path, backup: &Backup) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(backup).map_err(std::io::Error::other)?;
    crate::atomic_file::write(path, &bytes)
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
/// (`asked`). `AURORA_DEMO_SAFE_GRAPHICS=offer|active|asked` shows each in
/// demo.
pub(super) fn at_start(trouble: bool, kept: bool, asked: bool, demo: Option<&str>) -> Option<SafeGraphics> {
    match demo {
        Some("offer") => return Some(SafeGraphics::Offer),
        Some("active") => return Some(SafeGraphics::Active),
        Some("asked") => return Some(SafeGraphics::Asked),
        _ => {}
    }
    // `--safe` applied them already: an offer's Use would keep the Potato
    // level aside in place of the user's settings
    if asked && kept {
        Some(SafeGraphics::Asked)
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

/// Whether the safe graphics forced (after GPU losses, or by `--safe`) keep
/// the current settings aside (`kept`: settings are kept aside already).
/// With none kept, always: even on the Potato level, the Weather quality and
/// the saved profile the level changes are the user's. With some kept, only
/// on a level other than Potato: they were left by hand since
/// ([`left_by_hand`]), and Restore would undo that choice; on Potato they
/// stay (the user's own, from before the safe graphics).
fn keeps_aside(kept: bool, level: Option<Preset>) -> bool {
    !kept || level != Some(Preset::Potato)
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
            match std::fs::remove_file(&path) {
                Ok(()) => log::info!("safe graphics left by hand: the settings kept aside dropped"),
                Err(e) => log::warn!("{FILE} not removed ({e})"),
            }
            kept = false;
        }
        let demo = std::env::var_os("AURORA_DEMO").and_then(|_| std::env::var("AURORA_DEMO_SAFE_GRAPHICS").ok());
        self.login_form.safe_graphics = at_start(trouble, kept, crate::cli::get().safe, demo.as_deref());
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
    fn safe_graphics_forced(&mut self, why: &str) {
        let path = backup_path();
        let kept = path.exists();
        if keeps_aside(kept, Preset::matching(&self.settings)) {
            match write_backup(&path, &Backup::read(&self.settings)) {
                Ok(()) if kept => {
                    // the level was set by hand since they were kept aside:
                    // they are stale, the level chosen since is what Restore
                    // gives back
                    log::info!("safe graphics {why}: the settings kept aside replaced by the level set since");
                    self.login_form.safe_graphics = Some(SafeGraphics::Active);
                }
                Ok(()) => {
                    log::info!("safe graphics {why}: Potato level, the settings before kept in {FILE}");
                    self.login_form.safe_graphics = Some(SafeGraphics::Active);
                }
                Err(e) => log::warn!("safe graphics {why}: {FILE} not written ({e}), the Potato level applied all the same"),
            }
        } else {
            log::info!("safe graphics on {why} (settings kept aside already)");
        }
        Preset::Potato.apply(&mut self.settings);
        self.settings.save();
        self.snapshots.settings_changed = true;
    }

    pub(super) fn safe_graphics_choice(&mut self, choice: Choice) {
        let path = backup_path();
        match choice {
            Choice::Use => {
                match write_backup(&path, &Backup::read(&self.settings)) {
                    Ok(()) => {
                        Preset::Potato.apply(&mut self.settings);
                        log::info!("safe graphics on: Potato level, the settings before kept in {FILE}");
                        self.login_form.safe_graphics = Some(SafeGraphics::Active);
                    }
                    Err(e) => {
                        // never replace settings that could not be kept
                        log::warn!("safe graphics not applied: {FILE} not written ({e})");
                        self.login_form.safe_graphics = None;
                        return;
                    }
                }
            }
            Choice::Keep => {
                log::info!("safe graphics declined");
                self.login_form.safe_graphics = None;
                return;
            }
            Choice::Restore => {
                if let Some(backup) = read_backup(&path) {
                    backup.write(&mut self.settings);
                    log::info!("graphics settings restored from {FILE}");
                }
                let _ = std::fs::remove_file(&path);
                self.login_form.safe_graphics = None;
            }
            Choice::Stay => {
                let _ = std::fs::remove_file(&path);
                log::info!("safe graphics kept; the settings kept aside dropped");
                self.login_form.safe_graphics = None;
                return;
            }
        }
        self.settings.save();
        self.snapshots.settings_changed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_offers_after_trouble_then_the_way_back() {
        assert_eq!(at_start(false, false, false, None), None);
        assert_eq!(at_start(true, false, false, None), Some(SafeGraphics::Offer));
        // new trouble while already on the safe graphics: offered again
        assert_eq!(at_start(true, true, false, None), Some(SafeGraphics::Offer));
        assert_eq!(at_start(false, true, false, None), Some(SafeGraphics::Active));
        assert_eq!(at_start(false, false, false, Some("active")), Some(SafeGraphics::Active));
        assert_eq!(at_start(false, false, false, Some("other")), None);
    }

    /// #2637: `--safe` starts on the safe graphics with no click, and the
    /// card says so, with the way back, after GPU trouble too (they are on
    /// already: no offer to take them again).
    #[test]
    fn a_safe_start_says_it_was_asked() {
        assert_eq!(at_start(false, true, true, None), Some(SafeGraphics::Asked));
        assert_eq!(at_start(true, true, true, None), Some(SafeGraphics::Asked));
        // the settings could not be kept aside: the Potato level all the
        // same, but nothing to restore, so no card but trouble's offer
        assert_eq!(at_start(false, false, true, None), None);
        assert_eq!(at_start(true, false, true, None), Some(SafeGraphics::Offer));
        assert_eq!(at_start(false, false, false, Some("asked")), Some(SafeGraphics::Asked));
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
        assert_eq!(at_start(true, false, false, None), Some(SafeGraphics::Offer));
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
        Preset::Potato.apply(&mut settings);
        backup.write(&mut settings);
        assert_eq!(Preset::matching(&settings), Some(Preset::High));
        assert_eq!(settings.weather.quality, WeatherQuality::Low, "not in the file: left as it is");
    }

    /// The safe graphics forced (GPU losses, `--safe`) keep the settings
    /// aside unless they are on Potato: a level set by hand after an earlier
    /// safe session replaces the settings kept then, so that Restore gives
    /// back the level chosen since, not the older one.
    #[test]
    fn forced_safe_graphics_keep_a_level_set_by_hand_aside() {
        assert!(!keeps_aside(true, Some(Preset::Potato)), "on Potato: what was kept aside stays");
        for level in [Preset::Low, Preset::Medium, Preset::High, Preset::Deluxe] {
            assert!(keeps_aside(true, Some(level)), "{level:?}");
            assert!(keeps_aside(false, Some(level)), "{level:?}");
        }
        assert!(keeps_aside(true, None), "a custom level is the user's own");
        // nothing kept aside: the Weather quality and the saved profile
        // Potato changes are kept even on that level
        assert!(keeps_aside(false, Some(Preset::Potato)));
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
