//! Memory that comes and goes: what is written there stays, the holes serve again, and what nobody needs goes back to the system.

use super::*;
use crate::witness::blocks::Dice;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Lands that nobody else takes from: the other tests run at the same time.
fn some_lands() -> &'static Lands {
    Box::leak(Box::new(Lands::new()))
}

/// Bytes that somebody has, and bytes that are there for whoever comes next.
fn counts(lands: &Lands) -> [usize; 2] {
    let all = lands.lock();
    let taken = |land: &Land| land.units - land.holes.iter().map(Range::len).sum::<usize>();
    let idle = |land: &Land| land.holes.iter().map(|hole| land.are_there.count(hole.clone())).sum::<usize>();
    assert_eq!(all.idle(), all.lands.iter().map(idle).sum::<usize>(), "it has lost count");
    let are_apart = |land: &Land| land.holes.windows(2).all(|two| two[0].end < two[1].start);
    assert!(
        all.lands
            .iter()
            .all(|land| are_apart(land) && !land.holes.iter().any(Range::is_empty)),
        "holes that touch"
    );
    [all.lands.iter().map(taken).sum::<usize>() * UNIT, all.idle() * UNIT]
}

/// Somebody has `taken` bytes, and `idle` ones are there for whoever comes next; or more, where the system takes no page back.
#[track_caller]
fn check(lands: &Lands, taken: usize, idle: usize) {
    let [now, left] = counts(lands);
    let is_right = if system::GIVES_BACK { left == idle } else { left >= idle };
    assert!(now == taken && is_right, "{now} and {left} for {taken} and {idle}");
}

/// The words of a field.
fn words(field: &mut Field) -> &mut [u64] {
    // SAFETY: the memory of the field, that is there and that nobody else has; every number is valid.
    unsafe { std::slice::from_raw_parts_mut(field.as_ptr().cast(), field.size() / 8) }
}

fn fill(field: &mut Field, first: u64) {
    for (word, value) in words(field).iter_mut().zip(first..) {
        *word = value
    }
}

fn holds(field: &mut Field, first: u64) -> bool {
    words(field).iter().copied().zip(first..).all(|(word, value)| word == value)
}

#[test]
fn what_is_written_stays_whatever_the_others_do() {
    let lands = some_lands();
    std::thread::scope(|scope| {
        for thread in 0..6 {
            scope.spawn(move || {
                let mut dice = Dice::new(thread);
                let mut held: Vec<(Field, u64)> = vec![];
                for n in 0..200 {
                    if held.len() > 8 || !held.is_empty() && dice.below(2) == 0 {
                        let (mut field, first) = held.swap_remove(dice.below(held.len()));
                        assert!(holds(&mut field, first), "somebody else wrote in it");
                    }
                    let size = 1 + dice.below(if n % 9 == 0 { 1 << 20 } else { 100 << 10 });
                    let is_zeros = dice.below(3) == 0;
                    let mut field = lands.field(size, is_zeros);
                    assert!(field.size() >= size && (field.as_ptr() as usize).is_multiple_of(4096));
                    assert!(!is_zeros || words(&mut field).iter().all(|&word| word == 0), "no zeros");
                    let first = (thread << 40) + (n << 20);
                    fill(&mut field, first);
                    held.push((field, first));
                    match n % 50 {
                        0 => lands.give_back(|| true),
                        25 => lands.give_back_unused(|| true),
                        _ => {}
                    }
                }
                for (field, first) in &mut held {
                    assert!(holds(field, *first), "somebody else wrote in it");
                }
            });
        }
    });
    assert_eq!(counts(lands)[0], 0);
    lands.give_back(|| true);
    check(lands, 0, 0);
}

#[test]
fn the_lowest_place_serves_again_and_holes_grow_together() {
    let lands = some_lands();
    let mut fields: Vec<Option<Field>> = (0..8).map(|_| Some(lands.field(5 * UNIT, false))).collect();
    let at: Vec<usize> = fields.iter().flatten().map(|field| field.as_ptr() as usize).collect();
    assert!(at.windows(2).all(|two| two[1] == two[0] + 5 * UNIT));
    // the second and the fourth, then the one between them: a hole of three
    for number in [1, 3, 2] {
        fields[number] = None
    }
    let large = lands.field(15 * UNIT, false);
    assert_eq!(large.as_ptr() as usize, at[1]);
    drop(large);
    let small = lands.field(1, false);
    assert_eq!((small.as_ptr() as usize, small.size()), (at[1], UNIT));
}

#[test]
fn a_very_large_one_comes_and_goes_alone() {
    let lands = some_lands();
    let _small = lands.field(1, false);
    let large = lands.field(system::LAND + 1, false);
    // SAFETY: its last byte.
    unsafe { large.as_ptr().add(large.size() - 1).write(7) }
    assert_eq!(lands.lock().lands.len(), 2);
    drop(large);
    assert_eq!(lands.lock().lands.len(), 1);
}

#[test]
fn at_rest_nothing_stays_but_what_somebody_has() {
    let lands = some_lands();
    let (mut low, mut high) = (lands.field(4 << 20, false), lands.field(4 << 20, false));
    fill(&mut low, 1);
    fill(&mut high, 2);
    drop(low);
    // nothing goes back when there is work again
    lands.give_back(|| false);
    assert_eq!(counts(lands)[0], 4 << 20);
    assert!(counts(lands)[1] >= 4 << 20);
    lands.give_back(|| true);
    check(lands, 4 << 20, 0);
    assert!(holds(&mut high, 2));
    // what comes back holds zeros, though it is not asked for: the pages are new
    let mut again = lands.field(4 << 20, false);
    assert!(!system::GIVES_BACK || words(&mut again).iter().all(|&word| word == 0));
    // and two lands of which nothing is taken: one stays, for the next arrival
    let whole = [0, 1].map(|_| lands.field(system::LAND - (64 << 10), false));
    drop((whole, again, high));
    assert!(lands.lock().lands.len() >= 3);
    lands.give_back(|| true);
    assert_eq!(lands.lock().lands.len(), 1);
}

/// Pages go while others are at work, but not those that have served since the last time; and what somebody has is not touched.
#[test]
fn what_nobody_has_needed_goes_back() {
    const FIELD: usize = 1 << 20;
    let lands = some_lands();
    let several = |count: usize| (0..count).map(|_| lands.field(FIELD, false)).collect::<Vec<_>>();
    let mut held = lands.field(FIELD, false);
    fill(&mut held, 5);
    drop(several(8));
    check(lands, FIELD, 8 * FIELD);
    // they have all served since then
    lands.give_back_unused(|| true);
    check(lands, FIELD, 8 * FIELD);
    // two of them serve again, one after the other and together
    for count in [1, 2, 1] {
        drop(several(count))
    }
    lands.give_back_unused(|| true);
    check(lands, FIELD, 2 * FIELD);
    drop(several(1));
    lands.give_back_unused(|| true);
    check(lands, FIELD, FIELD);
    lands.give_back_unused(|| true);
    check(lands, FIELD, 0);
    assert!(holds(&mut held, 5));
    // whoever takes some between two times has them
    let mut more = lands.field(3 * FIELD, false);
    fill(&mut more, 9);
    drop(several(1));
    for idle in [1, 0] {
        lands.give_back_unused(|| true);
        check(lands, 4 * FIELD, idle * FIELD);
    }
    assert!(holds(&mut more, 9));
    // and what comes back has just served
    drop(more);
    lands.give_back_unused(|| true);
    check(lands, FIELD, 3 * FIELD);
}

#[test]
fn values_live_and_go_with_their_owner() {
    static GONE: AtomicUsize = AtomicUsize::new(0);
    struct Large([u8; 5000], usize);
    impl Drop for Large {
        fn drop(&mut self) {
            GONE.fetch_add(self.1, Relaxed);
        }
    }
    // (more of them than there is room for: the fourth is in another field)
    let mut ground = Ground::new(Ground::room::<Large>(3));
    let mut all: Vec<Owned<Large>> = (1..=5).map(|n| ground.put(Large([n as u8; 5000], n))).collect();
    let at = |n: usize| (&raw const *all[n]).addr();
    assert!(at(2) == at(0) + Ground::room::<Large>(2) && at(3) != at(0) + Ground::room::<Large>(3));
    let number = ground.put(7_u64);
    drop(ground);
    all[1].0[7] = 9;
    for (n, large) in (1..).zip(&all) {
        assert_eq!(large.0[4999], n);
        assert!((&raw const **large as usize).is_multiple_of(128));
    }
    assert_eq!(*number, 7);
    drop(all.remove(1));
    assert_eq!(GONE.load(Relaxed), 2);
    std::thread::spawn(move || drop(all)).join().expect("nothing panics there");
    assert_eq!(GONE.load(Relaxed), 15);
}

#[test]
fn a_list_grows_and_keeps_what_was_pushed() {
    let mut list = List::<u32>::default();
    assert!(list.is_empty());
    for count in [3, 5000, 100, 70_000] {
        let had = list.len().min(count);
        list.fit(count);
        assert!(list.len() == count && list[..had].iter().all(|&value| value == 7));
        list.fill(7);
    }
    for most in [3, 900, 1100, 50_000] {
        let mut list = List::default();
        for value in 0..most {
            if value % 5 == 0 {
                list.extend_from_slice(&[value])
            } else {
                list.push(value)
            }
        }
        assert!(list.iter().copied().eq(0..most));
        // what it had, or zeros: values in any case
        list.clear();
        list.fit(2 * most as usize);
        assert!(list.iter().all(|&value| value < most));
    }
}

#[test]
#[should_panic(expected = "fewer values than addresses")]
fn a_list_does_not_promise_more_room_than_there_are_addresses() {
    let mut list = List::default();
    list.push(1_u8);
    list.reserve(usize::MAX);
}
