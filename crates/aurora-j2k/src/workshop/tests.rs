//! Textures of every kind, whole, cut and damaged, and all the ways to make them: whoever does it, in whatever order, gives the same bytes,
//! and nothing is ever forgotten.

mod crew;
mod late;
mod leaving;
mod orders_of_steps;
mod pictures;
mod records;
mod sources;

use super::board::Board;
use super::stock::lock;
use super::*;
use crate::bands::{Class, Layout};
use crate::encode::{self, TextureContent, encode};
use crate::picture::Mip;
use crate::witness::blocks::Dice;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// A picture of that size as `file` lays it out.
pub fn layout_of(width: usize, height: usize) -> Layout {
    let mut layout = Layout::default();
    let shape = &mut layout.shape;
    (shape.width, shape.height, shape.components, shape.levels) = (width, height, 3, 5);
    shape.steps = vec![1.0; 16];
    layout.arrange();
    layout
}

/// The file of a picture that has something in every band: slow waves, edges and noise. Its alpha, if it has one, is 0 or 255 for the most
/// part, or anything, or 255 everywhere.
pub fn file(seed: u64, [width, height]: [usize; 2], components: usize, is_lossless: bool) -> Vec<u8> {
    let mut dice = Dice::new(seed);
    let waves: Vec<[f64; 3]> = (0..components)
        .map(|_| [0.02, 0.02, 6.0].map(|most| most * dice.below(1000) as f64 / 1000.0))
        .collect();
    let has_alpha = components.is_multiple_of(2);
    let noise = 1 + dice.below(60);
    let alpha = dice.below(3);
    let mut pixels = Vec::with_capacity(width * height * components);
    for y in 0..height {
        for x in 0..width {
            for (component, [across, down, start]) in waves.iter().enumerate() {
                let wave = 127.0 + 90.0 * (across * x as f64 + down * y as f64 + start).sin();
                let edge = if (x / 37 + y / 29) % 5 == component { 60 } else { 0 };
                let value = (wave as usize + edge + dice.below(noise)).min(255);
                pixels.push(match (has_alpha && component == components - 1, alpha) {
                    (true, 0) => 255,
                    (true, 1) => {
                        if value > 130 {
                            255
                        } else {
                            0
                        }
                    }
                    _ => value as u8,
                });
            }
        }
    }
    let picture = encode::Picture {
        width,
        height,
        components,
        pixels: &pixels,
    };
    encode(&picture, is_lossless, TextureContent::Colour).expect("a picture that the encoder takes")
}

/// The same file in a rare style of blocks, that the fast path leaves to the general decoder: none looks at the stripe below any more.
/// (That is another picture, for it was not written that way.)
pub fn rare(file: &[u8]) -> Vec<u8> {
    let mut file = file.to_vec();
    let style = file.windows(2).position(|two| two == [0xFF, 0x52]).expect("a coding style") + 12;
    assert_eq!(file[style], 0);
    file[style] = 8;
    file
}

/// `file` with steps 16 times as large, and guard bits instead, so that its blocks have as many planes: the fast path takes it, and finds
/// in the middle that its samples go past what it can hold.
fn loud(mut file: Vec<u8>) -> Vec<u8> {
    let at = file.windows(2).position(|two| two == [0xFF, 0x5C]).expect("a quantiser") + 2;
    let end = at + usize::from(u16::from_be_bytes([file[at], file[at + 1]]));
    assert!(
        file[at + 2] & 31 == 2 && file[at + 2] >> 5 < 4,
        "a step for each band, and room for four guard bits more"
    );
    file[at + 2] += 4 << 5;
    for step in file[at + 3..end].as_chunks_mut::<2>().0 {
        step[0] -= 4 << 3;
    }
    file
}

/// A file of one colour.
pub fn plain_file([width, height]: [usize; 2], colour: &[u8], is_lossless: bool) -> Vec<u8> {
    let picture = encode::Picture {
        width,
        height,
        components: colour.len(),
        pixels: &colour.repeat(width * height),
    };
    encode(&picture, is_lossless, TextureContent::Data).expect("a picture that the encoder takes")
}

pub fn order(file: &[u8]) -> Order {
    Order::new(Arc::new(file.to_vec()), 0)
}

/// Everything that these tests ask for.
pub const ALL: Want = Want {
    bc7: true,
    cutoff: Some(128),
    small_flat: false,
    soon: false,
    record: true,
};

/// The record of a file that is halved so many times.
pub fn record_of(file: &[u8], discard: u32) -> Vec<u8> {
    let order = Order {
        want: ALL,
        discard,
        ..order(file)
    };
    let mut made = Workshop::new().one(order, &Nobody).expect("a good file");
    made.record().expect("a file for the fast path").into_vec()
}

impl Workshop {
    /// Blocks leave the lanes whenever they may, and whatever may have to wait for its turn does: every file for the general decoder, and
    /// pictures of more than 20,000 texels.
    pub fn restless() -> Workshop {
        let usual = Bounds { memory: 0, texels: 20_000 };
        Workshop {
            is_restless: true,
            ..Workshop::with(&STOCK, usual, Bounds::MOST)
        }
    }

    /// With another limit for the texels of a picture that nobody looks at.
    pub fn with_texels(texels: usize) -> Workshop {
        let usual = Bounds { texels, ..Bounds::USUAL };
        Workshop::with(&STOCK, usual, Bounds::MOST)
    }

    /// Once no worker is inside, nothing is left there.
    pub fn check_at_rest(&self) {
        let Board { signals, .. } = &self.board;
        let counters = [
            &self.opening,
            &self.workers,
            &self.on_small_cores,
            &self.looking,
            &self.in_lanes,
            &self.staying,
            &signals.rush,
        ];
        assert_eq!(
            counters.map(|counter| counter.load(Relaxed)),
            [0; 7],
            "workers of all kinds, and textures that somebody looks at"
        );
        assert_eq!(
            (self.board.len(), self.shelf.count(), signals.ready()),
            (0, 0, 0),
            "textures, blocks, pieces"
        );
        assert!(self.behind.len() == 0 && !self.behind.has_more(), "textures behind the others");
    }
}

/// All that comes out of a texture.
#[derive(Clone, PartialEq)]
struct Shown {
    pixels: Vec<u8>,
    packed: Option<Vec<u8>>,
    levels: Vec<Mip>,
    alpha: Class,
    has_alpha_channel: bool,
    discard: u32,
    is_complete: bool,
    one_colour: Option<[u8; 4]>,
    record: Option<Vec<u8>>,
}

impl Shown {
    fn of(mut made: Made) -> Shown {
        let record = made.record().map(Record::into_vec);
        assert!(made.record().is_none(), "a second record");
        let picture = made.picture();
        Shown {
            pixels: picture.pixels.to_vec(),
            packed: picture.packed.map(<[u8]>::to_vec),
            levels: picture.levels.to_vec(),
            alpha: picture.alpha,
            has_alpha_channel: picture.has_alpha_channel,
            discard: picture.discard,
            is_complete: picture.is_complete,
            one_colour: picture.one_colour,
            record,
        }
    }

    /// The picture alone, without its record.
    fn picture(&self) -> Shown {
        Shown {
            record: None,
            ..self.clone()
        }
    }
}

/// What differs between the two, for whoever reads why a test fails.
impl std::fmt::Debug for Shown {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let sum = |bytes: &[u8]| bytes.iter().fold(0u64, |sum, &byte| sum.rotate_left(5) ^ u64::from(byte));
        let of = |bytes: &Option<Vec<u8>>| bytes.as_ref().map(|bytes| (bytes.len(), sum(bytes)));
        let flags = (self.has_alpha_channel, self.discard, self.is_complete, self.one_colour);
        write!(
            f,
            "{:?}: pixels {:x}, {:?}, {flags:?}",
            self.levels[0],
            sum(&self.pixels),
            self.alpha
        )?;
        write!(f, ", BC7 {:?}, record {:?}", of(&self.packed), of(&self.record))
    }
}

/// What this gives in a workshop of its own. `None`: it is refused.
fn alone(order: &Order) -> Option<Shown> {
    let shop = Workshop::new();
    let made = shop.one(order.clone(), &Nobody);
    shop.check_at_rest();
    made.ok().map(Shown::of)
}

/// The same with everything that these tests ask for.
pub fn wanted(file: &[u8], discard: u32) -> Order {
    Order {
        want: ALL,
        discard,
        ..order(file)
    }
}

/// Gives these textures one after the other, and keeps what comes back.
struct Arrival<'o> {
    orders: &'o [Order],
    next: AtomicUsize,
    /// It has "nothing for now" now and then, though more is to come, and somebody looks at some of its textures.
    is_moody: bool,
    questions: AtomicUsize,
    made: Vec<Mutex<Option<Option<Shown>>>>,
    /// How many came back, twice the same one included. (An assertion in `over` would end in the worker, as a panic of the source does.)
    given: AtomicUsize,
    left: AtomicUsize,
}

impl<'o> Arrival<'o> {
    fn new(orders: &'o [Order]) -> Arrival<'o> {
        Arrival {
            orders,
            next: AtomicUsize::new(0),
            is_moody: false,
            questions: AtomicUsize::new(0),
            made: orders.iter().map(|_| Mutex::default()).collect(),
            given: AtomicUsize::new(0),
            left: AtomicUsize::new(orders.len()),
        }
    }

    fn moody(orders: &'o [Order]) -> Arrival<'o> {
        Arrival {
            is_moody: true,
            ..Arrival::new(orders)
        }
    }

    /// All of it by so many workers, that come back as long as something is missing. What they make is what is `expected`.
    fn check(self, shop: &Workshop, workers: usize, expected: &[Option<Shown>], who: &str) {
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| self.work_until_all_is_there(|| shop.work(&self, &Nobody)));
            }
        });
        self.brought_all(shop, expected, who);
    }

    fn work_until_all_is_there(&self, work: impl Fn()) {
        let begin = Instant::now();
        while self.left.load(Acquire) > 0 {
            work();
            std::thread::yield_now();
            assert!(begin.elapsed().as_secs() < 100, "a texture was forgotten");
        }
    }

    fn brought_all(self, shop: &Workshop, expected: &[Option<Shown>], who: &str) {
        shop.check_at_rest();
        assert_eq!(self.made.len(), expected.len());
        assert_eq!(self.given.into_inner(), expected.len(), "one came back twice {who}");
        for (number, (made, expected)) in self.made.into_iter().zip(expected).enumerate() {
            let made = made.into_inner().unwrap().expect("it came back");
            assert!(made == *expected, "texture {number} {who}: {made:?} instead of {expected:?}");
        }
    }
}

impl Source for Arrival<'_> {
    fn next(&self) -> Option<(u64, Order)> {
        if self.is_moody && self.questions.fetch_add(1, Relaxed) % 5 == 3 {
            return None;
        }
        let number = self.next.fetch_add(1, Relaxed);
        let mut order = self.orders.get(number)?.clone();
        order.want.soon |= self.is_moody && number % 3 == 1;
        Some((number as u64, order))
    }
    fn over(&self, key: u64, made: Result<Made, Error>) {
        let before = lock(&self.made[key as usize]).replace(made.ok().map(Shown::of));
        self.given.fetch_add(1, Relaxed);
        if before.is_none() {
            self.left.fetch_sub(1, AcqRel);
        }
    }
}
