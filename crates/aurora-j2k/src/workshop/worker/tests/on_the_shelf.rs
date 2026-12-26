//! Blocks that leave the lanes before they are over: who goes on with them.

use super::super::super::stock::STOCK;
use super::super::*;
use super::{FileFirst, next};
use crate::block::Cell;

/// The next block of a worker goes into the lanes, and leaves them for the shelf before it is over.
pub fn put_one_on_the_shelf(worker: &mut Worker, machines: &mut Machines) {
    let mut one = OnlyOne { worker, is_given: false };
    // SAFETY: the cells come from the worker, each for its block.
    unsafe { machines.feed(true, &mut one) }
}

struct OnlyOne<'f, 'w> {
    worker: &'f mut Worker<'w>,
    is_given: bool,
}

impl Feed<'static> for OnlyOne<'_, '_> {
    fn next(&mut self) -> Option<(u32, Job<'static>)> {
        if std::mem::replace(&mut self.is_given, true) {
            None
        } else {
            next(self.worker)
        }
    }
    fn cell(&mut self, tag: u32) -> *mut Cell {
        self.worker.cell(tag)
    }
    fn done(&mut self, _tag: u32, _map: u64) {
        panic!("it had no time to end")
    }
    fn refused(&mut self, tag: u32) {
        self.worker.refused(tag)
    }
    fn share(&mut self) -> bool {
        true
    }
    fn begun(&mut self, tag: u32, begun: Begun) {
        // (there was none left, or those of another texture came)
        self.worker.let_current_go();
        self.worker.begun(tag, begun)
    }
}

/// Machines that have lanes, if this processor has any: blocks leave only these before they are over.
pub fn lanes() -> Option<Machines> {
    let machines = Machines::new();
    machines.lanes_rule(CoreKind::Large).is_some().then_some(machines)
}

/// A worker goes on with a block of a texture that only another one knows. That does not make it the one who starts the others: else it
/// would put the texture on the board once it is over, and nobody would ever take it down.
#[test]
fn a_texture_in_two_hands_has_one_owner() {
    let (Some(mut machines), mut other_machines) = (lanes(), Machines::new()) else {
        return;
    };
    let (source, shop) = (FileFirst::new([128, 100], 0), Workshop::new());
    let (mut tools, mut other_tools) = (Tools::new(&STOCK), Tools::new(&STOCK));
    let mut first = Worker::new(&shop, &source, &Nobody, &mut tools);
    let mut other = Worker::new(&shop, &Nobody, &Nobody, &mut other_tools);
    put_one_on_the_shelf(&mut first, &mut machines);
    assert_eq!(shop.board.len(), 0, "too large to stay with the one who opens it");
    assert!(shop.shelf.count() == 1 && first.has_own() && !shop.has_nothing_to_do());
    assert!(other.decode(&mut other_machines), "the block of the shelf");
    assert!(shop.shelf.count() == 0 && !other.has_own(), "it has the texture");
    while first.decode(&mut machines) {}
    other.put_back();
    assert_eq!(source.counts().1, 1);
    drop((first, other));
    shop.check_at_rest();
}

/// Whoever takes a block from the shelf takes the longest one: of all of them, or of the texture that he waits for.
#[test]
fn the_longest_block_leaves_the_shelf_first() {
    let Some(mut machines) = lanes() else { return };
    let (sources, shop) = ([[128, 100], [100, 128]].map(|size| FileFirst::new(size, 0)), Workshop::new());
    let mut tools = [Tools::new(&STOCK), Tools::new(&STOCK)];
    let mut workers: Vec<Worker> = std::iter::zip(&sources, &mut tools)
        .map(|(source, tools)| Worker::new(&shop, source, &Nobody, tools))
        .collect();
    let mut sites = vec![];
    // (as long as somebody is free, nobody else takes them over)
    let is_free = Counted::new(&shop.looking);
    for worker in &mut workers {
        for _ in 0..3 {
            put_one_on_the_shelf(worker, &mut machines);
        }
        sites.push(worker.own[0].clone());
    }
    assert_eq!(shop.shelf.count(), 6);
    let take = |site: Option<&Held>| -> Vec<Loose> { std::iter::from_fn(|| shop.shelf.pick(site)).collect() };
    for site in [Some(&sites[0]), Some(&sites[1]), None] {
        let taken = take(site);
        assert_eq!(taken.len(), if site.is_some() { 3 } else { 6 });
        assert_eq!(shop.shelf.count(), 6 - taken.len());
        assert!(!shop.shelf.has_one_of(site) && shop.shelf.has_one_of(None) == site.is_some());
        assert!(taken.iter().all(|loose| site.is_none_or(|site| site.is_same(&loose.site))));
        assert!(
            taken
                .iter()
                .map(|loose| loose.site.length_of(loose.block))
                .is_sorted_by(|a, b| a >= b)
        );
        taken.into_iter().for_each(|loose| shop.shelf.put(loose));
    }
    drop((sites, is_free));
    for worker in &mut workers {
        while worker.decode(&mut machines) {}
    }
    assert_eq!(sources.iter().map(|source| source.counts().1).sum::<usize>(), 2);
    drop(workers);
    shop.check_at_rest();
}

/// Whoever takes over the last block of a texture that is not on the board makes its pieces: nobody else would.
#[test]
fn what_is_taken_over_ends_its_texture() {
    let Some(mut machines) = lanes() else { return };
    let (source, shop, mut tools) = (FileFirst::new([128, 100], 0), Workshop::new(), Tools::new(&STOCK));
    let mut worker = Worker::new(&shop, &source, &Nobody, &mut tools);
    assert!(worker.open_next(None, 0) == Next::Blocks && worker.has_own());
    put_one_on_the_shelf(&mut worker, &mut machines);
    let site = worker.take_own().expect("it has more blocks");
    worker.decode_by_hand(&site, usize::MAX);
    drop(site);
    assert_eq!((shop.shelf.count(), source.counts().1), (1, 0), "all the others are over");
    assert!(next(&mut worker).is_none());
    assert_eq!((shop.shelf.count(), source.counts().1), (0, 1));
    drop(worker);
    shop.check_at_rest();
}

/// A texture fails while blocks of it wait on the shelf, and while somebody has one: nothing of it stays there, and it is made again. (The
/// one who waited for it may leave at once, and nobody else come.)
#[test]
fn what_has_failed_leaves_the_shelf() {
    let Some(mut machines) = lanes() else { return };
    let (sources, shop) = ([(); 2].map(|()| FileFirst::new([128, 100], 0)), Workshop::new());
    let (mut tools, mut other_tools) = (Tools::new(&STOCK), Tools::new(&STOCK));
    let mut worker = Worker::new(&shop, &sources[0], &Nobody, &mut tools);
    let mut other = Worker::new(&shop, &sources[1], &Nobody, &mut other_tools);
    // (as long as somebody is free, nobody else takes them over)
    let is_free = Counted::new(&shop.looking);
    for _ in 0..3 {
        put_one_on_the_shelf(&mut worker, &mut machines);
    }
    put_one_on_the_shelf(&mut other, &mut machines);
    let one = shop.shelf.pick(worker.own.front()).expect("there are three of that texture");
    assert!(next(&mut worker).is_some() && shop.shelf.count() == 3);
    worker.give_up_machine();
    assert_eq!(
        (shop.shelf.count(), sources[0].counts().1),
        (1, 1),
        "that of the other texture stays"
    );
    assert_eq!(one.site.hands.load(Relaxed), 0, "nobody has blocks of it in a machine");
    shop.shelf.put(one);
    assert_eq!(shop.shelf.count(), 1);
    drop(is_free);
    while other.decode(&mut machines) {}
    assert_eq!(sources[1].counts().1, 1);
    drop((worker, other));
    shop.check_at_rest();
}
