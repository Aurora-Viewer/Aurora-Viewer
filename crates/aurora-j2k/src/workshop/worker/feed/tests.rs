//! What a machine gets from its worker, call by call.

use super::super::super::Workshop;
use super::super::super::source::Nobody;
use super::super::super::stay::Counted;
use super::super::super::stock::STOCK;
use super::super::Tools;
use super::super::opening::Next;
use super::super::tests::on_the_shelf::{lanes, put_one_on_the_shelf};
use super::super::tests::{FileFirst, decode, next};
use super::*;

/// A texture has a place there as long as some of its blocks are in the machine, or are to come, and no longer.
#[test]
fn a_place_is_free_again_after_the_last_block() {
    let (source, shop, mut tools) = (FileFirst::new([128, 100], 0), Workshop::new(), Tools::new(&STOCK));
    let mut worker = Worker::new(&shop, &source, &Nobody, &mut tools);
    worker.open(source.file());
    let site = worker.own[0].clone();
    // (the source gives the other one)
    let in_hand: Vec<_> = std::iter::from_fn(|| next(&mut worker)).collect();
    let places = |worker: &Worker| worker.in_machine.places.iter().flatten().count();
    let first = worker.in_machine.at(0).blocks;
    assert!(places(&worker) == 2 && first == in_hand.len() / 2 && site.hands.load(Relaxed) == 1);
    for (number, block) in in_hand.into_iter().enumerate() {
        assert_eq!(places(&worker), if number < first { 2 } else { 1 });
        decode(&mut worker, block);
    }
    assert_eq!((places(&worker), site.hands.load(Relaxed), source.counts().1), (0, 0, 2));
}

/// Once its worker is called away, a machine gets nothing more. Its blocks go to the others, unless nobody could start those of the same
/// texture that are left: one that only this worker knows cannot go on the board any more once somebody has a block of it.
#[test]
fn a_worker_that_is_called_away_gives_nothing_more() {
    let (source, shop, mut tools) = (FileFirst::new([128, 100], 0), Workshop::new(), Tools::new(&STOCK));
    let _both = [(); 2].map(|()| Counted::new(&shop.staying));
    let mut worker = Worker::new(&shop, &source, &Nobody, &mut tools);
    let mut in_hand = vec![next(&mut worker).expect("its first block")];
    source.leaves.store(true, Relaxed);
    assert!(next(&mut worker).is_none() && !worker.share(), "others are to be started");
    source.leaves.store(false, Relaxed);
    in_hand.extend(std::iter::from_fn(|| next(&mut worker)));
    source.leaves.store(true, Relaxed);
    assert!(next(&mut worker).is_none() && worker.share(), "all are begun");
    in_hand.into_iter().for_each(|block| decode(&mut worker, block));
    assert_eq!(source.counts().1, 1);

    let Some(mut machines) = lanes() else { return };
    source.leaves.store(false, Relaxed);
    worker.open(source.file());
    put_one_on_the_shelf(&mut worker, &mut machines);
    source.leaves.store(true, Relaxed);
    assert!(worker.resume(&mut OpenBlock::new()).is_none() && shop.shelf.count() == 1);
    worker.put_back();
    source.leaves.store(false, Relaxed);
    while worker.decode(&mut machines) || worker.help() {}
    assert_eq!(source.counts().1, 2);
    drop((worker, _both));
    shop.check_at_rest();
}

/// Before a new block comes what is more urgent: a strip that is ready, a texture that somebody looks at, a block that nobody else has a
/// hand for.
#[test]
fn what_goes_before_a_new_block() {
    let (source, shop, mut tools) = (FileFirst::new([640, 640], 0), Workshop::new(), Tools::new(&STOCK));
    let mut worker = Worker::new(&shop, &source, &Nobody, &mut tools);
    let mut in_hand: Vec<_> = std::iter::from_fn(|| next(&mut worker)).collect();
    let ready = || shop.board.signals.ready();
    while ready() == 0 {
        decode(&mut worker, in_hand.pop().expect("some strip is ready in the end"));
    }
    assert!(next(&mut worker).is_none() && ready() == 0);
    in_hand.into_iter().for_each(|block| decode(&mut worker, block));
    while worker.help() {}
    assert_eq!(source.counts().1, 1);

    let _others = [(); 2].map(|()| Counted::new(&shop.workers));
    let small = FileFirst::new([128, 100], 0);
    worker.open(small.file());
    let mut looked_at = source.file();
    looked_at.want.soon = true;
    worker.open(looked_at);
    let rush = || shop.board.signals.rush.load(Relaxed);
    assert_eq!((rush(), worker.has_own()), (1, true));
    let block = next(&mut worker).expect("one of the other texture");
    assert_eq!((rush(), source.counts().1), (0, 2));
    decode(&mut worker, block);
    worker.let_current_go();

    let Some(mut machines) = lanes() else { return };
    put_one_on_the_shelf(&mut worker, &mut machines);
    let block = next(&mut worker).expect("there are more");
    assert_eq!(shop.shelf.count(), 0);
    decode(&mut worker, block);
    worker.let_current_go();
}

/// Whoever looks for work gets the textures that only this worker knew, and some of the blocks that it has in its machine; and nobody else
/// does.
#[test]
fn others_get_their_share() {
    let (source, shop, mut tools) = (FileFirst::new([128, 100], 0), Workshop::new(), Tools::new(&STOCK));
    let mut worker = Worker::new(&shop, &source, &Nobody, &mut tools);
    assert!(worker.open_next(None, 0) == Next::Blocks && worker.has_own());
    let looks = Counted::new(&shop.looking);
    let block = next(&mut worker).expect("its first block");
    assert!(!worker.has_own() && shop.board.len() == 1 && worker.share());
    drop(looks);
    assert!(!worker.share());
    decode(&mut worker, block);
    worker.let_current_go();
}
