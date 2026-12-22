//! A start after the last one ended while the VR runtime opened the
//! graphics card (#6217). With VR set up at startup, the renderer opens
//! the card through the runtime (`Renderer::new`); a runtime or a
//! driver layer that crashes there (SteamVR's `amdlvr64`) does it at every
//! start, before the window shows, so Preferences › Camera › VR is out of
//! reach. The session marks that step (`crash::vr_start`, told by the
//! renderer: `start_progress::on_vr_step`); the next start
//! then opens without VR, turns "Set up VR at startup" off and says so on
//! the login screen, with a way to turn it back on. The Second Life viewer,
//! Firestorm and Alchemy have no VR: Aurora behaviour, like the photo
//! quality switched off after a crash (`app/snapshot.rs`).

use super::*;

/// What a start does about VR after the last start's VR step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AfterVrStart {
    /// This run opens without the VR runtime.
    skip: bool,
    /// "Set up VR at startup" goes off and is saved.
    setting_off: bool,
}

/// `crashed`: the last session ended in the VR step; `wanted`: this start
/// asks for VR (`--vr` or the setting); `setting`: "Set up VR at startup";
/// `demo`: a demo run leaves "Set up VR at startup" as it is.
fn after_vr_start(crashed: bool, wanted: bool, setting: bool, demo: bool) -> AfterVrStart {
    let skip = crashed && wanted;
    AfterVrStart {
        skip,
        setting_off: skip && setting && !demo,
    }
}

/// The renderer's VR step (`aurora_render::start_progress::on_vr_step`),
/// marked in the session folder. `AURORA_DEMO_VR_START_CRASH=1` (demo, VR
/// set up: `--vr`) ends the process there, as the runtime of #6217 does.
fn vr_step(on: bool) {
    crate::crash::vr_start(on);
    if on && std::env::var_os("AURORA_DEMO").is_some() && std::env::var_os("AURORA_DEMO_VR_START_CRASH").is_some() {
        log::warn!("AURORA_DEMO_VR_START_CRASH: the start ends where the VR runtime opens the graphics card");
        std::process::abort();
    }
}

/// The restart-into-VR offer's title and text: after a VR start that
/// crashed, a restart to try again (no headset was looked for); otherwise a
/// headset connected after the start, with VR set up at startup or not.
pub(super) fn restart_offer_text(start_crashed: bool, vr_set_up: bool) -> (&'static str, &'static str) {
    if start_crashed {
        (
            aurora_i18n::tr!("vr-restart-crashed-title"),
            aurora_i18n::tr!("vr-restart-crashed-body"),
        )
    } else if vr_set_up {
        (aurora_i18n::tr!("vr-restart-title"), aurora_i18n::tr!("vr-restart-body"))
    } else {
        (aurora_i18n::tr!("vr-restart-title"), aurora_i18n::tr!("vr-restart-body-set-up"))
    }
}

impl App {
    /// Before the first renderer: the last session ended while the VR
    /// runtime opened the card, and VR is wanted again.
    pub(super) fn vr_start_crash_at_start(&mut self) {
        // every renderer's VR step is marked from here on
        aurora_render::start_progress::on_vr_step(vr_step);
        let crashed = crate::crash::take_vr_start_crash();
        let wanted = crate::cli::get().vr || self.settings.camera.vr_at_start;
        let demo = std::env::var_os("AURORA_DEMO").is_some();
        let after = after_vr_start(crashed, wanted, self.settings.camera.vr_at_start, demo);
        if !after.skip {
            if crashed {
                log::info!("the last session ended while the VR runtime opened the graphics card: VR is not wanted now");
            }
            return;
        }
        log::warn!("the last session ended while the VR runtime opened the graphics card: this start opens without VR");
        // the runtime is not loaded again in this run: the card is not
        // opened through it (`open_renderer`), `--vr` does not enter VR
        // once in the world, and the VR button offers a restart without
        // asking it whether a headset is there (`restart_offer_text`)
        self.vr_runtime_gone = true;
        self.vr_start_crashed = true;
        self.vr_at_start = false;
        if after.setting_off {
            self.settings.camera.vr_at_start = false;
            self.settings.save();
        }
        self.login_form.vr_start_off = true;
    }

    /// The login card's answer: back on (true) or just read.
    pub(super) fn vr_start_off_answer(&mut self, back_on: bool) {
        self.login_form.vr_start_off = false;
        if back_on {
            // a demo run (the card's test) leaves the setting alone: the
            // settings are saved again on quit
            if std::env::var_os("AURORA_DEMO").is_some() {
                log::info!("demo: Set up VR at startup left as it is");
                return;
            }
            log::info!("Set up VR at startup turned back on from the login card");
            self.settings.camera.vr_at_start = true;
            self.settings.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_restart_offer_after_a_crashed_vr_start_says_so() {
        // whatever the setting, a run that skipped VR after a crash offers
        // the restart as a new try, not as a headset just connected
        for set_up in [false, true] {
            assert_eq!(
                restart_offer_text(true, set_up),
                (
                    aurora_i18n::tr!("vr-restart-crashed-title"),
                    aurora_i18n::tr!("vr-restart-crashed-body")
                )
            );
        }
        assert_eq!(restart_offer_text(false, true).1, aurora_i18n::tr!("vr-restart-body"));
        assert_eq!(restart_offer_text(false, false).1, aurora_i18n::tr!("vr-restart-body-set-up"));
    }

    #[test]
    fn only_a_start_that_wants_vr_again_skips_it() {
        // the reporter's way out: the setting edited off by hand
        assert_eq!(
            after_vr_start(true, false, false, false),
            AfterVrStart {
                skip: false,
                setting_off: false
            }
        );
        // no crash in the VR step
        assert_eq!(
            after_vr_start(false, true, true, false),
            AfterVrStart {
                skip: false,
                setting_off: false
            }
        );
        // the setting asked for it: off and saved
        assert_eq!(
            after_vr_start(true, true, true, false),
            AfterVrStart {
                skip: true,
                setting_off: true
            }
        );
        // `--vr` alone: skipped, no setting to change
        assert_eq!(
            after_vr_start(true, true, false, false),
            AfterVrStart {
                skip: true,
                setting_off: false
            }
        );
    }

    #[test]
    fn a_demo_run_never_changes_the_shared_setting() {
        assert_eq!(
            after_vr_start(true, true, true, true),
            AfterVrStart {
                skip: true,
                setting_off: false
            }
        );
    }
}
