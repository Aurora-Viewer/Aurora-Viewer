//! What comes after all the others: files that take more memory than others may at the same time, and pictures far larger than the rest
//! that nobody looks at.

use super::*;

/// Another way to give textures: each is what `plan` says, by the number of the question and by those that are over, in order.
struct Planned<F> {
    plan: F,
    asked: AtomicUsize,
    over: Mutex<Vec<u64>>,
}

impl<F: Fn(usize, &[u64]) -> Option<Order> + Sync> Planned<F> {
    fn new(plan: F) -> Self {
        Planned {
            plan,
            asked: AtomicUsize::new(0),
            over: Mutex::default(),
        }
    }
}

impl<F: Fn(usize, &[u64]) -> Option<Order> + Sync> Source for Planned<F> {
    fn next(&self) -> Option<(u64, Order)> {
        let number = self.asked.fetch_add(1, Relaxed);
        let order = (self.plan)(number, &lock(&self.over))?;
        Some((number as u64, order))
    }
    fn over(&self, key: u64, made: Result<Made, Error>) {
        assert!(made.is_ok());
        lock(&self.over).push(key)
    }
}

/// A picture far larger than the others comes after all of them, whoever makes it, unless somebody looks at it.
#[test]
fn one_far_larger_than_the_others_is_the_last() {
    // (a record: it is made as soon as it is opened)
    let small = order(&record_of(&file(1, [128, 100], 3, false), 0));
    let large = file(2, [320, 320], 3, false);
    for (what, bytes) in [
        ("a file", large.clone()),
        ("one for the general decoder", rare(&large)),
        ("a record", record_of(&large, 0)),
    ] {
        for (is_soon, workers) in [(false, 1), (false, 3), (true, 1)] {
            let mut large = order(&bytes);
            large.want.soon = is_soon;
            let source = Planned::new(|number, _| match number {
                0 => Some(large.clone()),
                1..=40 => Some(small.clone()),
                _ => None,
            });
            let shop = Workshop::with_texels(50_000);
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| {
                        while lock(&source.over).len() <= 40 {
                            shop.work(&source, &Nobody);
                        }
                    });
                }
            });
            let before = lock(&source.over).iter().position(|&key| key == 0).expect("it is over");
            // (a worker in search of blocks for its lanes lets others pass for a moment: `SPARE`)
            assert!(
                if is_soon { before < 15 } else { before + workers > 40 },
                "{what}, looked at: {is_soon}: {before} before it"
            );
            shop.check_at_rest();
        }
    }
}

/// Whoever waits for one has it at once, by the fast path: only that one leaves a record.
#[test]
fn a_caller_waits_for_nobody_else() {
    let large = Order {
        want: ALL,
        ..order(&file(2, [320, 320], 3, false))
    };
    let made = Workshop::with_texels(50_000).one(large, &Nobody);
    assert!(made.expect("a good file").record().is_some());
}

/// Whatever comes once it is begun passes before it.
#[test]
fn others_pass_in_the_middle_of_a_far_larger_one() {
    let small = order(&file(1, [128, 100], 3, false));
    let large = file(2, [320, 320], 3, false);
    for bytes in [rare(&large), large] {
        let large = order(&bytes);
        let source = Planned::new(|number, _| match number {
            0 => Some(large.clone()),
            12..15 => Some(small.clone()),
            _ => None,
        });
        let shop = Workshop::with_texels(50_000);
        shop.work(&source, &Nobody);
        let over = source.over.into_inner().unwrap();
        assert!(over.len() == 4 && over[3] == 0, "{over:?}");
        shop.check_at_rest();
    }
}

/// The strips of the others go before it as well: whoever finds one that is ready makes it first.
#[test]
fn a_far_larger_one_goes_after_the_strips_of_the_others() {
    /// Somebody could come, and never does.
    struct Away;
    impl Crowd for Away {
        fn idle(&self) -> usize {
            1
        }
        fn invite(&self, _count: usize) {}
    }
    /// Gives these, and wants its worker elsewhere as soon as they are given. It notes which are over, and whether the far larger one was
    /// begun.
    struct Leaves<'a> {
        shop: &'a Workshop,
        left: Mutex<Vec<(u64, Order)>>,
        over: &'a Mutex<Vec<(u64, bool)>>,
    }
    impl Source for Leaves<'_> {
        fn next(&self) -> Option<(u64, Order)> {
            lock(&self.left).pop()
        }
        fn over(&self, key: u64, made: Result<Made, Error>) {
            assert!(made.is_ok());
            lock(self.over).push((key, self.shop.behind.has_begun()));
        }
        fn leaves(&self) -> bool {
            lock(&self.left).is_empty()
        }
    }
    let large = order(&file(3, [640, 640], 3, false));
    let small = order(&record_of(&file(2, [320, 320], 3, false), 0));
    let (shop, over) = (Workshop::with_texels(150_000), Mutex::default());
    let work = |orders| {
        let source = Leaves {
            shop: &shop,
            left: Mutex::new(orders),
            over: &over,
        };
        shop.work(&source, &Away)
    };
    let other = Stay::new(&shop.staying);
    work(vec![(1, small.clone()), (0, large)]);
    work(vec![(2, small)]);
    drop(other);
    // (without lanes a worker makes the strips that are there before it opens a texture: the first small one is over then)
    assert!(
        shop.board.signals.ready() > 1 && shop.behind.has_more(),
        "it has not left in the middle"
    );
    work(vec![]);
    assert_eq!(over.into_inner().unwrap(), [(1, false), (2, false), (0, true)]);
    shop.check_at_rest();
}
