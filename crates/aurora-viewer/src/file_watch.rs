//! Files looked at on a thread of their own, for the frame to notice a change
//! without waiting for the disk.
//!
//! Reading the date of a few files takes milliseconds, tens of them when the
//! PC is busy, and seconds when its file accesses stall. The frame asks for a
//! look from time to time and picks the answer up on a later frame
//! ([`FileWatch::poll`]). One look at a time, however long it takes.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

/// Looks at a file, or at a folder, on a thread that ends with it. `S` is
/// what a change of the files changes: their dates, their sizes.
pub struct FileWatch<S> {
    /// The time between two looks.
    every: Duration,
    ask: Sender<PathBuf>,
    /// The path a look was at, with what it saw.
    answers: Receiver<(PathBuf, S)>,
    /// When the last look was asked for.
    asked: Instant,
    under_way: bool,
}

impl<S: Send + 'static> FileWatch<S> {
    /// `look` reads the files of a path on the thread named `thread` (15
    /// characters at most: Linux cuts a longer name). None when the system
    /// refuses that thread: the files are then not watched.
    pub fn start(thread: &str, every: Duration, look: impl Fn(&Path) -> S + Send + 'static) -> Option<Self> {
        let (ask, paths) = mpsc::channel::<PathBuf>();
        let (answer, answers) = mpsc::channel();
        std::thread::Builder::new()
            .name(thread.into())
            .spawn(move || {
                for path in paths {
                    let seen = look(&path);
                    if answer.send((path, seen)).is_err() {
                        break;
                    }
                }
            })
            .inspect_err(|e| log::warn!("{thread}: files not watched, a change waits for the next start: {e}"))
            .ok()?;
        Some(Self {
            every,
            ask,
            answers,
            asked: Instant::now(),
            under_way: false,
        })
    }

    /// What a look at `path` that has just ended saw; asks for the next look
    /// when it is due. Called every frame, it never waits: what it gives may
    /// be older than a change this viewer made meanwhile.
    pub fn poll(&mut self, path: &Path, now: Instant) -> Option<S> {
        if self.under_way {
            let (looked_at, seen) = self.answers.try_recv().ok()?;
            self.under_way = false;
            // (the answer about another path, watched until then, is dropped)
            if looked_at == path {
                return Some(seen);
            }
        }
        if now.duration_since(self.asked) >= self.every {
            self.asked = now;
            self.under_way = self.ask.send(path.to_path_buf()).is_ok();
        }
        None
    }
}

/// What the tests of the watched files need.
#[cfg(test)]
pub mod testing {
    use super::*;

    /// How long a test waits for a look before it fails.
    pub const PATIENCE: Duration = Duration::from_secs(30);

    impl<S: Send + 'static> FileWatch<S> {
        /// The next frame asks for a look.
        pub fn due_now(&mut self) {
            self.asked -= self.every;
        }

        pub fn under_way(&self) -> bool {
            self.under_way
        }
    }

    /// Frames, until one gives something.
    pub fn frames<T>(mut frame: impl FnMut() -> Option<T>) -> T {
        let give_up = Instant::now() + PATIENCE;
        loop {
            if let Some(given) = frame() {
                return given;
            }
            assert!(Instant::now() < give_up, "no look ended");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// A watch whose looks the test holds: the paths as its thread takes
    /// them, and where to send what each look saw, which ends it.
    pub fn held<S: Default + Send + 'static>(every: Duration) -> (FileWatch<S>, Receiver<PathBuf>, Sender<S>) {
        let (start, started) = mpsc::channel();
        let (end, ends) = mpsc::channel();
        let watch = FileWatch::start("test-watch", every, move |path: &Path| {
            let _ = start.send(path.to_path_buf());
            ends.recv().unwrap_or_default()
        });
        (watch.expect("a thread"), started, end)
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{PATIENCE, frames, held};
    use super::*;

    const EVERY: Duration = Duration::from_secs(1);

    #[test]
    fn a_slow_look_neither_holds_the_frame_nor_gets_a_second_one() {
        let (mut watch, started, end) = held::<u32>(EVERY);
        let (file, next) = (Path::new("file"), Path::new("next"));
        let start = watch.asked;
        assert_eq!(watch.poll(file, start + EVERY / 2), None);
        assert!(!watch.under_way, "asked for before its time");
        assert_eq!(watch.poll(file, start + EVERY), None);
        assert_eq!(started.recv_timeout(PATIENCE).unwrap(), file);
        // the disk takes a minute to answer: the frames go on without it
        for second in 2..=60 {
            assert_eq!(watch.poll(file, start + EVERY * second), None);
        }
        end.send(1).unwrap();
        let now = start + EVERY * 60;
        assert_eq!(frames(|| watch.poll(file, now)), 1);
        // no other look was queued behind it: the next one is this one
        assert_eq!(watch.poll(next, now), None);
        assert_eq!(started.recv_timeout(PATIENCE).unwrap(), next);
    }

    #[test]
    fn a_path_changed_during_a_look_does_not_get_what_was_seen_of_the_one_before() {
        let (mut watch, started, end) = held::<u32>(EVERY);
        let (before, chosen) = (Path::new("before"), Path::new("chosen"));
        let now = watch.asked + EVERY;
        assert_eq!(watch.poll(before, now), None);
        assert_eq!(started.recv_timeout(PATIENCE).unwrap(), before);
        end.send(1).unwrap();
        end.send(2).unwrap();
        // the first answer to come out is that of a look at the chosen path
        assert_eq!(frames(|| watch.poll(chosen, now + EVERY)), 2);
        assert_eq!(started.recv_timeout(PATIENCE).unwrap(), chosen);
    }
}
