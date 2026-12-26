//! What a source may do: decode, keep what it gets, panic; and what is left once all is over.

use super::crew::Crew;
use super::*;

/// Gives the same file again and again. It panics now and then, and decodes a texture whenever one is over.
struct Odd<'a> {
    order: &'a Order,
    textures: usize,
    next: AtomicUsize,
    over: AtomicUsize,
    kept: Mutex<Vec<Made>>,
    half: Option<Shown>,
}

impl Source for Odd<'_> {
    fn next(&self) -> Option<(u64, Order)> {
        let number = self.next.fetch_add(1, Relaxed);
        assert!(number != 7, "on purpose, in `next`");
        (number < self.textures).then(|| (number as u64, self.order.clone()))
    }
    fn over(&self, key: u64, made: Result<Made, Error>) {
        self.over.fetch_add(1, AcqRel);
        let order = Order {
            discard: 1,
            ..self.order.clone()
        };
        assert!(alone(&order) == self.half);
        assert!(key % 9 != 4, "on purpose, in `over`");
        lock(&self.kept).push(made.expect("a good file"));
    }
    fn leaves(&self) -> bool {
        assert!(self.next.load(Relaxed) != 9, "on purpose, in `leaves`");
        false
    }
    fn slow(&self) -> bool {
        assert!(self.next.load(Relaxed) != 11, "on purpose, in `slow`");
        false
    }
}

/// The workers go on as before, and the pictures stay as they are for as long as somebody keeps them.
#[test]
fn a_source_that_panics() {
    let order = wanted(&file(5, [300, 280], 3, false), 0);
    let half = Order {
        discard: 1,
        ..order.clone()
    };
    let odd = Odd {
        order: &order,
        textures: 30,
        next: AtomicUsize::new(0),
        over: AtomicUsize::new(0),
        kept: Mutex::default(),
        half: alone(&half),
    };
    let shop = Workshop::new();
    Crew::around(
        3,
        |crew| shop.work(&odd, crew),
        |crew| {
            let begin = Instant::now();
            while odd.over.load(Acquire) < 29 {
                crew.invite(3);
                std::thread::yield_now();
                assert!(begin.elapsed().as_secs() < 100, "a texture was forgotten");
            }
        },
    );
    shop.check_at_rest();
    let usual = alone(&order);
    let kept = odd.kept.into_inner().unwrap();
    assert_eq!(kept.len(), 29 - 3);
    assert!(kept.into_iter().all(|made| Some(Shown::of(made)) == usual));
}

/// A machine panics with blocks in it, here because of who might come and help: the textures that they are of are made again, by the
/// general decoder.
#[test]
fn a_machine_that_panics() {
    struct Odd<'a> {
        shop: &'a Workshop,
        questions: AtomicUsize,
    }
    impl Crowd for Odd<'_> {
        fn idle(&self) -> usize {
            let is_in_machine = self.shop.in_lanes.load(Relaxed) > 0;
            assert!(!is_in_machine || self.questions.fetch_add(1, Relaxed) != 9, "on purpose, in `idle`");
            0
        }
        fn invite(&self, _count: usize) {}
    }
    let orders: Vec<Order> = (0..3).map(|seed| wanted(&file(seed, [512, 400], 3, true), 0)).collect();
    let shop = Workshop::new();
    let crowd = Odd {
        shop: &shop,
        questions: AtomicUsize::new(0),
    };
    let arrival = Arrival::new(&orders);
    shop.work(&arrival, &crowd);
    shop.check_at_rest();
    assert_eq!(arrival.given.load(Relaxed), 3, "each of them once");
    let mut made_again = 0;
    for (made, order) in arrival.made.into_iter().zip(&orders) {
        let (made, usual) = (made.into_inner().unwrap().flatten(), alone(order));
        // (whatever is made that way leaves no record)
        made_again += usize::from(made != usual);
        assert_eq!(made.map(|made| made.picture()), usual.map(|usual| usual.picture()));
    }
    assert!(crowd.questions.into_inner() < 10 || made_again > 0);
}

/// The bytes of a file and of a record are free again once the picture is dropped, or once the texture is refused.
#[test]
fn bytes_come_back() {
    let bytes = [file(3, [200, 200], 3, false), record_of(&file(3, [200, 200], 3, false), 1)].map(Arc::new);
    let [file, record] = bytes.clone();
    let order = Order {
        want: ALL,
        ..Order::new(file.clone(), 0)
    };
    let order = order.after_part(record, file.len());
    let shop = Workshop::new();
    let made = shop.one(order.clone(), &Nobody).expect("a good file");
    drop((order, file));
    assert_eq!(bytes.each_ref().map(Arc::strong_count), [2; 2], "the picture has them");
    drop(made);
    assert_eq!(bytes.each_ref().map(Arc::strong_count), [1; 2]);
    // one that is refused
    let part = Arc::new(bytes[0][..70].to_vec());
    assert!(shop.one(Order::new(part.clone(), 0), &Nobody).is_err());
    assert_eq!(Arc::strong_count(&part), 1);
}

/// A file that takes too much memory even alone is refused once, whoever asks, and the next one has its turn.
#[test]
fn what_takes_too_much_is_refused_once() {
    let orders = vec![wanted(&rare(&file(1, [128, 100], 3, false)), 0); 5];
    let none = Bounds {
        memory: 0,
        ..Bounds::USUAL
    };
    let shop = Workshop::with(&STOCK, none, none);
    assert!(matches!(shop.one(orders[0].clone(), &Nobody), Err(Error::TooLarge)));
    for workers in [1, 3] {
        Arrival::new(&orders).check(&shop, workers, &[const { None }; 5], "that takes too much");
    }
}
