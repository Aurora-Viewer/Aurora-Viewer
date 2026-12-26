//! What a worker takes next, looked at one step at a time.

pub mod on_the_shelf;

use super::super::STAY;
use super::super::asked::To;
use super::super::behind::Step;
use super::super::made::Made;
use super::super::order::{Bytes, Order};
use super::super::stay::Stay;
use super::super::stock::{STOCK, lock};
use super::super::tests::{file, order, record_of};
use super::opening::{BYTE, estimate};
use super::*;
use crate::picture::Error;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, Mutex};

/// Gives one file, then a record as often as it is asked, and counts what comes back.
pub struct FileFirst {
    file: Order,
    record: Bytes,
    records: usize,
    is_slow: AtomicBool,
    /// Its workers are asked for elsewhere.
    pub leaves: AtomicBool,
    asked: AtomicUsize,
    over: AtomicUsize,
    /// How many were over before the file.
    before: AtomicUsize,
}

impl FileFirst {
    pub fn new(size: [usize; 2], records: usize) -> FileFirst {
        let file = file(1, size, 3, false);
        FileFirst {
            record: Arc::new(record_of(&file, 0)),
            file: order(&file),
            records,
            is_slow: AtomicBool::new(false),
            leaves: AtomicBool::new(false),
            asked: AtomicUsize::new(0),
            over: AtomicUsize::new(0),
            before: AtomicUsize::new(usize::MAX),
        }
    }

    /// How often it was asked, and how many textures are over.
    pub fn counts(&self) -> (usize, usize) {
        (self.asked.load(Relaxed), self.over.load(Relaxed))
    }

    /// The file, for whoever opens it without asking.
    pub fn file(&self) -> Asked {
        Asked::new(self.file.clone(), To::Source(0), 1)
    }
}

impl Source for FileFirst {
    fn next(&self) -> Option<(u64, Order)> {
        let number = self.asked.fetch_add(1, Relaxed);
        match number {
            0 => Some((0, self.file.clone())),
            _ => (number <= self.records).then(|| (number as u64, Order::new(self.record.clone(), 0))),
        }
    }
    fn over(&self, key: u64, made: Result<Made, Error>) {
        assert!(made.is_ok());
        let before = self.over.fetch_add(1, Relaxed);
        if key == 0 {
            self.before.store(before, Relaxed);
        }
    }
    fn slow(&self) -> bool {
        self.is_slow.load(Relaxed)
    }
    fn leaves(&self) -> bool {
        self.leaves.load(Relaxed)
    }
}

/// Decodes a block as the machine of that worker would.
pub fn decode(worker: &mut Worker, (tag, mut job): (u32, Job)) {
    job.out = worker.cell(tag);
    // SAFETY: the cell is this block's.
    let map = unsafe { single::Decoder::new().block(&job) };
    worker.done(tag, map.expect("a good block"));
}

/// The next block for its machine. (This thread may be on any core, and the machine goes on all the same.)
pub fn next(worker: &mut Worker) -> Option<(u32, Job<'static>)> {
    worker.is_to_stop = false;
    worker.next()
}

/// Blocks in the machine of a worker do not wait for more than one texture that comes from its record, nor for a slow disk.
#[test]
fn blocks_in_hand_go_first() {
    let (source, shop, mut tools) = (FileFirst::new([128, 100], usize::MAX), Workshop::new(), Tools::new(&STOCK));
    let mut worker = Worker::new(&shop, &source, &Nobody, &mut tools);
    let mut in_hand = vec![];
    while let Some(block) = next(&mut worker) {
        in_hand.push(block);
    }
    assert!(
        !in_hand.is_empty() && source.counts() == (2, 1),
        "all blocks of the file, then one record"
    );
    source.is_slow.store(true, Relaxed);
    for block in in_hand {
        assert!(
            next(&mut worker).is_none() && source.counts().0 == 2,
            "it asked for a slow one with blocks in hand"
        );
        decode(&mut worker, block);
    }
    assert!(!worker.in_machine.has_blocks() && source.counts() == (2, 2));
    // nothing in hand: now it takes them as they come
    assert!(worker.open_next(None, 0) == Next::Made && worker.open_next(None, 0) == Next::Made);
    assert_eq!(source.counts(), (4, 4));
    drop(worker);
    shop.check_at_rest();
}

/// Nor do those that nobody has started yet: a file goes before the hundreds of records behind it, but for a few; before all of them if
/// somebody looks at it.
#[test]
fn a_file_goes_before_the_records_behind_it() {
    // one that goes on the board, and one that stays with whoever opens it
    for (side, is_soon, most) in [(320, false, 60), (128, false, 60), (320, true, 1), (128, true, 0)] {
        for workers in [1, 3] {
            let mut source = FileFirst::new([side, side], 300);
            source.file.want.soon = is_soon;
            let shop = Workshop::new();
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| {
                        while source.counts().1 <= 300 {
                            shop.work(&source, &Nobody);
                        }
                    });
                }
            });
            // (while one makes it the others go on, for as long as the system keeps that one waiting for a processor)
            let before = source.before.load(Relaxed);
            assert!(
                workers > 1 || before <= most,
                "{before} records before a file of {side}, looked at: {is_soon}"
            );
            shop.check_at_rest();
        }
    }
}

/// One that somebody looks at lets a single one pass, that may be looked at too.
#[test]
fn what_is_looked_at_waits_for_nobody() {
    let mut source = FileFirst::new([320, 320], 300);
    source.file.want.soon = true;
    let (shop, mut tools) = (Workshop::new(), Tools::new(&STOCK));
    let others = [Counted::new(&shop.workers), Counted::new(&shop.workers)];
    let mut worker = Worker::new(&shop, &source, &Nobody, &mut tools);
    assert!(
        worker.open_next(None, 0) == Next::Blocks && shop.board.signals.rush.load(Relaxed) == 1,
        "it is not on the board"
    );
    worker.hurry();
    let before = source.before.load(Relaxed);
    assert!(before <= 1, "{before} before it");
    // nor for the blocks of another one, that this worker decodes one after the other
    let other = FileFirst::new([128, 100], 0);
    worker.open(other.file());
    let site = worker.take_own().expect("a small one");
    worker.open(source.file());
    assert_eq!(shop.board.signals.rush.load(Relaxed), 1);
    worker.decode_by_hand(&site, 1);
    assert!(shop.board.signals.rush.load(Relaxed) == 0 && site.has_blocks());
    worker.decode_by_hand(&site, usize::MAX);
    drop((worker, others, site));
    shop.check_at_rest();
}

/// Not many textures may pass one that waits: a few for each worker.
#[test]
fn a_few_may_pass() {
    let (shop, mut tools) = (Workshop::new(), Tools::new(&STOCK));
    let _both = [(); 2].map(|()| Counted::new(&shop.workers));
    let worker = Worker::new(&shop, &Nobody, &Nobody, &mut tools);
    for opened in 5..5 + 2 * PASS {
        shop.opened.store(opened, Relaxed);
        assert!(worker.lets_pass((5, 0)), "{opened} are open");
    }
    shop.opened.store(5 + 2 * PASS, Relaxed);
    assert!(!worker.lets_pass((5, 0)));
}

/// Several open blocks all end late: whoever waits for one texture does without, however many it has.
#[test]
fn a_caller_ends_one_block_after_the_other() {
    let (source, shop, mut tools) = (FileFirst::new([640, 640], 0), Workshop::new(), Tools::new(&STOCK));
    let _inside = Counted::new(&shop.workers);
    let mut worker = Worker::for_one(&shop, &Nobody, source.file(), &mut tools);
    assert!(worker.in_sight(|_| true).blocks >= SEVERAL_FROM && !worker.are_several());
    drop(worker);
    let mut worker = Worker::new(&shop, &source, &Nobody, &mut tools);
    assert!(worker.are_several());
}

/// A worker does not go on opening records when a strip of a file is ready, or a block on the shelf.
#[test]
fn what_is_nearly_there_goes_before_the_next_record() {
    let (source, shop, mut tools) = (FileFirst::new([128, 100], usize::MAX), Workshop::new(), Tools::new(&STOCK));
    source.asked.store(1, Relaxed);
    let mut worker = Worker::new(&shop, &source, &Nobody, &mut tools);
    assert!(worker.open_next(None, 0) == Next::Made);
    let files = shop.board.signals.pieces(false);
    files.store(1, Relaxed);
    assert!(worker.open_next(None, 0) == Next::Later && source.counts().0 == 3);
    files.store(0, Relaxed);
    // nor does it wait for a slow disk while blocks wait to be started, or when these have waited too long
    source.is_slow.store(true, Relaxed);
    let waits = Some((0, shop.spent.load(Relaxed)));
    assert!(worker.open_next(waits, SPARE) == Next::Later && source.counts().0 == 3);
    source.is_slow.store(false, Relaxed);
    let _works = Counted::new(&shop.workers);
    assert!(worker.open_next(waits, SPARE) == Next::Made && source.counts().0 == 4);
    shop.spent.fetch_add(SPARE + 1, Relaxed);
    assert!(worker.open_next(waits, SPARE) == Next::Later && source.counts().0 == 4);
}

/// The last worker does not leave while somebody could do something: start a block of the board, make a piece there. (Nor while there is a
/// block on the shelf, or a picture far larger than the others: below.)
#[test]
fn what_keeps_the_last_worker() {
    let (source, shop, mut tools) = (FileFirst::new([640, 640], 0), Workshop::new(), Tools::new(&STOCK));
    let mut worker = Worker::new(&shop, &source, &Nobody, &mut tools);
    assert!(shop.has_nothing_to_do());
    assert!(
        worker.open_next(None, 0) == Next::Blocks && !shop.has_nothing_to_do(),
        "blocks on the board"
    );
    let mut in_hand = vec![];
    while let Some(block) = next(&mut worker) {
        in_hand.push(block);
    }
    assert!(shop.board.len() == 1 && shop.has_nothing_to_do(), "somebody has them all in hand");
    let mut in_hand = in_hand.into_iter();
    while shop.board.signals.ready() == 0 {
        decode(
            &mut worker,
            in_hand.next().expect("a strip is ready before the last block is over, or with it"),
        );
    }
    assert!(!shop.has_nothing_to_do(), "a strip is ready");
    in_hand.for_each(|block| decode(&mut worker, block));
    while worker.help() {}
    assert!(shop.has_nothing_to_do() && source.counts().1 == 1);
    drop(worker);
    shop.check_at_rest();
}

/// One that is called away puts its textures on the board and goes, for another one is still there. That one may have found nothing a
/// moment before, and be about to leave: it looks once more, whenever that happens.
#[test]
fn what_is_left_behind_is_taken_over() {
    /// Between two questions of the worker that looks around, the other one opens a texture, and goes.
    struct LeftBehind<'a> {
        shop: &'a Workshop,
        texture: Order,
        other: Mutex<Option<Stay<'a>>>,
        /// The question at which it does, and those that were asked.
        at: usize,
        questions: AtomicUsize,
        over: AtomicUsize,
    }
    impl Source for LeftBehind<'_> {
        fn next(&self) -> Option<(u64, Order)> {
            None
        }
        fn over(&self, _key: u64, made: Result<Made, Error>) {
            assert!(made.is_ok());
            self.over.fetch_add(1, Relaxed);
        }
        fn leaves(&self) -> bool {
            if self.questions.fetch_add(1, Relaxed) == self.at {
                // (for longer than somebody looks around)
                std::thread::sleep(10 * STAY);
                let mut tools = Tools::new(&STOCK);
                let mut worker = Worker::new(self.shop, self, &Nobody, &mut tools);
                worker.open(Asked::new(self.texture.clone(), To::Source(0), 1));
                worker.put_back();
                assert!(lock(&self.other).take().is_some_and(|mut other| other.goes()));
            }
            false
        }
    }
    let (texture, mut times) = (order(&file(1, [64, 50], 3, false)), 0);
    for at in 0..40 {
        let shop = Workshop::new();
        let source = LeftBehind {
            shop: &shop,
            texture: texture.clone(),
            other: Mutex::new(Some(Stay::new(&shop.staying))),
            at,
            questions: AtomicUsize::new(0),
            over: AtomicUsize::new(0),
        };
        // (as long as something may come, a worker looks around more than once)
        let coming = Counted::new(&shop.opening);
        shop.work(&source, &Nobody);
        drop(coming);
        if lock(&source.other).take().is_none() {
            assert_eq!(source.over.load(Relaxed), 1, "it is lost after {at} questions");
            times += 1;
        }
        shop.check_at_rest();
    }
    assert!(times > 0);
}

/// A texture with a block that no decoder can make is made again, in another way.
#[test]
fn one_that_fails_is_made_again() {
    let (source, shop, mut tools) = (FileFirst::new([128, 100], 0), Workshop::new(), Tools::new(&STOCK));
    let mut worker = Worker::new(&shop, &source, &Nobody, &mut tools);
    worker.open(source.file());
    let site = worker.own[0].clone();
    let block = site.take().expect("its first block");
    assert!(!worker.end_block(&site, block, None) && site.is_broken());
    assert_eq!(source.counts().1, 1);
}

/// So is one that has lost a block on its way into the machine, because of a panic: nobody else would end that block.
#[test]
fn one_that_has_lost_a_block_is_made_again() {
    /// Once a texture is on the board, takes a block of it, and panics.
    struct Thief<'a>(&'a Workshop, AtomicBool);
    impl Crowd for Thief<'_> {
        fn idle(&self) -> usize {
            if let Some(site) = self.0.board.find(Site::has_blocks).filter(|_| !self.1.swap(true, Relaxed)) {
                let _lost = site.take();
                panic!("on purpose, with a block in hand");
            }
            0
        }
        fn invite(&self, _count: usize) {}
    }
    let (mut source, shop, mut tools) = (FileFirst::new([320, 320], 0), Workshop::new(), Tools::new(&STOCK));
    // (whose blocks are all known: none stays in the machine)
    let length = source.file().from.bytes().len();
    source.file = source.file.after_part(source.record.clone(), length);
    let thief = Thief(&shop, AtomicBool::new(false));
    let mut worker = Worker::new(&shop, &source, &thief, &mut tools);
    assert!(worker.open_next(None, 0) == Next::Blocks && shop.board.len() == 1);
    let mut machines = Machines::new();
    worker.run(&mut machines, true);
    while worker.decode(&mut machines) || worker.help() {}
    assert!(thief.1.load(Relaxed) && source.counts().1 == 1);
    drop(worker);
    shop.check_at_rest();
}

/// One that is called away ends what it cannot leave to the others: a texture of which somebody else has a block.
#[test]
fn what_nobody_else_can_start_ends_here() {
    let (source, shop, mut tools) = (FileFirst::new([128, 100], 0), Workshop::new(), Tools::new(&STOCK));
    let mut worker = Worker::new(&shop, &source, &Nobody, &mut tools);
    worker.open(source.file());
    let _somebody = worker.own[0].clone();
    worker.put_back();
    assert_eq!((source.counts().1, shop.board.len(), worker.has_own()), (1, 0, false));
}

/// A worker knows how many blocks its own textures have to start.
#[test]
fn what_is_taken_does_not_count_any_more() {
    let (source, shop, mut tools) = (FileFirst::new([128, 100], 0), Workshop::new(), Tools::new(&STOCK));
    let mut worker = Worker::new(&shop, &source, &Nobody, &mut tools);
    (0..3).for_each(|_| _ = worker.open(source.file()));
    let each = worker.own[0].load().blocks;
    for left in [2, 1, 0] {
        assert!(each > 1 && worker.take_own().is_some());
        assert_eq!(worker.own_load.blocks, left * each);
    }
}

/// A texture fails in the hands of somebody who had one of its blocks: whoever has opened it does not put it on the board.
#[test]
fn what_has_failed_is_not_shared() {
    let (source, shop, mut tools) = (FileFirst::new([128, 100], 0), Workshop::new(), Tools::new(&STOCK));
    let mut worker = Worker::new(&shop, &source, &Nobody, &mut tools);
    assert!(worker.open_next(None, 0) == Next::Blocks && worker.own.len() == 1 && worker.own_load.blocks > 1);
    assert!(worker.own[0].give_up());
    worker.share_own();
    assert_eq!((worker.own.len(), worker.own_load.blocks), (0, 0));
    drop(worker);
    shop.check_at_rest();
}

/// Five who have nothing to do, and how many were called.
struct Sleepers(AtomicUsize);

impl Crowd for Sleepers {
    fn idle(&self) -> usize {
        5
    }
    fn invite(&self, count: usize) {
        self.0.fetch_add(count, Relaxed);
    }
}

/// Before the headers of a texture are read, some are called who have nothing to do, as many as it is worth by its size.
#[test]
fn a_large_texture_calls_for_help() {
    let (called, shop, mut tools) = (Sleepers(AtomicUsize::new(0)), Workshop::new(), Tools::new(&STOCK));
    let mut worker = Worker::new(&shop, &Nobody, &called, &mut tools);
    for (side, calls) in [(640, 5), (64, 0)] {
        let source = FileFirst::new([side, side], 1);
        let (file, record) = (source.file(), Asked::new(Order::new(source.record.clone(), 0), To::Source(1), 2));
        let of_pixels = side * side * 9 / 2;
        assert_eq!(estimate(&record), of_pixels);
        assert_eq!(estimate(&file), of_pixels + BYTE * file.from.bytes().len().min(side * side));
        worker.open(file);
        assert_eq!(called.0.swap(0, Relaxed), calls, "{side} x {side}");
    }
}

/// One that the fast path trips over in its turn, after all the others, has not had it: it is the next one there.
#[test]
fn what_is_made_again_keeps_its_turn() {
    let (source, shop, mut tools) = (FileFirst::new([128, 100], 0), Workshop::new(), Tools::new(&STOCK));
    let mut worker = Worker::new(&shop, &source, &Nobody, &mut tools);
    let late = |number: usize| Asked {
        is_late: true,
        number,
        ..source.file()
    };
    shop.behind.put(late(2));
    let site = worker.open(late(1)).expect("it is made step by step");
    assert!(site.give_up());
    worker.end(&site);
    let Some((Step::Open(next), _turn)) = shop.behind.next() else {
        panic!("two wait")
    };
    assert!(next.number == 1 && next.by_general);
}

/// What is far larger than the others is for somebody who has nothing else to do: not for one who is asked for elsewhere, nor for one who
/// finds a piece; and whoever sleeps is called for it.
#[test]
fn a_far_larger_one_is_for_those_who_have_nothing_to_do() {
    /// It is given, and then the worker is asked for elsewhere.
    struct Leaves(FileFirst);
    impl Source for Leaves {
        fn next(&self) -> Option<(u64, Order)> {
            self.0.next()
        }
        fn over(&self, key: u64, made: Result<Made, Error>) {
            self.0.over(key, made)
        }
        fn leaves(&self) -> bool {
            self.0.counts().0 > 0
        }
    }
    let (called, shop, mut tools) = (Sleepers(AtomicUsize::new(0)), Workshop::with_texels(10_000), Tools::new(&STOCK));
    let source = Leaves(FileFirst::new([128, 100], 0));
    let here = Counted::new(&shop.staying);
    let mut worker = Worker::new(&shop, &source, &called, &mut tools);
    assert!(
        worker.open_next(None, 0) == Next::Made && shop.behind.has_more(),
        "it does not wait"
    );
    assert!(!shop.has_nothing_to_do());
    // (some were called as for any texture, before its headers were read)
    called.0.store(0, Relaxed);
    worker.call_more();
    assert_eq!(called.0.load(Relaxed), 1);
    let other = Counted::new(&shop.staying);
    assert!(!worker.make_late() && source.0.counts().1 == 0);
    // it stays alone: nobody else would make it
    drop(other);
    let mut steps = 0;
    while source.0.counts().1 == 0 {
        assert!(worker.make_late());
        steps += 1;
    }
    assert!(steps > 10 && !worker.make_late(), "{steps} steps");
    drop((worker, here));
    shop.check_at_rest();
}
