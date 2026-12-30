//! The driver's own report of a GPU device loss (`VK_EXT_device_fault`),
//! for the crash report: asked for when the device is created, where the
//! driver offers it, and read once after the first loss. It costs nothing
//! until a loss. The public part is fixed words and counts (model.rs); the
//! addresses and the driver's texts stay in a private file on the PC.
//! After a loss, for the next one, the pass the GPU stopped in too: a
//! marker at the end of each pass of the frame (`VK_AMD_buffer_marker`),
//! which costs a little every frame, hence off until a loss
//! (after_loss.rs; `AURORA_GPU_MARKERS=1` or `=0` decides instead).
//! Ported from KanikaBreed's GPU breadcrumbs (#2649).
mod after_loss;
mod model;
pub use after_loss::{Remember, after_earlier_loss, after_missed_loss, set_room_check};
pub(crate) use model::pass;
pub use model::{LaterLoss, Report};
#[cfg(not(target_vendor = "apple"))]
mod recorder;
#[cfg(target_vendor = "apple")]
#[path = "none.rs"]
mod recorder;
#[cfg(target_vendor = "apple")]
pub(crate) use recorder::vulkan;
pub(crate) use recorder::{FrameMarkers, Recorder};
pub use recorder::{LossNote, first_loss, later_loss, set_loss_sink, set_sink};
#[cfg(not(target_vendor = "apple"))]
pub(crate) mod vulkan;

use std::cell::Cell;

thread_local! {
    static OPENING: Cell<bool> = const { Cell::new(false) };
}

/// True while [`refusal_as_error`] opens a device on this thread: the
/// panic hook leaves a panic now to it when [`is_refusal_panic`] says it
/// is the driver refusing the device (aurora-viewer logging.rs).
pub fn in_guarded_open() -> bool {
    OPENING.with(Cell::get)
}

/// wgpu-hal's panic for a device the driver refused with
/// `VK_ERROR_FEATURE_NOT_PRESENT` or `VK_ERROR_EXTENSION_NOT_PRESENT`:
/// the pinned wgpu-hal (vulkan/adapter.rs `open_with_callback`) takes those
/// two as its caller's error (`hal_usage_error`) instead of returning them,
/// the words being ash's own for the two results. Any other panic there
/// is a bug and is reported as one.
pub fn is_refusal_panic(message: &str) -> bool {
    message
        .strip_prefix("wgpu-hal invariant was violated (usage error): ")
        .is_some_and(|result| REFUSALS.contains(&result))
}

/// ash's words (`Display` of `vk::Result`) for the two refusals.
const REFUSALS: [&str; 2] = [
    "Requested feature is not available on this device",
    "Extension specified does not exist",
];

/// Runs `open`, a wgpu-hal device creation, its panic for a refused
/// extension or feature ([`is_refusal_panic`]) returned as an error when
/// the fault report is `asked` for. A driver that lists the extension and
/// its feature should not refuse them (the Vulkan specification returns
/// those two for what is not supported), but one that does keeps its card:
/// the caller opens again without the report. The panic comes once
/// `vkCreateDevice` has failed, nothing of the device made; another panic
/// goes on, and an open that does not ask for the report is not guarded,
/// as on main.
pub(crate) fn refusal_as_error<T, E: std::fmt::Display>(asked: bool, open: impl FnOnce() -> Result<T, E>) -> Result<T, String> {
    if !asked {
        return open().map_err(|e| e.to_string());
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            OPENING.with(|g| g.set(false));
        }
    }
    OPENING.with(|g| g.set(true));
    let _reset = Reset;
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(open)) {
        Ok(opened) => opened.map_err(|e| e.to_string()),
        Err(payload) => {
            let message = payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()));
            match message {
                Some(message) if is_refusal_panic(&message) => Err(message),
                _ => std::panic::resume_unwind(payload),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{in_guarded_open, refusal_as_error};

    /// The words match ash's for the two results, and nothing else is
    /// taken.
    #[cfg(not(target_vendor = "apple"))]
    #[test]
    fn the_refusal_panic_is_wgpu_hals_for_the_two_results() {
        use super::is_refusal_panic;
        use ash::vk::Result;
        let hal = |result: Result| format!("wgpu-hal invariant was violated (usage error): {result}");
        assert!(is_refusal_panic(&hal(Result::ERROR_FEATURE_NOT_PRESENT)));
        assert!(is_refusal_panic(&hal(Result::ERROR_EXTENSION_NOT_PRESENT)));
        assert!(!is_refusal_panic(&hal(Result::ERROR_INITIALIZATION_FAILED)));
        assert!(!is_refusal_panic("Requested feature is not available on this device"));
        assert!(!is_refusal_panic("index out of bounds"));
    }

    /// Asked for: the refusal comes back as an error, the flag set only
    /// meanwhile; another panic goes on; not asked for: not guarded.
    #[test]
    fn a_refused_open_is_an_error_only_when_the_report_is_asked_for() {
        let refusal = "wgpu-hal invariant was violated (usage error): Extension specified does not exist";
        let opened: Result<(), String> = refusal_as_error(true, || -> Result<(), String> {
            assert!(in_guarded_open());
            std::panic::panic_any(refusal.to_owned())
        });
        assert_eq!(opened, Err(refusal.to_owned()));
        assert!(!in_guarded_open());
        assert_eq!(refusal_as_error(true, || Err::<(), _>("lost")), Err("lost".to_owned()));
        assert_eq!(refusal_as_error(true, || Ok::<_, String>(7)), Ok(7));
        let other = std::panic::catch_unwind(|| refusal_as_error(true, || -> Result<(), String> { panic!("index out of bounds") }));
        assert!(other.is_err() && !in_guarded_open());
        let unguarded = std::panic::catch_unwind(|| {
            refusal_as_error(false, || -> Result<(), String> {
                assert!(!in_guarded_open());
                std::panic::panic_any(refusal.to_owned())
            })
        });
        assert!(unguarded.is_err());
    }
}
