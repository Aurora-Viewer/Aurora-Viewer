//! What this PC keeps of each region, for the world map's test view
//! (`AURORA_MAP_COVERAGE=1`): its land's heights, its light objects. The
//! files are named by a hash of grid and region (heights.rs `path`), so each
//! region the map shows is looked for on its own, in the background, and
//! again after a while (a visit adds some).

use super::heights::Cell;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The land's heights are kept.
pub const HEIGHTS: u8 = 1;
/// Its light objects are kept too.
pub const OBJECTS: u8 = 2;

/// A region looked for that long ago is looked for again.
const STALE: Duration = Duration::from_secs(15);
/// Regions looked for at once at most.
const BATCH: usize = 512;

/// Whether the map shows it, for this launch.
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_MAP_COVERAGE").is_ok_and(|v| v.trim() == "1"))
}

#[derive(Default)]
struct State {
    /// The grid's name and the cache store; None: nothing to look in.
    place: Option<(String, PathBuf)>,
    known: HashMap<Cell, (u8, Instant)>,
    asked: HashSet<Cell>,
    looking: bool,
}

fn state() -> &'static Arc<Mutex<State>> {
    static STATE: std::sync::OnceLock<Arc<Mutex<State>>> = std::sync::OnceLock::new();
    STATE.get_or_init(Arc::default)
}

/// The grid we are on and the store; another forgets what was found.
pub fn set_place(grid: &str, dir: PathBuf) {
    let mut s = state().lock();
    if s.place.as_ref().is_some_and(|(g, d)| g == grid && *d == dir) {
        return;
    }
    s.place = Some((grid.to_owned(), dir));
    s.known.clear();
    s.asked.clear();
}

/// What is kept of a region (`HEIGHTS | OBJECTS`), None while it is looked
/// for; asked of the background when it is not known or old.
pub fn of(cell: Cell, now: Instant) -> Option<u8> {
    let mut s = state().lock();
    let known = s.known.get(&cell).copied();
    if known.is_none_or(|(_, at)| now.duration_since(at) >= STALE) {
        s.asked.insert(cell);
    }
    known.map(|(bits, _)| bits)
}

/// A region's file was just written (heights.rs `Store::put`): the map
/// shows it at once rather than at the next look.
pub fn wrote(grid: &str, dir: &std::path::Path, cell: Cell, extension: &str) {
    if on() {
        note(grid, dir, cell, extension);
    }
}

/// A region forgotten (Saved regions › Forget): the map shows it as not
/// kept at once.
pub fn forget(cell: Cell) {
    let mut s = state().lock();
    s.known.insert(cell, (0, Instant::now()));
}

fn note(grid: &str, dir: &std::path::Path, cell: Cell, extension: &str) {
    let bit = match extension {
        "far" => HEIGHTS,
        "obj" => OBJECTS,
        _ => return,
    };
    let mut s = state().lock();
    if !s.place.as_ref().is_some_and(|(g, d)| g == grid && d == dir) {
        return;
    }
    let now = Instant::now();
    let known = s.known.entry(cell).or_insert((0, now));
    *known = (known.0 | bit, now);
}

/// Looks for the regions asked, a batch at a time. Once a frame.
pub fn update() {
    let mut s = state().lock();
    if s.looking || s.asked.is_empty() {
        return;
    }
    let Some((grid, dir)) = s.place.clone() else { return };
    let batch: Vec<Cell> = s.asked.iter().copied().take(BATCH).collect();
    for cell in &batch {
        s.asked.remove(cell);
    }
    s.looking = true;
    drop(s);
    rayon::spawn(move || {
        let found: Vec<(Cell, u8)> = batch.into_iter().map(|cell| (cell, kept(&dir, &grid, cell))).collect();
        let mut s = state().lock();
        s.looking = false;
        if s.place.as_ref().is_some_and(|(g, d)| *g == grid && *d == dir) {
            let now = Instant::now();
            s.known.extend(found.into_iter().map(|(cell, bits)| (cell, (bits, now))));
        }
    });
}

fn kept(dir: &std::path::Path, grid: &str, cell: Cell) -> u8 {
    let has = |ext| crate::cache::exists(super::heights::path(dir, grid, cell, ext));
    if !has("far") {
        return 0;
    }
    HEIGHTS | if has("obj") { OBJECTS } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_is_looked_for_once_then_again_when_old() {
        let dir = std::env::temp_dir().join(format!("aurora-coverage-{}", std::process::id()));
        set_place("test-grid", dir.clone());
        let now = Instant::now();
        assert_eq!(of((7, 9), now), None, "not looked for yet");
        update();
        let start = Instant::now();
        while of((7, 9), Instant::now()).is_none() && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
            update();
        }
        assert_eq!(of((7, 9), Instant::now()), Some(0), "nothing kept");
        assert!(state().lock().asked.is_empty() || state().lock().looking);
        // (a region written shows at once)
        set_place("test-grid", dir.clone());
        note("test-grid", &dir, (7, 10), "far");
        assert_eq!(of((7, 10), Instant::now()), Some(HEIGHTS));
        note("test-grid", &dir, (7, 10), "obj");
        assert_eq!(of((7, 10), Instant::now()), Some(HEIGHTS | OBJECTS));
        note("other-grid", &dir, (7, 11), "far");
        assert_eq!(of((7, 11), Instant::now()), None, "another grid's");
        // (another grid starts over)
        set_place("other-grid", dir);
        assert_eq!(of((7, 9), Instant::now()), None);
    }
}
