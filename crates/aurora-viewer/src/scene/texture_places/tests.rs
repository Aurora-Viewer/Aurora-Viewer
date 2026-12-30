//! No clock runs here: every instant is given.

use super::*;
use std::collections::HashSet;

const HERE: &[u8] = b"a grid, a region";
const GB: u64 = 1 << 30;

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn shown(id: u128, level: u8, bytes: u32, side: u16) -> Shown {
    Shown {
        id,
        level,
        bytes,
        side,
        worn: false,
    }
}

/// The list after a visit of so many seconds that has these in use all along.
fn visit(kept: Option<&[u8]>, seconds: u64, in_use: &[Shown]) -> Option<Vec<u8>> {
    let began = Instant::now();
    let mut visit = Visit::begin(HERE, kept, began);
    for at in (0..=seconds).step_by(2) {
        visit.look(began + secs(at), in_use.iter().copied());
    }
    visit.to_keep()
}

/// The same for one of two minutes.
fn long_visit(kept: Option<&[u8]>, in_use: &[Shown]) -> Vec<u8> {
    visit(kept, 120, in_use).unwrap()
}

fn lines(kept: &[u8]) -> Vec<Line> {
    read(HERE, kept).unwrap()
}

fn names(kept: &[u8]) -> Vec<u128> {
    lines(kept).iter().map(|line| line.shown.id).collect()
}

fn ahead(kept: &[u8], budget: u64) -> Ahead {
    Ahead::new(HERE, kept, budget, Instant::now(), |_| None).unwrap()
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

    fn shown(&mut self, id: u128) -> Shown {
        Shown {
            id,
            level: self.below(6) as u8,
            bytes: 1 << self.below(25),
            side: [0, 1, 7, 8, 9, 100, 700, 4000, u16::MAX][self.below(9) as usize],
            worn: self.below(3) == 0,
        }
    }
}

#[test]
fn a_return_loads_what_the_last_visit_showed() {
    let seen = [shown(7, 0, 20_000, 300), shown(3, 5, 900, 0), shown(9, 2, 5_000, 40)];
    let kept = long_visit(None, &seen);
    assert_eq!(kept.len(), 16 + HERE.len() + 3 * 23);
    let mut found: Vec<Shown> = lines(&kept).iter().map(|line| line.shown).collect();
    found.sort_by_key(|shown| seen.iter().position(|s| s == shown));
    assert_eq!(found, seen);
    // (a level is one of six)
    assert_eq!(lines(&long_visit(None, &[shown(1, 9, 100, 10)])), [Line::new(shown(1, 5, 100, 10))]);
    // the most of the screen for each byte first; what was never seen waits
    // for the place to ask for it
    let asks: Vec<_> = ahead(&kept, GB).asks().iter().map(|a| (a.id, a.first, a.level, a.side)).collect();
    assert_eq!(asks, [(7, 0, 0, 300), (9, 2, 2, 40)]);
}

#[test]
fn nothing_is_loaded_for_a_place_without_a_list_of_its_own() {
    let kept = long_visit(None, &[shown(1, 0, 100, 10)]);
    let now = Instant::now();
    assert!(Ahead::new(b"a grid, a regiom", &kept, GB, now, |_| None).is_none());
    assert!(Ahead::new(b"a grid, a regio", &kept, GB, now, |_| None).is_none());
    assert!(Ahead::new(HERE, b"", GB, now, |_| None).is_none());
    assert!(Ahead::new(HERE, &head(HERE), GB, now, |_| None).is_none());
    assert!(Ahead::new(HERE, &kept, 99, now, |_| None).is_none());
    // and a visit begins without it
    assert!(Visit::begin(b"elsewhere", Some(&kept), now).before.is_empty());
}

#[test]
fn a_list_written_today_is_read_by_the_next_version() {
    let only = Shown {
        id: 0x0f0e_0d0c_0b0a_0908_0706_0504_0302_0100,
        level: 3,
        bytes: 0x1312_1110,
        side: 0x2120,
        worn: true,
    };
    let line = [&(0..16).collect::<Vec<u8>>()[..], &[16, 17, 18, 19, 32, 33, 3 | 1 << 5]].concat();
    assert_eq!(long_visit(None, &[only]), [b"places 1\x10\0\0\0\0\0\0\0", HERE, &line].concat());
}

#[test]
fn the_end_of_a_name_is_not_taken_for_a_texture() {
    let longer = [HERE, &[0; 23]].concat();
    let began = Instant::now();
    let mut visit = Visit::begin(&longer, None, began);
    visit.look(began + secs(10), [shown(1, 0, 1000, 50)]);
    let kept = visit.to_keep().unwrap();
    assert_eq!(read(&longer, &kept).map(|lines| lines.len()), Some(1));
    assert!(read(HERE, &kept).is_none());
}

#[test]
fn damaged_bytes_give_no_list_or_a_sound_one() {
    let mut draw = Draw(3);
    let seen: Vec<Shown> = (0..12).map(|id| draw.shown(id * 1000)).collect();
    let kept = long_visit(None, &seen);
    let check = |bytes: &[u8]| {
        let Some(lines) = read(HERE, bytes) else { return 0 };
        // the only bytes that say this, and each texture once
        let mut same = head(HERE);
        lines.iter().for_each(|line| line.write(&mut same));
        assert_eq!(same, bytes);
        assert_eq!(lines.iter().map(|l| l.shown.id).collect::<HashSet<_>>().len(), lines.len());
        // what is made of it is read again
        let next = long_visit(Some(bytes), &seen);
        assert!(!read(HERE, &next).unwrap().is_empty());
        if let Some(mut ahead) = Ahead::new(HERE, bytes, u64::MAX, Instant::now(), |id| (id == 0).then_some(4)) {
            ahead.stayed(true, Instant::now());
            let seen = lines.iter().filter(|line| line.shown.side > 0).count();
            assert_eq!(ahead.changes(Instant::now(), |_| None).len(), seen);
        }
        1
    };
    let mut sound = 0;
    for at in 0..kept.len() {
        assert!(at == 16 + HERE.len() || (kept.len() - at).is_multiple_of(23) || read(HERE, &kept[..at]).is_none());
        sound += check(&kept[..at]);
        for flip in [1, 8, 0x40, 0x80, 0xff] {
            let mut bytes = kept.clone();
            bytes[at] ^= flip;
            sound += check(&bytes);
        }
    }
    assert!(sound > 500, "{sound}");
    // of what the last byte of a line may hold, only what is written
    let last = |byte: u8| [&kept[..kept.len() - 1], &[byte]].concat();
    let sound = (0..=255).filter(|&byte| check(&last(byte)) == 1);
    let written = (0..64).filter(|byte| byte & 7 <= COARSEST && byte >> 3 & 3 <= MISSES);
    assert!(sound.eq(written));
    // a texture that comes twice, or a list longer than any that is written
    let twice = [&kept[..], &kept[kept.len() - 23..]].concat();
    assert!(read(HERE, &twice).is_none());
    let mut long = head(HERE);
    (0..=MOST as u128).for_each(|id| Line::new(shown(id, 0, 1, 1)).write(&mut long));
    assert!(read(HERE, &long).is_none() && read(HERE, &long[..long.len() - 23]).is_some());
}

#[test]
fn a_passage_of_some_seconds_leaves_the_list_as_it_is() {
    let kept = long_visit(None, &[shown(1, 0, 100, 10)]);
    assert!(visit(Some(&kept), 8, &[shown(2, 0, 100, 10)]).is_none());
    assert!(visit(Some(&kept), 10, &[shown(2, 0, 100, 10)]).is_some());
    assert!(Visit::begin(HERE, None, Instant::now()).to_keep().is_none());
    assert!(visit(None, 120, &[]).is_none());
}

#[test]
fn a_short_visit_adds_to_the_list_and_makes_nothing_coarser() {
    let kept = long_visit(None, &[shown(1, 1, 4_000, 500), shown(2, 3, 300, 60), shown(4, 0, 9_000, 80)]);
    // before the pictures were loaded, or from another corner of the place
    let next = visit(
        Some(&kept),
        58,
        &[shown(1, 3, 250, 20), shown(2, 1, 4_800, 70), shown(3, 2, 700, 30)],
    )
    .unwrap();
    let expected = [
        shown(1, 1, 4_000, 500),
        shown(2, 1, 4_800, 70),
        shown(3, 2, 700, 30),
        shown(4, 0, 9_000, 80),
    ];
    assert_eq!(lines(&next), expected.map(Line::new));
    // however many of them there are
    let next = (0..9).fold(kept, |kept, _| visit(Some(&kept), 58, &[]).unwrap());
    assert_eq!(names(&next), [1, 2, 4]);
}

#[test]
fn a_long_visit_replaces_what_it_sees() {
    let kept = long_visit(None, &[shown(1, 1, 4_000, 500)]);
    let next = visit(Some(&kept), 60, &[shown(1, 3, 250, 20)]).unwrap();
    assert_eq!(lines(&next), [Line::new(shown(1, 3, 250, 20))]);
    // it is as the last look found it, at the largest that it was on screen
    let began = Instant::now();
    let mut visit = Visit::begin(HERE, Some(&kept), began);
    for (at, seen) in [
        (0, shown(1, 4, 60, 90)),
        (30, shown(1, 0, 16_000, 700)),
        (62, shown(1, 2, 1_000, 200)),
    ] {
        visit.look(began + secs(at), [seen]);
    }
    assert_eq!(lines(&visit.to_keep().unwrap()), [Line::new(shown(1, 2, 1_000, 700))]);
}

#[test]
fn the_third_long_visit_without_a_texture_drops_it() {
    let (gone, there) = (shown(1, 0, 40_000, 800), shown(2, 0, 40_000, 300));
    let mut kept = long_visit(None, &[gone, there]);
    // it counts for half as much each time
    for side in [400, 200] {
        kept = long_visit(Some(&kept), &[there]);
        let asks: Vec<_> = ahead(&kept, GB).asks().iter().map(|a| (a.id, a.side)).collect();
        assert_eq!(asks, if side > 300 { [(1, side), (2, 300)] } else { [(2, 300), (1, side)] });
    }
    // seen again in time, it is as before
    let again = long_visit(Some(&kept), &[gone, there]);
    assert_eq!(lines(&again), [gone, there].map(Line::new));
    assert_eq!(names(&long_visit(Some(&kept), &[there])), [2]);
}

#[test]
fn the_last_texture_of_a_place_leaves_its_list_too() {
    let mut kept = long_visit(None, &[shown(1, 0, 40_000, 800)]);
    for missed in [1, 2] {
        kept = long_visit(Some(&kept), &[]);
        assert_eq!(lines(&kept)[0].missed, missed);
    }
    let empty = long_visit(Some(&kept), &[]);
    assert_eq!(empty, head(HERE), "written in place of the old one");
    assert!(visit(Some(&empty), 120, &[]).is_none());
}

#[test]
fn a_visit_counts_once_however_often_its_list_is_written() {
    let kept = long_visit(None, &[shown(1, 0, 100, 10), shown(2, 0, 100, 10)]);
    let began = Instant::now();
    let mut visit = Visit::begin(HERE, Some(&kept), began);
    let mut written = Vec::new();
    for at in (0..3600).step_by(60) {
        visit.look(began + secs(at), [shown(2, 0, 100, 10)]);
        written = visit.to_keep().unwrap_or_default();
    }
    assert_eq!(
        lines(&written).iter().map(|l| (l.shown.id, l.missed)).collect::<Vec<_>>(),
        [(1, 1), (2, 0)]
    );
}

#[test]
fn what_others_wear_counts_for_less_and_leaves_sooner() {
    let worn = Shown {
        worn: true,
        ..shown(1, 0, 40_000, 400)
    };
    let kept = long_visit(None, &[worn, shown(2, 0, 40_000, 200)]);
    let asks: Vec<_> = ahead(&kept, GB).asks().iter().map(|a| (a.id, a.side)).collect();
    assert_eq!(asks, [(2, 200), (1, 100)]);
    assert_eq!(names(&visit(Some(&kept), 30, &[]).unwrap()), [1, 2]);
    assert_eq!(names(&long_visit(Some(&kept), &[])), [2]);
    // out of view, who wears it is not known: it stays what it was
    let gone = Shown {
        side: 0,
        worn: false,
        ..worn
    };
    let ours = Shown { side: 5, ..gone };
    let began = Instant::now();
    let mut visit = Visit::begin(HERE, None, began);
    for (at, seen) in [(0, worn), (2, gone), (60, gone)] {
        visit.look(began + secs(at), [seen]);
    }
    assert_eq!(lines(&visit.to_keep().unwrap()), [Line::new(worn)]);
    visit.look(began + secs(62), [ours]);
    assert_eq!(lines(&visit.to_keep().unwrap()), [Line::new(Shown { worn: false, ..worn })]);
    // and so from one visit to the next
    assert_eq!(Line::new(worn).finer(gone), Line::new(worn));
    assert_eq!(Line::new(worn).finer(ours), Line::new(Shown { worn: false, ..worn }));
}

#[test]
fn the_landing_and_the_end_of_a_visit_are_kept_not_what_passed_between() {
    let began = Instant::now();
    let mut visit = Visit::begin(HERE, None, began);
    for at in (0..=600).step_by(2) {
        // a screen that shows a new picture every ten seconds, the ground, and a wall that one stands before at the end
        let id = 100 + u128::from(at / 10);
        let wall = (at > 200).then_some(shown(2, 0, 1000, 80));
        visit.look(
            began + secs(at),
            [shown(id, 0, 1000, 500), shown(1, 0, 1000, 50)].into_iter().chain(wall),
        );
    }
    let kept = visit.to_keep().unwrap();
    let expected: Vec<u128> = [1, 2].into_iter().chain(100..=106).chain(157..=160).collect();
    assert_eq!(names(&kept), expected);
    // the objects of the place are gone before the end is said
    for at in (602..=630).step_by(2) {
        visit.look(began + secs(at), []);
    }
    assert!(names(&visit.to_keep().unwrap()).ends_with(&[106, 160]));
    visit.look(began + secs(632), []);
    assert!(names(&visit.to_keep().unwrap()).ends_with(&[105, 106]));
    // what a visit saw in between is not taken for gone from the place
    let mut again = Visit::begin(HERE, Some(&long_visit(Some(&kept), &[])), began);
    for (at, seen) in [(0, None), (100, Some(shown(1, 0, 1000, 50))), (200, None)] {
        again.look(began + secs(at), seen);
    }
    let missed: Vec<_> = lines(&again.to_keep().unwrap()).iter().map(|l| l.missed).collect();
    assert_eq!(missed, [vec![0], vec![2; expected.len() - 1]].concat());
}

#[test]
fn a_full_list_loses_first_what_was_never_in_view() {
    let some = |ids: std::ops::Range<u128>, side: u16| ids.map(move |id| shown(id, 0, 100, side));
    let most = MOST as u128;
    let seen: Vec<Shown> = some(0..500, 0).chain(some(500..600, 9)).chain(some(600..most + 300, 200)).collect();
    let kept = long_visit(None, &seen);
    // (the last hundred out of view leave with nobody between them but their names)
    assert_eq!(names(&kept), (0..200).chain(500..most + 300).collect::<Vec<_>>());
    assert!(kept.len() < 380_000);
}

#[test]
fn a_crowd_of_textures_is_noted_up_to_a_limit() {
    let began = Instant::now();
    let mut visit = Visit::begin(HERE, None, began);
    let crowd = |from: usize| (from..from + 3 * MOST).map(|id| shown(id as u128, 0, 100, 50));
    visit.look(began, crowd(0));
    assert_eq!(visit.seen.len(), 2 * MOST);
    // what the landing showed holds its place; nothing after it does for long
    let mut visit = Visit::begin(HERE, None, began);
    visit.look(began, [shown(u128::MAX, 0, 100, 50)]);
    for at in [70, 80, 111] {
        visit.look(began + secs(at), crowd(at as usize * 10 * MOST));
        assert_eq!(visit.seen.len(), 2 * MOST);
    }
    assert!(visit.seen.contains_key(&u128::MAX) && visit.seen.contains_key(&(1110 * MOST as u128)));
    // what was in use a moment ago is not forgotten for the crowd
    visit.look(began + secs(120), []);
    assert_eq!(visit.seen.len(), 2 * MOST);
    assert_eq!(lines(&visit.to_keep().unwrap()).len(), MOST);
}

#[test]
fn a_look_is_due_every_two_seconds() {
    let began = Instant::now();
    let mut visit = Visit::begin(HERE, None, began);
    assert!(visit.due(began));
    visit.look(began + secs(3), []);
    assert!(!visit.due(began + Duration::from_millis(4999)) && visit.due(began + secs(5)));
}

#[test]
fn large_pictures_come_coarser_first_then_finer_while_the_budget_lasts() {
    let kept = long_visit(
        None,
        &[
            shown(1, 0, 1_400_000, 900),
            shown(2, 1, 350_000, 800),
            shown(3, 0, LIGHT, 300),
            shown(4, 4, 1_400_000, 100),
            shown(5, 0, LIGHT + 1, 1),
        ],
    );
    let list = |budget| {
        ahead(&kept, budget)
            .asks()
            .iter()
            .map(|a| (a.id, a.first, a.level))
            .collect::<Vec<_>>()
    };
    assert_eq!(list(GB), [(2, 3, 1), (1, 2, 0), (3, 0, 0), (5, 2, 0), (4, 5, 4)]);
    // half of this budget is less than all the quarters: an eighth. The finer ones that still fit follow by their worth
    assert_eq!(list(900_000), [(2, 4, 1), (1, 3, 3), (3, 0, 0), (5, 3, 0), (4, 5, 5)]);
    let first = 350_000 / 64 + 1_400_000 / 64 + LIGHT + (LIGHT + 1) / 64 + 1_400_000 / 4;
    assert_eq!(list(u64::from(first)), [(2, 4, 4), (1, 3, 3), (3, 0, 0), (5, 3, 3), (4, 5, 5)]);
    // one byte less: the last does not fit, and its place makes another finer
    assert_eq!(list(u64::from(first) - 1), [(2, 4, 1), (1, 3, 3), (3, 0, 0), (5, 3, 3)]);
}

#[test]
fn the_finer_pictures_have_an_order_of_their_own() {
    // the first has more of the screen for the bytes of a quarter, the other for its own
    let kept = long_visit(None, &[shown(1, 0, 16_000_000, 4000), shown(2, 0, 64_000, 30)]);
    let list = |budget| ahead(&kept, budget).asks().iter().map(|a| (a.id, a.level)).collect::<Vec<_>>();
    assert_eq!(list(16_063_999), [(1, 2), (2, 0)]);
    assert_eq!(list(16_064_000), [(1, 0), (2, 0)]);
}

#[test]
fn a_first_pass_too_long_for_the_card_is_made_at_an_eighth() {
    let first = |n: u128, budget| {
        let kept = long_visit(None, &(0..n).map(|id| shown(id, 0, 16 << 20, 2000)).collect::<Vec<_>>());
        ahead(&kept, budget).asks()[0].first
    };
    let most = u128::from(FIRST_PASS >> 20);
    assert_eq!((first(most, 1 << 40), first(most + 1, 1 << 40)), (2, 3));
    assert_eq!((first(9, 18 << 20), first(9, (18 << 20) - 1)), (2, 3));
}

#[test]
fn what_the_card_has_already_is_held_for_nothing() {
    let kept = long_visit(
        None,
        &[shown(1, 1, 30_000, 900), shown(2, 1, 30_000, 800), shown(3, 1, 30_000, 700)],
    );
    let on_card = |id: u128| [None, Some(1), Some(2), None][id as usize];
    let list = |budget| -> Option<Vec<_>> {
        let ahead = Ahead::new(HERE, &kept, budget, Instant::now(), on_card)?;
        Some(ahead.asks().iter().map(|a| (a.id, a.level)).collect())
    };
    assert_eq!(list(0), Some(vec![(1, 1)]));
    assert_eq!(list(30_000), Some(vec![(1, 1), (2, 1)]));
    assert_eq!(list(60_000), Some(vec![(1, 1), (2, 1), (3, 1)]));
}

/// Four textures held for a place, the first and the third loaded, the fourth
/// at a coarser size only.
fn four() -> (Ahead, fn(u128) -> Option<u8>) {
    let kept = long_visit(None, &[1, 2, 3, 4].map(|id| shown(id, 0, 1_400_000, 900)));
    (ahead(&kept, GB), |id| [Some(0), None, Some(0), Some(2)][id as usize - 1])
}

fn all_go(ids: &[u128]) -> Vec<Change> {
    ids.iter().map(|&id| Change { id, hold: None }).collect()
}

#[test]
fn the_arrival_ends_the_loads_and_ten_seconds_later_all_is_let_go() {
    let (mut ahead, on_card) = four();
    let now = Instant::now() + secs(5);
    assert!(ahead.changes(now, on_card).is_empty());
    ahead.arrived(HERE, now);
    // (an end is not followed by another)
    ahead.stayed(true, now);
    let coarse = Change { id: 4, hold: Some(2) };
    assert_eq!(ahead.changes(now, on_card), [all_go(&[2]), vec![coarse]].concat());
    assert_eq!(
        ahead.asks().iter().map(|a| (a.id, a.level)).collect::<Vec<_>>(),
        [(1, 0), (3, 0), (4, 2)]
    );
    ahead.stayed(true, now);
    assert!(ahead.changes(now + Duration::from_millis(9999), |_| None).is_empty() && !ahead.is_over());
    assert_eq!(ahead.changes(now + secs(10), on_card), all_go(&[1, 3, 4]));
    assert!(ahead.is_over() && ahead.changes(now + secs(11), on_card).is_empty());
}

#[test]
fn an_arrival_elsewhere_lets_all_go_at_once() {
    let (mut ahead, on_card) = four();
    let now = Instant::now();
    ahead.arrived(b"elsewhere", now);
    assert_eq!(ahead.changes(now, on_card), all_go(&[1, 2, 3, 4]));
    assert!(ahead.is_over());
}

#[test]
fn a_teleport_that_failed_keeps_what_it_loaded_for_another_try() {
    let (mut ahead, on_card) = four();
    let now = Instant::now();
    ahead.stayed(false, now);
    assert_eq!(ahead.changes(now, on_card).len(), 2);
    assert!(ahead.changes(now + Duration::from_millis(29_999), on_card).is_empty());
    assert_eq!(ahead.changes(now + secs(30), on_card), all_go(&[1, 3, 4]));
    // unless its memory is missed where one stayed
    let (mut ahead, on_card) = four();
    ahead.stayed(true, now);
    assert_eq!(ahead.changes(now, on_card), all_go(&[1, 2, 3, 4]));
}

#[test]
fn a_teleport_without_news_ends_by_itself() {
    let (mut ahead, on_card) = four();
    let now = Instant::now();
    assert!(ahead.changes(now + secs(119), on_card).is_empty());
    assert_eq!(ahead.changes(now + secs(121), on_card).len(), 4);
}
