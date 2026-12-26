//! Workers that are asked for elsewhere, at any time and however short: they are gone soon, and nothing that only they knew is lost. And
//! blocks and textures that pass from one worker to another.

use super::crew::Crew;
use super::*;
use std::ops::Range;

/// Gives the same small texture so many times. The worker is asked for elsewhere whenever the number of its question is in one of `away`.
struct Restive {
    order: Order,
    left: AtomicUsize,
    over: AtomicUsize,
    questions: AtomicUsize,
    away: [Range<usize>; 2],
}

impl Restive {
    fn new(order: &Order, textures: usize, away: [Range<usize>; 2]) -> Restive {
        Restive {
            order: order.clone(),
            left: AtomicUsize::new(textures),
            over: AtomicUsize::new(0),
            questions: AtomicUsize::new(0),
            away,
        }
    }

    /// Nobody asks for this one.
    fn calm(order: &Order, textures: usize) -> Restive {
        Restive::new(order, textures, [0..0, 0..0])
    }
}

impl Source for Restive {
    fn next(&self) -> Option<(u64, Order)> {
        let left = self.left.try_update(Relaxed, Relaxed, |left| left.checked_sub(1)).ok()?;
        Some((left as u64, self.order.clone()))
    }
    fn over(&self, _key: u64, made: Result<Made, Error>) {
        assert!(made.is_ok());
        self.over.fetch_add(1, Relaxed);
    }
    fn leaves(&self) -> bool {
        let question = self.questions.fetch_add(1, Relaxed);
        self.away.iter().any(|away| away.contains(&question))
    }
}

/// A worker that opens three textures like this one is asked for elsewhere twice: first at `firsts` of its questions, spread over all those
/// that it asks, then a little later. Somebody else stays, and ends what it leaves.
fn asked_for_at_any_time(order: &Order, firsts: usize, shop: fn() -> Workshop) {
    // (counted with somebody else there, as below: one who is alone is hardly ever asked)
    let (calm, calm_shop) = (Restive::calm(order, 3), shop());
    let other = Stay::new(&calm_shop.staying);
    calm_shop.work(&calm, &Nobody);
    drop(other);
    let questions = calm.questions.into_inner();
    let mut lost = vec![];
    for first in (0..questions).step_by(questions.div_ceil(firsts)) {
        for gap in [1, 2, 4, 9] {
            for length in [1, 40] {
                let shop = shop();
                let leaves = Restive::new(order, 3, [first..first + 1, first + gap..first + gap + length]);
                let other = Stay::new(&shop.staying);
                shop.work(&leaves, &Nobody);
                drop(other);
                let next = Restive::calm(order, 0);
                shop.work(&next, &Nobody);
                shop.check_at_rest();
                let opened = 3 - leaves.left.into_inner();
                if opened != leaves.over.into_inner() + next.over.into_inner() {
                    lost.push((first, gap, length));
                }
            }
        }
    }
    assert!(
        lost.is_empty(),
        "{} times a texture was lost: {:?}",
        lost.len(),
        &lost[..lost.len().min(5)]
    );
}

/// (One that was asked for while its machine looked for a block did nothing in that turn, saw nothing on the board, and left with its own
/// textures.)
#[test]
fn whoever_is_asked_for_elsewhere_forgets_nothing() {
    let file = file(1, [64, 50], 3, false);
    asked_for_at_any_time(&order(&file), 60, Workshop::new);
}

/// Nor do they forget what comes after all the others, for the general decoder and for the fast path. (The general decoder starts afresh
/// for a file that asks for more than usual, which takes far longer than these pictures.)
#[test]
fn nor_what_comes_after_all_the_others() {
    let file = file(1, [64, 50], 3, false);
    asked_for_at_any_time(&order(&rare(&file)), 6, || Workshop::with_texels(3000));
    asked_for_at_any_time(&order(&file), 60, || Workshop::with_texels(3000));
}

/// What one worker sees of a source: it may be asked for elsewhere.
struct Employed<'a> {
    of: &'a Arrival<'a>,
    leaves: AtomicBool,
}

impl Source for Employed<'_> {
    fn next(&self) -> Option<(u64, Order)> {
        self.of.next()
    }
    fn over(&self, key: u64, made: Result<Made, Error>) {
        self.of.over(key, made)
    }
    fn leaves(&self) -> bool {
        self.leaves.load(Relaxed)
    }
}

/// Workers leave and come back at any time, and no texture is lost, nor anything left of one, not even of those that have to be made again;
/// with blocks that change hands when it pays, then whenever they may.
#[test]
fn some_are_asked_for_elsewhere() {
    let sizes = [[600, 320], [64, 64], [256, 256], [260, 400], [128, 40]];
    let mut orders = vec![];
    for number in 0..10 {
        let file = file(number as u64 % 6, sizes[number % 5], 3 + number % 2, number % 7 == 0);
        orders.push(wanted(&file, (number % 3 / 2) as u32));
    }
    for seed in [1, 2] {
        orders.insert(5 * seed, wanted(&loud(file(seed as u64, [300, 260], 2 + seed, false)), 0));
    }
    let expected: Vec<Option<Shown>> = orders.iter().map(alone).collect();
    assert!(
        expected.iter().flatten().filter(|shown| shown.record.is_none()).count() >= 2,
        "none is made again"
    );
    let dice = Mutex::new(Dice::new(5));
    for round in 0..15 {
        let count = 1 + round % 5;
        let arrival = if round % 5 == 3 {
            Arrival::moody(&orders)
        } else {
            Arrival::new(&orders)
        };
        let shop = if round % 2 == 1 { Workshop::restless() } else { Workshop::new() };
        let employed: Vec<Employed> = (0..count)
            .map(|_| Employed {
                of: &arrival,
                leaves: AtomicBool::new(false),
            })
            .collect();
        std::thread::scope(|scope| {
            for one in &employed {
                scope.spawn(|| arrival.work_until_all_is_there(|| shop.work(one, &Nobody)));
            }
            arrival.work_until_all_is_there(|| {
                let mut dice = lock(&dice);
                for one in &employed {
                    one.leaves.store(dice.one_in(3), Relaxed);
                }
                (0..dice.below(400)).for_each(|_| std::hint::spin_loop());
            });
        });
        arrival.brought_all(&shop, &expected, "from workers that leave");
    }
}

/// One that is alone ends what it has opened, and opens nothing more.
#[test]
fn the_last_one_ends_what_is_open() {
    struct Tired<'a>(&'a Arrival<'a>);
    impl Source for Tired<'_> {
        fn next(&self) -> Option<(u64, Order)> {
            self.0.next()
        }
        fn over(&self, key: u64, made: Result<Made, Error>) {
            self.0.over(key, made)
        }
        fn leaves(&self) -> bool {
            self.0.next.load(Relaxed) >= 5
        }
    }
    let orders: Vec<Order> = (0..9)
        .map(|seed| wanted(&file(seed, [64 << (seed % 3), 200], 3, false), 0))
        .collect();
    let (arrival, shop) = (Arrival::new(&orders), Workshop::new());
    shop.work(&Tired(&arrival), &Nobody);
    let counts = [&arrival.next, &arrival.given, &arrival.left].map(|count| count.load(Relaxed));
    assert_eq!(counts, [5, 5, 4]);
    shop.check_at_rest();
}

/// Those who come when they are called take part, and go: the board is empty in the end, whoever ends the last piece.
#[test]
fn whoever_waits_for_one_texture_is_helped() {
    let one = wanted(&file(2, [512, 640], 4, false), 0);
    let usual = alone(&one);
    let shop = Workshop::new();
    Crew::around(
        3,
        |crew| shop.work(&Nobody, crew),
        |crew| {
            for _ in 0..20 {
                assert!(shop.one(one.clone(), crew).ok().map(Shown::of) == usual);
            }
        },
    );
    shop.check_at_rest();
}
