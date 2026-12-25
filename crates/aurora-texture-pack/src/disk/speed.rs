//! Whether the drive of a folder is worth reading past the system's cache:
//! 8 MB at 1.5 GB/s or more, which an NVMe drive gives and a SATA one cannot.
//! On a slower one the system's cache is what makes a second return fast.
//!
//! The answer is kept in the folder, in the file `disk`, since every viewer has
//! to read a folder the same way (see [`super`]).

use super::{Disk, Way};
use crate::pages::Pages;
use crate::segment;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const FAST: &str = "direct";
/// A busy PC makes any drive look slow: found so, it is measured again at the
/// next starts, and the third time stands.
const SLOW: [&str; 3] = ["slow", "slow slow", "slow slow slow"];
const PROBE: usize = 8 << 20;
const LIMIT: Duration = Duration::from_micros(5300);

/// The answer, measured if the folder does not have it yet.
pub fn fast(folder: &Path) -> bool {
    match said(folder).as_str() {
        FAST => true,
        said if SLOW.contains(&said) => false,
        _ => measure(folder, 0),
    }
}

/// Measures again a drive found slow. This comes once the index is read, which
/// must not wait for it: 50 ms, but 2.5 s with every processor taken.
///
/// What it finds is for those who open the folder from then on: this viewer goes on
/// as it began. So if the drive turns out fast, a second viewer started before this
/// one is closed reads more slowly than it could ([`super`] says how much), that
/// once.
pub fn again(folder: &Path) {
    let said = said(folder);
    if let Some(times) = SLOW.iter().position(|s| *s == said)
        && times + 1 < SLOW.len()
    {
        measure(folder, times + 1);
    }
}

/// The file written and read to measure: the index of a segment that has no
/// data. Whoever looks at the folder removes such a file, so a viewer killed
/// meanwhile leaves nothing for good.
fn probe(folder: &Path) -> PathBuf {
    segment::file(folder, 0, "index")
}

fn said(folder: &Path) -> String {
    let mut said = String::new();
    // (three words at most: a longer file is not ours)
    let read = |file: File| file.take(32).read_to_string(&mut said);
    let _ = File::open(folder.join("disk")).and_then(read);
    said
}

fn measure(folder: &Path, slow_before: usize) -> bool {
    let probe = probe(folder);
    let took = time(&probe);
    let _ = std::fs::remove_file(&probe);
    // (another viewer may have measured at the same time)
    let fast = took.is_ok_and(|t| t < LIMIT) || said(folder) == FAST;
    let _ = std::fs::write(folder.join("disk"), if fast { FAST } else { SLOW[slow_before] });
    fast
}

/// The best of three reads of the probe.
fn time(probe: &Path) -> io::Result<Duration> {
    let disk = Disk::open(probe, Way::Write, true)?;
    let mut pages = Pages::new(PROBE);
    disk.write(0, &pages)?;
    let mut best = Duration::MAX;
    for _ in 0..3 {
        let start = Instant::now();
        disk.read(0, &mut pages, 4)?;
        best = best.min(start.elapsed());
    }
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Folder;

    #[test]
    fn a_fast_drive_is_measured_once_and_a_slow_one_three_times() {
        let folder = Folder::new("speed");
        let note = folder.path().join("disk");
        let after = |said: &str, act: &dyn Fn()| {
            std::fs::write(&note, said).expect("written");
            act();
            std::fs::read_to_string(&note).expect("read")
        };
        // what is said is taken as it is...
        for (said, expected) in [(FAST, true), (SLOW[0], false), (SLOW[1], false), (SLOW[2], false)] {
            assert_eq!(after(said, &|| assert_eq!(fast(folder.path()), expected)), said);
        }
        for said in [FAST, SLOW[2]] {
            assert_eq!(after(said, &|| again(folder.path())), said);
        }
        // ... and the rest is measured: the drive is today what it is
        for said in ["", "anything else"] {
            let now = after(said, &|| {
                fast(folder.path());
            });
            assert!([FAST, SLOW[0]].contains(&now.as_str()), "{now}");
        }
        for times in 0..2 {
            let now = after(SLOW[times], &|| again(folder.path()));
            assert!([FAST, SLOW[times + 1]].contains(&now.as_str()), "{now}");
        }
        assert_eq!(std::fs::read_dir(folder.path()).expect("there").count(), 1, "the probe is gone");
    }

    #[test]
    fn what_a_viewer_killed_while_it_measures_leaves_is_removed() {
        let folder = Folder::new("probe");
        std::fs::write(probe(folder.path()), [0; 100]).expect("written");
        drop(crate::tests::Bench::open(folder.path(), &crate::tests::options()));
        assert_eq!(std::fs::read_dir(folder.path()).expect("there").count(), 0);
    }
}
