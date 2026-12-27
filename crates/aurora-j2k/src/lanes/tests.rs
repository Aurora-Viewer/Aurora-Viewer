//! The lanes of every kind of processor, on the trials that all the block machines share; and what is theirs alone: blocks that go on in
//! another decoder, and streams that are too long for them.

use super::registers::plain::Plain;
use super::schedule::LONGEST;
use super::*;
use crate::processor::Processor;
use crate::single::OpenBlock;
use crate::witness::blocks::{self, Block, Dice};
use crate::witness::trials::{self, Trial};
use crate::witness::{self, Samples, Shape, place};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Calls a function of a kind of processor, with its name, for every kind that this one is of, and for the plain registers.
macro_rules! for_every_kind {
    ($test:ident) => {{
        use $crate::lanes::registers::{neon::Neon, plain::Plain};
        for_every_kind!($test: Plain<16>, Plain<32>, Neon);
        #[cfg(target_arch = "x86_64")]
        {
            use $crate::lanes::registers::x86::{Avx, Avx2, Sse41};
            for_every_kind!($test: Sse41, Avx, Avx2<false>, Avx2<true>);
        }
    }};
    ($test:ident: $($kind:ty),*) => { $(
        if <$kind as $crate::lanes::registers::Kind>::is_here() {
            $test::<$kind>(stringify!($kind));
        }
    )* };
}
pub(super) use for_every_kind;

/// Lanes of plain registers, which ask nothing of the processor. They take some hundred times longer than the others.
fn plain_ones() -> Lanes {
    Lanes {
        machine: machine::of::<Plain<16>>().expect("plain registers"),
        single: Decoder::new(),
    }
}

/// The lanes of every kind of processor that this one is of; the plain ones if it has none.
fn on_every_processor(mut test: impl FnMut(&str, &mut Lanes)) {
    let mut has_none = true;
    Processor::each(|processor| {
        if let Some(mut lanes) = Lanes::new() {
            test(&format!("{processor:?}"), &mut lanes);
            has_none = false;
        }
    });
    if has_none {
        test("plain registers", &mut plain_ones());
    }
}

/// `Blocks` by `Lanes::feed`, whatever the length of the list.
struct Always<'l>(&'l mut Lanes);

impl Blocks for Always<'_> {
    unsafe fn run(&mut self, jobs: &[Job], done: &mut dyn FnMut(usize, u64)) {
        // SAFETY: asked of the caller.
        unsafe { self.0.feed(&mut List { jobs, given: 0, done }) }
    }
}

/// Nothing of the lanes but these registers is then of one kind of processor.
#[test]
fn the_operations_of_the_registers_are_all_that_the_lanes_need() {
    trials::try_lists("plain registers", &mut Always(&mut plain_ones()));
}

#[test]
fn many_blocks_side_by_side_give_the_samples_of_the_standard() {
    on_every_processor(|name, lanes| {
        trials::try_lists(name, lanes);
        trials::try_lists(name, &mut Always(lanes));
        // SAFETY: the cells of the trials.
        trials::try_feed(name, &mut |feed| unsafe { lanes.feed(feed) });
    });
}

#[test]
fn a_job_out_of_its_bounds_is_passed_over() {
    on_every_processor(|name, lanes| {
        trials::try_out_of_bounds(name, lanes);
        trials::try_out_of_bounds(name, &mut Always(lanes));
    });
}

#[test]
fn there_are_no_lanes_without_registers() {
    Processor::each(|processor| assert_eq!(Lanes::new().is_some(), processor > Processor::Portable));
}

/// A list for two decoders in turn: the lanes, which share once they have asked so many times whether they should, then another one, which
/// goes on with the blocks that have left them.
struct InTurn<'a> {
    jobs: Vec<Job<'a>>,
    given: usize,
    maps: Vec<Option<u64>>,
    patience: usize,
    begun: Vec<(u32, Begun)>,
}

impl<'a> Feed<'a> for InTurn<'a> {
    fn next(&mut self) -> Option<(u32, Job<'a>)> {
        let job = self.jobs.get(self.given)?;
        self.given += 1;
        Some((self.given as u32 - 1, *job))
    }
    fn done(&mut self, tag: u32, map: u64) {
        assert!(self.maps[tag as usize].replace(map).is_none(), "a block done twice");
    }
    fn refused(&mut self, tag: u32) {
        unreachable!("the job {tag} is within its bounds")
    }
    fn share(&mut self) -> bool {
        let now = self.patience == 0;
        self.patience = self.patience.saturating_sub(1);
        now
    }
    fn begun(&mut self, tag: u32, begun: Begun) {
        self.begun.push((tag, begun))
    }
    fn resume(&mut self, block: &mut OpenBlock) -> Option<(u32, Job<'a>, usize)> {
        let (tag, begun) = self.begun.pop()?;
        Some((tag, self.jobs[tag as usize], begun.open(block)))
    }
}

#[test]
fn blocks_that_leave_on_the_way_end_in_the_decoder_of_any_processor() {
    on_every_processor(|name, lanes| {
        Processor::each(|processor| {
            let (mut decoder, mut left) = (Decoder::new(), 0);
            for run in 0..10 {
                let list: Vec<&Trial> = trials::trials().iter().cycle().skip(67 * run).take(130).collect();
                let mut cells = trials::cells(list.len());
                let mut feed = InTurn {
                    jobs: list.iter().zip(&mut cells).map(|(trial, cell)| trial.block.job(cell)).collect(),
                    given: 0,
                    maps: vec![None; list.len()],
                    patience: run * run / 4,
                    begun: Vec::new(),
                };
                // SAFETY: a cell a job, that nothing else touches.
                unsafe {
                    lanes.feed(&mut feed);
                    left += feed.begun.len();
                    decoder.feed(&mut feed);
                }
                let maps = feed.maps;
                for ((trial, cell), map) in list.iter().zip(&cells).zip(maps) {
                    trial.check(&format!("{name}, then {processor:?}"), cell, map.expect("a block that is over"));
                }
            }
            assert!(left > 300, "{name}: {left} blocks only have left the lanes");
        });
    });
}

/// A block, with what the decoder of the standard makes of it.
fn trial(block: Block) -> Trial {
    let (cell, map) = witness::decode(&block);
    Trial {
        kind: blocks::Kind::True,
        block,
        cell,
        map,
    }
}

/// Decodes them in one list, by the lanes of every processor that has some.
fn try_together(trials: &[Trial]) {
    on_every_processor(|name, lanes| {
        let mut cells = trials::cells(trials.len());
        let jobs: Vec<Job> = trials.iter().zip(&mut cells).map(|(trial, cell)| trial.block.job(cell)).collect();
        let mut maps = vec![None; trials.len()];
        // SAFETY: a cell a job, that nothing else touches.
        unsafe { Always(lanes).run(&jobs, &mut |i, map| maps[i] = Some(map)) }
        for ((trial, cell), map) in trials.iter().zip(&cells).zip(maps) {
            trial.check(name, cell, map.expect("a block that is over"));
        }
    });
}

#[test]
fn a_stream_of_any_length_is_decoded() {
    let mut dice = Dice::new(2);
    let lengths = [100, LONGEST - 1, LONGEST, LONGEST + 1, 2 * LONGEST, 100];
    let trials: Vec<Trial> = lengths
        .into_iter()
        .map(|length| {
            trial(Block {
                // (bytes among which no FF hides a bit: no stream is longer)
                data: (0..length).map(|_| dice.below(0xFF) as u8).collect(),
                w: 64,
                h: 64,
                band: 0,
                planes: 14,
                passes: 40,
                lossless: false,
            })
        })
        .collect();
    try_together(&trials);
}

/// Refinement lanes take several passes at once from such blocks, and the lists of the largest ones are longer than their windows.
#[test]
fn blocks_that_soon_have_only_refinement_left() {
    let mut dice = Dice::new(3);
    let trials: Vec<Trial> = (0..90)
        .map(|_| {
            let (w, h) = dice.of(&[(64, 64), (32, 32), (32, 32), (32, 16), (16, 16), (8, 8), (9, 3)]);
            let planes = dice.below(6) as u32 + 9;
            let mut samples = Samples::none();
            for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
                let bits = planes - dice.below(3) as u32;
                samples.magnitude[place(x, y)] = 1 << (bits - 1) | dice.below(1 << (bits - 1)) as u32;
                samples.negative[place(x, y)] = dice.below(2) as u32;
            }
            let shape = Shape {
                w,
                h,
                band: 0,
                planes,
                passes: 3 * planes - 2 - dice.below(4) as u32,
            };
            trial(Block {
                data: witness::encode(shape, &samples),
                w: w as u8,
                h: h as u8,
                band: 0,
                planes: planes as u8,
                passes: shape.passes as u8,
                lossless: dice.one_in(2),
            })
        })
        .collect();
    try_together(&trials);
}

/// A feed that has nothing to start each time that so many blocks are open, and that must be asked again as soon as some are over.
struct Pausing<'a> {
    jobs: Vec<Job<'a>>,
    given: usize,
    over: usize,
    /// Blocks that have ended since it said that it had nothing.
    silent: Option<usize>,
}

impl<'a> Feed<'a> for Pausing<'a> {
    fn next(&mut self) -> Option<(u32, Job<'a>)> {
        if self.given - self.over >= 80 {
            self.silent = Some(0);
            return None;
        }
        self.silent = None;
        let job = self.jobs.get(self.given)?;
        self.given += 1;
        Some((self.given as u32, *job))
    }
    fn done(&mut self, _tag: u32, _map: u64) {
        self.over += 1;
        if let Some(over) = &mut self.silent {
            *over += 1;
            assert!(*over < 40, "blocks are over, and nobody asks for new ones");
        }
    }
    fn refused(&mut self, tag: u32) {
        unreachable!("the job {tag} is within its bounds")
    }
}

#[test]
fn a_feed_that_had_nothing_is_asked_again() {
    on_every_processor(|_, lanes| {
        let mut cells = trials::cells(trials::trials().len());
        let jobs: Vec<Job> = trials::trials()
            .iter()
            .zip(&mut cells)
            .map(|(trial, cell)| trial.block.job(cell))
            .collect();
        let mut feed = Pausing {
            jobs,
            given: 0,
            over: 0,
            silent: None,
        };
        // SAFETY: a cell a job, that nothing else touches.
        unsafe { lanes.feed(&mut feed) }
        assert_eq!(feed.over, trials::trials().len());
    });
}

/// A feed that breaks down once so many blocks have begun, or once so many are over.
struct Broken<'a> {
    jobs: Vec<Job<'a>>,
    given: usize,
    over: usize,
    last: (usize, usize),
}

impl<'a> Feed<'a> for Broken<'a> {
    fn next(&mut self) -> Option<(u32, Job<'a>)> {
        assert!(self.given < self.last.0, "a feed that breaks down");
        self.given += 1;
        Some((self.given as u32, *self.jobs.get(self.given - 1)?))
    }
    fn done(&mut self, _tag: u32, _map: u64) {
        self.over += 1;
        assert!(self.over < self.last.1, "a feed that breaks down");
    }
    fn refused(&mut self, _tag: u32) {}
}

#[test]
fn the_lanes_go_on_after_a_feed_that_panics() {
    on_every_processor(|name, lanes| {
        for last in [(20, usize::MAX), (100, usize::MAX), (usize::MAX, 1), (usize::MAX, 150)] {
            let mut cells = trials::cells(200);
            let jobs = trials::trials()
                .iter()
                .zip(&mut cells)
                .map(|(trial, cell)| trial.block.job(cell))
                .collect();
            let mut feed = Broken {
                jobs,
                given: 0,
                over: 0,
                last,
            };
            // SAFETY: a cell a job, that nothing else touches.
            let broken = catch_unwind(AssertUnwindSafe(|| unsafe { lanes.feed(&mut feed) }));
            assert!(broken.is_err(), "{name}: the feed did not break down");
            trials::try_lists(name, &mut Always(lanes));
        }
    });
}

#[test]
fn the_lanes_may_go_to_another_thread() {
    on_every_processor(|name, lanes| {
        trials::try_lists(name, lanes);
        std::thread::scope(|threads| {
            threads
                .spawn(|| trials::try_lists("another thread", lanes))
                .join()
                .expect("no panic");
        });
    });
}
