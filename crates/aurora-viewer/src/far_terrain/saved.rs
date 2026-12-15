//! The regions this PC keeps for the far terrain, on one grid, for the
//! Saved regions window (`ui/far_regions.rs`): when each was seen, what is
//! kept of it and how much room it takes, and Forget, which deletes it.
//!
//! The files are named by a hash of grid and region (heights.rs `path`), so
//! the list is made by reading each heights file's header, in the
//! background. Everything goes through `crate::cache`.

use super::heights::{self, Cell};
use std::path::{Path, PathBuf};

/// The files of a region, heights first.
const EXTENSIONS: [&str; 3] = ["far", "obj", "survey"];

/// One region kept.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub cell: Cell,
    /// When its land was last seen (seconds since 1970).
    pub seen: u64,
    /// Its files on disk.
    pub bytes: u64,
    /// Its light objects are kept too.
    pub objects: bool,
}

/// What is kept for `grid` in the store `dir`, the latest seen first.
pub fn read(dir: &Path, grid: &str) -> Vec<Saved> {
    let key = heights::grid_key(grid);
    let mut out: Vec<Saved> = crate::cache::files(dir, "terrain", EXTENSIONS[0])
        .into_iter()
        .filter_map(|(file, len)| {
            let data = crate::cache::read(&file).ok()?;
            let (mark, cell, seen) = heights::heights_header(&data)?;
            // (another grid's, or a name that is not this region's)
            if mark != key || heights::path(dir, grid, cell, EXTENSIONS[0]) != file {
                return None;
            }
            let others: Vec<Option<u64>> = EXTENSIONS[1..]
                .iter()
                .map(|ext| crate::cache::size(heights::path(dir, grid, cell, ext)))
                .collect();
            Some(Saved {
                cell,
                seen,
                bytes: len + others.iter().flatten().sum::<u64>(),
                objects: others[0].is_some(),
            })
        })
        .collect();
    out.sort_by(|a, b| b.seen.cmp(&a.seen).then(a.cell.cmp(&b.cell)));
    out
}

/// Deletes what is kept of a region. Whether all of it went.
pub fn forget(dir: &Path, grid: &str, cell: Cell) -> bool {
    EXTENSIONS.iter().fold(true, |all, ext| {
        let file = heights::path(dir, grid, cell, ext);
        match crate::cache::remove(&file) {
            Ok(()) => all,
            Err(e) => {
                log::warn!("far terrain: a saved region's {ext} file not deleted: {e}");
                false
            }
        }
    })
}

/// The window's list: read in the background when it opens, and again on
/// another grid.
#[derive(Default)]
pub struct Listing {
    /// The grid and the store it was read for.
    place: Option<(String, PathBuf)>,
    pub regions: Vec<Saved>,
    pub reading: bool,
    rx: Option<crossbeam_channel::Receiver<Vec<Saved>>>,
}

impl Listing {
    /// For `grid` in `dir`: read if not yet, or if another. Once a frame
    /// while the window is open.
    pub fn update(&mut self, grid: &str, dir: &Path) {
        if let Some(rx) = &self.rx
            && let Ok(regions) = rx.try_recv()
        {
            self.regions = regions;
            self.reading = false;
            self.rx = None;
        }
        if self.place.as_ref().is_some_and(|(g, d)| g == grid && d == dir) {
            return;
        }
        self.place = Some((grid.to_owned(), dir.to_owned()));
        self.regions.clear();
        self.reading = true;
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.rx = Some(rx);
        let (grid, dir) = (grid.to_owned(), dir.to_owned());
        rayon::spawn(move || {
            let _ = tx.send(read(&dir, &grid));
        });
    }

    /// Read again at the next update (the window opened anew).
    pub fn refresh(&mut self) {
        self.place = None;
    }

    /// Takes a region off the list and deletes its files in the background.
    pub fn forget(&mut self, cell: Cell) {
        self.regions.retain(|r| r.cell != cell);
        if let Some((grid, dir)) = self.place.clone() {
            rayon::spawn(move || {
                forget(&dir, &grid, cell);
            });
        }
    }

    /// The room all of them take.
    pub fn bytes(&self) -> u64 {
        self.regions.iter().map(|r| r.bytes).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::far_terrain::heights::{Kept, RegionHeights};

    #[test]
    fn the_saved_regions_of_a_grid_are_listed_and_forgotten() {
        let dir = std::env::temp_dir().join(format!("aurora-saved-regions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let flat = |seen| RegionHeights::new(&vec![21.0; heights::SAMPLES * heights::SAMPLES], 20.0, seen).expect("heights");
        let put = |grid: &str, cell: Cell, seen: u64| {
            let file = heights::path(&dir, grid, cell, "far");
            std::fs::create_dir_all(file.parent().expect("folder")).expect("folder");
            crate::cache::write(&file, &flat(seen).encode(heights::grid_key(grid), heights::handle(cell))).expect("written");
        };
        put("agni", (1000, 1001), 10);
        put("agni", (1002, 1001), 20);
        put("aditi", (1000, 1001), 30);
        crate::cache::write(heights::path(&dir, "agni", (1000, 1001), "obj"), &[1; 100]).expect("written");
        let listed = read(&dir, "agni");
        assert_eq!(
            listed.iter().map(|r| r.cell).collect::<Vec<_>>(),
            vec![(1002, 1001), (1000, 1001)],
            "the latest first, only this grid's"
        );
        assert!(listed[1].objects && !listed[0].objects);
        assert!(listed[1].bytes > listed[0].bytes);
        assert!(forget(&dir, "agni", (1000, 1001)));
        assert!(crate::cache::size(heights::path(&dir, "agni", (1000, 1001), "obj")).is_none());
        assert_eq!(read(&dir, "agni").len(), 1);
        assert_eq!(read(&dir, "aditi").len(), 1, "another grid's stays");
        assert!(forget(&dir, "agni", (5, 5)), "nothing there is no error");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
