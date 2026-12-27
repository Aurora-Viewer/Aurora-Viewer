//! When this PC last lost its GPU device, kept in the crash root for the
//! next starts: for some days after it they write the GPU pass markers
//! (aurora-render's gpu_diagnostics/after_loss.rs), so that a repeat loss
//! can name the pass it stopped in. That loss removes the time again, or,
//! where it named no pass, leaves it for one more. Every viewer of this user
//! but a demo run reads and writes the same file, which holds the time and
//! whether such a loss came since.
use crate::sys_probe::SystemMemory;
use aurora_render::gpu_diagnostics::Remember;
use std::path::{Path, PathBuf};

/// The time of the last loss on a device that did not record by itself, in
/// Unix seconds, and [`MISSED`] behind it.
const FILE: &str = "gpu-lost-at";

/// A loss since then was recorded and named no pass.
const MISSED: &str = "missed";

/// How long after a loss the starts record. The markers cost a little every
/// frame, so not for ever; a time and not a number of starts, which several
/// viewers opened together would use up at once.
pub(super) const KEPT_S: u64 = 7 * 24 * 60 * 60;

/// The memory the PC must have free for the markers to turn themselves on:
/// they take up to a quarter of a gigabyte, and a scene still to load takes
/// two or more. On Windows under the commit limit too, where the allocations
/// fail whatever memory is free (`SystemMemory`).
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
    aurora_render::gpu_diagnostics::set_room_check(|| room(crate::sys_probe::system_memory()));
    let Some(root) = own_folder().filter(|root| recent(root, super::unix_now())) else {
        return;
    };
    if held(&root).is_some_and(|(_, missed)| missed) {
        aurora_render::gpu_diagnostics::after_missed_loss();
    } else {
        aurora_render::gpu_diagnostics::after_earlier_loss();
    }
}

/// `ROOM` is free.
fn room(memory: Option<SystemMemory>) -> bool {
    memory.is_some_and(|m| m.available >= ROOM && (m.commit_limit == 0 || m.commit_limit.saturating_sub(m.committed) >= ROOM))
}

/// From the thread that reads a loss.
pub(super) fn remember(what: Remember) {
    if let Some(root) = own_folder() {
        keep(&root, what, super::unix_now());
    }
}

fn keep(root: &Path, what: Remember, now: u64) {
    let path = root.join(FILE);
    // whole or not at all, another viewer writing it at the same time or not
    let write = |text: String| crate::atomic_file::write(&path, text.as_bytes());
    let _ = match what {
        Remember::Loss => write(now.to_string()),
        // its time stays: the seven days are the first loss's
        Remember::Missed => match held(root) {
            Some((at, _)) => write(format!("{at} {MISSED}")),
            None => return,
        },
        Remember::Nothing => std::fs::remove_file(&path),
    };
}

/// The time in the file, and whether a loss since named no pass.
fn held(root: &Path) -> Option<(u64, bool)> {
    let text = super::read_limited(&root.join(FILE), 32).ok()?;
    let text = text.trim();
    let (at, missed) = match text.split_once(' ') {
        Some((at, MISSED)) => (at, true),
        _ => (text, false),
    };
    Some((at.parse().ok()?, missed))
}

/// A time ahead of the clock (set back since) is no recent loss: it would
/// keep the markers on until the clock reaches it.
fn recent(root: &Path, now: u64) -> bool {
    held(root).and_then(|(at, _)| now.checked_sub(at)).is_some_and(|age| age <= KEPT_S)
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
        // a device that recorded by itself was lost: forgotten
        keep(root, Remember::Nothing, at + 86_400);
        assert!(!recent(root, at + 86_400));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_loss_that_named_no_pass_keeps_the_time_of_the_loss_before_it() {
        let dir = root();
        let root = dir.as_path();
        let at = 1_800_000_000;
        // nothing remembered (another viewer's loss removed it): nothing to go on with
        keep(root, Remember::Missed, at);
        assert_eq!(held(root), None);
        keep(root, Remember::Loss, at);
        assert_eq!(held(root), Some((at, false)));
        keep(root, Remember::Missed, at + 86_400);
        assert_eq!(held(root), Some((at, true)));
        assert!(recent(root, at + 7 * 86_400) && !recent(root, at + 7 * 86_400 + 1));
        // the next loss with the markers ends it, one without them begins anew
        keep(root, Remember::Loss, at + 86_400);
        assert_eq!(held(root), Some((at + 86_400, false)));
        keep(root, Remember::Nothing, at + 86_400);
        assert_eq!(held(root), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn two_viewers_that_write_at_once_leave_a_whole_time() {
        let dir = root();
        let root = dir.as_path();
        let at = 1_800_000_000;
        keep(root, Remember::Loss, at);
        std::thread::scope(|scope| {
            let write = || {
                for _ in 0..50 {
                    keep(root, Remember::Loss, at);
                    keep(root, Remember::Missed, at);
                }
            };
            let writing = [scope.spawn(write), scope.spawn(write)];
            while !writing.iter().all(|thread| thread.is_finished()) {
                // (refused for a moment on Windows: read again)
                if let Ok(text) = std::fs::read_to_string(root.join(FILE)) {
                    assert!(["1800000000", "1800000000 missed"].contains(&text.as_str()), "{text:?}");
                }
            }
        });
        assert_eq!(held(root).map(|(at, _)| at), Some(at));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_markers_need_room_in_the_memory_and_under_windows_commit_limit() {
        let gb = 1 << 30;
        let pc = |available, committed, commit_limit| {
            Some(SystemMemory {
                total: 16 * gb,
                available,
                committed,
                commit_limit,
            })
        };
        // no commit limit (0) on Linux
        assert!(room(pc(4 * gb, 0, 0)));
        assert!(!room(pc(4 * gb - 1, 0, 0)));
        assert!(room(pc(8 * gb, 20 * gb, 24 * gb)));
        // memory free, all but promised to the programs: pools are refused
        assert!(!room(pc(8 * gb, 21 * gb, 24 * gb)));
        assert!(!room(pc(8 * gb, 25 * gb, 24 * gb)));
        assert!(!room(None), "not known");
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
