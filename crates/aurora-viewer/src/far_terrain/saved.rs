//! The regions this PC keeps for the far terrain, on one grid, for the
//! Saved regions window (`ui/far_regions.rs`): when each was seen, what is
//! kept of it and how much room it takes, and Forget, which deletes it.
//!
//! The files are named by a hash of grid and region (heights.rs `path`), so
//! the list is made by reading each heights file's header (a survey file's
//! for the maps' pictures kept without far land, a sky file's for a region
//! kept by its sky's pictures alone, `sky.rs`), in the background.
//! Everything goes through `crate::cache`.

use super::heights::{self, Cell};
use std::path::{Path, PathBuf};

/// The files of a region, heights first.
const EXTENSIONS: [&str; 4] = ["far", "obj", "survey", "sky"];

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
    // (not a file forgotten whose deletion has not run yet: the window
    // opened again at once would list it, and keep the row)
    let size = |file: PathBuf| crate::cache::size(&file).filter(|_| !heights::deleting(&file));
    let mut out: Vec<Saved> = crate::cache::files(dir, "terrain", EXTENSIONS[0])
        .into_iter()
        .filter(|(file, _)| !heights::deleting(file))
        .filter_map(|(file, len)| {
            let data = crate::cache::read(&file).ok()?;
            let (mark, cell, seen) = heights::heights_header(&data)?;
            // (another grid's, or a name that is not this region's)
            if mark != key || heights::path(dir, grid, cell, EXTENSIONS[0]) != file {
                return None;
            }
            let others: Vec<Option<u64>> = EXTENSIONS[1..]
                .iter()
                .map(|ext| size(heights::path(dir, grid, cell, ext)))
                .collect();
            Some(Saved {
                cell,
                seen,
                bytes: len + others.iter().flatten().sum::<u64>(),
                objects: others[0].is_some(),
            })
        })
        .collect();
    // the maps' own pictures, kept without far land: a survey file alone
    // (those of the regions listed above skipped before they are read)
    let listed: std::collections::HashSet<PathBuf> = out.iter().map(|r| heights::path(dir, grid, r.cell, EXTENSIONS[2])).collect();
    out.extend(
        crate::cache::files(dir, "terrain", EXTENSIONS[2])
            .into_iter()
            .filter(|(file, _)| !listed.contains(file) && !heights::deleting(file))
            .filter_map(|(file, len)| {
                let data = crate::cache::read(&file).ok()?;
                let (mark, cell, seen) = super::survey::survey_header(&data)?;
                if mark != key || heights::path(dir, grid, cell, EXTENSIONS[2]) != file {
                    return None;
                }
                let objects = size(heights::path(dir, grid, cell, EXTENSIONS[1]));
                let sky = size(heights::path(dir, grid, cell, EXTENSIONS[3]));
                Some(Saved {
                    cell,
                    seen,
                    bytes: len + objects.unwrap_or(0) + sky.unwrap_or(0),
                    objects: objects.is_some(),
                })
            }),
    );
    // the pictures of a region's sky alone: one seen from a skybox whose
    // ground was never in range
    let listed: std::collections::HashSet<PathBuf> = out.iter().map(|r| heights::path(dir, grid, r.cell, EXTENSIONS[3])).collect();
    out.extend(
        crate::cache::files(dir, "terrain", EXTENSIONS[3])
            .into_iter()
            .filter(|(file, _)| !listed.contains(file) && !heights::deleting(file))
            .filter_map(|(file, len)| {
                let data = crate::cache::read(&file).ok()?;
                let (mark, cell, seen) = super::sky::sky_header(&data)?;
                if mark != key || heights::path(dir, grid, cell, EXTENSIONS[3]) != file {
                    return None;
                }
                let objects = size(heights::path(dir, grid, cell, EXTENSIONS[1]));
                Some(Saved {
                    cell,
                    seen,
                    bytes: len + objects.unwrap_or(0),
                    objects: objects.is_some(),
                })
            }),
    );
    out.sort_by(|a, b| b.seen.cmp(&a.seen).then(a.cell.cmp(&b.cell)));
    out
}

/// What is kept of a region is forgotten from now on: the numbers of this
/// Forget for its files, to delete them with (`delete`).
fn forgotten(dir: &Path, grid: &str, cell: Cell) -> [u64; EXTENSIONS.len()] {
    EXTENSIONS.map(|ext| heights::forget_file(&heights::path(dir, grid, cell, ext)))
}

/// Deletes what is kept of a region. Whether all of it went.
#[cfg(test)]
fn forget(dir: &Path, grid: &str, cell: Cell) -> bool {
    delete(dir, grid, cell, forgotten(dir, grid, cell))
}

/// Deletes the files of a region for the Forget numbered `at`
/// (`forgotten`): not one written again since. Whether nothing failed.
fn delete(dir: &Path, grid: &str, cell: Cell, at: [u64; EXTENSIONS.len()]) -> bool {
    EXTENSIONS.iter().zip(at).fold(true, |all, (ext, at)| {
        let file = heights::path(dir, grid, cell, ext);
        match heights::remove_kept(&file, at) {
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

    /// Nothing listed, and read anew at the next update: the cache is being
    /// cleared (called until it is).
    pub fn cleared(&mut self) {
        *self = Listing {
            reading: true,
            ..Listing::default()
        };
    }

    /// Takes a region off the list and deletes its files in the background.
    pub fn forget(&mut self, cell: Cell) {
        self.regions.retain(|r| r.cell != cell);
        if let Some((grid, dir)) = self.place.clone() {
            // (now, not in the background: a picture queued for writing
            // before this is not written after the deletion; one queued
            // after it is left by the deletion, if it comes first)
            let at = forgotten(&dir, &grid, cell);
            rayon::spawn(move || {
                delete(&dir, &grid, cell, at);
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
    fn a_cleared_cache_leaves_nothing_listed_and_is_read_again() {
        let dir = std::env::temp_dir().join(format!("aurora-saved-cleared-{}", uuid::Uuid::new_v4()));
        let region = Saved {
            cell: (1000, 1001),
            seen: 10,
            bytes: 100,
            objects: false,
        };
        let mut listing = Listing {
            place: Some(("agni".into(), dir.clone())),
            regions: vec![region],
            ..Listing::default()
        };
        listing.cleared();
        assert!(listing.regions.is_empty() && listing.reading);
        listing.update("agni", &dir);
        assert!(listing.rx.is_some(), "the same grid is read again");
    }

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
        // the maps' pictures alone, kept without far land
        let mut survey = b"AFSV".to_vec();
        survey.extend_from_slice(&2u16.to_le_bytes());
        survey.extend_from_slice(&0u16.to_le_bytes());
        survey.extend_from_slice(&heights::grid_key("agni").to_le_bytes());
        survey.extend_from_slice(&heights::handle((1004, 1001)).to_le_bytes());
        survey.extend_from_slice(&40u64.to_le_bytes());
        crate::cache::write(heights::path(&dir, "agni", (1004, 1001), "survey"), &survey).expect("written");
        let listed = read(&dir, "agni");
        assert_eq!(
            listed.iter().map(|r| (r.cell, r.seen)).collect::<Vec<_>>()[0],
            ((1004, 1001), 40),
            "{listed:?}"
        );
        assert!(forget(&dir, "agni", (1004, 1001)));
        assert_eq!(read(&dir, "agni").len(), 1);
        assert_eq!(read(&dir, "aditi").len(), 1, "another grid's stays");
        assert!(forget(&dir, "agni", (5, 5)), "nothing there is no error");
        // a region forgotten whose deletion has not run yet is not listed
        let listed = |cell| read(&dir, "agni").iter().any(|r| r.cell == cell);
        put("agni", (1008, 1001), 50);
        assert!(listed((1008, 1001)));
        let at = forgotten(&dir, "agni", (1008, 1001));
        assert!(!listed((1008, 1001)), "its files still there");
        assert!(delete(&dir, "agni", (1008, 1001), at));
        // a deletion that fails (a folder in the file's place) leaves it
        // listed, to be forgotten again; nothing is read of it meanwhile
        let stuck = heights::path(&dir, "agni", (1010, 1001), "obj");
        std::fs::create_dir_all(&stuck).expect("folder");
        let at = heights::forget_file(&stuck);
        assert!(heights::deleting(&stuck));
        assert!(heights::remove_kept(&stuck, at).is_err());
        assert!(heights::gone(&stuck) && !heights::deleting(&stuck));
        heights::forget_file(&stuck);
        assert!(heights::deleting(&stuck), "forgotten again: its deletion to run again");
        // the pictures of a region's sky alone (seen from a skybox, its
        // ground never in range): listed, and forgotten with the rest
        let square = crate::far_terrain::sky::SkySquare::empty(1, 1);
        let sky = crate::far_terrain::sky::RegionSky::with(None, 5, (0, 0), 50, &square, true, 0).expect("sky");
        let file = heights::path(&dir, "agni", (1012, 1001), "sky");
        crate::cache::write(&file, &sky.encode(heights::grid_key("agni"), heights::handle((1012, 1001)))).expect("written");
        let listed = read(&dir, "agni");
        assert_eq!(
            (listed[0].cell, listed[0].seen, listed[0].objects),
            ((1012, 1001), 50, false),
            "{listed:?}"
        );
        assert_eq!(listed.len(), 2);
        assert!(read(&dir, "aditi").iter().all(|r| r.cell != (1012, 1001)), "not another grid's");
        // (beside a region's far land, it counts in its size and is listed once)
        put("agni", (1012, 1001), 60);
        let listed = read(&dir, "agni");
        assert_eq!(listed.iter().filter(|r| r.cell == (1012, 1001)).count(), 1);
        assert!(listed[0].bytes > crate::cache::size(&file).expect("size"));
        assert!(forget(&dir, "agni", (1012, 1001)));
        assert!(crate::cache::size(&file).is_none(), "the sky's file went with it");
        assert_eq!(read(&dir, "agni").len(), 1);
        // a picture queued before a Forget is not written after it, one
        // queued after it is
        let file = heights::path(&dir, "agni", (1006, 1001), "survey");
        let queued = heights::queue(&file);
        heights::forget_file(&file);
        assert!(heights::gone(&file), "nothing is read of it from the Forget on");
        assert!(forget(&dir, "agni", (1006, 1001)));
        assert!(!heights::write_kept(&file, queued, &survey).expect("no error"));
        assert!(crate::cache::size(&file).is_none(), "not brought back");
        assert!(heights::write_kept(&file, heights::queue(&file), &survey).expect("written"));
        assert!(crate::cache::size(&file).is_some());
        assert!(!heights::gone(&file), "written again, it is read again");
        // of two pictures queued, the older one run last is left
        let (older, newer) = (heights::queue(&file), heights::queue(&file));
        assert!(heights::write_kept(&file, newer, &survey).expect("written"));
        assert!(!heights::write_kept(&file, older, &survey).expect("no error"));
        // a Forget whose deletion runs late leaves the picture taken since
        let at = forgotten(&dir, "agni", (1006, 1001));
        assert!(heights::write_kept(&file, heights::queue(&file), &survey).expect("written"));
        assert!(delete(&dir, "agni", (1006, 1001), at));
        assert!(crate::cache::size(&file).is_some(), "the new picture stays");
        // (and the next Forget takes it)
        assert!(forget(&dir, "agni", (1006, 1001)));
        assert!(crate::cache::size(&file).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
