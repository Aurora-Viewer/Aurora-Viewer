//! A start after the last one ended while the VR runtime opened the
//! graphics card (#6217). With VR set up at startup, the renderer opens
//! the card through the runtime (`Renderer::new`); a runtime or a
//! driver layer that crashes there (SteamVR's `amdlvr64`) does it at every
//! start, before the window shows, so Preferences › Camera › VR is out of
//! reach. The session marks that step (`crash::vr_start`), until the
//! renderer's start reaches its shaders; the next start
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

/// The renderer's VR step is over once its start compiles shaders
/// (`start_progress::Phase::Pipelines`): the graphics card is open by then,
/// through the runtime or without it.
fn vr_step_over(phase: aurora_render::start_progress::Phase) -> bool {
    phase >= aurora_render::start_progress::Phase::Pipelines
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
        // the card is not opened through the runtime again in this run
        // (`open_renderer`), and `--vr` does not enter VR once in the
        // world; the VR button still asks the runtime whether a headset is
        // there (`vr_headset_ready`, no graphics card opened)
        self.vr_runtime_gone = true;
        self.vr_at_start = false;
        if after.setting_off {
            self.settings.camera.vr_at_start = false;
            self.settings.save();
        }
        self.login_form.vr_start_off = true;
    }

    /// The first renderer, its VR step marked for the next start: from
    /// the call to the shaders' compile, which a thread watches for
    /// (`start_progress`, read from any thread while `Renderer::new` holds
    /// this one), so a crash there is not taken for the runtime's.
    /// `AURORA_DEMO_VR_START_CRASH=1` (demo, VR set up: `--vr`) ends the
    /// process in that step, as the runtime of #6217 does.
    pub(super) fn open_first_renderer(&mut self, window: &Arc<Window>) -> Result<Renderer, aurora_render::RenderError> {
        // as `open_renderer` decides it
        let vr = !self.vr_runtime_gone && (crate::cli::get().vr || self.settings.camera.vr_at_start);
        if !vr {
            return self.open_renderer(window);
        }
        crate::crash::vr_start(true);
        if std::env::var_os("AURORA_DEMO").is_some() && std::env::var_os("AURORA_DEMO_VR_START_CRASH").is_some() {
            log::warn!("AURORA_DEMO_VR_START_CRASH: the start ends where the VR runtime opens the graphics card");
            std::process::abort();
        }
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let watch = {
            let done = Arc::clone(&done);
            std::thread::Builder::new().name("aurora-vr-start".into()).spawn(move || {
                while !done.load(std::sync::atomic::Ordering::Acquire) {
                    if vr_step_over(aurora_render::start_progress::snapshot().phase) {
                        crate::crash::vr_start(false);
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            })
        };
        let created = self.open_renderer(window);
        done.store(true, std::sync::atomic::Ordering::Release);
        if let Ok(watch) = watch {
            let _ = watch.join();
        }
        crate::crash::vr_start(false);
        created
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
    fn the_vr_step_ends_where_the_shaders_start() {
        use aurora_render::start_progress::Phase;
        assert!(!vr_step_over(Phase::Starting));
        assert!(!vr_step_over(Phase::GpuDevice));
        assert!(vr_step_over(Phase::Pipelines));
        assert!(vr_step_over(Phase::Ready));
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
