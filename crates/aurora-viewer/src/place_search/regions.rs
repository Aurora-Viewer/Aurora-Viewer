// Copyright (C) 2026 novamcdowell (McDowells) and the Aurora Viewer
// contributors, GPL-3.0-or-later: an extension of the planet ported from
// MCD Next (MCDUnreal/Source/MCDNext/MCDPlanet.cpp), at the author's request.
// See NOTICE.md.

//! Where the regions of the Destination Guide's places are, kept on the PC.
//!
//! The guide gives a place's region by name and the position inside it, not
//! the region's square on the grid, which the planet and the world map need.
//! Each region is looked up by name once (`ui/destinations/aurora/lookup.rs`)
//! and its square kept here, one text file per grid in the cache folder
//! (`planet/<grid>-regions.txt`): the next start shows those places at once
//! and asks only for the missing ones. Only regions of the guide are kept, so
//! the file does not tell where the user has been.

use super::kept;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// A square is looked up again this many days after the map last had its
/// region (a region may move or close). It is shown until the answer comes.
const FRESH_DAYS: u64 = 30;
/// A region not seen for longer than this is dropped when the file is read:
/// the guide listed it once and does no more.
const DROP_DAYS: u64 = 90;
/// The most regions kept (the guide has about 460 places).
const MAX_KEPT: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Kept {
    square: (u32, u32),
    /// The day the map last had the region there (`today`).
    day: u64,
}

/// The regions kept of one grid, by lower-case name.
#[derive(Debug, Default)]
pub struct KeptRegions {
    /// None: held for the session only (the demo).
    grid: Option<String>,
    /// Its file being read.
    reading: Option<crossbeam_channel::Receiver<HashMap<String, Kept>>>,
    kept: HashMap<String, Kept>,
    /// Raised when a file is read or a region dropped: a square used so far
    /// may have changed.
    pub revision: u64,
    unsaved: bool,
    writes: kept::Writes,
}

/// Today, in days since 1970.
pub fn today() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400)
}

/// The file of a grid (`social_history::grid_key`), beside the planet's land.
fn file(grid: &str) -> PathBuf {
    crate::settings::cache_dir().join("planet").join(format!("{grid}-regions.txt"))
}

impl KeptRegions {
    /// The regions of this grid, read once, off the frame: whether they are
    /// there. Those of another grid are written and let go.
    pub fn open(&mut self, grid: &str, today: u64) -> bool {
        if self.grid.as_deref() != Some(grid) {
            self.save_now(Instant::now());
            let parse = move |bytes: &[u8]| read(&String::from_utf8_lossy(bytes), today);
            *self = KeptRegions {
                grid: Some(grid.to_owned()),
                reading: Some(kept::read(file(grid), parse)),
                revision: self.revision,
                ..KeptRegions::default()
            };
        }
        if let Some(kept) = self.reading.as_ref().and_then(kept::answer) {
            self.reading = None;
            self.kept = kept;
            self.revision += 1;
        }
        self.reading.is_none()
    }

    pub fn get(&self, region: &str) -> Option<(u32, u32)> {
        self.kept.get(region).map(|k| k.square)
    }

    pub fn squares(&self) -> impl Iterator<Item = (&str, (u32, u32))> {
        self.kept.iter().map(|(name, k)| (name.as_str(), k.square))
    }

    /// Whether the map had the region lately: nothing to look up.
    pub fn fresh(&self, region: &str, today: u64) -> bool {
        self.kept.get(region).is_some_and(|k| today.saturating_sub(k.day) < FRESH_DAYS)
    }

    /// A region of the guide the map has.
    pub fn learn(&mut self, region: &str, square: (u32, u32), today: u64) {
        let new = Kept { square, day: today };
        let old = self.kept.get(region);
        if old != Some(&new) && (old.is_some() || self.kept.len() < MAX_KEPT) {
            self.kept.insert(region.to_owned(), new);
            self.unsaved = true;
        }
    }

    /// A region that is not where it was kept.
    pub fn forget(&mut self, region: &str) {
        if self.kept.remove(region).is_some() {
            self.revision += 1;
            self.unsaved = true;
        }
    }

    /// Writes what is new now and then, while regions come in.
    pub fn save(&mut self, now: Instant) {
        self.unsaved |= self.writes.failed(now);
        if self.writes.due(now) {
            self.save_now(now);
        }
    }

    /// Writes what is new, off the frame. Never before the file was read: it
    /// would lose the regions it holds.
    pub fn save_now(&mut self, now: Instant) {
        if !self.unsaved || self.reading.is_some() {
            return;
        }
        let Some(file) = self.grid.as_deref().map(file) else { return };
        self.unsaved = false;
        self.writes.write(file, write(&self.kept).into_bytes(), now);
    }
}

/// One line a region: its name, its square and the day, tabs between them.
fn write(kept: &HashMap<String, Kept>) -> String {
    let line = |(name, k): (&String, &Kept)| format!("{name}\t{}\t{}\t{}\n", k.square.0, k.square.1, k.day);
    let mut lines: Vec<String> = kept.iter().map(line).collect();
    lines.sort();
    lines.concat()
}

/// The file read back, without the lines that do not read.
fn read(text: &str, today: u64) -> HashMap<String, Kept> {
    let line = |line: &str| {
        let mut cells = line.split('\t');
        let name = cells.next()?.trim().to_lowercase();
        let square = (cells.next()?.parse::<u16>().ok()?, cells.next()?.parse::<u16>().ok()?);
        // a day to come (the clock was put back) counts as today
        let day = cells.next()?.parse::<u64>().ok()?.min(today);
        let kept = Kept {
            square: (square.0.into(), square.1.into()),
            day,
        };
        (crate::place_search::could_be_region(&name) && today - day < DROP_DAYS).then_some((name, kept))
    };
    text.lines().take(MAX_KEPT).filter_map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const DAY: u64 = 20_000;

    /// `KeptRegions::open`, frame after frame until the file is read.
    fn open(kept: &mut KeptRegions, grid: &str, today: u64) {
        crate::place_search::until(|| kept.open(grid, today));
    }

    #[test]
    fn the_regions_found_are_there_at_the_next_start() {
        const GRID: &str = "kept-regions-test";
        let _ = std::fs::remove_file(file(GRID));
        let mut first = KeptRegions::default();
        open(&mut first, GRID, DAY);
        assert_eq!(first.squares().count(), 0);
        first.learn("lantern isle", (1240, 1150), DAY);
        first.learn("neonvale", (1006, 998), DAY);
        let t0 = Instant::now();
        first.save(t0);
        assert!(!first.unsaved);
        // a region that comes in moments later waits, or is written at the
        // end of the lookups
        first.learn("saikomori", (1560, 1180), DAY);
        let t1 = t0 + Duration::from_secs(2);
        first.save(t1);
        assert!(first.unsaved);
        first.save_now(t1);
        assert!(!first.unsaved);
        let mut next = KeptRegions::default();
        open(&mut next, GRID, DAY + 1);
        assert_eq!(next.kept, first.kept);
        assert!(!next.unsaved && next.fresh("saikomori", DAY + 1));
        // the same file again reads nothing; another grid's lets these go
        next.learn("pixelreach", (1010, 1012), DAY + 1);
        assert!(next.open(GRID, DAY + 1));
        assert_eq!(next.get("pixelreach"), Some((1010, 1012)));
        let revision = next.revision;
        open(&mut next, "kept-regions-other-grid", DAY + 1);
        assert!(next.squares().count() == 0 && next.revision > revision);
        // which were written first
        open(&mut next, GRID, DAY + 1);
        assert_eq!(next.squares().count(), 4);
        let _ = std::fs::remove_file(file(GRID));
    }

    /// Nothing is written over a file still being read, and what a write
    /// could not keep is written again later.
    #[test]
    fn no_region_is_lost_to_a_slow_or_a_failed_file() {
        const GRID: &str = "kept-regions-slow-test/grid";
        let path = file(GRID);
        let folder = path.parent().expect("a folder");
        let settled = || assert!(crate::saves::wait_for(&path, crate::saves::BEFORE_READ));
        let _ = std::fs::remove_dir_all(folder);
        let _ = std::fs::remove_file(folder);
        // the file is held: its read waits
        let (release, held) = crossbeam_channel::bounded::<()>(0);
        crate::saves::in_turn(path.clone(), move || {
            let _ = held.recv();
        });
        let mut kept = KeptRegions::default();
        assert!(!kept.open(GRID, DAY));
        kept.unsaved = true;
        kept.save_now(Instant::now());
        assert!(kept.unsaved);
        kept.unsaved = false;
        drop(release);
        settled();
        assert!(kept.open(GRID, DAY));
        assert!(!path.exists());
        // a file in its folder's place: the write fails
        std::fs::create_dir_all(folder.parent().expect("a folder")).expect("the tests' folder");
        std::fs::write(folder, b"").expect("written");
        let t0 = Instant::now();
        kept.learn("neonvale", (1006, 998), DAY);
        kept.save(t0);
        settled();
        std::fs::remove_file(folder).expect("removed");
        kept.save(t0 + Duration::from_secs(10));
        settled();
        assert!(kept.unsaved && !path.exists());
        kept.save(t0 + Duration::from_secs(80));
        settled();
        assert!(!kept.unsaved && path.exists());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn an_old_square_is_shown_but_looked_up_again() {
        let mut kept = KeptRegions::default();
        kept.learn("neonvale", (1006, 998), DAY);
        assert!(kept.fresh("neonvale", DAY + FRESH_DAYS - 1));
        assert!(!kept.fresh("neonvale", DAY + FRESH_DAYS));
        assert_eq!(kept.get("neonvale"), Some((1006, 998)));
        // seen again, or moved: fresh from that day
        kept.unsaved = false;
        kept.learn("neonvale", (1007, 998), DAY + FRESH_DAYS);
        assert!(kept.unsaved && kept.fresh("neonvale", DAY + FRESH_DAYS));
        assert_eq!(kept.get("neonvale"), Some((1007, 998)));
        // the same square on the same day is nothing new
        kept.unsaved = false;
        kept.learn("neonvale", (1007, 998), DAY + FRESH_DAYS);
        assert!(!kept.unsaved);
        let revision = kept.revision;
        kept.forget("neonvale");
        kept.forget("neonvale");
        assert_eq!((kept.get("neonvale"), kept.revision), (None, revision + 1));
    }

    #[test]
    fn a_damaged_file_gives_the_lines_that_read() {
        let old = DAY - DROP_DAYS;
        let text = format!(
            "Lantern Isle\t1240\t1150\t{DAY}\nbroken line\nx\t1\n\t2\t3\t{DAY}\nname\tnot\t4\t{DAY}\nfar\t70000\t1\t{DAY}\n\
             {long}\t1\t1\t{DAY}\ngone\t9\t9\t{old}\nahead\t5\t6\t{}\n",
            DAY + 400,
            long = "x".repeat(40)
        );
        let kept = read(&text, DAY);
        let mut names: Vec<&str> = kept.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, ["ahead", "lantern isle"]);
        assert_eq!(kept["ahead"].day, DAY, "a day to come counts as today");
        assert_eq!(read(&write(&kept), DAY), kept);
    }

    #[test]
    fn the_demo_keeps_nothing_on_the_disk() {
        let mut kept = KeptRegions::default();
        kept.learn("neonvale", (1006, 998), DAY);
        kept.save_now(Instant::now());
        assert!(kept.unsaved && kept.writes.due(Instant::now()));
        assert_ne!(file("agni"), file("aditi"));
    }
}
