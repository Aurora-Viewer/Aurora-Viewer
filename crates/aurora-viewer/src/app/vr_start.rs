//! A start after the last one ended while the VR runtime opened the
//! graphics card (#6217). With VR set up at startup, the first renderer
//! opens the card through the runtime (`open_renderer`); a runtime or a
//! driver layer that crashes there (SteamVR's `amdlvr64`) does it at every
//! start, before the window shows, so Preferences › Camera › VR is out of
//! reach. The session marks that step (`crash::vr_start`); the next start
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
/// `demo`: the shared settings are never changed by a demo run.
fn after_vr_start(crashed: bool, wanted: bool, setting: bool, demo: bool) -> AfterVrStart {
    let skip = crashed && wanted;
    AfterVrStart {
        skip,
        setting_off: skip && setting && !demo,
    }
}

impl App {
    /// Before the first renderer: the last session ended while the VR
    /// runtime opened the card, and VR is wanted again.
    pub(super) fn vr_start_crash_at_start(&mut self) {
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
        // not loaded again in this run (`open_renderer`), and `--vr` does
        // not enter VR once in the world
        self.vr_runtime_gone = true;
        self.vr_at_start = false;
        if after.setting_off {
            self.settings.camera.vr_at_start = false;
            self.settings.save();
        }
        self.login_form.vr_start_off = true;
    }

    /// The first renderer, its VR step marked for the next start.
    /// `AURORA_DEMO_VR_START_CRASH=1` (demo, VR set up: `--vr`) ends the
    /// process in that step, as the runtime of #6217 does.
    pub(super) fn open_first_renderer(&mut self, window: &Arc<Window>) -> Result<Renderer, aurora_render::RenderError> {
        // as `open_renderer` decides it
        let vr = !self.vr_runtime_gone && (crate::cli::get().vr || self.settings.camera.vr_at_start);
        if vr {
            crate::crash::vr_start(true);
            if std::env::var_os("AURORA_DEMO").is_some() && std::env::var_os("AURORA_DEMO_VR_START_CRASH").is_some() {
                log::warn!("AURORA_DEMO_VR_START_CRASH: the start ends where the VR runtime opens the graphics card");
                std::process::abort();
            }
        }
        let created = self.open_renderer(window);
        if vr {
            crate::crash::vr_start(false);
        }
        created
    }

    /// The login card's answer: back on (true) or just read.
    pub(super) fn vr_start_off_answer(&mut self, back_on: bool) {
        self.login_form.vr_start_off = false;
        if back_on {
            log::info!("Set up VR at startup turned back on from the login card");
            self.settings.camera.vr_at_start = true;
            // a demo run (the card's test) leaves the shared settings file alone
            if std::env::var_os("AURORA_DEMO").is_none() {
                self.settings.save();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
