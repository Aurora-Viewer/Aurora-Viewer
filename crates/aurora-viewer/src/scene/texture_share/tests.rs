//! No clock runs here: every instant is given.

use super::*;
use aurora_render::texture_costs::{NVIDIA, TEXELS};

const MB: u64 = 1 << 20;

fn secs(n: f32) -> Duration {
    Duration::from_secs_f32(n)
}

/// The viewer's own rule (textures.rs `discard_for`).
fn rule(side: u32, px: f32) -> u8 {
    (side as f32 / px.max(8.0)).log2().floor().clamp(0.0, 5.0) as u8
}

/// A square BC7 texture in view, nothing of it on the card.
fn square(side: u32, px: f32) -> Look {
    Look {
        width: side,
        height: side,
        levels: 5,
        bc7: true,
        costs: &TEXELS,
        wish: rule(side, px),
        seen: px,
        away: 0.0,
        gone: Duration::ZERO,
        held: None,
        coming: None,
        floor: None,
        kept: false,
        bake: false,
        own: 0,
        shows: None,
    }
}

/// Numbers that look drawn, the same at each run.
struct Draw(u64);

impl Draw {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) % n
    }

    /// Between two sizes, as many under their middle one as over it.
    fn px(&mut self, from: f32, to: f32) -> f32 {
        from * (to / from).powf(self.below(1 << 16) as f32 / 65536.0)
    }

    fn look(&mut self) -> Look {
        let side = 64 << self.below(6);
        Look {
            bc7: self.below(4) > 0,
            height: side >> self.below(2),
            own: self.below(1 << 32) as u32,
            ..square(side, self.px(10.0, 1200.0))
        }
    }
}

fn bytes(look: &Look) -> u64 {
    look.held.map_or(0, |held| look.chain(held))
}

/// A card that does at once what it is asked.
struct Card {
    share: Share,
    now: Instant,
    target: u64,
    looks: Vec<Look>,
    refused: u64,
    least: f32,
    loads: usize,
    lowered: usize,
}

impl Card {
    fn new(target: u64, looks: Vec<Look>) -> Self {
        Self {
            share: Share::default(),
            now: Instant::now(),
            target,
            looks,
            refused: 0,
            least: 1.0,
            loads: 0,
            lowered: 0,
        }
    }

    fn live(&self) -> u64 {
        self.looks.iter().map(bytes).sum()
    }

    fn read(&mut self) -> bool {
        let live = self.live();
        self.share.read(
            self.now,
            Room {
                target: self.target,
                pages: live / 9 * 10,
                live,
                refused: self.refused,
                least: self.least,
            },
        )
    }

    /// A pass, half a second after the last one.
    fn pass(&mut self) -> bool {
        self.now += secs(0.5);
        self.read();
        let release = self.share.settle(self.now, &self.looks);
        let mut lowers: Vec<(f32, usize, u8)> = Vec::new();
        for (n, look) in self.looks.iter().enumerate() {
            lowers.extend(self.share.lowers(look).map(|(keep, turn)| (turn, n, keep)));
        }
        lowers.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut left = self.share.to_lower();
        for (_, n, keep) in lowers {
            if left == 0 {
                break;
            }
            let before = bytes(&self.looks[n]);
            self.looks[n].held = Some(keep);
            left = left.saturating_sub(before - bytes(&self.looks[n]));
            self.lowered += 1;
        }
        for look in &mut self.looks {
            let level = self.share.level(look);
            if look.held.is_none_or(|held| level < held) && self.share.starts(look.held.is_none(), look.chain(level) - bytes(look)) {
                look.held = Some(level);
                self.loads += 1;
            }
        }
        release
    }

    fn passes(&mut self, n: usize) {
        for _ in 0..n {
            self.pass();
        }
    }

    fn levels(&self) -> Vec<u8> {
        self.looks.iter().map(|look| look.held.unwrap()).collect()
    }
}

/// What the levels show: each doubles the detail of the pixels that its texture covers, up to its wish.
fn shows(looks: &[Look], level: impl Fn(usize) -> u8) -> f64 {
    let of = |(n, look): (usize, &Look)| f64::from(look.seen).powi(2) * f64::from(5 - level(n).max(look.wish));
    looks.iter().enumerate().map(of).sum()
}

/// What the screen misses: octaves of detail, over the pixels that miss them.
fn lost(looks: &[Look], level: impl Fn(usize) -> u8) -> f64 {
    let of = |(n, look): (usize, &Look)| {
        let full = look.width.max(look.height) as f32;
        f64::from(look.seen).powi(2) * f64::from((look.seen / full).log2() + f32::from(level(n))).max(0.0)
    };
    looks.iter().enumerate().map(of).sum()
}

#[test]
fn with_room_for_everything_nothing_changes() {
    let mut draw = Draw(7);
    let looks: Vec<Look> = (0..1500).map(|_| draw.look()).collect();
    let mut card = Card::new(20 << 30, looks);
    for pass in 0..100 {
        for n in 0..card.looks.len() {
            // (they grow, shrink, leave the view and come back)
            let look = &mut card.looks[n];
            if draw.below(20) == 0 {
                let px = draw.px(10.0, 1200.0);
                (look.seen, look.wish, look.gone) = (px, rule(look.width, px), Duration::ZERO);
            } else if draw.below(20) == 0 {
                (look.wish, look.gone) = (5, secs(pass as f32));
            }
        }
        let before = card.looks.clone();
        assert!(!card.pass());
        for (look, before) in card.looks.iter().zip(before) {
            assert_eq!(card.share.level(look), look.wish);
            assert_eq!(card.share.lowers(look), None);
            // (nothing loaded is lowered, nothing wanted waits)
            assert_eq!(look.held.unwrap(), before.held.map_or(look.wish, |held| held.min(look.wish)));
        }
        assert!(!card.share.short() && !card.read());
        assert_eq!((card.share.to_lower(), card.share.step(), card.share.divider()), (0, 0, 1.0));
    }
    assert_eq!(card.lowered, 0);
}

#[test]
fn no_other_use_of_the_same_bytes_shows_more() {
    let mut draw = Draw(11);
    let mut cut = 0;
    for n in 0..60 {
        let costs = if n % 2 == 0 { &*TEXELS } else { &*NVIDIA };
        let looks: Vec<Look> = (0..5)
            .map(|_| Look {
                own: 0,
                costs,
                ..draw.look()
            })
            .collect();
        let all: u64 = looks.iter().map(|look| look.chain(look.wish)).sum();
        let mut share = Share::default();
        let now = Instant::now();
        let target = all / 10 * (1 + draw.below(9));
        share.read(now, Room { target, ..share.room });
        share.settle(now, &looks);
        let own: Vec<u8> = looks.iter().map(|look| share.level(look)).collect();
        let cost = |level: &dyn Fn(usize) -> u8| -> u64 { looks.iter().enumerate().map(|(n, look)| look.chain(level(n))).sum() };
        let (took, best) = (cost(&|n| own[n]), shows(&looks, |n| own[n]));
        cut += usize::from(took < all);
        // (nothing goes under the coarsest levels)
        assert!(took <= share.budget(GOAL) / 100 * 97 || own.iter().all(|level| *level == 5));
        for n in 0..6usize.pow(5) {
            let other = |k: usize| (n / 6usize.pow(k as u32) % 6) as u8;
            if cost(&other) <= took {
                assert!(
                    shows(&looks, other) <= best * 1.0001,
                    "{own:?} shows {best}, {n} more with the same {took} bytes"
                );
            }
        }
    }
    assert!(cut > 50);
}

#[test]
fn the_room_is_filled_and_no_more() {
    let mut draw = Draw(3);
    let mut looks: Vec<Look> = (0..2000).map(|_| draw.look()).collect();
    for part in [2, 3, 5, 10, 30, 2, 4, 20] {
        if part == 30 {
            looks.iter_mut().for_each(|look| look.costs = &NVIDIA);
        }
        let all: u64 = looks.iter().map(|look| look.chain(look.wish)).sum();
        let mut card = Card::new(all / part, looks.clone());
        card.passes(30);
        let used = card.live() as f64 / (card.target as f64 * 0.95 * 0.9);
        assert!((0.93..=1.0).contains(&used), "1/{part}: {used}");
        // the same cut for all: nothing over it is missing
        for look in &card.looks {
            assert_eq!(look.held.unwrap(), card.share.level(look));
        }
    }
}

#[test]
fn a_still_view_moves_nothing() {
    let mut draw = Draw(5);
    let looks: Vec<Look> = (0..2000).map(|_| draw.look()).collect();
    let all: u64 = looks.iter().map(|look| look.chain(look.wish)).sum();
    let mut card = Card::new(all / 3, looks);
    card.passes(20);
    (card.loads, card.lowered) = (0, 0);
    card.passes(150);
    assert_eq!((card.loads, card.lowered), (0, 0));
}

#[test]
fn a_view_that_sways_moves_little() {
    let mut draw = Draw(6);
    let looks: Vec<Look> = (0..2000).map(|_| draw.look()).collect();
    let all: u64 = looks.iter().map(|look| look.chain(look.wish)).sum();
    let mut card = Card::new(all / 3, looks.clone());
    let sway = |card: &mut Card, by: f32| {
        for (n, (look, still)) in card.looks.iter_mut().zip(&looks).enumerate() {
            look.seen = still.seen * if n % 2 == 0 { by } else { 1.0 / by };
            look.wish = rule(look.width, look.seen);
        }
        card.pass();
    };
    for _ in 0..10 {
        sway(&mut card, 1.12);
        sway(&mut card, 0.88);
    }
    (card.loads, card.lowered) = (0, 0);
    for _ in 0..50 {
        sway(&mut card, 1.12);
        sway(&mut card, 0.88);
    }
    assert!(card.loads + card.lowered < 40, "{} loads, {} lowered", card.loads, card.lowered);
}

#[test]
fn sharper_than_all_sizes_divided_by_one_number() {
    let mut draw = Draw(9);
    let looks: Vec<Look> = (0..2000).map(|_| draw.look()).collect();
    let all: u64 = looks.iter().map(|look| look.chain(look.wish)).sum();
    for part in [2, 3, 5, 10] {
        let mut card = Card::new(all / part, looks.clone());
        card.passes(20);
        // the number that leaves the textures no less room than they take here
        let divided = |by: f32| move |look: &Look| rule(look.width, look.seen / by);
        let takes = |by: f32| looks.iter().map(|look| look.chain(divided(by)(look))).sum::<u64>();
        let (mut low, mut high) = (1.0, 64.0);
        for _ in 0..30 {
            let by = (low + high) / 2.0;
            if takes(by) >= card.live() { low = by } else { high = by }
        }
        let (own, one) = (
            lost(&looks, |n| card.looks[n].held.unwrap()),
            lost(&looks, |n| divided(low)(&looks[n])),
        );
        println!("1/{part}: {own} for {one} divided by {low}: {}", own / one);
        assert!(own < one);
    }
}

#[test]
fn detail_past_the_pixels_goes_first() {
    // (textures near the camera are asked one level finer than a texel for each pixel)
    let mut draw = Draw(13);
    let looks: Vec<Look> = (0..1500)
        .map(|_| {
            let look = Look {
                own: 0,
                bc7: true,
                ..draw.look()
            };
            Look {
                height: look.width,
                wish: look.wish.saturating_sub(1),
                ..look
            }
        })
        .collect();
    let plain = |look: &Look| look.chain(rule(look.width, look.seen));
    let needed: u64 = looks.iter().map(plain).sum();
    let mut card = Card::new((needed as f64 / 0.95 / 0.9 * 1.2) as u64, looks);
    card.passes(20);
    let finer = card
        .looks
        .iter()
        .filter(|look| look.held < Some(rule(look.width, look.seen)))
        .count();
    assert!((100..1400).contains(&finer), "{finer}");
    for look in &card.looks {
        // (half a level: what sharpens little goes with it)
        assert!(look.held.unwrap() <= rule(look.width, look.seen * 0.7), "{look:?}");
    }
    assert!(card.share.short());
    assert_eq!((card.share.step(), card.share.divider()), (1, 1.0));
}

#[test]
fn textures_of_one_size_do_not_change_together() {
    let looks: Vec<Look> = (0..1000)
        .map(|n| Look {
            own: n,
            ..square(512, 512.0)
        })
        .collect();
    let all: u64 = looks.iter().map(|look| look.chain(0)).sum();
    let mut card = Card::new((all as f64 / 0.95 / 0.9 * 0.6) as u64, looks);
    card.passes(20);
    // (a chain without its finest level takes a quarter)
    let finest = card.levels().iter().filter(|level| **level == 0).count();
    assert!((400..467).contains(&finest), "{finest}");
}

#[test]
fn the_cut_rises_at_once_and_falls_late() {
    let mut draw = Draw(17);
    let looks: Vec<Look> = (0..2000).map(|_| draw.look()).collect();
    let all: u64 = looks.iter().map(|look| look.chain(look.wish)).sum();
    let mut card = Card::new(all / 2, looks);
    card.passes(20);
    let before = card.share.cut;
    card.target = all / 4;
    card.pass();
    let high = card.share.cut;
    assert!(high > before + 0.2 && card.live() < all / 4);
    // a little room is not worth a move
    card.target = all / 1000 * 255;
    card.passes(40);
    assert_eq!(card.share.cut, high);
    // enough of it is, once it lasted
    card.target = all / 2;
    card.passes(8);
    assert_eq!(card.share.cut, high);
    card.pass();
    assert!(card.share.cut < high - 0.2);
    // and a need meanwhile starts the wait again
    let low = card.share.cut;
    card.target = all;
    card.passes(5);
    card.target = all / 2;
    card.pass();
    card.target = all;
    card.passes(8);
    assert_eq!(card.share.cut, low);
    card.pass();
    assert!(card.share.cut < low);
}

#[test]
fn what_shows_least_goes_first_and_only_for_room() {
    let on = |look: Look| Look { held: Some(0), ..look };
    let looks = vec![
        on(square(1024, 1000.0)),
        on(Look {
            gone: secs(60.0),
            ..square(1024, 1000.0)
        }),
        on(Look {
            gone: secs(10.0),
            ..square(1024, 1000.0)
        }),
        on(square(1024, 200.0)),
        // (four bytes for each texel, what the first shows with one)
        on(Look {
            bc7: false,
            ..square(1024, 1000.0)
        }),
        // (a coarser level shows more with each of its bytes)
        Look {
            held: Some(2),
            ..square(1024, 300.0)
        },
        // (never seen: the finest level first)
        Look {
            held: Some(2),
            ..square(1024, 0.0)
        },
        on(square(1024, 0.0)),
        // (coarser than its share: nothing to give back)
        Look {
            held: Some(4),
            ..square(1024, 1000.0)
        },
    ];
    let now = Instant::now();
    let mut share = Share::default();
    share.read(now, Room { target: MB, ..share.room });
    share.settle(now, &looks);
    let mut order: Vec<(f32, usize)> = looks
        .iter()
        .enumerate()
        .filter_map(|(n, look)| Some((share.lowers(look)?.1, n)))
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(order.iter().map(|x| x.1).collect::<Vec<_>>(), [7, 6, 1, 3, 2, 4, 0, 5]);
    assert_eq!(share.lowers(&looks[1]).unwrap().0, 5);
    // no more than what brings the card back under its room
    let live = 5 * MB;
    let mut room = Room {
        target: 6 * MB,
        pages: live / 9 * 10,
        live,
        refused: 0,
        least: 1.0,
    };
    share.read(now, room);
    assert_eq!(share.to_lower(), 0);
    room.target = 5 * MB;
    share.read(now, room);
    assert_eq!(share.to_lower(), live - (5.0 * 1048576.0 * 0.95 * share.fill) as u64);
}

#[test]
fn a_size_noted_between_two_passes_asks_for_the_level_of_the_pass() {
    // (the viewer's own arithmetic: texture_level.rs `limited_discard`)
    let limited = |look: &Look, side: u32| {
        (look.wish..5)
            .find(|level| look.width.max(look.height) >> level <= side)
            .unwrap_or(5)
    };
    let mut draw = Draw(37);
    let mut share = Share::default();
    let mut coarser = 0;
    for n in 0..4000 {
        share.cut = [NONE, -1.3, -0.4, 0.2, 1.7][n % 5];
        share.room.least = [1.0, 4.0, f32::INFINITY][n % 3];
        let look = Look {
            kept: draw.below(10) == 0,
            bake: draw.below(4) == 0,
            costs: if n % 7 < 4 { &TEXELS } else { &NVIDIA },
            ..draw.look()
        };
        let (level, cut) = (share.level(&look), share.cut_of(&look));
        assert_eq!(limited(&look, look.side(cut)), level, "{look:?} {cut}");
        coarser += usize::from(level > look.wish);
    }
    assert!((1500..3500).contains(&coarser), "{coarser}");
    // a file whose size is not known yet passes for a square one
    share.room.least = 1.0;
    share.cut = 1.0;
    assert_eq!(square(512, 300.0).side(share.cut()), 150);
    // (0 means no limit for the viewer's workers)
    assert_eq!(square(512, 300.0).side(f32::INFINITY), 1);
}

#[test]
fn a_level_takes_the_bytes_of_its_texels_or_of_the_card() {
    let look = Look {
        height: 8,
        ..square(1024, 100.0)
    };
    let four = Look { bc7: false, ..look };
    // (blocks of 16 bytes, for whole blocks only: 256 by 2 pixels are none)
    let blocks = 512 + 128 + 64 + 32 + 16 + 8 + 4 + 2 + 3;
    assert_eq!([0, 2, 5].map(|level| look.chain(level)), [blocks * 16, 767 * 4, 63 * 4]);
    assert_eq!([0, 2, 5].map(|level| four.chain(level)), [11_007 * 4, 767 * 4, 63 * 4]);
    // (64, 16 and 2 pixels, by what the driver gives)
    let card = Look {
        costs: &NVIDIA,
        ..square(64, 100.0)
    };
    assert_eq!([0, 2, 5].map(|level| card.chain(level)), [8192, 2560, 1024]);
}

/// 8 pixels take as much of the card as 16 do.
#[test]
fn a_level_that_costs_no_more_comes_with_the_one_under_it() {
    let mut draw = Draw(47);
    let mut coarse = [0; 2];
    for n in 0..4000 {
        let side = 128 << draw.below(5);
        let look = Look {
            wish: 0,
            ..square(side, draw.px(1.0, 400.0))
        };
        let mut share = Share {
            cut: draw.below(700) as f32 / 100.0 - 5.0,
            ..Share::default()
        };
        for (costs, coarse) in [&*TEXELS, &*NVIDIA].into_iter().zip(&mut coarse) {
            let look = Look { costs, ..look };
            let level = share.level(&look);
            *coarse += u32::from(side >> level == 8 && level < 5);
            // (and nothing lowers it to there)
            let held = Look { held: Some(0), ..look };
            share.cut += n as f32 / 4000.0;
            *coarse += share.lowers(&held).map_or(0, |(keep, _)| u32::from(side >> keep == 8 && keep < 5));
        }
    }
    assert!(coarse[0] > 100 && coarse[1] == 0, "{coarse:?}");
}

/// What the costs of the card are for: small textures take more of it than their texels say.
#[test]
fn the_same_bytes_of_the_card_show_more_than_by_the_texels() {
    let mut draw = Draw(53);
    let looks: Vec<Look> = (0..1500)
        .map(|_| {
            let (side, px) = (32 << draw.below(5), draw.px(4.0, 150.0));
            Look {
                bc7: draw.below(4) > 0,
                own: draw.below(1 << 32) as u32,
                costs: &NVIDIA,
                ..square(side, px)
            }
        })
        .collect();
    let took = |levels: &[u8]| -> u64 { looks.iter().zip(levels).map(|(look, level)| look.chain(*level)).sum() };
    let chosen = |costs: &'static TextureCosts, target: u64| {
        let looks = looks.iter().map(|look| Look { costs, ..*look }).collect();
        let mut card = Card::new(target, looks);
        card.passes(6);
        card.levels()
    };
    let all = took(&looks.iter().map(|look| look.wish).collect::<Vec<_>>());
    for (part, least) in [(40, 1.005), (30, 1.01), (20, 1.04)] {
        let own = chosen(&NVIDIA, all / 100 * part);
        // by the texels, a room that takes no less of the card
        let (mut low, mut high) = (0, all);
        for _ in 0..16 {
            let room = u64::midpoint(low, high);
            if took(&chosen(&TEXELS, room)) < took(&own) {
                low = room
            } else {
                high = room
            }
        }
        let by_texels = chosen(&TEXELS, high);
        assert!(took(&by_texels) >= took(&own));
        let more = shows(&looks, |n| own[n]) / shows(&looks, |n| by_texels[n]);
        // the shorter the memory, the more it counts
        assert!(more > least, "{part} %: {more}");
    }
}

#[test]
fn a_texture_has_a_part_of_a_level_of_its_own() {
    let score = |own: u32| {
        Look {
            own,
            ..square(1024, 600.0)
        }
        .shows()
            - square(1024, 600.0).shows()
    };
    let parts: Vec<f32> = (0..2000).map(score).collect();
    assert!(parts.iter().all(|part| (0.0..=SPREAD).contains(part)));
    let half = parts.iter().filter(|part| **part > SPREAD / 2.0).count();
    assert!((900..1100).contains(&half), "{half}");
}

#[test]
fn a_texture_out_of_view_fades() {
    let score = |gone: f32| {
        Look {
            gone: secs(gone),
            ..square(1024, 600.0)
        }
        .score(0)
    };
    assert!((score(0.0) - (600f32 / 1024.0).log2()).abs() < 1e-5);
    assert_eq!(score(3.0), score(0.0));
    for (gone, levels) in [(3.0 + 4.0, 1.0), (3.0 + 12.0, 2.0), (3.0 + 28.0, 3.0)] {
        assert!((score(0.0) - score(gone) - levels).abs() < 1e-3, "{gone} s");
    }
    // the size that it would have on an object out of view counts once it left, not in view
    let away = |gone: f32| {
        Look {
            away: 1200.0,
            gone: secs(gone),
            ..square(1024, 600.0)
        }
        .score(0)
    };
    assert_eq!(away(1.0), score(0.0));
    assert!((away(7.0) - score(7.0) - 1.0).abs() < 1e-3);
    assert!(
        Look {
            gone: Duration::MAX,
            ..square(1024, 600.0)
        }
        .score(0)
        .is_finite()
    );
}

#[test]
fn sizes_told_are_kept_after_the_view_left() {
    let now = Instant::now();
    let mut seen = Seen::default();
    assert_eq!((seen.px(), seen.gone(now)), (0.0, Duration::MAX));
    seen.tell(40.0);
    seen.tell(90.0);
    seen.tell(60.0);
    // at once, before any pass
    assert_eq!((seen.px(), seen.gone(now)), (90.0, Duration::ZERO));
    seen.pass(now);
    assert_eq!((seen.px(), seen.gone(now + secs(1.0))), (90.0, secs(1.0)));
    // it shrank: known at the next pass only, once every face had its turn
    seen.tell(30.0);
    assert_eq!(seen.px(), 90.0);
    seen.pass(now + secs(1.0));
    assert_eq!(seen.px(), 30.0);
    // out of view, its last size stays
    seen.pass(now + secs(2.0));
    seen.pass(now + secs(3.0));
    assert_eq!((seen.px(), seen.gone(now + secs(3.0))), (30.0, secs(2.0)));
}

#[test]
fn what_is_kept_is_never_lowered() {
    let mut draw = Draw(19);
    let mut looks: Vec<Look> = (0..600).map(|_| draw.look()).collect();
    for look in &mut looks[..20] {
        look.kept = true;
    }
    let wishes: Vec<u8> = looks[..20].iter().map(|look| look.wish).collect();
    let all: u64 = looks.iter().map(|look| look.chain(look.wish)).sum();
    let mut card = Card::new(all / 6, looks);
    card.passes(20);
    assert_eq!(card.levels()[..20], wishes);
    // the others leave them their room
    assert!(card.live() as f64 <= card.target as f64 * 0.95 * 0.9);
    assert!(card.share.divider() > 1.5);
    // finer than its wish, it stays so
    let kept = Look {
        held: Some(0),
        wish: 3,
        kept: true,
        ..square(1024, 100.0)
    };
    assert_eq!((card.share.level(&kept), card.share.lowers(&kept)), (3, None));
    // one that begins to be kept between two passes is free of the cut of the last
    let cut = card.share.cut();
    assert!(Look { kept: false, ..kept }.side(cut) < 1024);
    assert_eq!(kept.side(cut), u32::MAX);
}

#[test]
fn textures_held_for_a_place_stay_until_they_cost_too_much() {
    let mut draw = Draw(23);
    let mut looks: Vec<Look> = (0..2000).map(|_| draw.look()).collect();
    let all: u64 = looks.iter().map(|look| look.chain(look.wish)).sum();
    let here = looks.len();
    // a place where one goes: nothing of it is seen here
    let ahead = |n: u32| Look {
        wish: 5,
        seen: 0.0,
        gone: Duration::MAX,
        floor: Some(1),
        own: n,
        ..square(1024, 0.0)
    };
    let mut card = Card::new(all / 2, looks.clone());
    card.passes(20);
    let before = card.share.cut;
    let place = (card.target / 4 / ahead(0).chain(1)) as u32;
    card.looks.extend((0..place).map(ahead));
    for _ in 0..20 {
        assert!(!card.pass());
    }
    assert!(card.levels()[here..].iter().all(|level| *level == 1));
    assert!(card.share.cut > before && card.share.cut < before + 1.0);
    assert!(card.live() as f64 <= card.target as f64 * 0.95 * 0.9);
    // the memory comes to lack: they would cost the screen more than a level
    card.target /= 3;
    assert!(card.pass());
    let held = Look {
        held: Some(1),
        ..card.looks[here]
    };
    assert_eq!((card.share.level(&held), card.share.lowers(&held).unwrap().0), (5, 5));
    // let go, the cut is that of the others alone
    looks = card.looks[..here].to_vec();
    let mut alone = Share::default();
    alone.read(
        card.now,
        Room {
            target: card.target,
            ..alone.room
        },
    );
    alone.settle(card.now, &looks);
    assert!((alone.cut - card.share.cut).abs() < 0.1, "{} {}", alone.cut, card.share.cut);
    // with room for everything, nothing makes them go; and they may be held again
    card.target = 4 * all;
    card.looks.truncate(here);
    card.passes(12);
    card.looks.extend((0..place).map(ahead));
    assert!(!card.pass());
    assert_eq!(card.levels()[here], 1);
    // a wish finer than that is served
    assert_eq!(
        card.share.level(&Look {
            wish: 0,
            seen: 900.0,
            gone: Duration::ZERO,
            ..ahead(1)
        }),
        0
    );
    // where everything was there without them, they may cost it what the pixels do not show
    let room = Room {
        target: (all as f64 / 0.95 / 0.9 * 1.05) as u64,
        ..alone.room
    };
    let (mut most, mut share) = (NONE, Share::default());
    for place in (0..).step_by(100) {
        share = Share::default();
        share.read(card.now, room);
        looks.truncate(here);
        looks.extend((0..place).map(ahead));
        if share.settle(card.now, &looks) {
            break;
        }
        // (found with a little less room than what decides)
        assert!(share.cut <= 0.25, "{}", share.cut);
        most = share.cut;
    }
    assert!(most > -0.5, "{most}");
    // those are gone: the next place finds room again
    assert_eq!((share.cut, share.level(&ahead(0))), (NONE, 5));
    assert!(!share.settle(card.now, &looks[..here]));
    assert_eq!(share.level(&ahead(0)), 1);
}

#[test]
fn levels_finer_than_the_wish_are_counted_and_go_first() {
    // (a view that moved away from them)
    let far = |n: u32| Look {
        held: Some(0),
        own: n,
        ..square(1024, 200.0)
    };
    let near = |n: u32| Look {
        held: Some(0),
        own: n,
        ..square(1024, 1000.0)
    };
    let mut card = Card::new(100 * MB, (0..30).map(near).chain((0..70).map(far)).collect());
    card.pass();
    assert!(card.live() as f64 <= card.target as f64 * 0.95 * 0.9);
    let levels = card.levels();
    assert!(levels[..30].iter().all(|level| *level == 0));
    // (no coarser than what the room asks, though they wish no more than level 2)
    assert!(levels[30..].iter().all(|level| (0..=1).contains(level)));
    assert_eq!((card.loads, card.share.divider()), (0, 1.0));
}

#[test]
fn a_refused_page_makes_the_textures_give_room() {
    let mut draw = Draw(29);
    let looks: Vec<Look> = (0..1500).map(|_| draw.look()).collect();
    let all: u64 = looks.iter().map(|look| look.chain(look.wish)).sum();
    let mut card = Card::new(all, looks);
    card.passes(20);
    let pages = card.live() / 9 * 10;
    for lasts in [10.0, 20.0, 40.0] {
        card.refused += 1;
        assert!(card.read());
        assert!(card.share.refuses(card.now) && card.share.room.target <= pages / 10 * 9);
        let until = card.now + secs(lasts);
        while card.now + secs(0.5) < until {
            card.pass();
            assert!(card.live() / 9 * 10 <= pages / 10 * 9, "{lasts}");
            assert!(!card.read());
        }
        card.now = until;
        card.read();
        assert!(!card.share.refuses(card.now));
        assert_eq!(card.share.room.target, card.target);
    }
    // long after, it counts as the first one
    card.now += secs(41.0);
    card.read();
    card.refused += 1;
    card.read();
    assert_eq!(card.share.refusal.unwrap().lasts, REFUSED);
    // and it never lasts more than some minutes
    for _ in 0..8 {
        card.now = card.share.refusal.unwrap().until;
        card.refused += 1;
        card.read();
    }
    assert_eq!(card.share.refusal.unwrap().lasts, REFUSED_MOST);
    // (a target that is lower than that stays what it is)
    card.target = pages / 4;
    card.read();
    assert!(card.share.refuses(card.now));
    assert_eq!(card.share.room.target, card.target);
}

/// A page that the driver refuses is asked again each second, for each size that waits: three of them during five seconds, on a card read four
/// times a second.
#[test]
fn the_tries_of_one_shortage_are_one_refusal() {
    let mut draw = Draw(37);
    let looks: Vec<Look> = (0..1500).map(|_| draw.look()).collect();
    let all: u64 = looks.iter().map(|look| look.chain(look.wish)).sum();
    let mut card = Card::new(all, looks);
    card.passes(20);
    let short = |card: &mut Card, lasts: Duration| {
        let (began, tries) = (card.now, card.refused);
        let mut last = began;
        for quarter in 0..=20 {
            card.now = began + secs(0.25) * quarter;
            // (each size has its own second)
            let asked = (0..3).map(|size| u64::from((quarter + 3 - size) / 4)).sum::<u64>();
            if card.refused < tries + asked {
                (card.refused, last) = (tries + asked, card.now);
            }
            card.read();
        }
        assert_eq!(card.refused, tries + 15);
        let refusal = card.share.refusal.unwrap();
        assert_eq!((refusal.lasts, refusal.until), (lasts, last + lasts));
        card.now = refusal.until - secs(0.25);
        card.read();
        assert!(card.share.refuses(card.now));
        card.now = refusal.until;
        card.read();
        assert!(!card.share.refuses(card.now));
        assert_eq!(card.share.room.target, card.target);
    };
    short(&mut card, REFUSED);
    // short again soon after, it waits longer, once for all the tries of that one
    card.now += secs(5.0);
    short(&mut card, REFUSED * 2);
    // and long after, as the first time
    card.now += secs(20.0);
    short(&mut card, REFUSED);
}

/// The room is given back in some time: the tries refused meanwhile ask for no more of it. Those refused once it was do.
#[test]
fn a_shortage_asks_for_more_room_once_it_was_given_some() {
    let start = Instant::now();
    let at = |n: f32| start + secs(n);
    let first = Refusal::after(None, at(0.0), 1000 * MB);
    assert_eq!(first.most, 900 * MB);
    let on_its_way = Refusal::after(Some(first), at(1.0), 950 * MB);
    assert_eq!(on_its_way.most, 900 * MB);
    let given = Refusal::after(Some(on_its_way), at(2.0), 900 * MB);
    assert_eq!(given.most, 810 * MB);
    // the driver had more to give since: that is what tells how much there is
    let grown = Refusal::after(Some(given), at(3.0), 1200 * MB);
    assert_eq!(grown.most, 1080 * MB);
    // another shortage counts from what the pages hold then
    let next = Refusal::after(Some(grown), at(14.0), 1100 * MB);
    assert_eq!((next.most, next.lasts), (990 * MB, REFUSED * 2));
}

/// From a place too large for the card to one that it has room for, with a
/// logout between the two.
#[test]
fn another_place_begins_without_the_cut_of_the_last_one() {
    let mut draw = Draw(31);
    let looks: Vec<Look> = (0..1500).map(|_| draw.look()).collect();
    let all: u64 = looks.iter().map(|look| look.chain(look.wish)).sum();
    let mut card = Card::new(all / 8, looks.clone());
    card.refused = 2;
    card.passes(20);
    assert!(card.share.short() && card.share.divider() > 1.5);
    let wishes: Vec<u8> = looks.iter().map(|look| look.wish).collect();
    (card.looks, card.target) = (looks, 2 * all);
    card.share.restart();
    assert!(!card.share.short());
    card.pass();
    assert_eq!(card.levels(), wishes, "each at its level, from its first picture on");
    assert!(!card.share.refuses(card.now), "that was in the last place");
    card.refused += 1;
    card.read();
    assert!(card.share.refuses(card.now));
}

#[test]
fn a_window_behind_gives_everything_back() {
    let mut draw = Draw(31);
    let mut looks: Vec<Look> = (0..1000).map(|_| draw.look()).collect();
    looks[0].kept = true;
    let mut card = Card::new(20 << 30, looks);
    card.passes(3);
    let before = card.levels();
    card.least = f32::INFINITY;
    card.now += secs(0.25);
    assert!(card.read() && card.share.to_lower() == u64::MAX);
    assert!(!card.read());
    card.pass();
    assert_eq!(card.levels()[0], before[0]);
    assert!(card.levels()[1..].iter().all(|level| *level == 5));
    assert_eq!(
        (card.share.short(), card.share.step(), card.share.divider()),
        (true, 7, f32::INFINITY)
    );
    assert!(!card.share.short_of_memory(), "the card has room");
    // in front again, all of it comes back at once
    card.least = 1.0;
    assert!(card.read() && card.share.to_lower() == 0);
    card.pass();
    assert_eq!(card.levels(), before);
    // divided by four, as the highest step did
    card.least = 4.0;
    card.pass();
    for (look, before) in card
        .looks
        .iter()
        .zip(before)
        .skip(1)
        .filter(|(look, _)| look.bc7 && look.width == look.height)
    {
        assert!((before..=(before + 3).min(5)).contains(&look.held.unwrap()));
    }
    assert_eq!(card.share.step(), 5);
}

#[test]
fn a_window_only_behind_keeps_the_bakes_of_the_avatars() {
    let on = |bake: bool| Look {
        held: Some(0),
        bake,
        ..square(1024, 1000.0)
    };
    let looks: Vec<Look> = (0..200).map(|n| on(n < 100)).collect();
    let mut card = Card::new(20 << 30, looks.clone());
    card.passes(3);
    // the cut that a window behind has is not that of the bakes
    card.least = 4.0;
    card.pass();
    assert!(!card.share.drops_all() && card.share.to_lower() == u64::MAX);
    assert!(card.levels()[..100].iter().all(|level| *level == 0));
    assert!(card.levels()[100..].iter().all(|level| (1..=2).contains(level)));
    assert_eq!((card.share.cut_of(&on(true)), card.share.cut_of(&on(false))), (NONE, 1.0));
    // drawn no more, it keeps none
    card.least = f32::INFINITY;
    card.pass();
    assert!(card.share.drops_all());
    assert!(card.levels().iter().all(|level| *level == 5));
    // where the memory lacks, they give back as the others do
    let all: u64 = looks.iter().map(|look| look.chain(0)).sum();
    let mut card = Card::new(all / 3, looks);
    card.passes(20);
    let finest = |range: std::ops::Range<usize>| card.levels()[range].iter().filter(|level| **level == 0).count();
    assert!(finest(0..100) < 60 && finest(0..100).abs_diff(finest(100..200)) < 15);
    let kept = Look { kept: true, ..on(true) };
    assert_eq!(card.share.cut_of(&kept), NONE);
}

#[test]
fn what_is_not_there_and_nothing_showed_takes_nothing() {
    let mut draw = Draw(41);
    let looks: Vec<Look> = (0..500).map(|_| draw.look()).collect();
    let all: u64 = looks.iter().map(|look| look.chain(look.wish)).sum();
    let cut = |more: Look| {
        let mut share = Share::default();
        share.read(
            Instant::now(),
            Room {
                target: all / 3,
                ..share.room
            },
        );
        let looks: Vec<Look> = looks.iter().copied().chain((0..20_000).map(|_| more)).collect();
        share.settle(Instant::now(), &looks);
        share.cut
    };
    let waits = square(1024, 0.0);
    let alone = cut(waits);
    assert!(alone > NONE);
    // (its last level is on the card or on its way, or something wants it)
    for there in [
        Look { held: Some(5), ..waits },
        Look { coming: Some(5), ..waits },
        Look { floor: Some(5), ..waits },
        Look { kept: true, ..waits },
        square(1024, 20.0),
    ] {
        assert!(cut(there) > alone + 0.2, "{there:?}");
    }
}

#[test]
fn finer_pictures_wait_for_room_and_first_ones_do_not() {
    let mut share = Share::default();
    let now = Instant::now();
    let mut room = Room {
        target: 100 * MB,
        pages: 96 * MB,
        live: 86 * MB,
        refused: 0,
        least: 1.0,
    };
    share.read(now, room);
    // nothing is given up yet: nothing waits
    assert!(share.starts(false, 50 * MB) && share.starts(false, 50 * MB));
    assert!(!share.full());
    share.settle(
        now,
        &[Look {
            held: Some(0),
            ..square(1024, 1000.0)
        }; 200],
    );
    assert!(share.short() && share.coming == 0 && !share.full());
    // alone on its way, it goes whatever its size
    assert!(share.starts(false, 10 * MB));
    assert!(!share.starts(false, MB) && !share.starts(false, 0) && share.full());
    assert!(share.starts(true, 5 * MB));
    assert_eq!(share.coming, 15 * MB);
    // (room is made for what is on its way)
    share.read(now, room);
    assert_eq!(share.to_lower(), (86 + 15) * MB - share.budget(GOAL));
    // what landed is no longer on its way
    room.live += 11 * MB;
    share.read(now, room);
    assert_eq!(share.coming, 4 * MB);
    room.live -= 50 * MB;
    share.read(now, room);
    assert_eq!((share.coming, share.to_lower()), (4 * MB, 0));
    // (nothing is on its way: over its room or not, one goes)
    let over = Room { live: 99 * MB, ..room };
    (share.room, share.coming) = (over, 0);
    assert!(!share.full() && share.starts(false, MB) && share.full());
    (share.room, share.coming) = (room, 4 * MB);
    let free = share.budget(CEILING) - 51 * MB;
    assert!(!share.starts(false, free + 1) && !share.full());
    assert!(share.starts(false, free) && !share.starts(false, 1));
    // (full to the last byte: one that takes no more has its place)
    assert!(!share.full() && share.starts(false, 0));
}

#[test]
fn pictures_on_their_way_are_counted() {
    let mut share = Share::default();
    let now = Instant::now();
    share.settle(
        now,
        &[
            Look {
                coming: Some(1),
                ..square(1024, 1000.0)
            },
            Look {
                held: Some(2),
                coming: Some(0),
                ..square(512, 500.0)
            },
        ],
    );
    // (two of 512 pixels, but for the 128 that one has)
    assert_eq!(share.coming, 2 * 349_552 - 21_872);
}

#[test]
fn no_cut_from_the_target_that_the_pages_wanted_pass_on() {
    let mut draw = Draw(23);
    for _ in 0..50 {
        let looks: Vec<Look> = (0..200).map(|_| draw.look()).collect();
        let settle = |target| {
            let mut card = Card::new(target, looks.clone());
            card.read();
            card.share.settle(card.now, &card.looks);
            card.share
        };
        let least = settle(u64::MAX).wants() as f64 / GOAL;
        assert_eq!(settle((least * 1.0001) as u64).cut(), NONE);
        assert!(settle((least * 0.9999) as u64).cut() > NONE);
    }
}

#[test]
fn the_textures_are_looked_at_when_room_lacks() {
    let mut share = Share::default();
    let now = Instant::now();
    let room = Room {
        target: 100 * MB,
        pages: 100 * MB,
        live: 90 * MB,
        refused: 0,
        least: 1.0,
    };
    assert!(share.read(now, room));
    assert!(share.read(now, room));
    share.settle(now, &[]);
    assert!(!share.read(now + secs(0.9), room));
    assert!(share.read(now + secs(1.0), room));
    assert!(!share.read(
        now + secs(1.0),
        Room {
            live: 80 * MB,
            pages: 90 * MB,
            ..room
        }
    ));
    // pages half empty are to be emptied, whatever the cut
    assert!(!share.short());
    share.read(
        now,
        Room {
            live: 50 * MB,
            pages: 96 * MB,
            ..room
        },
    );
    assert!(share.short() && share.cut == NONE);
    assert_eq!(share.step(), 1);
}

#[test]
fn the_step_shown_follows_the_divider() {
    let mut share = Share::default();
    for (cut, divider, step) in [
        (NONE, 1.0, 0),
        (-1.2, 1.0, 1),
        (-1.0, 1.0, 1),
        (-0.75, 1.19, 2),
        (0.0, 2.0, 3),
        (1.9, 7.46, 7),
        (9.0, 1024.0, 7),
    ] {
        share.cut = cut;
        assert_eq!((share.short(), share.step()), (step > 0, step), "{cut}");
        assert!((share.divider() / divider - 1.0).abs() < 0.01, "{cut}");
    }
}

#[test]
fn the_free_room_of_the_pages_is_measured() {
    let mut share = Share::default();
    let now = Instant::now();
    let room = |live: u64, pages: u64| Room {
        target: 100 * MB,
        pages: pages * MB,
        live: live * MB,
        refused: 0,
        least: 1.0,
    };
    // nearly no page yet says nothing
    share.read(now, room(1, 40));
    assert_eq!(share.fill, 0.9);
    for _ in 0..200 {
        share.read(now, room(64, 80));
    }
    assert!((share.fill - 0.8).abs() < 1e-3);
    share.read(now, room(80, 80));
    assert!((share.fill - 0.81).abs() < 1e-3);
    for _ in 0..200 {
        share.read(now, room(80, 80));
    }
    assert_eq!(share.fill, 0.97);
    for _ in 0..200 {
        share.read(now, room(10, 80));
    }
    assert_eq!(share.fill, 0.75);
}

#[test]
fn sizes_that_are_no_numbers_do_no_harm() {
    let mut share = Share::default();
    let now = Instant::now();
    let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, f32::MIN_POSITIVE, -1.0, 0.0];
    let mut looks: Vec<Look> = Vec::new();
    for seen in odd {
        for away in odd {
            looks.push(Look {
                seen,
                away,
                wish: 0,
                held: Some(2),
                gone: secs(9.0),
                ..square(1024, 100.0)
            });
            looks.push(Look {
                seen,
                away,
                wish: 1,
                levels: 9,
                held: Some(9),
                width: 0,
                height: 0,
                ..square(1024, 100.0)
            });
        }
    }
    // (with room for everything, they are as the viewer's own rule has them)
    for look in &looks {
        assert_eq!((share.level(look), share.lowers(look)), (look.wish, None));
    }
    looks.extend((0..100).map(|_| square(1024, 1000.0)));
    share.read(
        now,
        Room {
            target: 40 * MB,
            ..share.room
        },
    );
    share.settle(now, &looks);
    assert!(share.cut.is_finite() && share.divider().is_finite());
    for look in &looks {
        assert!((look.wish..=5).contains(&share.level(look)));
    }
}

#[test]
fn a_full_card_leaves_the_textures_less_than_their_least() {
    let gb = 1 << 30;
    // the driver says nothing, or has room
    assert_eq!(under_budget(256 * MB, 200 * MB, 900 * MB, 0), 256 * MB);
    assert_eq!(under_budget(9 * gb, 6 * gb, 9 * gb, 22 * gb), 9 * gb);
    // 1562 of 1607 MB, 215 of them pages: 13 more, not 41
    let target = under_budget(256 * MB, 215 * MB, 1562 * MB, 1607 * MB);
    assert!((226 * MB..229 * MB).contains(&target), "{target}");
    // the same once the pages took them
    assert_eq!(target, under_budget(256 * MB, 225 * MB, 1572 * MB, 1607 * MB));
    assert_eq!(under_budget(256 * MB, 215 * MB, 1900 * MB, 1607 * MB), 192 * MB);
}
