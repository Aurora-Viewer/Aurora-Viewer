//! The decoder of every kind of processor that this one is, on the trials that all the block machines share; and on the same blocks begun
//! elsewhere.

mod begun;

use super::*;
use crate::block::Cell;
use crate::processor::Processor;
use crate::witness::blocks::Dice;
use crate::witness::trials;
use begun::Begun;
use std::panic::{AssertUnwindSafe, catch_unwind};

fn on_every_processor(mut test: impl FnMut(&str, &mut Decoder)) {
    Processor::each(|processor| test(&format!("{processor:?}"), &mut Decoder::new()));
}

/// `Blocks` by `Decoder::block`, whatever the length of the list.
struct OneByOne<'d>(&'d mut Decoder);

impl Blocks for OneByOne<'_> {
    unsafe fn run(&mut self, jobs: &[Job], done: &mut dyn FnMut(usize, u64)) {
        for (i, job) in jobs.iter().enumerate() {
            // SAFETY: asked of the caller.
            if let Some(map) = unsafe { self.0.block(job) } {
                done(i, map);
            }
        }
    }
}

#[test]
fn one_block_at_a_time_gives_the_samples_of_the_standard() {
    on_every_processor(|name, decoder| trials::try_lists(name, &mut OneByOne(decoder)));
}

#[test]
fn several_blocks_open_give_the_samples_of_the_standard() {
    on_every_processor(|name, decoder| {
        trials::try_lists(name, decoder);
        // SAFETY: the cells of the trials.
        trials::try_feed(name, &mut |feed| unsafe { decoder.feed(feed) });
    });
}

/// A feed that breaks down at its fortieth block.
struct Broken<'a> {
    jobs: Vec<Job<'a>>,
    given: usize,
}

impl<'a> Feed<'a> for Broken<'a> {
    fn next(&mut self) -> Option<(u32, Job<'a>)> {
        self.given += 1;
        assert!(self.given < 40, "a feed that breaks down");
        Some((self.given as u32, *self.jobs.get(self.given)?))
    }
    fn done(&mut self, _tag: u32, _map: u64) {}
    fn refused(&mut self, _tag: u32) {}
}

#[test]
fn a_decoder_goes_on_after_a_feed_that_panics() {
    on_every_processor(|name, decoder| {
        let mut cells = trials::cells(60);
        let jobs = trials::trials()
            .iter()
            .zip(&mut cells)
            .map(|(trial, cell)| trial.block.job(cell))
            .collect();
        let mut feed = Broken { jobs, given: 0 };
        // SAFETY: a cell a job, that nothing else touches.
        let broken = catch_unwind(AssertUnwindSafe(|| unsafe { decoder.feed(&mut feed) }));
        assert!(broken.is_err(), "{name}: the feed did not break down");
        trials::try_lists(name, decoder);
    });
}

/// The trials, one in four from its first pass, the others from where the witness has left them.
struct Resumed<'a> {
    begun: &'a [Begun<'static>],
    given: usize,
    cells: Vec<Cell>,
    maps: Vec<Option<u64>>,
}

impl Resumed<'_> {
    fn give(&mut self, new: bool) -> Option<usize> {
        (self.given < self.begun.len() && self.given.is_multiple_of(4) == new).then(|| {
            self.given += 1;
            self.given - 1
        })
    }
}

impl Feed<'static> for Resumed<'_> {
    fn next(&mut self) -> Option<(u32, Job<'static>)> {
        let tag = self.give(true)?;
        Some((tag as u32, self.begun[tag].job(std::ptr::null_mut())))
    }
    fn resume(&mut self, block: &mut OpenBlock) -> Option<(u32, Job<'static>, usize)> {
        let tag = self.give(false)?;
        Some((tag as u32, self.begun[tag].job(std::ptr::null_mut()), self.begun[tag].open(block)))
    }
    fn cell(&mut self, tag: u32) -> *mut Cell {
        &mut self.cells[tag as usize]
    }
    fn done(&mut self, tag: u32, map: u64) {
        assert!(self.maps[tag as usize].replace(map).is_none(), "a block done twice");
    }
    fn refused(&mut self, tag: u32) {
        unreachable!("the job {tag} is within its bounds")
    }
}

#[test]
fn a_block_begun_elsewhere_ends_with_the_samples_of_the_standard() {
    let mut dice = Dice::new(11);
    let trials = trials::trials();
    let begun: Vec<Begun> = trials.iter().map(|trial| Begun::anywhere(&trial.block, &mut dice)).collect();
    on_every_processor(|name, decoder| {
        let mut feed = Resumed {
            begun: &begun,
            given: 0,
            cells: trials::cells(trials.len()),
            maps: vec![None; trials.len()],
        };
        // SAFETY: a cell a job, that nothing else touches.
        unsafe { decoder.feed(&mut feed) }
        for (((trial, begun), cell), map) in trials.iter().zip(&begun).zip(&feed.cells).zip(feed.maps) {
            let who = format!("{name}, from pass {} and tile {} on", begun.next, begun.tile);
            trial.check(&who, cell, map.expect("a block that is over"));
        }
    });
}

#[test]
fn a_decoder_may_go_to_another_thread() {
    let trial = &trials::trials()[0];
    let mut decoder = Decoder::new();
    let mut cell: Vec<Cell> = trials::cells(1);
    // SAFETY: the cell is there, and nothing else touches it.
    let mut decode = |decoder: &mut Decoder| unsafe { decoder.block(&trial.block.job(cell.as_mut_ptr())) };
    let here = decode(&mut decoder);
    let there = std::thread::spawn(move || {
        let mut cell = trials::cells(1);
        // SAFETY: the same.
        let map = unsafe { decoder.block(&trial.block.job(cell.as_mut_ptr())) };
        (cell, map)
    });
    let (cell_there, map_there) = there.join().expect("no panic");
    assert_eq!(map_there, here);
    trial.check("another thread", &cell_there[0], map_there.expect("within its bounds"));
}

#[test]
fn a_job_out_of_its_bounds_is_passed_over() {
    on_every_processor(|name, decoder| {
        trials::try_out_of_bounds(name, decoder);
        trials::try_out_of_bounds(name, &mut OneByOne(decoder));
    });
}
