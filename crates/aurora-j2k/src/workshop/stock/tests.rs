//! What a thread leaves serves for the next one, and what nobody needs goes back to the system.

use super::super::held::Held;
use super::*;
use crate::witness::blocks::Dice;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

/// One of its own for a test, which looks so often whether something waits.
fn stock(pause: Duration) -> &'static Stock {
    Box::leak(Box::new(Stock::new(pause)))
}

/// Hands, places, decoders and beginnings that wait there, and cells.
fn waiting(stock: &Stock) -> [usize; 5] {
    [
        lock(&stock.hands).len(),
        lock(&stock.sites).len(),
        lock(&stock.rare).len(),
        lock(&stock.beginnings).len(),
        lock(&stock.cells).count_free(),
    ]
}

#[test]
fn what_a_thread_had_in_hand_serves_for_the_next_one() {
    let stock = stock(Duration::from_secs(3600));
    let place = |hand: &mut Hand| std::ptr::from_mut(hand) as usize;
    let first = stock.with_hand(|hand| {
        hand.tools.cells.take();
        // a source that decodes, inside
        let other = stock.with_hand(place);
        assert_ne!(other, place(hand));
        place(hand)
    });
    assert_eq!(waiting(stock)[0], 2);
    let next = std::thread::spawn(move || stock.with_hand(place)).join().expect("it has left");
    assert_eq!(next, first, "the last one that was used");
    // its cells are for everybody again, and it is gone after a panic
    assert!(waiting(stock)[4] > 0);
    let panicked = catch_unwind(AssertUnwindSafe(|| stock.with_hand(|_| panic!("on purpose"))));
    assert!(panicked.is_err() && waiting(stock)[0] == 1);
    assert_eq!(stock.at_work.load(SeqCst), 0);
}

#[test]
fn a_place_comes_back_with_its_last_holder() {
    let stock = stock(Duration::from_secs(3600));
    let first = Held::new(stock);
    let other = first.clone();
    drop(first);
    assert_eq!(waiting(stock)[1], 0, "somebody has it");
    drop(other);
    assert_eq!(waiting(stock)[1], 1);
    let _next = Held::new(stock);
    assert_eq!(waiting(stock)[1], 0, "it serves again");
}

#[test]
fn there_is_room_for_so_many_places_only() {
    let stock = stock(Duration::from_secs(3600));
    for _ in 0..MOST_SITES + 3 {
        stock.put_site(Box::default());
    }
    assert_eq!(waiting(stock)[1], MOST_SITES);
}

/// Once a second, what has waited there the whole time goes, and what has served since stays.
#[test]
fn what_nobody_has_needed_goes_back() {
    let stock = stock(Duration::from_secs(3600));
    stock.with_hand(|_| {
        let sites: Vec<_> = (0..10).map(|_| stock.site()).collect();
        sites.into_iter().for_each(|site| stock.put_site(site));
        stock.with_rare(|_| ());
        stock.with_beginning(|_| ());
        stock.with_hand(|other| other.tools.cells.use_one());
        stock.give_back_unused();
        assert_eq!(waiting(stock), [1, 10, 1, 1, 64], "all of them have served");
        // three at a time, again and again
        for _ in 0..5 {
            let sites = [stock.site(), stock.site(), stock.site()];
            sites.into_iter().for_each(|site| stock.put_site(site));
        }
        stock.give_back_unused();
        assert_eq!(waiting(stock), [0, 3, 0, 0, 0]);
        stock.give_back_unused();
        assert_eq!(waiting(stock), [0; 5]);
    });
}

/// The one who sees to it looks while others are at work too.
#[test]
fn what_nobody_needs_goes_while_others_work() {
    let stock = stock(Duration::from_millis(2));
    stock.with_hand(|_| ());
    stock.with_hand(|_| {
        stock.put_site(stock.site());
        until_nothing_waits(stock);
    });
}

fn until_nothing_waits(stock: &Stock) {
    let begin = Instant::now();
    while waiting(stock) != [0; 5] {
        assert!(begin.elapsed().as_secs() < 100, "{:?} are left", waiting(stock));
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn until_the_keeper_is_gone(stock: &Stock) {
    let begin = Instant::now();
    while stock.has_keeper.load(SeqCst) {
        assert!(begin.elapsed().as_secs() < 100, "it stays");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Once nobody works any more, all goes, and so does the one who sees to it, until somebody comes again.
#[test]
fn nothing_is_kept_at_rest() {
    let stock = stock(Duration::from_millis(2));
    for _ in 0..3 {
        let kept = stock.with_hand(|hand| {
            hand.tools.cells.use_one();
            stock.with_rare(|_| ());
            stock.with_beginning(|_| ());
            stock.put_site(stock.site());
            stock.site()
        });
        until_nothing_waits(stock);
        until_the_keeper_is_gone(stock);
        // a texture that somebody has kept until now
        stock.put_site(kept);
        until_nothing_waits(stock);
        until_the_keeper_is_gone(stock);
    }
}

/// Nor does what somebody leaves there while the keeper is about to go, once it has looked for the last time.
#[test]
fn whoever_comes_at_the_last_moment_is_seen() {
    let stock = stock(Duration::from_millis(2));
    lock(&stock.hands).put(Box::new(Hand::new(stock)));
    // a keeper that finds nobody at work: everything is to go. It has to wait for the beginnings, once it has taken the hands
    let beginnings = lock(&stock.beginnings);
    stock.has_keeper.store(true, SeqCst);
    std::thread::spawn(|| stock.keep());
    let begin = Instant::now();
    while lock(&stock.hands).len() > 0 {
        assert!(begin.elapsed().as_secs() < 100, "it does not come");
        std::thread::sleep(Duration::from_millis(1));
    }
    stock.with_hand(|_| ());
    drop(beginnings);
    until_nothing_waits(stock);
    until_the_keeper_is_gone(stock);
}

/// Whoever leaves just when the keeper does leaves nothing behind.
#[test]
fn nobody_leaves_unseen() {
    let stock = stock(Duration::from_micros(100));
    let mut dice = Dice::new(3);
    for _ in 0..40 {
        for _ in 0..8 {
            stock.with_hand(|_| ());
            std::thread::sleep(Duration::from_micros(dice.below(900) as u64));
        }
        until_nothing_waits(stock);
    }
}
