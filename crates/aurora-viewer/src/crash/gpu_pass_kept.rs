//! The GPU pass of a loss whose session needed no crash report: the viewer
//! recovered and was closed normally, so its folder goes, and the loss had
//! turned the pass markers off again (aurora-render's
//! gpu_diagnostics/after_loss.rs). The pass is kept in the crash root, and
//! every report of the next days names it in a row of its own, as another
//! session's. Not taken by the first of them: nobody knows whether that one
//! is sent. The file holds a time and the numbers of the session's own files.
use super::{GPU_FAULT, GPU_FAULT_LATER};
use aurora_render::gpu_diagnostics::{LaterLoss, Report};
use std::path::Path;

/// `k1` and the time of the loss in Unix seconds, then the session's files,
/// a line each: the first loss's, a later one's, or both.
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

    fn text(&self) -> String {
        let first = self.first.as_ref().and_then(Report::pass_text);
        first
            .map(|pass| format!("loss 1: {pass}"))
            .into_iter()
            .chain(self.later.as_ref().map(LaterLoss::text))
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// Removes the folder of a session that ended with nothing to report, its
/// pass kept first.
pub(super) fn remove_session(dir: &Path) {
    keep(dir, super::unix_now());
    let _ = std::fs::remove_dir_all(dir);
}

/// Keeps the pass of the session `dir`, unless a newer one is kept already
/// (two viewers open at once).
fn keep(dir: &Path, now: u64) {
    let Some(root) = dir.parent() else { return };
    let read = |name| super::read_limited(&dir.join(name), 256).ok();
    let Some(passes) = Passes::of(read(GPU_FAULT).as_deref(), read(GPU_FAULT_LATER).as_deref()) else {
        return;
    };
    // when the file was written: at the loss. On Linux the folder can wait
    // for days for the next start.
    let written = |name| {
        let modified = std::fs::metadata(dir.join(name)).ok()?.modified().ok()?;
        Some(modified.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs())
    };
    let name = if passes.later.is_some() { GPU_FAULT_LATER } else { GPU_FAULT };
    let at = written(name).unwrap_or(now).min(now);
    if held(root).is_some_and(|(held, _)| (at..=now).contains(&held)) {
        return;
    }
    let mut text = format!("k1 {at}\n");
    text.extend(passes.first.map(|first| first.encode_public()));
    text.extend(passes.later.map(|later| later.encode_public()));
    // written in the session's folder, then renamed: whole or not at all
    let pending = dir.join("gpu-pass-kept.pending");
    if std::fs::write(&pending, text).is_ok() {
        let _ = std::fs::rename(pending, root.join(FILE));
    }
}

fn held(root: &Path) -> Option<(u64, Passes)> {
    let text = super::read_limited(&root.join(FILE), 512).ok()?;
    let mut lines = text.lines();
    let at = lines.next()?.strip_prefix("k1 ")?.parse().ok()?;
    let lines: Vec<&str> = lines.collect();
    let line = |tag: char| lines.iter().copied().find(|line| line.starts_with(tag));
    Some((at, Passes::of(line('f'), line('l'))?))
}

/// The "GPU pass in another session" row of the report of the session
/// `dir`, for as long after that loss as a loss is remembered.
pub(super) fn row(dir: &Path, now: u64) -> Option<String> {
    let (at, passes) = held(dir.parent()?)?;
    let age = now.checked_sub(at).filter(|age| *age <= super::gpu_lost_lately::KEPT_S)?;
    let hours = age / 3600;
    let age = match hours {
        0 => "less than an hour".to_owned(),
        1..48 => format!("{hours} h"),
        _ => format!("{} days", hours / 24),
    };
    Some(format!("{age} before this report, {}", passes.text()))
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
        let now = super::super::unix_now();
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
