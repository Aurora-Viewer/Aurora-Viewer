//! When this PC last lost its GPU device, kept in the crash root for the
//! next starts: for some days after it they write the GPU pass markers
//! (aurora-render's gpu_diagnostics/after_loss.rs), so that a repeat loss
//! names the pass it stopped in. Every viewer of the PC reads and writes the
//! same file, which holds only a time.
use aurora_render::gpu_diagnostics::Remember;
use std::path::{Path, PathBuf};

/// The time of the last loss, in Unix seconds.
const FILE: &str = "gpu-lost-at";

/// How long after a loss the starts record. The markers cost a little every
/// frame, so not for ever; a time and not a number of starts, which several
/// viewers opened together would use up at once.
const KEPT_S: u64 = 7 * 24 * 60 * 60;

/// The memory the PC must have free for the markers to turn themselves on:
/// they take up to a quarter of a gigabyte, and a scene still to load takes
/// two or more.
const ROOM: u64 = 4 << 30;

/// The folder of the file. A demo run keeps it only in a folder of its own
/// (`AURORA_DEMO_CRASH_DIR`): the demo runs of a PC share the other one, and
/// a loss forced in one must not change what the next ones measure.
fn folder(demo: bool, demo_dir: Option<std::ffi::OsString>) -> Option<PathBuf> {
    (!demo || demo_dir.is_some()).then(|| super::root_for(demo, demo_dir))
}

fn own_folder() -> Option<PathBuf> {
    folder(std::env::var_os("AURORA_DEMO").is_some(), std::env::var_os("AURORA_DEMO_CRASH_DIR"))
}

/// Before the first renderer: a recent loss turns the markers on.
pub(super) fn at_start() {
    aurora_render::gpu_diagnostics::set_room_check(|| {
        use sysinfo::{MemoryRefreshKind, RefreshKind, System};
        let memory = RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram());
        System::new_with_specifics(memory).available_memory() >= ROOM
    });
    if own_folder().is_some_and(|root| recent(&root, super::unix_now())) {
        aurora_render::gpu_diagnostics::after_earlier_loss();
    }
}

/// From the thread that reads a loss.
pub(super) fn remember(what: Remember) {
    if let Some(root) = own_folder() {
        keep(&root, what, super::unix_now());
    }
}

fn keep(root: &Path, what: Remember, now: u64) {
    let path = root.join(FILE);
    let _ = match what {
        Remember::Loss => std::fs::write(path, now.to_string()),
        Remember::Nothing => std::fs::remove_file(path),
    };
}

/// A time ahead of the clock (set back since) is no recent loss: it would
/// keep the markers on until the clock reaches it.
fn recent(root: &Path, now: u64) -> bool {
    super::read_limited(&root.join(FILE), 32)
        .ok()
        .and_then(|text| text.trim().parse::<u64>().ok())
        .and_then(|at| now.checked_sub(at))
        .is_some_and(|age| age <= KEPT_S)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A crash root of the test's own.
    fn root() -> PathBuf {
        let root = std::env::temp_dir().join(format!("aurora-crash-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        root
    }

    #[test]
    fn a_loss_is_remembered_for_seven_days_by_every_start() {
        let dir = root();
        let root = dir.as_path();
        let at = 1_800_000_000;
        assert!(!recent(root, at), "no loss yet");
        keep(root, Remember::Loss, at);
        // read, not taken: each of several viewers finds it
        assert!(recent(root, at) && recent(root, at));
        assert!(recent(root, at + 7 * 86_400));
        assert!(!recent(root, at + 7 * 86_400 + 1));
        // a later loss counts from its own time
        keep(root, Remember::Loss, at + 86_400);
        assert!(recent(root, at + 8 * 86_400));
        // the recording lost the device itself: forgotten
        keep(root, Remember::Nothing, at + 86_400);
        assert!(!recent(root, at + 86_400));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_is_no_past_time_remembers_nothing() {
        let dir = root();
        for text in ["", "yes", "-5", "1800000001", "18000000000000000000000000000000000000"] {
            std::fs::write(dir.join(FILE), text).unwrap();
            assert!(!recent(&dir, 1_800_000_000), "{text:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_demo_remembers_only_in_a_folder_of_its_own() {
        assert_eq!(folder(true, None), None);
        assert_eq!(folder(true, Some("own".into())), Some(PathBuf::from("own")));
        // a real session, whatever the demo's variable says
        assert_eq!(folder(false, Some("own".into())), Some(crate::crash::root_for(false, None)));
    }
}
