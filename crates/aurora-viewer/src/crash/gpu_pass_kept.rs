//! The GPU pass of a loss whose session needed no crash report: the viewer
//! recovered and was closed normally, so its folder goes, and the loss had
//! turned the pass markers off again (aurora-render's
//! gpu_diagnostics/after_loss.rs). The pass is kept in the crash root, and
//! every report of the next days names it in a row of its own, as another
//! session's. Not taken by the first of them: nobody knows whether that one
//! is sent. The file holds times, the viewer and the card of that session
//! (the report around the row can be of others), and the numbers of the
//! session's own files.
use super::{GPU_FAULT, GPU_FAULT_LATER};
use aurora_render::gpu_diagnostics::{LaterLoss, Report};
use std::path::Path;

/// `k1`, the time of the loss in Unix seconds (with both passes the later
/// loss's) and how many seconds earlier the first of both was, else 0; `on`
/// with the viewer and the card; then the session's files, a line each: the first loss's, a
/// later one's, or both.
const FILE: &str = "gpu-pass-kept";

/// The losses of a session whose markers said where the GPU stopped.
struct Passes {
    first: Option<Report>,
    later: Option<LaterLoss>,
}

impl Passes {
    fn of(first: Option<&str>, later: Option<&str>) -> Option<Self> {
        let first = first.and_then(Report::decode_public).filter(Report::pass_read);
        let later = later.and_then(LaterLoss::decode_public).filter(LaterLoss::pass_read);
        (first.is_some() || later.is_some()).then_some(Self { first, later })
    }

    /// The first loss was `earlier` seconds before the later one.
    fn text(&self, earlier: u64) -> String {
        let first = self.first.as_ref().and_then(Report::pass_text);
        let earlier = if earlier < 3600 {
            String::new()
        } else {
            format!(" ({} earlier)", span(earlier))
        };
        first
            .map(|pass| format!("loss 1{earlier}: {pass}"))
            .into_iter()
            .chain(self.later.as_ref().map(LaterLoss::text))
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// A time span in words.
fn span(seconds: u64) -> String {
    match seconds / 3600 {
        0 => "less than an hour".to_owned(),
        hours @ 1..48 => format!("{hours} h"),
        hours => format!("{} days", hours / 24),
    }
}

/// Removes the folder of a session that ended with nothing to report, its
/// pass kept first. `root` is the crash root as this process was given it:
/// the watcher's `dir` is a canonical path (mod.rs `session_dir`), whose
/// parent is spelled otherwise on Windows (`\\?\`), or is another folder in
/// a packaged application. A folder whose pass could not be kept stays, for
/// the next start to do this again, without the driver's addresses and
/// texts (its log names the card); not where that start would take it for a
/// crash (a session ended by an update).
pub(super) fn remove_session(dir: &Path, root: &Path) {
    if keeps(root) && !keep(dir, super::unix_now()) && !super::should_report(dir, 0) {
        let _ = std::fs::remove_file(dir.join(super::GPU_FAULT_PRIVATE));
        return;
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Not in the folder the demo runs of a PC share: a loss forced in one is
/// not for the reports of the next ones (as gpu_lost_lately.rs `folder`).
fn keeps(root: &Path) -> bool {
    root != super::root_for(true, None)
}

/// Keeps the pass of the session `dir`, unless a newer one is kept already
/// (two viewers open at once). False where it could not be read or written
/// and a report could still name it: not older than its seven days, nor
/// than the one kept.
fn keep(dir: &Path, now: u64) -> bool {
    let Some(root) = dir.parent() else { return true };
    let mut unread = false;
    let mut read = |name| {
        super::read_limited(&dir.join(name), 256)
            .inspect_err(|error| unread |= error.kind() != std::io::ErrorKind::NotFound)
            .ok()
    };
    let (first, later) = (read(GPU_FAULT), read(GPU_FAULT_LATER));
    // when the file was written: at the loss, a later one leaves it alone
    // (mod.rs `write_loss`). On Linux the folder can wait for days for the
    // next start.
    let written = |name| {
        let modified = std::fs::metadata(dir.join(name)).ok()?.modified().ok()?;
        Some(modified.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs())
    };
    let over = |at: u64| now.saturating_sub(at) > super::gpu_lost_lately::KEPT_S;
    let newer_kept = |at: u64| held(root).is_some_and(|held| (at..=now).contains(&held.at));
    if unread {
        let newest = written(GPU_FAULT).max(written(GPU_FAULT_LATER));
        return newest.is_none_or(|at| over(at) || newer_kept(at.min(now)));
    }
    let Some(passes) = Passes::of(first.as_deref(), later.as_deref()) else {
        return true;
    };
    let name = if passes.later.is_some() { GPU_FAULT_LATER } else { GPU_FAULT };
    // gone since it was read: another process removes it, its pass kept
    let Some(at) = written(name).map(|at| at.min(now)) else {
        return true;
    };
    let earlier = written(GPU_FAULT)
        .filter(|_| passes.first.is_some())
        .map_or(0, |first| at.saturating_sub(first));
    let mut text = format!("k1 {at} {earlier}\n");
    if let Some(on) = super::summary::viewer_and_card(dir) {
        text.push_str(&format!("on {on}\n"));
    }
    // after all that is read of the folder: another process that removes it
    // meanwhile has kept its pass before
    if newer_kept(at) {
        return true;
    }
    text.extend(passes.first.map(|first| first.encode_public()));
    text.extend(passes.later.map(|later| later.encode_public()));
    crate::atomic_file::write(&root.join(FILE), text.as_bytes()).is_ok() || over(at)
}

/// What the file holds.
struct Held {
    at: u64,
    earlier: u64,
    on: Option<String>,
    passes: Passes,
}

fn held(root: &Path) -> Option<Held> {
    let text = super::read_limited(&root.join(FILE), 512).ok()?;
    let mut lines = text.lines();
    let times = lines.next()?.strip_prefix("k1 ")?;
    let (at, earlier) = times.split_once(' ').unwrap_or((times, "0"));
    let (at, earlier) = (at.parse().ok()?, earlier.parse().ok()?);
    let lines: Vec<&str> = lines.collect();
    let line = |tag: char| lines.iter().copied().find(|line| line.starts_with(tag));
    Some(Held {
        at,
        earlier,
        on: line('o').and_then(|line| Some(super::summary::label(line.strip_prefix("on ")?, 220))),
        passes: Passes::of(line('f'), line('l'))?,
    })
}

/// The "GPU pass in another session" row of the report of the session
/// `dir`, for as long after that loss as a loss is remembered.
pub(super) fn row(dir: &Path, now: u64) -> Option<String> {
    let Held { at, earlier, on, passes } = held(dir.parent()?)?;
    let age = now.checked_sub(at).filter(|age| *age <= super::gpu_lost_lately::KEPT_S)?;
    let on = on.map(|on| format!("{on}, ")).unwrap_or_default();
    Some(format!("{} before this report, {on}{}", span(age), passes.text(earlier)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A crash root with one session in it.
    fn session() -> (std::path::PathBuf, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("aurora-crash-test-{}", uuid::Uuid::new_v4()));
        let dir = root.join("session");
        std::fs::create_dir_all(&dir).unwrap();
        (root, dir)
    }

    fn hours_after(now: u64, hours: u64) -> u64 {
        now + hours * 3600
    }

    #[test]
    fn a_pass_is_kept_for_the_reports_of_seven_days() {
        let (root, dir) = session();
        std::fs::write(dir.join(GPU_FAULT_LATER), "l1 2 8 6\n").unwrap();
        keep(&dir, super::super::unix_now());
        let now = super::super::unix_now();
        let row = |hours| row(&dir, hours_after(now, hours));
        let pass = "before this report, loss 2: the ray-traced passes [ray-traced]";
        assert_eq!(row(0), Some(format!("less than an hour {pass}")));
        // read, not taken: the report before may not have been sent
        assert_eq!(row(5), Some(format!("5 h {pass}")));
        assert_eq!(row(6 * 24), Some(format!("6 days {pass}")));
        assert_eq!(row(7 * 24 + 1), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_a_pass_that_was_read_is_kept() {
        let (root, dir) = session();
        // no loss, no markers, or the loss simulated or not confirmed
        for (first, later) in [
            ("f1 1 1 1 0 0 0 0\n", ""),
            ("f1 1 1 3 0 0 0 1\n", ""),
            ("f2 1 1 3 0 0 0 1 5 0\n", "l1 2 6 0\n"),
            ("private-text\n", "l1 2 private-text 6\n"),
        ] {
            std::fs::write(dir.join(GPU_FAULT), first).unwrap();
            std::fs::write(dir.join(GPU_FAULT_LATER), later).unwrap();
            keep(&dir, super::super::unix_now());
            assert!(!root.join(FILE).exists(), "{first}{later}");
        }
        // on at both losses: both are named
        std::fs::write(dir.join(GPU_FAULT), "f2 1 1 3 0 0 0 1 8 1\n").unwrap();
        std::fs::write(dir.join(GPU_FAULT_LATER), "l1 2 8 6\n").unwrap();
        keep(&dir, super::super::unix_now());
        let now = super::super::unix_now();
        let text = row(&dir, now).unwrap();
        assert!(
            text.ends_with("loss 1: the shadow maps [shadows]; loss 2: the ray-traced passes [ray-traced]"),
            "{text}"
        );
        // a changed file publishes nothing of its own
        std::fs::write(root.join(FILE), format!("k1 {now}\nprivate-text\n")).unwrap();
        assert_eq!(row(&dir, now), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Loss 2 has its pass and ends the recording; loss 3, hours later, is
    /// not recorded, and saves the files again as they are.
    #[test]
    fn a_pass_is_dated_by_its_own_loss_and_not_by_a_later_one() {
        let now = super::super::unix_now();
        let hours_ago = |hours: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(now - hours * 3600);
        for (name, before, recorded) in [
            (GPU_FAULT_LATER, "l1 2 4 0\n", "l1 2 8 6\n"),
            (GPU_FAULT, "f2 1 1 9 0 0 0 0 3 0\n", "f2 1 1 3 0 0 0 1 8 6\n"),
        ] {
            let (root, dir) = session();
            let save = |text| super::super::write_loss(&dir, "pending", name, text);
            save(before);
            save(recorded);
            assert_eq!(std::fs::read_to_string(dir.join(name)).unwrap(), recorded);
            let file = std::fs::File::options().write(true).open(dir.join(name)).unwrap();
            file.set_modified(hours_ago(9)).unwrap();
            drop(file);
            save(recorded);
            keep(&dir, now);
            let text = row(&dir, now).unwrap();
            assert!(text.starts_with("9 h before this report, loss "), "{text}");
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    /// Its pass is read after it, by the thread that waits for the driver.
    #[test]
    fn a_later_loss_keeps_its_date_when_its_pass_is_read() {
        let now = super::super::unix_now();
        let (root, dir) = session();
        let save = |text| super::super::write_loss(&dir, "pending", GPU_FAULT_LATER, text);
        // the same loss, and one of its own
        for (text, age) in [
            ("l1 2 8 6\n", "9 h before this report, loss 2: "),
            ("l1 3 8 6\n", "less than an hour before this report, loss 3: "),
        ] {
            save("l1 2 4 0\n");
            let file = std::fs::File::options().write(true).open(dir.join(GPU_FAULT_LATER)).unwrap();
            file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(now - 9 * 3600))
                .unwrap();
            drop(file);
            save(text);
            let now = super::super::unix_now();
            keep(&dir, now);
            let text = row(&dir, now).unwrap();
            assert!(text.starts_with(age), "{text}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The driver gives its report on the first loss hours after it, if at all.
    #[test]
    fn a_driver_s_late_report_leaves_the_loss_its_date() {
        let now = super::super::unix_now();
        let (root, dir) = session();
        let save = |text| super::super::write_loss(&dir, "pending", GPU_FAULT, text);
        save("f2 1 1 2 0 0 0 1 8 6\n");
        let file = std::fs::File::options().write(true).open(dir.join(GPU_FAULT)).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(now - 9 * 3600))
            .unwrap();
        drop(file);
        let whole = "f2 1 1 6 2 1 10 1 8 6\n";
        save(whole);
        assert_eq!(std::fs::read_to_string(dir.join(GPU_FAULT)).unwrap(), whole);
        keep(&dir, now);
        let text = row(&dir, now).unwrap();
        assert!(text.starts_with("9 h before this report, loss 1: "), "{text}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_session_whose_pass_could_not_be_kept_waits_for_the_next_start() {
        let now = super::super::unix_now();
        for (closed, days_ago, waits) in [
            (true, 0, true),
            // no report would name it any more
            (true, 8, false),
            // ended by an update: the next start would report a crash
            (false, 0, false),
        ] {
            let (root, dir) = session();
            if closed {
                std::fs::write(dir.join("normal"), []).unwrap();
            }
            std::fs::write(dir.join(GPU_FAULT_LATER), "l1 2 8 6\n").unwrap();
            let file = std::fs::File::options().write(true).open(dir.join(GPU_FAULT_LATER)).unwrap();
            file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(now - days_ago * 86_400))
                .unwrap();
            drop(file);
            // in the way of the file, as a full disk is
            std::fs::create_dir_all(root.join(FILE).join("full")).unwrap();
            remove_session(&dir, &root);
            assert_eq!(dir.exists(), waits, "closed: {closed}, {days_ago} days ago");
            if waits {
                std::fs::remove_dir_all(root.join(FILE)).unwrap();
                remove_session(&dir, &root);
                assert!(!dir.exists());
                assert!(row(&dir, now).unwrap().contains("loss 2: "));
            }
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn a_session_whose_pass_could_not_be_read_waits_for_the_next_start() {
        let now = super::super::unix_now();
        for (name, text) in [(GPU_FAULT, "f2 1 1 3 0 0 0 1 8 6\n"), (GPU_FAULT_LATER, "l1 2 8 6\n")] {
            let (root, dir) = session();
            std::fs::write(dir.join("normal"), []).unwrap();
            // no file to read, as one another program holds
            std::fs::create_dir(dir.join(name)).unwrap();
            remove_session(&dir, &root);
            assert!(dir.exists(), "{name}");
            // no report would name it any more
            assert!(keep(&dir, now + 8 * 86_400), "{name}");
            std::fs::remove_dir(dir.join(name)).unwrap();
            std::fs::write(dir.join(name), text).unwrap();
            remove_session(&dir, &root);
            assert!(!dir.exists(), "{name}");
            let text = row(&dir, super::super::unix_now()).unwrap();
            assert!(text.contains("the ray-traced passes"), "{name}: {text}");
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn a_session_whose_pass_could_not_be_read_goes_once_a_newer_one_is_kept() {
        let (root, dir) = session();
        std::fs::write(dir.join("normal"), []).unwrap();
        std::fs::create_dir(dir.join(GPU_FAULT_LATER)).unwrap();
        let lost = super::super::unix_now();
        for (kept, waits) in [(lost - 100, true), (lost, false)] {
            std::fs::write(root.join(FILE), format!("k1 {kept}\nl1 3 8 1\n")).unwrap();
            remove_session(&dir, &root);
            assert_eq!(dir.exists(), waits, "{}", lost - kept);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_session_that_waits_keeps_its_log_and_not_the_driver_s_addresses() {
        let (root, dir) = session();
        for (name, text) in [
            ("normal", ""),
            (GPU_FAULT_LATER, "l1 2 8 6\n"),
            ("session.log", "GPU: a card\n"),
            (super::super::GPU_FAULT_PRIVATE, "0x1234\n"),
        ] {
            std::fs::write(dir.join(name), text).unwrap();
        }
        std::fs::create_dir_all(root.join(FILE).join("full")).unwrap();
        remove_session(&dir, &root);
        assert!(dir.join("session.log").exists());
        assert!(!dir.join(super::super::GPU_FAULT_PRIVATE).exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The row's age is the later loss's: the first one's own is told by how
    /// much earlier it was.
    #[test]
    fn two_passes_of_one_session_have_each_their_own_age() {
        let now = super::super::unix_now();
        for (first_hours, expected) in [
            (
                30,
                "2 h before this report, loss 1 (28 h earlier): the shadow maps [shadows]; loss 3: ",
            ),
            (2, "2 h before this report, loss 1: the shadow maps [shadows]; loss 3: "),
        ] {
            let (root, dir) = session();
            for (name, text, hours) in [
                (GPU_FAULT, "f2 1 1 3 0 0 0 1 8 1\n", first_hours),
                (GPU_FAULT_LATER, "l1 3 8 6\n", 2),
            ] {
                std::fs::write(dir.join(name), text).unwrap();
                let file = std::fs::File::options().write(true).open(dir.join(name)).unwrap();
                file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(now - hours * 3600))
                    .unwrap();
            }
            keep(&dir, now);
            let text = row(&dir, now).unwrap();
            assert!(text.starts_with(expected), "{text}");
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn the_row_names_the_viewer_and_the_card_of_its_session() {
        let (root, dir) = session();
        let now = super::super::unix_now();
        std::fs::write(dir.join(GPU_FAULT_LATER), "l1 2 8 6\n").unwrap();
        let on = "Aurora 0.9.16, NVIDIA GeForce RTX 4080 (discrete, Vulkan)";
        let held = |on: &str| std::fs::write(root.join(FILE), format!("k1 {now}\non {on}\nl1 2 8 6\n")).unwrap();
        held(on);
        let expected = format!("less than an hour before this report, {on}, loss 2: the ray-traced passes [ray-traced]");
        assert_eq!(row(&dir, now), Some(expected));
        // a changed file breaks no table
        held("a | `b` <c>");
        let text = row(&dir, now).unwrap();
        assert!(!text.contains(['|', '`', '<']), "{text}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_forced_loss_of_a_demo_run_is_not_kept_for_the_next_ones() {
        let root = |demo, dir: Option<&str>| super::super::root_for(demo, dir.map(Into::into));
        assert!(!keeps(&root(true, None)));
        // a demo folder of the test's own, and the real sessions'
        assert!(keeps(&root(true, Some("own"))) && keeps(&root(false, None)));
    }

    /// The watcher's own root decides, and not the session's canonical path.
    #[test]
    fn a_demo_s_watcher_knows_the_folder_the_demo_runs_share() {
        // what a demo run without a folder of its own hands to its watcher
        let shared = super::super::root_for(true, None);
        let command = super::super::helper_command(&shared.join("session"), "--crash-watch", true).unwrap();
        let handed = command.get_envs().find(|(name, _)| *name == "AURORA_DEMO_CRASH_DIR");
        let watcher_root = super::super::root_for(true, handed.unwrap().1.map(Into::into));
        for (watcher_root, kept) in [(watcher_root, false), ("own".into(), true)] {
            let (root, dir) = session();
            std::fs::write(dir.join(GPU_FAULT_LATER), "l1 2 8 6\n").unwrap();
            let dir = dir.canonicalize().unwrap();
            remove_session(&dir, &watcher_root);
            assert!(!dir.exists());
            assert_eq!(root.join(FILE).exists(), kept, "{}", watcher_root.display());
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn the_newest_of_two_sessions_passes_stays() {
        let (root, dir) = session();
        let now = super::super::unix_now();
        std::fs::write(dir.join(GPU_FAULT_LATER), "l1 2 8 6\n").unwrap();
        // another viewer's, lost after this one's
        let kept = |at| std::fs::write(root.join(FILE), format!("k1 {at}\nl1 3 8 1\n")).unwrap();
        kept(now + 1);
        keep(&dir, now + 2);
        assert!(row(&dir, now + 2).unwrap().contains("loss 3"));
        // lost before it, or at a time the clock has not reached
        for at in [now - 100, now + 1000] {
            kept(at);
            keep(&dir, now + 2);
            assert!(row(&dir, now + 2).unwrap().contains("loss 2"), "{at}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
