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
//! settings it replaces are kept aside (`graphics-before-safe.json`, the
//! level's values only) and the same card then offers them back. The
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

fn read_backup(path: &std::path::Path) -> Option<Values> {
    let bytes = std::fs::read(path).ok()?;
    match serde_json::from_slice(&bytes) {
        Ok(values) => Some(values),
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
    /// (the first ones are the user's).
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

    fn safe_graphics_forced(&mut self, why: &str) {
        if backup_path().exists() || Preset::matching(&self.settings) == Some(Preset::Potato) {
            Preset::Potato.apply(&mut self.settings);
            self.settings.save();
            log::info!("safe graphics on {why} (settings kept aside already)");
            return;
        }
        log::info!("safe graphics {why}");
        self.safe_graphics_choice(Choice::Use);
    }

    pub(super) fn safe_graphics_choice(&mut self, choice: Choice) {
        let path = backup_path();
        match choice {
            Choice::Use => {
                let before = Values::read(&self.settings);
                match serde_json::to_vec_pretty(&before)
                    .map_err(std::io::Error::other)
                    .and_then(|b| std::fs::write(&path, b))
                {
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
                if let Some(values) = read_backup(&path) {
                    values.write(&mut self.settings);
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
        // the settings could not be kept aside: nothing applied, no card
        // but trouble's offer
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
        let mut settings = crate::settings::Settings::default();
        Preset::Deluxe.apply(&mut settings);
        let before = Values::read(&settings);
        let dir = std::env::temp_dir().join(format!("aurora-safe-graphics-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(FILE);
        std::fs::write(&path, serde_json::to_vec(&before).unwrap()).unwrap();
        Preset::Potato.apply(&mut settings);
        assert_eq!(Preset::matching(&settings), Some(Preset::Potato));
        read_backup(&path).expect("kept values").write(&mut settings);
        assert_eq!(Values::read(&settings), before);
        // a file a later version cannot read restores nothing
        std::fs::write(&path, b"{\"draw_distance\": \"far\"}").unwrap();
        assert_eq!(read_backup(&path), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
