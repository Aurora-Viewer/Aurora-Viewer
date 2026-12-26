//! What every block machine is asked to do: decode the same blocks as the standard does, however they are given to it, and touch nothing
//! else.

use super::blocks::{Block, Dice, Kind, block};
use super::decode;
use crate::block::{Blocks, Cell, Feed, Job, PLANES, SIDE};
use std::sync::OnceLock;

/// A block, and what a decoder must make of it.
pub struct Trial {
    pub kind: Kind,
    pub block: Block,
    pub cell: Box<Cell>,
    pub map: u64,
}

/// Blocks of every kind in turn, the same ones for all the tests: made and decoded once, they are most of the time that a test takes.
pub fn trials() -> &'static [Trial] {
    static TRIALS: OnceLock<Vec<Trial>> = OnceLock::new();
    TRIALS.get_or_init(|| {
        let mut dice = Dice::new(1);
        let mut all = Vec::new();
        for kind in Kind::ALL.into_iter().cycle().take(500) {
            let block = block(kind, &mut dice);
            let (cell, map) = decode(&block);
            all.push(Trial { kind, block, cell, map });
        }
        all
    })
}

/// What a cell holds before a machine has it: no sample is ever this one, 14 planes being 15 bits.
const UNTOUCHED: i16 = i16::MIN;

pub fn cells(count: usize) -> Vec<Cell> {
    vec![Cell([UNTOUCHED; SIDE * SIDE]); count]
}

impl Trial {
    /// Fails unless `cell` and `map` are what [`Blocks::run`] states: the right samples in the 8 x 8 cells of the map, zeros past the
    /// edges of the block included, and nothing written in the others, which hold only zeros.
    pub fn check(&self, who: &str, cell: &Cell, map: u64) {
        let Trial { kind, block, .. } = self;
        assert_eq!(
            self.map & !map,
            0,
            "{who}: the map {map:016x} lacks samples of a block, {kind:?}: {block:?}"
        );
        for (i, (sample, right)) in cell.0.iter().zip(&self.cell.0).enumerate() {
            let (x, y) = (i % SIDE, i / SIDE);
            let right = if map >> (y / 8 * 8 + x / 8) & 1 == 1 { *right } else { UNTOUCHED };
            assert_eq!(*sample, right, "{who}: the sample at ({x}, {y}) of a block, {kind:?}: {block:?}");
        }
    }
}

/// Gives a machine all the trials, by lists of every length.
pub fn try_lists(who: &str, machine: &mut dyn Blocks) {
    let mut trials = trials();
    for length in [0, 1, 2, 3, 5, 8, 13, 21, 34, 55, 89].into_iter().cycle() {
        let list;
        (list, trials) = trials.split_at(length.min(trials.len()));
        let mut cells = cells(list.len());
        let mut maps = vec![None; list.len()];
        let jobs: Vec<Job> = list.iter().zip(&mut cells).map(|(trial, cell)| trial.block.job(cell)).collect();
        let mut done = |i: usize, map| assert!(maps[i].replace(map).is_none(), "{who}: a block done twice");
        // SAFETY: a cell for each job, that nothing else touches.
        unsafe { machine.run(&jobs, &mut done) }
        for ((trial, cell), map) in list.iter().zip(&cells).zip(maps) {
            trial.check(
                who,
                cell,
                map.unwrap_or_else(|| panic!("{who}: a block of a list of {length} was not done")),
            );
        }
        if trials.is_empty() {
            return;
        }
    }
}

/// Gives a machine all the trials by a feed, through its `feed`: one that has nothing to start at times, that gives half of the cells at
/// the last moment only, and puts jobs out of bounds in between.
pub fn try_feed(who: &str, feed: &mut dyn FnMut(&mut dyn Feed<'static>)) {
    let trials = trials();
    let mut source = Source {
        who,
        given: 0,
        turn: 0,
        open: 0,
        refused: 0,
        cells: cells(trials.len()),
        maps: vec![None; trials.len()],
    };
    feed(&mut source);
    assert!(
        source.refused > 0 && source.refused == source.turn / OUT_OF_BOUNDS,
        "{who}: jobs out of bounds were not refused"
    );
    for ((trial, cell), map) in trials.iter().zip(&source.cells).zip(&source.maps) {
        trial.check(who, cell, map.unwrap_or_else(|| panic!("{who}: a block of the feed was not done")));
    }
}

/// The feed of [`try_feed`].
struct Source<'a> {
    who: &'a str,
    given: usize,
    /// Times that it was asked for a block.
    turn: usize,
    open: usize,
    refused: usize,
    cells: Vec<Cell>,
    maps: Vec<Option<u64>>,
}

/// It has a job out of bounds every so many turns, and nothing to start every so many others.
const OUT_OF_BOUNDS: usize = 5;
const NOTHING: usize = 7;
/// The tag of such a job.
const STRANGE: u32 = u32::MAX;

impl Feed<'static> for Source<'_> {
    fn next(&mut self) -> Option<(u32, Job<'static>)> {
        let trial = trials().get(self.given)?;
        self.turn += 1;
        if self.turn.is_multiple_of(OUT_OF_BOUNDS) {
            let strange = out_of_bounds(trial.block.job(std::ptr::null_mut()));
            return Some((STRANGE, strange[self.turn / OUT_OF_BOUNDS % strange.len()]));
        }
        if self.open > 0 && self.turn.is_multiple_of(NOTHING) {
            return None;
        }
        self.given += 1;
        self.open += 1;
        let tag = self.given - 1;
        let cell = if tag.is_multiple_of(2) {
            &raw mut self.cells[tag]
        } else {
            std::ptr::null_mut()
        };
        Some((tag as u32, trial.block.job(cell)))
    }

    fn cell(&mut self, tag: u32) -> *mut Cell {
        assert!(!tag.is_multiple_of(2), "{}: the block {tag} has its cell", self.who);
        &mut self.cells[tag as usize]
    }

    fn done(&mut self, tag: u32, map: u64) {
        assert!(self.maps[tag as usize].replace(map).is_none(), "{}: a block done twice", self.who);
        self.open -= 1;
    }

    fn refused(&mut self, tag: u32) {
        assert_eq!(tag, STRANGE, "{}: refused a block that is within its bounds", self.who);
        self.refused += 1;
    }
}

/// `job`, with one of its fields out of its bounds.
fn out_of_bounds(job: Job<'_>) -> [Job<'_>; 9] {
    let (side, planes) = (SIDE as u8, PLANES as u8);
    [
        Job { w: 0, ..job },
        Job { w: side + 1, ..job },
        Job { h: 0, ..job },
        Job { h: side + 1, ..job },
        Job { band: 4, ..job },
        Job { planes: 0, ..job },
        Job {
            planes: planes + 1,
            passes: 1,
            ..job
        },
        Job { passes: 0, ..job },
        Job {
            passes: 3 * job.planes - 1,
            ..job
        },
    ]
}

/// Gives a machine jobs that are out of bounds, alone and in lists: it must leave them alone.
pub fn try_out_of_bounds(who: &str, machine: &mut dyn Blocks) {
    let mut cell = cells(1);
    let jobs = out_of_bounds(trials()[0].block.job(cell.as_mut_ptr()));
    let mut done = |i: usize, _| panic!("{who}: the job {} was out of bounds, and done", i % 9);
    for length in [1, jobs.len(), 40] {
        for first in 0..jobs.len() {
            let list: Vec<Job> = jobs.iter().cycle().skip(first).take(length).copied().collect();
            // SAFETY: none of these jobs is to be decoded, and the cell is there anyway.
            unsafe { machine.run(&list, &mut done) }
        }
    }
    assert!(
        cell[0].0.iter().all(|sample| *sample == UNTOUCHED),
        "{who}: a job out of bounds was written"
    );
}
